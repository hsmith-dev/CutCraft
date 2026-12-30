//! The frame a sequence shows at a time ([`Renderer::frame`]) and a sequence written as a movie
//! file ([`export`]).
//!
//! A frame is the sequence's size. It starts black; each picture playing at the time, from the
//! spine up through the lanes above it, is scaled to fit inside the frame, centred, and laid over
//! what is below at the node's opacity. Titles are not drawn here yet: a frame that has one says so
//! in its notes.

use std::collections::HashMap;
use std::io::BufWriter;
use std::path::Path;

use craft_media::isobmff::{AvcConfig, Brand, Mp4Writer, SampleEntry, TrackConfig, WriteSample, WriterOptions};
use craft_video::h264::{Encoder, EncoderConfig, PacketFormat, RateControl, YuvFrame};
use cutcraft_doc::{Content, Event, Sequence, Tick};
use cutcraft_media::{Movie, Picture};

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
    movies: HashMap<String, Result<Movie, String>>,
}

/// Lays `over`, scaled to fit inside the frame and centred, on `frame` at `opacity`.
fn lay(frame: &mut Frame, over: &Picture, opacity: f64) {
    if over.width == 0 || over.height == 0 || over.rgba.len() < over.width as usize * over.height as usize * 4 {
        return;
    }
    let (fw, fh) = (f64::from(frame.width), f64::from(frame.height));
    let (ow, oh) = (f64::from(over.width), f64::from(over.height));
    let scale = (fw / ow).min(fh / oh);
    let (dw, dh) = ((ow * scale).round().clamp(1.0, fw) as u32, (oh * scale).round().clamp(1.0, fh) as u32);
    let (left, top) = ((frame.width - dw) / 2, (frame.height - dh) / 2);
    let opacity = (opacity.clamp(0.0, 1.0) * 256.0).round() as u32;
    let (sw, sh) = (over.width as usize, over.height as usize);
    for y in 0..dh {
        // The centre of each frame pixel, in the picture's pixels, between the four it falls among.
        let sy = ((f64::from(y) + 0.5) * oh / f64::from(dh) - 0.5).clamp(0.0, oh - 1.0);
        let (y0, fy) = (sy.floor() as usize, (sy.fract() * 256.0) as u32);
        let y1 = (y0 + 1).min(sh - 1);
        let row = ((top + y) as usize * frame.width as usize + left as usize) * 4;
        for x in 0..dw {
            let sx = ((f64::from(x) + 0.5) * ow / f64::from(dw) - 0.5).clamp(0.0, ow - 1.0);
            let (x0, fx) = (sx.floor() as usize, (sx.fract() * 256.0) as u32);
            let x1 = (x0 + 1).min(sw - 1);
            let at = |px: usize, py: usize, channel: usize| u32::from(over.rgba[(py * sw + px) * 4 + channel]);
            let alpha = {
                let upper = at(x0, y0, 3) * (256 - fx) + at(x1, y0, 3) * fx;
                let lower = at(x0, y1, 3) * (256 - fx) + at(x1, y1, 3) * fx;
                (upper * (256 - fy) + lower * fy) >> 16
            };
            let cover = alpha * opacity / 255;
            let out = row + x as usize * 4;
            for channel in 0..3 {
                let upper = at(x0, y0, channel) * (256 - fx) + at(x1, y0, channel) * fx;
                let lower = at(x0, y1, channel) * (256 - fx) + at(x1, y1, channel) * fx;
                let value = (upper * (256 - fy) + lower * fy) >> 16;
                let under = u32::from(frame.rgba[out + channel]);
                frame.rgba[out + channel] = ((value * cover + under * (256 - cover)) >> 8).min(255) as u8;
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
        let full = (sequence.format.width.clamp(2, MAX_SIDE), sequence.format.height.clamp(2, MAX_SIDE));
        let width = full.0.min(wide.max(2));
        let height = ((u64::from(full.1) * u64::from(width) / u64::from(full.0)) as u32).max(2);
        let mut frame = Frame { width, height, rgba: [0, 0, 0, 255].repeat(width as usize * height as usize), notes: Vec::new() };
        let time = sequence.format.rate.snap(time.max(Tick::ZERO));
        let mut playing: Vec<_> = sequence
            .placed()
            .into_iter()
            .filter(|placed| placed.lane >= 0 && placed.node.enabled && time >= placed.start && time < placed.start + placed.node.duration)
            .collect();
        playing.sort_by_key(|placed| placed.lane);
        for placed in playing {
            let node = placed.node;
            match &node.content {
                Content::Gap => {}
                Content::Title { .. } => frame.notes.push(format!("the title \"{}\" is not drawn yet", node.name)),
                Content::Media { asset, source_in } => {
                    let Some(asset) = event.asset(*asset) else {
                        frame.notes.push(format!("\"{}\" uses media the event does not have", node.name));
                        continue;
                    };
                    if asset.video.is_none() {
                        continue;
                    }
                    let Some(path) = &asset.path else {
                        frame.notes.push(format!("\"{}\" has no file", node.name));
                        continue;
                    };
                    let movie = self.movies.entry(path.clone()).or_insert_with(|| Movie::open(Path::new(path)).map_err(|error| error.to_string()));
                    let picture = match movie {
                        Ok(movie) => movie.picture_at(*source_in + (time - placed.start)).map_err(|error| error.to_string()),
                        Err(error) => Err(error.clone()),
                    };
                    match picture {
                        Ok(picture) => lay(&mut frame, picture, node.opacity),
                        Err(error) => frame.notes.push(format!("{path}: {error}")),
                    }
                }
            }
        }
        frame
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
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExportError::Empty => write!(f, "the sequence is empty"),
            ExportError::Io(why) => write!(f, "cannot write the file: {why}"),
            ExportError::Encode(why) => write!(f, "cannot encode the picture: {why}"),
            ExportError::Stopped => write!(f, "stopped"),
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
    /// What should be in the movie and is not, each with the number of frames it is missing from.
    pub notes: Vec<(String, u64)>,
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

/// Writes the picture of `sequence` to `path` as H.264 in an MP4 file. The movie has no sound yet.
/// `progress` is told the frames done and the frames in all after each frame; returning `false` stops the export.
pub fn export(event: &Event, sequence: &Sequence, path: &Path, mut progress: impl FnMut(u64, u64) -> bool) -> Result<Exported, ExportError> {
    let rate = sequence.format.rate;
    let frames = u64::try_from(rate.frame_at(sequence.extent())).unwrap_or(0);
    if frames == 0 {
        return Err(ExportError::Empty);
    }
    let (Ok(fps_num), Ok(fps_den)) = (u32::try_from(rate.num), u32::try_from(rate.den)) else {
        return Err(ExportError::Encode("the frame rate is out of range".into()));
    };
    // The encoder takes even sizes: an odd side loses its last row or column of pixels.
    let width = (sequence.format.width.clamp(2, MAX_SIDE) / 2) * 2;
    let height = (sequence.format.height.clamp(2, MAX_SIDE) / 2) * 2;
    let mut config = EncoderConfig::new(width, height, fps_num, fps_den);
    config.rate = RateControl::Crf(20.0);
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
        let mut exported = Exported { frames, width, height, notes: Vec::new() };
        let write = |writer: &mut Mp4Writer<BufWriter<std::fs::File>>, packets: Vec<craft_video::h264::Packet>| {
            for packet in packets {
                let offset = i32::try_from((packet.pts - packet.dts).saturating_mul(i64::from(fps_den))).unwrap_or(0);
                let sample = WriteSample { data: &packet.data, duration: fps_den, composition_offset: offset, is_sync: packet.keyframe };
                writer.write_sample(track, sample).map_err(mux)?;
            }
            Ok::<(), ExportError>(())
        };
        for index in 0..frames {
            let frame = renderer.frame(event, sequence, rate.tick_of(index as i64));
            for note in &frame.notes {
                match exported.notes.iter_mut().find(|(have, _)| have == note) {
                    Some((_, count)) => *count += 1,
                    None => exported.notes.push((note.clone(), 1)),
                }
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
        writer.finish().map_err(mux)?.into_inner().map_err(|error| ExportError::Io(error.to_string()))?.sync_all().map_err(io)?;
        Ok(exported)
    })();
    if result.is_err() {
        // What was written so far is not a movie.
        let _ = std::fs::remove_file(path);
    }
    result
}
