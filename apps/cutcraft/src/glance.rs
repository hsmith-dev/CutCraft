//! What a node in the timeline shows of its media at a glance: a small picture of where it starts, and the shape
//! of its sound. Both are read from the media's file on a thread of their own, once, and kept.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, mpsc};

use cutcraft_doc::Tick;
use cutcraft_media::Movie;

/// How many loudness values are kept for each second of sound.
pub const PER_SECOND: usize = 50;
/// How tall a small picture is, in pixels.
const TALL: u32 = 48;

/// The loudest a file's sound gets in each stretch of it, 0 to 1, [`PER_SECOND`] to the second.
pub fn peaks(path: &Path) -> Result<Vec<f32>, String> {
    let sound = cutcraft_media::sound(path).map_err(|error| error.to_string())?;
    let stretch = (sound.sample_rate as usize / PER_SECOND).max(1);
    let longest = sound.channels.iter().map(Vec::len).max().unwrap_or(0);
    let loudest = |from: usize| {
        let all = sound.channels.iter().flat_map(|channel| channel.iter().skip(from).take(stretch));
        all.fold(0f32, |most, sample| most.max(sample.abs())).min(1.0)
    };
    Ok((0..longest.div_ceil(stretch)).map(|index| loudest(index * stretch)).collect())
}

/// The picture a file shows at `time`, made small: its width, its height and its pixels.
pub fn small_picture(path: &Path, time: Tick) -> Result<(usize, usize, Vec<u8>), String> {
    let mut movie = Movie::open(path).map_err(|error| error.to_string())?;
    let picture = movie.picture_at(time).map_err(|error| error.to_string())?;
    let (wide, tall) = (picture.width.max(1) as usize, picture.height.max(1) as usize);
    let height = (TALL as usize).min(tall);
    let width = (wide * height / tall).clamp(1, 512);
    let mut rgba = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            // The pixel at the middle of the part of the picture this small pixel stands for.
            let at = ((y * tall + tall / 2) / height).min(tall - 1) * wide + ((x * wide + wide / 2) / width).min(wide - 1);
            rgba.extend_from_slice(picture.rgba.get(at * 4..at * 4 + 4).unwrap_or(&[0, 0, 0, 255]));
        }
    }
    Ok((width, height, rgba))
}

enum Ask {
    Peaks(String),
    Picture(String, Tick),
}

enum Made {
    Peaks(String, Option<Arc<Vec<f32>>>),
    Picture(String, Tick, Option<(usize, usize, Vec<u8>)>),
}

/// Where reading is asked for, with the window to wake, and where what was read comes back.
type Worker = (mpsc::Sender<(Ask, egui::Context)>, mpsc::Receiver<Made>);

/// What has been read of the media so far. Asking for something not yet read starts reading it and gives `None`
/// until it has come; media that cannot be read gives `None` for good.
#[derive(Default)]
pub struct Glances {
    worker: Option<Worker>,
    peaks: HashMap<String, Option<Arc<Vec<f32>>>>,
    pictures: HashMap<(String, Tick), Option<egui::TextureHandle>>,
}

impl Glances {
    fn ask(&mut self, ask: Ask, context: &egui::Context) {
        let (asks, _) = self.worker.get_or_insert_with(|| {
            let (asks, asked) = mpsc::channel::<(Ask, egui::Context)>();
            let (made, news) = mpsc::channel();
            std::thread::spawn(move || {
                while let Ok((ask, context)) = asked.recv() {
                    let made_one = match ask {
                        Ask::Peaks(path) => {
                            let read = peaks(Path::new(&path)).ok().map(Arc::new);
                            Made::Peaks(path, read)
                        }
                        Ask::Picture(path, time) => {
                            let read = small_picture(Path::new(&path), time).ok();
                            Made::Picture(path, time, read)
                        }
                    };
                    if made.send(made_one).is_err() {
                        break;
                    }
                    context.request_repaint();
                }
            });
            (asks, news)
        });
        let _ = asks.send((ask, context.clone()));
    }

    /// How many sound shapes and small pictures have come.
    #[cfg(test)]
    pub fn ready(&self) -> (usize, usize) {
        (self.peaks.values().flatten().count(), self.pictures.values().flatten().count())
    }

    /// Takes in what has been read since the last call.
    pub fn take(&mut self, context: &egui::Context) {
        let Some((_, news)) = &self.worker else { return };
        for made in news.try_iter().collect::<Vec<_>>() {
            match made {
                Made::Peaks(path, read) => {
                    self.peaks.insert(path, read);
                }
                Made::Picture(path, time, read) => {
                    let texture = read.map(|(width, height, rgba)| {
                        let image = egui::ColorImage::from_rgba_unmultiplied([width, height], &rgba);
                        context.load_texture(format!("glance {path} {}", time.0), image, egui::TextureOptions::LINEAR)
                    });
                    self.pictures.insert((path, time), texture);
                }
            }
        }
    }

    /// The shape of the sound of the file at `path`, once it has been read.
    pub fn peaks(&mut self, path: &str, context: &egui::Context) -> Option<Arc<Vec<f32>>> {
        if !self.peaks.contains_key(path) {
            self.peaks.insert(path.to_string(), None);
            self.ask(Ask::Peaks(path.to_string()), context);
        }
        self.peaks.get(path).cloned().flatten()
    }

    /// The small picture of the file at `path` at `time`, to the second, once it has been read.
    pub fn picture(&mut self, path: &str, time: Tick, context: &egui::Context) -> Option<egui::TextureHandle> {
        let time = Tick::from_seconds_f64(time.seconds().max(0.0).floor());
        let key = (path.to_string(), time);
        if !self.pictures.contains_key(&key) {
            self.pictures.insert(key.clone(), None);
            self.ask(Ask::Picture(key.0.clone(), time), context);
        }
        self.pictures.get(&key).cloned().flatten()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::made;

    #[test]
    fn the_shape_of_a_steady_tone_is_level_and_as_long_as_the_tone() {
        let shape = peaks(&made::tone()).unwrap();
        let seconds = cutcraft_media::probe(&made::tone()).unwrap().duration.seconds();
        assert!((shape.len() as f64 - seconds * PER_SECOND as f64).abs() <= 1.0, "{} values for {seconds} s", shape.len());
        let (low, high) = shape.iter().fold((1f32, 0f32), |(low, high), value| (low.min(*value), high.max(*value)));
        assert!(low > 0.0 && high <= 1.0 && high - low < 0.05, "{low} to {high}");
        assert!(peaks(Path::new("no-such-file.wav")).is_err());
    }

    #[test]
    fn a_small_picture_is_of_the_moment_asked_for_and_comes_when_read() {
        // The movie's letters are on the left for its first second and on the right after it.
        let sides = |time: f64| {
            let (width, height, rgba) = small_picture(&made::movie(), Tick::from_seconds_f64(time)).unwrap();
            assert!(height <= TALL as usize && width > height && rgba.len() == width * height * 4);
            let light = |from: usize, to: usize| {
                let row = |y: usize| (from..to).map(move |x| (y * width + x) * 4);
                (0..height).flat_map(row).map(|at| u64::from(rgba[at])).sum::<u64>()
            };
            (light(0, width / 2), light(width / 2, width))
        };
        let (early, late) = (sides(0.5), sides(1.5));
        assert!(early.0 > early.1 && late.1 > late.0, "{early:?} then {late:?}");

        // Asked for through the window's thread, it is not there at once, and then it is.
        let context = egui::Context::default();
        let mut glances = Glances::default();
        let path = made::movie().display().to_string();
        let waited = std::time::Instant::now();
        while glances.picture(&path, Tick::ZERO, &context).is_none() || glances.peaks(&path, &context).is_none() {
            assert!(waited.elapsed() < std::time::Duration::from_secs(60), "it never came");
            glances.take(&context);
            std::thread::yield_now();
        }
        // A file that cannot be read is asked for once and never comes.
        assert!(glances.peaks("no-such-file.wav", &context).is_none());
    }
}
