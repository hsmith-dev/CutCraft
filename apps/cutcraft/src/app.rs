//! The window: the shelf of events on the left, the node's settings on the right, the sequence
//! along the bottom and what plays at the playhead in the middle.
//!
//! Every change goes through [`Document::edit`] or [`Document::change`], so the window can do
//! nothing the command line cannot.

use std::path::PathBuf;
use std::sync::mpsc;

use craft::dialogs::{Answer, Dialogs, FileDialog, Wake};
use craft::ui::runtime::env::{RootEnv, WindowKey};
use craft::ui::runtime::frame::FrameInput;
use craft::ui::shell::AppShell;
use craft::ui::shell::app::ShellApp;
use craft_timeline::Report;
use cutcraft_doc::interchange::{self, Document as TimelineDocument};
use cutcraft_doc::{
    Align, Angle, Asset, AssetId, AudioInfo, Content, Document, Edge, Edit, Effect, Event, Format, Keyframe, Level, Library, Node, NodeId, Rating,
    Sequence, SequenceRef, Take, Tick, Tone, Transition, VideoInfo,
};
use cutcraft_render::{Delivery, Quality, Renderer};
use egui::{Align2, CornerRadius, FontId, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle};

/// The height of one lane of the sequence, in points.
const LANE: f32 = 34.0;
const RULER: f32 = 20.0;

pub struct CutCraft {
    document: Document,
    /// Where the library is saved. Empty until the user names a file.
    path: String,
    /// An FCPXML or OpenTimelineIO file to read or write.
    exchange: String,
    at: SequenceRef,
    asset: Option<AssetId>,
    /// The part of each piece of media that goes into a sequence, where one has been marked: from and to, in the
    /// media's own time.
    marked: std::collections::HashMap<AssetId, (Tick, Tick)>,
    /// The words the shelf's media must have in its name or keywords to be listed.
    find: String,
    /// Whether the shelf leaves out media marked as rejected.
    hide_rejected: bool,
    /// Whether the row where file names are typed is shown.
    typing: bool,
    /// Whether the selected node's picture is being dragged in the preview, and a step of that has been made.
    posing: bool,
    /// Whether the preview shows the frame under the pointer while it is over the sequence view.
    skimming: bool,
    /// The moment under the pointer, while skimming.
    skim: Option<Tick>,
    /// The small pictures and sound shapes the timeline's nodes show.
    glances: crate::glance::Glances,
    /// The stretch of the sequence that is marked, from and to: what Delete takes away and what a movie is made of.
    range: Option<(Tick, Tick)>,
    /// The media picked on the shelf to group as angles, in the order picked.
    grouping: Vec<AssetId>,
    /// The keywords being typed for a piece of media, as typed.
    keywords: Option<(AssetId, String)>,
    node: Option<NodeId>,
    playhead: Tick,
    /// Points per second.
    zoom: f32,
    /// What the last command said, shown in the status line.
    status: String,
    /// A media file to add to the event.
    media_path: String,
    /// The playhead moves with the clock.
    running: bool,
    /// The sound of what is playing. While there is one, the playhead follows what has been heard.
    speaker: Option<crate::sound::Speaker>,
    /// Why there is no sound, once it has been tried: it is not tried again each time.
    silent: Option<String>,
    /// A node being dragged in the timeline.
    drag: Option<Drag>,
    /// A movie file to write the sequence to.
    movie_path: String,
    /// Which of [`MOVIES`] the movie is written as.
    movie_kind: usize,
    exporting: Option<Exporting>,
    /// The loudness of a sequence being measured on another thread: its name, and where the answer comes.
    measuring: Option<(String, std::sync::mpsc::Receiver<Option<cutcraft_render::Loudness>>)>,
    viewer: Viewer,
    /// The scope the preview shows beside the picture, if any.
    scope: Option<Scope>,
    /// The system's file choosers, and what each answer is for.
    choosers: Dialogs<Choice>,
}

/// What a file chooser was opened for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Media,
    Library,
    /// Where to save the library.
    SaveLibrary,
    /// Where to write the sequence as a timeline document.
    Timeline,
    /// Where to write the sequence as a movie, or its sound alone.
    Movie,
    /// Where to write the frame at the playhead as a picture.
    Still,
    /// The file the chosen media is now.
    Relink,
    /// A look-up table file to keep in the event as a colour look.
    Look,
    /// Where to write a proxy of the chosen media.
    Proxy,
    /// A timeline document to read as a new sequence.
    ReadTimeline,
    /// A caption file to read as the sequence's captions.
    Captions,
    /// Where to write the sequence's captions.
    WriteCaptions,
}

/// `path` with `extension` added when it has none of `known`.
fn ending_in(path: &std::path::Path, known: &[&str], extension: &str) -> String {
    let has = path.extension().and_then(|have| have.to_str()).is_some_and(|have| known.iter().any(|known| have.eq_ignore_ascii_case(known)));
    if has { path.display().to_string() } else { format!("{}.{extension}", path.display()) }
}

/// The file choosers are opened without a window to belong to: the shell does not hand the app its window.
struct NoWindow;

impl HasWindowHandle for NoWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Err(HandleError::Unavailable)
    }
}

impl HasDisplayHandle for NoWindow {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Err(HandleError::Unavailable)
    }
}

/// The kinds of file CutCraft reads as media.
const MEDIA_FILES: [&str; 12] = ["mp4", "m4v", "mov", "m4a", "3gp", "png", "jpg", "jpeg", "wav", "aif", "aiff", "mp3"];

fn read_library(path: &std::path::Path) -> Result<Library, String> {
    std::fs::read_to_string(path).map_err(|error| error.to_string()).and_then(|text| Library::from_json(&text).map_err(|error| error.to_string()))
}

/// Media to mark, from the shelf: its event, itself, and the rating or the keywords to give it.
type Sorting = (usize, AssetId, Option<Rating>, Option<Vec<String>>);

/// The movies the window writes: a name, how closely the picture is kept, and what the sequence's width is divided by.
/// A small drawn sign, for what the window's font has no letter for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sign {
    Play,
    Pause,
    Start,
    Sequence,
    Movie,
    Sound,
    Group,
    Star,
}

impl Sign {
    /// What the sign stands for, in words.
    fn name(self) -> &'static str {
        match self {
            Sign::Play => "Play",
            Sign::Pause => "Pause",
            Sign::Start => "To start",
            Sign::Sequence => "A sequence",
            Sign::Movie => "Pictures",
            Sign::Sound => "Sound alone",
            Sign::Group => "Angles grouped",
            Sign::Star => "A favourite",
        }
    }

    /// Draws the sign in the middle of `rect`, as large as fits.
    fn paint(self, painter: &egui::Painter, rect: Rect, colour: egui::Color32) {
        let side = rect.width().min(rect.height());
        let rect = Rect::from_center_size(rect.center(), vec2(side, side));
        // A place in the sign's square, each way from 0 to 1.
        let at = |x: f32, y: f32| pos2(rect.left() + x * side, rect.top() + y * side);
        let filled = |points: Vec<egui::Pos2>| painter.add(egui::Shape::convex_polygon(points, colour, Stroke::NONE));
        let bar = |from: egui::Pos2, to: egui::Pos2| painter.rect_filled(Rect::from_two_pos(from, to), CornerRadius::same(1), colour);
        let line = Stroke::new((side / 9.0).max(1.0), colour);
        match self {
            Sign::Play => {
                filled(vec![at(0.2, 0.1), at(0.9, 0.5), at(0.2, 0.9)]);
            }
            Sign::Pause => {
                bar(at(0.18, 0.12), at(0.42, 0.88));
                bar(at(0.58, 0.12), at(0.82, 0.88));
            }
            Sign::Start => {
                bar(at(0.12, 0.12), at(0.28, 0.88));
                filled(vec![at(0.9, 0.1), at(0.32, 0.5), at(0.9, 0.9)]);
            }
            Sign::Sequence => {
                bar(at(0.05, 0.2), at(0.6, 0.42));
                bar(at(0.68, 0.2), at(0.95, 0.42));
                bar(at(0.05, 0.58), at(0.35, 0.8));
                bar(at(0.43, 0.58), at(0.95, 0.8));
            }
            Sign::Movie => {
                painter.rect_stroke(Rect::from_two_pos(at(0.06, 0.16), at(0.94, 0.84)), CornerRadius::same(2), line, StrokeKind::Inside);
                filled(vec![at(0.38, 0.32), at(0.7, 0.5), at(0.38, 0.68)]);
            }
            Sign::Sound => {
                for (x, tall) in [(0.14, 0.3), (0.32, 0.7), (0.5, 0.95), (0.68, 0.5), (0.86, 0.25)] {
                    painter.line_segment([at(x, 0.5 - tall / 2.0), at(x, 0.5 + tall / 2.0)], line);
                }
            }
            Sign::Group => {
                for (x, y) in [(0.06, 0.1), (0.54, 0.1), (0.06, 0.56), (0.54, 0.56)] {
                    painter.rect_stroke(Rect::from_two_pos(at(x, y), at(x + 0.4, y + 0.34)), CornerRadius::same(1), line, StrokeKind::Inside);
                }
            }
            Sign::Star => {
                let middle = at(0.5, 0.54);
                let point = |index: usize| {
                    let reach = if index.is_multiple_of(2) { 0.5 } else { 0.21 } * side;
                    let angle = std::f32::consts::PI * (index as f32 / 5.0 - 0.5);
                    middle + vec2(angle.cos(), angle.sin()) * reach
                };
                // A star is not convex: it is drawn as five points around a middle.
                for tip in (0..10).step_by(2) {
                    filled(vec![point((tip + 9) % 10), point(tip), point(tip + 1), middle]);
                }
            }
        }
    }

    /// Shows the sign as a mark in a row of text; pointing at it says what it stands for.
    fn show(self, ui: &mut Ui) -> egui::Response {
        let side = ui.text_style_height(&egui::TextStyle::Body) * 0.8;
        let (rect, response) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
        self.paint(ui.painter(), rect, ui.visuals().weak_text_color());
        response.on_hover_text(self.name())
    }

    /// Shows the sign as a button.
    fn button(self, ui: &mut Ui, hint: &str) -> egui::Response {
        let side = ui.spacing().interact_size.y;
        let (rect, response) = ui.allocate_exact_size(vec2(side + 6.0, side), Sense::click());
        let visuals = ui.style().interact(&response);
        ui.painter().rect_filled(rect, visuals.corner_radius, visuals.weak_bg_fill);
        self.paint(ui.painter(), rect.shrink(5.0), visuals.fg_stroke.color);
        response.on_hover_text(hint)
    }
}

/// A time as hours, minutes, seconds and frames, for frames that long.
fn clock(time: Tick, frame: Tick) -> String {
    let frames = if frame.0 > 0 { time.0.max(0) / frame.0 } else { 0 };
    let each = if frame.0 > 0 { (Tick::from_seconds_f64(1.0).0 as f64 / frame.0 as f64).round().max(1.0) as i128 } else { 1 };
    let (seconds, over) = (frames as i128 / each, frames as i128 % each);
    format!("{:02}:{:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60, over)
}

/// What a menu, a button or a key can ask the window to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Open,
    Save,
    SaveAs,
    AddMedia,
    ReadTimeline,
    WriteTimeline,
    ReadCaptions,
    WriteCaptions,
    ExportMovie,
    ExportStill,
    Undo,
    Redo,
    Cut,
    Delete,
    Lift,
    RemoveMarked,
    MarkFrom,
    MarkTo,
    Unmark,
    Marker,
    Play,
    ToStart,
    Append,
    Insert,
    Overwrite,
    Fit,
    AttachAbove,
    AttachBelow,
    Title,
    HoldFrame,
    AddTake,
    Loudness,
}

impl Act {
    /// The act as a menu and a button name it.
    fn name(self) -> &'static str {
        match self {
            Act::Open => "Open…",
            Act::Save => "Save",
            Act::SaveAs => "Save as…",
            Act::AddMedia => "Add media…",
            Act::ReadTimeline => "Read timeline…",
            Act::WriteTimeline => "Write timeline…",
            Act::ReadCaptions => "Read captions…",
            Act::WriteCaptions => "Write captions…",
            Act::ExportMovie => "Export movie…",
            Act::ExportStill => "Export still…",
            Act::Undo => "Undo",
            Act::Redo => "Redo",
            Act::Cut => "Cut at playhead",
            Act::Delete => "Delete",
            Act::Lift => "Lift",
            Act::RemoveMarked => "Remove marked",
            Act::MarkFrom => "Mark from",
            Act::MarkTo => "Mark to",
            Act::Unmark => "Unmark",
            Act::Marker => "Add marker",
            Act::Play => "Play or pause",
            Act::ToStart => "To start",
            Act::Append => "Append",
            Act::Insert => "Insert",
            Act::Overwrite => "Overwrite",
            Act::Fit => "Fit",
            Act::AttachAbove => "Attach above",
            Act::AttachBelow => "Attach below",
            Act::Title => "Title",
            Act::HoldFrame => "Hold frame",
            Act::AddTake => "Add as take",
            Act::Loudness => "Loudness",
        }
    }

    /// What the act does, in a sentence.
    fn hint(self) -> &'static str {
        match self {
            Act::Open => "Open a library file",
            Act::Save => "Save the library to its file",
            Act::SaveAs => "Choose where to save the library",
            Act::AddMedia => "Choose files to add to the selected event. Files dropped on the window are added too",
            Act::ReadTimeline => "Read an OpenTimelineIO, FCPXML, XMEML or edit decision list file as a new sequence",
            Act::WriteTimeline => "Choose where to write the sequence as a timeline document",
            Act::ReadCaptions => "Read a caption file as the sequence's captions, in place of those it has",
            Act::WriteCaptions => "Write the sequence's captions as a caption file",
            Act::ExportMovie => {
                "Write the sequence as an H.264 movie with AAC sound, or its sound alone. Only the marked stretch, when one is marked"
            }
            Act::ExportStill => "Write the frame at the playhead as a PNG picture",
            Act::Undo => "Take the last change back",
            Act::Redo => "Make the change that was taken back again",
            Act::Cut => "Cut everything playing at the playhead in two",
            Act::Delete => "Remove the node and close the space",
            Act::Lift => "Remove the node and leave a gap",
            Act::RemoveMarked => "Take the marked stretch away and close up",
            Act::MarkFrom => "Mark a stretch of the sequence from the playhead",
            Act::MarkTo => "Mark a stretch of the sequence up to the playhead",
            Act::Unmark => "Forget the marked stretch",
            Act::Marker => "Put a marker at the playhead",
            Act::Play => "Play the sequence from the playhead, or stop",
            Act::ToStart => "Move the playhead to the start and stop",
            Act::Append => "Put the selected media at the end of the spine",
            Act::Insert => "Put the selected media in at the playhead; what follows moves later",
            Act::Overwrite => "Put the selected media over the spine at the playhead; nothing moves",
            Act::Fit => "Put the selected media over the marked stretch, faster or slower so that all of it plays there; nothing moves",
            Act::AttachAbove => "Attach the selected media above the spine at the playhead",
            Act::AttachBelow => "Attach the selected media below the spine at the playhead",
            Act::Title => "Attach two seconds of text at the playhead",
            Act::HoldFrame => "Hold the frame at the playhead for two seconds, in silence; what follows moves later. Trim it to the length wanted",
            Act::AddTake => "Keep the selected media as another take of the selected node, to switch to in its settings",
            Act::Loudness => "Measure how loud the sequence is, heard whole: LUFS, its highest peak and its range",
        }
    }

    /// The keys that ask for the act, where it has any.
    fn keys(self) -> Option<egui::KeyboardShortcut> {
        use egui::{Key, Modifiers};
        let (modifiers, key) = match self {
            Act::Save => (Modifiers::COMMAND, Key::S),
            Act::Undo => (Modifiers::COMMAND, Key::Z),
            Act::Redo => (Modifiers::COMMAND | Modifiers::SHIFT, Key::Z),
            Act::Cut => (Modifiers::COMMAND, Key::B),
            Act::Delete | Act::RemoveMarked => (Modifiers::NONE, Key::Delete),
            Act::Lift => (Modifiers::SHIFT, Key::Delete),
            Act::MarkFrom => (Modifiers::NONE, Key::I),
            Act::MarkTo => (Modifiers::NONE, Key::O),
            Act::Unmark => (Modifiers::NONE, Key::U),
            Act::Marker => (Modifiers::NONE, Key::M),
            Act::Play => (Modifiers::NONE, Key::Space),
            Act::ToStart => (Modifiers::NONE, Key::Home),
            _ => return None,
        };
        Some(egui::KeyboardShortcut::new(modifiers, key))
    }
}

const MOVIES: [(&str, Quality, u32); 4] = [
    ("Full size", Quality::Good, 1),
    ("Full size, best", Quality::Best, 1),
    ("Half size", Quality::Good, 2),
    ("Quarter size, small", Quality::Small, 4),
];

/// A drag of a node in the timeline. The edit is made when the pointer lets go, so it is one step to undo.
#[derive(Clone, Copy)]
struct Drag {
    id: NodeId,
    grip: Grip,
    /// Where in the sequence the pointer took hold.
    from: Tick,
    /// Alt was held as the drag began: an edge rolls the cut it is at, and the rest slips the media inside the node.
    other: bool,
}

/// The part of a node the pointer took hold of.
#[derive(Clone, Copy, PartialEq)]
enum Grip {
    /// Its first edge: dragging trims the start.
    Start,
    /// Its last edge: dragging trims the end.
    End,
    /// The rest: dragging moves the node.
    Body,
}

/// How near an edge, in points, the pointer takes hold of the edge and not the node.
const EDGE: f32 = 5.0;

/// A frame of a sequence: the sequence as it was, the time, and how wide the frame may be.
#[derive(Clone, PartialEq)]
struct Wanted {
    sequence: Sequence,
    time: Tick,
    wide: u32,
    /// Whether media with a proxy shows that.
    proxies: bool,
}

impl Wanted {
    fn is(&self, sequence: &Sequence, time: Tick, wide: u32, proxies: bool) -> bool {
        self.time == time && self.wide == wide && self.proxies == proxies && self.sequence == *sequence
    }
}

/// A frame to make: of a sequence in an event, and the window to wake when it is made.
type Ask = (Event, Wanted, egui::Context);
/// A frame that was made.
type Made = (Wanted, cutcraft_render::Frame);

/// What the preview shows. Its frames are made on a thread of their own, so the window answers while a slow frame
/// is on its way; the thread ends when the viewer is dropped.
#[derive(Default)]
struct Viewer {
    /// Where frames are asked for and come back, once the first has been asked for.
    maker: Option<(mpsc::Sender<Ask>, mpsc::Receiver<Made>)>,
    /// The frame asked for last, until it comes.
    coming: Option<Wanted>,
    /// The frame on screen, with what it is a frame of.
    shown: Option<(Wanted, egui::TextureHandle, Vec<String>)>,
    /// The waveform of the frame on screen, while the scope is open.
    scope: Option<egui::TextureHandle>,
    /// Whether media shows its own file even where it has a proxy.
    originals: bool,
}

/// The part of media that goes into a sequence when none has been marked: a sequence whole, and of other media the
/// first two seconds.
fn unmarked(asset: &Asset, whole: Tick) -> (Tick, Tick) {
    (Tick::ZERO, if asset.sequence.is_some() { whole } else { whole.min(Tick::from_seconds_f64(2.0)) })
}

/// A way of looking at the levels and colours of the frame at the playhead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Waveform,
    Parade,
    Histogram,
    Vectorscope,
}

impl Scope {
    const ALL: [Scope; 4] = [Scope::Waveform, Scope::Parade, Scope::Histogram, Scope::Vectorscope];

    fn name(self) -> &'static str {
        match self {
            Scope::Waveform => "Waveform",
            Scope::Parade => "Parade",
            Scope::Histogram => "Histogram",
            Scope::Vectorscope => "Vectorscope",
        }
    }

    /// How to read it.
    fn key(self) -> &'static str {
        match self {
            Scope::Waveform => "Waveform: red, green and blue, none at the bottom to full at the top",
            Scope::Parade => "Parade: red, then green, then blue, each across the frame, none at the bottom to full at the top",
            Scope::Histogram => "Histogram: how much of the frame is at each level, dark at the left to light at the right",
            Scope::Vectorscope => "Vectorscope: colours out from grey at the middle, further out the stronger",
        }
    }

    /// The scope of a frame as a picture, its colours already multiplied by its alpha.
    fn picture(self, frame: &cutcraft_render::Frame) -> (usize, usize, Vec<u8>) {
        const COLOURS: [[f32; 3]; 3] = [[1.0, 0.3, 0.3], [0.3, 1.0, 0.3], [0.4, 0.5, 1.0]];
        let signal = craft_scopes::Signal::from_rgba8_max(frame.width as usize, frame.height as usize, &frame.rgba, 256, 256);
        let params = craft_scopes::Params::default();
        match self {
            Scope::Waveform => {
                let wave = craft_scopes::waveform(&signal, craft_scopes::WaveformType::Rgb, &params);
                let layers: Vec<_> = wave.traces.iter().zip(COLOURS).collect();
                craft_scopes::paint::grids(&layers, craft_scopes::paint::waveform_reference(wave.per_column), 1.0)
            }
            Scope::Parade => {
                // Each colour's trace, painted alone, one beside the next.
                let wave = craft_scopes::parade(&signal, craft_scopes::ParadeType::Rgb, &params);
                let reference = craft_scopes::paint::waveform_reference(wave.per_column);
                let parts: Vec<_> = wave.traces.iter().zip(COLOURS).map(|layer| craft_scopes::paint::grids(&[layer], reference, 1.0)).collect();
                let height = parts.iter().map(|(_, height, _)| *height).min().unwrap_or(0);
                let width = parts.iter().map(|(width, _, _)| *width).sum();
                let mut pixels = Vec::with_capacity(width * height * 4);
                for row in 0..height {
                    for (part, _, part_pixels) in &parts {
                        pixels.extend_from_slice(&part_pixels[row * part * 4..(row + 1) * part * 4]);
                    }
                }
                (width, height, pixels)
            }
            Scope::Histogram => {
                // A column for each level; each colour's bar as tall as its share of the fullest level, on a scale
                // that keeps small shares in sight.
                let histogram = craft_scopes::histogram(&signal, &params);
                let channels = [&histogram.r, &histogram.g, &histogram.b];
                let width = channels.iter().map(|channel| channel.len()).min().unwrap_or(0);
                let height = 128usize;
                let most = channels.iter().flat_map(|channel| channel.iter()).copied().max().unwrap_or(0).max(1);
                let tall = |count: u32| ((f64::from(count) / f64::from(most)).sqrt() * height as f64).round() as usize;
                let mut pixels = vec![0u8; width * height * 4];
                for column in 0..width {
                    for (channel, colour) in channels.iter().zip(COLOURS) {
                        for up in 0..tall(channel[column]).min(height) {
                            let at = ((height - 1 - up) * width + column) * 4;
                            for (index, part) in colour.iter().enumerate() {
                                pixels[at + index] = pixels[at + index].saturating_add((part * 150.0) as u8);
                            }
                            pixels[at + 3] = 255;
                        }
                    }
                }
                (width, height, pixels)
            }
            Scope::Vectorscope => craft_scopes::paint::vectorscope(&craft_scopes::vectorscope_yuv(&signal, &params), [1.0; 3], 1.0, true),
        }
    }
}

impl Viewer {
    /// Asks for the frame of `sequence` at `time`, unless it is the one asked for last. Frames asked for before it
    /// that have not been started are not made.
    fn want(&mut self, event: &Event, sequence: &Sequence, time: Tick, wide: u32, context: &egui::Context) {
        let proxies = !self.originals;
        if self.coming.as_ref().is_some_and(|coming| coming.is(sequence, time, wide, proxies)) {
            return;
        }
        let (asks, _) = self.maker.get_or_insert_with(|| {
            let (asks, asked) = mpsc::channel::<Ask>();
            let (made, frames) = mpsc::channel();
            std::thread::spawn(move || {
                // Frames are kept once made, up to this many bytes of picture.
                let mut cache = crate::cache::Cache::new(512 << 20);
                loop {
                    // With nothing asked for, the frames likely to be asked for next are made.
                    let mut ask = match asked.try_recv() {
                        Ok(ask) => ask,
                        Err(mpsc::TryRecvError::Disconnected) => break,
                        Err(mpsc::TryRecvError::Empty) if cache.ahead() => continue,
                        Err(mpsc::TryRecvError::Empty) => match asked.recv() {
                            Ok(ask) => ask,
                            Err(_) => break,
                        },
                    };
                    // Only the newest frame asked for is worth making.
                    while let Ok(newer) = asked.try_recv() {
                        ask = newer;
                    }
                    let (event, wanted, context) = ask;
                    let frame = cache.frame(&event, &wanted.sequence, wanted.time, wanted.wide, wanted.proxies);
                    if made.send((wanted, frame)).is_err() {
                        break;
                    }
                    context.request_repaint();
                }
            });
            (asks, frames)
        });
        let wanted = Wanted { sequence: sequence.clone(), time, wide, proxies };
        if asks.send((event.clone(), wanted.clone(), context.clone())).is_ok() {
            self.coming = Some(wanted);
        }
    }

    /// The newest frame that has come since the last call.
    fn take(&mut self) -> Option<Made> {
        let (_, frames) = self.maker.as_ref()?;
        let newest = frames.try_iter().last()?;
        if self.coming.as_ref() == Some(&newest.0) {
            self.coming = None;
        }
        Some(newest)
    }
}

/// A movie being written on another thread.
struct Exporting {
    /// The media of an event the movie is to be the proxy of, when it is one.
    proxy_of: Option<(usize, AssetId)>,
    path: String,
    /// Frames done and frames in all, then how it ended.
    news: std::sync::mpsc::Receiver<ExportNews>,
    done: u64,
    of: u64,
}

enum ExportNews {
    Progress(u64, u64),
    Ended(Result<cutcraft_render::Exported, cutcraft_render::ExportError>),
}

/// What plays at the playhead, for the preview.
struct Playing {
    /// One line for each node playing, top lane first.
    lines: Vec<String>,
}

impl CutCraft {
    pub fn open(path: Option<PathBuf>) -> CutCraft {
        let mut status = String::new();
        let mut library = None;
        if let Some(path) = &path {
            match read_library(path) {
                Ok(read) => library = Some(read),
                Err(error) => status = format!("{}: {error}", path.display()),
            }
        }
        let library = library.unwrap_or_else(|| {
            let mut library = Library::new("Untitled");
            let mut event = Event::new("Event 1");
            event.sequences.push(Sequence::new("Sequence 1", Format::default()));
            library.events.push(event);
            library
        });
        CutCraft {
            document: Document::new(library),
            path: path.map(|path| path.display().to_string()).unwrap_or_default(),
            exchange: String::new(),
            at: SequenceRef::default(),
            asset: None,
            node: None,
            playhead: Tick::ZERO,
            zoom: 60.0,
            status,
            media_path: String::new(),
            running: false,
            speaker: None,
            silent: None,
            drag: None,
            movie_path: String::new(),
            movie_kind: 0,
            exporting: None,
            measuring: None,
            viewer: Viewer::default(),
            marked: Default::default(),
            find: String::new(),
            hide_rejected: false,
            keywords: None,
            grouping: Vec::new(),
            range: None,
            glances: Default::default(),
            skimming: false,
            posing: false,
            typing: false,
            skim: None,
            scope: None,
            choosers: Dialogs::new(Wake::none()),
        }
    }

    /// Shows the library in the file at `path` in place of this one, unless this one has changes not yet saved.
    fn open_library(&mut self, path: &std::path::Path) {
        if self.document.is_dirty() {
            self.status = format!("{} was not opened: save this library first, or undo its changes.", path.display());
            return;
        }
        match read_library(path) {
            Ok(library) => {
                let mut opened = CutCraft::open(None);
                opened.document = Document::new(library);
                opened.path = path.display().to_string();
                opened.status = format!("Opened {}", path.display());
                opened.choosers = std::mem::replace(&mut self.choosers, Dialogs::new(Wake::none()));
                *self = opened;
            }
            Err(error) => self.status = format!("{}: {error}", path.display()),
        }
    }

    /// A file the user chose or dropped on the window: a library is opened, anything else is added as media.
    fn take_file(&mut self, path: &std::path::Path) {
        if path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("cutcraft")) {
            self.open_library(path);
        } else {
            self.add_media_at(&path.display().to_string());
        }
    }

    /// Takes the files dropped on the window and the answers of the file choosers, and shows a chooser that waits.
    fn files(&mut self, ui: &mut Ui) {
        let dropped: Vec<PathBuf> = ui.input(|input| input.raw.dropped_files.iter().map(|file| file.path().to_path_buf()).collect());
        for path in dropped {
            self.take_file(&path);
        }
        self.choosers.show_pending(None::<&NoWindow>);
        for (choice, answer) in self.choosers.take_answers() {
            match (choice, answer) {
                (_, Answer::Paths(paths)) => {
                    for path in paths {
                        match choice {
                            Choice::Library => self.open_library(&path),
                            Choice::Media => self.add_media_at(&path.display().to_string()),
                            Choice::SaveLibrary => {
                                self.path = ending_in(&path, &["cutcraft"], "cutcraft");
                                self.save();
                            }
                            Choice::Timeline => {
                                self.exchange = ending_in(&path, &["fcpxml", "otio", "xml", "edl"], "otio");
                                self.export();
                            }
                            Choice::Movie => {
                                self.movie_path = ending_in(&path, &["mp4", "wav"], "mp4");
                                self.export_movie();
                            }
                            Choice::Still => self.write_still(&ending_in(&path, &["png"], "png")),
                            Choice::ReadTimeline => {
                                self.exchange = path.display().to_string();
                                self.import();
                            }
                            Choice::Relink => self.relink(&path),
                            Choice::Look => self.add_look(&path),
                            Choice::Proxy => self.make_proxy(ending_in(&path, &["mp4"], "mp4")),
                            Choice::Captions => self.read_captions(&path),
                            Choice::WriteCaptions => self.write_captions(&ending_in(&path, &cutcraft_doc::captions::endings(), "srt")),
                        }
                    }
                }
                (_, Answer::Unavailable(why)) => {
                    self.typing = true;
                    self.status = format!("No file chooser could be shown ({why}). Type the file's name in the row under the menus instead.");
                }
                _ => {}
            }
        }
        if self.choosers.is_open() || self.choosers.queued() > 0 {
            // No one wakes the window when a chooser answers, so it looks again soon.
            ui.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    fn sequence(&self) -> Option<&Sequence> {
        self.document.library().sequence(self.at)
    }

    fn edit(&mut self, edit: Edit) {
        self.status = match self.document.edit(self.at, edit) {
            Ok(()) => String::new(),
            Err(error) => error.to_string(),
        };
        if self.node.is_some_and(|id| self.sequence().is_none_or(|sequence| sequence.node(id).is_none())) {
            self.node = None;
        }
    }

    /// A node of the selected media, two seconds long or the media's length when shorter.
    /// Makes the sequence at `at` media of its event, and selects that media.
    fn nest(&mut self, at: SequenceRef) {
        let made = self.document.change(|library| {
            let id = library.take_asset_id();
            library.events.get_mut(at.event)?.media_of_sequence(at.sequence, id)
        });
        if let Some(id) = made {
            self.asset = Some(id);
            self.status = "The sequence is on the shelf as media: open another sequence and append it.".into();
        }
    }

    fn node_of_selected_media(&mut self) -> Option<Node> {
        let event = self.document.library().events.get(self.at.event)?;
        let Some(asset) = self.asset.and_then(|id| event.asset(id)) else {
            self.status = "Select media on the shelf first.".into();
            return None;
        };
        if asset.sequence == Some(self.at.sequence) {
            self.status = "A sequence cannot be put inside itself.".into();
            return None;
        }
        let whole = event.media_lengths().get(&asset.id).copied().unwrap_or(asset.duration);
        let (from, to) = self.marked.get(&asset.id).copied().unwrap_or_else(|| unmarked(asset, whole));
        let (from, to) = (from.clamp(Tick::ZERO, whole), to.clamp(Tick::ZERO, whole));
        if to <= from {
            self.status = format!("{} is empty, or the part marked of it is.", asset.name);
            return None;
        }
        Some(Node::new(asset.name.clone(), Content::Media { asset: asset.id, source_in: from }, to - from))
    }

    fn add_media_at(&mut self, path: &str) {
        let path = path.trim().to_string();
        let facts = match cutcraft_media::probe(std::path::Path::new(&path)) {
            Ok(facts) => facts,
            Err(error) => {
                self.status = format!("{path}: {error}");
                return;
            }
        };
        let event = self.at.event;
        let name = std::path::Path::new(&path).file_name().and_then(|name| name.to_str()).unwrap_or(&path).to_string();
        let added = self.document.change(|library| {
            let id = library.take_asset_id();
            let into = library.events.get_mut(event)?;
            into.assets.push(Asset {
                id,
                name: name.clone(),
                path: Some(path.clone()),
                duration: facts.duration,
                video: facts.picture.map(|(width, height, rate)| VideoInfo { width, height, rate }),
                audio: facts.sound.map(|(sample_rate, channels)| AudioInfo { sample_rate, channels }),
                keywords: Vec::new(),
                rating: Default::default(),
                sequence: None,
                angles: Vec::new(),
                proxy: None,
            });
            Some(id)
        });
        self.status = match added {
            Some(id) => {
                self.asset = Some(id);
                format!("Added {name} ({:.2} s)", facts.duration.seconds())
            }
            None => "Select an event first.".into(),
        };
    }

    /// What plays at the playhead.
    fn playing(&self) -> Playing {
        let mut playing = Playing { lines: Vec::new() };
        let Some(sequence) = self.sequence() else { return playing };
        let mut nodes: Vec<_> = sequence
            .placed()
            .into_iter()
            .filter(|placed| {
                !placed.node.is_gap() && placed.node.enabled && self.playhead >= placed.start && self.playhead < placed.start + placed.node.duration
            })
            .collect();
        nodes.sort_by_key(|placed| -placed.lane);
        for placed in nodes {
            let lane = if placed.lane == 0 { "spine".to_string() } else { format!("lane {:+}", placed.lane) };
            match &placed.node.content {
                Content::Title { text } => playing.lines.push(format!("{lane}: “{text}”")),
                _ => playing.lines.push(format!("{lane}: {}", placed.node.name)),
            }
        }
        playing
    }

    /// Starts writing the sequence to the movie file named in the top bar, on another thread.
    fn export_movie(&mut self) {
        let path = self.movie_path.trim().to_string();
        if cutcraft_render::written_as(std::path::Path::new(&path)).is_none() {
            self.status = "Type a file name that ends in .mp4 for a movie, or in .wav for the sound alone.".into();
            return;
        }
        let library = self.document.library();
        let (Some(event), Some(sequence)) = (library.events.get(self.at.event).cloned(), library.sequence(self.at).cloned()) else { return };
        let (_, quality, divide) = MOVIES[self.movie_kind.min(MOVIES.len() - 1)];
        // A marked stretch is what is written; with none, all of the sequence.
        let (from, until) = self.range.map_or((Tick::ZERO, None), |(from, until)| (from, Some(until)));
        let delivery = Delivery { wide: Some(sequence.format.width / divide), quality, from, until };
        let (send, news) = std::sync::mpsc::channel();
        let to = path.clone();
        std::thread::spawn(move || {
            let progress = send.clone();
            // A window that has gone stops the export.
            let ended = cutcraft_render::export_as(&event, &sequence, std::path::Path::new(&to), delivery, |done, of| {
                progress.send(ExportNews::Progress(done, of)).is_ok()
            });
            let _ = send.send(ExportNews::Ended(ended));
        });
        self.exporting = Some(Exporting { proxy_of: None, path, news, done: 0, of: 0 });
    }

    /// Starts measuring how loud the sequence is, heard whole, on a thread of its own.
    fn measure_loudness(&mut self, context: &egui::Context) {
        let library = self.document.library();
        let (Some(event), Some(sequence)) = (library.events.get(self.at.event).cloned(), library.sequence(self.at).cloned()) else { return };
        let (send, answer) = std::sync::mpsc::channel();
        let context = context.clone();
        self.status = format!("Measuring how loud \"{}\" is…", sequence.name);
        self.measuring = Some((sequence.name.clone(), answer));
        std::thread::spawn(move || {
            let _ = send.send(cutcraft_render::loudness(&event, &sequence, |_, _| true));
            context.request_repaint();
        });
    }

    /// Takes the loudness that was being measured, once it has come, and says it in the status line.
    fn follow_loudness(&mut self) {
        let Some((name, answer)) = &self.measuring else { return };
        match answer.try_recv() {
            Ok(Some(loudness)) => {
                let notes: String = loudness.notes.iter().map(|note| format!(" Not heard: {note}.")).collect();
                self.status = format!("\"{name}\" is {}.{notes}", loudness.said());
                self.measuring = None;
            }
            Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.status = "The loudness was not measured.".into();
                self.measuring = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }

    /// Takes the news of a movie being written and says how it is going in the status line.
    fn follow_export(&mut self, ui: &mut Ui) {
        let Some(exporting) = &mut self.exporting else { return };
        let mut ended = None;
        for news in exporting.news.try_iter() {
            match news {
                ExportNews::Progress(done, of) => (exporting.done, exporting.of) = (done, of),
                ExportNews::Ended(result) => ended = Some(result),
            }
        }
        match ended {
            None => {
                self.status = format!("Writing {}: frame {} of {}", exporting.path, exporting.done, exporting.of);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }
            Some(Ok(done)) => {
                let notes: Vec<String> = done.notes.iter().map(|(note, frames)| format!("{note} ({frames} frames)")).collect();
                let notes = if notes.is_empty() { String::new() } else { format!(" — {}", notes.join("; ")) };
                self.status = format!("Wrote {}: {}{notes}", exporting.path, done.said());
                if let Some((event, id)) = exporting.proxy_of {
                    let path = exporting.path.clone();
                    let set =
                        self.document.change(|library| library.events.get_mut(event).is_some_and(|event| event.set_proxy(id, Some(path.clone()))));
                    self.status =
                        if set { format!("The preview now shows the proxy {path}") } else { "The media the proxy was for has gone.".into() };
                }
                self.exporting = None;
            }
            Some(Err(error)) => {
                self.status = format!("{}: {error}", exporting.path);
                self.exporting = None;
            }
        }
    }

    fn save(&mut self) {
        if self.path.trim().is_empty() {
            self.status = "Type a file name to save to, such as film.cutcraft.".into();
            return;
        }
        let written =
            self.document.library().to_json().map_err(|error| error.to_string()).and_then(|text| {
                craft_atomic::atomic_write(std::path::Path::new(self.path.trim()), text.as_bytes()).map_err(|error| error.to_string())
            });
        self.status = match written {
            Ok(()) => {
                self.document.mark_saved();
                format!("Saved {}", self.path.trim())
            }
            Err(error) => format!("Not saved: {error}"),
        };
    }

    /// Writes the frame at the playhead, at the sequence's size, as a PNG file.
    fn write_still(&mut self, path: &str) {
        let library = self.document.library();
        let (Some(event), Some(sequence)) = (library.events.get(self.at.event), library.sequence(self.at)) else { return };
        let frame = Renderer::new().frame(event, sequence, self.playhead);
        let written = cutcraft_render::png(&frame)
            .and_then(|png| craft_atomic::atomic_write(std::path::Path::new(path), &png).map_err(|error| error.to_string()));
        self.status = match written {
            Ok(()) if frame.notes.is_empty() => format!("Wrote {path}: {}x{}", frame.width, frame.height),
            Ok(()) => format!("Wrote {path}: {}x{} — not shown: {}", frame.width, frame.height, frame.notes.join("; ")),
            Err(error) => format!("Not written: {error}"),
        };
    }

    fn exchange_format(&mut self) -> Option<TimelineDocument> {
        let format = std::path::Path::new(self.exchange.trim())
            .extension()
            .and_then(|extension| extension.to_str())
            .and_then(TimelineDocument::from_extension);
        if format.is_none() {
            self.status = "Type a file name that ends in .otio, .fcpxml, .xml or .edl.".into();
        }
        format
    }

    fn import(&mut self) {
        let Some(format) = self.exchange_format() else { return };
        let path = self.exchange.trim().to_string();
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.status = format!("{path}: {error}");
                return;
            }
        };
        let text = craft_timeline::decode_text(&bytes);
        let mut report = Report::default();
        let name = std::path::Path::new(&path).file_stem().and_then(|stem| stem.to_str()).unwrap_or("Imported").to_string();
        let read = self.document.change(|library| {
            interchange::read(&text, format, &name, library, &mut report).map(|event| {
                library.events.push(event);
                library.events.len() - 1
            })
        });
        self.status = match read {
            Ok(event) => {
                self.at = SequenceRef { event, sequence: 0 };
                self.node = None;
                format!("Read {path}{}", notes(&report))
            }
            Err(error) => format!("{path}: {error}"),
        };
    }

    fn export(&mut self) {
        let Some(format) = self.exchange_format() else { return };
        let path = self.exchange.trim().to_string();
        let library = self.document.library();
        let (Some(event), Some(sequence)) = (library.events.get(self.at.event), library.sequence(self.at)) else { return };
        let mut report = Report::default();
        let written = interchange::write(event, sequence, format, &mut report)
            .map_err(|error| error.to_string())
            .and_then(|text| craft_atomic::atomic_write(std::path::Path::new(&path), text.as_bytes()).map_err(|error| error.to_string()));
        self.status = match written {
            Ok(()) => format!("Wrote {path}{}", notes(&report)),
            Err(error) => format!("Not written: {error}"),
        };
    }

    /// The menus, with the library's name at their end; and under them, when asked for, the row where file names
    /// are typed, for where no file chooser can be shown.
    fn top_bar(&mut self, ui: &mut Ui) {
        use Act::*;
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                self.menu(ui, &[Some(Open), Some(Save), Some(SaveAs), None, Some(AddMedia), Some(ReadTimeline), Some(ReadCaptions), None]);
                self.menu(ui, &[Some(ExportMovie), Some(ExportStill), Some(WriteTimeline), Some(WriteCaptions)]);
                ui.menu_button("Movie size", |ui| {
                    for (index, (name, _, _)) in MOVIES.iter().enumerate() {
                        if ui.radio_value(&mut self.movie_kind, index, *name).clicked() {
                            ui.close();
                        }
                    }
                });
            });
            ui.menu_button("Edit", |ui| {
                self.menu(ui, &[Some(Undo), Some(Redo), None, Some(Cut), Some(Delete), Some(Lift), None, Some(RemoveMarked)]);
            });
            ui.menu_button("Mark", |ui| self.menu(ui, &[Some(MarkFrom), Some(MarkTo), Some(Unmark), None, Some(Marker)]));
            ui.menu_button("Sequence", |ui| {
                self.menu(ui, &[Some(Append), Some(Insert), Some(Overwrite), Some(Fit), None, Some(AttachAbove), Some(AttachBelow), Some(Title)]);
                self.menu(ui, &[None, Some(HoldFrame), Some(AddTake), None, Some(Loudness)]);
            });
            ui.menu_button("View", |ui| {
                self.menu(ui, &[Some(Play), Some(ToStart), None]);
                let before = self.scope;
                ui.menu_button("Scope", |ui| {
                    let mut chosen = ui.radio_value(&mut self.scope, None, "None").clicked();
                    for kind in Scope::ALL {
                        chosen |= ui.radio_value(&mut self.scope, Some(kind), kind.name()).on_hover_text(kind.key()).clicked();
                    }
                    if chosen {
                        ui.close();
                    }
                });
                if self.scope != before {
                    // The frame on screen is asked for again, to draw its waveform or to let it go.
                    (self.viewer.shown, self.viewer.coming, self.viewer.scope) = (None, None, None);
                }
                ui.checkbox(&mut self.skimming, "Skim")
                    .on_hover_text("Show the frame under the pointer while it is over the sequence, without moving the playhead");
                ui.checkbox(&mut self.viewer.originals, "Originals").on_hover_text("Show media's own files in the preview even where it has a proxy");
                ui.separator();
                ui.checkbox(&mut self.typing, "Type file names")
                    .on_hover_text("Show a row to type file names in, for where no file chooser can be shown");
            });
            // The library's name at the far end, with a dot while it has changes that are not saved.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let name = std::path::Path::new(self.path.trim()).file_stem().and_then(|name| name.to_str()).unwrap_or("").to_string();
                let name = if name.is_empty() { "Not saved yet".to_string() } else { name };
                let title = if self.document.is_dirty() { format!("{name} •") } else { name };
                ui.label(egui::RichText::new(title).weak()).on_hover_text(match self.path.trim() {
                    "" => "This library has no file yet".to_string(),
                    path => path.to_string(),
                });
            });
        });
        if self.typing {
            self.typed_names(ui);
        }
    }

    /// The acts of one menu, with their keys; `None` is a line between them.
    fn menu(&mut self, ui: &mut Ui, acts: &[Option<Act>]) {
        for act in acts {
            let Some(act) = *act else {
                ui.separator();
                continue;
            };
            let mut button = egui::Button::new(act.name());
            if let Some(keys) = act.keys() {
                button = button.shortcut_text(ui.ctx().format_shortcut(&keys));
            }
            if ui.add_enabled(self.can(act), button).on_hover_text(act.hint()).clicked() {
                self.act(act, ui.ctx());
                ui.close();
            }
        }
    }

    /// Whether an act can be done now.
    fn can(&self, act: Act) -> bool {
        match act {
            Act::Undo => self.document.can_undo(),
            Act::Redo => self.document.can_redo(),
            Act::Delete | Act::Lift | Act::AddTake => self.node.is_some(),
            Act::Fit | Act::RemoveMarked | Act::Unmark => self.range.is_some(),
            Act::ExportMovie => self.exporting.is_none(),
            Act::Loudness => self.measuring.is_none(),
            Act::WriteCaptions => self.sequence().is_some_and(|sequence| !sequence.captions.is_empty()),
            _ => true,
        }
    }

    /// Does what a menu, a button or a key asks for.
    fn act(&mut self, act: Act, context: &egui::Context) {
        let library = ("CutCraft library", ["cutcraft"]);
        let captions = cutcraft_doc::captions::endings();
        match act {
            Act::Open => self.choosers.ask(FileDialog::open().title("Open a library").filter(library.0, &library.1), Choice::Library),
            Act::Save if self.path.trim().is_empty() => self.act(Act::SaveAs, context),
            Act::Save => self.save(),
            Act::SaveAs => self.choosers.ask(FileDialog::save().title("Save the library").filter(library.0, &library.1), Choice::SaveLibrary),
            Act::AddMedia => self.choosers.ask(FileDialog::open_many().title("Add media").filter("Media", &MEDIA_FILES), Choice::Media),
            Act::ReadTimeline => {
                let dialog = FileDialog::open().title("Read a timeline document").filter("Timeline documents", &["otio", "fcpxml", "xml", "edl"]);
                self.choosers.ask(dialog, Choice::ReadTimeline);
            }
            Act::WriteTimeline => {
                let dialog = FileDialog::save()
                    .title("Write a timeline document")
                    .filter("OpenTimelineIO", &["otio"])
                    .filter("FCPXML", &["fcpxml"])
                    .filter("XMEML", &["xml"])
                    .filter("Edit decision list", &["edl"]);
                self.choosers.ask(dialog, Choice::Timeline);
            }
            Act::ReadCaptions => self.choosers.ask(FileDialog::open().title("Read captions").filter("Caption files", &captions), Choice::Captions),
            Act::WriteCaptions => {
                let dialog = FileDialog::save()
                    .title("Write captions")
                    .filter("SubRip", &["srt"])
                    .filter("WebVTT", &["vtt"])
                    .filter("Caption files", &captions);
                self.choosers.ask(dialog, Choice::WriteCaptions);
            }
            Act::ExportMovie => {
                let dialog = FileDialog::save().title("Write a movie").filter("MP4 movie", &["mp4"]).filter("WAV sound", &["wav"]);
                self.choosers.ask(dialog, Choice::Movie);
            }
            Act::ExportStill => self.choosers.ask(FileDialog::save().title("Write a still picture").filter("PNG picture", &["png"]), Choice::Still),
            Act::Undo => {
                self.document.undo();
            }
            Act::Redo => {
                self.document.redo();
            }
            Act::Cut => self.edit(Edit::Cut { at: self.playhead, all: true }),
            Act::Delete => {
                if let Some(id) = self.node {
                    self.edit(Edit::Delete { id });
                }
            }
            Act::Lift => {
                if let Some(id) = self.node {
                    self.edit(Edit::Lift { id });
                }
            }
            Act::RemoveMarked => {
                if let Some((from, until)) = self.range.take() {
                    self.edit(Edit::RemoveRange { from, until, close: true });
                }
            }
            Act::MarkFrom => self.mark_range(Some(self.playhead), None),
            Act::MarkTo => self.mark_range(None, Some(self.playhead)),
            Act::Unmark => self.range = None,
            Act::Marker => self.mark(),
            Act::Play => self.running = !self.running,
            Act::ToStart => (self.playhead, self.running) = (Tick::ZERO, false),
            Act::Append | Act::Insert | Act::Overwrite | Act::Fit | Act::AttachAbove | Act::AttachBelow | Act::AddTake => {
                let Some(node) = self.node_of_selected_media() else { return };
                let at = self.playhead;
                match (act, self.range, self.node) {
                    (Act::Append, ..) => self.edit(Edit::Append { node }),
                    (Act::Insert, ..) => self.edit(Edit::Insert { at, node }),
                    (Act::Overwrite, ..) => self.edit(Edit::Overwrite { at, node }),
                    (Act::Fit, Some((from, until)), _) => self.edit(Edit::Fit { from, until, node }),
                    (Act::AttachAbove, ..) => self.edit(Edit::Attach { at, lane: 1, node }),
                    (Act::AttachBelow, ..) => self.edit(Edit::Attach { at, lane: -1, node }),
                    (Act::AddTake, _, Some(id)) => self.edit(Edit::AddTake { id, take: Take { name: node.name, content: node.content } }),
                    _ => {}
                }
            }
            Act::Title => {
                let node = Node::new("Title", Content::Title { text: "Title".into() }, Tick::from_seconds_f64(2.0));
                self.edit(Edit::Attach { at: self.playhead, lane: 2, node });
            }
            Act::HoldFrame => self.edit(Edit::Freeze { at: self.playhead, duration: Tick::from_seconds_f64(2.0) }),
            Act::Loudness => self.measure_loudness(context),
        }
    }

    /// The row where file names are typed in place of choosing them.
    fn typed_names(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Library file");
            ui.add(egui::TextEdit::singleline(&mut self.path).desired_width(170.0).hint_text("film.cutcraft"));
            if ui.button("Save").clicked() {
                self.save();
            }
            ui.separator();
            ui.label("Timeline document");
            ui.add(egui::TextEdit::singleline(&mut self.exchange).desired_width(170.0).hint_text("cut.otio, .fcpxml, .xml or .edl"));
            if ui.button("Read").clicked() {
                self.import();
            }
            if ui.button("Write").clicked() {
                self.export();
            }
            ui.separator();
            ui.label("Movie");
            ui.add(egui::TextEdit::singleline(&mut self.movie_path).desired_width(120.0).hint_text("cut.mp4 or cut.wav"));
            if ui.add_enabled(self.exporting.is_none(), egui::Button::new("Export")).clicked() {
                self.export_movie();
            }
        });
    }

    /// Starts writing a smaller movie of the chosen media to `path`, for the preview to show in its place.
    fn make_proxy(&mut self, path: String) {
        let (Some(id), at) = (self.asset, self.at.event) else {
            self.status = "Choose the media on the shelf first.".into();
            return;
        };
        let Some(event) = self.document.library().events.get(at).cloned() else { return };
        let (send, news) = std::sync::mpsc::channel();
        let to = path.clone();
        std::thread::spawn(move || {
            let progress = send.clone();
            // A proxy is 640 pixels wide at most: small enough to play easily, large enough to cut by.
            let ended = cutcraft_render::make_proxy(&event, id, std::path::Path::new(&to), 640, |done, of| {
                progress.send(ExportNews::Progress(done, of)).is_ok()
            });
            let _ = send.send(ExportNews::Ended(ended));
        });
        self.exporting = Some(Exporting { proxy_of: Some((at, id)), path, news, done: 0, of: 0 });
    }

    /// Reads the look-up table file at `path`, keeps it in the event as a colour look, and puts the selected node
    /// through it.
    fn add_look(&mut self, path: &std::path::Path) {
        let file_name = path.file_name().and_then(|name| name.to_str()).unwrap_or("");
        let read = std::fs::read(path).map_err(|error| error.to_string()).and_then(|bytes| cutcraft_doc::looks::read(file_name, &bytes));
        let (title, size, data) = match read {
            Ok(read) => read,
            Err(why) => {
                self.status = format!("{}: {why}", path.display());
                return;
            }
        };
        let stem = path.file_stem().and_then(|stem| stem.to_str()).unwrap_or("Look");
        let name = if title.trim().is_empty() { stem.to_string() } else { title };
        let event = self.at.event;
        let added = self.document.change(|library| library.events.get_mut(event)?.add_look(&name, size, data));
        let Some(look) = added else {
            self.status = format!("{}: not a table CutCraft can keep", path.display());
            return;
        };
        self.status = format!("Added the colour look {name}");
        if let Some((id, colour)) = self.node.and_then(|id| Some((id, self.sequence()?.node(id)?.colour))) {
            self.edit(Edit::SetColour { id, colour: cutcraft_doc::Colour { look: Some(look), ..colour } });
        }
    }

    /// Reads the caption file at `path` as the sequence's captions, in place of those it has.
    fn read_captions(&mut self, path: &std::path::Path) {
        let read = std::fs::read(path)
            .map_err(|error| error.to_string())
            .and_then(|bytes| cutcraft_doc::captions::read(&bytes, path.extension().and_then(|ending| ending.to_str())));
        match read {
            Ok((captions, notes)) => {
                let count = captions.len();
                self.edit(Edit::SetCaptions { captions });
                let notes: String = notes.iter().map(|note| format!(" Note: {note}.")).collect();
                self.status = format!("{count} captions read from {}.{notes}", path.display());
            }
            Err(why) => self.status = format!("{}: {why}", path.display()),
        }
    }

    /// Writes the sequence's captions as the caption file at `path`, of the kind its name ends in.
    fn write_captions(&mut self, path: &str) {
        let Some(sequence) = self.sequence() else { return };
        let file = std::path::Path::new(path);
        let ending = file.extension().and_then(|ending| ending.to_str()).unwrap_or("");
        let written = if sequence.captions.is_empty() {
            Err("the sequence has no captions".to_string())
        } else {
            cutcraft_doc::captions::write(&sequence.captions, ending, sequence.format.rate)
                .and_then(|bytes| craft_atomic::atomic_write(file, &bytes).map_err(|error| error.to_string()))
        };
        self.status = match written {
            Ok(()) => format!("Wrote {path}"),
            Err(why) => format!("Not written: {why}"),
        };
    }

    /// Points the chosen media at the file at `path`, if that file can stand in for it.
    fn relink(&mut self, path: &std::path::Path) {
        let (Some(id), event) = (self.asset, self.at.event) else {
            self.status = "Choose the media on the shelf first.".into();
            return;
        };
        let facts = match cutcraft_media::probe(path) {
            Ok(facts) => facts,
            Err(error) => {
                self.status = format!("{}: {error}", path.display());
                return;
            }
        };
        let video = facts.picture.map(|(width, height, rate)| VideoInfo { width, height, rate });
        let audio = facts.sound.map(|(sample_rate, channels)| AudioInfo { sample_rate, channels });
        let file = path.display().to_string();
        let done = self.document.change(|library| match library.events.get_mut(event) {
            Some(event) => event.relink(id, file.clone(), facts.duration, video, audio),
            None => Err("Select an event first.".to_string()),
        });
        self.status = match done {
            Ok(()) => format!("The media is now {file}"),
            Err(why) => format!("Not changed: {why}"),
        };
    }

    /// Groups the media picked on the shelf as angles, each from its start, and chooses the group.
    fn group(&mut self, event: usize, by_sound: bool) {
        let mut offsets = vec![0.0; self.grouping.len()];
        if by_sound {
            // Each one's file is read whole and heard against the first: the window waits while it is.
            let library = self.document.library();
            let files: Option<Vec<&str>> =
                self.grouping.iter().map(|id| library.events.get(event)?.asset(*id).filter(|asset| asset.audio.is_some())?.path.as_deref()).collect();
            let found = match files {
                Some(files) => cutcraft_media::files_lined_up(&files.iter().map(std::path::Path::new).collect::<Vec<_>>()),
                None => Err("each must have a file with sound".to_string()),
            };
            match found {
                Ok(found) => offsets = found,
                Err(why) => {
                    self.status = format!("Not lined up by sound: {why}. Group them, and set where each starts by hand.");
                    return;
                }
            }
        }
        let angles = self.grouping.iter().zip(&offsets).map(|(asset, offset)| Angle { asset: *asset, offset: Tick::from_seconds_f64(*offset) });
        let angles: Vec<Angle> = angles.collect();
        let made = self.document.change(|library| {
            let id = library.take_asset_id();
            let into = library.events.get_mut(event)?;
            let name = format!("Angles {}", into.assets.iter().filter(|asset| !asset.angles.is_empty()).count() + 1);
            into.group_media(id, &name, angles)
        });
        match made {
            Some(id) => {
                self.asset = Some(id);
                self.grouping.clear();
                self.status = if by_sound {
                    let starts: Vec<String> = offsets.iter().map(|offset| format!("{offset:.2} s")).collect();
                    format!("Grouped, lined up by sound: the angles start {} into their media.", starts.join(", "))
                } else {
                    "Grouped. Set where each angle starts to line them up; a node on the group chooses its angle in its settings.".into()
                };
            }
            None => self.status = "Those could not be grouped: each must be media of this event, and not itself a group.".into(),
        }
    }

    fn shelf(&mut self, ui: &mut Ui) {
        ui.heading("Shelf");
        if ui.button("New event").clicked() {
            self.document.change(|library| {
                let name = format!("Event {}", library.events.len() + 1);
                library.events.push(Event::new(name));
            });
        }
        if ui.button("Add media…").on_hover_text("Choose files to add to the selected event. Files dropped on the window are added too.").clicked()
        {
            self.choosers.ask(FileDialog::open_many().title("Add media").filter("Media", &MEDIA_FILES), Choice::Media);
        }
        if self.typing {
            ui.add(egui::TextEdit::singleline(&mut self.media_path).hint_text("clip.mp4, still.png or sound.wav"));
            if ui.button("Add media file").on_hover_text("Read the named file and add it to the selected event").clicked() {
                let path = self.media_path.clone();
                self.add_media_at(&path);
            }
        }
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.find).desired_width(110.0).hint_text("Find media"))
                .on_hover_text("Lists only the media with these words in its name or keywords");
            ui.checkbox(&mut self.hide_rejected, "Hide rejected");
        });
        // The selected event's kept searches: one click makes a search again.
        let at = self.at.event;
        let kept: Vec<String> = self.document.library().events.get(at).map(|event| event.searches.clone()).unwrap_or_default();
        ui.horizontal_wrapped(|ui| {
            let typed = self.find.split_whitespace().collect::<Vec<_>>().join(" ");
            let new = !typed.is_empty() && !kept.iter().any(|have| have.to_lowercase() == typed.to_lowercase());
            if ui
                .add_enabled(new, egui::Button::new("Keep search").small())
                .on_hover_text("Keep these words with the selected event, to search for them again")
                .clicked()
            {
                self.document.change(|library| library.events.get_mut(at).is_some_and(|event| event.keep_search(&typed)));
            }
            for search in &kept {
                if ui
                    .selectable_label(typed.to_lowercase() == search.to_lowercase(), format!("“{search}”"))
                    .on_hover_text("Search for these words again")
                    .clicked()
                {
                    self.find = search.clone();
                }
                if ui.small_button("×").on_hover_text(format!("Forget the search for {search}")).clicked() {
                    self.document.change(|library| library.events.get_mut(at).is_some_and(|event| event.forget_search(search)));
                }
            }
        });
        let library = self.document.library().clone();
        let mut nested: Option<SequenceRef> = None;
        let mut sorted: Option<Sorting> = None;
        let mut lined_up: Option<(usize, AssetId, usize, Tick)> = None;
        let mut grouped: Option<(usize, bool)> = None;
        let mut forgotten: Option<(usize, AssetId)> = None;
        let mut hidden = 0;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (event_index, event) in library.events.iter().enumerate() {
                let lengths = event.media_lengths();
                egui::CollapsingHeader::new(&event.name).id_salt(("event", event_index)).default_open(true).show(ui, |ui| {
                    for (index, sequence) in event.sequences.iter().enumerate() {
                        let here = SequenceRef { event: event_index, sequence: index };
                        ui.horizontal(|ui| {
                            Sign::Sequence.show(ui);
                            if ui.selectable_label(self.at == here, &sequence.name).clicked() {
                                self.at = here;
                                self.node = None;
                                self.playhead = Tick::ZERO;
                            }
                            let nest = ui.small_button("as media").on_hover_text("Use this sequence as media in the event's other sequences");
                            if nest.clicked() {
                                nested = Some(here);
                            }
                        });
                    }
                    for asset in &event.assets {
                        let kind = if asset.sequence.is_some() {
                            Sign::Sequence
                        } else if !asset.angles.is_empty() {
                            Sign::Group
                        } else if asset.video.is_some() {
                            Sign::Movie
                        } else {
                            Sign::Sound
                        };
                        let chosen = self.at.event == event_index && self.asset == Some(asset.id);
                        if !asset.found_by(&self.find) || (self.hide_rejected && asset.rating == Rating::Rejected) {
                            hidden += 1;
                            continue;
                        }
                        // Used as media of the event's other sequences, a sequence is said to be so in words.
                        let nested = if asset.sequence.is_some() { "in " } else { "" };
                        let length = lengths.get(&asset.id).copied().unwrap_or(asset.duration).seconds();
                        // Media of its own, not a sequence or a group, that has no file yet: said in words, not by colour.
                        let of_a_file = asset.sequence.is_none() && asset.angles.is_empty();
                        let no_file = if of_a_file && asset.path.is_none() { "  (no file)" } else { "" };
                        ui.horizontal(|ui| {
                            kind.show(ui);
                            let rejected = if asset.rating == Rating::Rejected { "  (rejected)" } else { "" };
                            if ui.selectable_label(chosen, format!("{nested}{}  {length:.1} s{no_file}{rejected}", asset.name)).clicked() {
                                self.asset = Some(asset.id);
                            }
                            if asset.rating == Rating::Favorite {
                                Sign::Star.show(ui);
                            }
                        });
                        if chosen && of_a_file {
                            let find = ui.small_button("Find file…").on_hover_text(match &asset.path {
                                Some(path) => format!("Now {path}. Choose the file this media is now: one that was moved, or a better copy"),
                                None => "Choose the file this media is".to_string(),
                            });
                            if find.clicked() {
                                self.choosers.ask(FileDialog::open().title("Find the media's file").filter("Media", &MEDIA_FILES), Choice::Relink);
                            }
                        }
                        if chosen && of_a_file && asset.video.is_some() && asset.path.is_some() {
                            ui.horizontal(|ui| {
                                let make = ui.add_enabled(self.exporting.is_none(), egui::Button::new("Make proxy…").small());
                                if make.on_hover_text("Write a smaller movie of this media for the preview to show in its place. What is written as a movie always comes from the media's own file").clicked() {
                                    self.choosers.ask(FileDialog::save().title("Write a proxy").filter("MP4 movie", &["mp4"]), Choice::Proxy);
                                }
                                if asset.proxy.is_some() {
                                    ui.label("has a proxy");
                                    if ui.small_button("Forget it").on_hover_text("Show the media's own file again. The proxy's file is left where it is").clicked() {
                                        forgotten = Some((event_index, asset.id));
                                    }
                                }
                            });
                        }
                        if chosen {
                            ui.horizontal(|ui| {
                                let mut rating = asset.rating;
                                for (name, value) in [("Favourite", Rating::Favorite), ("Rejected", Rating::Rejected)] {
                                    if ui.selectable_label(rating == value, name).clicked() {
                                        rating = if rating == value { Rating::Unrated } else { value };
                                    }
                                }
                                if rating != asset.rating {
                                    sorted = Some((event_index, asset.id, Some(rating), None));
                                }
                            });
                            // While it is typed in, the text is kept as typed: a comma at its end would otherwise go.
                            let mut words = match &self.keywords {
                                Some((id, words)) if *id == asset.id => words.clone(),
                                _ => asset.keywords.join(", "),
                            };
                            let typed = ui.add(egui::TextEdit::singleline(&mut words).hint_text("Keywords, with commas"));
                            if typed.changed() {
                                sorted = Some((event_index, asset.id, None, Some(Asset::keywords_of(&words))));
                                self.keywords = Some((asset.id, words));
                            } else if !typed.has_focus() && self.keywords.as_ref().is_some_and(|(id, _)| *id == asset.id) {
                                self.keywords = None;
                            }
                            if asset.angles.is_empty() {
                                let pick = ui.add_enabled(!self.grouping.contains(&asset.id), egui::Button::new("+ angle").small());
                                if pick.on_hover_text("Pick this media as one angle of a group to make below").clicked() {
                                    self.grouping.push(asset.id);
                                }
                            }
                            // Each angle of a group, with how far into its media the group starts: what lines them up.
                            for (index, angle) in asset.angles.iter().enumerate() {
                                let name = event.asset(angle.asset).map_or("?", |media| media.name.as_str());
                                let room = lengths.get(&angle.asset).map_or(0.0, |length| length.seconds());
                                let mut offset = angle.offset.seconds();
                                ui.horizontal(|ui| {
                                    ui.label(format!("{}. {name} from", index + 1));
                                    let drag = egui::DragValue::new(&mut offset).range(0.0..=(room - 0.1).max(0.0)).speed(0.02).suffix(" s");
                                    if ui.add(drag).on_hover_text("How far into this media the group starts").changed() {
                                        lined_up = Some((event_index, asset.id, index, Tick::from_seconds_f64(offset)));
                                    }
                                });
                            }
                            // The part of the chosen media that Append, Insert and the rest put in the sequence.
                            let whole = lengths.get(&asset.id).copied().unwrap_or(asset.duration);
                            let (from, to) = self.marked.get(&asset.id).copied().unwrap_or_else(|| unmarked(asset, whole));
                            let (mut start, mut end) = (from.seconds(), to.seconds());
                            ui.horizontal(|ui| {
                                ui.label("Use from");
                                let first = ui.add(egui::DragValue::new(&mut start).range(0.0..=length).speed(0.05).suffix(" s"));
                                ui.label("to");
                                let last = ui.add(egui::DragValue::new(&mut end).range(0.0..=length).speed(0.05).suffix(" s"));
                                if first.changed() || last.changed() {
                                    let start = start.min(end);
                                    self.marked.insert(asset.id, (Tick::from_seconds_f64(start), Tick::from_seconds_f64(end)));
                                }
                                if ui.small_button("All").on_hover_text("Use all of it").clicked() {
                                    self.marked.insert(asset.id, (Tick::ZERO, whole));
                                }
                            });
                        }
                    }
                    let picked: Vec<&Asset> = self.grouping.iter().filter_map(|id| event.asset(*id)).collect();
                    if !picked.is_empty() && self.at.event == event_index {
                        let names: Vec<&str> = picked.iter().map(|asset| asset.name.as_str()).collect();
                        ui.horizontal_wrapped(|ui| {
                            ui.label(format!("Angles: {}", names.join(", ")));
                            if ui.small_button("Group").on_hover_text("Make media of these as angles of one moment").clicked() {
                                grouped = Some((event_index, false));
                            }
                            let by_sound = ui.small_button("Group by sound");
                            if by_sound
                                .on_hover_text("Group them, lined up by what their sound has in common. The window waits while they are heard")
                                .clicked()
                            {
                                grouped = Some((event_index, true));
                            }
                            if ui.small_button("Clear").clicked() {
                                self.grouping.clear();
                            }
                        });
                    }
                    if ui.small_button("New sequence").clicked() {
                        self.document.change(|library| {
                            if let Some(event) = library.events.get_mut(event_index) {
                                let name = format!("Sequence {}", event.sequences.len() + 1);
                                event.sequences.push(Sequence::new(name, Format::default()));
                            }
                        });
                    }
                });
            }
            if hidden > 0 {
                ui.weak(format!("{hidden} not listed: not found, or rejected"));
            }
        });
        if let Some(at) = nested {
            self.nest(at);
        }
        if let Some((event, id, angle, offset)) = lined_up {
            self.document.change(|library| {
                let angle =
                    library.events.get_mut(event).and_then(|event| event.assets.iter_mut().find(|asset| asset.id == id)?.angles.get_mut(angle));
                if let Some(angle) = angle {
                    angle.offset = offset;
                }
            });
        }
        if let Some((event, id)) = forgotten {
            self.document.change(|library| library.events.get_mut(event).is_some_and(|event| event.set_proxy(id, None)));
        }
        if let Some((event, by_sound)) = grouped {
            self.group(event, by_sound);
        }
        if let Some((event, id, rating, keywords)) = sorted {
            self.document.change(|library| {
                if let Some(event) = library.events.get_mut(event) {
                    event.sort_media(id, rating, keywords);
                }
            });
        }
    }

    fn inspector(&mut self, ui: &mut Ui) {
        ui.heading("Node");
        let Some(node) = self.node.and_then(|id| self.sequence().and_then(|sequence| sequence.node(id))).cloned() else {
            ui.label("Select a node in the sequence to change it.");
            return;
        };
        let id = node.id;
        let mut name = node.name.clone();
        ui.label("Name");
        if ui.text_edit_singleline(&mut name).changed() {
            self.edit(Edit::Rename { id, name });
        }
        // Grouped angles: which one the node shows, and which it sounds.
        let angles: Vec<String> = {
            let event = self.document.library().events.get(self.at.event);
            let group = match &node.content {
                Content::Media { asset, .. } => event.and_then(|event| event.asset(*asset)),
                _ => None,
            };
            let name = |angle: &Angle| event.and_then(|event| event.asset(angle.asset)).map_or("?".to_string(), |media| media.name.clone());
            group.map(|group| group.angles.iter().map(name).collect()).unwrap_or_default()
        };
        // What each angle shows at the playhead, to the second: the file to read it from and the time in it.
        let views: Vec<Option<(String, Tick)>> = {
            let library = self.document.library();
            let (event, sequence) = (library.events.get(self.at.event), library.sequence(self.at));
            let start = sequence.and_then(|sequence| sequence.placed().into_iter().find(|placed| placed.node.id == id).map(|placed| placed.start));
            let frame = sequence.map_or(Tick::ZERO, |sequence| sequence.format.rate.frame_duration());
            let view = |index: usize| {
                let (Content::Media { asset, source_in }, Some(start)) = (&node.content, start) else { return None };
                let (media, later) = event?.played(*asset, index)?;
                let played = (self.playhead - start).clamp(Tick::ZERO, node.duration);
                media.video?;
                Some((media.path.clone()?, *source_in + later + node.media_at(played, frame)))
            };
            (0..angles.len()).map(view).collect()
        };
        if !angles.is_empty() {
            let (mut angle, mut sound) = (node.angle, node.sound_angle);
            ui.horizontal_wrapped(|ui| {
                ui.label("Angle");
                for (index, name) in angles.iter().enumerate() {
                    let label = format!("{}. {name}", index + 1);
                    // Side by side, each angle as it is at the playhead, once its picture has been read.
                    let picture = views.get(index).cloned().flatten().and_then(|(path, at)| self.glances.picture(&path, at, ui.ctx()));
                    let chosen = match picture {
                        Some(picture) => {
                            let size = picture.size_vec2() * (54.0 / picture.size_vec2().y.max(1.0));
                            let image = egui::Image::new((picture.id(), size));
                            ui.add(egui::Button::image_and_text(image, label).selected(angle == index)).clicked()
                        }
                        None => ui.selectable_label(angle == index, label).clicked(),
                    };
                    if chosen {
                        angle = index;
                    }
                }
            });
            let heard = |sound: Option<usize>| match sound {
                None => "the angle shown".to_string(),
                Some(index) => format!("{}. {}", index + 1, angles.get(index).map_or("?", String::as_str)),
            };
            egui::ComboBox::from_id_salt("cutcraft sound angle").selected_text(format!("Sound of {}", heard(sound))).show_ui(ui, |ui| {
                for choice in std::iter::once(None).chain((0..angles.len()).map(Some)) {
                    ui.selectable_value(&mut sound, choice, heard(choice));
                }
            });
            if (angle, sound) != (node.angle, node.sound_angle) {
                self.edit(Edit::SetAngle { id, angle, sound });
            }
        }
        if let Content::Title { text } = &node.content {
            let mut text = text.clone();
            ui.label("Text");
            if ui.text_edit_multiline(&mut text).changed() {
                self.edit(Edit::SetTitle { id, text });
            }
            let mut style = node.style;
            ui.horizontal_wrapped(|ui| {
                let mut changed = ui.color_edit_button_srgb(&mut style.colour).on_hover_text("The colour of the letters").changed();
                for (align, name) in [(Align::Left, "Left"), (Align::Centre, "Centre"), (Align::Right, "Right")] {
                    changed |= ui.selectable_value(&mut style.align, align, name).changed();
                }
                // Small, beside the rest: the inspector is short of height.
                for (value, name, hint) in [
                    (&mut style.outline, "Outline", "How thick the dark line around the letters is, none to 1"),
                    (&mut style.shadow, "Shadow", "How dark the soft shadow below and to the right of the letters is, none to 1"),
                ] {
                    ui.label(name);
                    changed |= ui.add(egui::DragValue::new(value).range(0.0..=1.0).speed(0.01).fixed_decimals(2)).on_hover_text(hint).changed();
                }
                if changed {
                    self.edit(Edit::SetTitleStyle { id, style });
                }
            });
            if ui.add(egui::Slider::new(&mut style.backing, 0.0..=1.0).text("Plate")).on_hover_text("A dark plate behind the letters").changed() {
                self.edit(Edit::SetTitleStyle { id, style });
            }
        }
        if !node.takes.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label("Takes");
                let _ = ui.selectable_label(true, &node.name);
                for (take, other) in node.takes.iter().enumerate() {
                    if ui.selectable_label(false, &other.name).on_hover_text("Show this take here instead").clicked() {
                        self.edit(Edit::ChooseTake { id, take });
                    }
                    if ui.small_button("×").on_hover_text(format!("Remove the take {}", other.name)).clicked() {
                        self.edit(Edit::RemoveTake { id, take });
                    }
                }
            });
        }
        let mut enabled = node.enabled;
        if ui.checkbox(&mut enabled, "Plays").changed() {
            self.edit(Edit::SetEnabled { id, enabled });
        }
        // With keyframes or levels, the sliders show the node at the playhead and change what is kept there.
        let offset = self.sequence().and_then(|sequence| Some(sequence.format.rate.snap(self.playhead) - sequence.start_of_node(id)?));
        let inside = offset.filter(|offset| *offset >= Tick::ZERO && *offset < node.duration);
        let mut gain_db = node.gain_at(offset.unwrap_or(Tick::ZERO).seconds());
        if ui.add(egui::Slider::new(&mut gain_db, -96.0..=24.0).text("Gain (dB)")).changed() {
            match (node.levels.is_empty(), inside) {
                (true, _) => self.edit(Edit::SetGain { id, gain_db }),
                (false, Some(offset)) => self.edit(Edit::SetLevel { id, level: Level { offset, gain_db } }),
                (false, None) => self.status = "Move the playhead onto the node to change its level there.".into(),
            }
        }
        ui.horizontal_wrapped(|ui| {
            let add = ui.add_enabled(inside.is_some(), egui::Button::new("Add level"));
            let add = add.on_hover_text("Keeps the gain at the playhead. Between levels the sound gets louder or quieter evenly.");
            if let (true, Some(offset)) = (add.clicked(), inside) {
                self.edit(Edit::SetLevel { id, level: Level { offset, gain_db } });
            }
            for level in &node.levels {
                let text = format!("{:.2} s {:+.0} dB ×", level.offset.seconds(), level.gain_db);
                if ui.small_button(text).on_hover_text("Remove this level").clicked() {
                    self.edit(Edit::RemoveLevel { id, offset: level.offset });
                }
            }
        });
        let keyed = !node.keyframes.is_empty();
        let (mut placement, mut opacity) = node.pose_at(offset.unwrap_or(Tick::ZERO));
        let was = (placement, opacity);
        if ui.add(egui::Slider::new(&mut opacity, 0.0..=1.0).text("Opacity")).changed() && !keyed {
            self.edit(Edit::SetOpacity { id, opacity });
        }
        ui.separator();
        ui.label("Picture");
        let mut placed = false;
        placed |= ui.add(egui::Slider::new(&mut placement.x, -1.0..=1.0).text("Across")).changed();
        placed |= ui.add(egui::Slider::new(&mut placement.y, -1.0..=1.0).text("Down")).changed();
        placed |= ui.add(egui::Slider::new(&mut placement.scale, 0.05..=4.0).logarithmic(true).text("Size")).changed();
        placed |= ui.add(egui::Slider::new(&mut placement.rotation, -180.0..=180.0).text("Turn (°)")).changed();
        if placed && !keyed {
            self.edit(Edit::SetPlacement { id, placement });
        }
        if keyed && was != (placement, opacity) {
            match inside {
                Some(offset) => self.edit(Edit::SetKeyframe { id, keyframe: Keyframe { offset, placement, opacity } }),
                None => self.status = "Move the playhead onto the node to change its picture there.".into(),
            }
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Reset picture").on_hover_text("Back to the middle, whole, with no keyframes").clicked() {
                for keyframe in &node.keyframes {
                    self.edit(Edit::RemoveKeyframe { id, offset: keyframe.offset });
                }
                self.edit(Edit::SetPlacement { id, placement: Default::default() });
                self.edit(Edit::SetCrop { id, crop: Default::default() });
            }
            let add = ui.add_enabled(inside.is_some(), egui::Button::new("Add keyframe"));
            let add = add.on_hover_text("Keeps the picture's place, size, angle and opacity at the playhead. Between keyframes the picture moves.");
            if let (true, Some(offset)) = (add.clicked(), inside) {
                self.edit(Edit::SetKeyframe { id, keyframe: Keyframe { offset, placement, opacity } });
            }
            let mut smooth = node.smooth;
            if !node.keyframes.is_empty()
                && ui.checkbox(&mut smooth, "Gently").on_hover_text("Between keyframes the picture starts and stops gently").changed()
            {
                self.edit(Edit::SetSmooth { id, smooth });
            }
            for keyframe in &node.keyframes {
                let remove = ui.small_button(format!("{:.2} s ×", keyframe.offset.seconds())).on_hover_text("Remove this keyframe");
                if remove.clicked() {
                    self.edit(Edit::RemoveKeyframe { id, offset: keyframe.offset });
                }
            }
        });
        egui::CollapsingHeader::new("Crop").show(ui, |ui| {
            let mut crop = node.crop;
            let mut cropped = false;
            cropped |= ui.add(egui::Slider::new(&mut crop.left, 0.0..=0.95).text("Crop left")).changed();
            cropped |= ui.add(egui::Slider::new(&mut crop.right, 0.0..=0.95).text("Crop right")).changed();
            cropped |= ui.add(egui::Slider::new(&mut crop.top, 0.0..=0.95).text("Crop top")).changed();
            cropped |= ui.add(egui::Slider::new(&mut crop.bottom, 0.0..=0.95).text("Crop bottom")).changed();
            if cropped {
                self.edit(Edit::SetCrop { id, crop });
            }
        });
        egui::CollapsingHeader::new("Effects").show(ui, |ui| {
            // Done to the picture in this order, before it is placed.
            let mut effects = node.effects.clone();
            let mut changed = false;
            let mut gone = None;
            for (index, effect) in effects.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(format!("{}. {}", index + 1, effect.name()));
                    if let Effect::Blur { amount } | Effect::Vignette { amount } = effect {
                        changed |= ui.add(egui::Slider::new(amount, 0.0..=1.0)).changed();
                    }
                    if ui.small_button("×").on_hover_text("Take this effect away").clicked() {
                        gone = Some(index);
                    }
                });
                // The effects with more than one setting have them underneath, each a small number with its name.
                let number = |ui: &mut Ui, value: &mut f64, name: &str, range: std::ops::RangeInclusive<f64>, hint: &str| {
                    ui.label(name);
                    ui.add(egui::DragValue::new(value).range(range).speed(0.01).fixed_decimals(2)).on_hover_text(hint).changed()
                };
                match effect {
                    Effect::Key { colour, reach, soft } => {
                        ui.horizontal_wrapped(|ui| {
                            if ui.color_edit_button_srgb(colour).on_hover_text("The colour that is taken away").changed() {
                                changed = true;
                            }
                            changed |= number(ui, reach, "Reach", 0.0..=1.0, "How far from that colour a colour may be and still go");
                            changed |= number(ui, soft, "Soft", 0.0..=1.0, "How gently colours further off than that stay");
                        });
                    }
                    Effect::Mask { square, x, y, width, height, feather, outside } => {
                        ui.horizontal_wrapped(|ui| {
                            changed |= number(ui, x, "Across", -1.0..=1.0, "How far the shape's middle is right of the picture's, in picture widths");
                            changed |= number(ui, y, "Down", -1.0..=1.0, "How far the shape's middle is below the picture's, in picture heights");
                            changed |= number(ui, width, "Width", 0.01..=2.0, "The shape's width, in picture widths");
                            changed |= number(ui, height, "Height", 0.01..=2.0, "The shape's height, in picture heights");
                            changed |= number(ui, feather, "Feather", 0.0..=1.0, "How much of the shape its soft edge takes");
                        });
                        ui.horizontal_wrapped(|ui| {
                            let squared = ui.checkbox(square, "Rectangle").on_hover_text("A rectangle, where otherwise the shape is an oval");
                            let turned = ui.checkbox(outside, "Keep the outside").on_hover_text("Keep what is outside the shape, not what is inside");
                            if squared.changed() || turned.changed() {
                                changed = true;
                            }
                        });
                    }
                    _ => {}
                }
            }
            if let Some(index) = gone {
                effects.remove(index);
                changed = true;
            }
            if effects.len() < Effect::MOST {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Add");
                    let kinds = [
                        Effect::Blur { amount: 0.25 },
                        Effect::Mirror,
                        Effect::Flip,
                        Effect::Invert,
                        Effect::Vignette { amount: 0.5 },
                        Effect::Key { colour: [0, 200, 0], reach: 0.3, soft: 0.1 },
                        Effect::Mask { square: false, x: 0.0, y: 0.0, width: 0.6, height: 0.6, feather: 0.1, outside: false },
                    ];
                    for effect in kinds {
                        if ui.small_button(effect.name()).clicked() {
                            effects.push(effect);
                            changed = true;
                        }
                    }
                });
            }
            if changed {
                self.edit(Edit::SetEffects { id, effects });
            }
        });
        egui::CollapsingHeader::new("Colour").show(ui, |ui| {
            let mut colour = node.colour;
            let mut coloured = false;
            coloured |= ui.add(egui::Slider::new(&mut colour.exposure, -4.0..=4.0).text("Exposure (stops)")).changed();
            coloured |= ui.add(egui::Slider::new(&mut colour.contrast, 0.0..=2.0).text("Contrast")).changed();
            coloured |= ui.add(egui::Slider::new(&mut colour.saturation, 0.0..=2.0).text("Saturation")).changed();
            coloured |= ui.add(egui::Slider::new(&mut colour.warmth, -1.0..=1.0).text("Warmth")).changed();
            // Red, green and blue of the dark, the middle and the light parts of the picture.
            let ranges = [
                ("Shadows", &mut colour.shadows, -0.5..=0.5, "Adds red, green or blue, which shows most in the dark parts"),
                ("Midtones", &mut colour.midtones, 0.25..=4.0, "Lightens or darkens the middle tones of red, green or blue"),
                ("Highlights", &mut colour.highlights, 0.0..=2.0, "Multiplies red, green or blue, which shows most in the light parts"),
            ];
            for (name, values, range, hint) in ranges {
                ui.horizontal(|ui| {
                    ui.label(name).on_hover_text(hint);
                    for (value, channel) in values.iter_mut().zip(["R ", "G ", "B "]) {
                        coloured |= ui.add(egui::DragValue::new(value).range(range.clone()).speed(0.005).prefix(channel)).changed();
                    }
                });
            }
            // The tone curve: five points, none below the one before, and the line through them drawn beside.
            ui.horizontal(|ui| {
                ui.label("Curve").on_hover_text("How light what is black, a quarter, a half and three quarters light, and white becomes");
                let (graph, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
                let visuals = ui.visuals();
                ui.painter().rect_stroke(graph, CornerRadius::ZERO, visuals.widgets.noninteractive.bg_stroke, StrokeKind::Inside);
                let point =
                    |tone: f64| pos2(graph.left() + tone as f32 * graph.width(), graph.bottom() - colour.curved(tone) as f32 * graph.height());
                let line: Vec<egui::Pos2> = (0..=22).map(|step| point(f64::from(step) / 22.0)).collect();
                ui.painter().add(egui::Shape::line(line, Stroke::new(1.5, visuals.text_color())));
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        for index in 0..5 {
                            let low = if index == 0 { 0.0 } else { colour.curve[index - 1] };
                            let high = if index == 4 { 1.0 } else { colour.curve[index + 1] };
                            let name = ["Black", "Quarter", "Half", "Three quarters", "White"][index];
                            let value = egui::DragValue::new(&mut colour.curve[index]).range(low..=high).speed(0.005).fixed_decimals(2);
                            coloured |= ui.add(value).on_hover_text(format!("{name}: how light it becomes, 0 to 1")).changed();
                        }
                    });
                });
            });
            // The event's colour looks: the node is put through one of them, or none, after the settings above.
            let looks: Vec<(u32, String)> = self
                .document
                .library()
                .events
                .get(self.at.event)
                .map(|event| event.looks.iter().map(|look| (look.id, look.name.clone())).collect())
                .unwrap_or_default();
            ui.horizontal_wrapped(|ui| {
                let named = |id: Option<u32>| match id {
                    None => "None".to_string(),
                    Some(id) => {
                        looks.iter().find(|(look, _)| *look == id).map_or_else(|| "A look that is gone".to_string(), |(_, name)| name.clone())
                    }
                };
                egui::ComboBox::from_label("Look").selected_text(named(colour.look)).show_ui(ui, |ui| {
                    coloured |= ui.selectable_value(&mut colour.look, None, "None").changed();
                    for (look, name) in &looks {
                        coloured |= ui.selectable_value(&mut colour.look, Some(*look), name).changed();
                    }
                });
                if ui
                    .small_button("Add look…")
                    .on_hover_text("Keep a look-up table file (.cube, .3dl or .look) in the event as a colour look")
                    .clicked()
                {
                    let dialog = FileDialog::open().title("Add a colour look").filter("Look-up tables", &cutcraft_doc::looks::ENDINGS);
                    self.choosers.ask(dialog, Choice::Look);
                }
            });
            if colour.look.is_some() {
                coloured |= ui.add(egui::Slider::new(&mut colour.look_strength, 0.0..=1.0).text("How much of the look")).changed();
            }
            if coloured {
                self.edit(Edit::SetColour { id, colour });
            }
            if ui.button("Reset colour").clicked() {
                self.edit(Edit::SetColour { id, colour: Default::default() });
            }
        });
        ui.separator();
        ui.label("In and out");
        let length = node.duration.seconds();
        let (mut fade_in, mut fade_out) = (node.fade_in.seconds(), node.fade_out.seconds());
        let mut faded = false;
        faded |= ui.add(egui::Slider::new(&mut fade_in, 0.0..=length).text("Fade in (s)")).changed();
        faded |= ui.add(egui::Slider::new(&mut fade_out, 0.0..=length).text("Fade out (s)")).changed();
        if faded {
            self.edit(Edit::SetFades { id, fade_in: Tick::from_seconds_f64(fade_in), fade_out: Tick::from_seconds_f64(fade_out) });
        }
        let on_spine = self.sequence().is_some_and(|sequence| sequence.spine.iter().skip(1).any(|other| other.id == id));
        if on_spine {
            let mut dissolve = node.dissolve.seconds();
            let mut transition = node.transition;
            egui::ComboBox::from_id_salt("cutcraft transition").selected_text(transition.name()).show_ui(ui, |ui| {
                for kind in Transition::ALL {
                    ui.selectable_value(&mut transition, kind, kind.name());
                }
            });
            if transition != node.transition {
                self.edit(Edit::SetTransition { id, transition });
            }
            let slider = egui::Slider::new(&mut dissolve, 0.0..=4.0).text("Transition in (s)");
            if ui
                .add(slider)
                .on_hover_text("How long this node takes to come in over the one before, centred on the cut. Media needs some to spare past the cut.")
                .changed()
            {
                self.edit(Edit::SetDissolve { id, duration: Tick::from_seconds_f64(dissolve) });
            }
        }
        ui.separator();
        let mut role = node.role.clone();
        ui.label("Role");
        if ui.text_edit_singleline(&mut role).changed() {
            self.edit(Edit::SetRole { id, role });
        }
        if matches!(node.content, Content::Media { .. }) {
            ui.separator();
            let mut speed = node.speed;
            let slider = egui::Slider::new(&mut speed, 0.25..=4.0).logarithmic(true).text("Speed");
            if ui
                .add(slider)
                .on_hover_text("Plays the same media faster or slower, so the node gets shorter or longer. Sound goes higher or lower with it.")
                .changed()
            {
                self.edit(Edit::SetSpeed { id, speed });
            }
            let mut backwards = node.backwards;
            if ui.checkbox(&mut backwards, "Backwards").on_hover_text("Plays the same media from its end to its start, picture and sound").changed() {
                self.edit(Edit::SetBackwards { id, backwards });
            }
            egui::CollapsingHeader::new("Sound shape").id_salt("cutcraft sound shape").show(ui, |ui| {
                let mut tone = node.tone;
                let pan = ui.add(egui::Slider::new(&mut tone.pan, -1.0..=1.0).text("Left – right"));
                let pan = pan.on_hover_text("Where the sound sits: to one side, the other side's sound fades");
                // A cut is off at nothing, and otherwise somewhere a cut of its kind can be.
                let cut = |ui: &mut Ui, hertz: &mut f64, name: &str, range: std::ops::RangeInclusive<f64>, hint: &str| {
                    ui.horizontal(|ui| {
                        let mut on = *hertz > 0.0;
                        let mut changed = ui.checkbox(&mut on, name).on_hover_text(hint).changed();
                        if changed {
                            *hertz = if on { (*range.start() * *range.end()).sqrt().round() } else { 0.0 };
                        }
                        if on {
                            changed |= ui.add(egui::DragValue::new(hertz).range(range).speed(5.0).suffix(" Hz")).changed();
                        }
                        changed
                    })
                    .inner
                };
                let low = cut(ui, &mut tone.low_cut, "Low cut", Tone::LOW_CUTS, "Takes away the sound below this, such as rumble");
                let high = cut(ui, &mut tone.high_cut, "High cut", Tone::HIGH_CUTS, "Takes away the sound above this, such as hiss");
                // More or less of the low, the middle and the high sound, and how far the loud parts are pulled down.
                let mut bands = false;
                for (value, name, hint) in [
                    (&mut tone.bass_db, "Bass (dB)", "More or less of the low sound"),
                    (&mut tone.mid_db, "Middle (dB)", "More or less of the sound in the middle, where voices are clearest"),
                    (&mut tone.treble_db, "Treble (dB)", "More or less of the high sound"),
                ] {
                    bands |= ui.add(egui::Slider::new(value, Tone::BANDS).text(name)).on_hover_text(hint).changed();
                }
                let even = ui.add(egui::Slider::new(&mut tone.even, 0.0..=1.0).text("Even out"));
                let even = even.on_hover_text("Pulls the loud parts down towards the quiet ones. Raise the gain afterwards to make all of it louder");
                if pan.changed() || low || high || bands || even.changed() {
                    self.edit(Edit::SetTone { id, tone });
                }
            });
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if ui.button("Add marker").on_hover_text("Mark the playhead (M)").clicked() {
                self.mark();
            }
        });
        for marker in &node.markers {
            ui.horizontal(|ui| {
                let mut name = marker.name.clone();
                if ui.add(egui::TextEdit::singleline(&mut name).desired_width(120.0).hint_text("Marker")).changed() {
                    self.edit(Edit::AddMarker { id, offset: marker.offset, name });
                }
                let remove = ui.small_button(format!("{:.2} s ×", marker.offset.seconds())).on_hover_text("Remove this marker");
                if remove.clicked() {
                    self.edit(Edit::RemoveMarker { id, offset: marker.offset });
                }
            });
        }
        ui.label(format!("Length {:.2} s", node.duration.seconds()));
        let frame = self.sequence().map_or(Tick(1), |sequence| sequence.format.rate.frame_duration());
        ui.horizontal(|ui| {
            ui.label("Start");
            if ui.small_button("−").clicked() {
                self.edit(Edit::Trim { id, edge: Edge::Start, delta: Tick(-frame.0) });
            }
            if ui.small_button("+").clicked() {
                self.edit(Edit::Trim { id, edge: Edge::Start, delta: frame });
            }
            ui.label("End");
            if ui.small_button("−").clicked() {
                self.edit(Edit::Trim { id, edge: Edge::End, delta: Tick(-frame.0) });
            }
            if ui.small_button("+").clicked() {
                self.edit(Edit::Trim { id, edge: Edge::End, delta: frame });
            }
        });
        if matches!(node.content, Content::Media { .. }) {
            ui.horizontal(|ui| {
                ui.label("Slip");
                if ui.small_button("←").clicked() {
                    self.edit(Edit::Slip { id, delta: Tick(-frame.0) });
                }
                if ui.small_button("→").clicked() {
                    self.edit(Edit::Slip { id, delta: frame });
                }
            });
        }
    }

    fn preview(&mut self, ui: &mut Ui) {
        let whole = ui.available_rect_before_wrap();
        let visuals = ui.visuals().clone();
        ui.painter().rect_filled(whole, CornerRadius::ZERO, visuals.extreme_bg_color);
        // The scope takes the right of the preview while it is open.
        let (rect, beside) = if self.scope.is_some() { whole.split_left_right_at_fraction(0.62) } else { (whole, Rect::NOTHING) };
        if let Some(kind) = self.scope {
            let inner = beside.shrink(8.0);
            ui.painter().rect_stroke(inner, CornerRadius::ZERO, visuals.widgets.noninteractive.bg_stroke, StrokeKind::Inside);
            if let Some(scope) = &self.viewer.scope {
                // A vectorscope is round: it keeps its shape. The others fill the space.
                let side = inner.width().min(inner.height());
                let within = if kind == Scope::Vectorscope { Rect::from_center_size(inner.center(), vec2(side, side)) } else { inner };
                ui.painter().image(scope.id(), within, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
            }
            let key = ui.painter().layout(kind.key().to_string(), FontId::proportional(11.0), visuals.text_color(), inner.width() - 8.0);
            ui.painter().galley(inner.left_top() + vec2(4.0, 4.0), key, visuals.text_color());
        }
        let playing = self.playing();
        let library = self.document.library();
        if let (Some(event), Some(sequence)) = (library.events.get(self.at.event), library.sequence(self.at)) {
            let time = sequence.format.rate.snap(self.skim.unwrap_or(self.playhead));
            // No more pixels than the preview has room for, in steps so that resizing does not render each frame anew.
            let wide = ((rect.width() * ui.ctx().pixels_per_point()) as u32).next_multiple_of(160).clamp(160, 1920);
            if let Some((wanted, frame)) = self.viewer.take() {
                let image = egui::ColorImage::from_rgba_unmultiplied([frame.width as usize, frame.height as usize], &frame.rgba);
                let texture = ui.ctx().load_texture("cutcraft preview", image, egui::TextureOptions::LINEAR);
                self.viewer.scope = self.scope.map(|kind| {
                    let (width, height, pixels) = kind.picture(&frame);
                    let image = egui::ColorImage::from_rgba_premultiplied([width, height], &pixels);
                    ui.ctx().load_texture("cutcraft scope", image, egui::TextureOptions::LINEAR)
                });
                self.viewer.shown = Some((wanted, texture, frame.notes));
            }
            if !self.viewer.shown.as_ref().is_some_and(|(shown, _, _)| shown.is(sequence, time, wide, !self.viewer.originals)) {
                self.viewer.want(event, sequence, time, wide, ui.ctx());
            }
        }
        if let Some((_, texture, notes)) = &self.viewer.shown {
            let size = texture.size_vec2();
            let scale = (rect.width() / size.x).min(rect.height() / size.y);
            let fitted = Rect::from_center_size(rect.center(), size * scale);
            ui.painter().image(texture.id(), fitted, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
            let mut lines = notes.clone();
            if playing.lines.is_empty() {
                lines.push("Nothing plays at the playhead.".into());
            }
            if !lines.is_empty() {
                ui.painter().text(
                    fitted.left_top() + vec2(8.0, 8.0),
                    Align2::LEFT_TOP,
                    lines.join("\n"),
                    FontId::proportional(13.0),
                    egui::Color32::WHITE,
                );
            }
        }
        // The caption at the playhead, in words under the picture whether or not it is drawn into it.
        let caption = self.sequence().and_then(|sequence| cutcraft_doc::captions::at(&sequence.captions, self.skim.unwrap_or(self.playhead)));
        if let Some(caption) = caption {
            let text = format!("caption: “{}”", caption.text.replace('\n', " / "));
            ui.painter().text(rect.left_bottom() + vec2(8.0, -8.0), Align2::LEFT_BOTTOM, text, FontId::proportional(13.0), visuals.text_color());
        }
        // The selected node's picture is taken hold of in the preview: dragged to move it, with Shift to size it and
        // with Alt to turn it. A handle marks its middle.
        let response = ui.allocate_rect(whole, Sense::click_and_drag());
        let held = self.sequence().and_then(|sequence| {
            let placed = sequence.placed().into_iter().find(|placed| Some(placed.node.id) == self.node)?;
            let offset = self.playhead - placed.start;
            let on = offset >= Tick::ZERO && offset < placed.node.duration && !placed.node.is_gap();
            // Where the sequence's frame is in the preview, whether or not a frame of it has come yet.
            let shape = sequence.format.width.max(1) as f32 / sequence.format.height.max(1) as f32;
            let size = if rect.width() / rect.height().max(1.0) > shape {
                vec2(rect.height() * shape, rect.height())
            } else {
                vec2(rect.width(), rect.width() / shape)
            };
            on.then(|| {
                (placed.node.id, offset, placed.node.pose_at(offset), !placed.node.keyframes.is_empty(), Rect::from_center_size(rect.center(), size))
            })
        });
        if let Some((id, offset, (mut placement, opacity), keyed, frame)) = held {
            let middle = frame.center() + vec2(placement.x as f32 * frame.width(), placement.y as f32 * frame.height());
            if frame.contains(middle) {
                let colour = visuals.selection.stroke.color;
                ui.painter().circle_stroke(middle, 6.0, Stroke::new(2.0, colour));
                ui.painter().line_segment([middle - vec2(10.0, 0.0), middle + vec2(10.0, 0.0)], Stroke::new(1.0, colour));
                ui.painter().line_segment([middle - vec2(0.0, 10.0), middle + vec2(0.0, 10.0)], Stroke::new(1.0, colour));
            }
            let moved = response.drag_delta();
            if response.dragged() && moved != egui::Vec2::ZERO {
                let (shift, alt) = ui.input(|input| (input.modifiers.shift, input.modifiers.alt));
                if shift {
                    // Up is larger: the frame's height doubles it.
                    placement.scale = (placement.scale * 2f64.powf(f64::from(-moved.y / frame.height().max(1.0)))).clamp(0.05, 4.0);
                } else if alt {
                    placement.rotation = (placement.rotation + f64::from(moved.x / frame.width().max(1.0)) * 180.0).clamp(-180.0, 180.0);
                } else {
                    placement.x = (placement.x + f64::from(moved.x / frame.width().max(1.0))).clamp(-1.0, 1.0);
                    placement.y = (placement.y + f64::from(moved.y / frame.height().max(1.0))).clamp(-1.0, 1.0);
                }
                let edit = if keyed {
                    Edit::SetKeyframe { id, keyframe: Keyframe { offset, placement, opacity } }
                } else {
                    Edit::SetPlacement { id, placement }
                };
                // All of one drag is one step to undo.
                let done = if self.posing { self.document.edit_more(self.at, edit) } else { self.document.edit(self.at, edit) };
                self.posing |= done.is_ok();
                self.status = match done {
                    Ok(()) => format!(
                        "Picture at {:+.2} across, {:+.2} down, size {:.2}, turned {:.0}°",
                        placement.x, placement.y, placement.scale, placement.rotation
                    ),
                    Err(error) => error.to_string(),
                };
            }
        }
        if !response.dragged() {
            self.posing = false;
        }
    }

    /// Moves the playhead with the clock while playing, and stops at the end.
    fn advance(&mut self, ui: &mut Ui) {
        // Space starts and stops playing, unless a text field has the keys.
        if !ui.ctx().egui_wants_keyboard_input() && ui.input(|input| input.key_pressed(egui::Key::Space)) {
            self.running = !self.running;
        }
        if !self.running {
            self.speaker = None;
            return;
        }
        let library = self.document.library();
        let (Some(event), Some(sequence)) = (library.events.get(self.at.event), library.sequence(self.at)) else {
            self.running = false;
            self.speaker = None;
            return;
        };
        let (end, rate) = (sequence.extent(), sequence.format.rate);
        // A speaker plays the sequence as it was when it started: after an edit, or a move of the playhead, a new one takes over.
        let moved = self.speaker.as_ref().is_some_and(|speaker| (speaker.time() - self.playhead).seconds().abs() > 0.5);
        if self.speaker.as_ref().is_some_and(|speaker| speaker.of != *sequence || moved) {
            self.speaker = None;
        }
        if self.speaker.is_none() && self.silent.is_none() && self.playhead < end {
            match crate::sound::Speaker::play(event, sequence, self.playhead) {
                Ok(speaker) => self.speaker = Some(speaker),
                Err(error) => {
                    self.status = format!("Playing without sound: {error}");
                    self.silent = Some(error);
                }
            }
        }
        let mut finished = false;
        match &self.speaker {
            Some(speaker) => {
                self.playhead = speaker.time();
                finished = speaker.finished();
                if let Some(note) = speaker.notes().first() {
                    self.status = format!("Not heard: {note}");
                }
            }
            None => self.playhead += Tick::from_seconds_f64(f64::from(ui.input(|input| input.stable_dt).min(0.25))),
        }
        if self.playhead >= end || finished {
            self.playhead = rate.snap(end);
            self.running = false;
            self.speaker = None;
        }
        ui.ctx().request_repaint();
    }

    /// The row over the sequence: playing and where the playhead is, the edits made most, and how far in it is zoomed.
    fn tools(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let (play, hint) = if self.running { (Sign::Pause, "Pause (Space)") } else { (Sign::Play, "Play (Space)") };
            if play.button(ui, hint).clicked() {
                self.act(Act::Play, ui.ctx());
            }
            if Sign::Start.button(ui, "To start (Home)").clicked() {
                self.act(Act::ToStart, ui.ctx());
            }
            let rate = self.sequence().map(|sequence| sequence.format.rate);
            let clock = rate.map_or_else(|| format!("{:.2} s", self.playhead.seconds()), |rate| clock(self.playhead, rate.frame_duration()));
            ui.label(egui::RichText::new(clock).monospace().strong()).on_hover_text("Where the playhead is: hours, minutes, seconds and frames");
            // How loud each side is now, as a bar and as a number: 60 dB of room below full.
            if let Some(speaker) = &self.speaker {
                let (left, right) = speaker.levels();
                let loudest = left.max(right);
                let (bars, _) = ui.allocate_exact_size(vec2(90.0, 14.0), Sense::hover());
                ui.painter().rect_filled(bars, CornerRadius::same(2), ui.visuals().extreme_bg_color);
                for (index, level) in [left, right].into_iter().enumerate() {
                    let part = ((20.0 * level.max(1.0e-6).log10() + 60.0) / 60.0).clamp(0.0, 1.0);
                    let top = bars.top() + 2.0 + index as f32 * 6.0;
                    let bar = Rect::from_min_size(pos2(bars.left() + 2.0, top), vec2((bars.width() - 4.0) * part, 4.0));
                    ui.painter().rect_filled(bar, CornerRadius::ZERO, ui.visuals().text_color());
                }
                let reading = if loudest > 1.0e-3 { format!("{:.0} dB", 20.0 * loudest.log10()) } else { "quiet".to_string() };
                ui.label(reading).on_hover_text("The loudest of the sound being heard now, left over right; 0 dB is full");
                ui.ctx().request_repaint();
            }
            ui.separator();
            for act in [Act::Append, Act::Insert, Act::Overwrite, Act::AttachAbove, Act::Title, Act::Cut] {
                let name = if act == Act::Cut { "Cut" } else { act.name() };
                if ui.add_enabled(self.can(act), egui::Button::new(name)).on_hover_text(act.hint()).clicked() {
                    self.act(act, ui.ctx());
                }
            }
            if self.range.is_some() {
                ui.separator();
                for act in [Act::Fit, Act::RemoveMarked, Act::Unmark] {
                    if ui.button(act.name()).on_hover_text(act.hint()).clicked() {
                        self.act(act, ui.ctx());
                    }
                }
            }
            let (count, mut burn) = self.sequence().map_or((0, false), |sequence| (sequence.captions.len(), sequence.burn_captions));
            if count > 0 {
                ui.separator();
                let drawn = ui.checkbox(&mut burn, format!("Draw the {count} captions in the picture"));
                if drawn.on_hover_text("In the preview and in movies and stills that are written").changed() {
                    self.edit(Edit::BurnCaptions { on: burn });
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(egui::Slider::new(&mut self.zoom, 8.0..=400.0).logarithmic(true).show_value(false))
                    .on_hover_text("Zoom: how wide a second is drawn");
                ui.label(egui::RichText::new("Zoom").weak());
            });
        });
    }

    fn timeline(&mut self, ui: &mut Ui) {
        let Some(sequence) = self.sequence().cloned() else {
            ui.label("The event has no sequence. Add one on the shelf.");
            return;
        };
        let event = self.document.library().events.get(self.at.event).cloned();
        self.glances.take(ui.ctx());
        let placed = sequence.placed();
        let top = placed.iter().map(|placed| placed.lane).max().unwrap_or(0).max(1);
        let bottom = placed.iter().map(|placed| placed.lane).min().unwrap_or(0).min(-1);
        let lanes = (top - bottom + 1) as f32;
        let zoom = self.zoom;
        let wide = (sequence.extent().seconds() as f32 + 10.0) * zoom;
        egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
            let (rect, response) = ui.allocate_exact_size(vec2(wide.max(ui.available_width()), RULER + lanes * LANE), Sense::click_and_drag());
            let visuals = ui.visuals().clone();
            let painter = ui.painter_at(rect);
            let x_of = |time: Tick| rect.left() + time.seconds() as f32 * zoom;
            let y_of = |lane: i32| rect.top() + RULER + (top - lane) as f32 * LANE;
            painter.rect_filled(rect, CornerRadius::ZERO, visuals.extreme_bg_color);
            // The spine's lane is set apart from the lanes of what is attached to it.
            let spine = Rect::from_min_size(pos2(rect.left(), y_of(0)), vec2(rect.width(), LANE));
            painter.rect_filled(spine, CornerRadius::ZERO, visuals.faint_bg_color);
            let step = if zoom >= 40.0 {
                1
            } else if zoom >= 12.0 {
                5
            } else {
                30
            };
            let mut second = 0;
            while (second as f32) * zoom < rect.width() {
                let x = rect.left() + second as f32 * zoom;
                painter.line_segment([pos2(x, rect.top()), pos2(x, rect.top() + RULER)], Stroke::new(1.0, visuals.weak_text_color()));
                painter.text(
                    pos2(x + 3.0, rect.top() + 2.0),
                    Align2::LEFT_TOP,
                    format!("{second} s"),
                    FontId::proportional(10.0),
                    visuals.weak_text_color(),
                );
                second += step;
            }
            // The node and the part of it at a place in the timeline. A later node in the list lies over an earlier one.
            let body_of = |placed: &cutcraft_doc::Placed<'_>| {
                Rect::from_min_max(
                    pos2(x_of(placed.start), y_of(placed.lane) + 2.0),
                    pos2(x_of(placed.start + placed.node.duration), y_of(placed.lane) + LANE - 2.0),
                )
            };
            let hit_at = |at: egui::Pos2| {
                placed.iter().rev().find(|placed| body_of(placed).contains(at)).map(|placed| {
                    let body = body_of(placed);
                    // A short node keeps a middle to move it by.
                    let edge = EDGE.min(body.width() / 3.0);
                    let grip = if at.x - body.left() < edge {
                        Grip::Start
                    } else if body.right() - at.x < edge {
                        Grip::End
                    } else {
                        Grip::Body
                    };
                    (placed.node.id, grip)
                })
            };
            let time_at = |x: f32| sequence.format.rate.snap_nearest(Tick::from_seconds_f64(f64::from(((x - rect.left()) / zoom).max(0.0))));
            for placed in &placed {
                let node = placed.node;
                let body = body_of(placed);
                if node.is_gap() {
                    painter.rect_stroke(body, CornerRadius::same(3), Stroke::new(1.0, visuals.weak_text_color()), StrokeKind::Inside);
                    continue;
                }
                let chosen = self.node == Some(node.id);
                let fill = if chosen { visuals.selection.bg_fill } else { visuals.widgets.inactive.bg_fill };
                let fill = if node.enabled { fill } else { fill.gamma_multiply(0.4) };
                painter.rect_filled(body, CornerRadius::same(3), fill);
                let edge = if chosen { visuals.selection.stroke } else { visuals.widgets.inactive.bg_stroke };
                painter.rect_stroke(body, CornerRadius::same(3), edge, StrokeKind::Inside);
                // What a node is shows in a mark as well as in where it sits, not in colour alone.
                let mark = match &node.content {
                    Content::Title { .. } => "T ",
                    _ => "",
                };
                let text = if chosen { visuals.selection.stroke.color } else { visuals.text_color() };
                // What the node's media looks and sounds like: a small picture of where it starts, and its sound's shape.
                let mut name_from = 5.0;
                let file = match (&node.content, &event) {
                    (Content::Media { asset, source_in }, Some(event)) if !node.held || placed.lane >= 0 => {
                        event.played(*asset, node.angle).and_then(|(media, later)| Some((media, media.path.clone()?, *source_in + later)))
                    }
                    _ => None,
                };
                let inside = painter.with_clip_rect(body.shrink(1.0).intersect(ui.clip_rect()));
                if let Some((media, path, source_in)) = &file {
                    let frame = sequence.format.rate.frame_duration();
                    if media.audio.is_some()
                        && !node.held
                        && let Some(shape) = self.glances.peaks(path, ui.ctx())
                    {
                        // One line for each point across the part of the node in view, as tall as the sound is loud there.
                        let view = body.intersect(ui.clip_rect());
                        let (middle, most) = (body.center().y, body.height() / 2.0 - 2.0);
                        let mut x = view.left().floor();
                        while x < view.right() {
                            let played = Tick::from_seconds_f64(f64::from((x - body.left()) / zoom).max(0.0));
                            let at = (*source_in + node.media_at(played, frame)).seconds().max(0.0);
                            let loud = shape.get((at * crate::glance::PER_SECOND as f64) as usize).copied().unwrap_or(0.0);
                            let half = (loud * most).max(0.5);
                            inside.line_segment([pos2(x, middle - half), pos2(x, middle + half)], Stroke::new(1.0, text.gamma_multiply(0.35)));
                            x += 1.0;
                        }
                    }
                    if media.video.is_some() && placed.lane >= 0 {
                        let first = *source_in + node.media_at(Tick::ZERO, frame);
                        if let Some(picture) = self.glances.picture(path, first, ui.ctx()) {
                            let size = picture.size_vec2();
                            let tall = body.height() - 4.0;
                            let wide = (size.x * tall / size.y.max(1.0)).min(body.width() / 2.0);
                            let place = Rect::from_min_size(body.left_top() + vec2(2.0, 2.0), vec2(wide, tall));
                            inside.image(picture.id(), place, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
                            name_from += wide + 2.0;
                        }
                    }
                }
                painter.with_clip_rect(body.shrink(3.0)).text(
                    body.left_center() + vec2(name_from, 0.0),
                    Align2::LEFT_CENTER,
                    // A node at another speed says so after its name.
                    if node.speed == 1.0 { format!("{mark}{}", node.name) } else { format!("{mark}{} ×{}", node.name, node.speed) },
                    FontId::proportional(12.0),
                    text,
                );
                // The levels of a node's sound are a line across it: higher is louder, from 30 decibels under to 12 over.
                if node.levels.len() > 1 {
                    let height = |gain_db: f64| body.bottom() - 2.0 - (body.height() - 4.0) * ((gain_db + 30.0) / 42.0).clamp(0.0, 1.0) as f32;
                    let along = |offset: Tick| body.left() + body.width() * (offset.0 as f32 / node.duration.0.max(1) as f32).clamp(0.0, 1.0);
                    let points: Vec<egui::Pos2> = node.levels.iter().map(|level| pos2(along(level.offset), height(level.gain_db))).collect();
                    painter.add(egui::Shape::line(points, Stroke::new(1.0, text)));
                }
                // A keyframe is a small diamond where it is in the node.
                for keyframe in node.keyframes.iter().filter(|keyframe| keyframe.offset < node.duration) {
                    let x = body.left() + body.width() * (keyframe.offset.0 as f32 / node.duration.0.max(1) as f32);
                    let (centre, half) = (pos2(x, body.bottom() - 6.0), 3.5);
                    let corners = vec![centre + vec2(0.0, -half), centre + vec2(half, 0.0), centre + vec2(0.0, half), centre + vec2(-half, 0.0)];
                    painter.add(egui::Shape::convex_polygon(corners, text, Stroke::NONE));
                }
                if placed.lane == 0 && node.dissolve > Tick::ZERO && placed.start > Tick::ZERO {
                    // A dissolve is a slope across the cut, as long as it lasts.
                    let half = Tick(node.dissolve.0 / 2);
                    let (from, to) = (pos2(x_of(placed.start - half), body.bottom()), pos2(x_of(placed.start + half), body.top()));
                    painter.line_segment([from, to], Stroke::new(2.0, visuals.text_color()));
                }
                if placed.lane != 0 {
                    // The stem that ties an attached node to its place on the spine.
                    let x = body.left() + 1.0;
                    let (from, to) = if placed.lane > 0 { (body.bottom(), y_of(0)) } else { (y_of(0) + LANE, body.top()) };
                    painter.line_segment([pos2(x, from), pos2(x, to)], Stroke::new(1.0, visuals.weak_text_color()));
                }
                for marker in &node.markers {
                    let x = x_of(placed.start + marker.offset);
                    painter.circle_filled(pos2(x, body.top() + 4.0), 3.0, visuals.warn_fg_color);
                }
            }
            if let Some((from, until)) = self.range {
                // The marked stretch is a band over the whole height, with a line at each end.
                let band = Rect::from_min_max(pos2(x_of(from), rect.top()), pos2(x_of(until), rect.bottom()));
                painter.rect_filled(band, CornerRadius::ZERO, visuals.selection.bg_fill.gamma_multiply(0.25));
                for x in [band.left(), band.right()] {
                    painter.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(1.0, visuals.selection.stroke.color));
                }
            }
            let x = x_of(self.playhead);
            painter.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(2.0, visuals.error_fg_color));

            if let Some(over) = response.hover_pos()
                && self.drag.is_none()
                && hit_at(over).is_some_and(|(_, grip)| grip != Grip::Body)
            {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            // Skimming: the preview shows the moment under the pointer, marked by a thin line. Not while playing or dragging.
            self.skim = response.hover_pos().filter(|_| self.skimming && !self.running && self.drag.is_none()).map(|over| time_at(over.x));
            if let Some(skim) = self.skim {
                let x = x_of(skim);
                painter.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(1.0, visuals.text_color()));
            }
            let (origin, latest) = ui.input(|input| (input.pointer.press_origin(), input.pointer.latest_pos()));
            if response.drag_started() {
                let other = ui.input(|input| input.modifiers.alt);
                self.drag = origin.and_then(|origin| hit_at(origin).map(|(id, grip)| Drag { id, grip, from: time_at(origin.x), other }));
                if let Some(drag) = self.drag {
                    self.node = Some(drag.id);
                }
            }
            match (self.drag, response.interact_pointer_pos()) {
                // A drag that took hold of nothing moves the playhead, as a click does.
                (None, Some(pointer)) => {
                    self.playhead = time_at(pointer.x);
                    if response.clicked() {
                        self.node = hit_at(pointer).map(|(id, _)| id);
                    }
                }
                (Some(drag), Some(pointer)) => {
                    // Where the edge or the node will go.
                    painter.line_segment(
                        [pos2(pointer.x, rect.top() + RULER), pos2(pointer.x, rect.bottom())],
                        Stroke::new(2.0, visuals.selection.stroke.color),
                    );
                    let moved = (time_at(pointer.x) - drag.from).seconds();
                    self.status = match (drag.grip, drag.other) {
                        (Grip::Start, false) => format!("Start {moved:+.2} s"),
                        (Grip::End, false) => format!("End {moved:+.2} s"),
                        (Grip::Body, false) => format!("Move {moved:+.2} s"),
                        (Grip::Body, true) => format!("Slip {moved:+.2} s"),
                        (_, true) => format!("Roll the cut {moved:+.2} s"),
                    };
                }
                _ => {}
            }
            if response.drag_stopped()
                && let Some(drag) = self.drag.take()
                && let Some(latest) = latest
            {
                let delta = time_at(latest.x) - drag.from;
                // The spine node before the one taken hold of: its end is the cut a rolled start edge is at.
                let before = match sequence.place_of(drag.id) {
                    Some(cutcraft_doc::Place::Spine { index }) => index.checked_sub(1).and_then(|before| sequence.spine.get(before)),
                    _ => None,
                };
                let moved = delta != Tick::ZERO;
                let edit = match (drag.grip, sequence.place_of(drag.id)) {
                    (Grip::End, _) if drag.other => moved.then_some(Edit::Roll { id: drag.id, delta }),
                    (Grip::Start, _) if drag.other => before.filter(|_| moved).map(|before| Edit::Roll { id: before.id, delta }),
                    // Dragged later, the node shows what comes earlier in its media, as if the media moved with the pointer.
                    (Grip::Body, _) if drag.other => moved.then_some(Edit::Slip { id: drag.id, delta: Tick(-delta.0) }),
                    (Grip::Start, _) => (delta != Tick::ZERO).then_some(Edit::Trim { id: drag.id, edge: Edge::Start, delta }),
                    (Grip::End, _) => (delta != Tick::ZERO).then_some(Edit::Trim { id: drag.id, edge: Edge::End, delta }),
                    (Grip::Body, Some(cutcraft_doc::Place::Spine { index })) => {
                        // The node goes where the node under the pointer is; past the end, last.
                        let time = time_at(latest.x);
                        let mut start = Tick::ZERO;
                        let mut to = sequence.spine.len().saturating_sub(1);
                        for (at, node) in sequence.spine.iter().enumerate() {
                            if time < start + node.duration {
                                to = at;
                                break;
                            }
                            start += node.duration;
                        }
                        (to != index).then_some(Edit::Reorder { id: drag.id, to })
                    }
                    (Grip::Body, Some(cutcraft_doc::Place::Attached { .. })) => {
                        placed.iter().find(|placed| placed.node.id == drag.id).and_then(|placed| {
                            let lane = top - ((latest.y - rect.top() - RULER) / LANE).floor() as i32;
                            let lane = if lane == 0 { placed.lane } else { lane.clamp(bottom - 1, top + 1) };
                            let at = (placed.start + delta).max(Tick::ZERO);
                            (at != placed.start || lane != placed.lane).then_some(Edit::MoveAttached { id: drag.id, at, lane })
                        })
                    }
                    (Grip::Body, None) => None,
                };
                self.status.clear();
                if let Some(edit) = edit {
                    self.edit(edit);
                }
            }
        });
    }

    /// The keys that work whenever no text field has them.
    /// Marks where a stretch of the sequence starts, ends, or both. The other end stays, or is the sequence's own;
    /// a start after the end, or an end before the start, moves the other end out of the way.
    fn mark_range(&mut self, from: Option<Tick>, until: Option<Tick>) {
        let Some(sequence) = self.sequence() else { return };
        let (rate, end) = (sequence.format.rate, sequence.format.rate.snap(sequence.extent()));
        let (mut start, mut stop) = self.range.unwrap_or((Tick::ZERO, end));
        if let Some(from) = from {
            start = rate.snap(from).clamp(Tick::ZERO, end);
            stop = if stop > start { stop } else { end };
        }
        if let Some(until) = until {
            stop = rate.snap(until).clamp(Tick::ZERO, end);
            start = if start < stop { start } else { Tick::ZERO };
        }
        self.range = (start < stop).then_some((start, stop));
        self.status = match self.range {
            Some((start, stop)) => format!(
                "Marked {:.2} s to {:.2} s. Delete takes it away (Shift leaves a gap), Export writes only it, U unmarks.",
                start.seconds(),
                stop.seconds()
            ),
            None => "Nothing is marked: the stretch would have no length.".into(),
        };
    }

    /// Marks the playhead: on the selected node if the playhead is in it, or else on the spine node there.
    fn mark(&mut self) {
        let Some(sequence) = self.sequence() else { return };
        let time = sequence.format.rate.snap(self.playhead);
        let within = |id: NodeId| {
            let (start, node) = (sequence.start_of_node(id)?, sequence.node(id)?);
            (time >= start && time < start + node.duration).then_some((id, time - start, node.markers.len()))
        };
        let on_spine = sequence.spine_at(time).and_then(|(index, _)| within(sequence.spine[index].id));
        match self.node.and_then(within).or(on_spine) {
            Some((id, offset, count)) => self.edit(Edit::AddMarker { id, offset, name: format!("Marker {}", count + 1) }),
            None => self.status = "There is no node at the playhead to mark.".into(),
        }
    }

    fn keys(&mut self, ui: &mut Ui) {
        if ui.ctx().egui_wants_keyboard_input() {
            return;
        }
        use egui::Key;
        let pressed = |key: Key| ui.input(|input| input.key_pressed(key));
        let (command, shift) = ui.input(|input| (input.modifiers.command, input.modifiers.shift));
        let Some(sequence) = self.sequence() else { return };
        let (frame, end) = (sequence.format.rate.frame_duration(), sequence.format.rate.snap(sequence.extent()));
        // Where nodes start and end: the places the playhead jumps between.
        let mut cuts: Vec<Tick> = sequence.placed().iter().flat_map(|placed| [placed.start, placed.start + placed.node.duration]).collect();
        cuts.sort();
        let step = if shift { Tick(frame.0 * 10) } else { frame };
        if command && pressed(Key::Z) {
            if shift {
                self.document.redo()
            } else {
                self.document.undo()
            };
        } else if command && pressed(Key::S) {
            self.act(Act::Save, ui.ctx());
        } else if command && pressed(Key::B) {
            self.edit(Edit::Cut { at: self.playhead, all: true });
        } else if pressed(Key::I) {
            self.mark_range(Some(self.playhead), None);
        } else if pressed(Key::O) {
            self.mark_range(None, Some(self.playhead));
        } else if pressed(Key::U) {
            self.range = None;
        } else if (pressed(Key::Delete) || pressed(Key::Backspace))
            && let Some((from, until)) = self.range
        {
            // A marked stretch is what goes, before any selected node.
            self.edit(Edit::RemoveRange { from, until, close: !shift });
            self.range = None;
        } else if (pressed(Key::Comma) || pressed(Key::Period))
            && let Some(id) = self.node
        {
            self.edit(Edit::Slide { id, delta: if pressed(Key::Comma) { -step } else { step } });
        } else if (pressed(Key::Delete) || pressed(Key::Backspace))
            && let Some(id) = self.node
        {
            self.edit(if shift { Edit::Lift { id } } else { Edit::Delete { id } });
        } else if pressed(Key::M) {
            self.mark();
        } else if pressed(Key::ArrowLeft) {
            self.playhead = (self.playhead - step).max(Tick::ZERO);
        } else if pressed(Key::ArrowRight) {
            self.playhead = (self.playhead + step).min(end);
        } else if pressed(Key::ArrowUp) {
            self.playhead = cuts.iter().rev().find(|cut| **cut < self.playhead).copied().unwrap_or(Tick::ZERO);
        } else if pressed(Key::ArrowDown) {
            self.playhead = cuts.iter().find(|cut| **cut > self.playhead).copied().unwrap_or(end);
        } else if pressed(Key::Home) {
            self.playhead = Tick::ZERO;
        } else if pressed(Key::End) {
            self.playhead = end;
        }
    }

    fn body(&mut self, ui: &mut Ui) {
        self.keys(ui);
        self.files(ui);
        self.advance(ui);
        self.follow_export(ui);
        self.follow_loudness();
        egui::Panel::top("cutcraft top").show(ui, |ui| self.top_bar(ui));
        egui::Panel::bottom("cutcraft status").show(ui, |ui| {
            let status = if self.status.is_empty() { "Ready" } else { &self.status };
            ui.label(status);
        });
        egui::Panel::bottom("cutcraft sequence").resizable(true).default_size(260.0).show(ui, |ui| {
            self.tools(ui);
            self.timeline(ui);
        });
        egui::Panel::left("cutcraft shelf").resizable(true).default_size(240.0).show(ui, |ui| self.shelf(ui));
        egui::Panel::right("cutcraft node").resizable(true).default_size(260.0).show(ui, |ui| {
            // The node's settings are more than the panel is tall: they scroll.
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.inspector(ui));
        });
        egui::CentralPanel::default().show(ui, |ui| self.preview(ui));
    }
}

/// What a report says, to follow a file name in the status line.
fn notes(report: &Report) -> String {
    if report.entries.is_empty() {
        return String::new();
    }
    let all: Vec<&str> = report.entries.iter().map(|entry| entry.message.as_str()).collect();
    format!(" — {}", all.join("; "))
}

impl ShellApp for CutCraft {
    fn frame_input(&mut self) -> FrameInput {
        FrameInput::new(RootEnv::new().mode(craft::theme::Mode::Dark))
    }

    fn ui(&mut self, ui: &mut Ui) {
        AppShell::embedded(WindowKey::main()).body(|ui, _, app: &mut CutCraft| app.body(ui)).show(ui, self);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use egui::epaint::Shape;

    use super::*;
    use crate::made;

    fn texts(shape: &Shape, out: &mut Vec<(egui::Pos2, String)>) {
        match shape {
            // Where the letters are: wrapped text starts its first line partway along.
            Shape::Text(text) => out.push((text.visual_bounding_rect().min, text.galley.text().to_string())),
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
            _ => {}
        }
    }

    /// Everything the window writes in one frame, with where.
    fn written(app: &mut CutCraft, context: &egui::Context) -> Vec<(egui::Pos2, String)> {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0))), ..Default::default() };
        let mut out = Vec::new();
        // The first frame only measures; the second is what a person sees.
        for _ in 0..2 {
            out.clear();
            let mut output = context.run_ui(input.clone(), |ui| app.body(ui));
            // No screen takes the textures.
            output.textures_delta.clear();
            output.shapes.iter().for_each(|clipped| texts(&clipped.shape, &mut out));
        }
        out
    }

    #[test]
    fn the_shelf_lists_the_media_a_search_finds_and_leaves_out_what_is_rejected() {
        let mut app = CutCraft::open(None);
        app.document.change(|library| {
            for (name, keyword, rating) in [("Harbour", "night", Rating::Favorite), ("Market", "day", Rating::Rejected)] {
                let id = library.take_asset_id();
                library.events[0].assets.push(Asset {
                    id,
                    name: name.into(),
                    path: None,
                    duration: Tick::from_seconds_f64(4.0),
                    video: None,
                    audio: Some(AudioInfo { sample_rate: 48_000, channels: 2 }),
                    keywords: vec![keyword.into()],
                    rating,
                    sequence: None,
                    angles: Vec::new(),
                    proxy: None,
                });
            }
        });
        let context = egui::Context::default();
        let listed = |app: &mut CutCraft| {
            let all = written(app, &context);
            ["Harbour", "Market"].map(|name| all.iter().any(|(_, text)| text.contains(name)))
        };
        assert_eq!(listed(&mut app), [true, true]);
        app.find = "NIGHT".into();
        assert_eq!(listed(&mut app), [true, false], "found by a keyword, in capitals or not");
        app.find.clear();
        app.hide_rejected = true;
        assert_eq!(listed(&mut app), [true, false]);
        // What is left out is counted, so nobody thinks it has gone.
        assert!(written(&mut app, &context).iter().any(|(_, text)| text.contains("1 not listed")));
    }

    #[test]
    fn media_picked_on_the_shelf_is_grouped_as_angles_and_lined_up_there() {
        let mut app = CutCraft::open(None);
        app.document.change(|library| {
            for name in ["Wide", "Close"] {
                let id = library.take_asset_id();
                library.events[0].assets.push(Asset {
                    id,
                    name: name.into(),
                    path: None,
                    duration: Tick::from_seconds_f64(4.0),
                    video: Some(VideoInfo { width: 64, height: 36, rate: Format::default().rate }),
                    audio: None,
                    keywords: Vec::new(),
                    rating: Rating::Unrated,
                    sequence: None,
                    angles: Vec::new(),
                    proxy: None,
                });
            }
        });
        let context = egui::Context::default();
        let picked: Vec<AssetId> = app.document.library().events[0].assets.iter().map(|asset| asset.id).collect();
        app.grouping = picked.clone();
        let has = |app: &mut CutCraft, word: &str| written(app, &context).iter().any(|(_, text)| text.contains(word));
        assert!(has(&mut app, "Angles: Wide, Close"), "what is picked is listed before it is grouped");
        app.group(0, false);
        let group = app.document.library().events[0].assets.last().unwrap().clone();
        assert_eq!(group.angles.iter().map(|angle| angle.asset).collect::<Vec<_>>(), picked);
        assert!(app.grouping.is_empty() && app.asset == Some(group.id), "{}", app.status);
        // The group is chosen, so its angles are listed with where each starts.
        assert!(has(&mut app, "1. Wide from") && has(&mut app, "2. Close from"));
        // One step back, and there is no group.
        app.document.undo();
        assert!(app.document.library().events[0].assets.iter().all(|asset| asset.angles.is_empty()));
        // A group is not an angle of another.
        app.document.redo();
        app.grouping = vec![group.id];
        app.group(0, false);
        assert!(app.status.contains("could not be grouped"), "{}", app.status);
    }

    /// The window without a screen: it shows the sequence's nodes, and a selected node's settings, inside the window.
    #[test]
    fn the_window_shows_the_sequence_and_the_selected_node() {
        let mut app = CutCraft::open(None);
        let second = Tick::from_seconds_f64(1.0);
        app.edit(Edit::Append { node: Node::new("Opening words", Content::Title { text: "Hello".into() }, second + second) });
        app.edit(Edit::Attach { at: Tick::ZERO, lane: 1, node: Node::new("Caption above", Content::Title { text: "Above".into() }, second) });
        assert_eq!(app.status, "");
        let context = egui::Context::default();
        let before = written(&mut app, &context);
        if std::env::var_os("CUTCRAFT_DUMP").is_some() {
            for (at, text) in &before {
                println!("{:>6.0} {:>6.0}  {text:?}", at.x, at.y);
            }
        }
        let has = |all: &[(egui::Pos2, String)], word: &str| all.iter().any(|(_, text)| text.contains(word));
        assert!(has(&before, "Opening words") && has(&before, "Caption above"));
        assert!(!has(&before, "Fade in"));
        app.node = app.sequence().map(|sequence| sequence.spine[0].id);
        let after = written(&mut app, &context);
        if std::env::var_os("CUTCRAFT_DUMP").is_some() {
            for (at, text) in &after {
                println!("AFTER {:>6.0} {:>6.0}  {text:?}", at.x, at.y);
            }
        }
        // The node's settings scroll, so only the first of them are written.
        assert!(has(&after, "Gain (dB)") && has(&after, "Add level") && has(&after, "Opacity") && has(&after, "Size"));
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0));
        let outside: Vec<_> = after.iter().filter(|(at, text)| !text.trim().is_empty() && !screen.contains(*at)).collect();
        assert!(outside.is_empty(), "written outside the window: {outside:?}");
    }

    /// One frame of the window with `events` arriving in it.
    fn frame(app: &mut CutCraft, context: &egui::Context, events: Vec<egui::Event>) {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0));
        let mut output = context.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ui| app.body(ui));
        output.textures_delta.clear();
    }

    /// Presses at `from`, moves to `to` and lets go, a frame at a time as a hand would.
    fn drag(app: &mut CutCraft, context: &egui::Context, from: egui::Pos2, to: egui::Pos2) {
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(app, context, vec![egui::Event::PointerMoved(from)]);
        frame(app, context, vec![button(from, true)]);
        for step in 1..=4 {
            frame(app, context, vec![egui::Event::PointerMoved(from + (to - from) * (step as f32 / 4.0))]);
        }
        frame(app, context, vec![button(to, false)]);
        frame(app, context, Vec::new());
    }

    /// Draws the whole window, as the framework runs it, to the PNG file `CUTCRAFT_TEST_PICTURE` names: the way to
    /// look at the window where there is no screen. It does nothing when that is not set.
    #[test]
    fn the_window_is_drawn_to_a_picture_file_when_one_is_asked_for() {
        let Some(path) = std::env::var_os("CUTCRAFT_TEST_PICTURE") else { return };
        let mut opened = CutCraft::open(std::env::var_os("CUTCRAFT_TEST_LIBRARY").map(std::path::PathBuf::from));
        opened.node = opened.sequence().and_then(|sequence| sequence.spine.first()).map(|node| node.id);
        opened.status = std::env::var("CUTCRAFT_TEST_STATUS").unwrap_or_default();
        let app = std::rc::Rc::new(std::cell::RefCell::new(opened));
        let mut fixture = craft::ui::testing::app_fixture(app.clone());
        fixture.window(vec2(1440.0, 900.0)).pixels_per_point(2.0).record_paint();
        fixture.settle();
        // What `CUTCRAFT_TEST_CLICK` names is clicked first, one after another: "Sequence" opens that menu.
        for name in std::env::var("CUTCRAFT_TEST_CLICK").unwrap_or_default().split(',').filter(|name| !name.is_empty()) {
            let target = fixture.by_label(name).unwrap();
            fixture.click(&target);
            // Long enough for what opened to have finished appearing.
            fixture.advance(1.0).settle();
        }
        let paint = fixture.take_paint().unwrap();
        let mut renderer = craft::ui::testing::snapshot::Renderer::new();
        let image = renderer.render(fixture.ctx(), paint).unwrap();
        renderer.finish();
        let mut png = Vec::new();
        craft_png::write_8bit(&mut png, image.width(), image.height(), craft_png::Layout::Rgba, image.as_raw()).unwrap();
        std::fs::write(path, png).unwrap();
    }

    /// Presses at the first place, moves through the others with `modifiers` held, and lets go at the last.
    fn drag_through(app: &mut CutCraft, context: &egui::Context, through: &[egui::Pos2], modifiers: egui::Modifiers) {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0));
        let mut run = |events: Vec<egui::Event>| {
            let events = std::iter::once(egui::Event::ModifiersChanged(modifiers)).chain(events).collect();
            let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
            let mut output = context.run_ui(input, |ui| app.body(ui));
            output.textures_delta.clear();
        };
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers };
        let (Some(first), Some(last)) = (through.first().copied(), through.last().copied()) else { return };
        run(vec![egui::Event::PointerMoved(first)]);
        run(vec![button(first, true)]);
        for place in &through[1..] {
            run(vec![egui::Event::PointerMoved(*place)]);
        }
        run(vec![button(last, false)]);
        run(Vec::new());
    }

    fn key(app: &mut CutCraft, context: &egui::Context, key: egui::Key, modifiers: egui::Modifiers) {
        let event = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0));
        for pressed in [true, false] {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events: vec![egui::Event::ModifiersChanged(modifiers), event(pressed)],
                ..Default::default()
            };
            let mut output = context.run_ui(input, |ui| app.body(ui));
            output.textures_delta.clear();
        }
    }

    /// Where a node's name is written in the timeline: just inside its left edge, at its middle height.
    fn name_at(app: &mut CutCraft, context: &egui::Context, name: &str) -> egui::Pos2 {
        // The shelf and the inspector may write the name too; the timeline is the lowest.
        let all = written(app, context);
        let at = all.iter().filter(|(_, text)| text.ends_with(name)).map(|(at, _)| *at).max_by(|a, b| a.y.total_cmp(&b.y));
        at.unwrap() + vec2(0.0, 5.0)
    }

    fn spine(app: &CutCraft) -> Vec<(String, f64)> {
        app.sequence().unwrap().spine.iter().map(|node| (node.name.clone(), node.duration.seconds())).collect()
    }

    #[test]
    fn dragging_in_the_timeline_trims_moves_and_reorders_in_one_step_each() {
        let mut app = CutCraft::open(None);
        let second = Tick::from_seconds_f64(1.0);
        for name in ["First", "Second"] {
            app.edit(Edit::Append { node: Node::new(name, Content::Title { text: name.into() }, second + second) });
        }
        app.edit(Edit::Attach { at: Tick::ZERO, lane: 1, node: Node::new("Over", Content::Title { text: "Over".into() }, second) });
        let context = egui::Context::default();
        let zoom = app.zoom;

        // The last edge of "Second", four seconds along, dragged one second earlier.
        let second_name = name_at(&mut app, &context, "Second");
        let first_name = name_at(&mut app, &context, "First");
        let edge = pos2(first_name.x - 5.0 + 4.0 * zoom - 2.0, second_name.y);
        drag(&mut app, &context, edge, edge - vec2(zoom, 0.0));
        assert_eq!(spine(&app), [("First".to_string(), 2.0), ("Second".to_string(), 1.0)], "{}", app.status);
        app.document.undo();
        assert_eq!(spine(&app)[1].1, 2.0, "one drag is one step to undo");

        // With Alt held, the cut between the two is rolled: one gets shorter by what the other gets longer.
        let cut = pos2(first_name.x - 5.0 + 2.0 * zoom + 2.0, second_name.y);
        frame(&mut app, &context, vec![egui::Event::ModifiersChanged(egui::Modifiers::ALT)]);
        drag(&mut app, &context, cut, cut - vec2(zoom / 2.0, 0.0));
        frame(&mut app, &context, vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
        assert_eq!(spine(&app), [("First".to_string(), 1.5), ("Second".to_string(), 2.5)], "{}", app.status);
        app.document.undo();

        // "Second" dragged by its middle onto "First" goes before it.
        let middle = second_name + vec2(zoom, 0.0);
        drag(&mut app, &context, middle, first_name + vec2(zoom, 0.0));
        assert_eq!(spine(&app).iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["Second", "First"], "{}", app.status);

        // "Over" went with "First", which it is attached to. Dragged a second later, it starts a second later in its lane.
        let start_of_over = |app: &CutCraft| {
            let sequence = app.sequence().unwrap();
            sequence.placed().iter().find(|placed| placed.node.name == "Over").map(|placed| (placed.start.seconds(), placed.lane)).unwrap()
        };
        assert_eq!(start_of_over(&app), (2.0, 1));
        let over = name_at(&mut app, &context, "Over") + vec2(zoom / 2.0, 0.0);
        drag(&mut app, &context, over, over + vec2(zoom, 0.0));
        assert_eq!(start_of_over(&app), (3.0, 1), "{}", app.status);

        // A click on nothing moves the playhead and selects nothing.
        let empty = pos2(first_name.x + 6.0 * zoom, first_name.y);
        frame(&mut app, &context, vec![egui::Event::PointerMoved(empty)]);
        for pressed in [true, false] {
            let click = egui::Event::PointerButton { pos: empty, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            frame(&mut app, &context, vec![click]);
        }
        assert!(app.node.is_none() && app.playhead > second * 5, "playhead at {}", app.playhead.seconds());
    }

    #[test]
    fn keys_move_the_playhead_and_change_the_sequence() {
        let mut app = CutCraft::open(None);
        let second = Tick::from_seconds_f64(1.0);
        for name in ["First", "Second"] {
            app.edit(Edit::Append { node: Node::new(name, Content::Title { text: name.into() }, second + second) });
        }
        let context = egui::Context::default();
        written(&mut app, &context);
        let none = egui::Modifiers::NONE;
        key(&mut app, &context, egui::Key::ArrowDown, none);
        assert_eq!(app.playhead, second + second, "down goes to the next cut");
        key(&mut app, &context, egui::Key::ArrowRight, none);
        assert!(app.playhead > second + second && app.playhead < second * 3, "right goes one frame on");
        key(&mut app, &context, egui::Key::ArrowUp, none);
        assert_eq!(app.playhead, second + second);
        key(&mut app, &context, egui::Key::End, none);
        assert_eq!(app.playhead, second * 4);
        key(&mut app, &context, egui::Key::Home, none);
        assert_eq!(app.playhead, Tick::ZERO);

        app.playhead = second;
        key(&mut app, &context, egui::Key::B, egui::Modifiers::COMMAND);
        assert_eq!(spine(&app).len(), 3, "cut at the playhead");
        app.node = app.sequence().map(|sequence| sequence.spine[0].id);
        key(&mut app, &context, egui::Key::Delete, none);
        assert_eq!(spine(&app).len(), 2);
        assert!(app.node.is_none());
        key(&mut app, &context, egui::Key::Z, egui::Modifiers::COMMAND);
        assert_eq!(spine(&app).len(), 3, "undone");

        // M marks the spine node under the playhead, where the playhead is in it.
        app.node = None;
        app.playhead = second + Tick::from_seconds_f64(0.5);
        key(&mut app, &context, egui::Key::M, none);
        let marked = &app.sequence().unwrap().spine[1];
        assert_eq!(marked.markers.iter().map(|marker| marker.offset).collect::<Vec<_>>(), [Tick::from_seconds_f64(0.5)], "{}", app.status);
        let (id, offset) = (marked.id, marked.markers[0].offset);
        // A marker added where one is renames it.
        app.edit(Edit::AddMarker { id, offset, name: "The turn".into() });
        let names: Vec<_> = app.sequence().unwrap().spine[1].markers.iter().map(|marker| marker.name.clone()).collect();
        assert_eq!(names, ["The turn"], "{}", app.status);
        app.edit(Edit::RemoveMarker { id, offset });
        assert!(app.sequence().unwrap().spine[1].markers.is_empty(), "{}", app.status);
    }

    /// With skimming on, the moment under the pointer is what the preview is asked for, and the playhead stays.
    #[test]
    fn the_preview_follows_the_pointer_over_the_sequence_while_skimming() {
        let mut app = CutCraft::open(None);
        let second = Tick::from_seconds_f64(1.0);
        app.edit(Edit::Append { node: Node::new("Words", Content::Title { text: "Hello".into() }, second * 4) });
        let context = egui::Context::default();
        let all = written(&mut app, &context);
        // The ruler says where each second is.
        let mark = |label: &str| all.iter().find(|(_, text)| text == label).map(|(at, _)| *at).unwrap();
        let (two, three) = (mark("2 s"), mark("3 s"));
        let over = pos2((two.x + three.x) / 2.0, two.y + 40.0);
        frame(&mut app, &context, vec![egui::Event::PointerMoved(over)]);
        frame(&mut app, &context, Vec::new());
        assert_eq!(app.skim, None, "not unless skimming is on");
        app.skimming = true;
        frame(&mut app, &context, Vec::new());
        frame(&mut app, &context, Vec::new());
        let skim = app.skim.unwrap();
        assert!(skim > second * 2 && skim < second * 3, "{}", skim.seconds());
        assert_eq!(app.playhead, Tick::ZERO);
        assert!(
            app.viewer.coming.as_ref().is_some_and(|coming| coming.time == skim)
                || app.viewer.shown.as_ref().is_some_and(|shown| shown.0.time == skim)
        );
        // Playing takes the preview back.
        app.running = true;
        frame(&mut app, &context, Vec::new());
        assert_eq!(app.skim, None);
    }

    /// The selected node's picture is moved by dragging it in the preview, sized with Shift, and all of one drag is
    /// one step to undo.
    #[test]
    fn a_picture_is_moved_and_sized_by_dragging_it_in_the_preview() {
        let mut app = CutCraft::open(None);
        let context = egui::Context::default();
        app.edit(Edit::Append { node: Node::new("Words", Content::Title { text: "Hello".into() }, Tick::from_seconds_f64(2.0)) });
        let id = app.sequence().unwrap().spine[0].id;
        let placement = |app: &CutCraft| app.sequence().unwrap().spine[0].placement;
        // Where the preview is: its text says what plays, or that nothing does, at its top left.
        frame(&mut app, &context, Vec::new());
        let before = placement(&app);
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0));
        let from = pos2(screen.center().x, 200.0);
        // With no node selected, a drag there moves nothing.
        drag_through(&mut app, &context, &[from, from + vec2(40.0, 10.0), from + vec2(80.0, 20.0)], egui::Modifiers::NONE);
        assert_eq!(placement(&app), before);
        app.node = Some(id);
        drag_through(&mut app, &context, &[from, from + vec2(40.0, 10.0), from + vec2(80.0, 20.0)], egui::Modifiers::NONE);
        let moved = placement(&app);
        assert!(moved.x > before.x && moved.y > before.y && moved.scale == before.scale, "{moved:?} {}", app.status);
        assert!(moved.x > moved.y, "further across than down, as it was dragged");
        // One undo takes the whole drag back.
        assert!(app.document.undo());
        assert_eq!(placement(&app), before);
        // With Shift, dragging up makes it larger and leaves it where it is.
        drag_through(&mut app, &context, &[from, from + vec2(0.0, -30.0), from + vec2(0.0, -60.0)], egui::Modifiers::SHIFT);
        let sized = placement(&app);
        assert!(sized.scale > before.scale && (sized.x, sized.y) == (before.x, before.y), "{sized:?}");
    }

    /// A search is kept with its event, made again with a click, and forgotten.
    #[test]
    fn a_search_of_the_shelf_is_kept_made_again_and_forgotten() {
        let mut app = CutCraft::open(None);
        let context = egui::Context::default();
        let click = |app: &mut CutCraft, text: &str| {
            let at = name_at(app, &context, text) + vec2(2.0, -5.0);
            drag(app, &context, at, at);
        };
        app.find = "  night   rain ".into();
        click(&mut app, "Keep search");
        assert_eq!(app.document.library().events[0].searches, ["night rain"]);
        // Kept once: the same words in capitals are the same search.
        app.find = "NIGHT rain".into();
        assert!(!app.document.change(|library| library.events[0].keep_search("Night Rain")));
        app.find.clear();
        click(&mut app, "“night rain”");
        assert_eq!(app.find, "night rain");
        app.document.change(|library| library.events[0].forget_search("NIGHT RAIN"));
        assert!(app.document.library().events[0].searches.is_empty());
        assert!(!written(&mut app, &context).iter().any(|(_, text)| text == "“night rain”"));
    }

    /// A node on grouped media shows each angle's picture at the playhead in its settings, and a click on one
    /// switches the node to it.
    #[test]
    fn the_angles_of_a_node_are_shown_side_by_side_and_one_is_chosen_by_a_click() {
        let mut app = CutCraft::open(None);
        let context = egui::Context::default();
        app.add_media_at(&made::movie().display().to_string());
        let movie = app.document.library().events[0].assets[0].clone();
        // The same movie twice, the second from a second in: two angles that show different moments.
        let second = Tick::from_seconds_f64(1.0);
        let group = app.document.change(|library| {
            let id = library.take_asset_id();
            let angles = vec![Angle { asset: movie.id, offset: Tick::ZERO }, Angle { asset: movie.id, offset: second }];
            library.events[0].group_media(id, "Scene", angles)
        });
        let node = Node::new("Scene", Content::Media { asset: group.unwrap(), source_in: Tick::ZERO }, second / 2);
        app.edit(Edit::Append { node });
        app.node = app.sequence().map(|sequence| sequence.spine[0].id);
        let waited = std::time::Instant::now();
        // The node's own small picture in the sequence view, and the second angle's.
        while app.glances.ready().1 < 2 {
            assert!(waited.elapsed() < std::time::Duration::from_secs(60), "they never came: {:?}", app.glances.ready());
            frame(&mut app, &context, Vec::new());
            std::thread::yield_now();
        }
        let at = name_at(&mut app, &context, &format!("2. {}", movie.name));
        drag(&mut app, &context, at, at);
        assert_eq!(app.sequence().unwrap().spine[0].angle, 1, "{}", app.status);
    }

    /// A proxy of a movie is written in the background, becomes the media's, and is what the preview then asks for
    /// unless told to show originals; pointing the media at another file forgets it.
    #[test]
    fn a_proxy_is_made_for_media_and_forgotten_when_the_media_s_file_changes() {
        let folder = std::env::temp_dir().join(format!("cutcraft-proxy-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut app = CutCraft::open(None);
        let context = egui::Context::default();
        app.add_media_at(&made::movie().display().to_string());
        let media = |app: &CutCraft| app.document.library().events[0].assets[0].clone();
        app.asset = Some(media(&app).id);
        let chosen = folder.join("small");
        app.choosers.set_override(Some(Box::new(move |_| Answer::Paths(vec![chosen.clone()]))));
        app.choosers.ask(FileDialog::save(), Choice::Proxy);
        let waited = std::time::Instant::now();
        frame(&mut app, &context, Vec::new());
        frame(&mut app, &context, Vec::new());
        while app.exporting.is_some() {
            assert!(waited.elapsed() < std::time::Duration::from_secs(120), "it never ended: {}", app.status);
            frame(&mut app, &context, Vec::new());
            std::thread::yield_now();
        }
        assert!(media(&app).proxy.is_some(), "{}", app.status);
        let proxy = media(&app).proxy.unwrap();
        assert!(proxy.ends_with("small.mp4"));
        // It is a movie of the same length, and smaller.
        let (own, small) = (cutcraft_media::probe(&made::movie()).unwrap(), cutcraft_media::probe(std::path::Path::new(&proxy)).unwrap());
        let frame_long = Tick::from_seconds_f64(1.0 / 12.0);
        assert!((own.duration - small.duration).0.abs() <= frame_long.0, "{} and {}", own.duration.seconds(), small.duration.seconds());
        assert!(small.picture.unwrap().0 <= own.picture.unwrap().0);
        assert!(written(&mut app, &context).iter().any(|(_, text)| text == "has a proxy"));
        // Pointed at another file, the media has no proxy: it was a proxy of the file before.
        app.relink(&made::movie());
        assert_eq!(media(&app).proxy, None, "{}", app.status);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A look-up table file chosen for a node is kept in the event as a colour look, and the node is put through it.
    #[test]
    fn a_colour_look_chosen_from_a_file_is_kept_and_the_node_put_through_it() {
        let folder = std::env::temp_dir().join(format!("cutcraft-looks-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (cube, words) = (folder.join("Plain.cube"), folder.join("words.cube"));
        std::fs::write(&cube, "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n").unwrap();
        std::fs::write(&words, "not a table").unwrap();
        let mut app = CutCraft::open(None);
        let context = egui::Context::default();
        app.edit(Edit::Append { node: Node::new("Words", Content::Title { text: "Hello".into() }, Tick::from_seconds_f64(1.0)) });
        app.node = app.sequence().map(|sequence| sequence.spine[0].id);
        for (file, kept) in [(words, 0), (cube, 1)] {
            app.choosers.set_override(Some(Box::new(move |_| Answer::Paths(vec![file.clone()]))));
            app.choosers.ask(FileDialog::open(), Choice::Look);
            frame(&mut app, &context, Vec::new());
            frame(&mut app, &context, Vec::new());
            assert_eq!(app.document.library().events[0].looks.len(), kept, "{}", app.status);
        }
        let look = app.document.library().events[0].looks[0].clone();
        assert_eq!(look.name, "Plain", "named after its file when the table has no title");
        assert_eq!(app.sequence().unwrap().spine[0].colour.look, Some(look.id));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The loudness of the sequence is measured away from the window and said in the status line when it has come.
    #[test]
    fn the_loudness_of_the_sequence_is_measured_and_said() {
        let mut app = CutCraft::open(None);
        let context = egui::Context::default();
        app.add_media_at(&made::tone().display().to_string());
        let asset = app.document.library().events[0].assets[0].id;
        app.edit(Edit::Append { node: Node::new("Tone", Content::Media { asset, source_in: Tick::ZERO }, Tick::from_seconds_f64(1.0)) });
        // In the Sequence menu, which is opened first.
        for name in ["Sequence", "Loudness"] {
            let at = name_at(&mut app, &context, name);
            drag(&mut app, &context, at, at);
        }
        assert!(app.measuring.is_some() && app.status.starts_with("Measuring"), "{}", app.status);
        let waited = std::time::Instant::now();
        while app.measuring.is_some() {
            assert!(waited.elapsed() < std::time::Duration::from_secs(60), "it never came");
            frame(&mut app, &context, Vec::new());
            std::thread::yield_now();
        }
        assert!(app.status.contains("LUFS") && app.status.contains("dBTP"), "{}", app.status);
    }

    /// Captions come in through the chooser, show beside the preview while they play, are drawn into the picture
    /// when asked, and go out as another kind of caption file.
    #[test]
    fn captions_are_read_shown_drawn_and_written() {
        let folder = std::env::temp_dir().join(format!("cutcraft-captions-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("words.srt");
        std::fs::write(&file, "1\n00:00:00,000 --> 00:00:01,000\nGood morning\n").unwrap();
        let mut app = CutCraft::open(None);
        let context = egui::Context::default();
        app.edit(Edit::Append { node: Node::new("Words", Content::Title { text: "Hello".into() }, Tick::from_seconds_f64(2.0)) });
        let has = |app: &mut CutCraft, part: &str| written(app, &context).iter().any(|(_, text)| text.contains(part));
        assert!(!app.can(Act::WriteCaptions), "nothing to write yet");
        let at = name_at(&mut app, &context, "File");
        drag(&mut app, &context, at, at);
        assert!(has(&mut app, "Write captions…"), "it is in the File menu all the same, greyed");
        key(&mut app, &context, egui::Key::Escape, egui::Modifiers::NONE);
        let chosen = file.clone();
        app.choosers.set_override(Some(Box::new(move |_| Answer::Paths(vec![chosen.clone()]))));
        app.choosers.ask(FileDialog::open(), Choice::Captions);
        frame(&mut app, &context, Vec::new());
        frame(&mut app, &context, Vec::new());
        assert_eq!(app.sequence().unwrap().captions.len(), 1, "{}", app.status);
        assert!(has(&mut app, "caption: “Good morning”") && has(&mut app, "Draw the 1 captions in the picture"));
        assert!(app.can(Act::WriteCaptions));
        app.playhead = Tick::from_seconds_f64(1.5);
        assert!(!has(&mut app, "Good morning"), "it has ended by then");
        // Drawn into the picture by its checkbox, in one step that undo takes back.
        let at = name_at(&mut app, &context, "Draw the 1 captions in the picture") + vec2(-8.0, -5.0);
        drag(&mut app, &context, at, at);
        assert!(app.sequence().unwrap().burn_captions, "{}", app.status);
        // Written with the ending of the kind chosen, added when none was typed.
        let out = folder.join("out");
        app.choosers.set_override(Some(Box::new(move |_| Answer::Paths(vec![out.clone()]))));
        app.choosers.ask(FileDialog::save(), Choice::WriteCaptions);
        frame(&mut app, &context, Vec::new());
        frame(&mut app, &context, Vec::new());
        assert!(std::fs::read_to_string(folder.join("out.srt")).unwrap().contains("Good morning"), "{}", app.status);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Media read from a list has no file; given one through the chooser, it plays that file, and a file that
    /// cannot stand in for it is refused with the reason.
    #[test]
    fn media_without_a_file_is_given_one_through_the_chooser() {
        let mut app = CutCraft::open(None);
        let context = egui::Context::default();
        let list = "TITLE: Cut\n001  TAPE1    V     C        00:00:00:00 00:00:01:00 01:00:00:00 01:00:01:00\n";
        let read = app.document.change(|library| {
            let mut report = craft_timeline::Report::default();
            let event = cutcraft_doc::interchange::read(list, cutcraft_doc::interchange::Document::Edl, "Read", library, &mut report);
            event.map(|event| library.events.push(event))
        });
        assert!(read.is_ok());
        app.at = SequenceRef { event: app.document.library().events.len() - 1, sequence: 0 };
        let media = |app: &CutCraft| app.document.library().events[app.at.event].assets[0].clone();
        app.asset = Some(media(&app).id);
        assert!(written(&mut app, &context).iter().any(|(_, text)| text.contains("TAPE1") && text.contains("(no file)")));
        // The tone has no picture, and the media has one.
        for (file, taken) in [(made::tone(), false), (made::movie(), true)] {
            let chosen = file.clone();
            app.choosers.set_override(Some(Box::new(move |_| Answer::Paths(vec![chosen.clone()]))));
            app.choosers.ask(FileDialog::open(), Choice::Relink);
            frame(&mut app, &context, Vec::new());
            frame(&mut app, &context, Vec::new());
            assert_eq!(media(&app).path.is_some(), taken, "{}", app.status);
            assert_eq!(app.status.starts_with("Not changed"), !taken, "{}", app.status);
        }
        assert_eq!(media(&app).path, Some(made::movie().display().to_string()));
        assert!(!written(&mut app, &context).iter().any(|(_, text)| text.contains("(no file)")));
    }

    /// Grouped by sound, a movie and a sound file that hold the same tone from their starts are lined up start to
    /// start; media with no sound to hear is not grouped on a guess.
    #[test]
    fn media_is_grouped_lined_up_by_its_sound_or_not_at_all() {
        let mut app = CutCraft::open(None);
        app.add_media_at(&made::movie().display().to_string());
        app.add_media_at(&made::tone().display().to_string());
        let ids: Vec<AssetId> = app.document.library().events[0].assets.iter().map(|asset| asset.id).collect();
        assert_eq!(ids.len(), 2, "{}", app.status);
        // With one of them silent, there is nothing to line it up by.
        let silent = app.document.change(|library| {
            let id = library.take_asset_id();
            let mut copy = library.events[0].assets[0].clone();
            (copy.id, copy.audio) = (id, None);
            library.events[0].assets.push(copy);
            id
        });
        app.grouping = vec![ids[0], silent];
        app.group(0, true);
        assert!(app.status.starts_with("Not lined up by sound"), "{}", app.status);
        assert_eq!(app.document.library().events[0].assets.len(), 3);
        assert_eq!(app.grouping.len(), 2, "what was picked is still picked, to group by hand");

        app.grouping = ids;
        app.group(0, true);
        assert!(app.status.starts_with("Grouped, lined up by sound"), "{}", app.status);
        let group = app.document.library().events[0].assets.last().unwrap().clone();
        assert_eq!(group.angles.len(), 2);
        let frame = Tick::from_seconds_f64(1.0 / 24.0);
        assert!(group.angles.iter().all(|angle| angle.offset < frame), "{:?}", group.angles);
    }

    /// A node of a movie in the sequence view gets its small picture and the shape of its sound, without being asked.
    #[test]
    fn a_movie_s_node_shows_its_picture_and_the_shape_of_its_sound() {
        let mut app = CutCraft::open(None);
        app.add_media_at(&made::movie().display().to_string());
        let asset = app.document.library().events[0].assets[0].clone();
        assert!(asset.video.is_some() && asset.audio.is_some(), "{}", app.status);
        let node = Node::new("Movie", Content::Media { asset: asset.id, source_in: Tick::ZERO }, Tick::from_seconds_f64(1.0));
        app.edit(Edit::Append { node });
        let context = egui::Context::default();
        let waited = std::time::Instant::now();
        while app.glances.ready() != (1, 1) {
            assert!(waited.elapsed() < std::time::Duration::from_secs(60), "they never came: {:?}", app.glances.ready());
            frame(&mut app, &context, Vec::new());
            std::thread::yield_now();
        }
        // More frames ask for nothing more.
        frame(&mut app, &context, Vec::new());
        assert_eq!(app.glances.ready(), (1, 1));
    }

    /// A stretch marked with I and O is what Delete takes away, and the comma and full stop slide the chosen node.
    #[test]
    fn keys_mark_a_stretch_to_take_away_and_slide_a_node() {
        let mut app = CutCraft::open(None);
        let second = Tick::from_seconds_f64(1.0);
        for name in ["First", "Second", "Third"] {
            app.edit(Edit::Append { node: Node::new(name, Content::Title { text: name.into() }, second + second) });
        }
        let context = egui::Context::default();
        written(&mut app, &context);
        let (none, shift) = (egui::Modifiers::NONE, egui::Modifiers::SHIFT);
        // The chosen node moves a frame later: the one before it is longer, the one after it shorter.
        app.node = app.sequence().map(|sequence| sequence.spine[1].id);
        key(&mut app, &context, egui::Key::Period, none);
        let lengths: Vec<f64> = spine(&app).iter().map(|(_, length)| *length).collect();
        assert!(lengths[0] > 2.0 && lengths[1] == 2.0 && lengths[2] < 2.0, "{lengths:?} {}", app.status);
        key(&mut app, &context, egui::Key::Comma, none);
        assert_eq!(spine(&app).iter().map(|(_, length)| *length).collect::<Vec<_>>(), [2.0, 2.0, 2.0]);

        // An end marked before the start is no stretch: the start gives way.
        app.playhead = second * 3;
        key(&mut app, &context, egui::Key::I, none);
        assert_eq!(app.range, Some((second * 3, second * 6)), "from the playhead to the end");
        app.playhead = second;
        key(&mut app, &context, egui::Key::O, none);
        assert_eq!(app.range, Some((Tick::ZERO, second)));
        key(&mut app, &context, egui::Key::I, none);
        assert_eq!(app.range, Some((second, second * 6)));
        app.playhead = second * 3;
        key(&mut app, &context, egui::Key::O, none);
        assert_eq!(app.range, Some((second, second * 3)));
        // The marked stretch goes before the chosen node does, leaving a gap with Shift and closing up without.
        key(&mut app, &context, egui::Key::Delete, shift);
        assert_eq!(app.range, None);
        let left: Vec<(String, f64)> = spine(&app);
        assert_eq!(left.iter().map(|(_, length)| *length).sum::<f64>(), 6.0, "{left:?}");
        assert_eq!(left.len(), 4, "the first second, a gap, the fourth second, and the third node: {left:?}");
        key(&mut app, &context, egui::Key::Z, egui::Modifiers::COMMAND);
        app.range = Some((second, second * 3));
        key(&mut app, &context, egui::Key::Delete, none);
        assert_eq!(spine(&app).iter().map(|(_, length)| *length).collect::<Vec<_>>(), [1.0, 1.0, 2.0], "{}", app.status);
        // U forgets the stretch.
        key(&mut app, &context, egui::Key::I, none);
        assert!(app.range.is_some());
        key(&mut app, &context, egui::Key::U, none);
        assert_eq!(app.range, None);
    }

    /// Files chosen in the system's chooser are added as media, a chosen library is opened, and unsaved work is kept.
    #[test]
    fn chosen_files_become_media_and_a_chosen_library_is_opened() {
        let mut app = CutCraft::open(None);
        let context = egui::Context::default();
        let chosen = vec![made::tone(), made::movie(), PathBuf::from("no-such-file.mp4")];
        app.choosers.set_override(Some(Box::new(move |_| Answer::Paths(chosen.clone()))));
        app.choosers.ask(FileDialog::open_many(), Choice::Media);
        frame(&mut app, &context, Vec::new());
        frame(&mut app, &context, Vec::new());
        let assets = app.document.library().events[0].assets.clone();
        assert_eq!(assets.len(), 2, "{}", app.status);
        assert!(assets[0].video.is_none() && assets[0].audio.is_some() && assets[0].duration > Tick::ZERO);
        assert!(assets[1].video.is_some() && assets[1].audio.is_some());
        assert!(app.status.contains("no-such-file.mp4"), "the file that could not be read is named: {}", app.status);

        let saved = std::env::temp_dir().join(format!("cutcraft-{}-chosen.cutcraft", std::process::id()));
        let mut other = CutCraft::open(None);
        other.take_file(&saved);
        assert!(other.document.library().events[0].assets.is_empty(), "there is no such library yet");
        // Unsaved changes are not thrown away for another library.
        app.path = saved.display().to_string();
        app.take_file(&saved);
        assert_eq!(app.document.library().events[0].assets.len(), 2);
        assert!(app.status.contains("was not opened"), "{}", app.status);
        app.save();
        other.take_file(&saved);
        assert_eq!(other.document.library().events[0].assets, assets, "{}", other.status);
        assert_eq!(other.path, saved.display().to_string());
        let _ = std::fs::remove_file(saved);
    }

    /// A place chosen to write to gets the library, a timeline document, a still and a movie, each with the ending
    /// its kind of file has when none was typed.
    #[test]
    fn chosen_places_are_written_to_with_the_ending_of_their_kind() {
        let mut app = CutCraft::open(None);
        app.document.change(|library| library.events[0].sequences[0].format = Format { width: 64, height: 36, ..Format::default() });
        app.edit(Edit::Append { node: Node::new("Words", Content::Title { text: "Hi".into() }, Tick::from_seconds_f64(0.25)) });
        let context = egui::Context::default();
        let folder = std::env::temp_dir().join(format!("cutcraft-{}-places", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let places = [
            (Choice::SaveLibrary, "film", "film.cutcraft"),
            (Choice::Timeline, "cut", "cut.otio"),
            (Choice::Timeline, "cut.fcpxml", "cut.fcpxml"),
            (Choice::Still, "frame", "frame.png"),
            (Choice::Movie, "movie", "movie.mp4"),
        ];
        for (choice, typed, written) in places {
            let chosen = folder.join(typed);
            app.choosers.set_override(Some(Box::new(move |_| Answer::Paths(vec![chosen.clone()]))));
            app.choosers.ask(FileDialog::save(), choice);
            frame(&mut app, &context, Vec::new());
            // A movie is written in the background.
            for _ in 0..1500 {
                frame(&mut app, &context, Vec::new());
                if app.exporting.is_none() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let size = std::fs::metadata(folder.join(written)).map(|file| file.len()).unwrap_or(0);
            assert!(size > 0, "{written}: {}", app.status);
            assert!(app.status.contains(written), "{}", app.status);
        }
        assert!(!app.document.is_dirty(), "the library was saved where it was chosen");
        assert_eq!(cutcraft_media::probe(&folder.join("frame.png")).unwrap().picture.map(|(width, height, _)| (width, height)), Some((64, 36)));
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), places.len());
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The preview's frames are made off the window's thread: the newest one asked for comes, in the size asked for.
    #[test]
    fn the_newest_frame_asked_for_comes() {
        let mut app = CutCraft::open(None);
        let second = Tick::from_seconds_f64(1.0);
        app.edit(Edit::Append { node: Node::new("Words", Content::Title { text: "Hello".into() }, second) });
        let library = app.document.library().clone();
        let (event, sequence) = (&library.events[0], &library.events[0].sequences[0]);
        let context = egui::Context::default();
        let mut viewer = Viewer::default();
        let last = Tick::from_seconds_f64(0.5);
        for time in [Tick::ZERO, Tick::from_seconds_f64(0.25), last] {
            viewer.want(event, sequence, time, 320, &context);
        }
        let waited = std::time::Instant::now();
        let mut came = Vec::new();
        while came.last().is_none_or(|(wanted, _): &Made| wanted.time != last) {
            assert!(waited.elapsed() < std::time::Duration::from_secs(60), "the frame never came");
            came.extend(viewer.take());
            std::thread::yield_now();
        }
        let (wanted, frame) = came.last().unwrap();
        assert!(wanted.is(sequence, last, 320, true));
        assert_eq!(frame.width, 320);
        assert!(frame.rgba.iter().any(|value| *value > 0), "the title is in it");
        assert!(viewer.coming.is_none());
    }

    /// A keyframe is added at the playhead with a button, and shows in the inspector with a way to remove it.
    #[test]
    fn a_keyframe_is_added_at_the_playhead_and_removed() {
        let mut app = CutCraft::open(None);
        let second = Tick::from_seconds_f64(1.0);
        app.edit(Edit::Append { node: Node::new("Words", Content::Title { text: "Hello".into() }, second + second) });
        app.node = app.sequence().map(|sequence| sequence.spine[0].id);
        app.playhead = Tick::from_seconds_f64(0.5);
        let context = egui::Context::default();
        let keyframes = |app: &CutCraft| app.sequence().unwrap().spine[0].keyframes.clone();
        let click = |app: &mut CutCraft, text: &str| {
            let at = name_at(app, &context, text) + vec2(4.0, 0.0);
            drag(app, &context, at, at);
        };
        click(&mut app, "Add keyframe");
        assert_eq!(keyframes(&app).iter().map(|keyframe| keyframe.offset).collect::<Vec<_>>(), [app.playhead], "{}", app.status);
        click(&mut app, "0.50 s ×");
        assert!(keyframes(&app).is_empty(), "{}", app.status);
        // Off the node there is no moment of it to keep.
        app.playhead = second + second + second;
        click(&mut app, "Add keyframe");
        assert!(keyframes(&app).is_empty());
    }

    /// The part of the chosen media that was marked is what goes into the sequence, from where it was marked.
    #[test]
    fn the_part_marked_of_media_is_what_goes_into_the_sequence() {
        let mut app = CutCraft::open(None);
        let seconds = Tick::from_seconds_f64;
        let id = app.document.change(|library| {
            let id = library.take_asset_id();
            library.events[0].assets.push(Asset {
                id,
                name: "Take".into(),
                path: None,
                duration: seconds(10.0),
                video: None,
                audio: Some(AudioInfo { sample_rate: 48_000, channels: 2 }),
                keywords: Vec::new(),
                rating: Default::default(),
                sequence: None,
                angles: Vec::new(),
                proxy: None,
            });
            id
        });
        app.asset = Some(id);
        let unmarked = app.node_of_selected_media().unwrap();
        app.marked.insert(id, (seconds(3.0), seconds(7.0)));
        let marked = app.node_of_selected_media().unwrap();
        assert_eq!(marked.content, Content::Media { asset: id, source_in: seconds(3.0) });
        assert!(marked.duration == seconds(4.0) && marked.duration > unmarked.duration);
        // No more is used than the media has, and a part with nothing in it puts nothing in.
        app.marked.insert(id, (seconds(8.0), seconds(30.0)));
        assert_eq!(app.node_of_selected_media().unwrap().duration, seconds(2.0));
        app.marked.insert(id, (seconds(5.0), seconds(5.0)));
        assert!(app.node_of_selected_media().is_none() && !app.status.is_empty());
    }

    /// The waveform has light where the frame has levels: low down for a black frame, and high up too for letters.
    #[test]
    fn a_waveform_is_lit_at_the_levels_the_frame_has() {
        let mut app = CutCraft::open(None);
        let second = Tick::from_seconds_f64(1.0);
        app.edit(Edit::Append { node: Node::new("Words", Content::Title { text: "Hello".into() }, second) });
        let library = app.document.library().clone();
        let (event, sequence) = (&library.events[0], &library.events[0].sequences[0]);
        let mut renderer = Renderer::new();
        // Lit pixels in the top half of the scope and in the bottom half.
        let lit = |time: Tick, renderer: &mut Renderer| {
            let (width, height, pixels) = Scope::Waveform.picture(&renderer.frame_within(event, sequence, time, 320));
            assert!(width > 0 && height > 1 && pixels.len() == width * height * 4);
            let count = |rows: &[u8]| rows.as_chunks::<4>().0.iter().filter(|pixel| pixel[3] > 0).count();
            let (top, bottom) = pixels.split_at(width * (height / 2) * 4);
            (count(top), count(bottom))
        };
        let (top, bottom) = lit(second + second, &mut renderer);
        assert!(top == 0 && bottom > 0, "past the end the frame is black: {top}, {bottom}");
        let (top, bottom) = lit(Tick::ZERO, &mut renderer);
        assert!(top > 0 && bottom > 0, "white letters on black: {top}, {bottom}");

        // The other scopes of the same two frames. A histogram's bars are at the left for black, and at the right
        // too for white letters; a parade is three waveforms wide; a vectorscope of black and white is lit only
        // about its middle, where grey is.
        let black = renderer.frame_within(event, sequence, second + second, 320);
        let letters = renderer.frame_within(event, sequence, Tick::ZERO, 320);
        let lit_in = |(width, height, pixels): &(usize, usize, Vec<u8>), columns: std::ops::Range<usize>, rows: std::ops::Range<usize>| {
            assert_eq!(pixels.len(), width * height * 4);
            rows.flat_map(|row| columns.clone().map(move |column| (row * width + column) * 4 + 3)).filter(|at| pixels[*at] > 0).count()
        };
        let (dark, both) = (Scope::Histogram.picture(&black), Scope::Histogram.picture(&letters));
        let right = both.0 / 2..both.0;
        assert!(lit_in(&dark, right.clone(), 0..dark.1) == 0 && lit_in(&both, right, 0..both.1) > 0);
        assert!(lit_in(&dark, 0..dark.0 / 2, 0..dark.1) > 0);
        let (wave, parade) = (Scope::Waveform.picture(&letters), Scope::Parade.picture(&letters));
        assert!(parade.0 > wave.0 * 2 && lit_in(&parade, parade.0 * 2 / 3..parade.0, 0..parade.1) > 0);
        let round = Scope::Vectorscope.picture(&letters);
        let (side, third) = (round.0, round.0 / 3);
        assert!(lit_in(&round, third..side - third, third..side - third) > 0);
        assert_eq!(lit_in(&round, 0..side, 0..third / 2), 0, "nothing in a grey frame is far from the middle");
    }
}
