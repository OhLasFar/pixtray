//! Small-image preparation for OCR (issue #67): Windows OCR misses
//! ~11 px UI text, so images with a short side are magnified before the
//! engine sees them. Pure Rust so tests run the same on every OS.

/// Shortest side under which Windows OCR gets unreliable: `win::ocr`
/// magnifies these images before recognizing (issue #67).
pub const OCR_SMALL_SIDE: u32 = 150;

/// Magnification applied before OCR: 1.0 at or above `OCR_SMALL_SIDE`,
/// otherwise 2-3x, aiming for a ~300 px short side (well over the
/// engine's 40 px floor and a comfortable text height).
#[allow(clippy::cast_precision_loss)]
#[must_use]
pub fn ocr_scale_factor(w: u32, h: u32) -> f32 {
    let m = w.min(h);
    if m == 0 || m >= OCR_SMALL_SIDE {
        1.0
    } else {
        (300.0 / m as f32).clamp(1.0, 3.0)
    }
}

/// Bilinear upscale of an RGBA8 buffer; `None` for a no-op factor or a
/// bad input size. Good enough for OCR (edges soften a little); display
/// images go through tiny-skia instead.
#[allow(clippy::cast_possible_truncation)]
#[allow(clippy::cast_precision_loss)]
#[allow(clippy::cast_sign_loss)]
#[allow(clippy::many_single_char_names)]
#[must_use]
pub fn upscale_rgba(rgba: &[u8], w: u32, h: u32, factor: f32) -> Option<(Vec<u8>, u32, u32)> {
    if factor <= 1.0 || w == 0 || h == 0 || rgba.len() != w as usize * h as usize * 4 {
        return None;
    }
    let dw = (w as f32 * factor).round() as u32;
    let dh = (h as f32 * factor).round() as u32;
    if dw == 0 || dh == 0 {
        return None;
    }
    let (sw, sh, ow, oh) = (w as usize, h as usize, dw as usize, dh as usize);
    let f = f64::from(factor);
    let mut out = vec![0u8; ow * oh * 4];
    for y in 0..oh {
        let sy = ((y as f64 + 0.5) / f - 0.5).clamp(0.0, (sh - 1) as f64);
        let y0 = sy.floor() as usize;
        let (y1, fy) = ((y0 + 1).min(sh - 1), sy - y0 as f64);
        for x in 0..ow {
            let sx = ((x as f64 + 0.5) / f - 0.5).clamp(0.0, (sw - 1) as f64);
            let x0 = sx.floor() as usize;
            let (x1, fx) = ((x0 + 1).min(sw - 1), sx - x0 as f64);
            let (a, b, c, d) = (
                (y0 * sw + x0) * 4,
                (y0 * sw + x1) * 4,
                (y1 * sw + x0) * 4,
                (y1 * sw + x1) * 4,
            );
            let di = (y * ow + x) * 4;
            for ch in 0..4 {
                let v = f64::from(rgba[a + ch]) * (1.0 - fx) * (1.0 - fy)
                    + f64::from(rgba[b + ch]) * fx * (1.0 - fy)
                    + f64::from(rgba[c + ch]) * (1.0 - fx) * fy
                    + f64::from(rgba[d + ch]) * fx * fy;
                out[di + ch] = v.round() as u8;
            }
        }
    }
    Some((out, dw, dh))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(f: f32) -> bool {
        (f - 1.0).abs() < f32::EPSILON
    }

    #[test]
    fn factor_is_one_for_normal_images() {
        assert!(one(ocr_scale_factor(1920, 1080)));
        assert!(one(ocr_scale_factor(150, 400)));
        assert!(one(ocr_scale_factor(0, 0)));
    }

    #[test]
    fn factor_grows_small_sides_two_to_three_x() {
        assert!((ocr_scale_factor(430, 70) - 3.0).abs() < f32::EPSILON);
        assert!((ocr_scale_factor(100, 100) - 3.0).abs() < f32::EPSILON);
        let f = ocr_scale_factor(200, 140);
        assert!((f - 300.0 / 140.0).abs() < f32::EPSILON, "{f}");
        assert!(f > 2.0 && f < 3.0);
    }

    #[test]
    fn upscale_rejects_no_op_and_bad_input() {
        assert!(upscale_rgba(&[0; 16], 2, 2, 1.0).is_none());
        assert!(upscale_rgba(&[0; 4], 0, 2, 2.0).is_none());
        assert!(upscale_rgba(&[0; 8], 2, 2, 2.0).is_none());
    }

    #[test]
    fn upscale_keeps_a_flat_image_flat() {
        let src = [10, 20, 30, 255].repeat(4);
        let (out, w, h) = upscale_rgba(&src, 2, 2, 3.0).expect("upscaled");
        assert_eq!((w, h), (6, 6));
        assert!(out.chunks_exact(4).all(|p| p == [10, 20, 30, 255]));
    }

    #[test]
    fn upscale_interpolates_between_neighbours() {
        // 2x1, black | white, doubled: the two middle pixels blend.
        let src = [0, 0, 0, 255, 255, 255, 255, 255];
        let (out, w, h) = upscale_rgba(&src, 2, 1, 2.0).expect("upscaled");
        assert_eq!((w, h), (4, 2));
        for row in out.chunks_exact(w as usize * 4) {
            let v: Vec<u8> = row.chunks_exact(4).map(|p| p[0]).collect();
            assert_eq!(v, [0, 64, 191, 255]);
            assert!(row.chunks_exact(4).all(|p| p[3] == 255));
        }
    }

    #[test]
    fn upscale_supports_fractional_factors() {
        let src = [7u8; 3 * 2 * 4];
        let (_, w, h) = upscale_rgba(&src, 3, 2, 1.5).expect("upscaled");
        assert_eq!((w, h), (5, 3));
    }
}
