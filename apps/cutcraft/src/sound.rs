//! The sequence's sound out of the machine's speakers while it plays.
//!
//! A [`Speaker`] plays one sequence from one time. Another thread mixes the sound ahead of where
//! the speakers are and queues it; the speakers take from the queue. What has been heard so far is
//! the clock the playhead follows, so the picture keeps to the sound and waits while the first of it
//! is read.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cutcraft_doc::{Event, Sequence, Tick};
use cutcraft_render::Renderer;

/// How many frames are mixed at a time.
const BLOCK: usize = 2048;

#[derive(Default)]
struct Shared {
    /// Sound waiting to be heard: left then right, at the speakers' rate.
    queue: Mutex<VecDeque<f32>>,
    /// Frames the speakers have taken from the queue.
    heard: AtomicU64,
    /// The loudest sample, left and right, in what the speakers took last: the bits of an `f32`, full scale at 1.
    peak: [AtomicU32; 2],
    /// Everything up to the end of the sequence has been queued.
    ended: AtomicBool,
    stop: AtomicBool,
    /// What should be heard and is not.
    notes: Mutex<Vec<String>>,
}

pub struct Speaker {
    // Dropping the stream stops the sound.
    _stream: cpal::Stream,
    shared: Arc<Shared>,
    /// The sequence this plays, as it was: a change to it needs a new speaker.
    pub of: Sequence,
    from: Tick,
    /// Frames a second at the speakers.
    rate: u32,
}

impl Speaker {
    /// Starts playing `sequence` from `from`. An error says why there is no sound.
    pub fn play(event: &Event, sequence: &Sequence, from: Tick) -> Result<Speaker, String> {
        let device = cpal::default_host().default_output_device().ok_or("this machine has nowhere to play sound")?;
        let supported = device.default_output_config().map_err(|error| error.to_string())?;
        if supported.sample_format() != cpal::SampleFormat::F32 {
            return Err(format!("CutCraft does not play to {} speakers yet", supported.sample_format()));
        }
        let config = supported.config();
        let (rate, channels) = (config.sample_rate.max(1), usize::from(config.channels.max(1)));
        let shared = Arc::new(Shared::default());

        let taking = Arc::clone(&shared);
        let stream = device
            .build_output_stream(config, move |out: &mut [f32], _: &cpal::OutputCallbackInfo| take(&taking, out, channels), |_| {}, None)
            .map_err(|error| error.to_string())?;

        let feeding = Arc::clone(&shared);
        let (event, mixed) = (event.clone(), sequence.clone());
        std::thread::spawn(move || feed(&feeding, &event, &mixed, from, rate));
        stream.play().map_err(|error| error.to_string())?;
        Ok(Speaker { _stream: stream, shared, of: sequence.clone(), from, rate })
    }

    /// The time in the sequence that is being heard now.
    pub fn time(&self) -> Tick {
        self.from + Tick::from_seconds_f64(self.shared.heard.load(Ordering::Relaxed) as f64 / f64::from(self.rate))
    }

    /// How loud what is being heard now is, left and right: the loudest sample, full scale at 1.
    pub fn levels(&self) -> (f32, f32) {
        let [left, right] = &self.shared.peak;
        (f32::from_bits(left.load(Ordering::Relaxed)), f32::from_bits(right.load(Ordering::Relaxed)))
    }

    /// Whether the sequence has been heard to its end.
    pub fn finished(&self) -> bool {
        self.shared.ended.load(Ordering::Relaxed) && self.shared.queue.lock().unwrap_or_else(PoisonError::into_inner).len() < 2
    }

    /// What should be heard and is not, and why.
    pub fn notes(&self) -> Vec<String> {
        self.shared.notes.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

/// Fills what the speakers ask for from the queue, `channels` samples to a frame, with silence where the queue has
/// run out, and keeps count of the frames heard and how loud they were.
fn take(shared: &Shared, out: &mut [f32], channels: usize) {
    let mut queue = shared.queue.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut heard, mut peak) = (0, (0.0f32, 0.0f32));
    for frame in out.chunks_mut(channels.max(1)) {
        frame.fill(0.0);
        if queue.len() < 2 {
            continue;
        }
        let (left, right) = (queue.pop_front().unwrap_or(0.0), queue.pop_front().unwrap_or(0.0));
        match frame {
            [only] => *only = (left + right) / 2.0,
            [first, second, ..] => (*first, *second) = (left, right),
            [] => {}
        }
        peak = (peak.0.max(left.abs()), peak.1.max(right.abs()));
        heard += 1;
    }
    shared.heard.fetch_add(heard, Ordering::Relaxed);
    shared.peak[0].store(peak.0.to_bits(), Ordering::Relaxed);
    shared.peak[1].store(peak.1.to_bits(), Ordering::Relaxed);
}

/// Mixes `sequence` from `from` to its end, keeping about half a second queued ahead of the speakers.
fn feed(shared: &Shared, event: &Event, sequence: &Sequence, from: Tick, rate: u32) {
    let mut renderer = Renderer::new();
    let own = sequence.format.sample_rate.max(1);
    let end = (sequence.extent().seconds() * f64::from(own)).ceil() as u64;
    let mut at = (from.seconds().max(0.0) * f64::from(own)).round() as u64;
    // Where the next frame for the speakers falls among the mixed ones, counted from the last frame of the block before.
    let (mut place, step) = (1.0f64, f64::from(own) / f64::from(rate));
    let mut before = (0.0f32, 0.0f32);
    while at < end && !shared.stop.load(Ordering::Relaxed) {
        if shared.queue.lock().unwrap_or_else(PoisonError::into_inner).len() > rate as usize {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        let frames = BLOCK.min((end - at) as usize);
        let mix = renderer.mix(event, sequence, at, frames);
        at += frames as u64;
        if !mix.notes.is_empty() {
            let mut notes = shared.notes.lock().unwrap_or_else(PoisonError::into_inner);
            for note in mix.notes {
                if !notes.contains(&note) {
                    notes.push(note);
                }
            }
        }
        let read = |index: usize| if index == 0 { before } else { (mix.left[index - 1], mix.right[index - 1]) };
        let mut out = Vec::with_capacity((frames as f64 / step) as usize * 2 + 4);
        while place < frames as f64 {
            let index = place.floor() as usize;
            let part = (place - place.floor()) as f32;
            let (a, b) = (read(index), read(index + 1));
            out.extend_from_slice(&[(a.0 + (b.0 - a.0) * part).clamp(-1.0, 1.0), (a.1 + (b.1 - a.1) * part).clamp(-1.0, 1.0)]);
            place += step;
        }
        place -= frames as f64;
        before = read(frames);
        shared.queue.lock().unwrap_or_else(PoisonError::into_inner).extend(out);
    }
    shared.ended.store(true, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use cutcraft_doc::{Content, Edit, Format, FrameRate, MediaLengths, Node};

    use super::*;

    /// What the speakers take is what was queued, counted, with its loudest sample kept for the meters; and
    /// silence, not counted, once the queue is empty.
    #[test]
    fn the_speakers_take_the_queue_and_say_how_loud_it_was() {
        let shared = Shared::default();
        shared.queue.lock().unwrap().extend([0.25, -0.5, 0.125, 0.25]);
        let mut out = [1.0f32; 8];
        take(&shared, &mut out, 2);
        assert_eq!(out, [0.25, -0.5, 0.125, 0.25, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(shared.heard.load(Ordering::Relaxed), 2);
        let peak = shared.peak.each_ref().map(|side| f32::from_bits(side.load(Ordering::Relaxed)));
        assert_eq!(peak, [0.25, 0.5]);
        // With nothing left there is nothing on the meters.
        take(&shared, &mut out, 2);
        assert_eq!(shared.heard.load(Ordering::Relaxed), 2);
        assert_eq!(shared.peak.each_ref().map(|side| side.load(Ordering::Relaxed)), [0, 0]);
    }

    /// The playhead follows the count of frames heard, so the feeder must queue as many frames as the speakers
    /// play in the sequence's length, whatever their rate.
    #[test]
    fn the_queue_holds_the_length_of_the_sequence_at_the_speakers_rate() {
        let mut sequence = Sequence::new("Cut", Format { width: 320, height: 180, rate: FrameRate::FPS_24, sample_rate: 48_000 });
        let node = Node::new("Words", Content::Title { text: "Hello".into() }, Tick::from_seconds_f64(2.0));
        sequence.apply(Edit::Append { node }, &MediaLengths::new()).unwrap();
        for rate in [44_100u32, 48_000, 96_000] {
            let shared = Arc::new(Shared::default());
            let (feeding, event, mixed) = (Arc::clone(&shared), Event::new("Event"), sequence.clone());
            let feeder = std::thread::spawn(move || feed(&feeding, &event, &mixed, Tick::from_seconds_f64(0.5), rate));
            let mut frames = 0;
            while !feeder.is_finished() {
                frames += shared.queue.lock().unwrap().drain(..).count() / 2;
                std::thread::yield_now();
            }
            frames += shared.queue.lock().unwrap().drain(..).count() / 2;
            assert!(shared.ended.load(Ordering::Relaxed));
            let wanted = rate as usize * 3 / 2;
            assert!(frames.abs_diff(wanted) <= 2, "{frames} frames at {rate}, for {wanted}");
        }
    }

    /// With `CUTCRAFT_TEST_SPEAKER` set, on a machine that has speakers: a silent sequence is heard to its end, and
    /// the time heard moves forward meanwhile. Without it this does nothing.
    #[test]
    fn a_speaker_plays_to_the_end_of_the_sequence() {
        if std::env::var_os("CUTCRAFT_TEST_SPEAKER").is_none() {
            return;
        }
        let mut sequence = Sequence::new("Cut", Format { width: 320, height: 180, rate: FrameRate::FPS_24, sample_rate: 48_000 });
        let node = Node::new("Words", Content::Title { text: "Hello".into() }, Tick::from_seconds_f64(0.5));
        sequence.apply(Edit::Append { node }, &MediaLengths::new()).unwrap();
        let speaker = Speaker::play(&Event::new("Event"), &sequence, Tick::ZERO).unwrap();
        let started = std::time::Instant::now();
        let mut times = vec![speaker.time()];
        while !speaker.finished() && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
            times.push(speaker.time());
        }
        assert!(speaker.finished(), "still playing after {:?}", started.elapsed());
        assert!(times.is_sorted() && times.last() > times.first());
        assert!((speaker.time() - sequence.extent()).seconds().abs() < 0.05, "heard to {:?}", speaker.time().seconds());
        assert!(speaker.notes().is_empty());
    }
}
