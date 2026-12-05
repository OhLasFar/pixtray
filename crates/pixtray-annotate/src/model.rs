//! Vector document model (A1): `.pixtray.json` = source image reference
//! + ordered objects + a non-destructive output transform.
//!
//! All object coordinates live in **source image pixels** (physical
//! pixels of the capture, before crop/rotate/resize). The output
//! transform (A7) is applied last, so objects never need rewriting when
//! the user crops or resizes, and step coordinates (A6) are recomputed
//! from the transform on export.

use serde::{Deserialize, Serialize};

/// Document schema version written by this build.
pub const DOC_VERSION: u32 = 1;

/// Straight-alpha RGBA colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Color {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
    /// Alpha (255 = opaque).
    pub a: u8,
}

impl Color {
    /// Opaque colour.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// Colour with alpha.
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Same colour, new alpha.
    #[must_use]
    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    /// `#RRGGBB` / `#RRGGBBAA` parser (palette entries in config).
    pub fn parse_hex(s: &str) -> Option<Self> {
        let h = s.strip_prefix('#').unwrap_or(s);
        let byte = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok();
        match h.len() {
            6 => Some(Self::rgb(byte(0)?, byte(2)?, byte(4)?)),
            8 => Some(Self::rgba(byte(0)?, byte(2)?, byte(4)?, byte(6)?)),
            _ => None,
        }
    }

    /// `#RRGGBB` (alpha dropped when opaque).
    pub fn to_hex(self) -> String {
        if self.a == 255 {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.r, self.g, self.b, self.a)
        }
    }

    /// Red.
    pub const RED: Color = Color::rgb(0xE5, 0x39, 0x35);
    /// Black.
    pub const BLACK: Color = Color::rgb(0, 0, 0);
    /// White.
    pub const WHITE: Color = Color::rgb(255, 255, 255);
    /// Highlighter yellow.
    pub const YELLOW: Color = Color::rgb(0xFF, 0xEB, 0x3B);
}

/// The default 8-colour palette (A9).
pub const PALETTE: [Color; 8] = [
    Color::RED,
    Color::rgb(0xFB, 0x8C, 0x00),
    Color::YELLOW,
    Color::rgb(0x43, 0xA0, 0x47),
    Color::rgb(0x1E, 0x88, 0xE5),
    Color::rgb(0x8E, 0x24, 0xAA),
    Color::BLACK,
    Color::WHITE,
];

/// A point in source pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Pt {
    /// X.
    pub x: f32,
    /// Y.
    pub y: f32,
}

impl Pt {
    /// Build a point.
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// Euclidean distance.
    pub fn dist(self, o: Pt) -> f32 {
        (self.x - o.x).hypot(self.y - o.y)
    }
}

/// Axis-aligned rectangle in source pixels (`x,y` top-left, `w,h` >= 0).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct RectF {
    /// Left.
    pub x: f32,
    /// Top.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

impl RectF {
    /// Build a rect.
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// Normalized rect spanning two corner points (any drag direction).
    pub fn from_points(a: Pt, b: Pt) -> Self {
        Self {
            x: a.x.min(b.x),
            y: a.y.min(b.y),
            w: (a.x - b.x).abs(),
            h: (a.y - b.y).abs(),
        }
    }

    /// Right edge.
    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    /// Bottom edge.
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    /// Point inside, with `tol` pixels of slack.
    pub fn contains(&self, p: Pt, tol: f32) -> bool {
        p.x >= self.x - tol
            && p.x <= self.right() + tol
            && p.y >= self.y - tol
            && p.y <= self.bottom() + tol
    }

    /// Grow by `d` on every side.
    #[must_use]
    pub fn inflate(&self, d: f32) -> Self {
        Self::new(self.x - d, self.y - d, self.w + 2.0 * d, self.h + 2.0 * d)
    }

    /// Smallest rect covering both.
    #[must_use]
    pub fn union(&self, o: &RectF) -> Self {
        let x = self.x.min(o.x);
        let y = self.y.min(o.y);
        Self::new(
            x,
            y,
            self.right().max(o.right()) - x,
            self.bottom().max(o.bottom()) - y,
        )
    }

    /// Bounding box of points (empty rect at origin when none).
    pub fn bounding(points: &[Pt]) -> Self {
        let Some(first) = points.first() else {
            return Self::default();
        };
        points
            .iter()
            .fold(Self::new(first.x, first.y, 0.0, 0.0), |r, p| {
                r.union(&Self::new(p.x, p.y, 0.0, 0.0))
            })
    }
}

/// Arrow rendering style (A3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrowStyle {
    /// Filled triangular head.
    #[default]
    Filled,
    /// Open "V" head.
    Outline,
}

fn default_dim() -> f32 {
    0.6
}

fn default_zoom() -> f32 {
    2.0
}

/// Radius of a magnifier lens: half the enlarged area's longest side.
#[must_use]
pub fn lens_radius(rect: &RectF, zoom: f32) -> f32 {
    rect.w.abs().max(rect.h.abs()) * zoom.clamp(2.0, 4.0) / 2.0
}

/// Geometry of one object. Coordinates in source pixels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Shape {
    /// Freehand pen (A2), Catmull-Rom smoothed. `pressure` is optional
    /// per-point stylus pressure in 0..=1 (empty = constant width).
    Stroke {
        /// Raw input points.
        points: Vec<Pt>,
        /// Per-point pressure; empty when the device has none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pressure: Vec<f32>,
    },
    /// Semi-transparent multiply highlighter (A2).
    Highlighter {
        /// Input points.
        points: Vec<Pt>,
    },
    /// Rectangle, optional rounded corners (A3).
    Rect {
        /// Bounds.
        rect: RectF,
        /// Corner radius in pixels.
        #[serde(default)]
        radius: f32,
    },
    /// Ellipse inscribed in `rect` (A3).
    Ellipse {
        /// Bounds.
        rect: RectF,
    },
    /// Straight line (A3).
    Line {
        /// Start.
        from: Pt,
        /// End.
        to: Pt,
    },
    /// Arrow from `from` to `to` (head at `to`). `bend` > 0 curves it
    /// (pixels of sideways offset of the midpoint).
    Arrow {
        /// Tail.
        from: Pt,
        /// Tip.
        to: Pt,
        /// Head style (`head`, not `style`: the object style is
        /// flattened next to the shape fields).
        #[serde(default)]
        head: ArrowStyle,
        /// Curvature offset; 0 = straight.
        #[serde(default)]
        bend: f32,
    },
    /// Text label or callout (A4). `tail` turns it into a callout.
    Text {
        /// Top-left of the text box.
        at: Pt,
        /// UTF-8 text, `\n` for new lines.
        text: String,
        /// Font size in pixels.
        size: f32,
        /// Bold weight.
        #[serde(default)]
        bold: bool,
        /// Bubble background colour.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bubble: Option<Color>,
        /// Outline colour for legibility on busy backgrounds.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outline: Option<Color>,
        /// Callout pointer target.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tail: Option<Pt>,
    },
    /// Gaussian blur, destructive at export (A5).
    Blur {
        /// Area.
        rect: RectF,
        /// Sigma, clamped to [`crate::effects::MIN_SIGMA`].
        sigma: f32,
    },
    /// Pixelation, destructive at export (A5).
    Pixelate {
        /// Area.
        rect: RectF,
        /// Block size, clamped to [`crate::effects::MIN_BLOCK`].
        block: u32,
    },
    /// Opaque box (style colour, forced opaque), destructive (A5).
    Redact {
        /// Area.
        rect: RectF,
    },
    /// A8: everything is darkened except this area.
    Spotlight {
        /// Area kept bright.
        rect: RectF,
        /// Darkening of the rest, 0.1-0.9.
        #[serde(default = "default_dim")]
        dim: f32,
    },
    /// A8: a round lens showing `rect` enlarged, centred on `at`.
    Magnifier {
        /// Area to enlarge.
        rect: RectF,
        /// Lens centre.
        at: Pt,
        /// Enlargement, 2-4.
        #[serde(default = "default_zoom")]
        zoom: f32,
    },
    /// Numbered step marker (A6).
    Step {
        /// Number shown in the badge (renumbered on delete).
        n: u32,
        /// Badge centre.
        at: Pt,
        /// Optional highlighted box.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bbox: Option<RectF>,
        /// Optional comment exported to the bundle manifest.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        comment: Option<String>,
    },
}

impl Shape {
    /// Stable tag (matches the serde `type`).
    pub fn kind(&self) -> &'static str {
        match self {
            Shape::Stroke { .. } => "stroke",
            Shape::Highlighter { .. } => "highlighter",
            Shape::Rect { .. } => "rect",
            Shape::Ellipse { .. } => "ellipse",
            Shape::Line { .. } => "line",
            Shape::Arrow { .. } => "arrow",
            Shape::Text { .. } => "text",
            Shape::Blur { .. } => "blur",
            Shape::Pixelate { .. } => "pixelate",
            Shape::Redact { .. } => "redact",
            Shape::Spotlight { .. } => "spotlight",
            Shape::Magnifier { .. } => "magnifier",
            Shape::Step { .. } => "step",
        }
    }

    /// Destructive raster effect (applied to the pixels below it).
    pub fn is_effect(&self) -> bool {
        matches!(
            self,
            Shape::Blur { .. } | Shape::Pixelate { .. } | Shape::Redact { .. }
        )
    }

    /// Translate by `(dx, dy)`.
    pub fn translate(&mut self, dx: f32, dy: f32) {
        let mv = |p: &mut Pt| {
            p.x += dx;
            p.y += dy;
        };
        let mvr = |r: &mut RectF| {
            r.x += dx;
            r.y += dy;
        };
        match self {
            Shape::Stroke { points, .. } | Shape::Highlighter { points } => {
                points.iter_mut().for_each(mv);
            }
            Shape::Rect { rect, .. }
            | Shape::Ellipse { rect }
            | Shape::Blur { rect, .. }
            | Shape::Pixelate { rect, .. }
            | Shape::Redact { rect }
            | Shape::Spotlight { rect, .. } => mvr(rect),
            Shape::Magnifier { rect, at, .. } => {
                mvr(rect);
                mv(at);
            }
            Shape::Line { from, to } | Shape::Arrow { from, to, .. } => {
                mv(from);
                mv(to);
            }
            Shape::Text { at, tail, .. } => {
                mv(at);
                if let Some(t) = tail {
                    mv(t);
                }
            }
            Shape::Step { at, bbox, .. } => {
                mv(at);
                if let Some(b) = bbox {
                    mvr(b);
                }
            }
        }
    }

    /// Map every coordinate from bounding box `from` to bounding box `to`
    /// (resize handles). Text and step badges keep their size and only
    /// move their anchor.
    pub fn remap(&mut self, from: &RectF, to: &RectF) {
        let sx = if from.w > 0.0 { to.w / from.w } else { 1.0 };
        let sy = if from.h > 0.0 { to.h / from.h } else { 1.0 };
        let m = |p: &mut Pt| {
            p.x = to.x + (p.x - from.x) * sx;
            p.y = to.y + (p.y - from.y) * sy;
        };
        let mr = |r: &mut RectF| {
            let mut a = Pt::new(r.x, r.y);
            let mut b = Pt::new(r.right(), r.bottom());
            m(&mut a);
            m(&mut b);
            *r = RectF::from_points(a, b);
        };
        match self {
            Shape::Stroke { points, .. } | Shape::Highlighter { points } => {
                points.iter_mut().for_each(m);
            }
            Shape::Rect { rect, .. }
            | Shape::Ellipse { rect }
            | Shape::Blur { rect, .. }
            | Shape::Pixelate { rect, .. }
            | Shape::Redact { rect }
            | Shape::Spotlight { rect, .. } => mr(rect),
            Shape::Magnifier { rect, at, .. } => {
                mr(rect);
                m(at);
            }
            Shape::Line { from: a, to: b } | Shape::Arrow { from: a, to: b, .. } => {
                m(a);
                m(b);
            }
            Shape::Text { at, tail, .. } => {
                m(at);
                if let Some(t) = tail {
                    m(t);
                }
            }
            Shape::Step { at, bbox, .. } => {
                m(at);
                if let Some(b) = bbox {
                    mr(b);
                }
            }
        }
    }
}

/// Visual style shared by every object.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Style {
    /// Stroke / text colour.
    pub color: Color,
    /// Stroke width in pixels (1..=40 for pens).
    pub width: f32,
    /// Fill colour for rect/ellipse; `None` = outline only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<Color>,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            color: Color::RED,
            width: 4.0,
            fill: None,
        }
    }
}

/// One annotation object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Object {
    /// Unique id within the document.
    pub id: u64,
    /// Stacking order; ties broken by id.
    #[serde(default)]
    pub z: i32,
    /// Geometry.
    #[serde(flatten)]
    pub shape: Shape,
    /// Style.
    #[serde(default)]
    pub style: Style,
}

/// Non-destructive output transform (A7), applied after all objects:
/// crop, then quarter-turn rotation, then mirror, then resize.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Transform {
    /// Crop in source pixels; `None` = whole image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<RectF>,
    /// Clockwise quarter turns, 0..=3.
    #[serde(default)]
    pub rotate: u8,
    /// Horizontal mirror (after rotation).
    #[serde(default)]
    pub flip_h: bool,
    /// Vertical mirror (after rotation).
    #[serde(default)]
    pub flip_v: bool,
    /// Final output size in pixels; `None` = no resize.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resize: Option<(u32, u32)>,
}

/// The source image a document annotates.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SourceRef {
    /// File path of the capture, when saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// SHA-256 of the source file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// Width in pixels.
    pub w: u32,
    /// Height in pixels.
    pub h: u32,
    /// Top-left of the capture in virtual-desktop physical pixels, so step
    /// markers can be reported in screen coordinates too (A6).
    #[serde(default)]
    pub origin: (i32, i32),
}

/// A `.pixtray.json` annotation document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    /// Schema version.
    pub version: u32,
    /// Source image reference.
    pub source: SourceRef,
    /// Objects (render order by `z`, then `id`).
    #[serde(default)]
    pub objects: Vec<Object>,
    /// Output transform.
    #[serde(default)]
    pub transform: Transform,
    /// Next id to hand out.
    #[serde(default)]
    pub next_id: u64,
}

impl Document {
    /// Empty document over a `w` x `h` source.
    pub fn new(w: u32, h: u32) -> Self {
        Self {
            version: DOC_VERSION,
            source: SourceRef {
                w,
                h,
                ..SourceRef::default()
            },
            objects: Vec::new(),
            transform: Transform::default(),
            next_id: 1,
        }
    }

    /// Allocate a fresh object id.
    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        id
    }

    /// Build an object with a fresh id on top of the stack.
    pub fn make(&mut self, shape: Shape, style: Style) -> Object {
        let z = self.objects.iter().map(|o| o.z).max().unwrap_or(0) + 1;
        Object {
            id: self.alloc_id(),
            z,
            shape,
            style,
        }
    }

    /// Object by id.
    pub fn get(&self, id: u64) -> Option<&Object> {
        self.objects.iter().find(|o| o.id == id)
    }

    /// Objects in paint order.
    pub fn paint_order(&self) -> Vec<&Object> {
        let mut v: Vec<&Object> = self.objects.iter().collect();
        v.sort_by_key(|o| (o.z, o.id));
        v
    }

    /// Next step number (A6 auto-increment).
    pub fn next_step_number(&self) -> u32 {
        self.objects
            .iter()
            .filter_map(|o| match o.shape {
                Shape::Step { n, .. } => Some(n),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1
    }

    /// Serialize to pretty JSON.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    /// Parse a `.pixtray.json` document.
    pub fn from_json(s: &str) -> Result<Self, crate::Error> {
        let d: Self = serde_json::from_str(s).map_err(|e| crate::Error::Doc(e.to_string()))?;
        if d.version != DOC_VERSION {
            return Err(crate::Error::Doc(format!(
                "unsupported document version {}",
                d.version
            )));
        }
        Ok(d)
    }

    /// Output size after the transform.
    pub fn output_size(&self) -> (u32, u32) {
        crate::transform::output_size(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_roundtrip() {
        assert_eq!(Color::parse_hex("#E53935"), Some(Color::RED));
        assert_eq!(Color::RED.to_hex(), "#E53935");
        assert_eq!(
            Color::parse_hex("#11223344"),
            Some(Color::rgba(0x11, 0x22, 0x33, 0x44))
        );
        assert_eq!(Color::parse_hex("zz"), None);
    }

    #[test]
    fn document_json_roundtrip() {
        let mut d = Document::new(100, 50);
        let o = d.make(
            Shape::Arrow {
                from: Pt::new(1.0, 2.0),
                to: Pt::new(30.0, 40.0),
                head: ArrowStyle::Filled,
                bend: 0.0,
            },
            Style::default(),
        );
        d.objects.push(o);
        let json = d.to_json().expect("ser");
        assert!(json.contains("\"type\": \"arrow\""));
        let back = Document::from_json(&json).expect("de");
        assert_eq!(back, d);
    }

    #[test]
    fn rejects_foreign_version() {
        let mut d = Document::new(1, 1);
        d.version = 99;
        let json = d.to_json().expect("ser");
        assert!(Document::from_json(&json).is_err());
    }
}
