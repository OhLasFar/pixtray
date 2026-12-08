//! Export pipeline (C9): formats, naming, metadata, output folder.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::types::{Frame, FrameData};

/// Default filename template.
pub const DEFAULT_NAME_PATTERN: &str = "{date}_{time}_{app}_{title}";

/// Output format. WebP/JPEG carry a quality 0-100.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExportFormat {
    /// Lossless PNG (default).
    Png,
    /// JPEG with quality 0-100.
    Jpeg(u8),
    /// WebP with quality 0-100.
    Webp(f32),
}

impl ExportFormat {
    /// File extension without dot.
    #[must_use]
    pub const fn ext(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg(_) => "jpg",
            Self::Webp(_) => "webp",
        }
    }

    /// Parse `png|jpeg|webp` + quality.
    pub fn parse(s: &str, quality: u8) -> Result<Self> {
        Ok(match s {
            "png" => Self::Png,
            "jpeg" | "jpg" => Self::Jpeg(quality.min(100)),
            "webp" => Self::Webp(f32::from(quality.min(100))),
            other => {
                return Err(Error::Unsupported(format!(
                    "format {other:?}: png|jpeg|webp"
                )));
            }
        })
    }
}

/// What goes into the name template and the PNG `tEXt` chunks.
#[derive(Debug, Clone, Default)]
pub struct ExportMeta {
    /// Capture id (ULID from the store, or fresh one).
    pub id: String,
    /// Capture kind tag (`region`, `window`, `display`, `all`).
    pub kind: String,
    /// Source application/process name (`app` placeholder).
    pub app: String,
    /// Window title (`title` placeholder).
    pub title: String,
    /// Timestamp ms since epoch.
    pub created_ms: i64,
}

/// Export options.
#[derive(Debug, Clone)]
pub struct ExportOpts {
    /// Format + quality.
    pub format: ExportFormat,
    /// Embed `tEXt` chunks (PNG) carrying id/app/title/backend.
    pub metadata: bool,
    /// Recompress PNG through oxipng level 2 (slower, smaller).
    pub optimize_png: bool,
}

impl Default for ExportOpts {
    fn default() -> Self {
        Self {
            format: ExportFormat::Png,
            metadata: true,
            optimize_png: false,
        }
    }
}

/// Render a name template; `{date}` `{time}` `{app}` `{title}` `{kind}`
/// `{id}` `{w}` `{h}` placeholders; unknown placeholders left as-is.
#[must_use]
pub fn render_name(pattern: &str, meta: &ExportMeta, w: u32, h: u32) -> String {
    let secs = u64::try_from(meta.created_ms.max(0)).unwrap_or(0) / 1000;
    // Civil-from-days algorithm (Howard Hinnant), no chrono dep.
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    let (hh, mi, ss) = (rem / 3600, rem % 3600 / 60, rem % 60);
    let map = [
        ("{date}", format!("{year:04}-{month:02}-{day:02}")),
        ("{time}", format!("{hh:02}{mi:02}{ss:02}")),
        ("{app}", sanitize(meta.app.as_str(), 40)),
        ("{title}", sanitize(meta.title.as_str(), 60)),
        ("{kind}", sanitize(meta.kind.as_str(), 20)),
        ("{id}", meta.id.clone()),
        ("{w}", w.to_string()),
        ("{h}", h.to_string()),
    ];
    let mut out = pattern.to_string();
    for (key, val) in map {
        out = out.replace(key, &val);
    }
    let out = sanitize(&out, 120);
    if out.is_empty() {
        format!("capture-{secs}")
    } else {
        out
    }
}

/// NTFS-safe string: strips `<>:"/\|?*`, control chars, trailing dots
/// and spaces; collapses whitespace; reserved device names escaped.
fn sanitize(s: &str, max_len: usize) -> String {
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    let mut out = String::with_capacity(s.len().min(max_len));
    // Skips leading separators and collapses runs of ` `/`_` into one.
    let mut prev_sep = true;
    for c in s.chars() {
        if out.chars().count() >= max_len {
            break;
        }
        let c = match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c if c.is_whitespace() => ' ',
            c => c,
        };
        let sep = c == ' ' || c == '_';
        if sep {
            if prev_sep {
                continue;
            }
            prev_sep = true;
        } else {
            prev_sep = false;
        }
        out.push(c);
    }
    let out = out.trim_end_matches([' ', '.', '_']).to_string();
    let base = out.split('.').next().unwrap_or("");
    if RESERVED.contains(&base.to_uppercase().as_str()) {
        format!("_{out}")
    } else {
        out
    }
}

#[allow(
    clippy::cast_possible_wrap,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn civil_from_days(z: u64) -> (i64, u32, u32) {
    #[allow(clippy::cast_possible_wrap)]
    let z = z as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

/// Encode a frame; `meta` feeds PNG `tEXt` chunks when enabled.
pub fn encode(frame: &Frame, opts: &ExportOpts, meta: &ExportMeta) -> Result<Vec<u8>> {
    let FrameData::Rgba8(px) = &frame.data else {
        return Err(Error::Unsupported("export on fp16".into()));
    };
    let img = image::RgbaImage::from_raw(frame.w, frame.h, px.clone())
        .ok_or_else(|| Error::Backend("invalid frame buffer".into()))?;
    let mut out = Vec::new();
    match opts.format {
        ExportFormat::Png => {
            {
                let mut buf = Cursor::new(&mut out);
                let mut enc = png::Encoder::new(&mut buf, frame.w, frame.h);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                if opts.metadata {
                    let chunks = [
                        ("pixtray:id", meta.id.as_str()),
                        ("pixtray:kind", meta.kind.as_str()),
                        ("pixtray:app", meta.app.as_str()),
                        ("pixtray:title", meta.title.as_str()),
                        ("pixtray:backend", frame.backend),
                    ];
                    for (k, v) in chunks {
                        if v.is_empty() {
                            continue;
                        }
                        // tEXt is Latin-1 only: a title like "● main.rs" or
                        // an emoji made write_header fail, and the whole
                        // capture with it (issue #3). Non-ASCII values go
                        // to a UTF-8 iTXt chunk instead.
                        let _ = if v.is_ascii() {
                            enc.add_text_chunk(k.to_string(), v.to_string())
                        } else {
                            enc.add_itxt_chunk(k.to_string(), v.to_string())
                        };
                    }
                }
                enc.write_header()
                    .and_then(|mut w| w.write_image_data(img.as_raw()))
                    .map_err(|e| Error::Backend(format!("png encode: {e}")))?;
            }
            if opts.optimize_png {
                let o = oxipng::Options::from_preset(2);
                out = oxipng::optimize_from_memory(&out, &o)
                    .map_err(|e| Error::Backend(format!("oxipng: {e}")))?;
            }
        }
        ExportFormat::Jpeg(q) => {
            // JPEG has no alpha: flatten to RGB.
            let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
            let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, q);
            enc.encode(
                rgb.as_raw(),
                frame.w,
                frame.h,
                image::ExtendedColorType::Rgb8,
            )
            .map_err(|e| Error::Backend(format!("jpeg encode: {e}")))?;
        }
        ExportFormat::Webp(q) => {
            let enc = webp::Encoder::from_rgba(px, frame.w, frame.h);
            out = enc.encode(q).to_vec();
        }
    }
    Ok(out)
}

/// Full export: name + encode + write under `dir` (created as needed).
/// Returns the written path. `pattern` falls back to the default.
pub fn export(
    frame: &Frame,
    dir: &Path,
    pattern: Option<&str>,
    opts: &ExportOpts,
    meta: &ExportMeta,
) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)
        .map_err(|e| Error::Backend(format!("mkdir {}: {e}", dir.display())))?;
    let name = render_name(
        pattern.unwrap_or(DEFAULT_NAME_PATTERN),
        meta,
        frame.w,
        frame.h,
    );
    let mut path = dir.join(format!("{name}.{}", opts.format.ext()));
    // Do not overwrite an existing capture: suffix -1, -2, ...
    for i in 1.. {
        if !path.exists() {
            break;
        }
        path = dir.join(format!("{name}-{i}.{}", opts.format.ext()));
    }
    let bytes = encode(frame, opts, meta)?;
    std::fs::write(&path, bytes)
        .map_err(|e| Error::Backend(format!("write {}: {e}", path.display())))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_ntfs_names() {
        assert_eq!(sanitize("a<b>:c/d\\e|f?g*h", 60), "a_b_c_d_e_f_g_h");
        assert_eq!(sanitize("trailing. . .", 60), "trailing");
        assert_eq!(sanitize("CON", 60), "_CON");
        assert_eq!(sanitize("com1.txt", 60), "_com1.txt");
        assert_eq!(sanitize("  lots   of   space ", 60), "lots of space");
        assert_eq!(sanitize(&"x".repeat(500), 10), "xxxxxxxxxx");
    }

    #[test]
    fn name_template_fills() {
        let meta = ExportMeta {
            id: "01ABC".into(),
            kind: "window".into(),
            app: "Code.exe".into(),
            title: "bad:name*here".into(),
            created_ms: 1_795_300_000_000,
        };
        let n = render_name(DEFAULT_NAME_PATTERN, &meta, 100, 50);
        assert!(!n.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']));
        assert!(n.contains("Code.exe"));
        assert!(n.contains("bad_name_here"));
    }

    #[test]
    fn png_metadata_with_non_latin1_title() {
        use std::time::SystemTime;
        let f = Frame {
            data: crate::types::FrameData::Rgba8(vec![9u8; 4 * 4 * 4]),
            w: 4,
            h: 4,
            scale: 1.0,
            origin: (0, 0),
            timestamp: SystemTime::now(),
            backend: "test",
            hdr: false,
        };
        let title = "\u{25cf} main.rs - \u{6f22}\u{5b57} \u{1f600}";
        let meta = ExportMeta {
            id: "ID1".into(),
            app: "Code.exe".into(),
            title: title.into(),
            ..ExportMeta::default()
        };
        let png = encode(&f, &ExportOpts::default(), &meta).expect("png with a UTF-8 title");
        let dec = png::Decoder::new(std::io::Cursor::new(&png))
            .read_info()
            .expect("png read");
        let kept =
            dec.info().utf8_text.iter().any(|c| {
                c.keyword == "pixtray:title" && c.get_text().ok().as_deref() == Some(title)
            });
        assert!(kept, "title kept as UTF-8 iTXt");
    }

    #[test]
    fn png_text_chunks_and_strip() {
        use std::time::SystemTime;
        let f = Frame {
            data: crate::types::FrameData::Rgba8(vec![9u8; 4 * 4 * 4]),
            w: 4,
            h: 4,
            scale: 1.0,
            origin: (0, 0),
            timestamp: SystemTime::now(),
            backend: "test",
            hdr: false,
        };
        let meta = ExportMeta {
            id: "ID1".into(),
            app: "App".into(),
            ..ExportMeta::default()
        };
        let with = encode(&f, &ExportOpts::default(), &meta).expect("png");
        let without = encode(
            &f,
            &ExportOpts {
                metadata: false,
                ..ExportOpts::default()
            },
            &meta,
        )
        .expect("png");
        assert!(String::from_utf8_lossy(&with).contains("pixtray:id"));
        assert!(!String::from_utf8_lossy(&without).contains("pixtray:id"));
        // decode round-trip
        let dec = png::Decoder::new(std::io::Cursor::new(&with))
            .read_info()
            .expect("png read");
        assert_eq!(dec.info().width, 4);
    }

    #[test]
    fn formats_encode() {
        use std::time::SystemTime;
        let f = Frame {
            data: crate::types::FrameData::Rgba8(vec![200u8; 8 * 8 * 4]),
            w: 8,
            h: 8,
            scale: 1.0,
            origin: (0, 0),
            timestamp: SystemTime::now(),
            backend: "t",
            hdr: false,
        };
        let m = ExportMeta::default();
        for fmt in [
            ExportFormat::Png,
            ExportFormat::Jpeg(85),
            ExportFormat::Webp(80.0),
        ] {
            let bytes = encode(
                &f,
                &ExportOpts {
                    format: fmt,
                    ..ExportOpts::default()
                },
                &m,
            )
            .unwrap_or_else(|e| panic!("{fmt:?}: {e}"));
            assert!(!bytes.is_empty());
        }
    }
}
