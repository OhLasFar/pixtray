//! The `PixTray` logo ("B": four capture corners around one pixel), drawn
//! at any size for the tray and window icons. Same geometry as
//! `docs/images/logo.svg` (24-unit box, transparent background).

#![cfg(target_os = "windows")]

use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

/// Electric pink.
pub const PINK: [u8; 3] = [255, 45, 149];
/// Capture-in-progress pixel (S4 indicator): red.
pub const BUSY: [u8; 3] = [244, 63, 94];

/// Straight (non-premultiplied) RGBA pixels of the logo, `size` x `size`.
/// `busy` turns the centre pixel red (a capture is running).
#[must_use]
pub fn rgba(size: u32, busy: bool) -> Vec<u8> {
    let Some(mut pm) = Pixmap::new(size.max(1), size.max(1)) else {
        return vec![0; (size * size * 4) as usize];
    };
    #[allow(clippy::cast_precision_loss)]
    let k = size as f32 / 24.0;
    let tf = Transform::from_scale(k, k);
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color_rgba8(PINK[0], PINK[1], PINK[2], 255);

    let mut pb = PathBuilder::new();
    for [(ax, ay), (bx, by), (cx, cy)] in [
        [(2.5, 9.0), (2.5, 2.5), (9.0, 2.5)],
        [(15.0, 2.5), (21.5, 2.5), (21.5, 9.0)],
        [(21.5, 15.0), (21.5, 21.5), (15.0, 21.5)],
        [(9.0, 21.5), (2.5, 21.5), (2.5, 15.0)],
    ] {
        pb.move_to(ax, ay);
        pb.line_to(bx, by);
        pb.line_to(cx, cy);
    }
    if let Some(path) = pb.finish() {
        let stroke = Stroke {
            width: 3.6,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pm.stroke_path(&path, &paint, &stroke, tf, None);
    }
    let c = if busy { BUSY } else { PINK };
    paint.set_color_rgba8(c[0], c[1], c[2], 255);
    if let Some(p) = rounded(9.0, 9.0, 6.0, 6.0, 1.4) {
        pm.fill_path(&p, &paint, FillRule::Winding, tf, None);
    }
    // tiny-skia stores premultiplied pixels; icons want straight alpha.
    pm.pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect()
}

#[allow(clippy::many_single_char_names)]
fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

#[cfg(test)]
mod tests {
    #[test]
    fn draws_corners_and_centre() {
        let px = super::rgba(32, false);
        assert_eq!(px.len(), 32 * 32 * 4);
        let at = |x: usize, y: usize| &px[(y * 32 + x) * 4..(y * 32 + x) * 4 + 4];
        assert_eq!(at(16, 16)[..3], super::PINK, "centre pixel");
        assert!(at(4, 4)[3] > 200, "top-left corner drawn");
        assert_eq!(at(16, 6)[3], 0, "transparent between corners");
        let busy = super::rgba(32, true);
        assert_eq!(
            busy[(16 * 32 + 16) * 4..(16 * 32 + 16) * 4 + 3],
            super::BUSY
        );
    }
}
