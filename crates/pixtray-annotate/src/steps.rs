//! Numbered step export (A6): manifest annotations and the Markdown copy.

use pixtray_bundle::{Annotation, BoxI, PointI};

use crate::model::{Document, Pt, RectF, Shape};
use crate::transform;

#[allow(clippy::cast_possible_truncation)]
fn pi(p: Pt) -> PointI {
    PointI {
        x: p.x.round() as i32,
        y: p.y.round() as i32,
    }
}

#[allow(clippy::cast_possible_truncation)]
fn bi(r: &RectF) -> BoxI {
    BoxI {
        x: r.x.round() as i32,
        y: r.y.round() as i32,
        w: r.w.round() as i32,
        h: r.h.round() as i32,
    }
}

/// Every step marker as a manifest annotation, sorted by number.
/// Image coordinates follow the output transform (crop, rotate, resize);
/// screen coordinates are source pixels offset by the capture origin.
#[allow(clippy::cast_precision_loss)]
pub fn annotations(doc: &Document) -> Vec<Annotation> {
    let (ox, oy) = (doc.source.origin.0 as f32, doc.source.origin.1 as f32);
    let mut out: Vec<Annotation> = doc
        .objects
        .iter()
        .filter_map(|o| match &o.shape {
            Shape::Step {
                n,
                at,
                bbox,
                comment,
            } => Some(Annotation {
                n: *n,
                kind: "step".into(),
                point: pi(transform::map_point(doc, *at)),
                bbox: bbox.as_ref().map(|b| bi(&transform::map_rect(doc, b))),
                screen_point: pi(Pt::new(at.x + ox, at.y + oy)),
                screen_bbox: bbox.map(|b| bi(&RectF::new(b.x + ox, b.y + oy, b.w, b.h))),
                comment: comment.clone(),
                color: o.style.color.to_hex(),
            }),
            _ => None,
        })
        .collect();
    out.sort_by_key(|a| a.n);
    out
}

/// Markdown list for the clipboard:
/// `1. (x=120,y=340) The Login button does not respond.`
pub fn markdown(anns: &[Annotation]) -> String {
    use std::fmt::Write as _;
    anns.iter().fold(String::new(), |mut out, a| {
        let c = a.comment.as_deref().unwrap_or("").trim();
        let sep = if c.is_empty() { "" } else { " " };
        let _ = writeln!(out, "{}. (x={},y={}){sep}{c}", a.n, a.point.x, a.point.y);
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Style, Transform};

    fn doc_with_step() -> Document {
        let mut d = Document::new(400, 300);
        d.source.origin = (-1920, 100);
        let o = d.make(
            Shape::Step {
                n: 1,
                at: Pt::new(120.0, 140.0),
                bbox: Some(RectF::new(100.0, 120.0, 40.0, 40.0)),
                comment: Some("The Login button does not respond.".into()),
            },
            Style::default(),
        );
        d.objects.push(o);
        d
    }

    #[test]
    fn coordinates_exact_after_crop_and_resize() {
        let mut d = doc_with_step();
        d.transform = Transform {
            crop: Some(RectF::new(100.0, 100.0, 200.0, 100.0)),
            resize: Some((100, 50)),
            ..Transform::default()
        };
        let a = &annotations(&d)[0];
        assert_eq!(a.point, PointI { x: 10, y: 20 });
        assert_eq!(
            a.bbox,
            Some(BoxI {
                x: 0,
                y: 10,
                w: 20,
                h: 20
            })
        );
        // Screen coordinates ignore the output transform.
        assert_eq!(a.screen_point, PointI { x: -1800, y: 240 });
    }

    #[test]
    fn markdown_lines() {
        let d = doc_with_step();
        assert_eq!(
            markdown(&annotations(&d)),
            "1. (x=120,y=140) The Login button does not respond.\n"
        );
    }
}
