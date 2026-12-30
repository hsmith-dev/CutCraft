//! The window: the shelf of events on the left, the node's settings on the right, the sequence
//! along the bottom and what plays at the playhead in the middle.
//!
//! Every change goes through [`Document::edit`] or [`Document::change`], so the window can do
//! nothing the command line cannot.

use std::path::PathBuf;

use craft::ui::runtime::env::{RootEnv, WindowKey};
use craft::ui::runtime::frame::FrameInput;
use craft::ui::shell::AppShell;
use craft::ui::shell::app::ShellApp;
use craft_timeline::Report;
use cutcraft_doc::interchange::{self, Document as TimelineDocument};
use cutcraft_doc::{
    Asset, AssetId, AudioInfo, Content, Document, Edge, Edit, Event, Format, Library, Node, NodeId, Sequence, SequenceRef, Tick, VideoInfo,
};
use cutcraft_render::Renderer;
use egui::{Align2, CornerRadius, FontId, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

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
    /// A movie file to write the sequence to.
    movie_path: String,
    exporting: Option<Exporting>,
    viewer: Viewer,
}

/// What the preview shows.
#[derive(Default)]
struct Viewer {
    renderer: Renderer,
    /// The frame on screen, with what it is a frame of: the sequence as it was, the time and the width asked for.
    shown: Option<(Sequence, Tick, u32, egui::TextureHandle, Vec<String>)>,
}

/// A movie being written on another thread.
struct Exporting {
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
            match std::fs::read_to_string(path)
                .map_err(|error| error.to_string())
                .and_then(|text| Library::from_json(&text).map_err(|error| error.to_string()))
            {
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
            movie_path: String::new(),
            exporting: None,
            viewer: Viewer::default(),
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
    fn node_of_selected_media(&mut self) -> Option<Node> {
        let event = self.document.library().events.get(self.at.event)?;
        let Some(asset) = self.asset.and_then(|id| event.asset(id)) else {
            self.status = "Select media on the shelf first.".into();
            return None;
        };
        let length = asset.duration.min(Tick::from_seconds_f64(2.0));
        Some(Node::new(asset.name.clone(), Content::Media { asset: asset.id, source_in: Tick::ZERO }, length))
    }

    fn add_media(&mut self) {
        let path = self.media_path.trim().to_string();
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
        if !path.to_ascii_lowercase().ends_with(".mp4") {
            self.status = "Type a movie file name that ends in .mp4.".into();
            return;
        }
        let library = self.document.library();
        let (Some(event), Some(sequence)) = (library.events.get(self.at.event).cloned(), library.sequence(self.at).cloned()) else { return };
        let (send, news) = std::sync::mpsc::channel();
        let to = path.clone();
        std::thread::spawn(move || {
            let progress = send.clone();
            // A window that has gone stops the export.
            let ended = cutcraft_render::export(&event, &sequence, std::path::Path::new(&to), |done, of| {
                progress.send(ExportNews::Progress(done, of)).is_ok()
            });
            let _ = send.send(ExportNews::Ended(ended));
        });
        self.exporting = Some(Exporting { path, news, done: 0, of: 0 });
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
                self.status =
                    format!("Wrote {}: {} frames, {}{notes}", exporting.path, done.frames, if done.sound { "with sound" } else { "no sound" });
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

    fn exchange_format(&mut self) -> Option<TimelineDocument> {
        let format = std::path::Path::new(self.exchange.trim())
            .extension()
            .and_then(|extension| extension.to_str())
            .and_then(TimelineDocument::from_extension);
        if format.is_none() {
            self.status = "Type a file name that ends in .fcpxml or .otio.".into();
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

    fn top_bar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Library file");
            ui.add(egui::TextEdit::singleline(&mut self.path).desired_width(220.0).hint_text("film.cutcraft"));
            let save = if self.document.is_dirty() { "Save •" } else { "Save" };
            if ui.button(save).clicked() {
                self.save();
            }
            ui.separator();
            if ui.add_enabled(self.document.can_undo(), egui::Button::new("Undo")).clicked() {
                self.document.undo();
            }
            if ui.add_enabled(self.document.can_redo(), egui::Button::new("Redo")).clicked() {
                self.document.redo();
            }
            ui.separator();
            ui.label("Timeline document");
            ui.add(egui::TextEdit::singleline(&mut self.exchange).desired_width(220.0).hint_text("cut.fcpxml or cut.otio"));
            if ui.button("Read").clicked() {
                self.import();
            }
            if ui.button("Write").clicked() {
                self.export();
            }
            ui.separator();
            ui.label("Movie");
            ui.add(egui::TextEdit::singleline(&mut self.movie_path).desired_width(180.0).hint_text("cut.mp4"));
            if ui
                .add_enabled(self.exporting.is_none(), egui::Button::new("Export"))
                .on_hover_text("Write the sequence as an H.264 movie with AAC sound")
                .clicked()
            {
                self.export_movie();
            }
        });
    }

    fn shelf(&mut self, ui: &mut Ui) {
        ui.heading("Shelf");
        if ui.button("New event").clicked() {
            self.document.change(|library| {
                let name = format!("Event {}", library.events.len() + 1);
                library.events.push(Event::new(name));
            });
        }
        ui.add(egui::TextEdit::singleline(&mut self.media_path).hint_text("clip.mp4 or clip.mov"));
        if ui.button("Add media file").on_hover_text("Read the file and add it to the selected event").clicked() {
            self.add_media();
        }
        let library = self.document.library().clone();
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (event_index, event) in library.events.iter().enumerate() {
                egui::CollapsingHeader::new(&event.name).id_salt(("event", event_index)).default_open(true).show(ui, |ui| {
                    for (index, sequence) in event.sequences.iter().enumerate() {
                        let here = SequenceRef { event: event_index, sequence: index };
                        if ui.selectable_label(self.at == here, format!("▤ {}", sequence.name)).clicked() {
                            self.at = here;
                            self.node = None;
                            self.playhead = Tick::ZERO;
                        }
                    }
                    for asset in &event.assets {
                        let kind = if asset.video.is_some() { "▶" } else { "♪" };
                        let chosen = self.at.event == event_index && self.asset == Some(asset.id);
                        if ui.selectable_label(chosen, format!("{kind} {}  {:.1} s", asset.name, asset.duration.seconds())).clicked() {
                            self.asset = Some(asset.id);
                        }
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
        });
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
        if let Content::Title { text } = &node.content {
            let mut text = text.clone();
            ui.label("Text");
            if ui.text_edit_multiline(&mut text).changed() {
                self.edit(Edit::SetTitle { id, text });
            }
        }
        let mut enabled = node.enabled;
        if ui.checkbox(&mut enabled, "Plays").changed() {
            self.edit(Edit::SetEnabled { id, enabled });
        }
        let mut gain_db = node.gain_db;
        if ui.add(egui::Slider::new(&mut gain_db, -96.0..=24.0).text("Gain (dB)")).changed() {
            self.edit(Edit::SetGain { id, gain_db });
        }
        let mut opacity = node.opacity;
        if ui.add(egui::Slider::new(&mut opacity, 0.0..=1.0).text("Opacity")).changed() {
            self.edit(Edit::SetOpacity { id, opacity });
        }
        ui.separator();
        ui.label("Picture");
        let mut placement = node.placement;
        let mut placed = false;
        placed |= ui.add(egui::Slider::new(&mut placement.x, -1.0..=1.0).text("Across")).changed();
        placed |= ui.add(egui::Slider::new(&mut placement.y, -1.0..=1.0).text("Down")).changed();
        placed |= ui.add(egui::Slider::new(&mut placement.scale, 0.05..=4.0).logarithmic(true).text("Size")).changed();
        placed |= ui.add(egui::Slider::new(&mut placement.rotation, -180.0..=180.0).text("Turn (°)")).changed();
        if placed {
            self.edit(Edit::SetPlacement { id, placement });
        }
        let mut crop = node.crop;
        let mut cropped = false;
        cropped |= ui.add(egui::Slider::new(&mut crop.left, 0.0..=0.95).text("Crop left")).changed();
        cropped |= ui.add(egui::Slider::new(&mut crop.right, 0.0..=0.95).text("Crop right")).changed();
        cropped |= ui.add(egui::Slider::new(&mut crop.top, 0.0..=0.95).text("Crop top")).changed();
        cropped |= ui.add(egui::Slider::new(&mut crop.bottom, 0.0..=0.95).text("Crop bottom")).changed();
        if cropped {
            self.edit(Edit::SetCrop { id, crop });
        }
        if ui.button("Reset picture").clicked() {
            self.edit(Edit::SetPlacement { id, placement: Default::default() });
            self.edit(Edit::SetCrop { id, crop: Default::default() });
        }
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
            let slider = egui::Slider::new(&mut dissolve, 0.0..=4.0).text("Dissolve in (s)");
            if ui
                .add(slider)
                .on_hover_text("Dissolve from the node before this one, centred on the cut. Media needs some to spare past the cut.")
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
                if ui.small_button("◀").clicked() {
                    self.edit(Edit::Slip { id, delta: Tick(-frame.0) });
                }
                if ui.small_button("▶").clicked() {
                    self.edit(Edit::Slip { id, delta: frame });
                }
            });
        }
    }

    fn preview(&mut self, ui: &mut Ui) {
        let rect = ui.available_rect_before_wrap();
        let visuals = ui.visuals().clone();
        ui.painter().rect_filled(rect, CornerRadius::ZERO, visuals.extreme_bg_color);
        let playing = self.playing();
        let library = self.document.library();
        if let (Some(event), Some(sequence)) = (library.events.get(self.at.event), library.sequence(self.at)) {
            let time = sequence.format.rate.snap(self.playhead);
            // No more pixels than the preview has room for, in steps so that resizing does not render each frame anew.
            let wide = ((rect.width() * ui.ctx().pixels_per_point()) as u32).next_multiple_of(160).clamp(160, 1920);
            let current = self.viewer.shown.as_ref().is_some_and(|(of, at, width, _, _)| *at == time && *width == wide && of == sequence);
            if !current {
                let frame = self.viewer.renderer.frame_within(event, sequence, time, wide);
                let image = egui::ColorImage::from_rgba_unmultiplied([frame.width as usize, frame.height as usize], &frame.rgba);
                let texture = ui.ctx().load_texture("cutcraft preview", image, egui::TextureOptions::LINEAR);
                self.viewer.shown = Some((sequence.clone(), time, wide, texture, frame.notes));
            }
        }
        if let Some((_, _, _, texture, notes)) = &self.viewer.shown {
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
        ui.allocate_rect(rect, Sense::hover());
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

    fn tools(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button(if self.running { "Pause" } else { "Play" }).on_hover_text("Space").clicked() {
                self.running = !self.running;
            }
            if ui.button("To start").clicked() {
                self.playhead = Tick::ZERO;
                self.running = false;
            }
            ui.separator();
            if ui.button("Append").on_hover_text("Put the selected media at the end of the spine").clicked()
                && let Some(node) = self.node_of_selected_media()
            {
                self.edit(Edit::Append { node });
            }
            if ui.button("Insert").on_hover_text("Put the selected media in at the playhead; what follows moves later").clicked()
                && let Some(node) = self.node_of_selected_media()
            {
                self.edit(Edit::Insert { at: self.playhead, node });
            }
            if ui.button("Overwrite").on_hover_text("Put the selected media over the spine at the playhead; nothing moves").clicked()
                && let Some(node) = self.node_of_selected_media()
            {
                self.edit(Edit::Overwrite { at: self.playhead, node });
            }
            if ui.button("Attach above").clicked()
                && let Some(node) = self.node_of_selected_media()
            {
                self.edit(Edit::Attach { at: self.playhead, lane: 1, node });
            }
            if ui.button("Attach below").clicked()
                && let Some(node) = self.node_of_selected_media()
            {
                self.edit(Edit::Attach { at: self.playhead, lane: -1, node });
            }
            if ui.button("Title").on_hover_text("Attach two seconds of text at the playhead").clicked() {
                let node = Node::new("Title", Content::Title { text: "Title".into() }, Tick::from_seconds_f64(2.0));
                self.edit(Edit::Attach { at: self.playhead, lane: 2, node });
            }
            ui.separator();
            if ui.button("Cut").on_hover_text("Cut everything playing at the playhead in two").clicked() {
                self.edit(Edit::Cut { at: self.playhead, all: true });
            }
            if ui.add_enabled(self.node.is_some(), egui::Button::new("Delete")).on_hover_text("Remove the node and close the space").clicked()
                && let Some(id) = self.node
            {
                self.edit(Edit::Delete { id });
            }
            if ui.add_enabled(self.node.is_some(), egui::Button::new("Lift")).on_hover_text("Remove the node and leave a gap").clicked()
                && let Some(id) = self.node
            {
                self.edit(Edit::Lift { id });
            }
            ui.separator();
            ui.add(egui::Slider::new(&mut self.zoom, 8.0..=400.0).logarithmic(true).text("Zoom"));
            ui.label(format!("Playhead {:.2} s", self.playhead.seconds()));
        });
    }

    fn timeline(&mut self, ui: &mut Ui) {
        let Some(sequence) = self.sequence().cloned() else {
            ui.label("The event has no sequence. Add one on the shelf.");
            return;
        };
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
            let pointer = response.interact_pointer_pos();
            let mut hit = None;
            for placed in &placed {
                let node = placed.node;
                let body = Rect::from_min_max(
                    pos2(x_of(placed.start), y_of(placed.lane) + 2.0),
                    pos2(x_of(placed.start + node.duration), y_of(placed.lane) + LANE - 2.0),
                );
                if pointer.is_some_and(|pointer| body.contains(pointer)) {
                    hit = Some(node.id);
                }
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
                    Content::Media { .. } if placed.lane < 0 => "♪ ",
                    _ => "",
                };
                let text = if chosen { visuals.selection.stroke.color } else { visuals.text_color() };
                painter.with_clip_rect(body.shrink(3.0)).text(
                    body.left_center() + vec2(5.0, 0.0),
                    Align2::LEFT_CENTER,
                    format!("{mark}{}", node.name),
                    FontId::proportional(12.0),
                    text,
                );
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
            let x = x_of(self.playhead);
            painter.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(2.0, visuals.error_fg_color));
            if let Some(pointer) = pointer {
                let seconds = f64::from(((pointer.x - rect.left()) / zoom).max(0.0));
                self.playhead = sequence.format.rate.snap_nearest(Tick::from_seconds_f64(seconds));
                if response.clicked() || response.drag_started() {
                    self.node = hit;
                }
            }
        });
    }

    fn body(&mut self, ui: &mut Ui) {
        self.advance(ui);
        self.follow_export(ui);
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
        egui::Panel::right("cutcraft node").resizable(true).default_size(260.0).show(ui, |ui| self.inspector(ui));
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
        FrameInput::new(RootEnv::new())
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
        assert!(has(&after, "Fade in") && has(&after, "Crop left"));
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0));
        let outside: Vec<_> = after.iter().filter(|(at, text)| !text.trim().is_empty() && !screen.contains(*at)).collect();
        assert!(outside.is_empty(), "written outside the window: {outside:?}");
    }
}
