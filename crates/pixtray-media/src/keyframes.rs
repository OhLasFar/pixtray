//! Key frame selection (V5): which frames of a recording an agent should
//! look at. Works on tiny colour signatures so a whole recording can be
//! scanned without keeping its frames in memory.

use std::time::Duration;

/// Signature size (16:9 cells, RGB: 1728 bytes).
pub const SIG_W: u32 = 32;
/// Signature size.
pub const SIG_H: u32 = 18;
/// Mean absolute difference (0-255) that counts as a change on screen.
pub const CHANGE: f32 = 3.0;

/// How to pick frames.
#[derive(Debug, Clone, PartialEq)]
pub enum Pick {
    /// The first frame, the screen after each change once it settled, and
    /// the last frame when it differs; the biggest changes win when there
    /// are too many.
    Scene,
    /// One frame every interval.
    Every(Duration),
    /// The frames nearest to these times.
    At(Vec<Duration>),
}

/// `SIG_W`×`SIG_H` box-averaged RGB signature of an RGBA frame (colour,
/// not gray: two colours can share a gray level).
#[must_use]
pub fn signature(rgba: &[u8], w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![0u8; (SIG_W * SIG_H * 3) as usize];
    if w == 0 || h == 0 {
        return out;
    }
    for sy in 0..SIG_H {
        let (y0, y1) = (
            sy * h / SIG_H,
            ((sy + 1) * h / SIG_H).max(sy * h / SIG_H + 1),
        );
        for sx in 0..SIG_W {
            let (x0, x1) = (
                sx * w / SIG_W,
                ((sx + 1) * w / SIG_W).max(sx * w / SIG_W + 1),
            );
            let (mut sum, mut n) = ([0u64; 3], 0u64);
            // Sparse sampling: every other pixel / row is plenty here.
            for y in (y0..y1.min(h)).step_by(2) {
                for x in (x0..x1.min(w)).step_by(2) {
                    let i = ((y * w + x) * 4) as usize;
                    if let Some(p) = rgba.get(i..i + 3) {
                        for (s, v) in sum.iter_mut().zip(p) {
                            *s += u64::from(*v);
                        }
                        n += 1;
                    }
                }
            }
            let cell = ((sy * SIG_W + sx) * 3) as usize;
            for (c, s) in sum.iter().enumerate() {
                out[cell + c] = u8::try_from(s / n.max(1)).unwrap_or(255);
            }
        }
    }
    out
}

/// Mean absolute difference between two signatures.
#[must_use]
pub fn diff(a: &[u8], b: &[u8]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let s: u64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| u64::from(x.abs_diff(*y)))
        .sum();
    #[allow(clippy::cast_precision_loss)]
    {
        s as f32 / a.len() as f32
    }
}

/// Indices (ascending) of the frames to keep, at most `max` (>= 1).
#[must_use]
pub fn choose(times: &[Duration], sigs: &[Vec<u8>], pick: &Pick, max: usize) -> Vec<usize> {
    let n = times.len().min(sigs.len());
    let max = max.max(1);
    if n == 0 {
        return Vec::new();
    }
    let mut out = match pick {
        Pick::Scene => scene(sigs, n, max),
        Pick::Every(step) => {
            let step = (*step).max(Duration::from_millis(1));
            let mut v = Vec::new();
            let mut next = Duration::ZERO;
            for (i, t) in times.iter().enumerate().take(n) {
                if *t >= next {
                    v.push(i);
                    while next <= *t {
                        next += step;
                    }
                }
            }
            thin(&v, max)
        }
        Pick::At(ts) => {
            let mut v: Vec<usize> = ts
                .iter()
                .map(|want| {
                    (0..n)
                        .min_by_key(|&i| times[i].abs_diff(*want))
                        .unwrap_or(0)
                })
                .collect();
            v.sort_unstable();
            v.dedup();
            v.truncate(max);
            v
        }
    };
    out.sort_unstable();
    out.dedup();
    out
}

fn scene(sigs: &[Vec<u8>], n: usize, max: usize) -> Vec<usize> {
    let d: Vec<f32> = (0..n)
        .map(|i| {
            if i == 0 {
                0.0
            } else {
                diff(&sigs[i - 1], &sigs[i])
            }
        })
        .collect();
    // (frame index, size of the change that led to it)
    let mut cands: Vec<(usize, f32)> = vec![(0, f32::MAX)];
    let mut i = 1;
    while i < n {
        if d[i] > CHANGE {
            // Walk through the transition; keep the first settled frame.
            let mut amount = 0.0;
            let mut j = i;
            while j < n && d[j] > CHANGE / 2.0 {
                amount += d[j];
                j += 1;
            }
            let settled = j.min(n - 1);
            cands.push((settled, amount));
            i = j + 1;
        } else {
            i += 1;
        }
    }
    // The last frame, unless it shows the same screen as the last pick.
    if let Some(&(last, _)) = cands.last()
        && last != n - 1
        && diff(&sigs[last], &sigs[n - 1]) > CHANGE
    {
        cands.push((n - 1, f32::MAX / 2.0));
    }
    if cands.len() > max {
        let mut by_size = cands.clone();
        by_size.sort_by(|a, b| b.1.total_cmp(&a.1));
        by_size.truncate(max);
        cands = by_size;
    }
    cands.into_iter().map(|c| c.0).collect()
}

/// At most `max` items spread evenly, first and last kept.
fn thin(v: &[usize], max: usize) -> Vec<usize> {
    if v.len() <= max {
        return v.to_vec();
    }
    if max == 1 {
        return vec![v[0]];
    }
    (0..max).map(|k| v[k * (v.len() - 1) / (max - 1)]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(v: u64) -> Duration {
        Duration::from_millis(v)
    }

    /// `n` frames, 250 ms apart; the screen "changes" at the given indices
    /// (instant cut) and stays still otherwise.
    fn clip(n: usize, cuts: &[usize]) -> (Vec<Duration>, Vec<Vec<u8>>) {
        let mut level = 10u8;
        let mut sigs = Vec::new();
        for i in 0..n {
            if cuts.contains(&i) {
                level = level.wrapping_add(60);
            }
            sigs.push(vec![level; (SIG_W * SIG_H * 3) as usize]);
        }
        ((0..n as u64).map(|i| ms(i * 250)).collect(), sigs)
    }

    #[test]
    fn scene_keeps_first_each_change_and_last() {
        let (t, s) = clip(40, &[8, 20, 31]);
        assert_eq!(choose(&t, &s, &Pick::Scene, 8), vec![0, 9, 21, 32]);
    }

    #[test]
    fn scene_keeps_the_biggest_changes_when_capped() {
        let (t, mut s) = clip(40, &[10, 20, 30]);
        // Make the change at 20 tiny but still above the threshold.
        for v in s.iter_mut().skip(20) {
            for x in v.iter_mut() {
                *x = x.wrapping_sub(55);
            }
        }
        let k = choose(&t, &s, &Pick::Scene, 3);
        assert_eq!(k, vec![0, 11, 31]);
    }

    #[test]
    fn still_screen_gives_one_frame() {
        let (t, s) = clip(40, &[]);
        assert_eq!(choose(&t, &s, &Pick::Scene, 8), vec![0]);
    }

    #[test]
    fn every_and_at() {
        let (t, s) = clip(41, &[]);
        assert_eq!(
            choose(&t, &s, &Pick::Every(ms(2000)), 8),
            vec![0, 8, 16, 24, 32, 40]
        );
        assert_eq!(choose(&t, &s, &Pick::Every(ms(250)), 3), vec![0, 20, 40]);
        assert_eq!(
            choose(&t, &s, &Pick::At(vec![ms(1000), ms(1100), ms(99_000)]), 8),
            vec![4, 40]
        );
    }

    #[test]
    fn signature_and_diff() {
        let black = vec![0u8; 64 * 36 * 4];
        let white = vec![255u8; 64 * 36 * 4];
        let (a, b) = (signature(&black, 64, 36), signature(&white, 64, 36));
        assert!(diff(&a, &a) < f32::EPSILON);
        assert!(diff(&a, &b) > 250.0);
        // Same gray level, different colours: still a change.
        let green = [46u8, 139, 87, 255].repeat(64 * 36);
        let blue = [65u8, 105, 225, 255].repeat(64 * 36);
        let (g, bl) = (signature(&green, 64, 36), signature(&blue, 64, 36));
        assert!(diff(&g, &bl) > CHANGE * 5.0);
    }
}
