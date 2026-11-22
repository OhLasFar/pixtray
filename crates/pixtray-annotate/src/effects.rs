//! Destructive raster effects (A5), shared with automatic redaction (S3).
//!
//! These rewrite the pixels in place: once exported, the original content
//! under the area is gone. Minimum strengths are enforced so a "light" blur
//! can never leave text readable.

/// Minimum Gaussian sigma for a security mask.
pub const MIN_SIGMA: f32 = 6.0;
/// Minimum pixelation block size.
pub const MIN_BLOCK: u32 = 8;

/// Integer pixel rect clipped to the image, `None` when empty.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn clip_rect(x: f32, y: f32, w: f32, h: f32, iw: u32, ih: u32) -> Option<(u32, u32, u32, u32)> {
    let x0 = x.floor().max(0.0) as u32;
    let y0 = y.floor().max(0.0) as u32;
    let x1 = ((x + w).ceil().max(0.0) as u32).min(iw);
    let y1 = ((y + h).ceil().max(0.0) as u32).min(ih);
    (x1 > x0 && y1 > y0).then(|| (x0, y0, x1 - x0, y1 - y0))
}

/// Fill the area with an opaque colour (`rgba` premultiplied == straight
/// since alpha is forced to 255).
pub fn redact(buf: &mut [u8], iw: u32, area: (u32, u32, u32, u32), rgb: [u8; 3]) {
    let (x0, y0, w, h) = area;
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            let i = ((y * iw + x) * 4) as usize;
            buf[i..i + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
    }
}

/// Replace each `block` x `block` cell by its average colour.
pub fn pixelate(buf: &mut [u8], iw: u32, area: (u32, u32, u32, u32), block: u32) {
    let block = block.max(MIN_BLOCK);
    let (x0, y0, w, h) = area;
    let mut by = y0;
    while by < y0 + h {
        let bh = block.min(y0 + h - by);
        let mut bx = x0;
        while bx < x0 + w {
            let bw = block.min(x0 + w - bx);
            let mut acc = [0u64; 4];
            for y in by..by + bh {
                for x in bx..bx + bw {
                    let i = ((y * iw + x) * 4) as usize;
                    for c in 0..4 {
                        acc[c] += u64::from(buf[i + c]);
                    }
                }
            }
            let n = u64::from(bw * bh);
            let avg: [u8; 4] = std::array::from_fn(|c| u8::try_from(acc[c] / n).unwrap_or(255));
            for y in by..by + bh {
                for x in bx..bx + bw {
                    let i = ((y * iw + x) * 4) as usize;
                    buf[i..i + 4].copy_from_slice(&avg);
                }
            }
            bx += block;
        }
        by += block;
    }
}

/// Gaussian blur approximated by three box blurs (W3C / Kovesi), edges
/// clamped to the area so nothing outside leaks in or out.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
pub fn blur(buf: &mut [u8], iw: u32, area: (u32, u32, u32, u32), sigma: f32) {
    let sigma = sigma.max(MIN_SIGMA);
    let (x0, y0, w, h) = area;
    let (w, h) = (w as usize, h as usize);
    // Extract the area into a float scratch buffer per channel.
    let mut ch: Vec<Vec<f32>> = vec![vec![0.0; w * h]; 4];
    for y in 0..h {
        for x in 0..w {
            let i = (((y0 as usize + y) * iw as usize) + x0 as usize + x) * 4;
            for c in 0..4 {
                ch[c][y * w + x] = f32::from(buf[i + c]);
            }
        }
    }
    for r in box_radii(sigma) {
        for plane in &mut ch {
            box_pass(plane, w, h, r, true);
            box_pass(plane, w, h, r, false);
        }
    }
    for y in 0..h {
        for x in 0..w {
            let i = (((y0 as usize + y) * iw as usize) + x0 as usize + x) * 4;
            for c in 0..4 {
                buf[i + c] = ch[c][y * w + x].round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// Three box radii whose successive application approximates a Gaussian.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn box_radii(sigma: f32) -> [usize; 3] {
    let n = 3.0f32;
    let w_ideal = (12.0 * sigma * sigma / n + 1.0).sqrt();
    let mut wl = w_ideal.floor() as i32;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wu = wl + 2;
    let wlf = wl as f32;
    let m_ideal =
        (12.0 * sigma * sigma - n * wlf * wlf - 4.0 * n * wlf - 3.0 * n) / (-4.0 * wlf - 4.0);
    let m = m_ideal.round() as i32;
    std::array::from_fn(|i| {
        let size = if (i as i32) < m { wl } else { wu };
        ((size - 1) / 2).max(1) as usize
    })
}

/// One horizontal or vertical running-sum box blur pass, edge-clamped.
#[allow(clippy::cast_precision_loss)]
fn box_pass(p: &mut [f32], w: usize, h: usize, r: usize, horizontal: bool) {
    let (len, lines) = if horizontal { (w, h) } else { (h, w) };
    if len == 0 {
        return;
    }
    let idx = |line: usize, k: usize| {
        if horizontal {
            line * w + k
        } else {
            k * w + line
        }
    };
    let mut tmp = vec![0.0f32; len];
    let norm = 1.0 / (2 * r + 1) as f32;
    for line in 0..lines {
        let get = |k: isize| -> f32 {
            let k = k.clamp(0, len as isize - 1) as usize;
            p[idx(line, k)]
        };
        let mut acc: f32 = (-(r as isize)..=r as isize).map(get).sum();
        for (k, t) in tmp.iter_mut().enumerate() {
            *t = acc * norm;
            let k = k as isize;
            acc += get(k + r as isize + 1) - get(k - r as isize);
        }
        for (k, t) in tmp.iter().enumerate() {
            p[idx(line, k)] = *t;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checker(w: u32, h: u32) -> Vec<u8> {
        let mut v = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let on = (x / 2 + y / 2) % 2 == 0;
                let c = if on { 255 } else { 0 };
                v[i..i + 4].copy_from_slice(&[c, c, c, 255]);
            }
        }
        v
    }

    #[test]
    fn clip_rect_clamps_to_image() {
        assert_eq!(clip_rect(-5.0, -5.0, 10.0, 10.0, 8, 8), Some((0, 0, 5, 5)));
        assert_eq!(clip_rect(10.0, 10.0, 5.0, 5.0, 8, 8), None);
    }

    #[test]
    fn redact_is_fully_opaque_and_uniform() {
        let mut b = checker(16, 16);
        redact(&mut b, 16, (0, 0, 16, 16), [0, 0, 0]);
        assert!(b.chunks(4).all(|p| p == [0, 0, 0, 255]));
    }

    #[test]
    fn pixelate_enforces_minimum_block() {
        let mut b = checker(16, 16);
        pixelate(&mut b, 16, (0, 0, 16, 16), 1); // asks for 1, gets 8
        // Each 8x8 cell is uniform.
        for cy in 0..2u32 {
            for cx in 0..2u32 {
                let first = ((cy * 8 * 16 + cx * 8) * 4) as usize;
                let want = &b[first..first + 4].to_vec();
                for y in cy * 8..cy * 8 + 8 {
                    for x in cx * 8..cx * 8 + 8 {
                        let i = ((y * 16 + x) * 4) as usize;
                        assert_eq!(&b[i..i + 4], want.as_slice());
                    }
                }
            }
        }
    }

    #[test]
    fn blur_destroys_high_frequency_detail() {
        let mut b = checker(64, 64);
        blur(&mut b, 64, (0, 0, 64, 64), 1.0); // clamped to sigma 6
        let lum: Vec<u8> = b.chunks(4).map(|p| p[0]).collect();
        let (min, max) = lum
            .iter()
            .fold((255u8, 0u8), |(lo, hi), &v| (lo.min(v), hi.max(v)));
        assert!(max - min < 40, "blur left contrast {min}..{max}");
    }

    #[test]
    fn effects_stay_inside_area() {
        let mut b = checker(32, 32);
        let before = b.clone();
        blur(&mut b, 32, (8, 8, 8, 8), 6.0);
        for y in 0..32u32 {
            for x in 0..32u32 {
                if (8..16).contains(&x) && (8..16).contains(&y) {
                    continue;
                }
                let i = ((y * 32 + x) * 4) as usize;
                assert_eq!(b[i..i + 4], before[i..i + 4]);
            }
        }
    }
}
