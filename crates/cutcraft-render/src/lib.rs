//! The frame a sequence shows at a time ([`Renderer::frame`]) and a sequence written as a movie
//! file ([`export`]).
//!
//! A frame is the sequence's size. It starts black; each picture playing at the time, from the
//! spine up through the lanes above it, is scaled to fit inside the frame, centred, and laid over
//! what is below at the node's opacity, then moved, sized, turned and cropped as the node says.
//! Titles are drawn the same way from their text. A node that fades or dissolves is laid at the
//! part of its opacity it has reached.
//!
//! The sound of a stretch of time ([`Renderer::mix`]) is two channels at the sequence's sample
//! rate: every node playing in it, in any lane, adds its media's sound at the node's gain.

use std::collections::HashMap;
use std::io::BufWriter;
use std::path::Path;

use craft_audio_dsp::biquad::{Biquad, Coeffs, FilterType};
use craft_media::isobmff::{AvcConfig, Brand, Mp4Writer, SampleEntry, TrackConfig, WriteSample, WriterOptions};
use craft_video::h264::{Encoder, EncoderConfig, PacketFormat, RateControl, YuvFrame};
use cutcraft_doc::{Colour, ColourLook, Content, Crop, Event, NodeId, Placement, Sequence, Tick, TitleStyle, Tone, Transition};

mod effects;
mod text;
use cutcraft_media::{Movie, Picture, Sound};

/// The largest frame, in pixels a side.
const MAX_SIDE: u32 = 8192;

/// A rendered frame: 8 bits a channel, rows from the top, red first, alpha last and always opaque.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// What should be in the frame and is not, and why.
    pub notes: Vec<String>,
}

/// Renders frames, keeping the movie files it has opened.
#[derive(Default)]
pub struct Renderer {
    /// Open files by path. A file that would not open is kept with why, so it is not tried again each frame.
    /// Each node has its own, so that two nodes showing different times of one file do not seek back and forth.
    movies: HashMap<(String, NodeId), Result<Movie, String>>,
    /// The last title drawn for each node, with the text and letter size it was drawn from.
    titles: HashMap<NodeId, Title>,
    /// The decoded sound of files by path, or why a file has none to give.
    sounds: HashMap<String, Result<Sound, String>>,
    /// What draws and mixes the sequences used as media inside the one this draws.
    inner: Option<Box<Renderer>>,
    /// Whether media that has a proxy shows that in place of its file: for a preview, never for what is written.
    pub proxies: bool,
    /// The last caption drawn: its text, its letter size, and its picture with how many characters it lacks.
    caption: Option<(String, u32, Drawn)>,
}

/// Text as a picture, with how many of its characters the font lacks; `None` when there was nothing to draw.
type Drawn = Option<(Picture, usize)>;

/// How many sequences deep one may be inside another. A sequence that is, by some way round, inside itself is
/// stopped here.
const DEPTH: usize = 6;

/// A title as it was last drawn.
#[derive(Default)]
struct Title {
    text: String,
    style: cutcraft_doc::TitleStyle,
    /// The height of a line, in pixels.
    size: u32,
    /// The picture, and how many characters the font had no letter for. `None` when the text draws nothing.
    drawn: Option<(Picture, usize)>,
}

/// Two channels of sound, left then right, the same length.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mix {
    pub sample_rate: u32,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    /// What should be heard and is not, and why.
    pub notes: Vec<String>,
}

/// What a picture's size of 1 is.
#[derive(Clone, Copy, PartialEq)]
enum Size {
    /// The largest size that fits inside the frame.
    Fit,
    /// One of its pixels to one of the frame's.
    Own,
}

/// How a picture looks: where it sits, what is cut away, how it is coloured and how much of what is under it shows.
#[derive(Clone, Copy)]
struct Look<'a> {
    placement: Placement,
    crop: Crop,
    colour: Colour,
    opacity: f64,
    /// The colour look the picture is put through after its colour settings, and how much of it shows.
    through: Option<(&'a ColourLook, f64)>,
}

/// A [`Colour`] worked out for every value a channel can have. Exposure and warmth change how much light there
/// is, so they are applied to light itself and not to the stored values, which are curved for the eye.
struct Grade {
    /// What each stored value of red, green and blue becomes, 0 to 255.
    curves: [[f32; 256]; 3],
    saturation: f64,
}

impl Grade {
    /// `None` for the usual settings, which change nothing.
    fn of(colour: Colour) -> Option<Grade> {
        if colour == Colour::default() {
            return None;
        }
        let light = |stored: f64| if stored <= 0.04045 { stored / 12.92 } else { ((stored + 0.055) / 1.055).powf(2.4) };
        let stored = |light: f64| if light <= 0.003_130_8 { light * 12.92 } else { 1.055 * light.powf(1.0 / 2.4) - 0.055 };
        // Warmth gives red what it takes from blue.
        let gains = [colour.warmth / 2.0, 0.0, -colour.warmth / 2.0].map(|stops| 2f64.powf(colour.exposure + stops));
        let mut curves = [[0.0; 256]; 3];
        for (channel, (curve, gain)) in curves.iter_mut().zip(gains).enumerate() {
            for (value, out) in curve.iter_mut().enumerate() {
                let lit = stored((light(value as f64 / 255.0) * gain).clamp(0.0, 1.0));
                let toned = ((lit - 0.5) * colour.contrast + 0.5).clamp(0.0, 1.0);
                // Highlights, shadows and midtones as a colour decision list has them: slope, offset, then power.
                let lifted = (toned * colour.highlights[channel] + colour.shadows[channel]).clamp(0.0, 1.0);
                *out = (colour.curved(lifted.powf(1.0 / colour.midtones[channel].max(0.01))) * 255.0) as f32;
            }
        }
        Some(Grade { curves, saturation: colour.saturation })
    }

    /// The colour of one pixel, each channel 0 to 255.
    fn apply(&self, pixel: [f64; 3]) -> [f64; 3] {
        let mut out = [0.0; 3];
        for (channel, value) in pixel.into_iter().enumerate() {
            let value = value.clamp(0.0, 255.0);
            let (low, part) = (value.floor() as usize, value.fract());
            let curve = &self.curves[channel];
            out[channel] = f64::from(curve[low]) * (1.0 - part) + f64::from(curve[(low + 1).min(255)]) * part;
        }
        let grey = 0.2126 * out[0] + 0.7152 * out[1] + 0.0722 * out[2];
        out.map(|value| (grey + (value - grey) * self.saturation).clamp(0.0, 255.0))
    }
}

/// Lays `over` on `frame`, placed, turned, cropped and coloured as `look` says.
fn lay(frame: &mut Frame, over: &Picture, size: Size, look: Look) {
    let Look { placement, crop, colour, opacity, through } = look;
    let grade = Grade::of(colour);
    if over.width == 0 || over.height == 0 || over.rgba.len() < over.width as usize * over.height as usize * 4 {
        return;
    }
    let (fw, fh) = (f64::from(frame.width), f64::from(frame.height));
    let (ow, oh) = (f64::from(over.width), f64::from(over.height));
    let scale = match size {
        Size::Fit => (fw / ow).min(fh / oh) * placement.scale,
        Size::Own => 1.0,
    };
    if !scale.is_finite() || scale <= 0.0 {
        return;
    }
    let centre = (fw / 2.0 + placement.x * fw, fh / 2.0 + placement.y * fh);
    let (sin, cos) = placement.rotation.to_radians().sin_cos();
    // The part of the picture that is kept, in its own pixels.
    let (x0, y0, x1, y1) = (crop.left * ow, crop.top * oh, ow - crop.right * ow, oh - crop.bottom * oh);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    // Where the kept part's corners land in the frame bounds the pixels to visit.
    let corners = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| {
        let (dx, dy) = ((x - ow / 2.0) * scale, (y - oh / 2.0) * scale);
        (centre.0 + dx * cos - dy * sin, centre.1 + dx * sin + dy * cos)
    });
    let low = |pick: fn(&(f64, f64)) -> f64, most: f64| corners.iter().map(pick).fold(f64::INFINITY, f64::min).floor().clamp(0.0, most) as usize;
    let high = |pick: fn(&(f64, f64)) -> f64, most: f64| corners.iter().map(pick).fold(f64::NEG_INFINITY, f64::max).ceil().clamp(0.0, most) as usize;
    let (left, right) = (low(|corner| corner.0, fw), high(|corner| corner.0, fw));
    let (top, bottom) = (low(|corner| corner.1, fh), high(|corner| corner.1, fh));
    let opacity = opacity.clamp(0.0, 1.0);
    let (sw, sh) = (over.width as usize, over.height as usize);
    let at = |px: usize, py: usize, channel: usize| f64::from(over.rgba[(py * sw + px) * 4 + channel]);
    for y in top..bottom {
        for x in left..right {
            // The centre of this frame pixel, in the picture's pixels.
            let (dx, dy) = (x as f64 + 0.5 - centre.0, y as f64 + 0.5 - centre.1);
            let sx = (dx * cos + dy * sin) / scale + ow / 2.0;
            let sy = (-dx * sin + dy * cos) / scale + oh / 2.0;
            // How far inside the kept part it is, in frame pixels: under one pixel at an edge is part cover.
            let inside = ((sx - x0).min(x1 - sx).min(sy - y0).min(y1 - sy) * scale + 0.5).clamp(0.0, 1.0);
            if inside <= 0.0 {
                continue;
            }
            let (px, py) = ((sx - 0.5).clamp(0.0, ow - 1.0), (sy - 0.5).clamp(0.0, oh - 1.0));
            let (ax, ay) = (px.floor() as usize, py.floor() as usize);
            let (bx, by) = ((ax + 1).min(sw - 1), (ay + 1).min(sh - 1));
            let (fx, fy) = (px.fract(), py.fract());
            let read = |channel: usize| {
                let upper = at(ax, ay, channel) * (1.0 - fx) + at(bx, ay, channel) * fx;
                let lower = at(ax, by, channel) * (1.0 - fx) + at(bx, by, channel) * fx;
                upper * (1.0 - fy) + lower * fy
            };
            let cover = read(3) / 255.0 * opacity * inside;
            let out = (y * frame.width as usize + x) * 4;
            let pixel = [read(0), read(1), read(2)];
            let pixel = grade.as_ref().map_or(pixel, |grade| grade.apply(pixel));
            let pixel = through.map_or(pixel, |(table, strength)| {
                let looked = table.sample(pixel.map(|value| value / 255.0));
                [0, 1, 2].map(|channel| pixel[channel] + (looked[channel] * 255.0 - pixel[channel]) * strength)
            });
            for (channel, value) in pixel.into_iter().enumerate() {
                let under = f64::from(frame.rgba[out + channel]);
                frame.rgba[out + channel] = (value * cover + under * (1.0 - cover)).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

impl Renderer {
    pub fn new() -> Renderer {
        Renderer::default()
    }

    /// The frame `sequence` shows at `time`. `event` is the one the sequence is in: its media is the sequence's.
    pub fn frame(&mut self, event: &Event, sequence: &Sequence, time: Tick) -> Frame {
        self.frame_within(event, sequence, time, MAX_SIDE)
    }

    /// [`Renderer::frame`] made smaller, in the sequence's shape, so that it is at most `wide` pixels wide: for a
    /// preview, which needs no more pixels than it has room to show.
    pub fn frame_within(&mut self, event: &Event, sequence: &Sequence, time: Tick, wide: u32) -> Frame {
        self.frame_inside(event, sequence, time, wide, 0)
    }

    fn frame_inside(&mut self, event: &Event, sequence: &Sequence, time: Tick, wide: u32, depth: usize) -> Frame {
        let full = (sequence.format.width.clamp(2, MAX_SIDE), sequence.format.height.clamp(2, MAX_SIDE));
        let width = full.0.min(wide.max(2));
        let height = ((u64::from(full.1) * u64::from(width) / u64::from(full.0)) as u32).max(2);
        let mut frame = Frame { width, height, rgba: [0, 0, 0, 255].repeat(width as usize * height as usize), notes: Vec::new() };
        let time = sequence.format.rate.snap(time.max(Tick::ZERO));
        let one = sequence.format.rate.frame_duration().max(Tick(1));
        let mut playing: Vec<_> = sequence
            .spans()
            .into_iter()
            .filter(|span| span.lane >= 0 && span.node.enabled)
            .filter_map(|span| span.levels(time).map(|(level, _)| (span, level)))
            .collect();
        playing.sort_by_key(|(span, _)| span.lane);
        for (span, level) in playing {
            let node = span.node;
            let (mut placement, opacity) = node.pose_at(time - span.start);
            let mut crop = node.crop;
            let yet = 1.0 - span.arrived(time);
            match node.transition {
                // What is still covered is cut from the right of what the crop leaves.
                Transition::Wipe => crop.right += (1.0 - crop.left - crop.right).max(0.0) * yet,
                Transition::WipeFromRight => crop.left += (1.0 - crop.left - crop.right).max(0.0) * yet,
                Transition::WipeFromTop => crop.bottom += (1.0 - crop.top - crop.bottom).max(0.0) * yet,
                Transition::WipeFromBottom => crop.top += (1.0 - crop.top - crop.bottom).max(0.0) * yet,
                Transition::Slide => placement.x += yet,
                Transition::SlideFromLeft => placement.x -= yet,
                Transition::SlideFromTop => placement.y -= yet,
                Transition::SlideFromBottom => placement.y += yet,
                Transition::Dissolve | Transition::Dip => {}
            }
            let through = node.colour.look.filter(|_| node.colour.look_strength > 0.0).and_then(|id| {
                let found = event.looks.iter().find(|look| look.id == id);
                if found.is_none() {
                    frame.notes.push(format!("\"{}\" is put through a colour look the event does not have", node.name));
                }
                Some((found?, node.colour.look_strength))
            });
            // The look is not a setting to work out curves for.
            let colour = Colour { look: None, look_strength: 1.0, ..node.colour };
            let look = Look { placement, crop, colour, opacity: opacity * level, through };
            match &node.content {
                Content::Gap => {}
                Content::Title { text } => {
                    // A line of a title is a tenth of the frame's height at size 1.
                    let size = (f64::from(height) / 10.0 * placement.scale).round().clamp(4.0, 2000.0) as u32;
                    let title = self.titles.entry(node.id).or_default();
                    if title.text != *text || title.size != size || title.style != node.style {
                        *title = Title { text: text.clone(), size, style: node.style, drawn: text::picture(text, size as f32, node.style) };
                    }
                    if let Some((picture, missing)) = &title.drawn {
                        lay(&mut frame, &effects::apply(picture, &node.effects), Size::Own, look);
                        if *missing > 0 {
                            frame.notes.push(format!("the title \"{}\" has {missing} characters the title font cannot draw", node.name));
                        }
                    }
                }
                Content::Media { asset, source_in } => {
                    let Some(asset) = event.asset(*asset) else {
                        frame.notes.push(format!("\"{}\" uses media the event does not have", node.name));
                        continue;
                    };
                    // Grouped angles show the media of the angle the node is set to.
                    let Some((asset, later)) = event.played(asset.id, node.angle) else {
                        frame.notes.push(format!("\"{}\" is set to angle {}, which \"{}\" does not have", node.name, node.angle + 1, asset.name));
                        continue;
                    };
                    let source_in = &(*source_in + later);
                    if asset.video.is_none() {
                        continue;
                    }
                    if let Some(index) = asset.sequence {
                        let Some(inside) = event.sequences.get(index).filter(|_| depth < DEPTH) else {
                            frame.notes.push(format!("\"{}\" is a sequence that is missing, or that is inside itself", node.name));
                            continue;
                        };
                        let at = (*source_in + node.media_at(time - span.start, one)).max(Tick::ZERO);
                        let proxies = self.proxies;
                        let inner = self.inner.get_or_insert_default();
                        inner.proxies = proxies;
                        let drawn = inner.frame_inside(event, inside, at, width, depth + 1);
                        frame.notes.extend(drawn.notes);
                        let drawn = Picture { width: drawn.width, height: drawn.height, rgba: drawn.rgba };
                        lay(&mut frame, &effects::apply(&drawn, &node.effects), Size::Fit, look);
                        continue;
                    }
                    let Some(path) = asset.proxy.as_ref().filter(|_| self.proxies).or(asset.path.as_ref()) else {
                        frame.notes.push(format!("\"{}\" has no file", node.name));
                        continue;
                    };
                    let movie =
                        self.movies.entry((path.clone(), node.id)).or_insert_with(|| Movie::open(Path::new(path)).map_err(|error| error.to_string()));
                    let picture = match movie {
                        // During a dissolve a node plays before its start or after its end.
                        Ok(movie) => {
                            movie.picture_at((*source_in + node.media_at(time - span.start, one)).max(Tick::ZERO)).map_err(|error| error.to_string())
                        }
                        Err(error) => Err(error.clone()),
                    };
                    match picture {
                        Ok(picture) => lay(&mut frame, &effects::apply(picture, &node.effects), Size::Fit, look),
                        Err(error) => frame.notes.push(format!("{path}: {error}")),
                    }
                }
            }
        }
        // Captions drawn into the picture lie over everything, low in the frame: not those of a sequence inside.
        if depth == 0
            && sequence.burn_captions
            && let Some(caption) = cutcraft_doc::captions::at(&sequence.captions, time)
        {
            // A line of a caption is an eighteenth of the frame's height, light on a plate, with a line around it.
            let style = TitleStyle { backing: 0.5, outline: 0.5, ..TitleStyle::default() };
            let size = (f64::from(height) / 18.0).round().clamp(4.0, 2000.0) as u32;
            if self.caption.as_ref().is_none_or(|(text, drawn_at, _)| *text != caption.text || *drawn_at != size) {
                self.caption = Some((caption.text.clone(), size, text::picture(&caption.text, size as f32, style)));
            }
            if let Some((_, _, Some((picture, missing)))) = &self.caption {
                // Its lower edge a twentieth of the frame's height above the frame's, whatever its number of lines.
                let y = 0.45 - f64::from(picture.height) / 2.0 / f64::from(height);
                let look = Look {
                    placement: Placement { y, ..Placement::default() },
                    crop: Crop::default(),
                    colour: Colour::default(),
                    opacity: 1.0,
                    through: None,
                };
                lay(&mut frame, picture, Size::Own, look);
                if *missing > 0 {
                    frame.notes.push(format!("the caption has {missing} characters the caption font cannot draw"));
                }
            }
        }
        frame
    }
}

/// How many samples before a block a node with a cut is heard from, for the cut to settle.
const LEAD: u64 = 4096;

impl Renderer {
    /// The sound of `sequence` for `frames` samples from sample `start`, at the sequence's sample rate.
    pub fn mix(&mut self, event: &Event, sequence: &Sequence, start: u64, frames: usize) -> Mix {
        self.mix_inside(event, sequence, start, frames, 0)
    }

    fn mix_inside(&mut self, event: &Event, sequence: &Sequence, start: u64, frames: usize, depth: usize) -> Mix {
        let rate = sequence.format.sample_rate.max(1);
        let mut mix = Mix { sample_rate: rate, left: vec![0.0; frames], right: vec![0.0; frames], notes: Vec::new() };
        let seconds = |sample: u64| sample as f64 / f64::from(rate);
        let (from, until) = (seconds(start), seconds(start + frames as u64));
        for span in sequence.spans() {
            let node = span.node;
            let Content::Media { asset, source_in } = &node.content else { continue };
            let (node_from, node_until) = (span.from.seconds(), span.until.seconds());
            let node_start = span.start.seconds();
            // A held frame makes no sound.
            if !node.enabled || node.held || node_until <= from || node_from >= until {
                continue;
            }
            let Some(asset) = event.asset(*asset) else { continue };
            // Grouped angles sound the media of the angle the node is set to hear, or else of the one it shows.
            let heard = node.sound_angle.unwrap_or(node.angle);
            let Some((asset, later)) = event.played(asset.id, heard) else {
                mix.notes.push(format!("\"{}\" is set to angle {}, which \"{}\" does not have", node.name, heard + 1, asset.name));
                continue;
            };
            let source_in = &(*source_in + later);
            if asset.audio.is_none() {
                continue;
            }
            // Where in the media, in seconds, the node is at a moment of the sequence.
            let node_end = node_start + node.duration.seconds();
            let media_at = |time: f64| {
                let played = if node.backwards { node_end - time } else { time - node_start };
                (source_in.seconds() + played * node.speed).max(0.0)
            };
            // A cut settles on the sound from a little before the block, so that sound is made too.
            // Evening out follows how loud the sound has been for longer than a cut rings, so it hears more.
            let tone = node.tone;
            let shaped = tone.low_cut > 0.0 || tone.high_cut > 0.0 || tone.bass_db != 0.0 || tone.mid_db != 0.0 || tone.treble_db != 0.0;
            let lead = if tone.even > 0.0 {
                start.min(u64::from(rate) / 2) as usize
            } else if shaped {
                start.min(LEAD) as usize
            } else {
                0
            };
            let begin = start - lead as u64;
            let from = seconds(begin);
            let inside;
            // The samples to read, how many there are to a second, and which of them the first one is.
            let (left, right, step, first): (&[f32], &[f32], f64, f64) = if let Some(index) = asset.sequence {
                let Some(within) = event.sequences.get(index).filter(|_| depth < DEPTH) else {
                    mix.notes.push(format!("\"{}\" is a sequence that is missing, or that is inside itself", node.name));
                    continue;
                };
                // The stretch of the sequence inside that this block hears, mixed at its own rate.
                let step = f64::from(within.format.sample_rate.max(1));
                let (a, b) = (media_at(from.max(node_from)), media_at(until.min(node_until)));
                let (early, late) = (a.min(b), a.max(b));
                let first = (early * step).floor() as u64;
                let count = ((late - early).max(0.0) * step).ceil() as usize + 3;
                inside = self.inner.get_or_insert_default().mix_inside(event, within, first, count, depth + 1);
                mix.notes.extend(inside.notes.iter().cloned());
                (&inside.left, &inside.right, step, first as f64)
            } else {
                let Some(path) = &asset.path else {
                    mix.notes.push(format!("\"{}\" has no file", node.name));
                    continue;
                };
                let sound =
                    self.sounds.entry(path.clone()).or_insert_with(|| cutcraft_media::sound(Path::new(path)).map_err(|error| error.to_string()));
                match sound {
                    Ok(sound) => {
                        let left = &sound.channels[0];
                        (left, sound.channels.get(1).unwrap_or(left), f64::from(sound.sample_rate), 0.0)
                    }
                    Err(error) => {
                        mix.notes.push(format!("{path}: {error}"));
                        continue;
                    }
                }
            };
            let (mut own_left, mut own_right) = (vec![0.0f32; lead + frames], vec![0.0f32; lead + frames]);
            for at in 0..lead + frames {
                let time = seconds(begin + at as u64);
                if time < node_from || time >= node_until {
                    continue;
                }
                // Where this moment is in the file, between two of its samples.
                // A node at another speed plays its sound higher or lower with it.
                let position = (media_at(time) * step - first).max(0.0);
                let index = position.floor() as usize;
                let part = (position - position.floor()) as f32;
                let read = |channel: &[f32]| match (channel.get(index), channel.get(index + 1)) {
                    (Some(a), Some(b)) => a + (b - a) * part,
                    (Some(a), None) => *a,
                    _ => 0.0,
                };
                (own_left[at], own_right[at]) = (read(left), read(right));
            }
            for (kind, hertz) in [(FilterType::HighPass, node.tone.low_cut), (FilterType::LowPass, node.tone.high_cut)] {
                if hertz > 0.0 {
                    // No cut can be set above what the sequence's rate can carry.
                    let cut = Coeffs::design(kind, f64::from(rate), hertz.min(f64::from(rate) * 0.45), std::f64::consts::FRAC_1_SQRT_2, 0.0);
                    Biquad::new().process(&cut, &mut own_left);
                    Biquad::new().process(&cut, &mut own_right);
                }
            }
            // More or less of the low, the middle and the high sound.
            let [low, middle, high] = Tone::BAND_HERTZ;
            let bands = [
                (FilterType::LowShelf, low, tone.bass_db),
                (FilterType::Peaking, middle, tone.mid_db),
                (FilterType::HighShelf, high, tone.treble_db),
            ];
            for (kind, hertz, decibels) in bands {
                if decibels != 0.0 {
                    let band = Coeffs::design(kind, f64::from(rate), hertz.min(f64::from(rate) * 0.45), std::f64::consts::FRAC_1_SQRT_2, decibels);
                    Biquad::new().process(&band, &mut own_left);
                    Biquad::new().process(&band, &mut own_right);
                }
            }
            // Evened out: what is louder than a level that falls as `even` rises is pulled down to a quarter as far over it.
            if tone.even > 0.0 {
                use craft_audio_dsp::AudioEffect;
                let mut press = craft_audio_dsp::effects::Compressor::new(rate as f32, 2);
                for (name, value) in [("threshold", -40.0 * tone.even as f32), ("ratio", 4.0), ("detector", 1.0)] {
                    press.set_param(name, value);
                }
                press.reset();
                press.process(&mut [&mut own_left, &mut own_right]);
            }
            // To one side, the other side's sound fades and this side's stays as it was.
            let sides = craft_audio_dsp::pan::gains(node.tone.pan as f32, craft_audio_dsp::pan::PanLaw::Zero);
            let steady = node.levels.is_empty().then(|| 10f64.powf(node.gain_db / 20.0) as f32);
            for at in 0..frames {
                let time = seconds(start + at as u64);
                if time < node_from || time >= node_until {
                    continue;
                }
                let level = span.levels_at(time).map_or(0.0, |(_, sound)| sound) as f32;
                let gain = steady.unwrap_or_else(|| 10f64.powf(node.gain_at(time - node_start) / 20.0) as f32);
                mix.left[at] += own_left[lead + at] * gain * level * sides.0;
                mix.right[at] += own_right[lead + at] * gain * level * sides.1;
            }
        }
        mix
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportError {
    /// The sequence has nothing in it.
    Empty,
    Io(String),
    Encode(String),
    /// The caller stopped it. The file was removed.
    Stopped,
    /// A file of sound alone was asked for, and nothing in the sequence has sound.
    NoSound,
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExportError::Empty => write!(f, "the sequence is empty"),
            ExportError::Io(why) => write!(f, "cannot write the file: {why}"),
            ExportError::Encode(why) => write!(f, "cannot encode the picture: {why}"),
            ExportError::Stopped => write!(f, "stopped"),
            ExportError::NoSound => write!(f, "nothing in the sequence has sound"),
        }
    }
}

impl std::error::Error for ExportError {}

/// What [`export`] wrote.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Exported {
    pub frames: u64,
    pub width: u32,
    pub height: u32,
    /// Whether the movie has a sound track. It has one when anything in the sequence has sound.
    pub sound: bool,
    /// What should be in the movie and is not, each with the number of frames it is missing from.
    pub notes: Vec<(String, u64)>,
}

/// A frame as the bytes of a PNG file.
pub fn png(frame: &Frame) -> Result<Vec<u8>, String> {
    let mut png = Vec::new();
    craft_png::write_8bit(&mut png, frame.width, frame.height, craft_png::Layout::Rgba, &frame.rgba).map_err(|error| error.to_string())?;
    Ok(png)
}

impl Exported {
    /// What was written, in a few words.
    pub fn said(&self) -> String {
        match (self.width, self.sound) {
            (0, _) => format!("the sound of {} frames", self.frames),
            (_, true) => format!("{} frames, {}x{}, with sound", self.frames, self.width, self.height),
            (_, false) => format!("{} frames, {}x{}, no sound", self.frames, self.width, self.height),
        }
    }
}

/// What kind of file [`export_as`] writes to a path, by its extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Written {
    /// An MP4 file: picture and sound.
    Movie,
    /// A WAV file: the sound alone.
    Sound,
}

/// What [`export_as`] writes to `path`: `None` when its extension is not one it writes.
pub fn written_as(path: &Path) -> Option<Written> {
    let extension = path.extension()?.to_str()?;
    [("mp4", Written::Movie), ("wav", Written::Sound)].into_iter().find(|(name, _)| extension.eq_ignore_ascii_case(name)).map(|(_, written)| written)
}

/// The extensions [`export_as`] writes, for telling someone who gave another.
pub const WRITTEN: &str = "the extension must be .mp4, or .wav for the sound alone";

fn has_sound(event: &Event, sequence: &Sequence) -> bool {
    sequence.placed().iter().any(|placed| match &placed.node.content {
        Content::Media { asset, .. } => placed.node.enabled && !placed.node.held && event.asset(*asset).is_some_and(|asset| asset.audio.is_some()),
        _ => false,
    })
}

/// Writes a smaller movie of the media `id` of `event` to `path`, no wider than `wide`, for a preview to show in
/// place of the media's file: all of the media, in its own time, with its sound.
pub fn make_proxy(
    event: &Event,
    id: cutcraft_doc::AssetId,
    path: &Path,
    wide: u32,
    progress: impl FnMut(u64, u64) -> bool,
) -> Result<Exported, ExportError> {
    let unsuited = |why: &str| ExportError::Encode(why.to_string());
    let asset = event.asset(id).ok_or_else(|| unsuited("the event has no such media"))?;
    let video = asset.video.ok_or_else(|| unsuited("the media has no picture to make smaller"))?;
    let Some(own) = asset.path.as_deref().filter(|_| asset.sequence.is_none() && asset.angles.is_empty()) else {
        return Err(unsuited("the media has no file of its own"));
    };
    if cutcraft_media::is_still(Path::new(own)) {
        return Err(unsuited("a still picture needs no proxy"));
    }
    if written_as(path) != Some(Written::Movie) {
        return Err(unsuited("a proxy is an .mp4 movie"));
    }
    // All of the media as the one node of a sequence of its own size and rate.
    let format = cutcraft_doc::Format { width: video.width, height: video.height, rate: video.rate, ..cutcraft_doc::Format::default() };
    let mut whole = Sequence::new(asset.name.clone(), format);
    let node = cutcraft_doc::Node::new(asset.name.clone(), Content::Media { asset: id, source_in: Tick::ZERO }, asset.duration);
    whole.apply(cutcraft_doc::Edit::Append { node }, &event.media_lengths()).map_err(|error| unsuited(&error.to_string()))?;
    let delivery = Delivery { wide: Some(wide.clamp(16, video.width.max(16))), quality: Quality::Small, ..Delivery::default() };
    export_as(event, &whole, path, delivery, progress)
}

/// How loud a sequence is, heard whole, as broadcasters measure it (ITU-R BS.1770).
#[derive(Clone, Debug, PartialEq)]
pub struct Loudness {
    /// The loudness of all of it, in LUFS. `None` when it is silent, or too short to measure.
    pub integrated: Option<f64>,
    /// The highest the sound goes between its samples, in decibels below full scale. `None` when it is silent.
    pub true_peak: Option<f64>,
    /// How far its loud parts are from its quiet ones, in LU.
    pub range: f64,
    /// What should be heard and is not, and why.
    pub notes: Vec<String>,
}

impl Loudness {
    /// The measurement in a line of words.
    pub fn said(&self) -> String {
        match (self.integrated, self.true_peak) {
            (Some(loud), Some(peak)) => format!("{loud:.1} LUFS over all of it, peaks at {peak:.1} dBTP, a range of {:.1} LU", self.range),
            (None, Some(peak)) => format!("too short or too quiet to measure, peaks at {peak:.1} dBTP"),
            _ => "silent".to_string(),
        }
    }
}

/// Measures how loud `sequence` is from its start to its end. `progress` is told how many seconds have been heard
/// of how many, and stops the measuring by answering `false`, which gives `None`.
pub fn loudness(event: &Event, sequence: &Sequence, mut progress: impl FnMut(u64, u64) -> bool) -> Option<Loudness> {
    let rate = sequence.format.sample_rate.max(1);
    let samples = (sequence.extent().seconds().max(0.0) * f64::from(rate)).ceil() as u64;
    let mut meter = craft_audio_dsp::loudness::LoudnessMeter::new(f64::from(rate), 2);
    let mut renderer = Renderer::new();
    let mut notes: Vec<String> = Vec::new();
    let mut heard = 0u64;
    while heard < samples {
        // A second at a time.
        let block = (samples - heard).min(u64::from(rate)) as usize;
        let mix = renderer.mix(event, sequence, heard, block);
        meter.process(&[&mix.left, &mix.right]);
        for note in mix.notes {
            if !notes.contains(&note) {
                notes.push(note);
            }
        }
        heard += block as u64;
        if !progress(heard / u64::from(rate), samples / u64::from(rate)) {
            return None;
        }
    }
    let real = |value: f64| Some(value).filter(|value| value.is_finite() && *value > -200.0);
    let peak = meter.true_peak();
    let true_peak = if peak > 0.0 { real(20.0 * peak.log10()) } else { None };
    let range = meter.loudness_range();
    Some(Loudness { integrated: real(meter.integrated()), true_peak, range: if range.is_finite() { range } else { 0.0 }, notes })
}

/// Writes the sound of `frames` frames of `sequence` from frame `first` to `path` as a WAV file: two channels of
/// 24-bit samples at the sequence's rate.
fn export_sound(
    event: &Event,
    sequence: &Sequence,
    path: &Path,
    (first, frames): (u64, u64),
    mut progress: impl FnMut(u64, u64) -> bool,
) -> Result<Exported, ExportError> {
    use std::io::Write;
    if !has_sound(event, sequence) {
        return Err(ExportError::NoSound);
    }
    let rate = sequence.format.rate;
    let sample_rate = sequence.format.sample_rate.max(1);
    let samples_to = |frame: u64| (u128::from(frame) * u128::from(sample_rate) * rate.den.max(1) as u128 / rate.num.max(1) as u128) as u64;
    let (from, until) = (samples_to(first), samples_to(first + frames));
    // A WAV file says how long it is in 32 bits.
    let Some(bytes) = (until - from).checked_mul(6).and_then(|bytes| u32::try_from(bytes).ok()).filter(|bytes| *bytes <= u32::MAX - 36) else {
        return Err(ExportError::Encode("the sequence is too long for a WAV file".into()));
    };
    let io = |error: std::io::Error| ExportError::Io(error.to_string());
    let file = std::fs::File::create(path).map_err(io)?;
    let result = (|| {
        let mut file = BufWriter::new(file);
        let mut head = Vec::with_capacity(44);
        head.extend_from_slice(b"RIFF");
        head.extend_from_slice(&(36 + bytes).to_le_bytes());
        head.extend_from_slice(b"WAVEfmt ");
        head.extend_from_slice(&16u32.to_le_bytes());
        // Whole-number samples, two channels.
        head.extend_from_slice(&1u16.to_le_bytes());
        head.extend_from_slice(&2u16.to_le_bytes());
        head.extend_from_slice(&sample_rate.to_le_bytes());
        head.extend_from_slice(&sample_rate.saturating_mul(6).to_le_bytes());
        head.extend_from_slice(&6u16.to_le_bytes());
        head.extend_from_slice(&24u16.to_le_bytes());
        head.extend_from_slice(b"data");
        head.extend_from_slice(&bytes.to_le_bytes());
        file.write_all(&head).map_err(io)?;
        let mut renderer = Renderer::new();
        let mut exported = Exported { frames, width: 0, height: 0, sound: true, notes: Vec::new() };
        let (mut mixed, mut both, mut coded) = (from, Vec::new(), Vec::new());
        for index in 0..frames {
            let until = samples_to(first + index + 1);
            let mix = renderer.mix(event, sequence, mixed, (until - mixed) as usize);
            for text in &mix.notes {
                match exported.notes.iter_mut().find(|(have, _)| have == text) {
                    Some((_, count)) => *count += 1,
                    None => exported.notes.push((text.clone(), 1)),
                }
            }
            both.clear();
            both.extend(mix.left.iter().zip(&mix.right).flat_map(|(left, right)| [*left, *right]));
            coded.clear();
            craft_audio::pcm_export::encode(
                craft_audio::pcm_export::PcmContainer::Wav,
                &both,
                craft_audio::pcm_export::SampleFormat::Int24,
                &mut coded,
            );
            file.write_all(&coded).map_err(io)?;
            mixed = until;
            if !progress(index + 1, frames) {
                return Err(ExportError::Stopped);
            }
        }
        file.into_inner().map_err(|error| ExportError::Io(error.to_string()))?.sync_all().map_err(io)?;
        Ok(exported)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(path);
    }
    result
}

/// The three planes of a frame as BT.709 video-range Y'CbCr, the colour sampled once for every two by two pixels.
fn planes(frame: &Frame, width: usize, height: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let stride = frame.width as usize * 4;
    let mut y = vec![0u8; width * height];
    let (cw, ch) = (width / 2, height / 2);
    let mut u = vec![0u8; cw * ch];
    let mut v = vec![0u8; cw * ch];
    let pixel = |px: usize, py: usize| {
        let at = py * stride + px * 4;
        (f32::from(frame.rgba[at]), f32::from(frame.rgba[at + 1]), f32::from(frame.rgba[at + 2]))
    };
    for py in 0..height {
        for px in 0..width {
            let (r, g, b) = pixel(px, py);
            y[py * width + px] = (16.0 + (0.2126 * r + 0.7152 * g + 0.0722 * b) * 219.0 / 255.0).round().clamp(16.0, 235.0) as u8;
        }
    }
    for cy in 0..ch {
        for cx in 0..cw {
            let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (pr, pg, pb) = pixel(cx * 2 + dx, cy * 2 + dy);
                r += pr / 4.0;
                g += pg / 4.0;
                b += pb / 4.0;
            }
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            u[cy * cw + cx] = (128.0 + (b - luma) / 1.8556 * 224.0 / 255.0).round().clamp(16.0, 240.0) as u8;
            v[cy * cw + cx] = (128.0 + (r - luma) / 1.5748 * 224.0 / 255.0).round().clamp(16.0, 240.0) as u8;
        }
    }
    (y, u, v)
}

/// How closely a movie keeps the picture: a closer one is a larger file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Quality {
    /// A small file, for sending.
    Small,
    #[default]
    Good,
    /// A large file, for keeping or for more work.
    Best,
}

/// Which part of a sequence a movie holds, and how.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Delivery {
    /// The movie's width in pixels when it is to be narrower than the sequence; its height keeps the shape.
    pub wide: Option<u32>,
    pub quality: Quality,
    /// Where in the sequence the movie starts.
    pub from: Tick,
    /// Where it ends: the sequence's end when `None`.
    pub until: Option<Tick>,
}

/// Writes all of `sequence` to `path` at its own size: [`export_as`] with nothing chosen.
pub fn export(event: &Event, sequence: &Sequence, path: &Path, progress: impl FnMut(u64, u64) -> bool) -> Result<Exported, ExportError> {
    export_as(event, sequence, path, Delivery::default(), progress)
}

/// Writes `sequence` to `path` as an MP4 file: the picture as H.264 and, when anything in it has sound, the sound as AAC.
/// A path ending in `.wav` gets the sound alone ([`written_as`]).
/// `progress` is told the frames done and the frames in all after each frame; returning `false` stops the export.
pub fn export_as(
    event: &Event,
    sequence: &Sequence,
    path: &Path,
    delivery: Delivery,
    mut progress: impl FnMut(u64, u64) -> bool,
) -> Result<Exported, ExportError> {
    let rate = sequence.format.rate;
    let end = u64::try_from(rate.frame_at(sequence.extent())).unwrap_or(0);
    let frame_of = |time: Tick| u64::try_from(rate.frame_at(time.max(Tick::ZERO))).unwrap_or(0).min(end);
    let first = frame_of(delivery.from);
    let frames = delivery.until.map_or(end, frame_of).saturating_sub(first);
    if frames == 0 {
        return Err(ExportError::Empty);
    }
    if written_as(path) == Some(Written::Sound) {
        return export_sound(event, sequence, path, (first, frames), progress);
    }
    let (Ok(fps_num), Ok(fps_den)) = (u32::try_from(rate.num), u32::try_from(rate.den)) else {
        return Err(ExportError::Encode("the frame rate is out of range".into()));
    };
    // The encoder takes even sizes: an odd side loses its last row or column of pixels.
    let full = (sequence.format.width.clamp(2, MAX_SIDE), sequence.format.height.clamp(2, MAX_SIDE));
    let wide = delivery.wide.map_or(full.0, |wide| wide.clamp(2, full.0));
    let width = (wide / 2) * 2;
    let height = ((((u64::from(full.1) * u64::from(wide) / u64::from(full.0)) as u32).max(2)) / 2) * 2;
    let mut config = EncoderConfig::new(width, height, fps_num, fps_den);
    config.rate = RateControl::Crf(match delivery.quality {
        Quality::Small => 28.0,
        Quality::Good => 20.0,
        Quality::Best => 14.0,
    });
    config.bframes = 0;
    config.format = PacketFormat::LengthPrefixed;
    config.writer = format!("CutCraft {}", env!("CARGO_PKG_VERSION"));
    let mut encoder = Encoder::new(config).map_err(|error| ExportError::Encode(error.to_string()))?;
    let avc = AvcConfig::parse(&encoder.avcc()).map_err(|error| ExportError::Encode(error.to_string()))?;
    let entry = SampleEntry::avc(avc, width as u16, height as u16);

    let io = |error: std::io::Error| ExportError::Io(error.to_string());
    let mux = |error: craft_media::isobmff::Error| ExportError::Io(error.to_string());
    let file = std::fs::File::create(path).map_err(io)?;
    let result = (|| {
        let mut writer = Mp4Writer::new(BufWriter::new(file), WriterOptions::new(Brand::Mp4)).map_err(mux)?;
        let track = writer.add_track(TrackConfig::new(entry, fps_num)).map_err(mux)?;
        let mut renderer = Renderer::new();
        let mut exported = Exported { frames, width, height, sound: false, notes: Vec::new() };
        let sample_rate = sequence.format.sample_rate;
        let has_sound = has_sound(event, sequence);
        let audio = |error: craft_audio::AudioError| ExportError::Encode(error.to_string());
        let mut sound = None;
        if has_sound {
            let options = craft_audio::EncodeOptions::new(craft_audio::EncodeFormat::Aac);
            let coder = craft_audio::PacketEncoder::new(craft_media::CodecId::Aac, &options, sample_rate, 2).map_err(audio)?;
            let mut config = TrackConfig::new(SampleEntry::aac(coder.extradata(), 2, sample_rate), sample_rate);
            // The coder's first samples are its own run-in, not the sequence's sound.
            config.media_start = Some(i64::from(coder.priming()));
            config.roll_distance = Some(-1);
            sound = Some((writer.add_track(config).map_err(mux)?, coder));
            exported.sound = true;
        }
        let note = |notes: &mut Vec<(String, u64)>, text: &String| match notes.iter_mut().find(|(have, _)| have == text) {
            Some((_, count)) => *count += 1,
            None => notes.push((text.clone(), 1)),
        };
        let write_sound = |writer: &mut Mp4Writer<BufWriter<std::fs::File>>, track: usize, packets: Vec<craft_audio::EncodedPacket>| {
            for packet in packets {
                let sample = WriteSample { data: &packet.data, duration: packet.duration, composition_offset: 0, is_sync: true };
                writer.write_sample(track, sample).map_err(mux)?;
            }
            Ok::<(), ExportError>(())
        };
        let samples_to = |frame: u64| (u128::from(frame) * u128::from(sample_rate) * u128::from(fps_den) / u128::from(fps_num)) as u64;
        let mut mixed = samples_to(first);
        let write = |writer: &mut Mp4Writer<BufWriter<std::fs::File>>, packets: Vec<craft_video::h264::Packet>| {
            for packet in packets {
                let offset = i32::try_from((packet.pts - packet.dts).saturating_mul(i64::from(fps_den))).unwrap_or(0);
                let sample = WriteSample { data: &packet.data, duration: fps_den, composition_offset: offset, is_sync: packet.keyframe };
                writer.write_sample(track, sample).map_err(mux)?;
            }
            Ok::<(), ExportError>(())
        };
        for index in 0..frames {
            let frame = renderer.frame_within(event, sequence, rate.tick_of((first + index) as i64), wide);
            for text in &frame.notes {
                note(&mut exported.notes, text);
            }
            if let Some((sound_track, coder)) = &mut sound {
                // The sound up to the end of this frame goes in the file beside the frame.
                let until = samples_to(first + index + 1);
                let mix = renderer.mix(event, sequence, mixed, (until - mixed) as usize);
                for text in &mix.notes {
                    note(&mut exported.notes, text);
                }
                let packets = coder.encode(&[&mix.left, &mix.right], mix.left.len()).map_err(audio)?;
                write_sound(&mut writer, *sound_track, packets)?;
                mixed = until;
            }
            let (y, u, v) = planes(&frame, width as usize, height as usize);
            let picture = YuvFrame { y: &y, u: &u, v: &v, y_stride: width as usize, uv_stride: width as usize / 2 };
            let packets = encoder.encode(&picture, index as i64).map_err(|error| ExportError::Encode(error.to_string()))?;
            write(&mut writer, packets)?;
            if !progress(index + 1, frames) {
                return Err(ExportError::Stopped);
            }
        }
        write(&mut writer, encoder.flush())?;
        if let Some((sound_track, coder)) = &mut sound {
            write_sound(&mut writer, *sound_track, coder.finish().map_err(audio)?)?;
        }
        writer.finish().map_err(mux)?.into_inner().map_err(|error| ExportError::Io(error.to_string()))?.sync_all().map_err(io)?;
        Ok(exported)
    })();
    if result.is_err() {
        // What was written so far is not a movie.
        let _ = std::fs::remove_file(path);
    }
    result
}
