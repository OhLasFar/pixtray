//! Output transform (A7): crop -> quarter-turn rotation -> mirror ->
//! resize. Pixels and points go through the same mapping, so step
//! coordinates stay exact after crop and resize (A6).

use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform as Tf};

use crate::model::{Document, Pt, RectF, Transform};
use crate::{Error, effects};

/// Integer crop rect clipped to the source, whole image when `None`.
fn crop_rect(t: &Transform, w: u32, h: u32) -> (u32, u32, u32, u32) {
    t.crop
        .and_then(|c| effects::clip_rect(c.x, c.y, c.w, c.h, w, h))
        .unwrap_or((0, 0, w, h))
}

/// Size after crop + rotation (before resize).
fn rotated_size(t: &Transform, w: u32, h: u32) -> (u32, u32) {
    let (_, _, cw, ch) = crop_rect(t, w, h);
    if t.rotate % 2 == 1 {
        (ch, cw)
    } else {
        (cw, ch)
    }
}

/// Final output size of a document.
pub fn output_size(doc: &Document) -> (u32, u32) {
    let t = &doc.transform;
    t.resize
        .filter(|(w, h)| *w > 0 && *h > 0)
        .unwrap_or_else(|| rotated_size(t, doc.source.w, doc.source.h))
}

/// Map a source-pixel point to output pixels.
#[allow(clippy::cast_precision_loss)]
pub fn map_point(doc: &Document, p: Pt) -> Pt {
    let t = &doc.transform;
    let (cx, cy, cw, ch) = crop_rect(t, doc.source.w, doc.source.h);
    let (mut x, mut y) = (p.x - cx as f32, p.y - cy as f32);
    let (mut w, mut h) = (cw as f32, ch as f32);
    for _ in 0..(t.rotate % 4) {
        // Clockwise quarter turn: (x, y) in w*h -> (h - y, x) in h*w.
        (x, y) = (h - y, x);
        (w, h) = (h, w);
    }
    if t.flip_h {
        x = w - x;
    }
    if t.flip_v {
        y = h - y;
    }
    if let Some((rw, rh)) = t.resize.filter(|(a, b)| *a > 0 && *b > 0) {
        x *= rw as f32 / w;
        y *= rh as f32 / h;
    }
    Pt::new(x, y)
}

/// Map a source rect to the output (axis-aligned bounding box).
pub fn map_rect(doc: &Document, r: &RectF) -> RectF {
    let a = map_point(doc, Pt::new(r.x, r.y));
    let b = map_point(doc, Pt::new(r.right(), r.bottom()));
    RectF::from_points(a, b)
}

/// Apply the transform to rendered layers.
pub fn apply(src: &Pixmap, t: &Transform) -> Result<Pixmap, Error> {
    let (cx, cy, cw, ch) = crop_rect(t, src.width(), src.height());
    let mut cur = if (cx, cy, cw, ch) == (0, 0, src.width(), src.height()) {
        src.clone()
    } else {
        let mut out = new_pixmap(cw, ch)?;
        copy_region(src, &mut out, cx, cy);
        out
    };
    for _ in 0..(t.rotate % 4) {
        cur = rotate_cw(&cur)?;
    }
    if t.flip_h || t.flip_v {
        cur = flip(&cur, t.flip_h, t.flip_v)?;
    }
    if let Some((rw, rh)) = t.resize.filter(|(a, b)| *a > 0 && *b > 0)
        && (rw, rh) != (cur.width(), cur.height())
    {
        cur = resize(&cur, rw, rh)?;
    }
    Ok(cur)
}

fn new_pixmap(w: u32, h: u32) -> Result<Pixmap, Error> {
    Pixmap::new(w.max(1), h.max(1)).ok_or_else(|| Error::Doc(format!("bad size {w}x{h}")))
}

fn copy_region(src: &Pixmap, dst: &mut Pixmap, x0: u32, y0: u32) {
    let (sw, dw, dh) = (
        src.width() as usize,
        dst.width() as usize,
        dst.height() as usize,
    );
    let s = src.data();
    let d = dst.data_mut();
    for y in 0..dh {
        let si = ((y0 as usize + y) * sw + x0 as usize) * 4;
        d[y * dw * 4..(y + 1) * dw * 4].copy_from_slice(&s[si..si + dw * 4]);
    }
}

fn rotate_cw(src: &Pixmap) -> Result<Pixmap, Error> {
    let (w, h) = (src.width() as usize, src.height() as usize);
    let mut out = new_pixmap(src.height(), src.width())?;
    let s = src.data();
    let d = out.data_mut();
    for y in 0..h {
        for x in 0..w {
            // (x, y) -> (h - 1 - y, x) in an h-wide image.
            let di = (x * h + (h - 1 - y)) * 4;
            let si = (y * w + x) * 4;
            d[di..di + 4].copy_from_slice(&s[si..si + 4]);
        }
    }
    Ok(out)
}

fn flip(src: &Pixmap, fh: bool, fv: bool) -> Result<Pixmap, Error> {
    let (w, h) = (src.width() as usize, src.height() as usize);
    let mut out = new_pixmap(src.width(), src.height())?;
    let s = src.data();
    let d = out.data_mut();
    for y in 0..h {
        for x in 0..w {
            let sx = if fh { w - 1 - x } else { x };
            let sy = if fv { h - 1 - y } else { y };
            let (di, si) = ((y * w + x) * 4, (sy * w + sx) * 4);
            d[di..di + 4].copy_from_slice(&s[si..si + 4]);
        }
    }
    Ok(out)
}

/// Bicubic resize.
#[allow(clippy::cast_precision_loss)]
pub fn resize(src: &Pixmap, w: u32, h: u32) -> Result<Pixmap, Error> {
    let mut out = new_pixmap(w, h)?;
    let sx = w as f32 / src.width() as f32;
    let sy = h as f32 / src.height() as f32;
    let paint = PixmapPaint {
        quality: FilterQuality::Bicubic,
        ..PixmapPaint::default()
    };
    out.draw_pixmap(0, 0, src.as_ref(), &paint, Tf::from_scale(sx, sy), None);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(w: u32, h: u32, t: Transform) -> Document {
        let mut d = Document::new(w, h);
        d.transform = t;
        d
    }

    #[test]
    fn crop_then_resize_maps_points_exactly() {
        let d = doc(
            200,
            100,
            Transform {
                crop: Some(RectF::new(50.0, 20.0, 100.0, 50.0)),
                resize: Some((200, 100)),
                ..Transform::default()
            },
        );
        assert_eq!(output_size(&d), (200, 100));
        assert_eq!(map_point(&d, Pt::new(60.0, 30.0)), Pt::new(20.0, 20.0));
    }

    #[test]
    fn rotation_maps_corners() {
        let d = doc(
            40,
            20,
            Transform {
                rotate: 1,
                ..Transform::default()
            },
        );
        assert_eq!(output_size(&d), (20, 40));
        // Top-left goes to top-right after a clockwise turn.
        assert_eq!(map_point(&d, Pt::new(0.0, 0.0)), Pt::new(20.0, 0.0));
        let d2 = doc(
            40,
            20,
            Transform {
                rotate: 2,
                flip_h: true,
                ..Transform::default()
            },
        );
        // 180 + mirror = vertical flip.
        assert_eq!(map_point(&d2, Pt::new(5.0, 5.0)), Pt::new(5.0, 15.0));
    }

    #[test]
    fn pixel_rotation_matches_point_mapping() {
        let mut pm = Pixmap::new(3, 2).expect("pm");
        // Mark source pixel (0,0) red.
        pm.data_mut()[0..4].copy_from_slice(&[255, 0, 0, 255]);
        let t = Transform {
            rotate: 1,
            ..Transform::default()
        };
        let out = apply(&pm, &t).expect("apply");
        assert_eq!((out.width(), out.height()), (2, 3));
        // Pixel centre (0.5,0.5) maps to (1.5,0.5): top-right pixel.
        let i = 4; // (x=1, y=0)
        assert_eq!(&out.data()[i..i + 4], &[255, 0, 0, 255]);
    }
}
