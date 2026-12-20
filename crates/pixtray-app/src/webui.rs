//! The `PixTray` window (U1 + U2): capture gallery and settings in one
//! WebView2 page (`web/app.html`, compiled in). Same visual system as
//! `ZoneLock`, in electric pink (`docs/UI.md`). The window itself
//! (no-network rules, folder mappings) is [`crate::webhost`].
//!
//! Runs in its own process (`pixtray ui`), like the editor, so the tray
//! loop never blocks. A second launch forwards its page to the open
//! window (`WM_COPYDATA`) and exits. The page talks JSON through
//! `postMessage`; every action is handled in [`on_message`] and the pure
//! logic lives in [`crate::gallery`]. Thumbnails are written by a worker
//! thread and served from `https://thumbs.pixtray/`; full images from
//! `https://captures.pixtray/`. Without the WebView2 runtime the egui
//! Settings window (ADR-001) is the fallback.

#![cfg(target_os = "windows")]
#![allow(
    clippy::too_many_lines,
    clippy::needless_pass_by_value,
    clippy::doc_markdown
)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pixtray_core::{Config, ConfigHandle};
use pixtray_store::Store;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::webhost;

const CLASS: &str = "PixTrayWindow";
const PAGE: &str = include_str!("web/app.html");
const THUMB_HOST: &str = "thumbs.pixtray";
const CAPTURE_HOST: &str = "captures.pixtray";

/// The page with its fonts embedded.
fn page_html() -> String {
    webhost::with_fonts(PAGE)
}

struct App {
    hwnd: isize,
    root: PathBuf,
    exe: PathBuf,
    handle: ConfigHandle,
    store: Store,
    /// Page and selection requested on the command line / by a forward.
    pending: Value,
    /// Thumbnails written by the worker, not yet announced to the page.
    thumbs_done: Arc<Mutex<Vec<String>>>,
    /// The catalog changed under us (a capture from the tray, an agent
    /// or the CLI): send the page a fresh gallery (#50).
    gallery_dirty: Arc<AtomicBool>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Is a usable WebView2 runtime installed?
#[must_use]
pub fn runtime_available() -> bool {
    webhost::runtime_available()
}

/// Open the window on `page` (and select the capture at `select`), or
/// bring the already open one there. Blocks until the window closes.
pub fn run(page: &str, select: Option<&Path>) -> Result<(), String> {
    let pending = json!({
        "page": page,
        "select": select.map(|p| p.display().to_string()),
    });
    if let Some(h) = webhost::find(CLASS) {
        webhost::forward(h, pending.to_string().as_bytes());
        return Ok(());
    }
    if !runtime_available() {
        return fallback(page);
    }
    let root = pixtray_store::default_root().map_err(|e| e.to_string())?;
    let (handle, _) = ConfigHandle::open(root.join("config.toml")).map_err(|e| e.to_string())?;
    let store = Store::open(&root).map_err(|e| e.to_string())?;
    let fallback_page = page.to_string();
    let hwnd = webhost::open(webhost::Spec {
        class: CLASS,
        title: "PixTray".into(),
        size: (1180, 780),
        min: (760, 520),
        maximized: false,
        page: page_html(),
        mappings: vec![
            (THUMB_HOST.into(), crate::gallery::thumbs_dir(&root)),
            (CAPTURE_HOST.into(), crate::gallery::captures_dir(&root)),
        ],
        data_dir: root.join("WebView2"),
        on_message: Box::new(on_message),
        on_copydata: Box::new(on_copydata),
        on_app: Box::new(on_app),
        on_close: Box::new(|| true),
        on_fail: Box::new(move || {
            let _ = fallback(&fallback_page);
        }),
    })?;
    let gallery_dirty = Arc::new(AtomicBool::new(false));
    watch_catalog(&root, hwnd, Arc::clone(&gallery_dirty));
    APP.with(|a| {
        *a.borrow_mut() = Some(App {
            hwnd,
            root,
            exe: std::env::current_exe().unwrap_or_else(|_| PathBuf::from("pixtray")),
            handle,
            store,
            pending,
            thumbs_done: Arc::new(Mutex::new(Vec::new())),
            gallery_dirty,
        });
    });
    webhost::run_loop();
    Ok(())
}

/// No WebView2: classic egui settings, or Explorer for the gallery.
fn fallback(page: &str) -> Result<(), String> {
    if page == "captures" {
        let dir = pixtray_store::default_root()
            .map(|r| crate::gallery::captures_dir(&r))
            .map_err(|e| e.to_string())?;
        let _ = std::process::Command::new("explorer").arg(dir).spawn();
        return Ok(());
    }
    crate::settings::run(Some(page))
}

fn post(v: &Value) {
    webhost::post(v);
}

fn toast(ok: bool, message: &str) {
    post(&json!({ "type": "toast", "ok": ok, "message": message }));
}

/// A second launch asked for a page / capture: refresh, then go there.
fn on_copydata(bytes: &[u8]) {
    if let Ok(goto) = serde_json::from_slice::<Value>(bytes) {
        APP.with(|a| {
            if let Some(app) = a.borrow().as_ref() {
                post(&json!({ "type": "gallery", "gallery": gallery_json(app) }));
            }
        });
        post(&json!({ "type": "goto", "goto": goto }));
    }
}

/// How often the gallery window looks for captures saved elsewhere.
const CATALOG_POLL: Duration = Duration::from_millis(700);

/// #50: captures are saved by the tray process (or an agent, or the
/// CLI), not by this window. A worker polls the catalog's
/// `data_version` on its own connection (a cheap pragma, no query) and
/// wakes the UI thread when another connection committed. The thread
/// ends with the process when the window closes.
fn watch_catalog(root: &Path, hwnd: isize, dirty: Arc<AtomicBool>) {
    let root = root.to_path_buf();
    std::thread::spawn(move || {
        let store = match Store::open(&root) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("gallery: no live refresh, cannot open the catalog: {e}");
                return;
            }
        };
        let mut last = store.data_version().ok();
        loop {
            std::thread::sleep(CATALOG_POLL);
            let now = store.data_version().ok();
            if now.is_some() && now != last {
                last = now;
                dirty.store(true, Ordering::Release);
                webhost::post_app(hwnd);
            }
        }
    });
}

/// A worker has news: thumbnails written, or the catalog changed.
fn on_app() {
    on_catalog();
    on_thumbs();
}

/// Send the page the new gallery; it keeps selection, focus and scroll.
fn on_catalog() {
    APP.with(|a| {
        if let Some(app) = a.borrow().as_ref()
            && app.gallery_dirty.swap(false, Ordering::AcqRel)
        {
            post(&json!({ "type": "gallery", "gallery": gallery_json(app), "live": true }));
        }
    });
}

/// The thumbnail worker wrote new files.
fn on_thumbs() {
    let ids: Vec<String> = APP.with(|a| {
        a.borrow().as_ref().map_or_else(Vec::new, |a| {
            std::mem::take(
                &mut *a
                    .thumbs_done
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            )
        })
    });
    if !ids.is_empty() {
        post(&json!({ "type": "thumbs", "ids": ids }));
    }
}

// ---------------------------------------------------------------- state

/// Config as the page sees it: the HTTP token never leaves Rust.
fn config_for_page(cfg: &Config) -> Value {
    let mut c = cfg.clone();
    // Secrets never reach the page (SEC-11).
    c.mcp.http.token = None;
    c.mcp.http.link_key = None;
    // The Run key is the truth (the installer can set it too).
    c.general.start_with_windows = crate::win_ui::autostart_enabled();
    serde_json::to_value(c).unwrap_or_default()
}

fn gallery_json(app: &App) -> Value {
    match crate::gallery::list(&app.store) {
        Ok(l) => {
            start_thumbs(app, &l.items);
            serde_json::to_value(l).unwrap_or_default()
        }
        Err(e) => json!({ "items": [], "folders": [], "error": e }),
    }
}

fn state_json(app: &App) -> Value {
    let cfg = app.handle.get();
    let clients: Vec<Value> = crate::connect::clients(&app.exe)
        .iter()
        .map(|c| {
            json!({
                "id": c.id,
                "name": c.name,
                "command": c.command,
                "writes": !matches!(c.kind, crate::connect::Kind::Command),
                "doc": c.doc,
            })
        })
        .collect();
    let audit: Vec<Value> = pixtray_security::AuditLog::new(&app.root.join("audit"))
        .recent(100)
        .into_iter()
        .map(|e| serde_json::to_value(e).unwrap_or_default())
        .collect();
    let bundles: Vec<Value> = app
        .store
        .list_bundles(200)
        .unwrap_or_default()
        .into_iter()
        .map(|b| {
            json!({
                "id": b.id,
                "name": b.name,
                "path": b.path.display().to_string(),
                "created_at": b.created_at,
                "sealed": b.sealed,
                "count": std::fs::read_dir(&b.path).map(|rd| rd.filter_map(Result::ok).filter(|e| e.path().extension().is_some_and(|x| x != "json")).count()).unwrap_or(0),
            })
        })
        .collect();
    json!({
        "config": config_for_page(&cfg),
        "gallery": gallery_json(app),
        "bundles": bundles,
        "clients": clients,
        "audit": audit,
        "root": app.root.display().to_string(),
        "lang": crate::i18n::code(),
        "update": crate::update::load(),
        "version": env!("CARGO_PKG_VERSION"),
        "prtsc_snipping": crate::win_ui::print_screen_opens_snipping(),
        "http": ipc_call("mcp.http_status").unwrap_or_else(|_| json!({"state": "unknown"})),
        "default_name_pattern": pixtray_capture::DEFAULT_NAME_PATTERN,
        "thumb_host": format!("https://{THUMB_HOST}/"),
        "capture_host": format!("https://{CAPTURE_HOST}/"),
    })
}

/// Generate missing thumbnails off the UI thread; the page swaps the
/// placeholder in when `WM_THUMBS` arrives.
fn start_thumbs(app: &App, items: &[crate::gallery::Item]) {
    let todo: Vec<(String, PathBuf)> = items
        .iter()
        .filter(|i| !crate::gallery::thumb_path(&app.root, &i.id).exists())
        .map(|i| (i.id.clone(), PathBuf::from(&i.path)))
        .collect();
    if todo.is_empty() {
        return;
    }
    let (root, done, hwnd) = (app.root.clone(), Arc::clone(&app.thumbs_done), app.hwnd);
    std::thread::spawn(move || {
        for chunk in todo.chunks(8) {
            for (id, src) in chunk {
                if matches!(crate::gallery::ensure_thumb(&root, id, src), Ok(true)) {
                    done.lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push(id.clone());
                }
            }
            webhost::post_app(hwnd);
        }
    });
}

// ------------------------------------------------------------- messages

/// Everything the page can ask for.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Msg {
    Ready,
    /// U2: turn off Windows' "Print Screen opens the Snipping Tool".
    ReclaimPrtsc,
    /// B4: contact sheet of the selection.
    ContactSheet {
        ids: Vec<String>,
    },
    /// M9: copy the HTTP client command, token included (never shown).
    HttpCopy,
    /// M9: new HTTP token.
    HttpRegen,
    /// B5: new link key, every bundle link stops working.
    LinksRevoke,
    /// #27: the microphones Windows knows, for Settings > Capture.
    Mics,
    Refresh,
    Apply {
        config: Value,
    },
    Reset,
    CopyImage {
        ids: Vec<String>,
    },
    CopyRef {
        ids: Vec<String>,
    },
    Delete {
        ids: Vec<String>,
    },
    Rename {
        id: String,
        name: String,
    },
    Move {
        ids: Vec<String>,
        folder: String,
    },
    NewFolder {
        name: String,
        ids: Option<Vec<String>>,
    },
    RenameFolder {
        from: String,
        to: String,
    },
    DeleteFolder {
        name: String,
    },
    Pin {
        ids: Vec<String>,
        on: bool,
    },
    Open {
        id: String,
    },
    Reveal {
        id: String,
    },
    Annotate {
        id: String,
    },
    Bundle {
        ids: Vec<String>,
        name: Option<String>,
    },
    CopyBundle {
        path: String,
    },
    RevealPath {
        path: String,
    },
    CopyText {
        text: String,
    },
    Plan {
        client: String,
    },
    Write {
        client: String,
    },
    Test,
    OpenDir {
        which: String,
    },
    OpenUrl {
        url: String,
    },
    Purge,
    UpdateCheck,
    UpdateInstall,
    /// Add-ons page: check companion apps' latest releases.
    AddonsCheck,
    /// Add-ons page: install one add-on (`id` from `addons::list`).
    AddonsInstall {
        id: String,
    },
    /// Add-ons page: PixPilot's live control state.
    AddonsPilotState,
    /// Add-ons page: one PixPilot verb (arm/stop/quit/start/autostart_*).
    AddonsPilot {
        action: String,
    },
    /// Add-ons page: launch the app's own uninstaller.
    AddonsUninstall {
        id: String,
    },
    AnnotateBundle {
        path: String,
    },
}

fn on_message(json: &str) {
    let msg: Msg = match serde_json::from_str(json) {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!("page: bad message {e}");
            return;
        }
    };
    APP.with(|a| {
        if let Some(app) = a.borrow().as_ref() {
            handle(app, msg);
        }
    });
}

fn ok_or_toast<T>(r: Result<T, String>) -> Option<T> {
    match r {
        Ok(v) => Some(v),
        Err(e) => {
            toast(false, &e);
            None
        }
    }
}

fn gallery_changed(app: &App, message: &str) {
    post(&json!({ "type": "gallery", "gallery": gallery_json(app) }));
    if !message.is_empty() {
        toast(true, message);
    }
}

/// `n` + the English word (translated), singular or plural.
fn plural(n: usize, one: &'static str, many: &'static str) -> String {
    format!("{n} {}", crate::i18n::t(if n > 1 { many } else { one }))
}

fn handle(app: &App, msg: Msg) {
    match msg {
        Msg::Ready => {
            post(&json!({ "type": "state", "state": state_json(app), "goto": app.pending }));
        }
        Msg::Refresh => post(&json!({ "type": "state", "state": state_json(app) })),
        Msg::Mics => {
            #[cfg(target_os = "windows")]
            let list: Vec<Value> = pixtray_media::audio::microphones()
                .into_iter()
                .map(|m| json!({ "id": m.id, "name": m.name }))
                .collect();
            #[cfg(not(target_os = "windows"))]
            let list: Vec<Value> = Vec::new();
            post(&json!({ "type": "mics", "list": list }));
        }
        Msg::ContactSheet { ids } => {
            if let Some(files) = ok_or_toast(crate::gallery::make_contact_sheet(&app.store, &ids)) {
                post(&json!({ "type": "state", "state": state_json(app),
                    "goto": {"page": "captures", "select": files.first().map(|p| p.display().to_string())} }));
                toast(
                    true,
                    &crate::i18n::tf(
                        "Contact sheet of {} made",
                        &[&plural(ids.len(), "capture", "captures")],
                    ),
                );
            }
        }
        Msg::HttpCopy => match crate::mcp_http::client_command(&app.handle) {
            Some(cmd) => {
                if ok_or_toast(
                    arboard::Clipboard::new()
                        .and_then(|mut c| c.set_text(cmd))
                        .map_err(|e| e.to_string()),
                )
                .is_some()
                {
                    toast(
                        true,
                        crate::i18n::t("Command copied (it contains the token: keep it private)"),
                    );
                }
            }
            None => toast(
                false,
                crate::i18n::t("Turn HTTP on first: the token is made then"),
            ),
        },
        Msg::HttpRegen => match crate::mcp_http::regenerate(&app.handle) {
            Ok(()) => {
                std::thread::sleep(std::time::Duration::from_millis(1300));
                post(&json!({ "type": "state", "state": state_json(app) }));
                toast(true, crate::i18n::t("New token: update your clients"));
            }
            Err(e) => toast(false, &e),
        },
        Msg::LinksRevoke => match crate::mcp_http::revoke_links(&app.handle) {
            Ok(()) => toast(true, crate::i18n::t("Bundle links revoked")),
            Err(e) => toast(false, &e),
        },
        Msg::ReclaimPrtsc => match crate::win_ui::set_print_screen_opens_snipping(false) {
            Ok(()) => {
                post(&json!({ "type": "state", "state": state_json(app) }));
                toast(
                    true,
                    crate::i18n::t(
                        "Print Screen now goes to PixTray. If Windows still opens the Snipping Tool, sign out and back in.",
                    ),
                );
            }
            Err(e) => toast(false, &e),
        },
        Msg::Apply { config } => apply_config(app, config),
        Msg::Reset => {
            let fresh = Config::safe_defaults();
            match app.handle.save(&fresh) {
                Ok(()) => {
                    post(&json!({ "type": "saved", "config": config_for_page(&fresh) }));
                    toast(true, crate::i18n::t("Settings reset to defaults (MCP OFF)"));
                }
                Err(e) => toast(false, &crate::i18n::tf("Could not save: {}", &[&e])),
            }
        }
        Msg::CopyImage { ids } => {
            if let Some(paths) = ok_or_toast(crate::gallery::paths(&app.store, &ids)) {
                let r = match paths.as_slice() {
                    [one] => copy_image_file(one),
                    many => {
                        let refs: Vec<&Path> = many.iter().map(PathBuf::as_path).collect();
                        crate::clipboard_files::copy_files(&refs)
                    }
                };
                if ok_or_toast(r).is_some() {
                    toast(
                        true,
                        &if paths.len() == 1 {
                            crate::i18n::t("Image copied: paste it anywhere").to_string()
                        } else {
                            crate::i18n::tf(
                                "{} copied (files)",
                                &[&plural(paths.len(), "image", "images")],
                            )
                        },
                    );
                }
            }
        }
        Msg::CopyRef { ids } => {
            if let Some(paths) = ok_or_toast(crate::gallery::paths(&app.store, &ids)) {
                let fmt = crate::hotkeys::RefFormat::parse(&app.handle.get().shortcuts.agent_ref);
                let text = crate::gallery::references(&paths, fmt);
                let refs: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
                if ok_or_toast(crate::clipboard_files::copy_file_and_text(&refs, &text)).is_some() {
                    toast(
                        true,
                        &crate::i18n::tf(
                            "{} for your agent",
                            &[&plural(
                                paths.len(),
                                "reference copied",
                                "references copied",
                            )],
                        ),
                    );
                }
            }
        }
        Msg::Delete { ids } => {
            if let Some(n) = ok_or_toast(crate::gallery::delete(&app.store, &ids)) {
                gallery_changed(
                    app,
                    &crate::i18n::tf("{} deleted", &[&plural(n, "capture", "captures")]),
                );
            }
        }
        Msg::Rename { id, name } => {
            if ok_or_toast(crate::gallery::rename(&app.store, &id, &name)).is_some() {
                gallery_changed(app, crate::i18n::t("Renamed"));
            }
        }
        Msg::Move { ids, folder } => {
            if let Some(n) = ok_or_toast(crate::gallery::move_to(&app.store, &ids, &folder)) {
                let dest = if folder.is_empty() {
                    crate::i18n::t("No folder").to_string()
                } else {
                    folder
                };
                gallery_changed(
                    app,
                    &crate::i18n::tf(
                        "{} to {}",
                        &[&plural(n, "capture moved", "captures moved"), &dest],
                    ),
                );
            }
        }
        Msg::NewFolder { name, ids } => {
            if let Some(name) = ok_or_toast(crate::gallery::create_folder(&app.root, &name)) {
                if let Some(ids) = ids.filter(|v| !v.is_empty()) {
                    let _ = ok_or_toast(crate::gallery::move_to(&app.store, &ids, &name));
                }
                gallery_changed(app, &crate::i18n::tf("Folder {} created", &[&name]));
            }
        }
        Msg::RenameFolder { from, to } => {
            if let Some(to) = ok_or_toast(crate::gallery::rename_folder(&app.store, &from, &to)) {
                gallery_changed(app, &crate::i18n::tf("Folder renamed to {}", &[&to]));
            }
        }
        Msg::DeleteFolder { name } => {
            if let Some(n) = ok_or_toast(crate::gallery::delete_folder(&app.store, &name)) {
                gallery_changed(
                    app,
                    &crate::i18n::tf(
                        "Folder {} deleted ({})",
                        &[&name, &plural(n, "capture", "captures")],
                    ),
                );
            }
        }
        Msg::Pin { ids, on } => {
            if ok_or_toast(crate::gallery::pin(&app.store, &ids, on)).is_some() {
                gallery_changed(
                    app,
                    if on {
                        crate::i18n::t("Kept by cleanup")
                    } else {
                        crate::i18n::t("No longer pinned")
                    },
                );
            }
        }
        Msg::Open { id } => {
            if let Some(p) = ok_or_toast(crate::gallery::paths(&app.store, &[id])) {
                let _ = std::process::Command::new("explorer").args(&p).spawn();
            }
        }
        Msg::Reveal { id } => {
            if let Some(p) = ok_or_toast(crate::gallery::paths(&app.store, &[id])) {
                reveal(&p[0]);
            }
        }
        Msg::RevealPath { path } => {
            // Only bundle folders under our data root.
            let p = PathBuf::from(path);
            if p.starts_with(&app.root) {
                let _ = std::process::Command::new("explorer").arg(&p).spawn();
            }
        }
        Msg::Annotate { id } => {
            if let Some(p) = ok_or_toast(crate::gallery::paths(&app.store, &[id])) {
                let _ = ok_or_toast(crate::hotkeys::open_editor(&p[0], (0, 0)));
            }
        }
        Msg::Bundle { ids, name } => {
            if let Some(dir) = ok_or_toast(crate::gallery::make_bundle(
                &app.store,
                &ids,
                name.as_deref(),
            )) {
                let fmt = crate::hotkeys::RefFormat::parse(&app.handle.get().shortcuts.agent_ref);
                let text = crate::hotkeys::format_ref(&dir, fmt);
                let _ = arboard::Clipboard::new().and_then(|mut c| c.set_text(text));
                post(&json!({ "type": "state", "state": state_json(app) }));
                toast(
                    true,
                    &crate::i18n::tf(
                        "Bundle of {} created, its path is copied for your agent",
                        &[&plural(ids.len(), "capture", "captures")],
                    ),
                );
            }
        }
        Msg::CopyBundle { path } => {
            let fmt = crate::hotkeys::RefFormat::parse(&app.handle.get().shortcuts.agent_ref);
            let text = crate::hotkeys::format_ref(Path::new(&path), fmt);
            if ok_or_toast(
                arboard::Clipboard::new()
                    .and_then(|mut c| c.set_text(text))
                    .map_err(|e| e.to_string()),
            )
            .is_some()
            {
                toast(true, crate::i18n::t("Bundle path copied"));
            }
        }
        Msg::CopyText { text } => {
            if ok_or_toast(
                arboard::Clipboard::new()
                    .and_then(|mut c| c.set_text(text))
                    .map_err(|e| e.to_string()),
            )
            .is_some()
            {
                toast(true, crate::i18n::t("Copied"));
            }
        }
        Msg::Plan { client } => {
            let clients = crate::connect::clients(&app.exe);
            let Some(c) = clients.iter().find(|c| c.id == client) else {
                return toast(false, crate::i18n::t("Unknown client"));
            };
            if let Some(p) = ok_or_toast(crate::connect::plan(c, &app.exe)) {
                post(&json!({
                    "type": "plan",
                    "client": client,
                    "name": c.name,
                    "path": p.path.display().to_string(),
                    "backup": p.backup.as_ref().map(|b| b.display().to_string()),
                    "diff": crate::connect::diff(&p.before, &p.after),
                }));
            }
        }
        Msg::Write { client } => {
            let clients = crate::connect::clients(&app.exe);
            let Some(c) = clients.iter().find(|c| c.id == client) else {
                return toast(false, crate::i18n::t("Unknown client"));
            };
            if let Some(p) = ok_or_toast(crate::connect::plan(c, &app.exe))
                && ok_or_toast(crate::connect::apply(&p)).is_some()
            {
                toast(
                    true,
                    &crate::i18n::tf("Config written: {}", &[&p.path.display()]),
                );
            }
        }
        Msg::Test => {
            // Blocking for ~1 s at most: the helper answers tools/list
            // right away; keeps the code single-threaded.
            match crate::connect::test_server(&app.exe) {
                Ok(n) => toast(
                    true,
                    &crate::i18n::tf("pixtray mcp answers: {} tools", &[&n]),
                ),
                Err(e) => toast(false, &crate::i18n::tf("Test failed: {}", &[&e])),
            }
        }
        Msg::OpenDir { which } => {
            let dir = match which.as_str() {
                "audit" => app.root.join("audit"),
                "bundles" => app.root.join("bundles"),
                "captures" => crate::gallery::captures_dir(&app.root),
                "logs" => app.root.join("logs"),
                _ => app.root.clone(),
            };
            let _ = std::process::Command::new("explorer").arg(dir).spawn();
        }
        Msg::OpenUrl { url } => {
            // Only links PixTray itself shows (client docs, source,
            // add-on repos).
            let known = url == "https://github.com/OhLasFar/pixtray"
                || url == "https://github.com/OhLasFar/pixtray/blob/main/docs/guide.md#shortcuts"
                || crate::addons::list()
                    .iter()
                    .any(|a| url == format!("https://github.com/{}", a.repo))
                || crate::connect::clients(&app.exe)
                    .iter()
                    .any(|c| c.doc == url);
            if known {
                let _ = std::process::Command::new("explorer").arg(&url).spawn();
            }
        }
        Msg::UpdateCheck => {
            // Asked through the tray (one place does the network call).
            let s = ipc_call("update.check")
                .and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()))
                .unwrap_or_else(|_| crate::update::check_now());
            post(&json!({ "type": "update", "update": s }));
        }
        Msg::AddonsCheck => {
            // Asked through the tray (one place does the network call).
            let s = ipc_call("addons.check").unwrap_or_else(|_| json!([]));
            post(&json!({ "type": "addons", "addons": s }));
        }
        Msg::AddonsInstall { id } => match ipc_call_p("addons.install", json!({ "id": id })) {
            Ok(_) => toast(
                true,
                crate::i18n::t("Downloading and installing… the app's installer will open."),
            ),
            Err(e) => toast(
                false,
                &crate::i18n::tf("PixTray (tray) does not answer: {}", &[&e]),
            ),
        },
        Msg::AddonsPilotState => {
            let s = ipc_call("addons.pilot_state").unwrap_or_else(|_| json!({}));
            post(&json!({ "type": "pilot_state", "pilot": s }));
        }
        Msg::AddonsPilot { action } => {
            match ipc_call_p("addons.pilot", json!({ "action": action })) {
                Ok(s) => post(&json!({ "type": "pilot_state", "pilot": s })),
                Err(e) => toast(
                    false,
                    &crate::i18n::tf("PixTray (tray) does not answer: {}", &[&e]),
                ),
            }
        }
        Msg::AddonsUninstall { id } => match ipc_call_p("addons.uninstall", json!({ "id": id })) {
            Ok(_) => toast(true, crate::i18n::t("The app's uninstaller is running.")),
            Err(e) => toast(
                false,
                &crate::i18n::tf("PixTray (tray) does not answer: {}", &[&e]),
            ),
        },
        Msg::UpdateInstall => match ipc_call("update.install") {
            Ok(_) => toast(
                true,
                crate::i18n::t("Downloading and installing… PixTray restarts by itself."),
            ),
            Err(e) => toast(
                false,
                &crate::i18n::tf("PixTray (tray) does not answer: {}", &[&e]),
            ),
        },
        Msg::AnnotateBundle { path } => {
            let p = PathBuf::from(path);
            if p.starts_with(&app.root) {
                let imgs = crate::clip_annotate::expand(&[p]);
                for i in &imgs {
                    let _ = ok_or_toast(crate::hotkeys::open_editor(i, (0, 0)));
                }
                toast(
                    true,
                    &crate::i18n::tf(
                        "{} opened in the editor",
                        &[&plural(imgs.len(), "image", "images")],
                    ),
                );
            }
        }
        Msg::Purge => {
            let policy = crate::retention::policy(&app.handle.get());
            match app.store.purge(&policy) {
                Ok(r) => {
                    let mut msg = crate::i18n::tf(
                        "Cleanup: {}, {} MB freed",
                        &[
                            &plural(r.deleted_ids.len(), "capture", "captures"),
                            &(r.freed_bytes / 1_048_576),
                        ],
                    );
                    if !r.unlink_failures.is_empty() {
                        msg.push_str(&crate::i18n::tf(
                            " ({} file(s) in use could not be deleted)",
                            &[&r.unlink_failures.len()],
                        ));
                    }
                    gallery_changed(app, &msg);
                }
                Err(e) => toast(false, &crate::i18n::tf("Cleanup failed: {}", &[&e])),
            }
        }
    }
}

/// One request to the tray app over the local IPC pipe.
fn ipc_call(method: &str) -> Result<Value, String> {
    ipc_call_p(method, json!({}))
}

/// [`ipc_call`] with params.
fn ipc_call_p(method: &str, params: Value) -> Result<Value, String> {
    let mut conn =
        pixtray_ipc::connect(&pixtray_ipc::endpoint_name()).map_err(|e| e.to_string())?;
    let resp = pixtray_ipc::call(&mut conn, method, params).map_err(|e| e.to_string())?;
    resp.result
        .ok_or_else(|| crate::i18n::t("empty answer").to_string())
}

fn reveal(p: &Path) {
    let _ = std::process::Command::new("explorer")
        .arg(format!("/select,{}", p.display()))
        .spawn();
}

fn copy_image_file(p: &Path) -> Result<(), String> {
    let img = image::open(p).map_err(|e| e.to_string())?.to_rgba8();
    let (w, h) = img.dimensions();
    arboard::Clipboard::new()
        .and_then(|mut c| {
            c.set_image(arboard::ImageData {
                width: w as usize,
                height: h as usize,
                bytes: std::borrow::Cow::Owned(img.into_raw()),
            })
        })
        .map_err(|e| e.to_string())
}

/// Validate and save a config edited in the page. Rules that would break
/// the security policy are refused, never saved half-way.
fn apply_config(app: &App, value: Value) {
    let current = app.handle.get();
    let mut cfg: Config = match serde_json::from_value(value) {
        Ok(c) => c,
        Err(e) => {
            return post(
                &json!({ "type": "error", "message": crate::i18n::tf("Invalid setting: {}", &[&e]) }),
            );
        }
    };
    cfg.mcp.http.token.clone_from(&current.mcp.http.token);
    cfg.mcp.http.link_key.clone_from(&current.mcp.http.link_key);
    let refuse = |m: String| {
        post(&json!({ "type": "error", "message": m, "config": config_for_page(&current) }));
    };
    if let Err(e) = pixtray_security::WindowPolicy::from_config(&cfg.security) {
        return refuse(crate::i18n::tf("Invalid rule, not saved: {}", &[&e]));
    }
    if let Err(e) = pixtray_security::Redactor::new(&cfg.security.redact) {
        return refuse(crate::i18n::tf("Invalid pattern, not saved: {}", &[&e]));
    }
    for k in [&cfg.shortcuts.capture, &cfg.shortcuts.agent_kill_switch] {
        if !k.is_empty() && crate::hotkeys::parse(k).is_none() {
            return refuse(crate::i18n::tf("Invalid shortcut: {}", &[&k]));
        }
    }
    if !cfg.shortcuts.capture.is_empty() && cfg.shortcuts.capture == cfg.shortcuts.agent_kill_switch
    {
        return refuse(
            crate::i18n::t("Capture and kill-switch shortcuts must be different").to_string(),
        );
    }
    // Issue #2: a changed shortcut that another app holds would silently
    // do nothing. Shortcuts PixTray already holds are not re-tested.
    for (new, old) in [
        (&cfg.shortcuts.capture, &current.shortcuts.capture),
        (
            &cfg.shortcuts.agent_kill_switch,
            &current.shortcuts.agent_kill_switch,
        ),
    ] {
        let held = [
            &current.shortcuts.capture,
            &current.shortcuts.agent_kill_switch,
        ]
        .contains(&new);
        if !new.is_empty() && new != old && !held && !crate::hotkeys::is_free(new) {
            return refuse(crate::i18n::tf(
                "Shortcut {} is used by another app: pick another one in Settings",
                &[&new],
            ));
        }
    }
    if cfg.general.start_with_windows != crate::win_ui::autostart_enabled()
        && let Err(e) = crate::win_ui::set_autostart(cfg.general.start_with_windows, &app.exe)
    {
        return refuse(crate::i18n::tf("Start with Windows: {}", &[&e]));
    }
    match app.handle.save(&cfg) {
        Ok(()) => {
            crate::i18n::set(&cfg.general.language);
            post(
                &json!({ "type": "saved", "config": config_for_page(&cfg), "lang": crate::i18n::code() }),
            );
        }
        Err(e) => refuse(crate::i18n::tf("Could not save: {}", &[&e])),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn page_gets_fonts_and_no_network() {
        let p = super::page_html();
        assert!(!p.contains("/*@FONTS@*/"));
        assert_eq!(p.matches("@font-face").count(), 3);
        // CSP: nothing but our own data and the two folder mappings.
        assert!(p.contains("default-src 'none'"));
        let p = p.replace("http://www.w3.org/2000/svg", "");
        assert!(!p.contains("http://"));
        for host in p.match_indices("https://").map(|(i, _)| &p[i..i + 24]) {
            assert!(
                host.starts_with("https://thumbs.pixtray")
                    || host.starts_with("https://captures.pixtr")
                    || host.starts_with("https://github.com/OhLa"),
                "unexpected URL in page: {host}"
            );
        }
    }

    #[test]
    fn page_messages_parse() {
        for m in [
            r#"{"type":"ready"}"#,
            r#"{"type":"copy_ref","ids":["a","b"]}"#,
            r#"{"type":"move","ids":["a"],"folder":""}"#,
            r#"{"type":"new_folder","name":"X","ids":null}"#,
            r#"{"type":"bundle","ids":["a"],"name":null}"#,
            r#"{"type":"apply","config":{}}"#,
        ] {
            assert!(serde_json::from_str::<super::Msg>(m).is_ok(), "{m}");
        }
    }
}
