//! C8: hard capture cases, the platform-neutral half.
//!
//! - **Blank frames**: protected content (`SetWindowDisplayAffinity`,
//!   DRM video), exclusive full-screen games and some GPU surfaces come
//!   back black or one flat colour. [`blank_kind`] spots them so a caller
//!   never hands such an image over without saying so.
//! - **HDR**: on a display with advanced colour on, the desktop is
//!   scRGB (linear, FP16, 1.0 = 80 nits). [`tone_map_scrgb`] brings it
//!   back to 8-bit sRGB: SDR content stays exact, HDR highlights roll off
//!   with a Reinhard shoulder instead of clipping.
//!
//! We never work around a protection: a protected window is reported,
//! not unlocked.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use crate::types::{Frame, FrameData, Rect};

/// A window that asked the OS to keep it out of screen captures
/// (`SetWindowDisplayAffinity` on Windows).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ShieldedWindow {
    /// OS handle.
    pub hwnd: u64,
    /// Owning process executable name.
    pub process: String,
    /// Visible bounds, virtual-desktop physical pixels.
    pub bounds: Rect,
    /// `WDA_EXCLUDEFROMCAPTURE`: the window is left out and what is
    /// behind it shows. Otherwise (`WDA_MONITOR`) it comes out black.
    pub excluded: bool,
}

/// What a caller must know before trusting a frame.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Integrity {
    /// Part of the image is (or may be) hidden by a protection: a window
    /// that blocks captures, or a frame that came back entirely black.
    pub protected_content: bool,
    /// The whole frame is black or one flat colour.
    pub blank: Option<Blank>,
    /// Taken on an HDR display and tone mapped to SDR.
    pub hdr_tone_mapped: bool,
    /// Windows over the captured area that keep themselves out.
    pub shielded: Vec<ShieldedWindow>,
    /// Plain-English warnings, one a problem, for the agent or the user.
    pub warnings: Vec<String>,
}

impl Integrity {
    /// Nothing to warn about.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.warnings.is_empty()
    }
}

/// Inspect a captured frame: blank detection, protected windows over its
/// area (`window` = the target when it was a window capture), HDR note.
#[must_use]
pub fn check(frame: &Frame, window: Option<u64>) -> Integrity {
    let blank = match &frame.data {
        FrameData::Rgba8(px) => blank_kind(frame.w, frame.h, px),
        FrameData::F16(_) => None,
    };
    let area = Rect::new(
        frame.origin.0,
        frame.origin.1,
        frame
            .origin
            .0
            .saturating_add(i32::try_from(frame.w).unwrap_or(i32::MAX)),
        frame
            .origin
            .1
            .saturating_add(i32::try_from(frame.h).unwrap_or(i32::MAX)),
    );
    #[cfg(target_os = "windows")]
    let shielded = crate::win_window::shielded_windows(area, window);
    #[cfg(not(target_os = "windows"))]
    let shielded: Vec<ShieldedWindow> = {
        let _ = (area, window);
        Vec::new()
    };
    assess(blank, shielded, frame.hdr)
}

/// The decision part of [`check`], kept pure for tests.
#[must_use]
pub fn assess(blank: Option<Blank>, shielded: Vec<ShieldedWindow>, hdr: bool) -> Integrity {
    let mut warnings = Vec::new();
    let names = |excluded: bool| {
        let mut v: Vec<&str> = shielded
            .iter()
            .filter(|s| s.excluded == excluded)
            .map(|s| {
                if s.process.is_empty() {
                    "?"
                } else {
                    s.process.as_str()
                }
            })
            .collect();
        v.dedup();
        v.join(", ")
    };
    let black_out = shielded.iter().filter(|s| !s.excluded).count();
    let left_out = shielded.len() - black_out;
    if black_out > 0 {
        warnings.push(format!(
            "{black_out} window(s) block screen capture ({}): they come out black. \
             PixTray never bypasses this protection.",
            names(false)
        ));
    }
    if left_out > 0 {
        warnings.push(format!(
            "{left_out} window(s) hide from screen capture ({}): what is behind them \
             shows instead.",
            names(true)
        ));
    }
    match blank {
        Some(Blank::Black) => warnings.push(
            "The image is entirely black: protected content (DRM video), a game in \
             exclusive full screen, or a window that is not drawing. It may not show \
             what is on screen."
                .into(),
        ),
        Some(Blank::Uniform) => warnings.push(
            "The image is a single flat colour: the window may be loading, not drawing, \
             or protected."
                .into(),
        ),
        None => {}
    }
    Integrity {
        protected_content: black_out > 0 || blank == Some(Blank::Black),
        blank,
        hdr_tone_mapped: hdr,
        shielded,
        warnings,
    }
}

/// Why a frame looks blank.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Blank {
    /// (Almost) every pixel is black.
    Black,
    /// (Almost) every pixel is the same non-black colour.
    Uniform,
}

/// Per-channel tolerance for "the same colour" (compression noise,
/// dithering).
const TOL: i32 = 6;
/// Share of sampled pixels that must match for a frame to count as blank.
const SHARE: f64 = 0.995;

/// Is this RGBA8 frame black or one flat colour? Samples about 40 000
/// pixels, so it costs well under a millisecond on a 4K frame.
#[must_use]
pub fn blank_kind(w: u32, h: u32, rgba: &[u8]) -> Option<Blank> {
    let n = (w as usize).saturating_mul(h as usize);
    if n == 0 || rgba.len() < n * 4 {
        return None;
    }
    let step = (n / 40_000).max(1);
    let px = |i: usize| {
        let o = i * 4;
        (
            i32::from(rgba[o]),
            i32::from(rgba[o + 1]),
            i32::from(rgba[o + 2]),
        )
    };
    // Reference = the median-ish sample: the first sample can be the one
    // odd pixel (a cursor, a caret).
    let mut samples: Vec<(i32, i32, i32)> = (0..n).step_by(step).map(px).collect();
    let total = samples.len();
    samples.sort_unstable();
    let r = samples[total / 2];
    let near = |p: &(i32, i32, i32)| {
        (p.0 - r.0).abs() <= TOL && (p.1 - r.1).abs() <= TOL && (p.2 - r.2).abs() <= TOL
    };
    let same = samples.iter().filter(|p| near(p)).count();
    if (same as f64) < SHARE * total as f64 {
        return None;
    }
    Some(if r.0 <= 12 && r.1 <= 12 && r.2 <= 12 {
        Blank::Black
    } else {
        Blank::Uniform
    })
}

/// IEEE 754 half to f32.
#[must_use]
pub fn f16_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 == 0 { 1.0 } else { -1.0 };
    let exp = i32::from((h >> 10) & 0x1F);
    let man = f32::from(h & 0x3FF);
    match exp {
        0 => sign * man * 2f32.powi(-24),
        31 => {
            if man == 0.0 {
                sign * f32::INFINITY
            } else {
                f32::NAN
            }
        }
        _ => sign * (1.0 + man / 1024.0) * 2f32.powi(exp - 15),
    }
}

fn srgb_encode(v: f32) -> u8 {
    let v = if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
    let s = if v <= 0.003_130_8 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0 + 0.5) as u8
}

/// Start of the highlight shoulder (relative to SDR white) when the frame
/// holds real HDR content.
const KNEE: f32 = 0.75;
/// Share of pixels above SDR white from which the frame counts as HDR
/// content (below it, a straight clip keeps SDR pixels bit-exact).
const HDR_SHARE: f64 = 0.002;

/// scRGB FP16 (`R16G16B16A16_FLOAT`, 8 bytes a pixel) to RGBA8 sRGB.
///
/// `sdr_white` is the display's SDR white level in scRGB units
/// (`SDRWhiteLevel / 1000`, 1.0 = 80 nits; Windows defaults to 2.5 =
/// 200 nits). Values are divided by it so SDR white lands on 1.0.
#[must_use]
#[allow(clippy::many_single_char_names)]
pub fn tone_map_scrgb(w: u32, h: u32, f16: &[u8], sdr_white: f32) -> Vec<u8> {
    let n = (w as usize).saturating_mul(h as usize);
    let white = if sdr_white.is_finite() && sdr_white > 0.1 {
        sdr_white
    } else {
        1.0
    };
    let lin: Vec<[f32; 3]> = f16
        .chunks_exact(8)
        .take(n)
        .map(|c| {
            let ch = |i: usize| f16_to_f32(u16::from_le_bytes([c[i], c[i + 1]])) / white;
            [ch(0), ch(2), ch(4)]
        })
        .collect();
    let lum = |p: &[f32; 3]| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
    let bright = lin.iter().filter(|p| lum(p) > 1.02).count();
    let hdr = bright as f64 > HDR_SHARE * lin.len().max(1) as f64;
    // Extended Reinhard: the brightest pixel of the frame lands on white.
    let peak = lin.iter().map(lum).fold(1.0f32, f32::max);
    let t_max = (peak - KNEE) / (1.0 - KNEE);
    let mut out = Vec::with_capacity(n * 4);
    for p in &lin {
        let mut c = [p[0].max(0.0), p[1].max(0.0), p[2].max(0.0)];
        if hdr {
            let l = lum(&c);
            if l > KNEE {
                // Reinhard shoulder on luminance: hue kept, peak = 1.
                let t = (l - KNEE) / (1.0 - KNEE);
                let target = KNEE + (1.0 - KNEE) * t * (1.0 + t / (t_max * t_max)) / (1.0 + t);
                let k = target / l;
                for v in &mut c {
                    *v *= k;
                }
            }
        }
        out.extend_from_slice(&[srgb_encode(c[0]), srgb_encode(c[1]), srgb_encode(c[2]), 255]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, c: [u8; 4]) -> Vec<u8> {
        c.repeat((w * h) as usize)
    }

    #[test]
    fn black_and_uniform_frames_are_flagged() {
        assert_eq!(
            blank_kind(64, 48, &solid(64, 48, [0, 0, 0, 255])),
            Some(Blank::Black)
        );
        assert_eq!(
            blank_kind(64, 48, &solid(64, 48, [3, 5, 2, 255])),
            Some(Blank::Black)
        );
        assert_eq!(
            blank_kind(64, 48, &solid(64, 48, [240, 240, 240, 255])),
            Some(Blank::Uniform)
        );
    }

    #[test]
    fn a_cursor_on_black_is_still_black() {
        let mut px = solid(200, 100, [0, 0, 0, 255]);
        for i in 0..20 {
            px[i * 4..i * 4 + 3].copy_from_slice(&[255, 255, 255]);
        }
        assert_eq!(blank_kind(200, 100, &px), Some(Blank::Black));
    }

    #[test]
    fn real_content_is_not_blank() {
        // A dark UI: background plus a text-like band covering 5 %.
        let (w, h) = (200u32, 100u32);
        let mut px = solid(w, h, [30, 30, 30, 255]);
        for y in 40..45 {
            for x in 0..w {
                let o = ((y * w + x) * 4) as usize;
                px[o..o + 3].copy_from_slice(&[220, 220, 220]);
            }
        }
        assert_eq!(blank_kind(w, h, &px), None);
        assert_eq!(blank_kind(0, 0, &[]), None);
    }

    fn shield(process: &str, excluded: bool) -> ShieldedWindow {
        ShieldedWindow {
            hwnd: 1,
            process: process.into(),
            bounds: Rect::new(0, 0, 10, 10),
            excluded,
        }
    }

    #[test]
    fn a_black_frame_never_goes_out_unflagged() {
        let i = assess(Some(Blank::Black), vec![], false);
        assert!(i.protected_content);
        assert_eq!(i.warnings.len(), 1);
        let clean = assess(None, vec![], true);
        assert!(clean.is_clean() && !clean.protected_content && clean.hdr_tone_mapped);
    }

    #[test]
    fn shielded_windows_are_named_and_split() {
        let i = assess(
            None,
            vec![shield("vault.exe", false), shield("overlay.exe", true)],
            false,
        );
        assert!(i.protected_content);
        assert_eq!(i.warnings.len(), 2);
        assert!(i.warnings[0].contains("vault.exe") && i.warnings[0].contains("black"));
        assert!(i.warnings[1].contains("overlay.exe"));
        // Excluded-only windows hide, they do not black out.
        assert!(!assess(None, vec![shield("x.exe", true)], false).protected_content);
        // A flat colour is a warning, not a protection.
        let u = assess(Some(Blank::Uniform), vec![], false);
        assert!(!u.protected_content && !u.is_clean());
    }

    #[test]
    fn half_floats_decode() {
        assert!((f16_to_f32(0x3C00) - 1.0).abs() < 1e-6);
        assert!((f16_to_f32(0x4100) - 2.5).abs() < 1e-6);
        assert!((f16_to_f32(0xC000) + 2.0).abs() < 1e-6);
        assert!(f16_to_f32(0).abs() < 1e-9);
        assert!((f16_to_f32(0x0001) - 5.960_464_5e-8).abs() < 1e-12);
    }

    fn scrgb(pixels: &[[f32; 3]]) -> Vec<u8> {
        // f32 -> f16 for the few exact values the tests use.
        fn to_h(v: f32) -> u16 {
            if v == 0.0 {
                return 0;
            }
            let bits = v.to_bits();
            let exp = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
            let man = (bits >> 13) & 0x3FF;
            (((bits >> 16) & 0x8000) | ((exp as u32) << 10) | man) as u16
        }
        let mut out = Vec::new();
        for p in pixels {
            for v in [p[0], p[1], p[2], 1.0] {
                out.extend_from_slice(&to_h(v).to_le_bytes());
            }
        }
        out
    }

    #[test]
    fn sdr_content_survives_exactly() {
        // SDR white at 200 nits = 2.5 in scRGB; mid grey = 0.214 linear.
        let px = scrgb(&[[2.5, 2.5, 2.5], [0.535_156_25, 0.535_156_25, 0.535_156_25]]);
        let out = tone_map_scrgb(2, 1, &px, 2.5);
        assert_eq!(&out[0..4], &[255, 255, 255, 255]);
        // 0.53515625 / 2.5 = 0.2140625 linear ~ sRGB 128
        assert!((i32::from(out[4]) - 128).abs() <= 1, "{}", out[4]);
    }

    #[test]
    fn hdr_highlights_roll_off_instead_of_clipping() {
        // Half the frame is a 1000-nit highlight (12.5 scRGB), the rest
        // a 400-nit one: both must stay distinguishable.
        let px = scrgb(&[[12.5, 12.5, 12.5], [5.0, 5.0, 5.0]]);
        let out = tone_map_scrgb(2, 1, &px, 2.5);
        assert!(out[0] > out[4], "{} vs {}", out[0], out[4]);
        assert!(out[4] > 200);
        // Negative (out-of-gamut) channels clamp to 0, alpha is opaque.
        let neg = scrgb(&[[-0.5, 1.0, 0.0]]);
        let o = tone_map_scrgb(1, 1, &neg, 1.0);
        assert_eq!((o[0], o[3]), (0, 255));
    }
}
