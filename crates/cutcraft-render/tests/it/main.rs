//! Frames and exported movies. The trials that need a movie file get it from `made`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod made;

use std::path::PathBuf;

use cutcraft_doc::{
    Asset, AssetId, AudioInfo, Colour, Content, Crop, Edit, Event, Format, FrameRate, MediaLengths, Node, Placement, Sequence, Tick, VideoInfo,
};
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
        sequence: None,
        angles: Vec::new(),
        proxy: None,
    });
    let mut cut = sequence(320, 180);
    let second = Tick::from_seconds_f64(1.0);
    cut.apply(Edit::Append { node: Node::new("Gone", Content::Media { asset: AssetId(1), source_in: Tick::ZERO }, second) }, &MediaLengths::new())
        .unwrap();
    let frame = Renderer::new().frame(&event, &cut, Tick::ZERO);
    assert_eq!((frame.width, frame.height), (320, 180));
    assert_eq!(light(&frame.rgba), 0, "nothing could be drawn");
    assert_eq!(frame.notes.len(), 1, "{:?}", frame.notes);
    // Past the end nothing plays, so nothing is missing.
    assert!(Renderer::new().frame(&event, &cut, second + second).notes.is_empty());
}

/// An event holding the test movie, and a sequence of its first second with the same media half shown over it.
fn with_movie() -> (Event, Sequence) {
    let path = made::movie();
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
        sequence: None,
        angles: Vec::new(),
        proxy: None,
    });
    let mut cut = sequence(320, 180);
    let media: MediaLengths = [(AssetId(1), facts.duration)].into_iter().collect();
    let second = Tick::from_seconds_f64(1.0);
    cut.apply(Edit::Append { node: Node::new("Under", Content::Media { asset: AssetId(1), source_in: Tick::ZERO }, second) }, &media).unwrap();
    (event, cut)
}

#[test]
fn opacity_and_enabling_change_the_frame() {
    let (event, mut cut) = with_movie();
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
    let (event, cut) = with_movie();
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
    let (mut event, mut cut) = with_movie();
    let path = PathBuf::from(event.assets[0].path.clone().unwrap());
    let (sample_rate, channels) = probe(&path).unwrap().sound.unwrap();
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

/// The light in the left and the right half of a frame.
fn halves(frame: &cutcraft_render::Frame) -> (u64, u64) {
    let mut sides = (0, 0);
    for (index, pixel) in frame.rgba.as_chunks::<4>().0.iter().enumerate() {
        let value = u64::from(pixel[0]) + u64::from(pixel[1]) + u64::from(pixel[2]);
        if (index % frame.width as usize) < frame.width as usize / 2 { sides.0 += value } else { sides.1 += value }
    }
    sides
}

#[test]
fn a_title_is_drawn_where_it_is_placed_and_fades() {
    let event = Event::new("Event");
    let mut cut = sequence(320, 180);
    let second = Tick::from_seconds_f64(1.0);
    cut.apply(Edit::Append { node: Node::new("Words", Content::Title { text: "Hello\nthere".into() }, second) }, &MediaLengths::new()).unwrap();
    let id = cut.spine[0].id;
    let mut renderer = Renderer::new();
    let centred = renderer.frame(&event, &cut, Tick::ZERO);
    assert!(centred.notes.is_empty(), "{:?}", centred.notes);
    let (left, right) = halves(&centred);
    assert!(left > 0 && right > 0);
    assert!(left.abs_diff(right) < left / 2, "a centred title is in both halves alike: {left} and {right}");

    cut.apply(Edit::SetPlacement { id, placement: Placement { x: 0.25, ..Placement::default() } }, &MediaLengths::new()).unwrap();
    let (left, right) = halves(&renderer.frame(&event, &cut, Tick::ZERO));
    assert!(right > left * 4, "moved right: {left} and {right}");

    cut.apply(Edit::SetPlacement { id, placement: Placement { scale: 2.0, ..Placement::default() } }, &MediaLengths::new()).unwrap();
    assert!(light(&renderer.frame(&event, &cut, Tick::ZERO).rgba) > light(&centred.rgba), "larger letters cover more");

    cut.apply(Edit::SetPlacement { id, placement: Placement::default() }, &MediaLengths::new()).unwrap();
    cut.apply(Edit::SetCrop { id, crop: Crop { right: 0.5, ..Crop::default() } }, &MediaLengths::new()).unwrap();
    let (left, right) = halves(&renderer.frame(&event, &cut, Tick::ZERO));
    assert!(left > 0 && right < left / 20, "the right half is cropped away: {left} and {right}");

    cut.apply(Edit::SetCrop { id, crop: Crop::default() }, &MediaLengths::new()).unwrap();
    cut.apply(Edit::SetFades { id, fade_in: second, fade_out: Tick::ZERO }, &MediaLengths::new()).unwrap();
    let early = light(&renderer.frame(&event, &cut, Tick::from_seconds_f64(0.25)).rgba);
    let late = light(&renderer.frame(&event, &cut, Tick::from_seconds_f64(0.75)).rgba);
    assert!(early > 0 && early < late && late < light(&centred.rgba), "{early}, {late}");
}

#[test]
fn a_dissolve_shows_both_nodes_across_the_cut() {
    let event = Event::new("Event");
    let mut cut = sequence(320, 180);
    let second = Tick::from_seconds_f64(1.0);
    // The second node holds nothing to see, so the light in the frame is how much of the first is left.
    for (name, text) in [("Words", "Hello"), ("Nothing", " ")] {
        cut.apply(Edit::Append { node: Node::new(name, Content::Title { text: text.into() }, second) }, &MediaLengths::new()).unwrap();
    }
    let mut renderer = Renderer::new();
    let whole = light(&renderer.frame(&event, &cut, Tick::from_seconds_f64(0.5)).rgba);
    let after = Tick::from_seconds_f64(1.125);
    assert_eq!(light(&renderer.frame(&event, &cut, after).rgba), 0, "a cut ends the first node");
    cut.apply(Edit::SetDissolve { id: cut.spine[1].id, duration: Tick::from_seconds_f64(0.5) }, &MediaLengths::new()).unwrap();
    assert!(light(&renderer.frame(&event, &cut, after).rgba) > 0, "the first node plays on past the cut");
    assert_eq!(light(&renderer.frame(&event, &cut, Tick::from_seconds_f64(1.5)).rgba), 0, "and is gone after the dissolve");
    assert_eq!(light(&renderer.frame(&event, &cut, Tick::from_seconds_f64(0.5)).rgba), whole, "and whole before it");
}

/// The red, green and blue in a frame.
fn channels(frame: &cutcraft_render::Frame) -> [u64; 3] {
    let mut sums = [0; 3];
    for pixel in frame.rgba.as_chunks::<4>().0 {
        for (sum, value) in sums.iter_mut().zip(pixel) {
            *sum += u64::from(*value);
        }
    }
    sums
}

#[test]
fn colour_settings_change_light_tone_and_colour() {
    let event = Event::new("Event");
    let mut cut = sequence(320, 180);
    let second = Tick::from_seconds_f64(1.0);
    cut.apply(Edit::Append { node: Node::new("Words", Content::Title { text: "Hello".into() }, second) }, &MediaLengths::new()).unwrap();
    let id = cut.spine[0].id;
    let mut renderer = Renderer::new();
    let mut with = |colour: Colour| {
        cut.apply(Edit::SetColour { id, colour }, &MediaLengths::new()).unwrap();
        renderer.frame(&event, &cut, Tick::ZERO)
    };
    let plain = with(Colour::default());
    let [red, green, blue] = channels(&plain);
    assert!(red > 0 && red == green && green == blue, "white letters: {red}, {green}, {blue}");

    // White has no room to get lighter, so the rest starts from a stop under it.
    let under = Colour { exposure: -1.0, ..Colour::default() };
    let darker = with(under);
    assert!(light(&darker.rgba) < light(&plain.rgba) && light(&darker.rgba) > 0);

    let [red, green, blue] = channels(&with(Colour { warmth: -0.5, ..under }));
    assert!(blue > green && green > red, "cooler is bluer: {red}, {green}, {blue}");
    let warm = Colour { warmth: 0.5, ..under };
    let [red, green, blue] = channels(&with(warm));
    assert!(red > green && green > blue, "warmer is redder: {red}, {green}, {blue}");

    // With no saturation the warmth has nothing left to show.
    let grey = with(Colour { saturation: 0.0, ..warm });
    assert!(grey.rgba.as_chunks::<4>().0.iter().all(|pixel| pixel[0] == pixel[1] && pixel[1] == pixel[2]));
    assert!(light(&grey.rgba) > 0);

    // More contrast pushes a light tone lighter, and none leaves middle grey.
    assert!(light(&with(Colour { contrast: 2.0, ..under }).rgba) > light(&darker.rgba));
    let flat = light(&with(Colour { contrast: 0.0, ..Colour::default() }).rgba);
    assert!(flat > 0 && flat < light(&darker.rgba));

    // Shadows add to a channel, midtones bend it and highlights multiply it: each moves only the channel it is set for.
    let [red, green, blue] = channels(&with(Colour { shadows: [0.125, 0.0, 0.0], ..under }));
    assert!(red > green && green == blue, "more red: {red}, {green}, {blue}");
    let [red, green, blue] = channels(&with(Colour { midtones: [1.0, 2.0, 1.0], ..under }));
    assert!(green > red && red == blue, "lighter green: {red}, {green}, {blue}");
    let [red, green, blue] = channels(&with(Colour { highlights: [1.0, 1.0, 0.5], ..under }));
    assert!(blue < red && red == green, "less blue: {red}, {green}, {blue}");
    // Nothing shows where the picture shows nothing: the frame around the letters stays black.
    let lifted = with(Colour { shadows: [0.5; 3], ..Colour::default() });
    assert_eq!(&lifted.rgba[..4], &[0, 0, 0, 255]);
}

#[test]
fn a_faster_node_shows_later_media_sooner() {
    // The movie's letters are on the left for its first second and on the right after it.
    let (event, mut cut) = with_movie();
    let id = cut.spine[0].id;
    let media: MediaLengths = [(AssetId(1), event.assets[0].duration)].into_iter().collect();
    // The node plays the whole movie.
    cut.apply(Edit::Trim { id, edge: cutcraft_doc::Edge::End, delta: Tick::from_seconds_f64(60.0) }, &media).unwrap();
    let whole = cut.duration();
    let at = Tick::from_seconds_f64(0.75);
    let mut renderer = Renderer::new();
    let (left, right) = halves(&renderer.frame(&event, &cut, at));
    assert!(left > right, "at its own speed the first second is still playing: {left}, {right}");
    cut.apply(Edit::SetSpeed { id, speed: 2.0 }, &media).unwrap();
    assert!(cut.duration() < whole);
    let fast = renderer.frame(&event, &cut, at);
    assert!(fast.notes.is_empty(), "{:?}", fast.notes);
    let (left, right) = halves(&fast);
    assert!(right > left, "twice as fast, the second second has come: {left}, {right}");
}

#[test]
fn a_title_with_keyframes_crosses_the_frame() {
    let event = Event::new("Event");
    let mut cut = sequence(320, 180);
    let second = Tick::from_seconds_f64(1.0);
    cut.apply(Edit::Append { node: Node::new("Words", Content::Title { text: "Hi".into() }, second) }, &MediaLengths::new()).unwrap();
    let id = cut.spine[0].id;
    let last = Tick::from_seconds_f64(0.75);
    for (offset, x, opacity) in [(Tick::ZERO, -0.25, 1.0), (last, 0.25, 0.5)] {
        let keyframe = cutcraft_doc::Keyframe { offset, placement: Placement { x, ..Placement::default() }, opacity };
        cut.apply(Edit::SetKeyframe { id, keyframe }, &MediaLengths::new()).unwrap();
    }
    let mut renderer = Renderer::new();
    let start = renderer.frame(&event, &cut, Tick::ZERO);
    let (left, right) = halves(&start);
    assert!(left > 0 && right == 0, "it starts on the left: {left}, {right}");
    let end = renderer.frame(&event, &cut, last);
    let (left, right) = halves(&end);
    assert!(right > 0 && left == 0, "and ends on the right: {left}, {right}");
    assert!(light(&end.rgba) < light(&start.rgba), "half as clear");
    let (left, right) = halves(&renderer.frame(&event, &cut, Tick::from_seconds_f64(0.375)));
    assert!(left > 0 && right > 0, "and is in the middle between: {left}, {right}");
}

#[test]
fn each_way_in_shows_the_new_picture_differently_at_the_cut() {
    use cutcraft_doc::Transition;
    let event = Event::new("Event");
    let mut cut = sequence(320, 180);
    let second = Tick::from_seconds_f64(1.0);
    // Nothing to see, then letters in the middle of the frame.
    for (name, text) in [("Nothing", " "), ("Words", "HHHH")] {
        cut.apply(Edit::Append { node: Node::new(name, Content::Title { text: text.into() }, second) }, &MediaLengths::new()).unwrap();
    }
    let id = cut.spine[1].id;
    cut.apply(Edit::SetDissolve { id, duration: Tick::from_seconds_f64(0.5) }, &MediaLengths::new()).unwrap();
    let mut renderer = Renderer::new();
    let whole = halves(&renderer.frame(&event, &cut, Tick::from_seconds_f64(1.5)));
    let mut at_cut = |transition: Transition| {
        if transition != Transition::Dissolve {
            cut.apply(Edit::SetTransition { id, transition }, &MediaLengths::new()).unwrap();
        }
        halves(&renderer.frame(&event, &cut, second))
    };
    let (left, right) = at_cut(Transition::Dissolve);
    assert!(left > 0 && right > 0 && left < whole.0 && right < whole.1, "half there, all over: {left}, {right}");
    let (left, right) = at_cut(Transition::Wipe);
    assert!(left > whole.0 * 9 / 10 && right < whole.1 / 10, "the left half is uncovered: {left}, {right} of {whole:?}");
    let (left, right) = at_cut(Transition::Slide);
    assert!(left == 0 && right > 0, "half way in from the right: {left}, {right}");
    assert_eq!(at_cut(Transition::Dip), (0, 0), "black between the two");
    let (left, right) = at_cut(Transition::WipeFromRight);
    assert!(right > whole.1 * 9 / 10 && left < whole.0 / 10, "the right half is uncovered: {left}, {right} of {whole:?}");
    let (left, right) = at_cut(Transition::SlideFromLeft);
    assert!(right == 0 && left > 0, "half way in from the left: {left}, {right}");

    // From above and below, with the letters filling the height of the frame: the light in the top and bottom halves.
    cut.apply(Edit::SetPlacement { id, placement: cutcraft_doc::Placement { scale: 8.0, ..Default::default() } }, &MediaLengths::new()).unwrap();
    let mut up_and_down = |transition: Transition, time: Tick| {
        // It may be the one already set.
        let _ = cut.apply(Edit::SetTransition { id, transition }, &MediaLengths::new());
        assert_eq!(cut.spine[1].transition, transition);
        let frame = renderer.frame(&event, &cut, time);
        let (top, bottom) = frame.rgba.split_at(frame.rgba.len() / 2);
        (light(top), light(bottom))
    };
    let all = up_and_down(Transition::WipeFromTop, Tick::from_seconds_f64(1.5));
    assert!(all.0 > 0 && all.1 > 0);
    let (top, bottom) = up_and_down(Transition::WipeFromTop, second);
    assert!(top > all.0 * 9 / 10 && bottom < all.1 / 10, "the top half is uncovered: {top}, {bottom} of {all:?}");
    let (top, bottom) = up_and_down(Transition::WipeFromBottom, second);
    assert!(bottom > all.1 * 9 / 10 && top < all.0 / 10, "the bottom half is uncovered: {top}, {bottom} of {all:?}");
    let (top, bottom) = up_and_down(Transition::SlideFromTop, second);
    assert!(top > bottom * 3, "half way in from above: {top}, {bottom}");
    let (top, bottom) = up_and_down(Transition::SlideFromBottom, second);
    assert!(bottom > top * 3, "half way in from below: {top}, {bottom}");
}

#[test]
fn a_sequence_plays_inside_another_and_follows_its_changes() {
    // Inside: the movie's first second, letters on the left and a tone. Outside: that sequence, as media.
    let (mut event, inside) = with_movie();
    let path = PathBuf::from(event.assets[0].path.clone().unwrap());
    event.assets[0].audio = probe(&path).unwrap().sound.map(|(sample_rate, channels)| AudioInfo { sample_rate, channels });
    event.sequences.push(inside);
    let nested = event.media_of_sequence(0, AssetId(2)).unwrap();
    assert_eq!(event.media_of_sequence(0, AssetId(3)), Some(nested), "one piece of media for one sequence");
    assert_eq!(event.media_of_sequence(5, AssetId(3)), None);
    let second = Tick::from_seconds_f64(1.0);
    let mut cut = sequence(320, 180);
    cut.apply(Edit::Append { node: Node::new("Inside", Content::Media { asset: nested, source_in: Tick::ZERO }, second) }, &event.media_lengths())
        .unwrap();
    let at = Tick::from_seconds_f64(0.5);
    let mut renderer = Renderer::new();
    let own = renderer.frame(&event, &event.sequences[0], at);
    let seen = renderer.frame(&event, &cut, at);
    assert!(seen.notes.is_empty(), "{:?}", seen.notes);
    assert!(light(&seen.rgba) > 0 && seen.rgba == own.rgba, "the same frame as the sequence inside shows");
    let heard = renderer.mix(&event, &cut, 0, 24_000);
    let direct = renderer.mix(&event, &event.sequences[0], 0, 24_000);
    assert!(loudness(&heard.left) > 0.0);
    assert!((loudness(&heard.left) - loudness(&direct.left)).abs() < loudness(&direct.left) / 100.0, "and the same sound");

    // A change inside shows outside, and the media is as long as the sequence now is.
    let id = event.sequences[0].spine[0].id;
    event.sequences[0].apply(Edit::SetEnabled { id, enabled: false }, &MediaLengths::new()).unwrap();
    assert_eq!(light(&renderer.frame(&event, &cut, at).rgba), 0);
    event.sequences[0].apply(Edit::Trim { id, edge: cutcraft_doc::Edge::End, delta: Tick::from_seconds_f64(-0.5) }, &MediaLengths::new()).unwrap();
    assert_eq!(event.media_lengths()[&nested], Tick::from_seconds_f64(0.5));

    // A sequence that shows itself, at the same moment, would never end: it is stopped, and said.
    event.sequences.push(sequence(320, 180));
    let own = event.media_of_sequence(1, AssetId(3)).unwrap();
    let itself = Node::new("Itself", Content::Media { asset: own, source_in: Tick::ZERO }, second);
    event.sequences[1].apply(Edit::Append { node: itself }, &MediaLengths::new()).unwrap();
    assert!(!renderer.frame(&event, &event.sequences[1], at).notes.is_empty());
    assert!(!renderer.mix(&event, &event.sequences[1], 0, 1000).notes.is_empty());
}

#[test]
fn a_title_takes_its_colour_side_and_plate() {
    use cutcraft_doc::{Align, TitleStyle};
    let event = Event::new("Event");
    let mut cut = sequence(320, 180);
    let second = Tick::from_seconds_f64(1.0);
    // A long line over a short one: the short one shows which side the lines are set against.
    cut.apply(Edit::Append { node: Node::new("Words", Content::Title { text: "HHHHHHHHHHHH\nH".into() }, second) }, &MediaLengths::new()).unwrap();
    let id = cut.spine[0].id;
    let mut renderer = Renderer::new();
    let mut with = |cut: &mut Sequence, style: TitleStyle| {
        cut.apply(Edit::SetTitleStyle { id, style }, &MediaLengths::new()).unwrap();
        renderer.frame(&event, cut, Tick::ZERO)
    };
    let (left, right) = halves(&with(&mut cut, TitleStyle { align: Align::Left, ..TitleStyle::default() }));
    assert!(left > right, "set left: {left}, {right}");
    let (left, right) = halves(&with(&mut cut, TitleStyle { align: Align::Right, ..TitleStyle::default() }));
    assert!(right > left, "set right: {left}, {right}");
    let [red, green, blue] = channels(&with(&mut cut, TitleStyle { colour: [255, 128, 0], ..TitleStyle::default() }));
    assert!(red > green && green > blue && blue == 0, "orange letters: {red}, {green}, {blue}");

    // A plate hides what is under the title around its letters.
    let over = Node::new("Over", Content::Title { text: ".".into() }, second);
    cut.apply(Edit::Attach { at: Tick::ZERO, lane: 1, node: over }, &MediaLengths::new()).unwrap();
    let over = cut.spine[0].attached[0].node.id;
    let open = light(&renderer.frame(&event, &cut, Tick::ZERO).rgba);
    cut.apply(Edit::SetTitleStyle { id: over, style: TitleStyle { backing: 1.0, ..TitleStyle::default() } }, &MediaLengths::new()).unwrap();
    assert!(light(&renderer.frame(&event, &cut, Tick::ZERO).rgba) < open);
}

#[test]
fn levels_make_a_node_louder_and_quieter_over_time_and_stay_with_the_sound_through_a_trim() {
    use cutcraft_doc::Level;
    let (mut event, mut cut) = with_movie();
    let path = PathBuf::from(event.assets[0].path.clone().unwrap());
    event.assets[0].audio = probe(&path).unwrap().sound.map(|(sample_rate, channels)| AudioInfo { sample_rate, channels });
    let lengths = event.media_lengths();
    let id = cut.spine[0].id;
    let mut renderer = Renderer::new();
    // The node is a second long. Loudness of its first, middle and last tenth.
    let mut heard = |cut: &Sequence| [0u64, 21_600, 43_200].map(|start| loudness(&renderer.mix(&event, cut, start, 4800).left));
    let flat = heard(&cut);
    // Silent at the start, as loud as it was at the end.
    let half = Tick::from_seconds_f64(0.5);
    let end = Tick::from_seconds_f64(1.0) - Tick::from_seconds_f64(1.0 / 24.0);
    cut.apply(Edit::SetLevel { id, level: Level { offset: Tick::ZERO, gain_db: -96.0 } }, &lengths).unwrap();
    cut.apply(Edit::SetLevel { id, level: Level { offset: end, gain_db: 0.0 } }, &lengths).unwrap();
    let rising = heard(&cut);
    assert!(rising[0] < rising[1] && rising[1] < rising[2], "{rising:?}");
    assert!(rising[0] < flat[0] / 1000.0 && rising[2] > flat[2] / 2.0, "{rising:?} of {flat:?}");

    // With the first half trimmed off, the node starts as loud as its middle was, and the gain setting is not used.
    let middle = cut.spine[0].gain_at(0.5);
    cut.apply(Edit::Trim { id, edge: cutcraft_doc::Edge::Start, delta: half }, &lengths).unwrap();
    assert!((cut.spine[0].gain_at(0.0) - middle).abs() < 0.01 && cut.spine[0].gain_at(10.0) == 0.0);
    cut.apply(Edit::SetGain { id, gain_db: -96.0 }, &lengths).unwrap();
    assert!(loudness(&renderer.mix(&event, &cut, 19_200, 4800).left) > 0.0);

    // A level is kept inside the node, and removing the last ones gives the gain setting back.
    cut.apply(Edit::SetLevel { id, level: Level { offset: Tick::from_seconds_f64(3.0), gain_db: 0.0 } }, &lengths).unwrap_err();
    cut.apply(Edit::SetLevel { id, level: Level { offset: Tick::ZERO, gain_db: 100.0 } }, &lengths).unwrap_err();
    for level in cut.spine[0].levels.clone() {
        cut.apply(Edit::RemoveLevel { id, offset: level.offset }, &lengths).unwrap();
    }
    assert_eq!(cut.spine[0].gain_at(0.2), -96.0);
}

#[test]
fn a_movie_can_be_a_part_of_the_sequence_smaller_and_closer_or_looser() {
    use cutcraft_render::{Delivery, Quality, export_as};
    let (event, mut cut) = with_movie();
    let lengths = event.media_lengths();
    let id = cut.spine[0].id;
    cut.apply(Edit::Trim { id, edge: cutcraft_doc::Edge::End, delta: Tick::from_seconds_f64(1.0) }, &lengths).unwrap();
    let write = |name: &str, delivery: Delivery| {
        let path = out(name);
        let done = export_as(&event, &cut, &path, delivery, |_, _| true).unwrap();
        (done, std::fs::metadata(&path).unwrap().len(), path)
    };
    let (whole, good, _) = write("whole.mp4", Delivery::default());
    let (_, best, _) = write("best.mp4", Delivery { quality: Quality::Best, ..Delivery::default() });
    let (_, small, _) = write("small.mp4", Delivery { quality: Quality::Small, ..Delivery::default() });
    assert!(small < good && good < best, "{small} {good} {best}");

    // The second half, at half the width: letters on the right, where the whole movie starts with them on the left.
    let from = Tick::from_seconds_f64(1.0);
    let (part, _, path) = write("part.mp4", Delivery { wide: Some(160), from, ..Delivery::default() });
    assert_eq!((part.width, part.height, part.frames), (160, 90, whole.frames / 2));
    let mut movie = Movie::open(&path).unwrap();
    let read = movie.picture_at(Tick::ZERO).unwrap();
    let (left, right) = halves(&cutcraft_render::Frame { width: read.width, height: read.height, rgba: read.rgba.clone(), notes: Vec::new() });
    assert!(right > left, "{left} {right}");
    // Nothing is in a part that starts at the end.
    let nothing = Delivery { from: Tick::from_seconds_f64(5.0), ..Delivery::default() };
    assert_eq!(export_as(&event, &cut, &out("nothing.mp4"), nothing, |_, _| true), Err(ExportError::Empty));
}

#[test]
fn a_node_playing_backwards_shows_and_sounds_its_end_first() {
    // The movie's letters are on the left for its first second and on the right after it.
    let (mut event, mut cut) = with_movie();
    let id = cut.spine[0].id;
    let media: MediaLengths = [(AssetId(1), event.assets[0].duration)].into_iter().collect();
    cut.apply(Edit::Trim { id, edge: cutcraft_doc::Edge::End, delta: Tick::from_seconds_f64(60.0) }, &media).unwrap();
    let (early, late) = (Tick::from_seconds_f64(0.25), cut.duration() - Tick::from_seconds_f64(0.25));
    let mut renderer = Renderer::new();
    let forwards = (renderer.frame(&event, &cut, Tick::ZERO), renderer.frame(&event, &cut, cut.duration() - Tick(1)));
    cut.apply(Edit::SetBackwards { id, backwards: true }, &media).unwrap();
    let (left, right) = halves(&renderer.frame(&event, &cut, early));
    assert!(right > left, "it starts on the movie's end: {left}, {right}");
    let (left, right) = halves(&renderer.frame(&event, &cut, late));
    assert!(left > right, "and ends on the movie's start: {left}, {right}");
    // Its first frame is the last one it showed forwards, and its last the first.
    let first = renderer.frame(&event, &cut, Tick::ZERO);
    assert!(first.notes.is_empty(), "{:?}", first.notes);
    assert!(first.rgba == forwards.1.rgba && renderer.frame(&event, &cut, cut.duration() - Tick(1)).rgba == forwards.0.rgba);

    // A sequence with a tone and then silence, played backwards inside another, is silent first.
    let path = PathBuf::from(event.assets[0].path.clone().unwrap());
    event.assets[0].audio = probe(&path).unwrap().sound.map(|(sample_rate, channels)| AudioInfo { sample_rate, channels });
    let second = Tick::from_seconds_f64(1.0);
    let (_, mut inside) = with_movie();
    inside.apply(Edit::Append { node: Node::gap(second) }, &media).unwrap();
    event.sequences.push(inside);
    let nested = event.media_of_sequence(0, AssetId(2)).unwrap();
    let mut outer = sequence(320, 180);
    let node = Node::new("Inside", Content::Media { asset: nested, source_in: Tick::ZERO }, second + second);
    outer.apply(Edit::Append { node }, &event.media_lengths()).unwrap();
    let halves_heard = |renderer: &mut Renderer, outer: &Sequence| {
        let (first, last) = (renderer.mix(&event, outer, 0, 40_000), renderer.mix(&event, outer, 56_000, 40_000));
        assert!(first.notes.is_empty() && last.notes.is_empty(), "{:?} {:?}", first.notes, last.notes);
        (loudness(&first.left), loudness(&last.left))
    };
    let (first, last) = halves_heard(&mut renderer, &outer);
    assert!(first > 0.0 && last == 0.0, "forwards: {first}, {last}");
    let id = outer.spine[0].id;
    outer.apply(Edit::SetBackwards { id, backwards: true }, &event.media_lengths()).unwrap();
    let (first, last) = halves_heard(&mut renderer, &outer);
    assert!(first == 0.0 && last > 0.0, "backwards: {first}, {last}");
}

#[test]
fn the_sound_alone_is_written_as_long_as_the_part_asked_for() {
    let (mut event, cut) = with_movie();
    let wav = out("alone.wav");
    // Nothing with sound: no file, and the reason.
    assert_eq!(export(&event, &cut, &wav, |_, _| true), Err(ExportError::NoSound));
    assert!(!wav.exists());
    let path = PathBuf::from(event.assets[0].path.clone().unwrap());
    event.assets[0].audio = probe(&path).unwrap().sound.map(|(sample_rate, channels)| AudioInfo { sample_rate, channels });
    let done = export(&event, &cut, &wav, |_, _| true).unwrap();
    assert!(done.sound && done.notes.is_empty(), "{:?}", done.notes);
    assert_eq!(probe(&wav).unwrap().sound, Some((cut.format.sample_rate, 2)));
    let whole = cutcraft_media::sound(&wav).unwrap();
    assert_eq!(whole.channels[0].len() as u64, u64::from(cut.format.sample_rate), "a second of sequence is a second of sound");
    // What is in the file is what the sequence sounds like.
    let mix = Renderer::new().mix(&event, &cut, 0, whole.channels[0].len());
    assert!(loudness(&mix.left) > 0.0);
    let apart: Vec<f32> = whole.channels[0].iter().zip(&mix.left).map(|(wrote, mixed)| wrote - mixed).collect();
    assert!(loudness(&apart) < loudness(&mix.left) / 10_000.0);
    let delivery = cutcraft_render::Delivery { from: Tick::from_seconds_f64(0.5), ..Default::default() };
    cutcraft_render::export_as(&event, &cut, &wav, delivery, |_, _| true).unwrap();
    assert_eq!(cutcraft_media::sound(&wav).unwrap().channels[0].len() * 2, whole.channels[0].len());
    // Stopped, it leaves no file.
    assert_eq!(export(&event, &cut, &wav, |_, _| false), Err(ExportError::Stopped));
    assert!(!wav.exists());
}

#[test]
fn a_node_s_sound_has_more_or_less_of_each_band_and_is_evened_out() {
    use cutcraft_doc::Tone;
    // The movie's sound is one steady tone of 440 hertz: nearest the low band, far under the high one.
    let (mut event, mut cut) = with_movie();
    let path = PathBuf::from(event.assets[0].path.clone().unwrap());
    event.assets[0].audio = probe(&path).unwrap().sound.map(|(sample_rate, channels)| AudioInfo { sample_rate, channels });
    let id = cut.spine[0].id;
    let mut renderer = Renderer::new();
    let mut with = |cut: &mut Sequence, tone: Tone| {
        let _ = cut.apply(Edit::SetTone { id, tone }, &MediaLengths::new());
        assert_eq!(cut.spine[0].tone, tone);
        let mix = renderer.mix(&event, cut, 24_000, 12_000);
        assert!(mix.notes.is_empty(), "{:?}", mix.notes);
        loudness(&mix.left)
    };
    let plain = with(&mut cut, Tone::default());
    let more_bass = with(&mut cut, Tone { bass_db: 12.0, ..Tone::default() });
    let less_bass = with(&mut cut, Tone { bass_db: -12.0, ..Tone::default() });
    let more_mid = with(&mut cut, Tone { mid_db: 12.0, ..Tone::default() });
    let more_treble = with(&mut cut, Tone { treble_db: 12.0, ..Tone::default() });
    assert!(more_bass > plain && plain > less_bass, "{less_bass}, {plain}, {more_bass}");
    assert!(more_mid > plain, "the middle band reaches down to the tone: {more_mid} of {plain}");
    assert!(more_treble < more_bass && more_treble < more_mid, "the high band is furthest from it: {more_treble}");
    assert!((more_treble - plain).abs() < plain * 0.1, "and leaves it nearly as it was: {more_treble} of {plain}");

    // Evened out, the tone is quieter the further it is pulled down, and never louder.
    let some = with(&mut cut, Tone { even: 0.5, ..Tone::default() });
    let much = with(&mut cut, Tone { even: 1.0, ..Tone::default() });
    assert!(much < some && some <= plain && much < plain * 0.5, "{much}, {some}, {plain}");
    // A block sounds the same heard by itself as at the end of a longer one: it has settled by then.
    let (short, long) = (renderer.mix(&event, &cut, 36_000, 1000), renderer.mix(&event, &cut, 30_000, 7000));
    let apart: Vec<f32> = short.left.iter().zip(&long.left[6000..7000]).map(|(a, b)| a - b).collect();
    assert!(loudness(&apart) < loudness(&short.left) / 100.0, "{} of {}", loudness(&apart), loudness(&short.left));

    for tone in [Tone { bass_db: 30.0, ..Tone::default() }, Tone { treble_db: f64::NAN, ..Tone::default() }, Tone { even: 1.5, ..Tone::default() }] {
        assert_eq!(cut.apply(Edit::SetTone { id, tone }, &MediaLengths::new()), Err(cutcraft_doc::EditError::BadValue), "{tone:?}");
    }
}

#[test]
fn a_node_s_sound_goes_to_a_side_and_loses_what_is_cut() {
    // The movie's sound is one steady tone of 440 hertz.
    let (mut event, mut cut) = with_movie();
    let path = PathBuf::from(event.assets[0].path.clone().unwrap());
    event.assets[0].audio = probe(&path).unwrap().sound.map(|(sample_rate, channels)| AudioInfo { sample_rate, channels });
    let id = cut.spine[0].id;
    let mut renderer = Renderer::new();
    let mut heard = |cut: &Sequence, start: u64, frames: usize| {
        let mix = renderer.mix(&event, cut, start, frames);
        assert!(mix.notes.is_empty(), "{:?}", mix.notes);
        mix
    };
    let plain = heard(&cut, 12_000, 12_000);
    let (left, right) = (loudness(&plain.left), loudness(&plain.right));
    assert!(left > 0.0 && right > 0.0);
    let set = |cut: &mut Sequence, tone: cutcraft_doc::Tone| cut.apply(Edit::SetTone { id, tone }, &MediaLengths::new());

    set(&mut cut, cutcraft_doc::Tone { pan: -1.0, ..Default::default() }).unwrap();
    let sided = heard(&cut, 12_000, 12_000);
    assert_eq!((loudness(&sided.left), loudness(&sided.right)), (left, 0.0), "all to the left: the left as it was");
    set(&mut cut, cutcraft_doc::Tone { pan: 0.5, ..Default::default() }).unwrap();
    let sided = heard(&cut, 12_000, 12_000);
    assert!(loudness(&sided.left) < left && loudness(&sided.left) > 0.0 && loudness(&sided.right) == right);

    // A low cut far above the tone takes nearly all of it; a high cut above it leaves nearly all.
    set(&mut cut, cutcraft_doc::Tone { low_cut: 2000.0, ..Default::default() }).unwrap();
    let thin = heard(&cut, 12_000, 12_000);
    assert!(loudness(&thin.left) < left / 50.0, "{} of {left}", loudness(&thin.left));
    // A block sounds the same heard by itself as in the middle of a longer one.
    let (short, long) = (heard(&cut, 24_000, 1000), heard(&cut, 20_000, 6000));
    let apart: Vec<f32> = short.left.iter().zip(&long.left[4000..5000]).map(|(a, b)| a - b).collect();
    assert!(loudness(&apart) < loudness(&short.left) / 10_000.0, "{} of {}", loudness(&apart), loudness(&short.left));
    set(&mut cut, cutcraft_doc::Tone { high_cut: 4000.0, ..Default::default() }).unwrap();
    assert!(loudness(&heard(&cut, 12_000, 12_000).left) > left * 0.8);
    set(&mut cut, cutcraft_doc::Tone { high_cut: 500.0, low_cut: 20.0, ..Default::default() }).unwrap();
    let dull = loudness(&heard(&cut, 12_000, 12_000).left);
    assert!(dull < left * 0.8 && dull > left / 50.0, "close under the cut, some of it goes: {dull} of {left}");

    // What no ear would want is refused.
    for tone in [
        cutcraft_doc::Tone { pan: 1.5, ..Default::default() },
        cutcraft_doc::Tone { low_cut: 5.0, ..Default::default() },
        cutcraft_doc::Tone { high_cut: 90_000.0, ..Default::default() },
        cutcraft_doc::Tone { low_cut: 1500.0, high_cut: 1000.0, ..Default::default() },
        cutcraft_doc::Tone { pan: f64::NAN, ..Default::default() },
    ] {
        assert_eq!(set(&mut cut, tone), Err(cutcraft_doc::EditError::BadValue), "{tone:?}");
    }
}

#[test]
fn a_held_frame_stays_as_it_is_and_makes_no_sound() {
    // The movie's letters are on the left for its first second and on the right after it.
    let (mut event, mut cut) = with_movie();
    let path = PathBuf::from(event.assets[0].path.clone().unwrap());
    event.assets[0].audio = probe(&path).unwrap().sound.map(|(sample_rate, channels)| AudioInfo { sample_rate, channels });
    let media = event.media_lengths();
    let id = cut.spine[0].id;
    cut.apply(Edit::Trim { id, edge: cutcraft_doc::Edge::End, delta: Tick::from_seconds_f64(60.0) }, &media).unwrap();
    let whole = cut.duration();
    let (at, second) = (Tick::from_seconds_f64(0.5), Tick::from_seconds_f64(1.0));
    let mut renderer = Renderer::new();
    let was = renderer.frame(&event, &cut, at);
    cut.apply(Edit::Freeze { at, duration: second + second }, &media).unwrap();
    assert_eq!(cut.duration(), whole + second + second);
    // Through the two seconds the frame at the cut goes on showing, though the movie would have moved to the right.
    for later in [0.0, 0.9, 1.9] {
        let held = renderer.frame(&event, &cut, at + Tick::from_seconds_f64(later));
        assert!(held.notes.is_empty(), "{:?}", held.notes);
        assert!(held.rgba == was.rgba, "{later} s into the hold");
    }
    // Then the movie goes on from where it stopped.
    let (left, right) = halves(&renderer.frame(&event, &cut, at + second + second + Tick::from_seconds_f64(0.75)));
    assert!(right > left, "{left}, {right}");
    // Sound before it and after it, none in it.
    let rate = u64::from(cut.format.sample_rate);
    let loud = |renderer: &mut Renderer, from: u64| loudness(&renderer.mix(&event, &cut, from, 12_000).left);
    assert!(loud(&mut renderer, 0) > 0.0 && loud(&mut renderer, rate * 3) > 0.0);
    assert_eq!(loud(&mut renderer, rate), 0.0);
}

#[test]
fn grouped_angles_show_and_sound_the_angle_a_node_is_set_to() {
    use cutcraft_doc::Angle;
    // The movie's letters are on the left for its first second and on the right after it; here it is silent media,
    // and the tone is media with sound alone.
    let (mut event, _) = with_movie();
    let tone = made::tone();
    let (sample_rate, channels) = probe(&tone).unwrap().sound.unwrap();
    event.assets.push(Asset {
        id: AssetId(2),
        name: "tone".into(),
        path: Some(tone.display().to_string()),
        duration: probe(&tone).unwrap().duration,
        video: None,
        audio: Some(AudioInfo { sample_rate, channels }),
        keywords: Vec::new(),
        rating: Default::default(),
        sequence: None,
        angles: Vec::new(),
        proxy: None,
    });
    let second = Tick::from_seconds_f64(1.0);
    let (movie, sound) = (AssetId(1), AssetId(2));
    // Nothing to group, media there is not, and media with no moment in common make no group.
    assert_eq!(event.group_media(AssetId(9), "None", Vec::new()), None);
    assert_eq!(event.group_media(AssetId(9), "Missing", vec![Angle { asset: AssetId(7), offset: Tick::ZERO }]), None);
    assert_eq!(event.group_media(AssetId(9), "Past", vec![Angle { asset: movie, offset: second + second + second }]), None);
    // The same movie from its start and from a second in, and the tone.
    let angles = vec![Angle { asset: movie, offset: Tick::ZERO }, Angle { asset: movie, offset: second }, Angle { asset: sound, offset: Tick::ZERO }];
    let group = event.group_media(AssetId(3), "Scene", angles).unwrap();
    assert_eq!(event.group_media(AssetId(9), "Of a group", vec![Angle { asset: group, offset: Tick::ZERO }]), None);
    let lengths = event.media_lengths();
    assert!(lengths[&group] < lengths[&movie] && lengths[&group] > Tick::ZERO, "as long as all its angles have media");

    let mut cut = sequence(320, 180);
    cut.apply(
        Edit::Append { node: Node::new("Scene", Content::Media { asset: group, source_in: Tick::ZERO }, Tick::from_seconds_f64(0.75)) },
        &lengths,
    )
    .unwrap();
    let id = cut.spine[0].id;
    cut.apply(Edit::Trim { id, edge: cutcraft_doc::Edge::End, delta: second + second + second }, &lengths).unwrap();
    assert!(cut.duration() <= lengths[&group] && cut.duration() > Tick::from_seconds_f64(0.75), "a node on the group trims no longer than the group");
    let at = Tick::from_seconds_f64(0.5);
    let mut renderer = Renderer::new();
    let mut seen_and_heard = |cut: &Sequence| {
        let (frame, mix) = (renderer.frame(&event, cut, at), renderer.mix(&event, cut, 0, 12_000));
        (halves(&frame), loudness(&mix.left), frame.notes.len() + mix.notes.len())
    };
    let ((left, right), loud, notes) = seen_and_heard(&cut);
    assert!(left > right && loud == 0.0 && notes == 0, "the first angle: the movie's start, which is silent: {left}, {right}, {loud}");
    let set = |cut: &mut Sequence, angle: usize, sound: Option<usize>| cut.apply(Edit::SetAngle { id, angle, sound }, &lengths).unwrap();
    set(&mut cut, 1, None);
    let ((left, right), loud, notes) = seen_and_heard(&cut);
    assert!(right > left && loud == 0.0 && notes == 0, "the second: the movie a second in: {left}, {right}");
    set(&mut cut, 1, Some(2));
    let ((left, right), loud, notes) = seen_and_heard(&cut);
    assert!(right > left && loud > 0.0 && notes == 0, "the same picture, with the third angle's sound");
    set(&mut cut, 2, None);
    let ((left, right), loud, notes) = seen_and_heard(&cut);
    assert!(left + right == 0 && loud > 0.0 && notes == 0, "the third has sound and no picture");
    // An angle the group does not have shows nothing, and that is said.
    set(&mut cut, 5, None);
    let ((left, right), loud, notes) = seen_and_heard(&cut);
    assert!(left + right == 0 && loud == 0.0 && notes == 2);
}

#[test]
fn effects_change_a_node_s_picture_each_in_its_own_way() {
    use cutcraft_doc::Effect;
    // The movie's letters are on the left for its first second.
    let (event, mut cut) = with_movie();
    let id = cut.spine[0].id;
    let at = Tick::from_seconds_f64(0.5);
    let mut renderer = Renderer::new();
    let mut with = |effects: Vec<Effect>| {
        // It may be what is already set.
        let _ = cut.apply(Edit::SetEffects { id, effects: effects.clone() }, &MediaLengths::new());
        assert_eq!(cut.spine[0].effects, effects);
        let frame = renderer.frame(&event, &cut, at);
        assert!(frame.notes.is_empty(), "{:?}", frame.notes);
        frame
    };
    let plain = with(Vec::new());
    let (left, right) = halves(&plain);
    assert!(left > right);
    let all = light(&plain.rgba) as f64;
    let near = |a: f64, b: f64, part: f64| (a - b).abs() <= b.abs() * part;

    let (mirrored_left, mirrored_right) = halves(&with(vec![Effect::Mirror]));
    assert!(near(mirrored_left as f64, right as f64, 0.02) && near(mirrored_right as f64, left as f64, 0.02), "left and right change over");
    assert!(with(vec![Effect::Mirror, Effect::Mirror]).rgba == plain.rgba, "and twice is as it was");

    let top_and_bottom = |frame: &cutcraft_render::Frame| {
        let (top, bottom) = frame.rgba.split_at(frame.rgba.len() / 2);
        (light(top) as f64, light(bottom) as f64)
    };
    let (top, bottom) = top_and_bottom(&plain);
    let (flipped_top, flipped_bottom) = top_and_bottom(&with(vec![Effect::Flip]));
    assert!(near(flipped_top, bottom, 0.02) && near(flipped_bottom, top, 0.02), "top and bottom change over");
    assert!(with(vec![Effect::Flip, Effect::Flip]).rgba == plain.rgba);

    // Inverted, each pixel has what it lacked: the two together are as much light as a white frame.
    let inverted = light(&with(vec![Effect::Invert]).rgba) as f64;
    let white = f64::from(plain.width * plain.height) * 255.0 * 3.0;
    assert!(near(inverted + all, white, 0.01), "{inverted} + {all} of {white}");

    // Blurred, there is as much light, with less difference between neighbours.
    let edges =
        |frame: &cutcraft_render::Frame| frame.rgba.as_chunks::<4>().0.windows(2).map(|pair| u64::from(pair[0][1].abs_diff(pair[1][1]))).sum::<u64>();
    let soft = with(vec![Effect::Blur { amount: 1.0 }]);
    assert!(near(light(&soft.rgba) as f64, all, 0.05), "{} of {all}", light(&soft.rgba));
    assert!(edges(&soft) * 2 < edges(&plain), "{} of {}", edges(&soft), edges(&plain));
    assert!(edges(&with(vec![Effect::Blur { amount: 0.3 }])) > edges(&soft), "less blur leaves more edge");

    // A vignette darkens most at the edges: mirrored first, so the letters are on both sides to be darkened.
    let dark = with(vec![Effect::Vignette { amount: 1.0 }]);
    assert!(light(&dark.rgba) < light(&plain.rgba));
    let middle = (plain.height as usize / 2 * plain.width as usize + plain.width as usize / 2) * 4;
    assert!(dark.rgba[middle].abs_diff(plain.rgba[middle]) <= 1, "the middle stays");

    // What is not an effect, or too many of them, is refused.
    // Masked to its right half, the picture keeps what is there and loses the letters on the left.
    let half = Effect::Mask { square: true, x: 0.25, y: 0.0, width: 0.5, height: 1.0, feather: 0.0, outside: false };
    let (masked_left, masked_right) = halves(&with(vec![half]));
    assert!(masked_left < left / 20 && near(masked_right as f64, right as f64, 0.05), "{masked_left} of {left}, {masked_right} of {right}");
    let bad_mask = Effect::Mask { square: true, x: 3.0, y: 0.0, width: 0.5, height: 1.0, feather: 0.0, outside: false };
    for effects in [vec![Effect::Blur { amount: 2.0 }], vec![Effect::Vignette { amount: f64::NAN }], vec![Effect::Invert; 9], vec![bad_mask]] {
        assert_eq!(cut.apply(Edit::SetEffects { id, effects }, &MediaLengths::new()), Err(cutcraft_doc::EditError::BadValue));
    }
}

#[test]
fn captions_are_drawn_low_in_the_picture_only_when_asked_and_only_while_they_show() {
    use cutcraft_doc::Caption;
    let event = Event::new("Event");
    let mut cut = sequence(320, 180);
    let second = Tick::from_seconds_f64(1.0);
    cut.apply(Edit::Append { node: Node::new("Rest", Content::Gap, second * 4) }, &MediaLengths::new()).unwrap_or_default();
    let captions = vec![
        Caption { start: second, end: second * 2, text: "Hello there".into() },
        Caption { start: second * 2, end: second * 3, text: "Two lines\nof words".into() },
    ];
    cut.apply(Edit::SetCaptions { captions }, &MediaLengths::new()).unwrap();
    let mut renderer = Renderer::new();
    // The light in the upper and the lower half of the frame.
    let mut halves_at = |cut: &Sequence, seconds: f64| {
        let frame = renderer.frame(&event, cut, Tick::from_seconds_f64(seconds));
        assert!(frame.notes.is_empty(), "{:?}", frame.notes);
        let (upper, lower) = frame.rgba.split_at(frame.rgba.len() / 2);
        (light(upper), light(lower))
    };
    let nothing = halves_at(&cut, 1.5);
    assert_eq!(nothing.0, nothing.1, "not drawn until asked for");
    cut.apply(Edit::BurnCaptions { on: true }, &MediaLengths::new()).unwrap();
    let (upper, lower) = halves_at(&cut, 1.5);
    assert!(lower > nothing.1 && upper == nothing.0, "low in the frame: {upper}, {lower} over {nothing:?}");
    let (_, two_lines) = halves_at(&cut, 2.5);
    assert!(two_lines > lower, "two lines are more letters: {two_lines} over {lower}");
    assert_eq!(halves_at(&cut, 0.5), nothing, "and none before the first starts");
    assert_eq!(halves_at(&cut, 3.5), nothing, "or after the last ends");
}

#[test]
fn a_sequence_s_loudness_follows_its_gain_and_silence_has_none() {
    // The movie's sound is one steady tone.
    let (mut event, mut cut) = with_movie();
    let path = PathBuf::from(event.assets[0].path.clone().unwrap());
    event.assets[0].audio = probe(&path).unwrap().sound.map(|(sample_rate, channels)| AudioInfo { sample_rate, channels });
    let id = cut.spine[0].id;
    let loud = cutcraft_render::loudness(&event, &cut, |_, _| true).unwrap();
    let (lufs, peak) = (loud.integrated.unwrap(), loud.true_peak.unwrap());
    assert!(lufs < 0.0 && peak <= 0.5 && peak > lufs, "{}", loud.said());
    assert!(loud.range < 1.0, "a steady tone has no range to speak of: {}", loud.range);
    assert!(loud.notes.is_empty(), "{:?}", loud.notes);
    // Six decibels quieter is six units less loud, and peaks six lower.
    cut.apply(Edit::SetGain { id, gain_db: -6.0 }, &MediaLengths::new()).unwrap();
    let quiet = cutcraft_render::loudness(&event, &cut, |_, _| true).unwrap();
    let fell = |before: f64, after: f64| (before - after - 6.0).abs() < 0.3;
    assert!(fell(lufs, quiet.integrated.unwrap()) && fell(peak, quiet.true_peak.unwrap()), "{} then {}", loud.said(), quiet.said());
    // It is told how far it has come, and stops when told to.
    let mut told = Vec::new();
    assert!(
        cutcraft_render::loudness(&event, &cut, |heard, of| {
            told.push((heard, of));
            false
        })
        .is_none()
    );
    assert_eq!(told.len(), 1);
    // Silence has no loudness and no peak.
    cut.apply(Edit::SetEnabled { id, enabled: false }, &MediaLengths::new()).unwrap();
    let silent = cutcraft_render::loudness(&event, &cut, |_, _| true).unwrap();
    assert_eq!((silent.integrated, silent.true_peak, silent.said().as_str()), (None, None, "silent"));
}

#[test]
fn a_node_put_through_a_colour_look_shows_what_the_look_makes_of_its_colours() {
    let mut event = Event::new("Event");
    let mut cut = sequence(160, 90);
    let second = Tick::from_seconds_f64(1.0);
    cut.apply(Edit::Append { node: Node::new("Words", Content::Title { text: "HHHH".into() }, second) }, &MediaLengths::new()).unwrap();
    let id = cut.spine[0].id;
    // Orange letters, and a look that swaps red and blue.
    let style = cutcraft_doc::TitleStyle { colour: [255, 128, 0], ..Default::default() };
    cut.apply(Edit::SetTitleStyle { id, style }, &MediaLengths::new()).unwrap();
    let mut data = Vec::new();
    for blue in 0..2 {
        for green in 0..2 {
            for red in 0..2 {
                data.extend([blue as f32, green as f32, red as f32]);
            }
        }
    }
    let look = event.add_look("Swapped", 2, data).unwrap();
    let mut renderer = Renderer::new();
    let mut with = |event: &Event, cut: &mut Sequence, colour: Colour| {
        let _ = cut.apply(Edit::SetColour { id, colour }, &MediaLengths::new());
        let frame = renderer.frame(event, cut, Tick::ZERO);
        (channels(&frame), frame.notes)
    };
    let ([red, green, blue], _) = with(&event, &mut cut, Colour::default());
    assert!(red > green && green > blue && blue == 0);
    let (swapped, notes) = with(&event, &mut cut, Colour { look: Some(look), ..Colour::default() });
    assert!(notes.is_empty(), "{notes:?}");
    let near = |a: u64, b: u64| a.abs_diff(b) <= b / 50 + 200;
    assert!(swapped[0] == 0 && near(swapped[1], green) && near(swapped[2], red), "{swapped:?} of {:?}", [red, green, blue]);
    // Half of the look is half way there, and none of it is the picture as it was.
    let (half, _) = with(&event, &mut cut, Colour { look: Some(look), look_strength: 0.5, ..Colour::default() });
    assert!(near(half[0], red / 2) && near(half[2], red / 2), "{half:?}");
    assert_eq!(with(&event, &mut cut, Colour { look: Some(look), look_strength: 0.0, ..Colour::default() }).0, [red, green, blue]);
    // The tone curve bends what the letters' colours become: with its top brought down, nothing is lighter than that.
    let (dimmed, _) = with(&event, &mut cut, Colour { curve: [0.0, 0.2, 0.3, 0.4, 0.5], ..Colour::default() });
    assert!(near(dimmed[0], red / 2) && dimmed[1] < green && dimmed[2] == 0, "{dimmed:?}");
    // The other settings come first: with no colour left, there is nothing for the look to swap.
    let (grey, _) = with(&event, &mut cut, Colour { look: Some(look), saturation: 0.0, ..Colour::default() });
    assert!(grey[0] == grey[1] && grey[1] == grey[2], "{grey:?}");
    // A look the event has not got is said, and the picture is as it was.
    let (lost, notes) = with(&event, &mut cut, Colour { look: Some(99), ..Colour::default() });
    assert!(lost == [red, green, blue] && notes.iter().any(|note| note.contains("colour look")), "{notes:?}");
}

#[test]
fn a_renderer_shows_a_proxy_only_when_told_to_and_a_movie_is_never_written_from_one() {
    // The media's proxy is a picture of another size: which of the two is drawn shows in the frame.
    let (mut event, cut) = with_movie();
    let folder = std::env::temp_dir().join(format!("cutcraft-render-proxy-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let small = folder.join("small.mp4");
    let id = event.assets[0].id;
    let done = cutcraft_render::make_proxy(&event, id, &small, 64, |_, _| true).unwrap();
    assert!(done.width <= 64, "{}", done.said());
    assert!(cutcraft_render::make_proxy(&event, id, &folder.join("small.wav"), 64, |_, _| true).is_err(), "a proxy is a movie");
    assert!(event.set_proxy(id, Some(small.display().to_string())));
    let at = Tick::from_seconds_f64(0.5);
    let mut renderer = Renderer::new();
    let own = renderer.frame(&event, &cut, at);
    renderer.proxies = true;
    let stood_in = renderer.frame(&event, &cut, at);
    assert!(own.notes.is_empty() && stood_in.notes.is_empty(), "{:?} {:?}", own.notes, stood_in.notes);
    // The same picture, less sharp: as much light on each side, but not the same pixels.
    let (a, b) = (halves(&own), halves(&stood_in));
    let near = |a: u64, b: u64| a.abs_diff(b) * 10 <= a.max(b);
    assert!(near(a.0, b.0) && a.0 > a.1 && b.0 > b.1, "{a:?} and {b:?}");
    assert!(own.rgba != stood_in.rgba, "it is the smaller movie that was drawn");
    // With the proxy's file gone, the preview says so, and what is written still comes from the media's own file.
    std::fs::remove_file(&small).unwrap();
    let mut fresh = Renderer::new();
    fresh.proxies = true;
    assert!(!fresh.frame(&event, &cut, at).notes.is_empty());
    let movie = folder.join("out.mp4");
    let written = cutcraft_render::export(&event, &cut, &movie, |_, _| true).unwrap();
    assert!(written.notes.is_empty(), "{:?}", written.notes);
    let _ = std::fs::remove_dir_all(&folder);
}
