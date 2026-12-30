//! Frames and exported movies. The trials that need a movie file read `CUTCRAFT_TEST_MOVIE`, a short MP4 whose
//! picture is not black; without it they do nothing.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use cutcraft_doc::{Asset, AssetId, AudioInfo, Content, Edit, Event, Format, FrameRate, MediaLengths, Node, Sequence, Tick, VideoInfo};
use cutcraft_media::{Movie, probe};
use cutcraft_render::{ExportError, Renderer, export};

fn out(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("cutcraft-{}-{name}", std::process::id()))
}

fn sequence(width: u32, height: u32) -> Sequence {
    Sequence::new("Cut", Format { width, height, rate: FrameRate::FPS_24, sample_rate: 48_000 })
}

fn light(rgba: &[u8]) -> u64 {
    rgba.as_chunks::<4>().0.iter().map(|pixel| u64::from(pixel[0]) + u64::from(pixel[1]) + u64::from(pixel[2])).sum()
}

#[test]
fn an_empty_sequence_is_not_exported() {
    let path = out("empty.mp4");
    assert_eq!(export(&Event::new("Event"), &sequence(320, 180), &path, |_, _| true), Err(ExportError::Empty));
    assert!(!path.exists());
}

#[test]
fn a_frame_says_what_it_could_not_show() {
    let mut event = Event::new("Event");
    event.assets.push(Asset {
        id: AssetId(1),
        name: "gone.mp4".into(),
        path: Some("/no/such/gone.mp4".into()),
        duration: Tick::from_seconds_f64(10.0),
        video: Some(VideoInfo { width: 320, height: 180, rate: FrameRate::FPS_24 }),
        audio: None,
        keywords: Vec::new(),
        rating: Default::default(),
    });
    let mut cut = sequence(320, 180);
    let second = Tick::from_seconds_f64(1.0);
    cut.apply(Edit::Append { node: Node::new("Gone", Content::Media { asset: AssetId(1), source_in: Tick::ZERO }, second) }, &MediaLengths::new())
        .unwrap();
    cut.apply(
        Edit::Attach { at: Tick::ZERO, lane: 1, node: Node::new("Words", Content::Title { text: "Hello".into() }, second) },
        &MediaLengths::new(),
    )
    .unwrap();
    let frame = Renderer::new().frame(&event, &cut, Tick::ZERO);
    assert_eq!((frame.width, frame.height), (320, 180));
    assert_eq!(light(&frame.rgba), 0, "nothing could be drawn");
    assert_eq!(frame.notes.len(), 2, "{:?}", frame.notes);
    // Past the end nothing plays, so nothing is missing.
    assert!(Renderer::new().frame(&event, &cut, second + second).notes.is_empty());
}

/// An event holding the test movie, and a sequence of its first second with the same media half shown over it.
fn with_movie() -> Option<(Event, Sequence)> {
    let path = std::env::var_os("CUTCRAFT_TEST_MOVIE").map(PathBuf::from)?;
    let facts = probe(&path).unwrap();
    let (width, height, rate) = facts.picture.unwrap();
    let mut event = Event::new("Event");
    event.assets.push(Asset {
        id: AssetId(1),
        name: "movie".into(),
        path: Some(path.display().to_string()),
        duration: facts.duration,
        video: Some(VideoInfo { width, height, rate }),
        audio: None,
        keywords: Vec::new(),
        rating: Default::default(),
    });
    let mut cut = sequence(320, 180);
    let media: MediaLengths = [(AssetId(1), facts.duration)].into_iter().collect();
    let second = Tick::from_seconds_f64(1.0);
    cut.apply(Edit::Append { node: Node::new("Under", Content::Media { asset: AssetId(1), source_in: Tick::ZERO }, second) }, &media).unwrap();
    Some((event, cut))
}

#[test]
fn opacity_and_enabling_change_the_frame() {
    let Some((event, mut cut)) = with_movie() else { return };
    let id = cut.spine[0].id;
    let at = Tick::from_seconds_f64(0.5);
    let mut renderer = Renderer::new();
    let full = renderer.frame(&event, &cut, at);
    assert!(full.notes.is_empty(), "{:?}", full.notes);
    assert!(light(&full.rgba) > 0);
    cut.apply(Edit::SetOpacity { id, opacity: 0.5 }, &MediaLengths::new()).unwrap();
    let half = renderer.frame(&event, &cut, at);
    assert!(light(&half.rgba) < light(&full.rgba) && light(&half.rgba) > 0);
    cut.apply(Edit::SetEnabled { id, enabled: false }, &MediaLengths::new()).unwrap();
    assert_eq!(light(&renderer.frame(&event, &cut, at).rgba), 0);
    // A smaller frame keeps the sequence's shape.
    let small = renderer.frame_within(&event, &cut, at, 160);
    assert_eq!((small.width, small.height), (160, 90));
}

#[test]
fn an_exported_movie_reads_back_as_the_sequence() {
    let Some((event, cut)) = with_movie() else { return };
    let path = out("cut.mp4");
    let mut calls = 0;
    let done = export(&event, &cut, &path, |frame, of| {
        calls += 1;
        assert!(frame <= of);
        true
    })
    .unwrap();
    assert_eq!(done.frames, 24);
    assert_eq!(calls, 24);
    let facts = probe(&path).unwrap();
    assert_eq!(facts.picture, Some((320, 180, FrameRate::FPS_24)));
    assert_eq!(facts.duration, Tick::from_seconds_f64(1.0));
    // A frame of the movie is close to the frame it was made from.
    let at = Tick::from_seconds_f64(0.5);
    let made = Renderer::new().frame(&event, &cut, at);
    let mut movie = Movie::open(&path).unwrap();
    let read = movie.picture_at(at).unwrap();
    let apart: u64 = made.rgba.iter().zip(&read.rgba).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
    assert!(apart / (made.rgba.len() as u64) < 12, "mean difference {}", apart / made.rgba.len() as u64);
    let _ = std::fs::remove_file(&path);
    // A stopped export leaves no file.
    assert_eq!(export(&event, &cut, &path, |frame, _| frame < 3), Err(ExportError::Stopped));
    assert!(!path.exists());
}

fn loudness(samples: &[f32]) -> f64 {
    samples.iter().map(|sample| f64::from(*sample).powi(2)).sum::<f64>()
}

#[test]
fn sound_follows_gain_and_enabling_and_goes_into_the_movie() {
    let Some((mut event, mut cut)) = with_movie() else { return };
    let path = PathBuf::from(event.assets[0].path.clone().unwrap());
    let Some((sample_rate, channels)) = probe(&path).unwrap().sound else { return };
    event.assets[0].audio = Some(AudioInfo { sample_rate, channels });
    let id = cut.spine[0].id;
    let mut renderer = Renderer::new();
    let full = renderer.mix(&event, &cut, 0, 24_000);
    assert!(full.notes.is_empty(), "{:?}", full.notes);
    assert_eq!((full.left.len(), full.right.len(), full.sample_rate), (24_000, 24_000, 48_000));
    assert!(loudness(&full.left) > 0.0);
    cut.apply(Edit::SetGain { id, gain_db: -12.0 }, &MediaLengths::new()).unwrap();
    let quiet = renderer.mix(&event, &cut, 0, 24_000);
    assert!(loudness(&quiet.left) < loudness(&full.left) && loudness(&quiet.left) > 0.0);
    // Past the end of the node, and with the node off, there is silence.
    assert_eq!(loudness(&renderer.mix(&event, &cut, 48_000 * 2, 1000).left), 0.0);
    cut.apply(Edit::SetEnabled { id, enabled: false }, &MediaLengths::new()).unwrap();
    assert_eq!(loudness(&renderer.mix(&event, &cut, 0, 24_000).left), 0.0);
    cut.apply(Edit::SetEnabled { id, enabled: true }, &MediaLengths::new()).unwrap();

    let out = out("sound.mp4");
    let done = export(&event, &cut, &out, |_, _| true).unwrap();
    assert!(done.sound);
    assert_eq!(probe(&out).unwrap().sound, Some((48_000, 2)));
    let read = cutcraft_media::sound(&out).unwrap();
    assert!(loudness(&read.channels[0]) > 0.0);
    // The movie's sound is as long as its picture, to within a coded block.
    assert!(read.channels[0].len().abs_diff(48_000) < 2048, "{} samples", read.channels[0].len());
    let _ = std::fs::remove_file(&out);
}
