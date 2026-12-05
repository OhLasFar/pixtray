//! U3: reads the text of captures in the background (Windows OCR, on
//! this PC only) so My captures can search what is written in them.
//! A few captures every round, lowest priority; secrets are masked before
//! the text is stored. An empty string marks "read, nothing found".

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use pixtray_core::ConfigHandle;

/// Captures read per round.
const BATCH: u32 = 4;

/// Start the indexer thread.
pub fn spawn(cfg: Arc<ConfigHandle>, root: PathBuf) {
    let _ = std::thread::Builder::new()
        .name("pixtray-text-index".into())
        .spawn(move || {
            // Let the app start first.
            std::thread::sleep(Duration::from_secs(20));
            loop {
                let busy = cfg.get().storage.index_text && round(&cfg, &root);
                std::thread::sleep(Duration::from_secs(if busy { 3 } else { 60 }));
            }
        });
}

/// Read one batch; `true` when there may be more to do.
fn round(cfg: &ConfigHandle, root: &std::path::Path) -> bool {
    let Ok(store) = pixtray_store::Store::open(root) else {
        return false;
    };
    let Ok(todo) = store.captures_missing_ocr(BATCH) else {
        return false;
    };
    if todo.is_empty() {
        return false;
    }
    // No redactor (a broken rule) = store nothing rather than secrets.
    let Ok(red) = pixtray_security::Redactor::new(&cfg.get().security.redact) else {
        return false;
    };
    for c in &todo {
        let text = read(&c.path)
            .map(|lines| masked_text(&red, &lines))
            .unwrap_or_default();
        let _ = store.set_ocr_text(&c.id, &text);
    }
    u32::try_from(todo.len()).is_ok_and(|n| n == BATCH)
}

/// Lines with secrets masked the way the `ocr` tool does it: words
/// covered by a secret match (found on the OCR boxes, so "ghp ABC..."
/// split by OCR still matches) become `[redacted]`, then the text rules
/// run on each line.
fn masked_text(red: &pixtray_security::Redactor, lines: &[pixtray_security::OcrLine]) -> String {
    let boxes: Vec<pixtray_security::BoxF> = red.boxes(lines).into_iter().map(|(_, b)| b).collect();
    let hit = |r: &pixtray_security::BoxF| {
        boxes
            .iter()
            .any(|b| r.x < b.x + b.w && b.x < r.x + r.w && r.y < b.y + b.h && b.y < r.y + r.h)
    };
    lines
        .iter()
        .map(|l| {
            let words: Vec<&str> = l
                .words
                .iter()
                .map(|w| {
                    if hit(&w.rect) {
                        "[redacted]"
                    } else {
                        w.text.as_str()
                    }
                })
                .collect();
            red.redact_text(&words.join(" ")).0
        })
        .collect::<Vec<_>>()
        .join(
            "
",
        )
}

/// OCR lines of an image file.
fn read(path: &std::path::Path) -> Option<Vec<pixtray_security::OcrLine>> {
    let img = image::open(path).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    pixtray_security::win::ocr(img.as_raw(), w, h).ok()
}
