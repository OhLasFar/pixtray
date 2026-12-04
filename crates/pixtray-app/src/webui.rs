//! The `PixTray` window (U1 + U2): capture gallery and settings in one
//! WebView2 page (`web/app.html`, compiled in, loaded with
//! `NavigateToString`). Same visual system as `ZoneLock`, in electric
//! pink (`docs/UI.md`).
//!
//! Runs in its own process (`pixtray ui`), like the editor, so the tray
//! loop never blocks. A second launch forwards its page to the open
//! window (`WM_COPYDATA`) and exits. The page talks JSON through
//! `postMessage`; every action is handled in [`on_message`] and the pure
//! logic lives in [`crate::gallery`]. Thumbnails are written by a worker
//! thread and served from `https://thumbs.pixtray/` (a folder mapping, no
//! network); full images from `https://captures.pixtray/`.
//!
//! No network: the only document is ours, navigation away is cancelled,
//! the browser runs with background networking off. Without the WebView2
//! runtime the egui Settings window (ADR-001) is the fallback.
//!
//! SAFETY (whole module): Win32/WebView2 calls run on the single STA UI
//! thread that created the window; pointers passed are stack-owned or
//! live until the call returns; `lparam` casts follow the documented
//! layout of each message.

#![cfg(target_os = "windows")]
#![allow(
    unsafe_code,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::needless_pass_by_value,
    clippy::doc_markdown,
    clippy::format_collect
)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use pixtray_core::{Config, ConfigHandle};
use pixtray_store::Store;
use serde::Deserialize;
use serde_json::{Value, json};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_COLOR, COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY_CORS,
    COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC, CreateCoreWebView2EnvironmentWithOptions,
    GetAvailableCoreWebView2BrowserVersionString, ICoreWebView2, ICoreWebView2_3,
    ICoreWebView2Controller, ICoreWebView2Controller2, ICoreWebView2Environment,
    ICoreWebView2EnvironmentOptions, ICoreWebView2Settings3,
};
use webview2_com::{
    CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, WebMessageReceivedEventHandler, take_pwstr,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW,
    GetClientRect, GetMessageW, IDC_ARROW, IsIconic, LoadCursorW, MINMAXINFO, MSG, PostMessageW,
    PostQuitMessage, RegisterClassExW, SW_RESTORE, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER,
    SendMessageW, SetForegroundWindow, SetWindowPos, ShowWindow, TranslateMessage, WINDOW_EX_STYLE,
    WM_APP, WM_CLOSE, WM_COPYDATA, WM_DESTROY, WM_DPICHANGED, WM_GETMINMAXINFO, WM_MOVE,
    WM_SETFOCUS, WM_SIZE, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
};
use windows::core::{Interface, PCWSTR, PWSTR, w};

const CLASS: PCWSTR = w!("PixTrayWindow");
const PAGE: &str = include_str!("web/app.html");
const THUMB_HOST: &str = "thumbs.pixtray";
const CAPTURE_HOST: &str = "captures.pixtray";
/// Posted by the thumbnail worker when new thumbnails are on disk.
const WM_THUMBS: u32 = WM_APP + 1;

// Same type stack as ZoneLock, embedded (no network). Licences:
// web/fonts/OFL.txt.
const FONTS: [(&str, &[u8]); 3] = [
    (
        "Figtree",
        include_bytes!("web/fonts/figtree-latin-wght-normal.woff2"),
    ),
    (
        "Syne",
        include_bytes!("web/fonts/syne-latin-wght-normal.woff2"),
    ),
    (
        "JetBrains Mono",
        include_bytes!("web/fonts/jetbrains-mono-latin-wght-normal.woff2"),
    ),
];

/// The page with its `@font-face` rules filled in.
fn page_html() -> String {
    use base64::Engine as _;
    let faces: String = FONTS
        .iter()
        .map(|(name, bytes)| {
            format!(
                "@font-face{{font-family:\"{name}\";font-weight:100 900;font-display:block;\
                 src:url(data:font/woff2;base64,{}) format(\"woff2\")}}\n",
                base64::engine::general_purpose::STANDARD.encode(bytes)
            )
        })
        .collect();
    PAGE.replacen("/*@FONTS@*/", &faces, 1)
}

struct Host {
    controller: ICoreWebView2Controller,
    webview: ICoreWebView2,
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
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Is a usable WebView2 runtime installed?
#[must_use]
pub fn runtime_available() -> bool {
    let mut ver = PWSTR::null();
    // SAFETY: out pointer to a stack PWSTR, freed by take_pwstr.
    let ok = unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &raw mut ver) }
        .is_ok()
        && !ver.is_null();
    if !ver.is_null() {
        let _ = take_pwstr(ver);
    }
    ok
}

/// Open the window on `page` (and select the capture at `select`), or
/// bring the already open one there. Blocks until the window closes.
pub fn run(page: &str, select: Option<&Path>) -> Result<(), String> {
    let pending = json!({
        "page": page,
        "select": select.map(|p| p.display().to_string()),
    });
    // SAFETY: class name is a static wide string.
    if let Ok(existing) = unsafe { FindWindowW(CLASS, PCWSTR::null()) }
        && !existing.is_invalid()
    {
        forward(existing, &pending);
        return Ok(());
    }
    if !runtime_available() {
        return fallback(page);
    }
    let root = pixtray_store::default_root().map_err(|e| e.to_string())?;
    let (handle, _) = ConfigHandle::open(root.join("config.toml")).map_err(|e| e.to_string())?;
    let store = Store::open(&root).map_err(|e| e.to_string())?;
    // SAFETY: COM init for this (UI) thread; WebView2 requires an STA.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let hwnd = create_window().ok_or("cannot create the PixTray window")?;
    APP.with(|a| {
        *a.borrow_mut() = Some(App {
            hwnd: hwnd.0 as isize,
            root,
            exe: std::env::current_exe().unwrap_or_else(|_| PathBuf::from("pixtray")),
            handle,
            store,
            pending,
            thumbs_done: Arc::new(Mutex::new(Vec::new())),
        });
    });
    if let Err(e) = start_webview(hwnd) {
        tracing::warn!("webview2 failed ({e:?}), using the classic settings");
        // SAFETY: our own window, created above.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return fallback(page);
    }
    let mut msg = MSG::default();
    // SAFETY: standard message loop on the thread owning the window.
    unsafe {
        while GetMessageW(&raw mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&raw const msg);
            DispatchMessageW(&raw const msg);
        }
    }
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

/// Hand `pending` to the open window and bring it forward.
fn forward(hwnd: HWND, pending: &Value) {
    let data = pending.to_string().into_bytes();
    let cds = COPYDATASTRUCT {
        dwData: 1,
        cbData: u32::try_from(data.len()).unwrap_or(0),
        lpData: data.as_ptr() as *mut _,
    };
    // SAFETY: `cds` and `data` outlive the synchronous SendMessage.
    unsafe {
        SendMessageW(
            hwnd,
            WM_COPYDATA,
            Some(WPARAM(0)),
            Some(LPARAM(&raw const cds as isize)),
        );
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

fn create_window() -> Option<HWND> {
    // SAFETY: see module docs.
    unsafe {
        let hinst = GetModuleHandleW(None).ok()?;
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            // Page background: no white flash before the first paint.
            hbrBackground: windows::Win32::Graphics::Gdi::CreateSolidBrush(
                windows::Win32::Foundation::COLORREF(0x000c_0908),
            ),
            ..Default::default()
        };
        RegisterClassExW(&raw const wc);
        let dpi = windows::Win32::UI::HiDpi::GetDpiForSystem().max(96) as i32;
        let scale = |v: i32| v * dpi / 96;
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            w!("PixTray"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            scale(1180),
            scale(780),
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .ok()?;
        let dark: i32 = 1;
        let _ = windows::Win32::Graphics::Dwm::DwmSetWindowAttribute(
            hwnd,
            windows::Win32::Graphics::Dwm::DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark).cast(),
            4,
        );
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        Some(hwnd)
    }
}

fn hwnd_of() -> Option<HWND> {
    APP.with(|a| a.borrow().as_ref().map(|a| HWND(a.hwnd as *mut _)))
}

fn start_webview(hwnd: HWND) -> windows::core::Result<()> {
    let options = CoreWebView2EnvironmentOptions::default();
    // Local page only: keep the browser from phoning home, and composite
    // in software (one static page needs no GPU process).
    // SAFETY: plain setter on an options object we own.
    unsafe {
        options.set_additional_browser_arguments(
            "--disable-background-networking --disable-component-update --disable-sync \
             --no-first-run --disable-features=msSmartScreenProtection --disable-gpu \
             --disable-software-rasterizer"
                .to_string(),
        );
    }
    let options: ICoreWebView2EnvironmentOptions = options.into();
    let dir = APP.with(|a| {
        a.borrow()
            .as_ref()
            .map(|a| wide(&a.root.join("WebView2").to_string_lossy()))
            .unwrap_or_default()
    });
    let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
        move |hr: windows::core::Result<()>, env: Option<ICoreWebView2Environment>| {
            let (Ok(()), Some(env)) = (hr, env) else {
                fail("WebView2 environment");
                return Ok(());
            };
            let ch = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                move |hr: windows::core::Result<()>, ctl: Option<ICoreWebView2Controller>| {
                    match (hr, ctl) {
                        (Ok(()), Some(ctl)) => {
                            if let Err(e) = attach(hwnd, ctl) {
                                tracing::warn!("webview attach: {e:?}");
                                fail("WebView2 controller");
                            }
                        }
                        _ => fail("WebView2 controller"),
                    }
                    Ok(())
                },
            ));
            // SAFETY: `hwnd` is our live window on this thread.
            if unsafe { env.CreateCoreWebView2Controller(hwnd, &ch) }.is_err() {
                fail("WebView2 controller");
            }
            Ok(())
        },
    ));
    // SAFETY: `dir` lives until the call returns (the API copies it).
    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            PCWSTR(dir.as_ptr()),
            &options,
            &handler,
        )
    }
}

/// Async WebView2 start failed: close and open the classic settings.
fn fail(what: &str) {
    tracing::warn!("{what} failed, falling back to the classic settings");
    let page = APP.with(|a| {
        a.borrow()
            .as_ref()
            .and_then(|a| a.pending["page"].as_str().map(str::to_string))
    });
    if let Some(h) = hwnd_of() {
        // SAFETY: our own window.
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
    let _ = fallback(page.as_deref().unwrap_or("general"));
}

fn attach(hwnd: HWND, controller: ICoreWebView2Controller) -> windows::core::Result<()> {
    // SAFETY: see module docs; every interface is used on this thread.
    unsafe {
        if let Ok(c2) = controller.cast::<ICoreWebView2Controller2>() {
            let _ = c2.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR {
                A: 255,
                R: 0x08,
                G: 0x09,
                B: 0x0c,
            });
        }
        let webview = controller.CoreWebView2()?;
        let settings = webview.Settings()?;
        let _ = settings.SetIsStatusBarEnabled(false);
        let _ = settings.SetIsZoomControlEnabled(false);
        let _ = settings.SetAreDefaultContextMenusEnabled(false);
        let _ = settings.SetAreDevToolsEnabled(cfg!(debug_assertions));
        let _ = settings.SetIsBuiltInErrorPageEnabled(false);
        if let Ok(s3) = settings.cast::<ICoreWebView2Settings3>() {
            let _ = s3.SetAreBrowserAcceleratorKeysEnabled(false);
        }
        if let Ok(w3) = webview.cast::<ICoreWebView2_3>() {
            let (thumbs, captures) = APP.with(|a| {
                a.borrow().as_ref().map_or_else(Default::default, |a| {
                    (
                        crate::gallery::thumbs_dir(&a.root),
                        crate::gallery::captures_dir(&a.root),
                    )
                })
            });
            let _ = std::fs::create_dir_all(&thumbs);
            for (host, dir) in [(THUMB_HOST, thumbs), (CAPTURE_HOST, captures)] {
                let h = wide(host);
                let d = wide(&dir.to_string_lossy());
                let _ = w3.SetVirtualHostNameToFolderMapping(
                    PCWSTR(h.as_ptr()),
                    PCWSTR(d.as_ptr()),
                    COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY_CORS,
                );
            }
        }

        let mut token = 0i64;
        // The only document ever shown is ours: block every navigation.
        webview.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    let mut uri = PWSTR::null();
                    args.Uri(&raw mut uri)?;
                    let uri = take_pwstr(uri);
                    if !(uri.starts_with("data:") || uri.starts_with("about:")) {
                        args.SetCancel(true)?;
                    }
                }
                Ok(())
            })),
            &raw mut token,
        )?;
        webview.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetHandled(true)?;
                }
                Ok(())
            })),
            &raw mut token,
        )?;
        webview.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    let mut json = PWSTR::null();
                    args.WebMessageAsJson(&raw mut json)?;
                    on_message(&take_pwstr(json));
                }
                Ok(())
            })),
            &raw mut token,
        )?;

        resize(hwnd, &controller);
        controller.SetIsVisible(true)?;
        let page = wide(&page_html());
        webview.NavigateToString(PCWSTR(page.as_ptr()))?;
        let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        HOST.with(|h| {
            *h.borrow_mut() = Some(Host {
                controller,
                webview,
            });
        });
    }
    Ok(())
}

fn resize(hwnd: HWND, controller: &ICoreWebView2Controller) {
    let mut rc = RECT::default();
    // SAFETY: out pointer to a stack RECT.
    unsafe {
        let _ = GetClientRect(hwnd, &raw mut rc);
        let _ = controller.SetBounds(rc);
    }
}

fn post(v: &Value) {
    let s = wide(&v.to_string());
    HOST.with(|h| {
        if let Some(h) = h.borrow().as_ref() {
            // SAFETY: `s` outlives the call; the webview is ours.
            unsafe {
                let _ = h.webview.PostWebMessageAsJson(PCWSTR(s.as_ptr()));
            }
        }
    });
}

fn toast(ok: bool, message: &str) {
    post(&json!({ "type": "toast", "ok": ok, "message": message }));
}

// ---------------------------------------------------------------- state

/// Config as the page sees it: the HTTP token never leaves Rust.
fn config_for_page(cfg: &Config) -> Value {
    let mut c = cfg.clone();
    c.mcp.http.token = None;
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
        "update": crate::update::load(),
        "version": env!("CARGO_PKG_VERSION"),
        "default_agent_apps": pixtray_core::DEFAULT_AGENT_APPS,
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
            // SAFETY: posting to a window handle is thread-safe; a stale
            // handle just fails.
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_THUMBS, WPARAM(0), LPARAM(0));
            }
        }
    });
}

// ------------------------------------------------------------- messages

/// Everything the page can ask for.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Msg {
    Ready,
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

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n > 1 { many } else { one })
}

fn handle(app: &App, msg: Msg) {
    match msg {
        Msg::Ready => {
            post(&json!({ "type": "state", "state": state_json(app), "goto": app.pending }));
        }
        Msg::Refresh => post(&json!({ "type": "state", "state": state_json(app) })),
        Msg::Apply { config } => apply_config(app, config),
        Msg::Reset => {
            let fresh = Config::safe_defaults();
            match app.handle.save(&fresh) {
                Ok(()) => {
                    post(&json!({ "type": "saved", "config": config_for_page(&fresh) }));
                    toast(true, "Réglages remis par défaut (MCP sur OFF)");
                }
                Err(e) => toast(false, &format!("Enregistrement impossible : {e}")),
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
                            "Image copiée : colle-la où tu veux".to_string()
                        } else {
                            format!(
                                "{} copiées (fichiers)",
                                plural(paths.len(), "image", "images")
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
                        &format!(
                            "{} pour ton agent",
                            plural(paths.len(), "référence copiée", "références copiées")
                        ),
                    );
                }
            }
        }
        Msg::Delete { ids } => {
            if let Some(n) = ok_or_toast(crate::gallery::delete(&app.store, &ids)) {
                gallery_changed(
                    app,
                    &format!("{} supprimée(s)", plural(n, "capture", "captures")),
                );
            }
        }
        Msg::Rename { id, name } => {
            if ok_or_toast(crate::gallery::rename(&app.store, &id, &name)).is_some() {
                gallery_changed(app, "Renommée");
            }
        }
        Msg::Move { ids, folder } => {
            if let Some(n) = ok_or_toast(crate::gallery::move_to(&app.store, &ids, &folder)) {
                let dest = if folder.is_empty() {
                    "Sans dossier".to_string()
                } else {
                    folder
                };
                gallery_changed(
                    app,
                    &format!(
                        "{} vers {dest}",
                        plural(n, "capture déplacée", "captures déplacées")
                    ),
                );
            }
        }
        Msg::NewFolder { name, ids } => {
            if let Some(name) = ok_or_toast(crate::gallery::create_folder(&app.root, &name)) {
                if let Some(ids) = ids.filter(|v| !v.is_empty()) {
                    let _ = ok_or_toast(crate::gallery::move_to(&app.store, &ids, &name));
                }
                gallery_changed(app, &format!("Dossier {name} créé"));
            }
        }
        Msg::RenameFolder { from, to } => {
            if let Some(to) = ok_or_toast(crate::gallery::rename_folder(&app.store, &from, &to)) {
                gallery_changed(app, &format!("Dossier renommé en {to}"));
            }
        }
        Msg::DeleteFolder { name } => {
            if let Some(n) = ok_or_toast(crate::gallery::delete_folder(&app.store, &name)) {
                gallery_changed(
                    app,
                    &format!(
                        "Dossier {name} supprimé ({})",
                        plural(n, "capture", "captures")
                    ),
                );
            }
        }
        Msg::Pin { ids, on } => {
            if ok_or_toast(crate::gallery::pin(&app.store, &ids, on)).is_some() {
                gallery_changed(
                    app,
                    if on {
                        "Gardée(s) par le nettoyage"
                    } else {
                        "Plus épinglée(s)"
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
                    &format!(
                        "Bundle de {} créé, son chemin est copié pour ton agent",
                        plural(ids.len(), "capture", "captures")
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
                toast(true, "Chemin du bundle copié");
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
                toast(true, "Copié");
            }
        }
        Msg::Plan { client } => {
            let clients = crate::connect::clients(&app.exe);
            let Some(c) = clients.iter().find(|c| c.id == client) else {
                return toast(false, "Client inconnu");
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
                return toast(false, "Client inconnu");
            };
            if let Some(p) = ok_or_toast(crate::connect::plan(c, &app.exe))
                && ok_or_toast(crate::connect::apply(&p)).is_some()
            {
                toast(
                    true,
                    &format!("Configuration écrite : {}", p.path.display()),
                );
            }
        }
        Msg::Test => {
            // Blocking for ~1 s at most: the helper answers tools/list
            // right away; keeps the code single-threaded.
            match crate::connect::test_server(&app.exe) {
                Ok(n) => toast(true, &format!("pixtray mcp répond : {n} outils")),
                Err(e) => toast(false, &format!("Test échoué : {e}")),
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
            // Only links PixTray itself shows (client docs, source).
            let known = url == "https://github.com/OhLasFar/pixtray"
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
        Msg::UpdateInstall => match ipc_call("update.install") {
            Ok(_) => toast(
                true,
                "Téléchargement et installation… PixTray redémarre tout seul.",
            ),
            Err(e) => toast(false, &format!("PixTray (tray) ne répond pas : {e}")),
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
                    &format!(
                        "{} ouverte(s) dans l'éditeur",
                        plural(imgs.len(), "image", "images")
                    ),
                );
            }
        }
        Msg::Purge => {
            let st = app.handle.get().storage;
            let policy = pixtray_store::RetentionPolicy {
                max_age: (st.retention_days > 0)
                    .then(|| std::time::Duration::from_secs(u64::from(st.retention_days) * 86_400)),
                max_total_bytes: (st.retention_max_bytes > 0).then_some(st.retention_max_bytes),
            };
            match app.store.purge(&policy) {
                Ok(r) => gallery_changed(
                    app,
                    &format!(
                        "Nettoyage : {}, {} Mo libérés",
                        plural(r.deleted_ids.len(), "capture", "captures"),
                        r.freed_bytes / 1_048_576
                    ),
                ),
                Err(e) => toast(false, &format!("Nettoyage impossible : {e}")),
            }
        }
    }
}

/// One request to the tray app over the local IPC pipe.
fn ipc_call(method: &str) -> Result<Value, String> {
    let mut conn =
        pixtray_ipc::connect(&pixtray_ipc::endpoint_name()).map_err(|e| e.to_string())?;
    let resp = pixtray_ipc::call(&mut conn, method, json!({})).map_err(|e| e.to_string())?;
    resp.result.ok_or_else(|| "réponse vide".to_string())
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
            return post(&json!({ "type": "error", "message": format!("Réglage invalide : {e}") }));
        }
    };
    cfg.mcp.http.token.clone_from(&current.mcp.http.token);
    let refuse = |m: String| {
        post(&json!({ "type": "error", "message": m, "config": config_for_page(&current) }));
    };
    if let Err(e) = pixtray_security::WindowPolicy::from_config(&cfg.security) {
        return refuse(format!("Règle invalide, non enregistrée : {e}"));
    }
    if let Err(e) = pixtray_security::Redactor::new(&cfg.security.redact) {
        return refuse(format!("Motif invalide, non enregistré : {e}"));
    }
    for k in [
        &cfg.shortcuts.capture_copy_image,
        &cfg.shortcuts.capture_copy_path,
        &cfg.shortcuts.agent_kill_switch,
    ] {
        if !k.is_empty() && crate::hotkeys::parse(k).is_none() {
            return refuse(format!("Raccourci invalide : {k}"));
        }
    }
    if cfg.general.start_with_windows != current.general.start_with_windows
        && let Err(e) = crate::win_ui::set_autostart(cfg.general.start_with_windows, &app.exe)
    {
        return refuse(format!("Démarrage avec Windows : {e}"));
    }
    match app.handle.save(&cfg) {
        Ok(()) => post(&json!({ "type": "saved", "config": config_for_page(&cfg) })),
        Err(e) => refuse(format!("Enregistrement impossible : {e}")),
    }
}

// --------------------------------------------------------------- window

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let with_host = |f: &dyn Fn(&Host)| {
        HOST.with(|h| {
            if let Some(h) = h.borrow().as_ref() {
                f(h);
            }
        });
    };
    // SAFETY: see module docs.
    unsafe {
        match msg {
            WM_SIZE => {
                with_host(&|h| resize(hwnd, &h.controller));
                LRESULT(0)
            }
            WM_GETMINMAXINFO => {
                let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                let dpi = windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96) as i32;
                mmi.ptMinTrackSize.x = 760 * dpi / 96;
                mmi.ptMinTrackSize.y = 520 * dpi / 96;
                LRESULT(0)
            }
            WM_DPICHANGED => {
                let r = &*(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                LRESULT(0)
            }
            WM_MOVE => {
                with_host(&|h| {
                    let _ = h.controller.NotifyParentWindowPositionChanged();
                });
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_SETFOCUS => {
                with_host(&|h| {
                    let _ = h
                        .controller
                        .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                });
                LRESULT(0)
            }
            WM_COPYDATA => {
                let cds = &*(lparam.0 as *const COPYDATASTRUCT);
                let bytes =
                    std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize);
                if let Ok(goto) = serde_json::from_slice::<Value>(bytes) {
                    // A new capture may be the target: refresh first.
                    APP.with(|a| {
                        if let Some(app) = a.borrow().as_ref() {
                            post(&json!({ "type": "gallery", "gallery": gallery_json(app) }));
                        }
                    });
                    post(&json!({ "type": "goto", "goto": goto }));
                }
                LRESULT(1)
            }
            WM_THUMBS => {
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
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                // Tear WebView2 down: browser processes exit with us.
                if let Some(h) = HOST.with(|h| h.borrow_mut().take()) {
                    let _ = h.controller.Close();
                }
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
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
