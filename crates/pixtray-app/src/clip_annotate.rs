//! Tray > « Annoter le presse-papiers »: open the editor on whatever the
//! clipboard holds. An image is saved as a capture first; copied files
//! and text references (`C:\...`, `@C:\...`, `file:///...`, `![](...)`)
//! are opened directly. A bundle folder opens each of its images, and
//! saving one updates the bundle's manifest (see the editor).

use std::path::{Path, PathBuf};

/// At most this many editor windows from one clipboard.
const MAX_OPEN: usize = 10;

const IMAGE_EXT: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "gif"];

/// Paths named by clipboard text: one per line, in any agent reference
/// format `PixTray` writes. Only paths that exist are kept.
#[must_use]
pub fn paths_from_text(text: &str) -> Vec<PathBuf> {
    text.lines()
        .filter_map(|l| {
            let mut s = l.trim().trim_matches('"');
            if let Some(md) = s.strip_prefix("![](").and_then(|r| r.strip_suffix(')')) {
                s = md;
            }
            s = s.strip_prefix('@').unwrap_or(s);
            let owned;
            if let Some(rest) = s.strip_prefix("file://") {
                owned = file_uri_path(rest);
                s = &owned;
            }
            let p = PathBuf::from(s);
            (!s.is_empty() && p.exists()).then_some(p)
        })
        .collect()
}

/// `file:///C:/a.png` -> `C:\a.png` on Windows, `file:///tmp/a.png` -> `/tmp/a.png` elsewhere.
fn file_uri_path(rest: &str) -> String {
    let rest = rest.trim_start_matches('/');
    #[cfg(target_os = "windows")]
    {
        rest.replace('/', "\\")
    }
    #[cfg(not(target_os = "windows"))]
    {
        format!("/{rest}")
    }
}

fn is_image(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_EXT.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Images to edit: bundle folders expand to their images, an annotated
/// copy (`x-annot.png`) maps back to its original so the same document
/// is reopened. Deduplicated, capped at [`MAX_OPEN`].
#[must_use]
pub fn expand(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for p in paths {
        let found: Vec<PathBuf> = if p.is_dir() {
            pixtray_bundle::Bundle::open(p)
                .map(|b| b.editable_images())
                .unwrap_or_default()
        } else if is_image(p) {
            let base = p
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_suffix("-annot"))
                .map(|b| p.with_file_name(format!("{b}.png")))
                .filter(|b| b.is_file());
            vec![base.unwrap_or_else(|| p.clone())]
        } else {
            Vec::new()
        };
        for f in found {
            if !out.contains(&f) {
                out.push(f);
            }
        }
    }
    out.truncate(MAX_OPEN);
    out
}

/// Read the clipboard and open one editor per image. Returns how many.
#[cfg(target_os = "windows")]
pub fn annotate_clipboard() -> Result<usize, String> {
    let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    let mut targets = cb.get().file_list().map(|l| expand(&l)).unwrap_or_default();
    if targets.is_empty() {
        targets = cb
            .get_text()
            .map(|t| expand(&paths_from_text(&t)))
            .unwrap_or_default();
    }
    if targets.is_empty() {
        let img = cb.get_image().map_err(|_| {
            crate::i18n::t("The clipboard holds no image, image file or bundle.").to_string()
        })?;
        targets.push(save_clipboard_image(&img)?);
    }
    for t in &targets {
        crate::hotkeys::open_editor(t, (0, 0))?;
    }
    Ok(targets.len())
}

/// Store a clipboard bitmap as a regular capture (it shows in the
/// gallery and the editor saves its annotated copy next to it).
#[cfg(target_os = "windows")]
fn save_clipboard_image(img: &arboard::ImageData<'_>) -> Result<PathBuf, String> {
    let (w, h) = (
        u32::try_from(img.width).map_err(|e| e.to_string())?,
        u32::try_from(img.height).map_err(|e| e.to_string())?,
    );
    let buf = image::RgbaImage::from_raw(w, h, img.bytes.to_vec())
        .ok_or(crate::i18n::t("unreadable clipboard image"))?;
    let root = pixtray_store::default_root().map_err(|e| e.to_string())?;
    let dir = crate::gallery::captures_dir(&root);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!(
        "presse-papiers-{}.png",
        pixtray_store::Store::new_id()
    ));
    buf.save(&path).map_err(|e| e.to_string())?;
    if let Ok(store) = pixtray_store::Store::open(&root) {
        let _ = store.insert_capture(&pixtray_store::NewCapture {
            kind: pixtray_store::CaptureKind::Image,
            path: path.clone(),
            w: Some(w),
            h: Some(h),
            sha256: pixtray_store::Store::sha256_file(&path).ok(),
            ..Default::default()
        });
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_references_and_bundles() {
        let d = tempfile::tempdir().expect("tmp");
        let a = d.path().join("a.png");
        std::fs::write(&a, b"x").expect("a");
        let annot = d.path().join("a-annot.png");
        std::fs::write(&annot, b"y").expect("annot");
        let shown = a.display().to_string();
        let text = format!(
            "{shown}\n@{shown}\nfile:///{}\n![]({})\nC:\\nope\\missing.png\n",
            shown.replace('\\', "/"),
            annot.display()
        );
        let got = paths_from_text(&text);
        assert_eq!(got.len(), 4, "{got:?}");
        // The annotated copy maps back to its original; duplicates go.
        assert_eq!(expand(&got), vec![a.clone()]);

        let mut b = pixtray_bundle::Bundle::create(d.path(), "B", None).expect("bundle");
        b.add_item(b"p1", pixtray_bundle::Item::default())
            .expect("i1");
        b.add_item(b"p2", pixtray_bundle::Item::default())
            .expect("i2");
        let imgs = expand(&[b.dir().to_path_buf()]);
        assert_eq!(imgs.len(), 2);
        assert!(imgs[0].ends_with("cap-0001.png"));
        assert!(expand(&[d.path().join("notes.txt")]).is_empty());
    }
}
