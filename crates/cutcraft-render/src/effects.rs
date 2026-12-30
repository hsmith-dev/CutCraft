//! What a node's effects do to its picture before it is laid in the frame.

use std::borrow::Cow;

use cutcraft_doc::Effect;
use cutcraft_media::Picture;

/// `picture` with `effects` done to it in order, or `picture` itself when there are none.
pub fn apply<'a>(picture: &'a Picture, effects: &[Effect]) -> Cow<'a, Picture> {
    let mut out = Cow::Borrowed(picture);
    for effect in effects {
        let (wide, tall) = (out.width as usize, out.height as usize);
        if wide == 0 || tall == 0 || out.rgba.len() < wide * tall * 4 {
            break;
        }
        let rgba = &mut out.to_mut().rgba;
        match *effect {
            Effect::Blur { amount } => blur(rgba, wide, tall, amount),
            Effect::Mirror => {
                for row in rgba.chunks_exact_mut(wide * 4) {
                    for x in 0..wide / 2 {
                        for channel in 0..4 {
                            row.swap(x * 4 + channel, (wide - 1 - x) * 4 + channel);
                        }
                    }
                }
            }
            Effect::Flip => {
                for y in 0..tall / 2 {
                    let (top, rest) = rgba.split_at_mut((tall - 1 - y) * wide * 4);
                    top[y * wide * 4..(y + 1) * wide * 4].swap_with_slice(&mut rest[..wide * 4]);
                }
            }
            Effect::Invert => {
                for pixel in rgba.as_chunks_mut::<4>().0 {
                    for value in &mut pixel[..3] {
                        *value = 255 - *value;
                    }
                }
            }
            Effect::Key { colour, reach, soft } => {
                // The colour of a pixel apart from how light it is, as television carries it (BT.601).
                let hue = |pixel: &[u8]| {
                    let [red, green, blue] = [f64::from(pixel[0]), f64::from(pixel[1]), f64::from(pixel[2])];
                    (-0.168_736 * red - 0.331_264 * green + 0.5 * blue, 0.5 * red - 0.418_688 * green - 0.081_312 * blue)
                };
                let key = hue(&colour);
                // The furthest two colours can be apart.
                const FURTHEST: f64 = 255.0;
                for pixel in rgba.as_chunks_mut::<4>().0 {
                    let own = hue(pixel.as_slice());
                    let apart = (own.0 - key.0).hypot(own.1 - key.1) / FURTHEST * 2.0;
                    let stays = if soft > 0.0 { ((apart - reach) / soft).clamp(0.0, 1.0) } else { f64::from(u8::from(apart > reach)) };
                    pixel[3] = (f64::from(pixel[3]) * stays).round() as u8;
                }
            }
            Effect::Mask { square, x, y, width, height, feather, outside } => {
                let (cx, cy) = ((0.5 + x) * wide as f64, (0.5 + y) * tall as f64);
                let (half_wide, half_tall) = ((width * wide as f64 / 2.0).max(0.5), (height * tall as f64 / 2.0).max(0.5));
                for (index, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let (dx, dy) = (((index % wide) as f64 + 0.5 - cx).abs() / half_wide, ((index / wide) as f64 + 0.5 - cy).abs() / half_tall);
                    // 0 at the shape's middle, 1 at its edge.
                    let out = if square { dx.max(dy) } else { dx.hypot(dy) };
                    // The edge goes softly over `feather` of the shape, or over about a pixel.
                    let over = feather.max(1.0 / half_wide.min(half_tall));
                    let inside = ((1.0 - out) / over + 0.5).clamp(0.0, 1.0);
                    let stays = if outside { 1.0 - inside } else { inside };
                    pixel[3] = (f64::from(pixel[3]) * stays).round() as u8;
                }
            }
            Effect::Vignette { amount } => {
                // Darker the further from the middle, reaching `amount` darker at the corners.
                let (cx, cy) = ((wide as f64 - 1.0) / 2.0, (tall as f64 - 1.0) / 2.0);
                let corner = (cx * cx + cy * cy).max(1.0);
                for (index, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let (dx, dy) = ((index % wide) as f64 - cx, (index / wide) as f64 - cy);
                    let far = (dx * dx + dy * dy) / corner;
                    let keep = 1.0 - amount.clamp(0.0, 1.0) * far * far;
                    for value in &mut pixel[..3] {
                        *value = (f64::from(*value) * keep) as u8;
                    }
                }
            }
        }
    }
    out
}

/// Softens a picture: each pixel becomes the mean of those around it, three times over, which is close to the
/// soft falling-away of a lens out of focus. `amount` 1 reaches a twentieth of the picture's height each way.
fn blur(rgba: &mut [u8], wide: usize, tall: usize, amount: f64) {
    let reach = ((amount.clamp(0.0, 1.0) * tall as f64 / 20.0 / 3.0).round() as usize).min(wide.max(tall));
    if reach == 0 {
        return;
    }
    // Colour is weighed by how much of it there is, so nothing bleeds out of what is see-through.
    let mut values: Vec<f32> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|pixel| {
            let alpha = f32::from(pixel[3]) / 255.0;
            [f32::from(pixel[0]) * alpha, f32::from(pixel[1]) * alpha, f32::from(pixel[2]) * alpha, f32::from(pixel[3])]
        })
        .collect();
    let mut line = vec![0f32; wide.max(tall) * 4];
    for _ in 0..3 {
        for (count, step, lines) in [(wide, 4, tall), (tall, wide * 4, wide)] {
            for index in 0..lines {
                // Along a row, then along a column.
                let start = if step == 4 { index * wide * 4 } else { index * 4 };
                for at in 0..count {
                    line[at * 4..at * 4 + 4].copy_from_slice(&values[start + at * step..start + at * step + 4]);
                }
                for channel in 0..4 {
                    // A running sum of the pixels within reach; past an edge, the edge's pixel stands in.
                    let read = |at: isize| line[at.clamp(0, count as isize - 1) as usize * 4 + channel];
                    let mut sum: f32 = (-(reach as isize)..=reach as isize).map(read).sum();
                    for at in 0..count {
                        values[start + at * step + channel] = sum / (2 * reach + 1) as f32;
                        sum += read(at as isize + reach as isize + 1) - read(at as isize - reach as isize);
                    }
                }
            }
        }
    }
    for (pixel, value) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(values.as_chunks::<4>().0) {
        let alpha = (value[3] / 255.0).max(1.0 / 255.0);
        for channel in 0..3 {
            pixel[channel] = (value[channel] / alpha).clamp(0.0, 255.0) as u8;
        }
        pixel[3] = value[3].clamp(0.0, 255.0) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture whose left half is green, as a wall behind someone, and whose right half is skin.
    fn wall() -> Picture {
        let (wide, tall) = (40u32, 20u32);
        let pixel = |x: u32| if x < wide / 2 { [20, 210, 40, 255] } else { [220, 170, 140, 255] };
        Picture { width: wide, height: tall, rgba: (0..wide * tall).flat_map(|index| pixel(index % wide)).collect() }
    }

    fn alpha(picture: &Picture, x: u32, y: u32) -> u8 {
        picture.rgba[((y * picture.width + x) * 4 + 3) as usize]
    }

    #[test]
    fn a_colour_key_takes_the_wall_away_and_leaves_what_stands_before_it() {
        let wall = wall();
        let keyed = apply(&wall, &[Effect::Key { colour: [0, 200, 0], reach: 0.3, soft: 0.1 }]);
        assert_eq!((alpha(&keyed, 5, 10), alpha(&keyed, 30, 10)), (0, 255));
        // A darker green of the same colour goes too: how light it is does not count.
        let mut dim = wall.clone();
        dim.rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| *pixel = [pixel[0] / 2, pixel[1] / 2, pixel[2] / 2, 255]);
        let reached = |reach: f64| alpha(&apply(&dim, &[Effect::Key { colour: [0, 200, 0], reach, soft: 0.0 }]), 5, 10);
        assert_eq!((reached(0.05), reached(0.6)), (255, 0), "within reach or not");
        // With reach for everything, nothing is left; with none and no softness, a colour that is not the key's stays.
        let all = apply(&wall, &[Effect::Key { colour: [0, 200, 0], reach: 1.0, soft: 0.0 }]);
        assert!(all.rgba.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 0));
        // A soft edge lets some of a colour just out of reach through.
        let soft = alpha(&apply(&wall, &[Effect::Key { colour: [0, 200, 0], reach: 0.3, soft: 1.0 }]), 30, 10);
        assert!(soft > 0 && soft < 255, "{soft}");
    }

    #[test]
    fn a_mask_keeps_what_is_inside_its_shape_or_what_is_outside() {
        let wall = wall();
        let mask = |square: bool, feather: f64, outside: bool| Effect::Mask { square, x: 0.0, y: 0.0, width: 0.5, height: 0.5, feather, outside };
        let oval = apply(&wall, &[mask(false, 0.0, false)]);
        let square = apply(&wall, &[mask(true, 0.0, false)]);
        // The middle stays, the picture's corner goes, and the shape's own corner is in the rectangle but not the oval.
        assert_eq!((alpha(&oval, 20, 10), alpha(&oval, 0, 0), alpha(&oval, 11, 6)), (255, 0, 0));
        assert_eq!((alpha(&square, 20, 10), alpha(&square, 0, 0), alpha(&square, 11, 6)), (255, 0, 255));
        let outside = apply(&wall, &[mask(false, 0.0, true)]);
        assert_eq!((alpha(&outside, 20, 10), alpha(&outside, 0, 0)), (0, 255));
        // Feathered, the edge is part there, and the middle still whole.
        let soft = apply(&wall, &[mask(true, 0.5, false)]);
        let edge = alpha(&soft, 11, 10);
        assert!(edge > 0 && edge < 255 && alpha(&soft, 20, 10) == 255, "{edge}");
        // Moved to the right, it keeps what is there.
        let moved = apply(&wall, &[Effect::Mask { square: true, x: 0.25, y: 0.0, width: 0.2, height: 0.5, feather: 0.0, outside: false }]);
        assert_eq!((alpha(&moved, 30, 10), alpha(&moved, 20, 10)), (255, 0));
    }
}
