//! Geometry helpers shared by rendering and the editor: smoothing,
//! constraints (Shift), hit-testing, bounds and the partial eraser.

use crate::model::{Object, Pt, RectF, Shape};

/// Snap the segment `a -> b` to the nearest multiple of `step_deg`
/// (Shift + line/arrow: 15 degrees).
pub fn snap_angle(a: Pt, b: Pt, step_deg: f32) -> Pt {
    let len = a.dist(b);
    if len == 0.0 {
        return b;
    }
    let step = step_deg.to_radians();
    let ang = (b.y - a.y).atan2(b.x - a.x);
    let snapped = (ang / step).round() * step;
    Pt::new(a.x + len * snapped.cos(), a.y + len * snapped.sin())
}

/// Shift + rect/ellipse: make the drag a square keeping the drag direction.
pub fn constrain_square(a: Pt, b: Pt) -> Pt {
    let s = (b.x - a.x).abs().max((b.y - a.y).abs());
    Pt::new(a.x + s.copysign(b.x - a.x), a.y + s.copysign(b.y - a.y))
}

/// Catmull-Rom spline through `pts` as cubic Bezier segments:
/// `(c1, c2, end)` per segment, starting at `pts[0]`.
pub fn catmull_rom(pts: &[Pt]) -> Vec<(Pt, Pt, Pt)> {
    let n = pts.len();
    if n < 2 {
        return Vec::new();
    }
    let at = |i: isize| -> Pt {
        let j = i.clamp(0, n as isize - 1);
        pts[usize::try_from(j).unwrap_or(0)]
    };
    let mut out = Vec::with_capacity(n - 1);
    for i in 0..n - 1 {
        let i = i as isize;
        let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        let c1 = Pt::new(p1.x + (p2.x - p0.x) / 6.0, p1.y + (p2.y - p0.y) / 6.0);
        let c2 = Pt::new(p2.x - (p3.x - p1.x) / 6.0, p2.y - (p3.y - p1.y) / 6.0);
        out.push((c1, c2, p2));
    }
    out
}

/// Drop input points closer than `min_dist` to the previous kept point
/// (mouse jitter), always keeping the last point.
pub fn simplify(points: &[Pt], min_dist: f32) -> Vec<Pt> {
    let mut out: Vec<Pt> = Vec::with_capacity(points.len());
    for (i, p) in points.iter().enumerate() {
        let last = i + 1 == points.len();
        match out.last() {
            Some(q) if q.dist(*p) < min_dist && !last => {}
            _ => out.push(*p),
        }
    }
    out
}

/// Distance from `p` to segment `a-b`.
pub fn dist_to_segment(p: Pt, a: Pt, b: Pt) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    if len2 == 0.0 {
        return p.dist(a);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0);
    p.dist(Pt::new(a.x + t * dx, a.y + t * dy))
}

/// Bounding box of an object in source pixels (text measured with the
/// real font engine so selection matches what is drawn).
pub fn bounds(obj: &Object) -> RectF {
    let pad = obj.style.width / 2.0;
    match &obj.shape {
        Shape::Stroke { points, .. } | Shape::Highlighter { points } => {
            RectF::bounding(points).inflate(pad)
        }
        Shape::Rect { rect, .. } | Shape::Ellipse { rect } => rect.inflate(pad),
        Shape::Blur { rect, .. }
        | Shape::Pixelate { rect, .. }
        | Shape::Redact { rect }
        | Shape::Spotlight { rect, .. } => *rect,
        Shape::Magnifier { rect, at, zoom } => {
            let r = crate::model::lens_radius(rect, *zoom) + pad;
            let lens = RectF::new(at.x - r, at.y - r, 2.0 * r, 2.0 * r);
            let x = rect.x.min(lens.x);
            let y = rect.y.min(lens.y);
            RectF::new(
                x,
                y,
                (rect.right()).max(lens.right()) - x,
                (rect.bottom()).max(lens.bottom()) - y,
            )
        }
        Shape::Line { from, to } | Shape::Arrow { from, to, .. } => {
            RectF::from_points(*from, *to).inflate(pad + obj.style.width * 2.0)
        }
        Shape::Text {
            at,
            text,
            size,
            bold,
            tail,
            ..
        } => {
            let (w, h) = crate::text::measure(text, *size, *bold);
            let pad = size * 0.4;
            let mut r = RectF::new(at.x - pad, at.y - pad, w + 2.0 * pad, h + 2.0 * pad);
            if let Some(t) = tail {
                r = r.union(&RectF::new(t.x, t.y, 0.0, 0.0));
            }
            r
        }
        Shape::Step { at, bbox, .. } => {
            let r = crate::render::step_radius(&obj.style);
            let badge = RectF::new(at.x - r, at.y - r, 2.0 * r, 2.0 * r);
            bbox.map_or(badge, |b| badge.union(&b))
        }
    }
}

/// Hit-test one object at `p` with `tol` pixels of tolerance.
pub fn hit(obj: &Object, p: Pt, tol: f32) -> bool {
    let w = obj.style.width / 2.0 + tol;
    match &obj.shape {
        Shape::Stroke { points, .. } | Shape::Highlighter { points } => {
            if points.len() == 1 {
                return points[0].dist(p) <= w;
            }
            points
                .windows(2)
                .any(|s| dist_to_segment(p, s[0], s[1]) <= w)
        }
        Shape::Line { from, to } | Shape::Arrow { from, to, .. } => {
            dist_to_segment(p, *from, *to) <= w + obj.style.width
        }
        Shape::Rect { rect, .. } | Shape::Ellipse { rect } => {
            if obj.style.fill.is_some() {
                rect.contains(p, w)
            } else {
                // Outline only: near any edge.
                rect.contains(p, w) && !rect.inflate(-w).contains(p, 0.0)
            }
        }
        _ => bounds(obj).contains(p, tol),
    }
}

/// Topmost object under `p`, if any.
pub fn hit_test(objects: &[&Object], p: Pt, tol: f32) -> Option<u64> {
    objects.iter().rev().find(|o| hit(o, p, tol)).map(|o| o.id)
}

/// Partial eraser (A2): split a polyline where it passes within `radius`
/// of `center`. Returns the surviving pieces (each with >= 2 points);
/// `None` when nothing was erased.
pub fn erase_partial(points: &[Pt], center: Pt, radius: f32) -> Option<Vec<Vec<Pt>>> {
    if !points.iter().any(|p| p.dist(center) <= radius) {
        return None;
    }
    let mut pieces = Vec::new();
    let mut cur: Vec<Pt> = Vec::new();
    for p in points {
        if p.dist(center) <= radius {
            if cur.len() >= 2 {
                pieces.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        } else {
            cur.push(*p);
        }
    }
    if cur.len() >= 2 {
        pieces.push(cur);
    }
    Some(pieces)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snaps_to_15_degrees() {
        let b = snap_angle(Pt::new(0.0, 0.0), Pt::new(100.0, 3.0), 15.0);
        assert!((b.y).abs() < 1e-3 && (b.x - 100.045).abs() < 0.1);
        let d = snap_angle(Pt::new(0.0, 0.0), Pt::new(50.0, 52.0), 15.0);
        assert!((d.x - d.y).abs() < 1e-3);
    }

    #[test]
    fn square_constraint_keeps_direction() {
        let b = constrain_square(Pt::new(10.0, 10.0), Pt::new(0.0, 40.0));
        assert_eq!(b, Pt::new(-20.0, 40.0));
    }

    #[test]
    fn catmull_rom_passes_through_points() {
        let pts = [Pt::new(0.0, 0.0), Pt::new(10.0, 5.0), Pt::new(20.0, 0.0)];
        let segs = catmull_rom(&pts);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].2, pts[1]);
        assert_eq!(segs[1].2, pts[2]);
    }

    #[test]
    fn partial_erase_splits_stroke() {
        let pts: Vec<Pt> = (0..10).map(|i| Pt::new(i as f32 * 10.0, 0.0)).collect();
        let pieces = erase_partial(&pts, Pt::new(45.0, 0.0), 6.0).expect("erased");
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0].last(), Some(&Pt::new(30.0, 0.0)));
        assert_eq!(pieces[1].first(), Some(&Pt::new(60.0, 0.0)));
        assert!(erase_partial(&pts, Pt::new(45.0, 50.0), 6.0).is_none());
    }

    #[test]
    fn simplify_drops_jitter() {
        let pts = [
            Pt::new(0.0, 0.0),
            Pt::new(0.5, 0.0),
            Pt::new(5.0, 0.0),
            Pt::new(5.2, 0.0),
        ];
        assert_eq!(simplify(&pts, 2.0).len(), 3);
    }
}
