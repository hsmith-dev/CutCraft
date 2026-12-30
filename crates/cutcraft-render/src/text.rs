//! Text as a picture: letters of one colour whose alpha is how much of each pixel a letter covers, over a dark
//! plate if the style asks for one.
//!
//! Letters are set one after another from left to right with the font's own advances, each line
//! centred. There is no shaping yet, so scripts that join or reorder letters do not set correctly,
//! and a character the font lacks is left out and counted.

use cutcraft_doc::{Align, TitleStyle};
use cutcraft_media::Picture;
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, MetadataProvider};

/// How many levels each pixel row is sampled at.
const LEVELS: usize = 5;

/// The largest picture of text, in pixels a side.
const MAX_SIDE: f32 = 8192.0;

/// An outline as straight edges, in pixels with y down.
struct Edges {
    edges: Vec<[(f32, f32); 2]>,
    start: (f32, f32),
    at: (f32, f32),
    /// Where the glyph's origin is in the picture.
    origin: (f32, f32),
}

impl Edges {
    fn point(&self, x: f32, y: f32) -> (f32, f32) {
        (self.origin.0 + x, self.origin.1 - y)
    }

    fn line(&mut self, to: (f32, f32)) {
        self.edges.push([self.at, to]);
        self.at = to;
    }
}

impl OutlinePen for Edges {
    fn move_to(&mut self, x: f32, y: f32) {
        self.close();
        self.start = self.point(x, y);
        self.at = self.start;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let to = self.point(x, y);
        self.line(to);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (from, control, to) = (self.at, self.point(cx, cy), self.point(x, y));
        for step in 1..=8 {
            let t = step as f32 / 8.0;
            let u = 1.0 - t;
            self.line((u * u * from.0 + 2.0 * u * t * control.0 + t * t * to.0, u * u * from.1 + 2.0 * u * t * control.1 + t * t * to.1));
        }
    }

    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        let (from, a, b, to) = (self.at, self.point(ax, ay), self.point(bx, by), self.point(x, y));
        for step in 1..=12 {
            let t = step as f32 / 12.0;
            let u = 1.0 - t;
            let part = |p0: f32, p1: f32, p2: f32, p3: f32| u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3;
            self.line((part(from.0, a.0, b.0, to.0), part(from.1, a.1, b.1, to.1)));
        }
    }

    fn close(&mut self) {
        if self.at != self.start {
            self.line(self.start);
        }
    }
}

/// `text` set in lines `size` pixels tall, and how many of its characters the font has no letter for.
/// `None` when there is nothing to draw.
pub fn picture(text: &str, size: f32, style: TitleStyle) -> Option<(Picture, usize)> {
    let font = FontRef::new(epaint_default_fonts::UBUNTU_LIGHT).ok()?;
    let size = size.clamp(4.0, 2000.0);
    let scale = Size::new(size);
    let metrics = font.metrics(scale, LocationRef::default());
    let advances = font.glyph_metrics(scale, LocationRef::default());
    let (charmap, outlines) = (font.charmap(), font.outline_glyphs());
    let line_height = (metrics.ascent - metrics.descent + metrics.leading).max(size);
    // Room around the letters, and more for a line around them and a shadow beside them.
    let around = (style.outline.clamp(0.0, 1.0) as f32 * size / 10.0).round();
    let (cast, soft) = if style.shadow > 0.0 { ((size / 14.0).ceil(), (size / 20.0).ceil()) } else { (0.0, 0.0) };
    let pad = (size / 4.0).ceil() + around + cast + 2.0 * soft;

    let mut missing = 0;
    let mut lines = Vec::new();
    for line in text.lines() {
        let mut glyphs = Vec::new();
        let mut width = 0.0f32;
        for character in line.chars() {
            match charmap.map(character) {
                Some(glyph) => {
                    glyphs.push((glyph, width));
                    width += advances.advance_width(glyph).unwrap_or(0.0);
                }
                None => missing += 1,
            }
        }
        lines.push((glyphs, width));
    }
    let widest = lines.iter().map(|(_, width)| *width).fold(0.0f32, f32::max);
    if widest <= 0.0 {
        return None;
    }
    let width = (widest + 2.0 * pad).ceil().min(MAX_SIDE);
    let height = (line_height * lines.len() as f32 + 2.0 * pad).ceil().min(MAX_SIDE);
    let (w, h) = (width as usize, height as usize);

    let mut edges = Edges { edges: Vec::new(), start: (0.0, 0.0), at: (0.0, 0.0), origin: (0.0, 0.0) };
    for (row, (glyphs, line_width)) in lines.iter().enumerate() {
        let left = match style.align {
            Align::Left => pad,
            Align::Centre => (width - line_width) / 2.0,
            Align::Right => width - pad - line_width,
        };
        let baseline = pad + metrics.ascent + line_height * row as f32;
        for (glyph, x) in glyphs {
            let Some(outline) = outlines.get(*glyph) else { continue };
            edges.origin = (left + x, baseline);
            edges.start = edges.origin;
            edges.at = edges.origin;
            if outline.draw(DrawSettings::unhinted(scale, LocationRef::default()), &mut edges).is_ok() {
                edges.close();
            }
        }
    }

    // Each pixel row is cut at several levels. At a level, the edges crossing it, in order, say where
    // the inside of a letter starts and ends: inside is wherever the edges passed so far do not cancel.
    let mut cover = vec![0.0f32; w * h];
    let mut crossings: Vec<(f32, i32)> = Vec::new();
    for y in 0..h {
        for level in 0..LEVELS {
            let at = y as f32 + (level as f32 + 0.5) / LEVELS as f32;
            crossings.clear();
            for [a, b] in &edges.edges {
                if (a.1 <= at) != (b.1 <= at) {
                    crossings.push((a.0 + (at - a.1) * (b.0 - a.0) / (b.1 - a.1), if b.1 > a.1 { 1 } else { -1 }));
                }
            }
            crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut winding = 0;
            for pair in crossings.windows(2) {
                winding += pair[0].1;
                if winding == 0 {
                    continue;
                }
                let (from, to) = (pair[0].0.clamp(0.0, width), pair[1].0.clamp(0.0, width));
                for x in from.floor() as usize..(to.ceil() as usize).min(w) {
                    let part = (to.min(x as f32 + 1.0) - from.max(x as f32)).max(0.0);
                    cover[y * w + x] += part / LEVELS as f32;
                }
            }
        }
    }
    // The line around the letters is the letters spread out: softened, and then made solid wherever any of them reached.
    let line = (around > 0.0).then(|| {
        let mut spread = cover.clone();
        for _ in 0..2 {
            soften(&mut spread, w, h, (around / 1.5).ceil() as usize);
        }
        spread.iter().map(|value| ((value - 0.02) * 12.0).clamp(0.0, 1.0)).collect::<Vec<f32>>()
    });
    // The shadow is the letters softened, moved down and to the right.
    let shadow = (style.shadow > 0.0).then(|| {
        let mut soft_cover = cover.clone();
        for _ in 0..2 {
            soften(&mut soft_cover, w, h, soft as usize);
        }
        (soft_cover, cast as usize, style.shadow.clamp(0.0, 1.0) as f32)
    });
    let mut rgba = Vec::with_capacity(w * h * 4);
    // The letters lie over what is dark behind them: their line, their shadow and a plate that is `backing` solid.
    // Where a letter half covers a pixel over nothing, the colour of the pixel is that much of the letter's.
    let backing = style.backing.clamp(0.0, 1.0) as f32;
    for (index, value) in cover.iter().enumerate() {
        let letter = value.clamp(0.0, 1.0);
        let lined = line.as_ref().map_or(0.0, |line| line[index]);
        let shaded = shadow.as_ref().map_or(0.0, |(soft_cover, cast, dark)| {
            let (x, y) = (index % w, index / w);
            if x >= *cast && y >= *cast { soft_cover[(y - cast) * w + x - cast].clamp(0.0, 1.0) * dark } else { 0.0 }
        });
        let alpha = 1.0 - (1.0 - letter) * (1.0 - lined) * (1.0 - shaded) * (1.0 - backing);
        let share = if alpha > 0.0 { letter / alpha } else { 1.0 };
        let [red, green, blue] = style.colour.map(|channel| (f32::from(channel) * share).round() as u8);
        rgba.extend_from_slice(&[red, green, blue, (alpha * 255.0).round() as u8]);
    }
    Some((Picture { width: w as u32, height: h as u32, rgba }, missing))
}

/// Makes each value the mean of those within `reach` of it, along the rows and then along the columns.
fn soften(values: &mut [f32], wide: usize, tall: usize, reach: usize) {
    if reach == 0 || wide == 0 || tall == 0 {
        return;
    }
    let mut line = vec![0f32; wide.max(tall)];
    for (count, step, lines) in [(wide, 1, tall), (tall, wide, wide)] {
        for index in 0..lines {
            let start = if step == 1 { index * wide } else { index };
            for at in 0..count {
                line[at] = values[start + at * step];
            }
            // A running sum of the values within reach; past an edge there is nothing.
            let read = |at: isize| if at < 0 || at >= count as isize { 0.0 } else { line[at as usize] };
            let mut sum: f32 = (0..=reach as isize).map(read).sum();
            for at in 0..count {
                values[start + at * step] = sum / (2 * reach + 1) as f32;
                sum += read(at as isize + reach as isize + 1) - read(at as isize - reach as isize);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// How much of a picture is covered, and how much of the letters' colour is in it.
    fn sums(picture: &Picture) -> (u64, f64) {
        let pixels = picture.rgba.as_chunks::<4>().0;
        let covered = pixels.iter().map(|pixel| u64::from(pixel[3])).sum();
        (covered, pixels.iter().map(|pixel| u64::from(pixel[0]) * u64::from(pixel[3])).sum::<u64>() as f64)
    }

    #[test]
    fn an_outline_and_a_shadow_cover_more_around_the_letters_and_leave_the_letters_as_light() {
        let of = |style: TitleStyle| picture("HI", 60.0, style).unwrap().0;
        let plain = of(TitleStyle::default());
        let (covered, colour) = sums(&plain);
        let thin = of(TitleStyle { outline: 0.4, ..TitleStyle::default() });
        let thick = of(TitleStyle { outline: 1.0, ..TitleStyle::default() });
        assert!(sums(&thick).0 > sums(&thin).0 && sums(&thin).0 > covered, "a thicker line covers more");
        let faint = of(TitleStyle { shadow: 0.3, ..TitleStyle::default() });
        let dark = of(TitleStyle { shadow: 1.0, ..TitleStyle::default() });
        assert!(sums(&dark).0 > sums(&faint).0 && sums(&faint).0 > covered, "a darker shadow covers more");
        for dressed in [&thin, &thick, &faint, &dark] {
            assert!(dressed.width > plain.width && dressed.height > plain.height, "there is room for it");
            // What is added is dark: the letters' own light stays.
            assert!((sums(dressed).1 - colour).abs() < colour * 0.03, "{} of {colour}", sums(dressed).1);
            // And nothing reaches the edge of the picture, where it would be cut off.
            let (w, h) = (dressed.width as usize, dressed.height as usize);
            let edge = (0..w).flat_map(|x| [x, (h - 1) * w + x]).chain((0..h).flat_map(|y| [y * w, y * w + w - 1]));
            assert!(edge.map(|at| dressed.rgba[at * 4 + 3]).all(|alpha| alpha == 0));
        }
        // The shadow falls below and to the right: more is covered in that corner than in the one opposite.
        let (w, h) = (dark.width as usize, dark.height as usize);
        let corner = |right_low: bool| {
            let inside = |x: usize, y: usize| if right_low { x >= w / 2 && y >= h / 2 } else { x < w / 2 && y < h / 2 };
            (0..w * h)
                .filter(|at| inside(at % w, at / w))
                .map(|at| u64::from(dark.rgba[at * 4 + 3]) - u64::from(dark.rgba[at * 4 + 3]).min(u64::from(dark.rgba[at * 4])))
                .sum::<u64>()
        };
        assert!(corner(true) > corner(false), "{} and {}", corner(true), corner(false));
        assert!(
            !TitleStyle { outline: 1.5, ..TitleStyle::default() }.is_valid() && !TitleStyle { shadow: f64::NAN, ..TitleStyle::default() }.is_valid()
        );
    }
}
