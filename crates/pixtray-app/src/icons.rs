//! Line icons shared by the capture bar (white, #29) and the tray menu
//! (#34): one 20 x 20 design grid, stroked with tiny-skia.

#![allow(
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::many_single_char_names,
    clippy::cast_precision_loss
)]

use tiny_skia::{
    LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Rect as SkRect, Stroke, Transform,
};

/// Every icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    /// Screenshot (camera).
    Shot,
    /// GIF (loop).
    Gif,
    /// Video (camera).
    Video,
    /// Pin on screen.
    Pin,
    /// Region (selection corners).
    Region,
    /// Window.
    Window,
    /// Whole screen (monitor).
    Screen,
    /// Colour picker (drop).
    Color,
    /// Ruler.
    Ruler,
    /// Close / quit (cross).
    Close,
    /// Capture for an agent (corners around a dot).
    AgentShot,
    /// Annotate (pencil).
    Pencil,
    /// Bundle (stacked sheets).
    Bundle,
    /// Profile (person).
    Person,
    /// My captures (picture).
    Gallery,
    /// Settings (sliders).
    Sliders,
    /// Agents on / off (power).
    Power,
    /// Connect an agent (plug).
    Plug,
    /// Check for updates (circular arrow).
    Refresh,
}

/// The stroke path of `g` on a 20 x 20 grid at `(ox, oy)`, `u` px a unit.
#[must_use]
pub fn path(g: Glyph, ox: f32, oy: f32, u: f32) -> Option<Path> {
    let p = |x: f32, y: f32| (ox + x * u, oy + y * u);
    let mut pb = PathBuilder::new();
    let rect = |pb: &mut PathBuilder, x0: f32, y0: f32, x1: f32, y1: f32| {
        let (a, b) = (p(x0, y0), p(x1, y1));
        if let Some(rc) = SkRect::from_ltrb(a.0, a.1, b.0, b.1) {
            pb.push_rect(rc);
        }
    };
    let line = |pb: &mut PathBuilder, x0: f32, y0: f32, x1: f32, y1: f32| {
        let (a, b) = (p(x0, y0), p(x1, y1));
        pb.move_to(a.0, a.1);
        pb.line_to(b.0, b.1);
    };
    let circle = |pb: &mut PathBuilder, x: f32, y: f32, rad: f32| {
        let c = p(x, y);
        pb.push_circle(c.0, c.1, rad * u);
    };
    match g {
        Glyph::Shot => {
            rect(&mut pb, 2.0, 6.0, 18.0, 17.0);
            line(&mut pb, 7.0, 6.0, 8.5, 3.5);
            line(&mut pb, 8.5, 3.5, 11.5, 3.5);
            line(&mut pb, 11.5, 3.5, 13.0, 6.0);
            circle(&mut pb, 10.0, 11.5, 3.2);
        }
        Glyph::Gif => {
            // A loop: an animation that repeats.
            let c = p(10.0, 10.0);
            pb.push_circle(c.0, c.1, 6.5 * u);
            pb.move_to(p(8.5, 7.0).0, p(8.5, 7.0).1);
            pb.line_to(p(13.0, 10.0).0, p(13.0, 10.0).1);
            pb.line_to(p(8.5, 13.0).0, p(8.5, 13.0).1);
            pb.close();
            line(&mut pb, 15.0, 2.0, 18.0, 4.5);
            line(&mut pb, 18.0, 4.5, 15.5, 6.5);
        }
        Glyph::Video => {
            rect(&mut pb, 2.0, 5.0, 13.0, 15.0);
            pb.move_to(p(13.0, 8.5).0, p(13.0, 8.5).1);
            pb.line_to(p(18.0, 6.0).0, p(18.0, 6.0).1);
            pb.line_to(p(18.0, 14.0).0, p(18.0, 14.0).1);
            pb.line_to(p(13.0, 11.5).0, p(13.0, 11.5).1);
        }
        Glyph::Pin => {
            // A push pin.
            line(&mut pb, 6.5, 2.5, 13.5, 2.5);
            line(&mut pb, 8.0, 2.5, 8.0, 8.5);
            line(&mut pb, 12.0, 2.5, 12.0, 8.5);
            line(&mut pb, 5.0, 10.5, 15.0, 10.5);
            line(&mut pb, 8.0, 8.5, 5.0, 10.5);
            line(&mut pb, 12.0, 8.5, 15.0, 10.5);
            line(&mut pb, 10.0, 10.5, 10.0, 17.5);
        }
        Glyph::Region => {
            // Corner marks of a selection.
            for (x, y, dx, dy) in [
                (2.0, 4.0, 1.0, 1.0),
                (18.0, 4.0, -1.0, 1.0),
                (2.0, 16.0, 1.0, -1.0),
                (18.0, 16.0, -1.0, -1.0),
            ] {
                line(&mut pb, x, y, x + 4.0 * dx, y);
                line(&mut pb, x, y, x, y + 3.5 * dy);
            }
        }
        Glyph::Window => {
            rect(&mut pb, 2.0, 3.5, 18.0, 16.5);
            line(&mut pb, 2.0, 7.0, 18.0, 7.0);
        }
        Glyph::Screen => {
            rect(&mut pb, 2.0, 3.0, 18.0, 13.5);
            line(&mut pb, 10.0, 13.5, 10.0, 17.0);
            line(&mut pb, 6.5, 17.0, 13.5, 17.0);
        }
        Glyph::Color => {
            // A drop.
            pb.move_to(p(10.0, 2.5).0, p(10.0, 2.5).1);
            pb.cubic_to(
                p(10.0, 2.5).0,
                p(10.0, 2.5).1,
                p(4.5, 9.5).0,
                p(4.5, 9.5).1,
                p(4.5, 12.0).0,
                p(4.5, 12.0).1,
            );
            pb.cubic_to(
                p(4.5, 15.5).0,
                p(4.5, 15.5).1,
                p(7.0, 17.5).0,
                p(7.0, 17.5).1,
                p(10.0, 17.5).0,
                p(10.0, 17.5).1,
            );
            pb.cubic_to(
                p(13.0, 17.5).0,
                p(13.0, 17.5).1,
                p(15.5, 15.5).0,
                p(15.5, 15.5).1,
                p(15.5, 12.0).0,
                p(15.5, 12.0).1,
            );
            pb.cubic_to(
                p(15.5, 9.5).0,
                p(15.5, 9.5).1,
                p(10.0, 2.5).0,
                p(10.0, 2.5).1,
                p(10.0, 2.5).0,
                p(10.0, 2.5).1,
            );
            pb.close();
        }
        Glyph::Ruler => {
            rect(&mut pb, 1.5, 7.0, 18.5, 13.0);
            for x in [4.5, 7.5, 10.5, 13.5, 16.5] {
                let len = if (x - 10.5f32).abs() < 0.1 { 3.5 } else { 2.0 };
                line(&mut pb, x, 7.0, x, 7.0 + len);
            }
        }
        Glyph::Close => {
            line(&mut pb, 5.0, 5.0, 15.0, 15.0);
            line(&mut pb, 15.0, 5.0, 5.0, 15.0);
        }
        Glyph::AgentShot => {
            for (x, y, dx, dy) in [
                (2.0, 3.0, 1.0, 1.0),
                (18.0, 3.0, -1.0, 1.0),
                (2.0, 17.0, 1.0, -1.0),
                (18.0, 17.0, -1.0, -1.0),
            ] {
                line(&mut pb, x, y, x + 4.0 * dx, y);
                line(&mut pb, x, y, x, y + 3.5 * dy);
            }
            rect(&mut pb, 6.5, 7.0, 13.5, 13.5);
            line(&mut pb, 10.0, 7.0, 10.0, 5.0);
            circle(&mut pb, 8.6, 10.2, 0.6);
            circle(&mut pb, 11.4, 10.2, 0.6);
        }
        Glyph::Pencil => {
            line(&mut pb, 4.0, 16.0, 5.0, 12.0);
            line(&mut pb, 5.0, 12.0, 13.5, 3.5);
            line(&mut pb, 13.5, 3.5, 16.5, 6.5);
            line(&mut pb, 16.5, 6.5, 8.0, 15.0);
            line(&mut pb, 8.0, 15.0, 4.0, 16.0);
            line(&mut pb, 11.5, 5.5, 14.5, 8.5);
        }
        Glyph::Bundle => {
            rect(&mut pb, 5.0, 6.0, 17.0, 17.0);
            line(&mut pb, 3.0, 14.0, 3.0, 4.0);
            line(&mut pb, 3.0, 4.0, 14.0, 4.0);
        }
        Glyph::Person => {
            circle(&mut pb, 10.0, 6.5, 3.5);
            pb.move_to(p(3.5, 17.5).0, p(3.5, 17.5).1);
            pb.cubic_to(
                p(3.5, 12.0).0,
                p(3.5, 12.0).1,
                p(16.5, 12.0).0,
                p(16.5, 12.0).1,
                p(16.5, 17.5).0,
                p(16.5, 17.5).1,
            );
        }
        Glyph::Gallery => {
            rect(&mut pb, 2.5, 3.5, 17.5, 16.5);
            circle(&mut pb, 7.0, 8.0, 1.5);
            line(&mut pb, 2.5, 14.0, 7.5, 10.5);
            line(&mut pb, 7.5, 10.5, 11.0, 13.0);
            line(&mut pb, 11.0, 13.0, 14.0, 10.0);
            line(&mut pb, 14.0, 10.0, 17.5, 13.0);
        }
        Glyph::Sliders => {
            for (y, k) in [(5.0, 12.0), (10.0, 6.0), (15.0, 14.0)] {
                line(&mut pb, 3.0, y, 17.0, y);
                circle(&mut pb, k, y, 1.8);
            }
        }
        Glyph::Power => {
            line(&mut pb, 10.0, 2.5, 10.0, 9.5);
            pb.move_to(p(6.0, 5.5).0, p(6.0, 5.5).1);
            pb.cubic_to(
                p(1.5, 9.0).0,
                p(1.5, 9.0).1,
                p(3.5, 17.5).0,
                p(3.5, 17.5).1,
                p(10.0, 17.5).0,
                p(10.0, 17.5).1,
            );
            pb.cubic_to(
                p(16.5, 17.5).0,
                p(16.5, 17.5).1,
                p(18.5, 9.0).0,
                p(18.5, 9.0).1,
                p(14.0, 5.5).0,
                p(14.0, 5.5).1,
            );
        }
        Glyph::Plug => {
            line(&mut pb, 7.5, 2.5, 7.5, 6.0);
            line(&mut pb, 12.5, 2.5, 12.5, 6.0);
            rect(&mut pb, 5.0, 6.0, 15.0, 11.0);
            line(&mut pb, 10.0, 11.0, 10.0, 14.0);
            pb.move_to(p(10.0, 14.0).0, p(10.0, 14.0).1);
            pb.cubic_to(
                p(10.0, 17.5).0,
                p(10.0, 17.5).1,
                p(5.0, 15.5).0,
                p(5.0, 15.5).1,
                p(4.0, 18.0).0,
                p(4.0, 18.0).1,
            );
        }
        Glyph::Refresh => {
            pb.move_to(p(16.0, 10.0).0, p(16.0, 10.0).1);
            pb.cubic_to(
                p(16.0, 16.5).0,
                p(16.0, 16.5).1,
                p(5.0, 17.5).0,
                p(5.0, 17.5).1,
                p(4.0, 10.5).0,
                p(4.0, 10.5).1,
            );
            pb.move_to(p(4.0, 10.0).0, p(4.0, 10.0).1);
            pb.cubic_to(
                p(4.0, 3.5).0,
                p(4.0, 3.5).1,
                p(14.0, 2.5).0,
                p(14.0, 2.5).1,
                p(16.0, 7.0).0,
                p(16.0, 7.0).1,
            );
            line(&mut pb, 16.0, 7.0, 16.5, 3.0);
            line(&mut pb, 16.0, 7.0, 12.0, 6.5);
        }
    }
    pb.finish()
}

/// Stroke `g` into `pm`, centred in `r = (x0, y0, x1, y1)`, scale `u`.
pub fn stroke_into(
    pm: &mut tiny_skia::PixmapMut<'_>,
    g: Glyph,
    r: (f32, f32, f32, f32),
    u: f32,
    rgba: [u8; 4],
) {
    let ox = f32::midpoint(r.0, r.2) - 10.0 * u;
    let oy = f32::midpoint(r.1, r.3) - 10.0 * u;
    let Some(path) = path(g, ox, oy, u) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);
    paint.anti_alias = true;
    let stroke = Stroke {
        width: 1.7 * u,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
}

/// `g` as straight (not premultiplied) RGBA, `size` x `size` px, for a
/// menu item.
#[must_use]
pub fn rgba(g: Glyph, size: u32, color: [u8; 3]) -> Vec<u8> {
    let Some(mut pm) = Pixmap::new(size, size) else {
        return vec![0; (size * size * 4) as usize];
    };
    let s = size as f32;
    // A little margin: the 20-unit grid fills 18/20 of the square.
    stroke_into(
        &mut pm.as_mut(),
        g,
        (0.0, 0.0, s, s),
        s / 22.0,
        [color[0], color[1], color[2], 255],
    );
    pm.pixels()
        .iter()
        .flat_map(|c| {
            let c = c.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect()
}
