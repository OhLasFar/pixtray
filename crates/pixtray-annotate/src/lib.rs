//! Annotation editor core (A1-A7): vector document model, unlimited
//! undo/redo, and one tiny-skia rendering engine shared by the editor
//! preview, the export and the agent API ([`annotate`]).
//!
//! Testable without a GUI: everything here is pure computation on RGBA
//! buffers. The interactive editor window lives in `pixtray-app`.

// Pixel and geometry kernels: coordinates are bounded by image sizes
// (<= 16384 px), so f32/usize/i32 casts cannot overflow in practice and
// short names (x, y, w, h, r, g, b, a) are the domain vocabulary.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::cast_possible_wrap,
    clippy::many_single_char_names,
    clippy::similar_names
)]

pub mod effects;
pub mod geom;
mod history;
mod model;
pub mod render;
pub mod sheet;
pub mod steps;
pub mod text;
pub mod transform;

pub use history::{Cmd, Editor};
pub use model::{
    ArrowStyle, Color, DOC_VERSION, Document, Object, PALETTE, Pt, RectF, Shape, SourceRef, Style,
    Transform, lens_radius,
};
pub use render::{render, render_layers};

/// Annotation errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Invalid document or size mismatch.
    #[error("annotation document: {0}")]
    Doc(String),
    /// Image decode/encode failure.
    #[error("image: {0}")]
    Image(String),
}

/// Straight-alpha RGBA8 image, `w * h * 4` bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    /// Width.
    pub w: u32,
    /// Height.
    pub h: u32,
    /// Pixels.
    pub rgba: Vec<u8>,
}

impl Image {
    /// Wrap raw RGBA (checked size).
    pub fn new(w: u32, h: u32, rgba: Vec<u8>) -> Result<Self, Error> {
        if rgba.len() != (w as usize) * (h as usize) * 4 {
            return Err(Error::Image(format!("{} bytes for {w}x{h}", rgba.len())));
        }
        Ok(Self { w, h, rgba })
    }

    /// Solid-colour image (tests, blank canvases).
    pub fn filled(w: u32, h: u32, c: Color) -> Self {
        let px = [c.r, c.g, c.b, c.a];
        Self {
            w,
            h,
            rgba: px.repeat((w as usize) * (h as usize)),
        }
    }

    /// Convert to a premultiplied tiny-skia pixmap.
    pub fn to_pixmap(&self) -> Result<tiny_skia::Pixmap, Error> {
        let mut pm = tiny_skia::Pixmap::new(self.w.max(1), self.h.max(1))
            .ok_or_else(|| Error::Image(format!("bad size {}x{}", self.w, self.h)))?;
        for (d, s) in pm.pixels_mut().iter_mut().zip(self.rgba.chunks_exact(4)) {
            *d = tiny_skia::ColorU8::from_rgba(s[0], s[1], s[2], s[3]).premultiply();
        }
        Ok(pm)
    }

    /// Convert back from a premultiplied pixmap.
    pub fn from_pixmap(pm: &tiny_skia::Pixmap) -> Self {
        let mut rgba = Vec::with_capacity(pm.data().len());
        for p in pm.pixels() {
            let c = p.demultiply();
            rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
        }
        Self {
            w: pm.width(),
            h: pm.height(),
            rgba,
        }
    }

    /// Decode a PNG file's bytes.
    pub fn decode_png(bytes: &[u8]) -> Result<Self, Error> {
        let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
        dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = dec.read_info().map_err(|e| Error::Image(e.to_string()))?;
        let size = reader
            .output_buffer_size()
            .ok_or_else(|| Error::Image("png too large".into()))?;
        let mut buf = vec![0; size];
        let info = reader
            .next_frame(&mut buf)
            .map_err(|e| Error::Image(e.to_string()))?;
        buf.truncate(info.buffer_size());
        let rgba = match info.color_type {
            png::ColorType::Rgba => buf,
            png::ColorType::Rgb => buf
                .chunks_exact(3)
                .flat_map(|c| [c[0], c[1], c[2], 255])
                .collect(),
            png::ColorType::GrayscaleAlpha => buf
                .chunks_exact(2)
                .flat_map(|c| [c[0], c[0], c[0], c[1]])
                .collect(),
            png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
            png::ColorType::Indexed => {
                return Err(Error::Image("indexed png not expanded".into()));
            }
        };
        Self::new(info.width, info.height, rgba)
    }

    /// Encode as PNG.
    pub fn encode_png(&self) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, self.w, self.h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc
                .write_header()
                .map_err(|e| Error::Image(e.to_string()))?;
            w.write_image_data(&self.rgba)
                .map_err(|e| Error::Image(e.to_string()))?;
        }
        Ok(out)
    }
}

/// One programmatic annotation operation (agent API, MCP `annotate` v1).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum Op {
    /// Draw a shape with a style.
    Draw {
        /// Geometry.
        #[serde(flatten)]
        shape: Shape,
        /// Style (defaults when absent).
        #[serde(default)]
        style: Style,
    },
    /// Set the output transform.
    Transform {
        /// Transform.
        transform: Transform,
    },
}

/// Pure function API: `annotate(image, ops) -> image`, the same engine the
/// editor uses.
pub fn annotate(image: &Image, ops: &[Op]) -> Result<Image, Error> {
    let mut doc = Document::new(image.w, image.h);
    for op in ops {
        match op {
            Op::Draw { shape, style } => {
                let o = doc.make(shape.clone(), *style);
                doc.objects.push(o);
            }
            Op::Transform { transform } => doc.transform = *transform,
        }
    }
    render(&doc, image)
}

/// Destructive redaction mode shared with S3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedactMode {
    /// Opaque black box.
    Box,
    /// Strong pixelation.
    Pixelate,
}

/// Irreversibly mask `rects` (image pixels) in place (S3 auto-redaction).
pub fn redact_regions(img: &mut Image, rects: &[RectF], mode: RedactMode) {
    let (w, h) = (img.w, img.h);
    for r in rects {
        if let Some(a) = effects::clip_rect(r.x, r.y, r.w, r.h, w, h) {
            match mode {
                RedactMode::Box => effects::redact(&mut img.rgba, w, a, [0, 0, 0]),
                RedactMode::Pixelate => {
                    effects::pixelate(&mut img.rgba, w, a, effects::MIN_BLOCK * 2);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_roundtrip() {
        let img = Image::filled(7, 3, Color::RED);
        let back = Image::decode_png(&img.encode_png().expect("enc")).expect("dec");
        assert_eq!(back, img);
    }

    #[test]
    fn annotate_api_applies_ops_and_transform() {
        let img = Image::filled(100, 80, Color::WHITE);
        let ops: Vec<Op> = serde_json::from_str(
            r#"[{"type":"rect","rect":{"x":10,"y":10,"w":30,"h":20}},
                {"transform":{"rotate":1}}]"#,
        )
        .expect("ops json");
        let out = annotate(&img, &ops).expect("annotate");
        assert_eq!((out.w, out.h), (80, 100));
        assert!(out.rgba.chunks(4).any(|p| p[1] < 100), "red rect drawn");
    }

    #[test]
    fn redact_regions_masks_only_rects() {
        let mut img = Image::filled(20, 20, Color::WHITE);
        redact_regions(
            &mut img,
            &[RectF::new(0.0, 0.0, 10.0, 10.0)],
            RedactMode::Box,
        );
        assert_eq!(&img.rgba[0..4], &[0, 0, 0, 255]);
        let i = (15 * 20 + 15) * 4;
        assert_eq!(&img.rgba[i..i + 4], &[255, 255, 255, 255]);
    }
}
