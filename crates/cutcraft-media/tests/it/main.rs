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
