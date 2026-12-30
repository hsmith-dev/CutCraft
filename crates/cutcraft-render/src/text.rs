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
    let pad = (size / 4.0).ceil();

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
    let mut rgba = Vec::with_capacity(w * h * 4);
    // The letters lie on a black plate that is `backing` solid: where a letter half covers a pixel, the colour
    // of the pixel is that much of the letter's.
    let backing = style.backing.clamp(0.0, 1.0) as f32;
    for value in cover {
        let letter = value.clamp(0.0, 1.0);
        let alpha = letter + backing * (1.0 - letter);
        let share = if alpha > 0.0 { letter / alpha } else { 1.0 };
        let [red, green, blue] = style.colour.map(|channel| (f32::from(channel) * share).round() as u8);
        rgba.extend_from_slice(&[red, green, blue, (alpha * 255.0).round() as u8]);
    }
    Some((Picture { width: w as u32, height: h as u32, rgba }, missing))
}
