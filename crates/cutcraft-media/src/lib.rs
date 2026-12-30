//! Media files: what a file holds ([`probe`]) and the picture it shows at a time ([`Movie`]).
//!
//! MP4 and QuickTime files are read with `craft-media`'s demuxer and decoded with `craft-video`'s
//! H.264, HEVC and ProRes decoders. Nothing here knows about sequences.

use std::path::Path;

use craft_media::FileReader;
use craft_media::isobmff::{self, Mp4File, Track, TrackKind};
use craft_time::{FrameRate, Tick};
use craft_video::TrackDecoder;
use craft_video::frame::VideoFrame;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MediaError {
    /// The file could not be read.
    Io(String),
    /// The file is not a kind of media CutCraft reads, or uses a codec it has no decoder for.
    Unsupported(String),
    /// The file is damaged.
    Decode(String),
    /// The file has no picture.
    NoPicture,
}

impl std::fmt::Display for MediaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MediaError::Io(why) => write!(f, "cannot read the file: {why}"),
            MediaError::Unsupported(why) => write!(f, "not supported: {why}"),
            MediaError::Decode(why) => write!(f, "the file is damaged: {why}"),
            MediaError::NoPicture => write!(f, "the file has no picture"),
        }
    }
}

impl std::error::Error for MediaError {}

/// What a media file holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
    pub duration: Tick,
    /// Width, height and frame rate of the picture.
    pub picture: Option<(u32, u32, FrameRate)>,
    /// Sample rate and channel count of the sound.
    pub sound: Option<(u32, u32)>,
}

fn open_file(path: &Path) -> Result<(FileReader, Mp4File), MediaError> {
    let extension = path.extension().and_then(|extension| extension.to_str()).unwrap_or("").to_ascii_lowercase();
    if !["mp4", "m4v", "mov", "m4a", "3gp"].contains(&extension.as_str()) {
        return Err(MediaError::Unsupported(format!("CutCraft reads MP4, QuickTime, PNG, JPEG, WAV, AIFF and MP3 files so far, not .{extension}")));
    }
    let reader = FileReader::open(path).map_err(|error| MediaError::Io(error.to_string()))?;
    let file = isobmff::open(&reader).map_err(|error| MediaError::Decode(error.to_string()))?;
    Ok((reader, file))
}

/// The frame rate of a track: its timescale over the length of a sample from its middle.
fn rate_of(track: &Track) -> FrameRate {
    let middle = track.samples.get(track.samples.len() / 2).map_or(0, |sample| sample.duration);
    if middle == 0 || track.timescale == 0 {
        return FrameRate::FPS_24;
    }
    FrameRate::new(i64::from(track.timescale), i64::from(middle)).sane()
}

fn track_length(track: &Track) -> Tick {
    Tick::from_rational(i64::try_from(track.duration).unwrap_or(i64::MAX), 1, i64::from(track.timescale.max(1)))
}

fn facts_of(file: &Mp4File) -> Facts {
    let picture = file.track_of_kind(TrackKind::Video).and_then(|at| file.tracks.get(at));
    let sound = file.track_of_kind(TrackKind::Audio).and_then(|at| file.tracks.get(at));
    let movie = Tick::from_rational(i64::try_from(file.duration).unwrap_or(i64::MAX), 1, i64::from(file.timescale.max(1)));
    // A file's own length can be 0 (some fragmented files); its tracks then say how long it is.
    let duration = [Some(movie), picture.map(track_length), sound.map(track_length)].into_iter().flatten().max().unwrap_or(Tick::ZERO);
    Facts {
        duration,
        picture: picture.and_then(|track| {
            let params = track.codec_params();
            let (width, height) = (params.width.unwrap_or(track.width), params.height.unwrap_or(track.height));
            (width > 0 && height > 0).then(|| (width, height, rate_of(track)))
        }),
        sound: sound.and_then(|track| {
            let params = track.codec_params();
            Some((params.sample_rate?, u32::from(params.channels?)))
        }),
    }
}

/// The kinds of file that hold sound and no picture.
const SOUND_FILES: [&str; 4] = ["wav", "aif", "aiff", "mp3"];

/// What a sound file holds. A file that does not say how long it is gets decoded to find out.
fn probe_sound(path: &Path, extension: &str) -> Result<Facts, MediaError> {
    let reader = FileReader::open(path).map_err(|error| MediaError::Io(error.to_string()))?;
    let decoder = craft_audio::Decoder::open(reader, Some(extension), &craft_audio::DecodeOptions::default())
        .map_err(|error| MediaError::Unsupported(error.to_string()))?;
    let info = decoder.info();
    let (rate, channels) = (info.sample_rate, u32::from(info.channels));
    let frames = if decoder.length_known() { info.frames } else { sound(path)?.channels.first().map_or(0, |channel| channel.len() as u64) };
    if rate == 0 || channels == 0 || frames == 0 {
        return Err(MediaError::Unsupported("the file has no sound".into()));
    }
    Ok(Facts {
        duration: Tick::from_rational(i64::try_from(frames).unwrap_or(i64::MAX), 1, i64::from(rate)),
        picture: None,
        sound: Some((rate, channels)),
    })
}

/// What the file at `path` holds. Reads the file's index, not its media.
pub fn probe(path: &Path) -> Result<Facts, MediaError> {
    let extension = path.extension().and_then(|extension| extension.to_str()).unwrap_or("").to_ascii_lowercase();
    if SOUND_FILES.contains(&extension.as_str()) {
        return probe_sound(path, &extension);
    }
    if is_still(path) {
        return still(path).map(|picture| still_facts(&picture));
    }
    let (_, file) = open_file(path)?;
    let facts = facts_of(&file);
    if facts.picture.is_none() && facts.sound.is_none() {
        return Err(MediaError::Unsupported("the file has neither picture nor sound".into()));
    }
    Ok(facts)
}

/// A picture, 8 bits a channel, rows from the top, red first, alpha last and not multiplied in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// How many samples past the wanted one a decoder is fed before it must have given the wanted picture.
const REORDER: usize = 32;

/// An open movie or still picture file, giving the picture at any time.
pub struct Movie(Source);

enum Source {
    Film(Box<Film>),
    Still(Picture),
}

impl Movie {
    pub fn open(path: &Path) -> Result<Movie, MediaError> {
        Ok(Movie(if is_still(path) { Source::Still(still(path)?) } else { Source::Film(Box::new(Film::open(path)?)) }))
    }

    pub fn facts(&self) -> Facts {
        match &self.0 {
            Source::Film(film) => film.facts(),
            Source::Still(picture) => still_facts(picture),
        }
    }

    /// The picture showing at `time` from the start of the file. Past the end, the last picture. A still shows
    /// its one picture at every time.
    pub fn picture_at(&mut self, time: Tick) -> Result<&Picture, MediaError> {
        match &mut self.0 {
            Source::Film(film) => film.picture_at(time),
            Source::Still(picture) => Ok(picture),
        }
    }
}

/// The kinds of file that hold one picture.
const STILL_FILES: [&str; 3] = ["png", "jpg", "jpeg"];

/// How long a still is taken to be as media: an hour, so a node of it can be made as long as anyone needs.
pub const STILL_LENGTH: Tick = Tick(3600 * craft_time::TICKS_PER_SECOND);

/// The most pixels on a side, and the most bytes, of a still CutCraft reads.
const STILL_SIDE: u32 = 16_384;
const STILL_BYTES: usize = 1 << 30;

/// Whether the file at `path` is, by its name, a still picture.
pub fn is_still(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| STILL_FILES.iter().any(|still| extension.eq_ignore_ascii_case(still)))
}

fn still_facts(picture: &Picture) -> Facts {
    Facts { duration: STILL_LENGTH, picture: Some((picture.width, picture.height, FrameRate::FPS_24)), sound: None }
}

/// The picture in a PNG or JPEG file.
fn still(path: &Path) -> Result<Picture, MediaError> {
    let unsupported = |error: &dyn std::fmt::Display| MediaError::Unsupported(error.to_string());
    let file = std::fs::File::open(path).map_err(|error| MediaError::Io(error.to_string()))?;
    if path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("png")) {
        let limits = craft_png::ReadLimits::new(STILL_SIDE, STILL_SIDE, STILL_BYTES);
        let image = craft_png::read_8bit(std::io::BufReader::new(file), limits).map_err(|error| unsupported(&error))?;
        let rgba = match image.layout {
            craft_png::Layout::Rgba => image.samples,
            craft_png::Layout::Rgb => image.samples.as_chunks::<3>().0.iter().flat_map(|[red, green, blue]| [*red, *green, *blue, 255]).collect(),
            craft_png::Layout::Gray => image.samples.iter().flat_map(|grey| [*grey, *grey, *grey, 255]).collect(),
        };
        return Ok(Picture { width: image.width, height: image.height, rgba });
    }
    let length = file.metadata().map_err(|error| MediaError::Io(error.to_string()))?.len();
    if length > STILL_BYTES as u64 {
        return Err(MediaError::Unsupported("the picture file is larger than CutCraft reads".into()));
    }
    let bytes = std::fs::read(path).map_err(|error| MediaError::Io(error.to_string()))?;
    let mut limits = craft_jpeg::Limits::default();
    limits.max_pixels = u64::from(STILL_SIDE) * u64::from(STILL_SIDE);
    limits.max_alloc = STILL_BYTES as u64;
    let image = craft_jpeg::decode(&bytes, &limits, craft_jpeg::adobe_transform(&bytes)).map_err(|error| unsupported(&error))?;
    let samples = match image.samples {
        craft_jpeg::Samples::U8(samples) => samples,
        craft_jpeg::Samples::U16(samples) => samples.into_iter().map(|sample| (sample >> 8) as u8).collect(),
    };
    let rgba =
        craft_jpeg::to_rgba8(&samples, image.components).map_err(|error| MediaError::Unsupported(format!("a picture with {} channels", error.0)))?;
    Ok(Picture { width: image.width, height: image.height, rgba })
}

/// A movie file being decoded.
struct Film {
    reader: FileReader,
    file: Mp4File,
    track: usize,
    decoder: TrackDecoder,
    /// The sample the decoder takes next.
    next: usize,
    /// Pictures the decoder gave that no request has used up, oldest first.
    ready: Vec<VideoFrame>,
    /// The last picture given and the sample time it belongs to.
    last: Option<(i64, Picture)>,
}

impl Film {
    fn open(path: &Path) -> Result<Film, MediaError> {
        let (reader, file) = open_file(path)?;
        let track = file.track_of_kind(TrackKind::Video).ok_or(MediaError::NoPicture)?;
        let params = file.tracks[track].codec_params();
        let decoder = TrackDecoder::new(&params).map_err(|error| MediaError::Unsupported(error.to_string()))?;
        Ok(Film { reader, file, track, decoder, next: 0, ready: Vec::new(), last: None })
    }

    fn facts(&self) -> Facts {
        facts_of(&self.file)
    }

    fn feed(&mut self, index: usize) -> Result<(), MediaError> {
        let pts = self.file.tracks[self.track].samples.get(index).map(|sample| sample.pts).ok_or(MediaError::Decode("sample out of range".into()))?;
        let bytes = self.file.read_sample(&self.reader, self.track, index).map_err(|error| MediaError::Decode(error.to_string()))?;
        let frames = self.decoder.decode(&bytes, pts).map_err(|error| MediaError::Decode(error.to_string()))?;
        self.ready.extend(frames);
        self.next = index + 1;
        Ok(())
    }

    /// Takes the picture with sample time `pts` out of the ready ones, dropping those before it.
    fn take(&mut self, pts: i64) -> Option<VideoFrame> {
        let at = self.ready.iter().position(|frame| frame.pts == Some(pts))?;
        self.ready.drain(..at);
        Some(self.ready.remove(0))
    }

    fn picture_at(&mut self, time: Tick) -> Result<&Picture, MediaError> {
        let track = &self.file.tracks[self.track];
        let scaled = time.max(Tick::ZERO).to_rational_floor(1, i64::from(track.timescale.max(1)));
        let target = track.sample_at_presentation_time(scaled).ok_or(MediaError::NoPicture)?;
        let pts = track.samples[target].pts;
        let sync = track.sync_sample_before(target);
        let count = track.samples.len();
        if self.last.as_ref().is_some_and(|(have, _)| *have == pts) {
            return self.last.as_ref().map(|(_, picture)| picture).ok_or(MediaError::NoPicture);
        }
        let mut found = self.take(pts);
        if found.is_none() {
            // Decoding goes on from where it is when the wanted sample is ahead in the same run of
            // samples; otherwise it starts over from the sample that needs nothing before it.
            let last_pts = self.last.as_ref().map(|(have, _)| *have);
            let ahead = self.next > sync && self.next <= target + 1 && last_pts.is_none_or(|have| have < pts);
            if !ahead {
                self.decoder.reset().map_err(|error| MediaError::Decode(error.to_string()))?;
                self.ready.clear();
                self.next = sync;
            }
            let stop = (target + 1 + REORDER).min(count);
            while found.is_none() && self.next < stop {
                self.feed(self.next)?;
                if self.next > target {
                    found = self.take(pts);
                }
            }
            if found.is_none() {
                let rest = self.decoder.flush().map_err(|error| MediaError::Decode(error.to_string()))?;
                self.ready.extend(rest);
                found = self.take(pts);
                // A flushed decoder starts again from a sample that needs nothing before it.
                self.next = usize::MAX;
            }
        }
        let frame = found.ok_or_else(|| MediaError::Decode("the decoder gave no picture for that time".into()))?;
        let frame = craft_media_source::compositor_frame(frame, time).map_err(|error| MediaError::Decode(error.to_string()))?;
        let rgba = frame.to_rgba8().map_err(|error| MediaError::Decode(error.to_string()))?;
        let picture = Picture { width: frame.width, height: frame.height, rgba };
        Ok(&self.last.insert((pts, picture)).1)
    }
}

/// The sound of a file, whole: one row of samples for each channel, full scale at 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    pub sample_rate: u32,
    pub channels: Vec<Vec<f32>>,
}

/// The most sound [`sound`] reads from one file: two hours of 48 kHz stereo.
const MAX_SOUND_SAMPLES: usize = 48_000 * 2 * 7200;

/// All the sound of the file at `path`, decoded. A file with no sound is [`MediaError::Unsupported`].
pub fn sound(path: &Path) -> Result<Sound, MediaError> {
    let extension = path.extension().and_then(|extension| extension.to_str()).unwrap_or("").to_ascii_lowercase();
    if !["mp4", "m4v", "mov", "m4a", "3gp", "wav", "aif", "aiff", "mp3"].contains(&extension.as_str()) {
        return Err(MediaError::Unsupported(format!("CutCraft does not read the sound of .{extension} files yet")));
    }
    let reader = FileReader::open(path).map_err(|error| MediaError::Io(error.to_string()))?;
    let mut decoder = craft_audio::Decoder::open(reader, Some(&extension), &craft_audio::DecodeOptions::default())
        .map_err(|error| MediaError::Unsupported(error.to_string()))?;
    let mut sound = Sound { sample_rate: decoder.info().sample_rate, channels: Vec::new() };
    let mut held = 0usize;
    while let Some(block) = decoder.next_block().map_err(|error| MediaError::Decode(error.to_string()))? {
        if sound.channels.is_empty() {
            sound.channels = vec![Vec::new(); block.channels.len()];
        }
        for (into, from) in sound.channels.iter_mut().zip(&block.channels) {
            held = held.saturating_add(from.len());
            into.extend_from_slice(from);
        }
        if held > MAX_SOUND_SAMPLES {
            return Err(MediaError::Unsupported("the file's sound is longer than CutCraft reads yet".into()));
        }
    }
    if sound.channels.is_empty() || sound.sample_rate == 0 {
        return Err(MediaError::Unsupported("the file has no sound".into()));
    }
    Ok(sound)
}

/// How far into each recording of the same moment the stretch they all hold begins, in seconds, found by their
/// sound: the first recording is what the others are heard against. Each is its channels and its sample rate.
/// An error names the recording, by its place, whose sound is not clearly the same as the first one's.
pub fn lined_up(recordings: &[(&[Vec<f32>], u32)]) -> Result<Vec<f64>, String> {
    use craft_audio_dsp::sync;
    let mono = |channels: &[Vec<f32>]| sync::mixdown(&channels.iter().map(Vec::as_slice).collect::<Vec<_>>());
    let Some((first, rate)) = recordings.first().map(|(channels, rate)| (mono(channels), (*rate).max(1))) else { return Ok(Vec::new()) };
    // How long after the first recording started each one started.
    let mut later = vec![0.0f64];
    for (place, (channels, own_rate)) in recordings.iter().enumerate().skip(1) {
        let mut heard = mono(channels);
        if *own_rate != rate {
            // At the first one's rate, each sample from between the two nearest of its own.
            let step = f64::from((*own_rate).max(1)) / f64::from(rate);
            let count = (heard.len() as f64 / step) as usize;
            let at = |index: usize| {
                let position = index as f64 * step;
                let (from, part) = (position.floor() as usize, (position - position.floor()) as f32);
                let (a, b) = (heard.get(from).copied().unwrap_or(0.0), heard.get(from + 1).copied().unwrap_or(0.0));
                a + (b - a) * part
            };
            heard = (0..count).map(at).collect();
        }
        match sync::find_offset(&first, &heard, rate, &sync::SyncOptions::default()) {
            Some(found) if found.reliable() => later.push(found.lag_fine / f64::from(rate)),
            _ => return Err(format!("the sound of recording {} is not clearly the same as the first one's", place + 1)),
        }
    }
    // The stretch they all hold begins when the last of them starts.
    let last = later.iter().copied().fold(f64::MIN, f64::max);
    Ok(later.iter().map(|started| last - started).collect())
}

/// [`lined_up`] for files: how far into each file the stretch they all hold begins, in seconds.
pub fn files_lined_up(paths: &[&Path]) -> Result<Vec<f64>, String> {
    let mut sounds = Vec::new();
    for path in paths {
        sounds.push(sound(path).map_err(|error| format!("{}: {error}", path.display()))?);
    }
    let recordings: Vec<(&[Vec<f32>], u32)> = sounds.iter().map(|sound| (sound.channels.as_slice(), sound.sample_rate)).collect();
    lined_up(&recordings).map_err(|error| format!("{error} ({})", paths.iter().map(|path| path.display().to_string()).collect::<Vec<_>>().join(", ")))
}
