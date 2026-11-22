//! Text shaping and rasterisation (A4) through cosmic-text + swash.
//!
//! One process-wide font system (system fonts, loaded lazily on first
//! use). The same code path draws the editor preview and the export, so
//! text renders identically in both.

use std::sync::{Mutex, OnceLock};

use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, Weight};

struct Engine {
    fonts: FontSystem,
    cache: SwashCache,
}

fn engine() -> &'static Mutex<Engine> {
    static ENGINE: OnceLock<Mutex<Engine>> = OnceLock::new();
    ENGINE.get_or_init(|| {
        Mutex::new(Engine {
            fonts: FontSystem::new(),
            cache: SwashCache::new(),
        })
    })
}

/// Line height multiplier.
const LINE: f32 = 1.25;

fn layout(fonts: &mut FontSystem, text: &str, size: f32, bold: bool) -> Buffer {
    let size = size.max(4.0);
    let mut buf = Buffer::new(fonts, Metrics::new(size, size * LINE));
    buf.set_size(None, None);
    let attrs = Attrs::new().family(Family::SansSerif).weight(if bold {
        Weight::BOLD
    } else {
        Weight::NORMAL
    });
    buf.set_text(text, &attrs, Shaping::Advanced, None);
    buf.shape_until_scroll(fonts, false);
    buf
}

/// Size of the laid-out text block in pixels `(w, h)`.
#[allow(clippy::cast_precision_loss)]
pub fn measure(text: &str, size: f32, bold: bool) -> (f32, f32) {
    let Ok(mut eng) = engine().lock() else {
        return (0.0, 0.0);
    };
    let buf = layout(&mut eng.fonts, text, size, bold);
    let mut w = 0.0f32;
    let mut lines = 0usize;
    for run in buf.layout_runs() {
        w = w.max(run.line_w);
        lines += 1;
    }
    (w, lines.max(1) as f32 * size.max(4.0) * LINE)
}

/// Draw `text` with its top-left at `(x, y)` into premultiplied RGBA
/// `data` (`iw` x `ih`). `rgba` is the straight-alpha text colour.
#[allow(
    clippy::too_many_arguments,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]
pub fn draw(
    data: &mut [u8],
    iw: u32,
    ih: u32,
    x: f32,
    y: f32,
    text: &str,
    size: f32,
    bold: bool,
    rgba: [u8; 4],
) {
    let Ok(mut guard) = engine().lock() else {
        return;
    };
    let eng = &mut *guard;
    let mut buf = layout(&mut eng.fonts, text, size, bold);
    let color = cosmic_text::Color::rgba(rgba[0], rgba[1], rgba[2], rgba[3]);
    let (ox, oy) = (x.round() as i32, y.round() as i32);
    buf.draw(&mut eng.fonts, &mut eng.cache, color, |gx, gy, w, h, c| {
        let [r, g, b, a] = c.as_rgba();
        if a == 0 {
            return;
        }
        for py in gy..gy + h as i32 {
            for px in gx..gx + w as i32 {
                let (sx, sy) = (px + ox, py + oy);
                if sx < 0 || sy < 0 || sx >= iw as i32 || sy >= ih as i32 {
                    continue;
                }
                let i = ((sy as u32 * iw + sx as u32) * 4) as usize;
                blend_over(&mut data[i..i + 4], [r, g, b, a]);
            }
        }
    });
}

/// Source-over of a straight-alpha colour onto a premultiplied pixel.
#[allow(clippy::cast_possible_truncation)]
fn blend_over(dst: &mut [u8], src: [u8; 4]) {
    let sa = u32::from(src[3]);
    let inv = 255 - sa;
    for c in 0..3 {
        let s = u32::from(src[c]) * sa / 255;
        dst[c] = (s + u32::from(dst[c]) * inv / 255).min(255) as u8;
    }
    dst[3] = (sa + u32::from(dst[3]) * inv / 255).min(255) as u8;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measure_grows_with_text_and_lines() {
        let (w1, h1) = measure("ici", 20.0, false);
        let (w2, _) = measure("ici ça plante", 20.0, false);
        let (_, h3) = measure("a\nb", 20.0, false);
        assert!(w2 > w1, "{w1} {w2}");
        assert!(h3 > h1);
    }

    #[test]
    fn blend_over_opaque_replaces() {
        let mut px = [10, 20, 30, 255];
        blend_over(&mut px, [200, 100, 50, 255]);
        assert_eq!(px, [200, 100, 50, 255]);
    }
}
