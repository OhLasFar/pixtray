//! Adversarial OCR test (A5 + S3): secrets drawn into an image are found
//! by local OCR, masked, and OCR on the masked result finds none.
//! Skipped (with a note) when the machine has no OCR language pack.

#![cfg(target_os = "windows")]

use pixtray_annotate::{Color, Image, RectF, RedactMode, Shape, Style, annotate, redact_regions};
use pixtray_security::Redactor;
use pixtray_security::win::ocr;

fn scene() -> Image {
    let base = Image::filled(900, 220, Color::WHITE);
    let line = |y: f32, text: &str| pixtray_annotate::Op::Draw {
        shape: Shape::Text {
            at: pixtray_annotate::Pt::new(20.0, y),
            text: text.into(),
            size: 22.0,
            bold: false,
            bubble: None,
            outline: None,
            tail: None,
        },
        style: Style {
            color: Color::BLACK,
            ..Style::default()
        },
    };
    annotate(
        &base,
        &[
            line(20.0, "Build passed, deploying now"),
            line(
                70.0,
                "export TOKEN=ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789",
            ),
            line(120.0, concat!("AWS key AKIA", "IOSFODNN7EXAMPLE in env")),
            line(170.0, "Paiement carte 5500 0000 0000 0004 ok"),
        ],
    )
    .expect("render")
}

#[test]
fn ocr_finds_secrets_and_masked_image_leaks_none() {
    let img = scene();
    let lines = match ocr(&img.rgba, img.w, img.h) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("OCR unavailable on this machine, skipping: {e}");
            return;
        }
    };
    if lines.is_empty() {
        eprintln!("OCR returned nothing (no language pack?), skipping");
        return;
    }
    let r = Redactor::new(&pixtray_core::RedactConfig::default()).expect("rules");
    let boxes = r.boxes(&lines);
    let kinds: Vec<&str> = boxes.iter().map(|(k, _)| k.as_str()).collect();
    assert!(kinds.contains(&"aws_key"), "found {kinds:?} in {lines:?}");
    assert!(kinds.contains(&"card"), "found {kinds:?}");
    assert!(
        kinds.contains(&"token_like") || kinds.contains(&"assignment"),
        "found {kinds:?}"
    );

    let mut masked = img.clone();
    let rects: Vec<RectF> = boxes
        .iter()
        .map(|(_, b)| {
            let b = b.inflate(4.0);
            RectF::new(b.x, b.y, b.w, b.h)
        })
        .collect();
    redact_regions(&mut masked, &rects, RedactMode::Box);
    let again = ocr(&masked.rgba, masked.w, masked.h).expect("ocr");
    let leaks = r.boxes(&again);
    assert!(leaks.is_empty(), "secrets still readable: {leaks:?}");
    // Ordinary text survives.
    let text: String = again
        .iter()
        .flat_map(|l| l.words.iter().map(|w| w.text.clone()))
        .collect::<Vec<_>>()
        .join(" ");
    assert!(text.to_lowercase().contains("build"), "{text}");
}
