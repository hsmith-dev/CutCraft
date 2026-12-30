//! The frames of the preview, kept once made.
//!
//! A frame is kept under its time and width for as long as the event and the sequence stay as they were when it
//! was made; any change to either forgets them all. While nothing is asked for, the frames after the one asked for
//! last are made ahead, so playing and stepping forwards find them ready.

use std::collections::{HashMap, VecDeque};

use cutcraft_doc::{Event, Sequence, Tick};
use cutcraft_render::{Frame, Renderer};

/// How many frames past the one asked for last are made ahead.
const AHEAD: i64 = 48;

pub struct Cache {
    /// What the kept frames are frames of.
    of: Option<(Event, Sequence)>,
    frames: HashMap<(Tick, u32), Frame>,
    /// The kept frames, oldest first.
    order: VecDeque<(Tick, u32)>,
    /// The bytes of picture kept, and the most that may be.
    bytes: usize,
    room: usize,
    renderer: Renderer,
    /// The frame asked for last.
    last: Option<(Tick, u32)>,
    /// How many frames have been made, not found.
    pub made: u64,
}

impl Cache {
    /// A cache that keeps up to `room` bytes of picture.
    pub fn new(room: usize) -> Cache {
        Cache { of: None, frames: HashMap::new(), order: VecDeque::new(), bytes: 0, room, renderer: Renderer::new(), last: None, made: 0 }
    }

    /// The frame `sequence` shows at `time`, no wider than `wide`: found if it was made before, made if not.
    pub fn frame(&mut self, event: &Event, sequence: &Sequence, time: Tick, wide: u32, proxies: bool) -> Frame {
        let same = self.of.as_ref().is_some_and(|(kept_event, kept)| kept == sequence && kept_event == event);
        if !same || self.renderer.proxies != proxies {
            self.renderer.proxies = proxies;
            self.of = Some((event.clone(), sequence.clone()));
            self.frames.clear();
            self.order.clear();
            self.bytes = 0;
        }
        let key = (sequence.format.rate.snap(time.max(Tick::ZERO)), wide);
        self.last = Some(key);
        self.get(key)
    }

    fn get(&mut self, key: (Tick, u32)) -> Frame {
        if let Some(frame) = self.frames.get(&key) {
            return frame.clone();
        }
        let Some((event, sequence)) = &self.of else { return Frame { width: 2, height: 2, rgba: vec![0; 16], notes: Vec::new() } };
        let frame = self.renderer.frame_within(event, sequence, key.0, key.1);
        self.made += 1;
        self.bytes += frame.rgba.len();
        self.frames.insert(key, frame.clone());
        self.order.push_back(key);
        // The oldest go to make room, but never the one just made.
        while self.bytes > self.room && self.order.len() > 1 {
            if let Some(old) = self.order.pop_front()
                && let Some(gone) = self.frames.remove(&old)
            {
                self.bytes -= gone.rgba.len();
            }
        }
        frame
    }

    /// Makes one frame that is likely to be asked for next: the first not yet kept after the one asked for last.
    /// `false` when there is none to make, so the caller can wait to be asked.
    pub fn ahead(&mut self) -> bool {
        let (Some((time, wide)), Some((_, sequence))) = (self.last, &self.of) else { return false };
        let (rate, end) = (sequence.format.rate, sequence.extent());
        // Frames made ahead must not push out the ones they are ahead of.
        let fits = self.frames.get(&(time, wide)).map_or(0, |frame| frame.rgba.len()).saturating_mul(AHEAD as usize + 2) <= self.room;
        let first = rate.frame_at(time);
        let next = (1..=AHEAD).map(|step| rate.tick_of(first + step)).find(|next| *next < end && !self.frames.contains_key(&(*next, wide)));
        match (fits, next) {
            (true, Some(next)) => {
                self.get((next, wide));
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use cutcraft_doc::{Content, Edit, Format, MediaLengths, Node};

    use super::*;

    fn words() -> (Event, Sequence) {
        let mut sequence = Sequence::new("Cut", Format { width: 64, height: 36, ..Format::default() });
        let node = Node::new("Words", Content::Title { text: "Hi".into() }, Tick::from_seconds_f64(2.0));
        sequence.apply(Edit::Append { node }, &MediaLengths::new()).unwrap();
        (Event::new("Event"), sequence)
    }

    #[test]
    fn a_frame_is_made_once_until_the_sequence_changes_and_the_next_ones_are_made_ahead() {
        let (event, mut sequence) = words();
        let mut cache = Cache::new(64 << 20);
        let at = Tick::from_seconds_f64(0.5);
        let first = cache.frame(&event, &sequence, at, 64, false);
        assert_eq!(cache.made, 1);
        assert!(cache.frame(&event, &sequence, at, 64, false).rgba == first.rgba && cache.made == 1, "found, not made again");
        cache.frame(&event, &sequence, at, 32, false);
        assert_eq!(cache.made, 2, "another width is another frame");

        // With nothing asked for, the frames that follow are made, and then are there when asked for.
        cache.frame(&event, &sequence, at, 64, false);
        let mut ahead = 0;
        while cache.ahead() {
            ahead += 1;
            assert!(ahead < 1000, "making ahead never ended");
        }
        // Everything from there to the end of the sequence, which is nearer than it reaches ahead.
        assert_eq!(ahead, 35, "the frames after the 13th of 48");
        let made = cache.made;
        let frame = sequence.format.rate.frame_duration();
        cache.frame(&event, &sequence, at + frame, 64, false);
        cache.frame(&event, &sequence, at + frame + frame, 64, false);
        assert_eq!(cache.made, made, "the next frames were ready");

        // A change to the sequence forgets them: the frame is made again, and shows the change.
        let id = sequence.spine[0].id;
        sequence.apply(Edit::SetOpacity { id, opacity: 0.25 }, &MediaLengths::new()).unwrap();
        let dim = cache.frame(&event, &sequence, at, 64, false);
        assert_eq!(cache.made, made + 1);
        let light = |frame: &Frame| frame.rgba.iter().map(|value| u64::from(*value)).sum::<u64>();
        assert!(light(&dim) < light(&first));
    }

    #[test]
    fn the_oldest_frames_go_when_there_is_no_more_room() {
        let (event, sequence) = words();
        // Room for three frames of 64 by 36.
        let mut cache = Cache::new(64 * 36 * 4 * 3);
        let frame = sequence.format.rate.frame_duration();
        for step in 0..5 {
            cache.frame(&event, &sequence, Tick(frame.0 * step), 64, false);
        }
        assert_eq!(cache.made, 5);
        cache.frame(&event, &sequence, Tick(frame.0 * 4), 64, false);
        assert_eq!(cache.made, 5, "the newest is kept");
        cache.frame(&event, &sequence, Tick::ZERO, 64, false);
        assert_eq!(cache.made, 6, "the oldest went");
        // With so little room nothing is made ahead: it would push out what was asked for.
        assert!(!cache.ahead());
    }
}
