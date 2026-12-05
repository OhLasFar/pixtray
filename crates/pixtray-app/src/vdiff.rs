//! Visual diff (M5): how much of the screen changed between two frames,
//! and where. Pure functions over RGBA buffers, unit-tested on every OS.

#![allow(
    clippy::many_single_char_names,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

/// A per-channel difference above this (0-255) counts as a change; below
/// it is compression noise, anti-aliasing or dithering.
pub const PIXEL_DELTA: u8 = 24;
/// Changed cells are grouped on a grid of this many pixels.
pub const CELL: u32 = 8;

/// Rectangle in frame pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    /// Left.
    pub x: u32,
    /// Top.
    pub y: u32,
    /// Width.
    pub w: u32,
    /// Height.
    pub h: u32,
    /// Changed pixels inside.
    pub changed: u32,
}

fn differs(a: &[u8], b: &[u8], i: usize) -> bool {
    (0..3).any(|c| a[i + c].abs_diff(b[i + c]) > PIXEL_DELTA)
}

fn ignored(x: u32, y: u32, ignore: &[(u32, u32, u32, u32)]) -> bool {
    ignore
        .iter()
        .any(|&(ix, iy, iw, ih)| x >= ix && x < ix + iw && y >= iy && y < iy + ih)
}

/// Share (0..=1) of pixels that changed between two same-size RGBA frames,
/// outside the `ignore` rectangles (`x, y, w, h`).
#[must_use]
pub fn changed_ratio(a: &[u8], b: &[u8], w: u32, h: u32, ignore: &[(u32, u32, u32, u32)]) -> f64 {
    let n = (w as usize) * (h as usize);
    if a.len() < n * 4 || b.len() < n * 4 || n == 0 {
        return 1.0;
    }
    let (mut changed, mut counted) = (0u64, 0u64);
    for y in 0..h {
        for x in 0..w {
            if ignored(x, y, ignore) {
                continue;
            }
            counted += 1;
            if differs(a, b, ((y * w + x) * 4) as usize) {
                changed += 1;
            }
        }
    }
    if counted == 0 {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss)]
    {
        changed as f64 / counted as f64
    }
}

/// Changed areas between two same-size frames: changed pixels are binned
/// in `CELL`-pixel cells, touching cells (8-neighbourhood, one empty cell
/// bridged) form a region. Regions smaller than `min_area` pixels are
/// dropped. Sorted by changed pixels, biggest first.
#[must_use]
pub fn regions(a: &[u8], b: &[u8], w: u32, h: u32, min_area: u32) -> Vec<Region> {
    let n = (w as usize) * (h as usize);
    if a.len() < n * 4 || b.len() < n * 4 || n == 0 {
        return Vec::new();
    }
    let (gw, gh) = (w.div_ceil(CELL), h.div_ceil(CELL));
    let mut cells = vec![0u32; (gw * gh) as usize];
    for y in 0..h {
        for x in 0..w {
            if differs(a, b, ((y * w + x) * 4) as usize) {
                cells[((y / CELL) * gw + x / CELL) as usize] += 1;
            }
        }
    }
    let mut seen = vec![false; cells.len()];
    let mut out = Vec::new();
    for start in 0..cells.len() {
        if cells[start] == 0 || seen[start] {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1, mut changed) = (u32::MAX, u32::MAX, 0, 0, 0u32);
        let mut stack = vec![start];
        seen[start] = true;
        while let Some(c) = stack.pop() {
            let (cx, cy) = (c as u32 % gw, c as u32 / gw);
            x0 = x0.min(cx);
            y0 = y0.min(cy);
            x1 = x1.max(cx);
            y1 = y1.max(cy);
            changed += cells[c];
            // Radius 2 bridges a one-cell gap (text, thin borders).
            for dy in -2i64..=2 {
                for dx in -2i64..=2 {
                    let (nx, ny) = (i64::from(cx) + dx, i64::from(cy) + dy);
                    if nx < 0 || ny < 0 || nx >= i64::from(gw) || ny >= i64::from(gh) {
                        continue;
                    }
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let k = (ny as u32 * gw + nx as u32) as usize;
                    if cells[k] > 0 && !seen[k] {
                        seen[k] = true;
                        stack.push(k);
                    }
                }
            }
        }
        let px = x0 * CELL;
        let py = y0 * CELL;
        let r = Region {
            x: px,
            y: py,
            w: ((x1 + 1) * CELL).min(w) - px,
            h: ((y1 + 1) * CELL).min(h) - py,
            changed,
        };
        if r.w * r.h >= min_area {
            out.push(r);
        }
    }
    out.sort_by(|p, q| q.changed.cmp(&p.changed));
    out
}

/// Nearest-neighbour downscale so the longest side is at most `max`
/// (cheap frames for `wait_for_stable`).
#[must_use]
pub fn shrink(rgba: &[u8], w: u32, h: u32, max: u32) -> (Vec<u8>, u32, u32) {
    let long = w.max(h).max(1);
    if long <= max {
        return (rgba.to_vec(), w, h);
    }
    let (nw, nh) = (
        (u64::from(w) * u64::from(max) / u64::from(long)).max(1),
        (u64::from(h) * u64::from(max) / u64::from(long)).max(1),
    );
    #[allow(clippy::cast_possible_truncation)]
    let (nw, nh) = (nw as u32, nh as u32);
    let mut out = Vec::with_capacity((nw * nh * 4) as usize);
    for y in 0..nh {
        let sy = (u64::from(y) * u64::from(h) / u64::from(nh)) as u32;
        for x in 0..nw {
            let sx = (u64::from(x) * u64::from(w) / u64::from(nw)) as u32;
            let i = ((sy * w + sx) * 4) as usize;
            out.extend_from_slice(&rgba[i..i + 4]);
        }
    }
    (out, nw, nh)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(w: u32, h: u32, fill: [u8; 4]) -> Vec<u8> {
        fill.repeat((w * h) as usize)
    }

    fn paint(f: &mut [u8], w: u32, (x, y, rw, rh): (u32, u32, u32, u32), c: [u8; 4]) {
        for yy in y..y + rh {
            for xx in x..x + rw {
                let i = ((yy * w + xx) * 4) as usize;
                f[i..i + 4].copy_from_slice(&c);
            }
        }
    }

    #[test]
    fn one_button_change_is_one_region() {
        let (w, h) = (400, 300);
        let a = frame(w, h, [240, 240, 240, 255]);
        let mut b = a.clone();
        // A "button" turns blue; a tiny 2 px speck elsewhere is noise.
        paint(&mut b, w, (120, 200, 80, 30), [30, 90, 220, 255]);
        paint(&mut b, w, (10, 10, 2, 2), [0, 0, 0, 255]);
        let r = regions(&a, &b, w, h, 256);
        assert_eq!(r.len(), 1, "{r:?}");
        let g = r[0];
        assert!(g.x <= 120 && g.y <= 200, "{g:?}");
        assert!(g.x + g.w >= 200 && g.y + g.h >= 230, "{g:?}");
        assert!(g.w <= 96 && g.h <= 48, "{g:?}");
        assert_eq!(g.changed, 80 * 30);
        let ratio = changed_ratio(&a, &b, w, h, &[]);
        assert!((ratio - f64::from(80 * 30 + 4) / f64::from(w * h)).abs() < 1e-9);
    }

    #[test]
    fn ignore_regions_and_noise() {
        let (w, h) = (100, 100);
        let a = frame(w, h, [100, 100, 100, 255]);
        let mut b = a.clone();
        paint(&mut b, w, (0, 0, 10, 10), [255, 0, 0, 255]); // a clock
        // Compression noise under the threshold everywhere else.
        for p in b.chunks_exact_mut(4).skip(200) {
            p[0] = p[0].saturating_add(PIXEL_DELTA);
        }
        assert!(changed_ratio(&a, &b, w, h, &[(0, 0, 10, 10)]) < 1e-9);
        assert!(changed_ratio(&a, &b, w, h, &[]) > 0.009);
    }

    #[test]
    fn shrink_keeps_aspect() {
        let f = frame(1920, 1080, [1, 2, 3, 255]);
        let (s, w, h) = shrink(&f, 1920, 1080, 160);
        assert_eq!((w, h), (160, 90));
        assert_eq!(s.len(), 160 * 90 * 4);
        let (_, w, h) = shrink(&f[..40 * 20 * 4], 40, 20, 160);
        assert_eq!((w, h), (40, 20));
    }
}
