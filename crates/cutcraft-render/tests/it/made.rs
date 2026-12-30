//! The movie the file trials read. `CUTCRAFT_TEST_MOVIE` names one to use instead: a short MP4 or QuickTime file
//! with sound whose picture changes and is not black. Without it the trials make their own with CutCraft's export,
//! so they run the same on every system: two seconds of large letters, on the left and then on the right, over a tone.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::sync::OnceLock;

use cutcraft_doc::{Asset, AssetId, AudioInfo, Content, Edit, Event, Format, FrameRate, MediaLengths, Node, Placement, Sequence, Tick};

/// The movie's path. It is made once for each run of the trials.
pub fn movie() -> PathBuf {
    static MOVIE: OnceLock<PathBuf> = OnceLock::new();
    MOVIE.get_or_init(|| std::env::var_os("CUTCRAFT_TEST_MOVIE").map_or_else(make, PathBuf::from)).clone()
}

fn temporary(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("cutcraft-{}-made-{name}", std::process::id()))
}

/// Two seconds of a steady tone as a WAV file: 48 kHz, two channels, 16 bits. Written once for each run.
pub fn tone() -> PathBuf {
    static TONE: OnceLock<PathBuf> = OnceLock::new();
    TONE.get_or_init(write_tone).clone()
}

fn write_tone() -> PathBuf {
    let (rate, frames) = (48_000u32, 96_000u32);
    let bytes = frames * 4;
    let mut wav = Vec::with_capacity(44 + bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&bytes.to_le_bytes());
    for frame in 0..frames {
        let sample = ((f64::from(frame) * 440.0 * std::f64::consts::TAU / f64::from(rate)).sin() * 12_000.0) as i16;
        wav.extend_from_slice(&sample.to_le_bytes());
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    let path = temporary("tone.wav");
    std::fs::write(&path, wav).unwrap();
    path
}

fn make() -> PathBuf {
    let tone = tone();
    let facts = cutcraft_media::probe(&tone).unwrap();
    let mut event = Event::new("Made");
    event.assets.push(Asset {
        id: AssetId(1),
        name: "tone".into(),
        path: Some(tone.display().to_string()),
        duration: facts.duration,
        video: None,
        audio: facts.sound.map(|(sample_rate, channels)| AudioInfo { sample_rate, channels }),
        keywords: Vec::new(),
        rating: Default::default(),
        sequence: None,
        angles: Vec::new(),
        proxy: None,
    });
    let media: MediaLengths = [(AssetId(1), facts.duration)].into_iter().collect();
    let mut cut = Sequence::new("Made", Format { width: 320, height: 180, rate: FrameRate::FPS_24, sample_rate: 48_000 });
    let second = Tick::from_seconds_f64(1.0);
    for (text, x) in [("AAA", -0.2), ("BBB", 0.2)] {
        let mut node = Node::new(text, Content::Title { text: text.into() }, second);
        node.placement = Placement { x, scale: 4.0, ..Placement::default() };
        cut.apply(Edit::Append { node }, &media).unwrap();
    }
    let sound = Node::new("Tone", Content::Media { asset: AssetId(1), source_in: Tick::ZERO }, second + second);
    cut.apply(Edit::Attach { at: Tick::ZERO, lane: -1, node: sound }, &media).unwrap();
    let path = temporary("movie.mp4");
    let done = cutcraft_render::export(&event, &cut, &path, |_, _| true).unwrap();
    assert!(done.sound && done.notes.is_empty(), "{:?}", done.notes);
    path
}
