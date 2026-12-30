//! Reading a movie file. The file is one the caller makes: set `CUTCRAFT_TEST_MOVIE` to a short
//! MP4 or QuickTime file whose picture changes over time. Without it, the trials that need a file do nothing.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use craft_time::Tick;
use cutcraft_media::{MediaError, Movie, probe};

fn movie() -> Option<PathBuf> {
    std::env::var_os("CUTCRAFT_TEST_MOVIE").map(PathBuf::from)
}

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
    let Some(path) = movie() else { return };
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
