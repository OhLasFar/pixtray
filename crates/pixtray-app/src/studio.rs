//! PixTray Studio: the annotation editor as a WebView2 page
//! (`web/studio.html`, same look as the `PixTray` window). The page edits
//! the `.pixtray.json` document live on a canvas, effects included; every
//! export goes through [`pixtray_annotate::render`], the engine agents and
//! `annotate_capture` use, so what is saved is what agents see.
//!
//! `pixtray edit <image>` opens it (one process per image); without the
//! WebView2 runtime the native editor (`editor.rs`) is the fallback.
//! The image's folder is mapped read-only at `https://studio.pixtray/`.

#![cfg(target_os = "windows")]
#![allow(clippy::needless_pass_by_value, clippy::doc_markdown)]

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use pixtray_annotate::{Document, Image};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::editor::{EditorArgs, doc_path};
use crate::webhost;

const CLASS: &str = "PixTrayStudio";
const PAGE: &str = include_str!("web/studio.html");
const HOST: &str = "studio.pixtray";

struct Studio {
    args: EditorArgs,
    src: Image,
    doc: Document,
}

thread_local! {
    static STUDIO: RefCell<Option<Studio>> = const { RefCell::new(None) };
    static DIRTY: Cell<bool> = const { Cell::new(false) };
}

/// Page -> host messages.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Msg {
    Ready,
    Dirty {
        dirty: bool,
    },
    Save {
        action: String,
        doc: Value,
        rev: u64,
    },
    Close,
}

/// Open the studio on `args.image` (blocking until it closes).
pub fn run(mut args: EditorArgs) -> Result<(), String> {
    // An annotated copy opens its source with the objects still editable
    // (#51); saving rewrites that copy.
    let store = pixtray_store::Store::open_default().ok();
    args.image = crate::annot_link::editable_source(store.as_ref(), &args.image);
    drop(store);
    if !webhost::runtime_available() {
        return crate::editor::run(args);
    }
    let img = image::open(&args.image)
        .map_err(|e| format!("{}: {e}", args.image.display()))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    let src = Image::new(w, h, img.into_raw()).map_err(|e| e.to_string())?;
    let doc = load_doc(&args, w, h);
    let dir = args
        .image
        .parent()
        .map(Path::to_path_buf)
        .ok_or(crate::i18n::t("image without a folder"))?;
    let root = pixtray_store::default_root().map_err(|e| e.to_string())?;
    let name = file_name(&args.image);
    let fallback_args = args.clone();
    STUDIO.with(|s| *s.borrow_mut() = Some(Studio { args, src, doc }));
    webhost::open(webhost::Spec {
        class: CLASS,
        title: format!("{name} · PixTray Studio"),
        size: (1440, 900),
        min: (900, 560),
        maximized: true,
        page: webhost::with_fonts(PAGE),
        mappings: vec![(HOST.into(), dir)],
        data_dir: root.join("WebView2"),
        on_message: Box::new(on_message),
        on_copydata: Box::new(|_| {}),
        on_app: Box::new(|| {}),
        on_close: Box::new(|| {
            !DIRTY.with(Cell::get)
                || crate::win_ui::confirm(
                    "PixTray Studio",
                    crate::i18n::t("Annotations are not saved. Close anyway?"),
                )
        }),
        on_fail: Box::new(move || {
            let _ = crate::editor::run(fallback_args.clone());
        }),
    })?;
    webhost::run_loop();
    Ok(())
}

/// The editable document next to the image, or a fresh one.
fn load_doc(args: &EditorArgs, w: u32, h: u32) -> Document {
    let mut doc = std::fs::read_to_string(doc_path(&args.image))
        .ok()
        .and_then(|s| Document::from_json(&s).ok())
        .filter(|d| (d.source.w, d.source.h) == (w, h))
        .unwrap_or_else(|| Document::new(w, h));
    if doc.source.origin == (0, 0) {
        doc.source.origin = args.origin;
    }
    doc
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn post(v: &Value) {
    webhost::post(v);
}

fn toast(ok: bool, message: &str) {
    post(&json!({ "type": "toast", "ok": ok, "message": message }));
}

fn on_message(json: &str) {
    let msg: Msg = match serde_json::from_str(json) {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!("studio: bad message {e}");
            return;
        }
    };
    match msg {
        Msg::Ready => STUDIO.with(|s| {
            if let Some(s) = s.borrow().as_ref() {
                let name = file_name(&s.args.image);
                post(&json!({
                    "type": "init",
                    "name": name,
                    "path": s.args.image.display().to_string(),
                    "image_url": format!("https://{HOST}/{}", url_escape(&name)),
                    "doc": s.doc,
                    "lang": crate::i18n::code(),
                    "light": crate::win_ui::light_theme_setting(),
                }));
            }
        }),
        Msg::Dirty { dirty } => DIRTY.with(|d| d.set(dirty)),
        Msg::Close => {
            let allow = !DIRTY.with(Cell::get)
                || crate::win_ui::confirm(
                    "PixTray Studio",
                    crate::i18n::t("Annotations are not saved. Close anyway?"),
                );
            if allow {
                webhost::destroy();
            }
        }
        Msg::Save { action, doc, rev } => {
            let r = STUDIO.with(|s| {
                let mut g = s.borrow_mut();
                let st = g.as_mut().ok_or("studio closed")?;
                st.doc = parse_doc(doc, st)?;
                do_action(st, &action)
            });
            match r {
                Ok((message, saved)) => post(&json!({
                    "type": "saved",
                    "message": message,
                    "rev": saved.then_some(rev),
                })),
                Err(e) => toast(false, &e),
            }
        }
    }
}

/// Percent-encode one path segment for the virtual host URL.
fn url_escape(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The page's document, with the source facts kept from our side (the
/// page edits objects and the output transform only).
fn parse_doc(v: Value, st: &Studio) -> Result<Document, String> {
    let mut d: Document =
        serde_json::from_value(v).map_err(|e| crate::i18n::tf("invalid document: {}", &[&e]))?;
    d.source.clone_from(&st.doc.source);
    if d.objects.len() > 5000 {
        return Err(crate::i18n::t("too many objects").into());
    }
    Ok(d)
}

fn render(st: &Studio) -> Result<Image, String> {
    pixtray_annotate::render(&st.doc, &st.src).map_err(|e| e.to_string())
}

fn ref_format() -> crate::hotkeys::RefFormat {
    pixtray_store::default_root()
        .ok()
        .and_then(|r| pixtray_core::ConfigHandle::open(r.join("config.toml")).ok())
        .map(|(c, _)| crate::hotkeys::RefFormat::parse(&c.get().shortcuts.agent_ref))
        .unwrap_or_default()
}

/// Run one export action. Returns the message and whether the document
/// is now saved on disk.
#[allow(clippy::too_many_lines)]
fn do_action(st: &Studio, action: &str) -> Result<(String, bool), String> {
    match action {
        "save" => save(st).map(|p| (crate::i18n::tf("Saved: {}", &[&file_name(&p)]), true)),
        "copy" => {
            let img = render(st)?;
            arboard::Clipboard::new()
                .and_then(|mut cb| {
                    cb.set_image(arboard::ImageData {
                        width: img.w as usize,
                        height: img.h as usize,
                        bytes: std::borrow::Cow::Owned(img.rgba),
                    })
                })
                .map_err(|e| e.to_string())?;
            Ok((
                crate::i18n::t("Image copied: paste it anywhere").into(),
                false,
            ))
        }
        "copy_ref" => {
            let p = save(st)?;
            crate::clipboard_files::copy_file_and_text(
                &[p.as_path()],
                &crate::hotkeys::format_ref(&p, ref_format()),
            )?;
            Ok((
                crate::i18n::tf("Saved, reference copied: {}", &[&file_name(&p)]),
                true,
            ))
        }
        "save_as" => {
            let img = render(st)?;
            let name = file_name(&export_path(&st.args.image));
            let Some(path) = crate::win_ui::save_as(&name, st.args.image.parent()) else {
                return Ok((crate::i18n::t("Cancelled").into(), false));
            };
            let fmt = match path
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .as_deref()
            {
                Some("jpg" | "jpeg") => "jpeg",
                Some("webp") => "webp",
                _ => "png",
            };
            let frame = pixtray_capture::Frame {
                data: pixtray_capture::FrameData::Rgba8(img.rgba.clone()),
                w: img.w,
                h: img.h,
                scale: 1.0,
                origin: st.doc.source.origin,
                timestamp: std::time::SystemTime::now(),
                backend: "studio",
                hdr: false,
            };
            let bytes = pixtray_capture::ExportFormat::parse(fmt, 90)
                .and_then(|f| {
                    pixtray_capture::encode(
                        &frame,
                        &pixtray_capture::ExportOpts {
                            format: f,
                            metadata: true,
                            optimize_png: false,
                        },
                        &pixtray_capture::ExportMeta::default(),
                    )
                })
                .map_err(|e| e.to_string())?;
            std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
            catalog(&path, &img);
            Ok((crate::i18n::tf("Saved: {}", &[&path.display()]), false))
        }
        "bundle" | "agent" => {
            let dir = add_to_bundle(st)?;
            if action == "agent" {
                crate::hotkeys::copy_path(&dir, ref_format())?;
                Ok((
                    crate::i18n::tf("Sent to the agent, path copied: {}", &[&dir.display()]),
                    false,
                ))
            } else {
                Ok((
                    crate::i18n::tf("Added to the bundle: {}", &[&dir.display()]),
                    false,
                ))
            }
        }
        "steps" => {
            let anns = pixtray_annotate::steps::annotations(&st.doc);
            if anns.is_empty() {
                return Err(crate::i18n::t("No numbered step to copy").into());
            }
            let md = pixtray_annotate::steps::markdown(&anns);
            arboard::Clipboard::new()
                .and_then(|mut cb| cb.set_text(md))
                .map_err(|e| e.to_string())?;
            Ok((
                crate::i18n::tf("{} step(s) copied as Markdown", &[&anns.len()]),
                false,
            ))
        }
        other => Err(crate::i18n::tf("Unknown action: {}", &[&other])),
    }
}

/// Annotated PNG + `.pixtray.json` next to the capture, history row, and
/// the bundle manifest when the image belongs to a bundle.
fn save(st: &Studio) -> Result<PathBuf, String> {
    let img = render(st)?;
    let out = export_path(&st.args.image);
    let png = img.encode_png().map_err(|e| e.to_string())?;
    std::fs::write(&out, &png).map_err(|e| crate::i18n::tf("cannot write: {}", &[&e]))?;
    let json = st.doc.to_json().map_err(|e| e.to_string())?;
    std::fs::write(doc_path(&st.args.image), json).map_err(|e| e.to_string())?;
    if let Some(dir) = st
        .args
        .image
        .parent()
        .filter(|d| d.join("manifest.json").is_file())
        && let Ok(mut b) = pixtray_bundle::Bundle::open(dir)
    {
        b.set_annotated(
            &file_name(&st.args.image),
            &file_name(&out),
            &png,
            pixtray_annotate::steps::annotations(&st.doc),
        )?;
    }
    catalog(&out, &img);
    if let Ok(store) = pixtray_store::Store::open_default() {
        crate::annot_link::link_path(&store, &out, &st.args.image);
    }
    Ok(out)
}

/// The annotated copy of `image`: where it already is (renamed or moved
/// in the gallery), else `<stem>-annot.png` next to it.
fn export_path(image: &Path) -> PathBuf {
    let store = pixtray_store::Store::open_default().ok();
    crate::annot_link::copy_path(store.as_ref(), image)
}

fn add_to_bundle(st: &Studio) -> Result<PathBuf, String> {
    let img = render(st)?;
    let png = img.encode_png().map_err(|e| e.to_string())?;
    let root = pixtray_store::default_root().map_err(|e| e.to_string())?;
    let dir = if let Some(d) = pixtray_bundle::active(&root) {
        d
    } else {
        let id = pixtray_store::Store::new_id();
        let b = pixtray_bundle::Bundle::create(&root, &id, None)?;
        pixtray_bundle::set_active(&root, Some(b.dir()))?;
        b.dir().to_path_buf()
    };
    let mut b = pixtray_bundle::Bundle::open(&dir)?;
    b.add_encoded(
        &png,
        "png",
        pixtray_bundle::Item {
            kind: "annotated".into(),
            w: img.w,
            h: img.h,
            scale: 1.0,
            captured_ms: pixtray_store::Store::now_ms(),
            origin: Some(st.doc.source.origin),
            annotations: pixtray_annotate::steps::annotations(&st.doc),
            ..Default::default()
        },
    )?;
    Ok(dir)
}

/// Record an export in the history (gallery), once per file.
fn catalog(path: &Path, img: &Image) {
    if let Ok(store) = pixtray_store::Store::open_default() {
        let exists = store
            .list_captures(u32::MAX)
            .unwrap_or_default()
            .iter()
            .any(|c| c.path == path);
        if !exists {
            let _ = store.insert_capture(&pixtray_store::NewCapture {
                kind: pixtray_store::CaptureKind::Image,
                path: path.to_path_buf(),
                w: Some(img.w),
                h: Some(img.h),
                sha256: pixtray_store::Store::sha256_file(path).ok(),
                ..Default::default()
            });
        }
        // The gallery thumbnail is stale after a re-save.
        if let Some(c) = store
            .list_captures(u32::MAX)
            .unwrap_or_default()
            .into_iter()
            .find(|c| c.path == path)
        {
            let _ = std::fs::remove_file(crate::gallery::thumb_path(store.root(), &c.id));
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn page_is_local_only() {
        let p = crate::webhost::with_fonts(super::PAGE);
        assert!(p.contains("default-src 'none'"));
        let p = p.replace("http://www.w3.org/2000/svg", "");
        assert!(!p.contains("http://"));
        for (i, _) in p.match_indices("https://") {
            assert!(
                p[i..].starts_with("https://studio.pixtray"),
                "{}",
                &p[i..i + 30]
            );
        }
    }

    #[test]
    fn url_escape_segments() {
        assert_eq!(super::url_escape("a b é.png"), "a%20b%20%C3%A9.png");
        assert_eq!(super::url_escape("x-1_~.png"), "x-1_~.png");
    }

    #[test]
    fn page_messages_parse() {
        for m in [
            r#"{"type":"ready"}"#,
            r#"{"type":"dirty","dirty":true}"#,
            r#"{"type":"save","action":"save","doc":{},"rev":3}"#,
            r#"{"type":"close"}"#,
        ] {
            assert!(serde_json::from_str::<super::Msg>(m).is_ok(), "{m}");
        }
    }
}
