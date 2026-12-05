//! The single rendering engine (A1): tiny-skia for vectors, the effect
//! kernels for destructive areas, cosmic-text for labels. The editor
//! preview and the export both call [`render`], so they match to the pixel.

use tiny_skia::{
    BlendMode, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform as Tf,
};

use crate::model::{ArrowStyle, Color, Document, Object, Pt, RectF, Shape, Style};
use crate::{Error, Image, effects, geom, text, transform};

/// Render the document over `source` and apply the output transform.
pub fn render(doc: &Document, source: &Image) -> Result<Image, Error> {
    let pm = render_layers(doc, source)?;
    let out = transform::apply(&pm, &doc.transform)?;
    Ok(Image::from_pixmap(&out))
}

/// Render objects over the source without the output transform (the
/// editor draws this, then shows the crop frame on top).
pub fn render_layers(doc: &Document, source: &Image) -> Result<Pixmap, Error> {
    if source.w != doc.source.w || source.h != doc.source.h {
        return Err(Error::Doc(format!(
            "source is {}x{}, document expects {}x{}",
            source.w, source.h, doc.source.w, doc.source.h
        )));
    }
    let mut pm = source.to_pixmap()?;
    for obj in doc.paint_order() {
        draw_object(&mut pm, obj);
    }
    Ok(pm)
}

/// Badge radius of a step marker for a style.
pub fn step_radius(style: &Style) -> f32 {
    (style.width * 3.0 + 10.0).max(12.0)
}

fn paint(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c.r, c.g, c.b, c.a);
    p.anti_alias = true;
    p
}

fn stroke(width: f32) -> Stroke {
    Stroke {
        width: width.max(0.5),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    }
}

fn rect(r: &RectF) -> Option<tiny_skia::Rect> {
    tiny_skia::Rect::from_xywh(r.x, r.y, r.w.max(0.5), r.h.max(0.5))
}

fn rounded_rect(r: &RectF, radius: f32) -> Option<tiny_skia::Path> {
    let rad = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
    if rad <= 0.0 {
        return rect(r).map(PathBuilder::from_rect);
    }
    let (l, t, rr, b) = (r.x, r.y, r.right(), r.bottom());
    let mut pb = PathBuilder::new();
    pb.move_to(l + rad, t);
    pb.line_to(rr - rad, t);
    pb.quad_to(rr, t, rr, t + rad);
    pb.line_to(rr, b - rad);
    pb.quad_to(rr, b, rr - rad, b);
    pb.line_to(l + rad, b);
    pb.quad_to(l, b, l, b - rad);
    pb.line_to(l, t + rad);
    pb.quad_to(l, t, l + rad, t);
    pb.close();
    pb.finish()
}

fn smooth_path(points: &[Pt]) -> Option<tiny_skia::Path> {
    let first = points.first()?;
    let mut pb = PathBuilder::new();
    pb.move_to(first.x, first.y);
    if points.len() == 1 {
        // A dot: zero-length segment drawn with round caps.
        pb.line_to(first.x + 0.01, first.y);
    } else {
        for (c1, c2, p) in geom::catmull_rom(points) {
            pb.cubic_to(c1.x, c1.y, c2.x, c2.y, p.x, p.y);
        }
    }
    pb.finish()
}

/// Draw one object onto `pm` (the editor uses it for live previews in
/// view coordinates).
pub fn draw_object(pm: &mut Pixmap, obj: &Object) {
    let st = &obj.style;
    match &obj.shape {
        Shape::Stroke { points, pressure } => draw_pen(pm, points, pressure, st),
        Shape::Highlighter { points } => {
            if let Some(path) = smooth_path(points) {
                let mut p = paint(st.color.with_alpha(st.color.a.min(140)));
                p.blend_mode = BlendMode::Multiply;
                pm.stroke_path(&path, &p, &stroke(st.width), Tf::identity(), None);
            }
        }
        Shape::Rect { rect: r, radius } => {
            if let Some(path) = rounded_rect(r, *radius) {
                if let Some(f) = st.fill {
                    pm.fill_path(&path, &paint(f), FillRule::Winding, Tf::identity(), None);
                }
                pm.stroke_path(
                    &path,
                    &paint(st.color),
                    &stroke(st.width),
                    Tf::identity(),
                    None,
                );
            }
        }
        Shape::Ellipse { rect: r } => {
            if let Some(path) = rect(r).and_then(PathBuilder::from_oval) {
                if let Some(f) = st.fill {
                    pm.fill_path(&path, &paint(f), FillRule::Winding, Tf::identity(), None);
                }
                pm.stroke_path(
                    &path,
                    &paint(st.color),
                    &stroke(st.width),
                    Tf::identity(),
                    None,
                );
            }
        }
        Shape::Line { from, to } => {
            let mut pb = PathBuilder::new();
            pb.move_to(from.x, from.y);
            pb.line_to(to.x, to.y);
            if let Some(path) = pb.finish() {
                pm.stroke_path(
                    &path,
                    &paint(st.color),
                    &stroke(st.width),
                    Tf::identity(),
                    None,
                );
            }
        }
        Shape::Arrow {
            from,
            to,
            head,
            bend,
        } => draw_arrow(pm, *from, *to, *head, *bend, st),
        Shape::Text {
            at,
            text: t,
            size,
            bold,
            bubble,
            outline,
            tail,
        } => draw_text(pm, *at, t, *size, *bold, *bubble, *outline, *tail, st),
        Shape::Blur { rect: r, sigma } => {
            let (w, h) = (pm.width(), pm.height());
            if let Some(a) = effects::clip_rect(r.x, r.y, r.w, r.h, w, h) {
                effects::blur(pm.data_mut(), w, a, *sigma);
            }
        }
        Shape::Pixelate { rect: r, block } => {
            let (w, h) = (pm.width(), pm.height());
            if let Some(a) = effects::clip_rect(r.x, r.y, r.w, r.h, w, h) {
                effects::pixelate(pm.data_mut(), w, a, *block);
            }
        }
        Shape::Redact { rect: r } => {
            let (w, h) = (pm.width(), pm.height());
            if let Some(a) = effects::clip_rect(r.x, r.y, r.w, r.h, w, h) {
                effects::redact(pm.data_mut(), w, a, [st.color.r, st.color.g, st.color.b]);
            }
        }
        Shape::Step {
            n,
            at,
            bbox,
            comment: _,
        } => draw_step(pm, *n, *at, bbox.as_ref(), st),
        Shape::Spotlight { rect: r, dim } => draw_spotlight(pm, r, *dim),
        Shape::Magnifier { rect: r, at, zoom } => draw_magnifier(pm, r, *at, *zoom, st),
    }
}

/// A8: darken everything outside `r`.
fn draw_spotlight(pm: &mut Pixmap, r: &RectF, dim: f32) {
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let mut pb = PathBuilder::new();
    if let (Some(all), Some(hole)) = (
        tiny_skia::Rect::from_xywh(0.0, 0.0, w, h),
        tiny_skia::Rect::from_xywh(
            r.x.min(r.x + r.w),
            r.y.min(r.y + r.h),
            r.w.abs().max(1.0),
            r.h.abs().max(1.0),
        ),
    ) {
        pb.push_rect(all);
        pb.push_rect(hole);
    }
    if let Some(path) = pb.finish() {
        let mut p = Paint::default();
        p.set_color_rgba8(0, 0, 0, (dim.clamp(0.1, 0.9) * 255.0).round() as u8);
        p.anti_alias = true;
        pm.fill_path(&path, &p, FillRule::EvenOdd, Tf::identity(), None);
    }
}

/// A8: a round lens at `at` showing `r` enlarged `zoom` times, with a
/// thin frame on the source area.
fn draw_magnifier(pm: &mut Pixmap, r: &RectF, at: Pt, zoom: f32, st: &Style) {
    let zoom = zoom.clamp(2.0, 4.0);
    let rad = crate::model::lens_radius(r, zoom);
    if rad < 1.0 {
        return;
    }
    let snapshot = pm.clone();
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let Some(circle) = PathBuilder::from_circle(at.x, at.y, rad) else {
        return;
    };
    if let Some(mut mask) = tiny_skia::Mask::new(pm.width(), pm.height()) {
        mask.fill_path(&circle, FillRule::Winding, true, Tf::identity());
        pm.draw_pixmap(
            0,
            0,
            snapshot.as_ref(),
            &tiny_skia::PixmapPaint {
                quality: tiny_skia::FilterQuality::Bicubic,
                ..tiny_skia::PixmapPaint::default()
            },
            Tf::from_row(zoom, 0.0, 0.0, zoom, at.x - cx * zoom, at.y - cy * zoom),
            Some(&mask),
        );
    }
    let p = paint(st.color);
    pm.stroke_path(
        &circle,
        &p,
        &stroke(st.width.max(2.0)),
        Tf::identity(),
        None,
    );
    if let Some(src) = rect(r) {
        let path = PathBuilder::from_rect(src);
        pm.stroke_path(
            &path,
            &p,
            &stroke((st.width / 2.0).max(1.5)),
            Tf::identity(),
            None,
        );
    }
}

/// Pen: one smoothed path at constant width, or per-segment widths when
/// the stylus reported pressure.
fn draw_pen(pm: &mut Pixmap, points: &[Pt], pressure: &[f32], st: &Style) {
    let p = paint(st.color);
    let varied = pressure.len() == points.len()
        && pressure
            .iter()
            .any(|v| (v - pressure.first().copied().unwrap_or(1.0)).abs() > 0.02);
    if !varied {
        if let Some(path) = smooth_path(points) {
            pm.stroke_path(&path, &p, &stroke(st.width), Tf::identity(), None);
        }
        return;
    }
    for (i, seg) in points.windows(2).enumerate() {
        let pr = f32::midpoint(pressure[i], pressure[i + 1]).clamp(0.1, 1.0);
        let mut pb = PathBuilder::new();
        pb.move_to(seg[0].x, seg[0].y);
        pb.line_to(seg[1].x, seg[1].y);
        if let Some(path) = pb.finish() {
            pm.stroke_path(&path, &p, &stroke(st.width * pr), Tf::identity(), None);
        }
    }
}

fn draw_arrow(pm: &mut Pixmap, from: Pt, to: Pt, style: ArrowStyle, bend: f32, st: &Style) {
    let len = from.dist(to);
    if len < 1.0 {
        return;
    }
    // Control point for curved arrows: midpoint pushed along the normal.
    let (dx, dy) = ((to.x - from.x) / len, (to.y - from.y) / len);
    let ctrl = Pt::new(
        f32::midpoint(from.x, to.x) - dy * bend,
        f32::midpoint(from.y, to.y) + dx * bend,
    );
    // Head direction: tangent at the tip.
    let (hx, hy) = if bend == 0.0 {
        (dx, dy)
    } else {
        let d = ctrl.dist(to).max(0.001);
        ((to.x - ctrl.x) / d, (to.y - ctrl.y) / d)
    };
    let head = (st.width * 3.5 + 8.0).min(len * 0.6);
    let half = head * 0.55;
    let base = Pt::new(to.x - hx * head, to.y - hy * head);
    let left = Pt::new(base.x - hy * half, base.y + hx * half);
    let right = Pt::new(base.x + hy * half, base.y - hx * half);

    // Shaft stops at the head base for filled heads so the tip stays sharp.
    let shaft_end = if style == ArrowStyle::Filled {
        Pt::new(to.x - hx * head * 0.8, to.y - hy * head * 0.8)
    } else {
        to
    };
    let mut pb = PathBuilder::new();
    pb.move_to(from.x, from.y);
    if bend == 0.0 {
        pb.line_to(shaft_end.x, shaft_end.y);
    } else {
        pb.quad_to(ctrl.x, ctrl.y, shaft_end.x, shaft_end.y);
    }
    let p = paint(st.color);
    if let Some(path) = pb.finish() {
        pm.stroke_path(&path, &p, &stroke(st.width), Tf::identity(), None);
    }
    let mut hb = PathBuilder::new();
    match style {
        ArrowStyle::Filled => {
            hb.move_to(to.x, to.y);
            hb.line_to(left.x, left.y);
            hb.line_to(right.x, right.y);
            hb.close();
            if let Some(path) = hb.finish() {
                pm.fill_path(&path, &p, FillRule::Winding, Tf::identity(), None);
            }
        }
        ArrowStyle::Outline => {
            hb.move_to(left.x, left.y);
            hb.line_to(to.x, to.y);
            hb.line_to(right.x, right.y);
            if let Some(path) = hb.finish() {
                pm.stroke_path(&path, &p, &stroke(st.width), Tf::identity(), None);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    pm: &mut Pixmap,
    at: Pt,
    t: &str,
    size: f32,
    bold: bool,
    bubble: Option<Color>,
    outline: Option<Color>,
    tail: Option<Pt>,
    st: &Style,
) {
    let (tw, th) = text::measure(t, size, bold);
    let pad = size * 0.4;
    let box_r = RectF::new(at.x - pad, at.y - pad, tw + 2.0 * pad, th + 2.0 * pad);
    if let Some(bg) = bubble {
        let bp = paint(bg);
        if let Some(tip) = tail {
            // Callout pointer: triangle from the bubble centre edge to `tip`.
            let c = Pt::new(box_r.x + box_r.w / 2.0, box_r.y + box_r.h / 2.0);
            let (dx, dy) = (tip.x - c.x, tip.y - c.y);
            let d = dx.hypot(dy).max(0.001);
            let w = (box_r.w.min(box_r.h) * 0.25).max(6.0);
            let (nx, ny) = (-dy / d * w, dx / d * w);
            let mut pb = PathBuilder::new();
            pb.move_to(c.x + nx, c.y + ny);
            pb.line_to(tip.x, tip.y);
            pb.line_to(c.x - nx, c.y - ny);
            pb.close();
            if let Some(path) = pb.finish() {
                pm.fill_path(&path, &bp, FillRule::Winding, Tf::identity(), None);
            }
        }
        if let Some(path) = rounded_rect(&box_r, pad) {
            pm.fill_path(&path, &bp, FillRule::Winding, Tf::identity(), None);
        }
    } else if let Some(tip) = tail {
        // Callout without bubble: a thin leader line.
        let mut pb = PathBuilder::new();
        pb.move_to(box_r.x + box_r.w / 2.0, box_r.bottom());
        pb.line_to(tip.x, tip.y);
        if let Some(path) = pb.finish() {
            pm.stroke_path(&path, &paint(st.color), &stroke(2.0), Tf::identity(), None);
        }
    }
    let (w, h) = (pm.width(), pm.height());
    if let Some(o) = outline {
        let r = (size / 14.0).max(1.0);
        for (ox, oy) in [
            (-r, 0.0),
            (r, 0.0),
            (0.0, -r),
            (0.0, r),
            (-r, -r),
            (r, r),
            (-r, r),
            (r, -r),
        ] {
            text::draw(
                pm.data_mut(),
                w,
                h,
                at.x + ox,
                at.y + oy,
                t,
                size,
                bold,
                [o.r, o.g, o.b, o.a],
            );
        }
    }
    let c = st.color;
    text::draw(
        pm.data_mut(),
        w,
        h,
        at.x,
        at.y,
        t,
        size,
        bold,
        [c.r, c.g, c.b, c.a],
    );
}

fn draw_step(pm: &mut Pixmap, n: u32, at: Pt, bbox: Option<&RectF>, st: &Style) {
    let p = paint(st.color);
    if let Some(b) = bbox
        && let Some(r) = rect(b)
    {
        let path = PathBuilder::from_rect(r);
        pm.stroke_path(&path, &p, &stroke(st.width.max(2.0)), Tf::identity(), None);
    }
    let r = step_radius(st);
    if let Some(circle) = PathBuilder::from_circle(at.x, at.y, r) {
        pm.fill_path(&circle, &p, FillRule::Winding, Tf::identity(), None);
        let ring = paint(Color::WHITE);
        pm.stroke_path(
            &circle,
            &ring,
            &stroke((r / 8.0).max(1.5)),
            Tf::identity(),
            None,
        );
    }
    let label = n.to_string();
    let size = r * 1.1;
    let (tw, th) = text::measure(&label, size, true);
    let fg = contrast_text(st.color);
    let (w, h) = (pm.width(), pm.height());
    text::draw(
        pm.data_mut(),
        w,
        h,
        at.x - tw / 2.0,
        at.y - th / 2.0,
        &label,
        size,
        true,
        [fg.r, fg.g, fg.b, 255],
    );
}

/// Black or white, whichever reads better on `bg`.
fn contrast_text(bg: Color) -> Color {
    let l = 0.299 * f32::from(bg.r) + 0.587 * f32::from(bg.g) + 0.114 * f32::from(bg.b);
    if l > 160.0 {
        Color::BLACK
    } else {
        Color::WHITE
    }
}
