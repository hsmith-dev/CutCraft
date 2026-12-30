//! Reading media files. The movie is the one the render crate's trials make (`made`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "../../../cutcraft-render/tests/it/made.rs"]
mod made;

use craft_time::Tick;
use cutcraft_media::{MediaError, Movie, probe};

#[test]
fn a_file_that_is_not_media_is_refused() {
    assert!(matches!(probe(std::path::Path::new("Cargo.toml")), Err(MediaError::Unsupported(_))));
    assert!(matches!(probe(std::path::Path::new("no-such-file.mp4")), Err(MediaError::Io(_))));
    let junk = std::env::temp_dir().join("cutcraft-junk.mp4");
    std::fs::write(&junk, b"not a movie at all").unwrap();
    assert!(probe(&junk).is_err());
    let _ = std::fs::remove_file(junk);
}

#[test]
fn a_movie_gives_the_same_picture_whichever_way_it_is_reached() {
    let path = made::movie();
    let facts = probe(&path).unwrap();
    let (width, height, rate) = facts.picture.unwrap();
    assert!(facts.duration > Tick::ZERO);
    let mut forward = Movie::open(&path).unwrap();
    let frames = rate.frame_at(facts.duration).min(40);
    let played: Vec<_> = (0..frames).map(|frame| forward.picture_at(rate.tick_of(frame)).unwrap().clone()).collect();
    assert!(played.iter().all(|picture| picture.width == width && picture.height == height));
    assert!(played.windows(2).any(|pair| pair[0] != pair[1]), "the picture changes");
    // Jumping straight to a frame, backwards, gives what playing up to it gave.
    let mut jumping = Movie::open(&path).unwrap();
    for frame in (0..frames).rev().step_by(7) {
        assert!(*jumping.picture_at(rate.tick_of(frame)).unwrap() == played[frame as usize], "frame {frame}");
    }
}

#[test]
fn a_sound_file_says_how_long_it_is_and_reads_back() {
    let path = made::tone();
    let facts = probe(&path).unwrap();
    assert_eq!((facts.picture, facts.sound), (None, Some((48_000, 2))));
    assert_eq!(facts.duration, Tick::from_seconds_f64(2.0));
    let sound = cutcraft_media::sound(&path).unwrap();
    assert_eq!(sound.channels.len(), 2);
    assert_eq!(sound.channels[0].len(), 96_000);
    assert!(sound.channels[0].iter().any(|sample| sample.abs() > 0.1), "the tone is heard");
    // The movie made from it has both picture and sound.
    let movie = probe(&made::movie()).unwrap();
    assert!(movie.picture.is_some() && movie.sound.is_some());
}

/// A picture whose left half is red and whose right half is blue, as RGB samples.
fn two_halves(width: u32, height: u32) -> Vec<u8> {
    (0..height).flat_map(|_| (0..width).flat_map(move |x| if x < width / 2 { [220, 30, 30] } else { [30, 30, 220] })).collect()
}

#[test]
fn a_still_is_one_picture_at_every_time() {
    let rgb = two_halves(64, 32);
    let png = std::env::temp_dir().join(format!("cutcraft-{}-still.png", std::process::id()));
    craft_png::write_8bit(std::fs::File::create(&png).unwrap(), 64, 32, craft_png::Layout::Rgb, &rgb).unwrap();
    let jpeg = png.with_extension("JPG");
    std::fs::write(&jpeg, craft_jpeg::encode_baseline(&rgb, 64, 32, 3, 90, craft_jpeg::ChromaSubsampling::default(), &[]).unwrap()).unwrap();
    for path in [&png, &jpeg] {
        let facts = probe(path).unwrap();
        assert_eq!((facts.picture.map(|(width, height, _)| (width, height)), facts.sound), (Some((64, 32)), None), "{path:?}");
        assert!(facts.duration >= Tick::from_seconds_f64(60.0), "a still can be held a long time");
        let mut movie = Movie::open(path).unwrap();
        let first = movie.picture_at(Tick::ZERO).unwrap().clone();
        assert!(*movie.picture_at(Tick::from_seconds_f64(30.0)).unwrap() == first);
        // Red on the left, blue on the right, as it was written.
        let pixel = |x: usize| &first.rgba[(16 * 64 + x) * 4..][..4];
        assert!(pixel(8)[0] > pixel(8)[2] && pixel(56)[2] > pixel(56)[0], "{path:?}: {:?} {:?}", pixel(8), pixel(56));
        assert_eq!(pixel(8)[3], 255);
        let _ = std::fs::remove_file(path);
    }
    // A file that only has a picture's name is refused.
    std::fs::write(&png, b"not a picture").unwrap();
    assert!(probe(&png).is_err());
    let _ = std::fs::remove_file(png);
}

#[test]
fn recordings_of_one_moment_are_lined_up_by_their_sound() {
    // One stretch of noise, as three recorders heard it: each from another moment, at another level, with noise of
    // its own, and one at another rate.
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut noise = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 40) as f32 / (1u64 << 23) as f32 - 1.0
    };
    let rate = 16_000u32;
    let scene: Vec<f32> = (0..rate * 6).map(|_| noise()).collect();
    let mut heard =
        |from: f64, level: f32| scene[(from * f64::from(rate)) as usize..].iter().map(|sample| sample * level + noise() * 0.2).collect::<Vec<f32>>();
    let (a, b, c) = (heard(0.5, 0.8), heard(0.0, 0.3), heard(1.25, 0.6));
    // The third at half the rate: every second sample.
    let c_slow: Vec<f32> = c.iter().step_by(2).copied().collect();
    let (a, b, c) = (vec![a.clone(), a], vec![b], vec![c_slow]);
    let found = cutcraft_media::lined_up(&[(&a, rate), (&b, rate), (&c, rate / 2)]).unwrap();
    // The last to start is the third, 1.25 s into the scene: the others are that much less their own start into theirs.
    for (found, expected) in found.iter().zip([0.75, 1.25, 0.0]) {
        assert!((found - expected).abs() < 0.002, "{found} for {expected}");
    }
    // Sound that is not the same sound is not lined up with a guess.
    let other: Vec<f32> = (0..rate * 4).map(|_| noise()).collect();
    assert!(cutcraft_media::lined_up(&[(&a, rate), (&[other], rate)]).is_err());
    assert!(cutcraft_media::files_lined_up(&[std::path::Path::new("no-such-file.wav")]).is_err());
}
