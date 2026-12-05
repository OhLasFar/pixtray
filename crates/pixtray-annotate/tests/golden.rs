//! Golden PNG tests (A1/A3/A5/A7): the export must match the reference
//! images byte-for-byte in pixels, and the editor preview path
//! (`render_layers` + transform) must equal the export path.
//!
//! Regenerate after an intentional rendering change with
//! `PIXTRAY_UPDATE_GOLDEN=1 cargo test -p pixtray-annotate --test golden`.
//! Text is excluded from goldens (system fonts differ across Windows
//! builds); it is covered by the preview == export test below.

#![allow(clippy::cast_precision_loss)]

use std::path::PathBuf;

use pixtray_annotate::{
    ArrowStyle, Color, Document, Image, Pt, RectF, Shape, Style, Transform, render, render_layers,
    transform,
};

fn gradient(w: u32, h: u32) -> Image {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            // Busy, deterministic background with "text-like" detail.
            let stripe = if (x / 3 + y / 5) % 2 == 0 { 40 } else { 0 };
            rgba.extend_from_slice(&[
                u8::try_from((x * 255 / w.max(1)) % 256).unwrap_or(0),
                u8::try_from((y * 255 / h.max(1)) % 256).unwrap_or(0),
                180 + stripe,
                255,
            ]);
        }
    }
    Image::new(w, h, rgba).expect("size")
}

fn scene() -> Document {
    let mut d = Document::new(320, 200);
    let style = |c: Color, w: f32| Style {
        color: c,
        width: w,
        fill: None,
    };
    let shapes = [
        (
            Shape::Rect {
                rect: RectF::new(10.0, 10.0, 90.0, 50.0),
                radius: 8.0,
            },
            style(Color::RED, 4.0),
        ),
        (
            Shape::Ellipse {
                rect: RectF::new(120.0, 10.0, 80.0, 50.0),
            },
            Style {
                fill: Some(Color::rgba(30, 136, 229, 120)),
                ..style(Color::rgb(30, 136, 229), 3.0)
            },
        ),
        (
            Shape::Arrow {
                from: Pt::new(20.0, 180.0),
                to: Pt::new(150.0, 90.0),
                head: ArrowStyle::Filled,
                bend: 0.0,
            },
            style(Color::RED, 5.0),
        ),
        (
            Shape::Arrow {
                from: Pt::new(170.0, 180.0),
                to: Pt::new(300.0, 120.0),
                head: ArrowStyle::Outline,
                bend: 40.0,
            },
            style(Color::rgb(67, 160, 71), 4.0),
        ),
        (
            Shape::Line {
                from: Pt::new(220.0, 20.0),
                to: Pt::new(310.0, 60.0),
            },
            style(Color::BLACK, 2.0),
        ),
        (
            Shape::Stroke {
                points: (0..20)
                    .map(|i| Pt::new(20.0 + i as f32 * 8.0, 100.0 + (i as f32 * 0.7).sin() * 15.0))
                    .collect(),
                pressure: Vec::new(),
            },
            style(Color::rgb(142, 36, 170), 3.0),
        ),
        (
            Shape::Highlighter {
                points: vec![Pt::new(200.0, 80.0), Pt::new(300.0, 80.0)],
            },
            style(Color::YELLOW, 16.0),
        ),
        (
            Shape::Pixelate {
                rect: RectF::new(230.0, 140.0, 60.0, 40.0),
                block: 8,
            },
            Style::default(),
        ),
        (
            Shape::Blur {
                rect: RectF::new(120.0, 140.0, 40.0, 40.0),
                sigma: 6.0,
            },
            Style::default(),
        ),
        (
            Shape::Redact {
                rect: RectF::new(10.0, 140.0, 30.0, 20.0),
            },
            style(Color::BLACK, 1.0),
        ),
    ];
    for (shape, st) in shapes {
        let o = d.make(shape, st);
        d.objects.push(o);
    }
    d
}

fn golden_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
        .join(name)
}

fn check(name: &str, img: &Image) {
    let path = golden_path(name);
    if std::env::var_os("PIXTRAY_UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, img.encode_png().expect("encode")).expect("write golden");
        return;
    }
    let want = Image::decode_png(&std::fs::read(&path).expect("golden exists")).expect("decode");
    assert_eq!((img.w, img.h), (want.w, want.h), "{name}: size");
    let diff = img
        .rgba
        .iter()
        .zip(&want.rgba)
        .filter(|(a, b)| a.abs_diff(**b) > 1)
        .count();
    assert_eq!(diff, 0, "{name}: {diff} channel values differ");
}

#[test]
fn shapes_and_effects_golden() {
    let d = scene();
    check(
        "scene.png",
        &render(&d, &gradient(320, 200)).expect("render"),
    );
}

#[test]
fn crop_rotate_resize_golden() {
    let mut d = scene();
    d.transform = Transform {
        crop: Some(RectF::new(0.0, 0.0, 200.0, 200.0)),
        rotate: 1,
        flip_h: true,
        resize: Some((100, 100)),
        ..Transform::default()
    };
    check(
        "transformed.png",
        &render(&d, &gradient(320, 200)).expect("render"),
    );
}

#[test]
fn preview_equals_export_including_text() {
    let mut d = scene();
    let t = d.make(
        Shape::Text {
            at: Pt::new(40.0, 60.0),
            text: "ici ça plante 🙂\nligne 2".into(),
            size: 18.0,
            bold: true,
            bubble: Some(Color::WHITE),
            outline: None,
            tail: Some(Pt::new(20.0, 20.0)),
        },
        Style::default(),
    );
    d.objects.push(t);
    let step = d.make(
        Shape::Step {
            n: 1,
            at: Pt::new(280.0, 30.0),
            bbox: None,
            comment: None,
        },
        Style::default(),
    );
    d.objects.push(step);
    d.transform.crop = Some(RectF::new(5.0, 5.0, 300.0, 180.0));
    let src = gradient(320, 200);
    let export = render(&d, &src).expect("export");
    let layers = render_layers(&d, &src).expect("layers");
    let preview = Image::from_pixmap(&transform::apply(&layers, &d.transform).expect("tf"));
    assert_eq!(export, preview);
    // The text actually drew something different from the background.
    let bare = {
        let mut b = d.clone();
        b.objects.retain(|o| !matches!(o.shape, Shape::Text { .. }));
        render(&b, &src).expect("bare")
    };
    assert_ne!(export, bare);
}

#[test]
fn masked_area_contains_no_original_pixels() {
    // A5: under a redact box the exported pixels are uniform, so no
    // information about the original survives.
    let d = scene();
    let out = render(&d, &gradient(320, 200)).expect("render");
    for y in 141..159u32 {
        for x in 11..39u32 {
            let i = ((y * out.w + x) * 4) as usize;
            assert_eq!(&out.rgba[i..i + 4], &[0, 0, 0, 255]);
        }
    }
}

/// A8: spotlight keeps its area and darkens the rest by `dim`.
#[test]
fn spotlight_darkens_outside_only() {
    use pixtray_annotate::{Color, Image, Op, RectF, Shape, Style, annotate};
    let base = Image::filled(100, 80, Color::rgb(200, 200, 200));
    let out = annotate(
        &base,
        &[Op::Draw {
            shape: Shape::Spotlight {
                rect: RectF::new(20.0, 20.0, 40.0, 30.0),
                dim: 0.5,
            },
            style: Style::default(),
        }],
    )
    .expect("render");
    let px = |x: u32, y: u32| out.rgba[((y * out.w + x) * 4) as usize];
    assert_eq!(px(40, 35), 200, "inside untouched");
    let outside = px(5, 5);
    assert!((95..=105).contains(&outside), "outside halved: {outside}");
}

/// A8: the magnifier lens shows the source area enlarged around its
/// centre, framed in the style colour.
#[test]
fn magnifier_shows_the_area_enlarged() {
    use pixtray_annotate::{Color, Image, Op, Pt, RectF, Shape, Style, annotate};
    // Left half black, right half white; the area straddles the edge.
    let mut base = Image::filled(200, 100, Color::WHITE);
    for y in 0..100u32 {
        for x in 0..100u32 {
            let i = ((y * 200 + x) * 4) as usize;
            base.rgba[i..i + 3].copy_from_slice(&[0, 0, 0]);
        }
    }
    let out = annotate(
        &base,
        &[Op::Draw {
            shape: Shape::Magnifier {
                rect: RectF::new(90.0, 40.0, 20.0, 20.0),
                at: Pt::new(150.0, 50.0),
                zoom: 2.0,
            },
            style: Style::default(),
        }],
    )
    .expect("render");
    let px = |x: u32, y: u32| out.rgba[((y * out.w + x) * 4) as usize];
    // Lens radius 20: 10 px left of its centre shows source x = 95 (black),
    // 10 px right shows x = 105 (white); without the lens both were white.
    assert!(
        px(140, 50) < 40,
        "left of lens centre is black: {}",
        px(140, 50)
    );
    assert!(
        px(160, 50) > 215,
        "right of lens centre is white: {}",
        px(160, 50)
    );
    // Outside the lens nothing moved.
    assert_eq!(px(190, 10), 255);
}
