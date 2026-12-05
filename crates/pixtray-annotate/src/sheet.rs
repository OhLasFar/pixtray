//! B4: contact sheets: several captures on one image, numbered and
//! captioned, so an agent (or a chat) gets them in a single picture.
//! The grid picks the column count that keeps the captures largest within
//! the size limit; many captures make several sheets.

use tiny_skia::{FilterQuality, PixmapPaint, Transform};

use crate::{Color, Error, Image, Op, Pt, Shape, Style, annotate};

/// Longest side of a sheet by default.
pub const SHEET_MAX: u32 = 2048;
/// Captures per sheet at most (more = another sheet).
pub const PER_SHEET: usize = 12;

const PAD: f32 = 16.0;
const CAPTION: f32 = 34.0;
const BG: Color = Color::rgb(0xF2, 0xF0, 0xF3);
const INK: Color = Color::rgb(0x1F, 0x1A, 0x22);
const PINK: Color = Color::rgb(0xFF, 0x2D, 0x95);

/// One capture on a sheet.
pub struct SheetItem {
    /// The capture.
    pub image: Image,
    /// Caption under it (file name, window...).
    pub caption: String,
}

/// Columns and cell size `(cols, cell_w, cell_h)` for `n` images whose
/// widest aspect ratio (w / h) is `aspect`, inside `max` x `max`.
#[must_use]
pub fn layout(n: usize, aspect: f32, max: u32) -> (usize, f32, f32) {
    let max = max as f32;
    let mut best = (1, 1.0, 1.0);
    let mut best_area = 0.0;
    for cols in 1..=n.max(1) {
        let rows = n.div_ceil(cols) as f32;
        let c = cols as f32;
        let by_w = (max - PAD * (c + 1.0)) / c;
        let by_h = ((max - PAD * (rows + 1.0)) / rows - CAPTION) * aspect;
        let cw = by_w.min(by_h);
        if cw <= 8.0 {
            continue;
        }
        let ch = cw / aspect;
        if cw * ch > best_area {
            best_area = cw * ch;
            best = (cols, cw, ch);
        }
    }
    best
}

fn trim(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut t: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    t.push('…');
    t
}

/// One sheet from up to [`PER_SHEET`] items, numbered from `first`.
fn one_sheet(items: &[SheetItem], first: usize, max: u32) -> Result<Image, Error> {
    let aspect = items
        .iter()
        .map(|i| i.image.w as f32 / i.image.h.max(1) as f32)
        .fold(0.1_f32, f32::max);
    let (cols, cw, ch) = layout(items.len(), aspect, max);
    let rows = items.len().div_ceil(cols);
    let sw = (PAD + cols as f32 * (cw + PAD)).ceil() as u32;
    let sh = (PAD + rows as f32 * (ch + CAPTION + PAD)).ceil() as u32;
    let mut pm = Image::filled(sw, sh, BG).to_pixmap()?;
    let mut ops = Vec::new();
    for (k, it) in items.iter().enumerate() {
        let (col, row) = ((k % cols) as f32, (k / cols) as f32);
        let x0 = PAD + col * (cw + PAD);
        let y0 = PAD + row * (ch + CAPTION + PAD);
        // Fit the capture in its cell, centred.
        let s = (cw / it.image.w as f32).min(ch / it.image.h as f32);
        let (dw, dh) = (it.image.w as f32 * s, it.image.h as f32 * s);
        let (dx, dy) = (x0 + (cw - dw) / 2.0, y0 + (ch - dh) / 2.0);
        let src = it.image.to_pixmap()?;
        pm.draw_pixmap(
            0,
            0,
            src.as_ref(),
            &PixmapPaint {
                quality: FilterQuality::Bicubic,
                ..PixmapPaint::default()
            },
            Transform::from_row(s, 0.0, 0.0, s, dx, dy),
            None,
        );
        ops.push(Op::Draw {
            shape: Shape::Text {
                at: Pt::new(dx + 8.0, dy + 8.0),
                text: format!(" {} ", first + k),
                size: 22.0,
                bold: true,
                bubble: Some(PINK),
                outline: None,
                tail: None,
            },
            style: Style {
                color: Color::WHITE,
                ..Style::default()
            },
        });
        let max_chars = ((cw / 9.5) as usize).max(8);
        ops.push(Op::Draw {
            shape: Shape::Text {
                at: Pt::new(x0, y0 + ch + 6.0),
                text: trim(&format!("{}. {}", first + k, it.caption), max_chars),
                size: 17.0,
                bold: false,
                bubble: None,
                outline: None,
                tail: None,
            },
            style: Style {
                color: INK,
                ..Style::default()
            },
        });
    }
    annotate(&Image::from_pixmap(&pm), &ops)
}

/// Contact sheets for `items` (numbered 1..), at most `max` px a side and
/// [`PER_SHEET`] captures each.
pub fn contact_sheets(items: &[SheetItem], max: u32) -> Result<Vec<Image>, Error> {
    if items.is_empty() {
        return Err(Error::Image("no captures for a contact sheet".into()));
    }
    items
        .chunks(PER_SHEET)
        .enumerate()
        .map(|(i, chunk)| one_sheet(chunk, 1 + i * PER_SHEET, max.clamp(256, 8192)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(c: Color) -> SheetItem {
        SheetItem {
            image: Image::filled(1920, 1080, c),
            caption: "capture.png".into(),
        }
    }

    #[test]
    fn six_full_hd_captures_use_two_columns() {
        let (cols, cw, ch) = layout(6, 1920.0 / 1080.0, SHEET_MAX);
        assert_eq!(cols, 2);
        assert!(cw > 950.0, "{cw}");
        assert!((cw / ch - 1920.0 / 1080.0).abs() < 0.01);
    }

    #[test]
    fn sheet_places_each_capture_in_its_cell() {
        let colors = [
            Color::rgb(200, 30, 30),
            Color::rgb(30, 160, 60),
            Color::rgb(30, 60, 200),
            Color::rgb(220, 180, 20),
            Color::rgb(120, 30, 160),
            Color::rgb(20, 160, 170),
        ];
        let items: Vec<SheetItem> = colors.iter().map(|c| shot(*c)).collect();
        let sheets = contact_sheets(&items, SHEET_MAX).expect("sheet");
        assert_eq!(sheets.len(), 1);
        let s = &sheets[0];
        assert!(s.w <= SHEET_MAX && s.h <= SHEET_MAX, "{}x{}", s.w, s.h);
        let (cols, cw, ch) = layout(6, 1920.0 / 1080.0, SHEET_MAX);
        for (k, c) in colors.iter().enumerate() {
            // Bottom-right area of each cell: away from the number badge.
            let x = PAD + (k % cols) as f32 * (cw + PAD) + cw * 0.75;
            let y = PAD + (k / cols) as f32 * (ch + CAPTION + PAD) + ch * 0.75;
            let i = ((y as u32 * s.w + x as u32) * 4) as usize;
            assert_eq!(&s.rgba[i..i + 3], &[c.r, c.g, c.b], "cell {k}");
        }
    }

    #[test]
    fn many_captures_make_several_sheets() {
        let items: Vec<SheetItem> = (0..15).map(|_| shot(Color::WHITE)).collect();
        assert_eq!(contact_sheets(&items, SHEET_MAX).expect("sheets").len(), 2);
        assert!(contact_sheets(&[], SHEET_MAX).is_err());
    }
}
