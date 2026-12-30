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
