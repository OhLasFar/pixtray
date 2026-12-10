//! Capture gallery (U2): what the History page shows and every action on
//! it. Pure file + store logic, no window: unit-tested on every OS.
//!
//! Folders are real directories under `captures/` (one level), so the
//! Explorer view, agent references and the gallery always agree. A
//! rename or a move changes the file on disk and the store row together;
//! sidecars (`<stem>.pixtray.json`) follow their image.

use std::path::{Path, PathBuf};

use pixtray_store::{Capture, Store};
use serde::Serialize;

/// Longest file or folder name accepted from the UI.
const MAX_NAME: usize = 120;
/// Thumbnail long edge in pixels (sharp at 2x for a 240 px tile).
pub const THUMB_EDGE: u32 = 480;

/// One tile of the gallery.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Item {
    /// Capture ULID.
    pub id: String,
    /// File name with extension.
    pub name: String,
    /// Folder name under `captures/` (`""` = root, `null` = elsewhere).
    pub folder: Option<String>,
    /// Absolute path.
    pub path: String,
    /// Pixel size.
    pub w: u32,
    /// Pixel size.
    pub h: u32,
    /// Unix ms.
    pub created_at: i64,
    /// Bytes on disk.
    pub size: u64,
    /// Process of the captured window, when known.
    pub app: Option<String>,
    /// Window title, when known.
    pub title: Option<String>,
    /// `user`, `agent:<client>` or `cli`.
    pub source: String,
    /// Kept by retention.
    pub pinned: bool,
    /// Has an editable annotation document next to it.
    pub annotated: bool,
    /// Text read by OCR (secrets masked), for search; capped.
    pub text: Option<String>,
}

/// One folder of the sidebar.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Folder {
    /// Directory name.
    pub name: String,
    /// Captures inside.
    pub count: usize,
}

/// Everything the gallery page needs.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Listing {
    /// Newest first.
    pub items: Vec<Item>,
    /// Sorted by name.
    pub folders: Vec<Folder>,
}

/// `<root>/captures`.
#[must_use]
pub fn captures_dir(root: &Path) -> PathBuf {
    root.join("captures")
}

/// `<root>/thumbs`.
#[must_use]
pub fn thumbs_dir(root: &Path) -> PathBuf {
    root.join("thumbs")
}

/// Cached thumbnail of a capture.
#[must_use]
pub fn thumb_path(root: &Path, id: &str) -> PathBuf {
    thumbs_dir(root).join(format!("{id}.png"))
}

/// Editor document next to an image.
#[must_use]
pub fn sidecar(image: &Path) -> PathBuf {
    pixtray_store::annotation_doc(image)
}

fn folder_of(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(captures_dir(root)).ok()?;
    let mut parts = rel.components();
    let first = parts.next()?;
    match parts.next() {
        None => Some(String::new()),
        Some(_) if parts.next().is_none() => Some(first.as_os_str().to_string_lossy().into_owned()),
        Some(_) => None,
    }
}

fn to_item(root: &Path, c: &Capture) -> Item {
    let size = c
        .size_bytes
        .or_else(|| std::fs::metadata(&c.path).ok().map(|m| m.len()))
        .unwrap_or(0);
    Item {
        id: c.id.clone(),
        name: c
            .path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
        folder: folder_of(root, &c.path),
        path: c.path.display().to_string(),
        w: c.w.unwrap_or(0),
        h: c.h.unwrap_or(0),
        created_at: c.created_at,
        size,
        app: c.window_process.clone(),
        title: c.window_title.clone(),
        source: c.source.as_str(),
        pinned: c.pinned,
        annotated: sidecar(&c.path).exists(),
        text: c
            .ocr_text
            .as_ref()
            .filter(|t| !t.is_empty())
            .map(|t| t.chars().take(4000).collect()),
    }
}

/// B4: contact sheet items from image files (captions = file names).
#[must_use]
pub fn sheet_items(paths: &[PathBuf]) -> Vec<pixtray_annotate::sheet::SheetItem> {
    paths
        .iter()
        .filter_map(|p| {
            let img = image::open(p).ok()?.to_rgba8();
            let (w, h) = img.dimensions();
            Some(pixtray_annotate::sheet::SheetItem {
                image: pixtray_annotate::Image::new(w, h, img.into_raw()).ok()?,
                caption: p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            })
        })
        .collect()
}

/// B4: contact sheet(s) of the selected captures, saved in My captures;
/// returns the new files.
pub fn make_contact_sheet(store: &Store, ids: &[String]) -> Result<Vec<PathBuf>, String> {
    let caps: Vec<Capture> = ids
        .iter()
        .map(|id| get(store, id))
        .collect::<Result<_, _>>()?;
    let paths: Vec<PathBuf> = caps
        .iter()
        .filter(|c| c.kind == pixtray_store::CaptureKind::Image)
        .map(|c| c.path.clone())
        .collect();
    let items = sheet_items(&paths);
    if items.is_empty() {
        return Err(crate::i18n::t("No image in the selection.").into());
    }
    let sheets =
        pixtray_annotate::sheet::contact_sheets(&items, pixtray_annotate::sheet::SHEET_MAX)
            .map_err(|e| e.to_string())?;
    let stamp = Store::new_id();
    let mut out = Vec::new();
    for (i, s) in sheets.iter().enumerate() {
        let name = if sheets.len() == 1 {
            format!("contact-sheet-{stamp}.png")
        } else {
            format!("contact-sheet-{stamp}-{}.png", i + 1)
        };
        let path = store.captures_dir().join(name);
        let png = s.encode_png().map_err(|e| e.to_string())?;
        std::fs::write(&path, &png).map_err(|e| e.to_string())?;
        let _ = store.insert_capture(&pixtray_store::NewCapture {
            kind: pixtray_store::CaptureKind::Image,
            path: path.clone(),
            w: Some(s.w),
            h: Some(s.h),
            size_bytes: Some(png.len() as u64),
            ..Default::default()
        });
        out.push(path);
    }
    Ok(out)
}

/// Every capture whose file still exists, plus the folders.
pub fn list(store: &Store) -> Result<Listing, String> {
    let root = store.root();
    let items: Vec<Item> = store
        .list_captures(u32::MAX)
        .map_err(|e| e.to_string())?
        .iter()
        .filter(|c| c.path.is_file())
        .map(|c| {
            let mut item = to_item(root, c);
            // An annotated copy reopens its objects in the editor (#51).
            item.annotated = item.annotated || crate::annot_link::is_editable_copy(store, c);
            item
        })
        .collect();
    let mut folders: Vec<Folder> = std::fs::read_dir(captures_dir(root))
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .map(|name| Folder {
                    count: items
                        .iter()
                        .filter(|i| i.folder.as_deref() == Some(name.as_str()))
                        .count(),
                    name,
                })
                .collect()
        })
        .unwrap_or_default();
    folders.sort_by_key(|f| f.name.to_lowercase());
    Ok(Listing { items, folders })
}

/// Validate a file or folder name typed by the user: no path syntax, no
/// Windows reserved device name, no trailing dot or space.
pub fn clean_name(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(crate::i18n::t("The name is empty.").into());
    }
    if s.chars().count() > MAX_NAME {
        return Err(crate::i18n::tf("{} characters at most.", &[&MAX_NAME]));
    }
    if let Some(c) = s.chars().find(|c| {
        matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control()
    }) {
        return Err(crate::i18n::tf("Forbidden character: {}", &[&c]));
    }
    if s.ends_with('.') || s == ".." {
        return Err(crate::i18n::t("The name cannot end with a dot.").into());
    }
    let base = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((base.starts_with("COM") || base.starts_with("LPT"))
            && base.len() == 4
            && base.as_bytes()[3].is_ascii_digit());
    if reserved {
        return Err(crate::i18n::tf("{} is a name reserved by Windows.", &[&s]));
    }
    Ok(s.to_string())
}

/// `dir/stem.ext`, or `dir/stem (2).ext` and up when taken.
fn free_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let name = |n: u32| {
        let base = if n < 2 {
            stem.to_string()
        } else {
            format!("{stem} ({n})")
        };
        if ext.is_empty() {
            base
        } else {
            format!("{base}.{ext}")
        }
    };
    (1..100_000)
        .map(|n| dir.join(name(n)))
        .find(|p| !p.exists())
        .unwrap_or_else(|| dir.join(name(1)))
}

fn ext_of(p: &Path) -> String {
    p.extension()
        .map_or_else(String::new, |e| e.to_string_lossy().into_owned())
}

/// Move a capture file (and its sidecar) and update the store row.
fn relocate(store: &Store, cap: &Capture, to: &Path) -> Result<PathBuf, String> {
    if to == cap.path {
        return Ok(to.to_path_buf());
    }
    std::fs::rename(&cap.path, to).map_err(|e| format!("{}: {e}", cap.path.display()))?;
    let side = sidecar(&cap.path);
    if side.exists() {
        let _ = std::fs::rename(&side, sidecar(to));
    }
    store
        .set_capture_path(&cap.id, to)
        .map_err(|e| e.to_string())?;
    Ok(to.to_path_buf())
}

fn get(store: &Store, id: &str) -> Result<Capture, String> {
    store
        .get_capture(id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| crate::i18n::t("This capture no longer exists.").to_string())
}

/// Rename a capture; the extension is kept and added when missing.
pub fn rename(store: &Store, id: &str, new_name: &str) -> Result<PathBuf, String> {
    let cap = get(store, id)?;
    let name = clean_name(new_name)?;
    let ext = ext_of(&cap.path);
    let stem = name
        .strip_suffix(&format!(".{ext}"))
        .filter(|s| !s.is_empty())
        .unwrap_or(&name);
    let dir = cap.path.parent().ok_or("chemin sans dossier")?;
    let target = dir.join(if ext.is_empty() {
        stem.to_string()
    } else {
        format!("{stem}.{ext}")
    });
    if target != cap.path && target.exists() {
        return Err(crate::i18n::tf("{} already exists.", &[&target.display()]));
    }
    relocate(store, &cap, &target)
}

/// Move captures into `folder` (`""` = captures root). Name clashes get
/// a ` (2)` suffix instead of overwriting.
pub fn move_to(store: &Store, ids: &[String], folder: &str) -> Result<usize, String> {
    let dir = if folder.is_empty() {
        captures_dir(store.root())
    } else {
        captures_dir(store.root()).join(clean_name(folder)?)
    };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut moved = 0;
    for id in ids {
        let cap = get(store, id)?;
        if cap.path.parent() == Some(dir.as_path()) {
            continue;
        }
        let stem = cap
            .path
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        let to = free_path(&dir, &stem, &ext_of(&cap.path));
        relocate(store, &cap, &to)?;
        moved += 1;
    }
    Ok(moved)
}

/// Create an empty folder.
pub fn create_folder(root: &Path, name: &str) -> Result<String, String> {
    let name = clean_name(name)?;
    let dir = captures_dir(root).join(&name);
    if dir.exists() {
        return Err(crate::i18n::tf("The folder {} already exists.", &[&name]));
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(name)
}

/// Rename a folder and repoint every capture inside.
pub fn rename_folder(store: &Store, from: &str, to: &str) -> Result<String, String> {
    let from = clean_name(from)?;
    let to = clean_name(to)?;
    let base = captures_dir(store.root());
    let (src, dst) = (base.join(&from), base.join(&to));
    if !src.is_dir() {
        return Err(crate::i18n::tf("The folder {} no longer exists.", &[&from]));
    }
    if dst.exists() && !from.eq_ignore_ascii_case(&to) {
        return Err(crate::i18n::tf("The folder {} already exists.", &[&to]));
    }
    let inside: Vec<Capture> = store
        .list_captures(u32::MAX)
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|c| c.path.parent() == Some(src.as_path()))
        .collect();
    std::fs::rename(&src, &dst).map_err(|e| e.to_string())?;
    for c in inside {
        if let Some(n) = c.path.file_name() {
            store
                .set_capture_path(&c.id, &dst.join(n))
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(to)
}

/// Delete captures: store row, file, sidecar and thumbnail.
pub fn delete(store: &Store, ids: &[String]) -> Result<usize, String> {
    let mut n = 0;
    for id in ids {
        if let Some(cap) = store.delete_capture(id).map_err(|e| e.to_string())? {
            let _ = std::fs::remove_file(&cap.path);
            let _ = std::fs::remove_file(sidecar(&cap.path));
            let _ = std::fs::remove_file(thumb_path(store.root(), id));
            n += 1;
        }
    }
    Ok(n)
}

/// Delete a folder with every capture inside.
pub fn delete_folder(store: &Store, name: &str) -> Result<usize, String> {
    let name = clean_name(name)?;
    let dir = captures_dir(store.root()).join(&name);
    let ids: Vec<String> = store
        .list_captures(u32::MAX)
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|c| c.path.parent() == Some(dir.as_path()))
        .map(|c| c.id)
        .collect();
    let n = delete(store, &ids)?;
    if dir.is_dir() {
        std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    Ok(n)
}

/// Pin or unpin (kept by retention).
pub fn pin(store: &Store, ids: &[String], on: bool) -> Result<(), String> {
    for id in ids {
        store.set_pinned(id, on).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Absolute paths of the given captures, in the given order.
pub fn paths(store: &Store, ids: &[String]) -> Result<Vec<PathBuf>, String> {
    ids.iter()
        .map(|id| get(store, id).map(|c| c.path))
        .collect()
}

/// One agent reference per line, in the configured format (H4).
#[must_use]
pub fn references(paths: &[PathBuf], fmt: crate::hotkeys::RefFormat) -> String {
    paths
        .iter()
        .map(|p| crate::hotkeys::format_ref(p, fmt))
        .collect::<Vec<_>>()
        .join("\n")
}

fn is_video(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4"))
}

/// First frame of a video for its thumbnail (issue #8: `image` cannot
/// read MP4, so the card stayed on "preview…" forever). A video that
/// cannot be decoded gets a plain dark frame rather than no thumbnail.
fn video_poster(src: &Path) -> image::DynamicImage {
    let mut first: Option<image::RgbaImage> = None;
    let _ =
        pixtray_media::frames::for_each(src, std::time::Duration::ZERO, &mut |_, w, h, rgba| {
            first = image::RgbaImage::from_raw(w, h, rgba.to_vec());
            false
        });
    first.map_or_else(
        || {
            tracing::warn!(path = %src.display(), "no frame to make a video thumbnail");
            image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
                320,
                180,
                image::Rgba([28, 23, 32, 255]),
            ))
        },
        image::DynamicImage::ImageRgba8,
    )
}

/// Write a missing thumbnail (long edge [`THUMB_EDGE`]). Returns `true`
/// when one was written.
pub fn ensure_thumb(root: &Path, id: &str, src: &Path) -> Result<bool, String> {
    let dst = thumb_path(root, id);
    if dst.exists() {
        return Ok(false);
    }
    let img = if is_video(src) {
        video_poster(src)
    } else {
        image::open(src).map_err(|e| e.to_string())?
    };
    let small = if img.width().max(img.height()) > THUMB_EDGE {
        img.thumbnail(THUMB_EDGE, THUMB_EDGE)
    } else {
        img
    };
    std::fs::create_dir_all(thumbs_dir(root)).map_err(|e| e.to_string())?;
    let tmp = dst.with_extension("tmp");
    small
        .save_with_format(&tmp, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &dst).map_err(|e| e.to_string())?;
    Ok(true)
}

/// Copy the selection into a new sealed bundle (one folder + manifest an
/// agent reads with a single path). Returns the bundle directory.
pub fn make_bundle(store: &Store, ids: &[String], name: Option<&str>) -> Result<PathBuf, String> {
    if ids.is_empty() {
        return Err(crate::i18n::t("No capture selected.").into());
    }
    let caps: Vec<Capture> = ids
        .iter()
        .map(|id| get(store, id))
        .collect::<Result<_, _>>()?;
    let id = Store::new_id();
    let name = name.map(clean_name).transpose()?;
    let mut b = pixtray_bundle::Bundle::create(store.root(), &id, name.as_deref())?;
    b.set_source("gallery")?;
    let bundle_row = store
        .insert_bundle(name.as_deref(), b.dir(), None, false)
        .map_err(|e| e.to_string())?;
    for (pos, c) in caps.iter().enumerate() {
        let bytes = std::fs::read(&c.path).map_err(|e| format!("{}: {e}", c.path.display()))?;
        let ext = ext_of(&c.path);
        b.add_encoded(
            &bytes,
            if ext.is_empty() { "png" } else { &ext },
            pixtray_bundle::Item {
                kind: "image".into(),
                w: c.w.unwrap_or(0),
                h: c.h.unwrap_or(0),
                scale: c.scale.unwrap_or(1.0),
                window_title: c.window_title.clone(),
                window_process: c.window_process.clone(),
                captured_ms: c.created_at,
                ..pixtray_bundle::Item::default()
            },
        )?;
        let _ = store.add_to_bundle(&bundle_row, &c.id, u32::try_from(pos).unwrap_or(u32::MAX));
    }
    // B4: the whole bundle in one picture, next to the manifest.
    let images: Vec<PathBuf> = caps
        .iter()
        .filter(|c| c.kind == pixtray_store::CaptureKind::Image)
        .map(|c| c.path.clone())
        .collect();
    if images.len() > 1
        && let Ok(sheets) = pixtray_annotate::sheet::contact_sheets(
            &sheet_items(&images),
            pixtray_annotate::sheet::SHEET_MAX,
        )
        && let Some(first) = sheets.first()
        && let Ok(png) = first.encode_png()
    {
        let _ = std::fs::write(b.dir().join("contact-sheet.png"), png);
    }
    let dir = b.seal()?;
    let manifest = serde_json::to_value(b.manifest()).map_err(|e| e.to_string())?;
    store
        .seal_bundle(&bundle_row, &manifest)
        .map_err(|e| e.to_string())?;
    Ok(dir)
}

#[cfg(test)]
#[allow(clippy::many_single_char_names)]
mod tests {
    use super::*;

    fn png(path: &Path) {
        image::RgbaImage::from_pixel(900, 300, image::Rgba([255, 0, 120, 255]))
            .save(path)
            .expect("png");
    }

    fn add(store: &Store, rel: &str) -> String {
        let p = captures_dir(store.root()).join(rel);
        std::fs::create_dir_all(p.parent().expect("parent")).expect("dir");
        png(&p);
        store
            .insert_capture(&pixtray_store::NewCapture {
                kind: pixtray_store::CaptureKind::Image,
                path: p,
                w: Some(900),
                h: Some(300),
                ..Default::default()
            })
            .expect("insert")
    }

    fn setup() -> (tempfile::TempDir, Store) {
        let d = tempfile::tempdir().expect("tmp");
        let s = Store::open(d.path()).expect("store");
        (d, s)
    }

    #[test]
    fn names_are_validated() {
        assert_eq!(clean_name("  bug login  ").as_deref(), Ok("bug login"));
        for bad in [
            "", "a/b", "a\\b", "x:y", "what?", "CON", "com1.png", "dot.", "..",
        ] {
            assert!(clean_name(bad).is_err(), "{bad:?} accepted");
        }
        assert!(clean_name("console").is_ok());
        assert!(clean_name(&"x".repeat(121)).is_err());
    }

    #[test]
    fn list_rename_move_delete_round_trip() {
        let (_d, s) = setup();
        let a = add(&s, "a.png");
        let b = add(&s, "b.png");
        std::fs::write(sidecar(&captures_dir(s.root()).join("a.png")), "{}").expect("side");

        let l = list(&s).expect("list");
        assert_eq!(l.items.len(), 2);
        assert!(l.items.iter().all(|i| i.folder.as_deref() == Some("")));
        assert!(l.items.iter().find(|i| i.id == a).expect("a").annotated);

        let p = rename(&s, &a, "login cassé").expect("rename");
        assert!(p.ends_with("login cassé.png") && p.is_file());
        assert!(sidecar(&p).is_file(), "sidecar follows the image");
        assert!(rename(&s, &b, "login cassé").is_err(), "no overwrite");

        create_folder(s.root(), "Projet X").expect("folder");
        assert_eq!(
            move_to(&s, &[a.clone(), b.clone()], "Projet X").expect("move"),
            2
        );
        let l = list(&s).expect("list");
        assert_eq!(
            l.folders,
            vec![Folder {
                name: "Projet X".into(),
                count: 2
            }]
        );

        rename_folder(&s, "Projet X", "Projet Y").expect("rename folder");
        let l = list(&s).expect("list");
        assert!(
            l.items
                .iter()
                .all(|i| i.folder.as_deref() == Some("Projet Y"))
        );
        assert!(l.items.iter().all(|i| Path::new(&i.path).is_file()));

        assert_eq!(delete(&s, std::slice::from_ref(&a)).expect("del"), 1);
        assert!(!p.exists());
        assert_eq!(delete_folder(&s, "Projet Y").expect("del folder"), 1);
        let l = list(&s).expect("list");
        assert!(l.items.is_empty() && l.folders.is_empty());
    }

    #[test]
    fn move_never_overwrites() {
        let (_d, s) = setup();
        let a = add(&s, "same.png");
        let _b = add(&s, "F/same.png");
        move_to(&s, std::slice::from_ref(&a), "F").expect("move");
        let p = s.get_capture(&a).expect("get").expect("row").path;
        assert!(p.ends_with("same (2).png"), "{}", p.display());
    }

    #[test]
    fn thumbs_and_bundles() {
        let (_d, s) = setup();
        let a = add(&s, "a.png");
        let b = add(&s, "b.png");
        let src = captures_dir(s.root()).join("a.png");
        assert!(ensure_thumb(s.root(), &a, &src).expect("thumb"));
        assert!(!ensure_thumb(s.root(), &a, &src).expect("cached"));
        let t = image::open(thumb_path(s.root(), &a)).expect("open thumb");
        assert_eq!((t.width(), t.height()), (THUMB_EDGE, 160));

        let dir = make_bundle(&s, &[a, b], Some("bug")).expect("bundle");
        let m: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).expect("manifest"))
                .expect("json");
        assert_eq!(m["items"].as_array().map(Vec::len), Some(2));
        assert_eq!(m["sealed"], true);
    }

    #[test]
    fn references_one_per_line() {
        let ps = vec![PathBuf::from("C:\\a.png"), PathBuf::from("C:\\b.png")];
        assert_eq!(
            references(&ps, crate::hotkeys::RefFormat::AtPath),
            "@C:\\a.png\n@C:\\b.png"
        );
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn mp4_recordings_get_a_thumbnail() {
        let d = tempfile::tempdir().expect("tmp");
        let out = d.path().join("rec.mp4");
        let area = pixtray_media::Area {
            x: 0,
            y: 0,
            w: 320,
            h: 240,
        };
        let r = pixtray_media::Recorder::start(area, pixtray_media::MediaKind::Mp4, &out)
            .expect("start");
        std::thread::sleep(std::time::Duration::from_millis(500));
        r.stop().expect("stop");
        assert!(ensure_thumb(d.path(), "vid", &out).expect("thumb"));
        let t = image::open(thumb_path(d.path(), "vid")).expect("png");
        assert!(
            t.width() >= 300 && t.height() >= 220,
            "{}x{}",
            t.width(),
            t.height()
        );
    }
}
