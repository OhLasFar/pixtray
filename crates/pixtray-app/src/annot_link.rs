//! #51: an annotated copy stays editable.
//!
//! Saving annotations writes two things: the editable document
//! (`shot.pixtray.json`, vector objects only) next to the source image,
//! and a flattened copy (`shot-annot.png`) the user shares. The copy is
//! its own gallery item, so the user can rename it, file it in a folder
//! or open it in the editor. Its catalog row records the capture it was
//! drawn on (`annotations_json.edit_of = <source id>`): ids survive
//! renames and moves, so opening the copy opens the source with its
//! objects, and saving again rewrites the same copy wherever it is now.
//!
//! Copies saved before the link existed are found by name
//! (`<stem>-annot.png` next to `<stem>.png`); the link is then recorded.
//! When the source or its document is gone, the copy opens as a plain
//! image: nothing points at a missing file.

use std::path::{Path, PathBuf};

use pixtray_store::{Capture, Store};
use serde_json::{Value, json};

/// Key in a copy's `annotations_json` naming the source capture id.
const EDIT_OF: &str = "edit_of";

/// Suffix of the flattened copy's file stem.
const SUFFIX: &str = "-annot";

/// `shot.png` -> `shot-annot.png`, the default place of the copy.
#[must_use]
pub fn default_copy(source: &Path) -> PathBuf {
    let stem = source
        .file_stem()
        .map_or_else(|| "capture".into(), |s| s.to_string_lossy().into_owned());
    source.with_file_name(format!("{stem}{SUFFIX}.png"))
}

/// Does `source` have an editable document that fits it?
fn has_doc(source: &Path) -> bool {
    source.is_file() && pixtray_store::annotation_doc(source).is_file()
}

/// Same file on disk, however the two paths are spelled (relative to
/// the data root, absolute, or `\\?\` verbatim).
#[must_use]
pub fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

/// The catalog row of the file at `path`.
fn row(store: &Store, path: &Path) -> Option<Capture> {
    if let Ok(Some(c)) = store.capture_by_path(path) {
        return Some(c);
    }
    store
        .list_captures(u32::MAX)
        .ok()?
        .into_iter()
        .find(|c| same_file(&c.path, path))
}

fn edit_of(c: &Capture) -> Option<&str> {
    c.annotations_json.as_ref()?.get(EDIT_OF)?.as_str()
}

/// The image to open in the editor for `image`: its source when `image`
/// is an annotated copy whose source still has its document, else
/// `image` itself. Records the link for copies found by name.
#[must_use]
pub fn editable_source(store: Option<&Store>, image: &Path) -> PathBuf {
    let own = store.and_then(|s| row(s, image));
    if let (Some(s), Some(id)) = (store, own.as_ref().and_then(edit_of))
        && let Ok(Some(src)) = s.get_capture(id)
        && has_doc(&src.path)
    {
        return src.path;
    }
    let by_name = image
        .file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_suffix(SUFFIX))
        .map(|base| image.with_file_name(format!("{base}.png")))
        .filter(|p| has_doc(p));
    if let Some(src) = by_name {
        if let (Some(s), Some(copy)) = (store, own.as_ref()) {
            link(s, copy, &src);
        }
        return src;
    }
    image.to_path_buf()
}

/// Where the flattened copy of `source` goes: the existing copy, even
/// renamed or moved, else [`default_copy`].
#[must_use]
pub fn copy_path(store: Option<&Store>, source: &Path) -> PathBuf {
    store
        .and_then(|s| {
            let id = row(s, source)?.id;
            s.list_captures(u32::MAX)
                .ok()?
                .into_iter()
                .find(|c| edit_of(c) == Some(id.as_str()) && c.path.is_file())
                .map(|c| c.path)
        })
        .unwrap_or_else(|| default_copy(source))
}

/// Record on `copy`'s row that it was drawn on `source` (kept: any other
/// key already in `annotations_json`, such as an agent's label).
pub fn link(store: &Store, copy: &Capture, source: &Path) {
    let Some(src) = row(store, source) else {
        return;
    };
    if src.id == copy.id || edit_of(copy) == Some(src.id.as_str()) {
        return;
    }
    let mut v = match copy.annotations_json.clone() {
        Some(Value::Object(m)) => Value::Object(m),
        _ => json!({}),
    };
    v[EDIT_OF] = Value::String(src.id);
    let _ = store.set_annotations_json(&copy.id, &v);
}

/// Record the link for the copy stored at `copy_path`, if it has a row.
pub fn link_path(store: &Store, copy_path: &Path, source: &Path) {
    if let Some(copy) = row(store, copy_path) {
        link(store, &copy, source);
    }
}

/// Is `c` an annotated copy whose source can still be edited?
#[must_use]
pub fn is_editable_copy(store: &Store, c: &Capture) -> bool {
    editable_source(None, &c.path) != c.path
        || edit_of(c)
            .and_then(|id| store.get_capture(id).ok().flatten())
            .is_some_and(|src| has_doc(&src.path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixtray_store::{CaptureKind, NewCapture};

    fn add(store: &Store, name: &str) -> PathBuf {
        let path = store.captures_dir().join(name);
        std::fs::write(&path, b"png").expect("write");
        store
            .insert_capture(&NewCapture {
                kind: CaptureKind::Image,
                path: path.clone(),
                ..Default::default()
            })
            .expect("insert");
        path
    }

    fn doc(image: &Path) {
        std::fs::write(pixtray_store::annotation_doc(image), "{}").expect("doc");
    }

    #[test]
    fn a_copy_opens_its_source_after_a_rename_and_a_move() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Store::open(dir.path()).expect("store");
        let src = add(&store, "shot.png");
        doc(&src);
        let copy = add(&store, "shot-annot.png");
        // Found by name, and the link is recorded.
        assert_eq!(editable_source(Some(&store), &copy), src);
        // The user renames the copy and files it in a folder.
        let folder = store.captures_dir().join("bugs");
        std::fs::create_dir(&folder).expect("mkdir");
        let moved = folder.join("login error.png");
        std::fs::rename(&copy, &moved).expect("move");
        let id = store.capture_by_path(&copy).expect("q").expect("row").id;
        store.set_capture_path(&id, &moved).expect("path");
        assert_eq!(editable_source(Some(&store), &moved), src);
        // Saving again rewrites that copy, not a new shot-annot.png.
        assert_eq!(copy_path(Some(&store), &src), moved);
        assert!(is_editable_copy(
            &store,
            &store.capture_by_path(&moved).expect("q").expect("row")
        ));
    }

    #[test]
    fn without_its_document_a_copy_opens_as_itself() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Store::open(dir.path()).expect("store");
        let src = add(&store, "a.png");
        let copy = add(&store, "a-annot.png");
        assert_eq!(editable_source(Some(&store), &copy), copy);
        doc(&src);
        assert_eq!(editable_source(Some(&store), &copy), src);
        // The source is deleted with its document: the copy stands alone.
        std::fs::remove_file(&src).expect("rm");
        std::fs::remove_file(pixtray_store::annotation_doc(&src)).expect("rm doc");
        assert_eq!(editable_source(Some(&store), &copy), copy);
        assert_eq!(copy_path(Some(&store), &src), default_copy(&src));
    }

    #[test]
    fn a_plain_capture_is_its_own_source() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Store::open(dir.path()).expect("store");
        let p = add(&store, "plain.png");
        doc(&p);
        assert_eq!(editable_source(Some(&store), &p), p);
        assert_eq!(copy_path(Some(&store), &p), default_copy(&p));
        assert_eq!(editable_source(None, &p), p);
    }

    #[test]
    fn link_keeps_other_keys() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Store::open(dir.path()).expect("store");
        let src = add(&store, "s.png");
        let copy = add(&store, "s-annot.png");
        let row = store.capture_by_path(&copy).expect("q").expect("row");
        store
            .set_annotations_json(&row.id, &json!({ "label": "after" }))
            .expect("set");
        link_path(&store, &copy, &src);
        let row = store.capture_by_path(&copy).expect("q").expect("row");
        let v = row.annotations_json.expect("json");
        assert_eq!(v["label"], "after");
        assert!(v[EDIT_OF].is_string());
    }
}
