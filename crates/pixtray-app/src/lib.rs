//! Tray application process and GUI shell.
//!
//! Process model (F2, docs/architecture.md): `pixtray` with no arguments runs
//! this function. It binds the IPC endpoint (`FILE_FLAG_FIRST_PIPE_INSTANCE`
//! doubles as the single-instance guard), serves requests from the CLI and
//! MCP helpers, and will host the tray icon and egui windows (ADR-001).

pub mod addons;
pub mod agent;
pub mod annot_link;
pub mod capture;
pub mod clip_annotate;
pub mod clipboard_files;
pub mod connect;
#[cfg(not(target_os = "windows"))]
pub mod consent_linux;
#[cfg(target_os = "windows")]
pub mod consent_ui;
pub mod editor;
pub mod gallery;
pub mod hotkeys;
pub mod i18n;
#[cfg(target_os = "windows")]
pub mod icons;
pub mod logo;
pub mod mcp_http;
pub mod overlay;
pub mod pin;
pub mod recorder;
pub mod retention;
pub mod script;
pub mod settings;
pub mod studio;
#[cfg(target_os = "windows")]
pub mod text_index;
pub mod tray;
pub mod update;
pub mod vdiff;
pub mod webhost;
pub mod webui;
#[cfg(target_os = "windows")]
pub mod win_focus;
#[cfg(target_os = "windows")]
pub mod win_ui;

use pixtray_core::{Error, Result};

/// `pixtray.exe` is a GUI-subsystem program (no console window for the
/// tray, the editor or the gallery). Typed in a terminal, a command
/// re-attaches to that terminal so its output shows; with redirected
/// handles (an MCP client's pipes, `$(pixtray capture)`) nothing changes.
pub fn attach_parent_console() {
    #[cfg(target_os = "windows")]
    // SAFETY: plain Win32 calls without pointers; failure (no parent
    // console) is harmless.
    #[allow(unsafe_code)]
    unsafe {
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::System::Console::{
            ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
        };
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

/// A `pixtray` child process without a console window: the exe is a
/// console program (for `pixtray mcp` / the CLI), so a child started from
/// Start `exe args` fully detached, inheriting no handle: a long-lived
/// window (a pin) must not keep our stdout pipe open, or whoever reads it
/// (the tray) would wait until that window closes.
#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
pub fn spawn_detached(exe: &std::path::Path, args: &[&str]) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        CREATE_NO_WINDOW, CreateProcessW, DETACHED_PROCESS, PROCESS_INFORMATION, STARTUPINFOW,
    };
    let quote = |s: &str| format!("\"{}\"", s.replace('"', ""));
    let line = std::iter::once(quote(&exe.display().to_string()))
        .chain(args.iter().map(|a| quote(a)))
        .collect::<Vec<_>>()
        .join(" ");
    let mut cmd: Vec<u16> = std::ffi::OsStr::new(&line)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let cb = u32::try_from(std::mem::size_of::<STARTUPINFOW>()).unwrap_or(0);
    // SAFETY: zeroed POD structs with `cb` set; the command line buffer is
    // NUL-terminated and mutable as CreateProcessW requires; both returned
    // handles are closed.
    unsafe {
        let si = STARTUPINFOW {
            cb,
            ..std::mem::zeroed()
        };
        let mut pi = std::mem::zeroed::<PROCESS_INFORMATION>();
        let ok = CreateProcessW(
            std::ptr::null(),
            cmd.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            DETACHED_PROCESS | CREATE_NO_WINDOW,
            std::ptr::null(),
            std::ptr::null(),
            &raw const si,
            &raw mut pi,
        );
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    Ok(())
}

/// the tray would otherwise flash a terminal (Print Screen, editor, UI).
#[must_use]
pub fn child(exe: &std::path::Path) -> std::process::Command {
    #[cfg(target_os = "windows")]
    {
        hide_console(std::process::Command::new(exe))
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::process::Command::new(exe)
    }
}

/// A child without a console window (Print Screen, editor, UI).
#[cfg(target_os = "windows")]
fn hide_console(mut c: std::process::Command) -> std::process::Command {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    c.creation_flags(CREATE_NO_WINDOW);
    c
}
use pixtray_ipc::{Request, Response};
use serde_json::json;

/// Run the tray application: bind the IPC endpoint and serve requests.
///
/// Binding fails if another `PixTray` instance already holds the endpoint,
/// which enforces the single-instance rule.
pub fn run() -> Result<()> {
    let root = pixtray_store::default_root().map_err(Error::from)?;

    // F6: config first (it carries the log level), then file logging and
    // the local crash handler. No network call happens anywhere here.
    let (cfg, status) = pixtray_core::ConfigHandle::open(root.join("config.toml"))
        .map_err(|e| Error::Config(e.to_string()))?;
    let logs_dir = root.join("logs");
    let _log_guard = pixtray_core::logging::init(&logs_dir, &cfg.get().logging.level)
        .map_err(|e| Error::Config(format!("log init: {e}")))?;
    pixtray_core::logging::install_crash_handler(&logs_dir.join("crashes"))
        .map_err(|e| Error::Config(format!("crash handler: {e}")))?;
    match status {
        pixtray_core::ConfigStatus::Clean | pixtray_core::ConfigStatus::Created => {}
        pixtray_core::ConfigStatus::CorruptedBackedUp(p)
        | pixtray_core::ConfigStatus::UnknownVersionBackedUp(p) => {
            // H5 surfaces this as a toast; the log line is the record for now.
            tracing::error!(backup = %p.display(),
                "config file was unreadable; backed up and reset to defaults");
        }
    }

    // F5: create the data root and open the shared catalog before serving.
    // Capture/bundle/MCP tasks write through this same store.
    let store = pixtray_store::Store::open(&root).map_err(Error::from)?;
    tracing::info!(root = %store.root().display(), "pixtray store ready");

    let name = pixtray_ipc::endpoint_name();
    let listener = pixtray_ipc::Listener::bind(&name).map_err(|e| {
        Error::Ipc(format!(
            "cannot bind {name}: {e} (another PixTray instance is probably running)"
        ))
    })?;
    tracing::info!(endpoint = %name, "pixtray app listening on ipc");
    let cfg = std::sync::Arc::new(cfg);
    // M1-M7 + S2-S5: every agent tool call is executed by this hub.
    agent::install(std::sync::Arc::new(agent::Agents::new(cfg.clone(), &root)));
    retention::start(root.clone(), cfg.clone());
    // U3: read the text of captures in the background for search.
    #[cfg(target_os = "windows")]
    text_index::spawn(cfg.clone(), root.clone());
    // M9: optional MCP over HTTP on 127.0.0.1 (off by default).
    mcp_http::spawn(cfg.clone());
    std::thread::spawn({
        let listener = listener;
        let cfg = cfg.clone();
        move || serve_ipc(&listener, &cfg)
    });

    // Updates (GitHub releases): drop a leftover old exe, then look once
    // a day when the user allows it.
    update::cleanup_old();
    #[cfg(target_os = "windows")]
    {
        let cfg = cfg.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(30));
            loop {
                if cfg.get().general.check_updates
                    && update::due(update::load().last_check, pixtray_store::Store::now_ms())
                {
                    tray::announce_update(&update::check_now());
                }
                std::thread::sleep(std::time::Duration::from_secs(3600));
            }
        });
    }

    // H5: tray icon + menu on the main thread's message pump.
    #[cfg(target_os = "windows")]
    {
        run_tray(&cfg)
    }
    #[cfg(not(target_os = "windows"))]
    {
        // No tray off Windows for MVP: park the main thread.
        loop {
            std::thread::park();
        }
    }
}

/// winit pump loop driving the tray icon and menu events (H5).
#[cfg(target_os = "windows")]
#[allow(clippy::too_many_lines)]
fn run_tray(cfg: &pixtray_core::ConfigHandle) -> Result<()> {
    use winit::application::ApplicationHandler;
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};

    struct Pump<'a> {
        cfg: &'a pixtray_core::ConfigHandle,
        /// H1-H4 global shortcuts, re-bound when Settings change them
        /// (issue #2). Lives on this thread: it pumps their messages.
        hotkeys: Option<hotkeys::Hotkeys>,
        next_hotkey_check: std::time::Instant,
        tray: Option<tray::Tray>,
        mcp_enabled: bool,
        profile: String,
        data_root: std::path::PathBuf,
        welcome: bool,
    }

    impl Pump<'_> {
        /// Bind the configured shortcuts; a toast names any that another
        /// app holds, instead of a line in the log only.
        fn sync_hotkeys(&mut self) {
            let Some(h) = &mut self.hotkeys else {
                return;
            };
            let s = self.cfg.get().shortcuts;
            let errors = h.apply(&s.capture, &s.agent_kill_switch);
            for e in errors {
                tracing::error!("{e}");
                hotkeys::toast("PixTray", &e);
            }
            if let Some(t) = &self.tray {
                t.set_shortcuts(&s.capture, &s.agent_kill_switch);
            }
        }
    }

    impl ApplicationHandler for Pump<'_> {
        fn resumed(&mut self, _el: &ActiveEventLoop) {
            if self.tray.is_none() {
                let ctx = tray::TrayCtx {
                    mcp_enabled: self.mcp_enabled,
                    initial_profile: self.profile.clone(),
                    data_root: self.data_root.clone(),
                    shortcuts: {
                        let k = self.cfg.get().shortcuts;
                        [k.capture, k.agent_kill_switch]
                    },
                };
                match tray::Tray::new(&ctx) {
                    Ok(t) => self.tray = Some(t),
                    Err(e) => tracing::error!("tray: {e}"),
                }
                // U2: first launch opens the welcome, so the tray icon is
                // not the only sign PixTray started.
                if std::mem::take(&mut self.welcome) {
                    tray::open_ui("welcome", None);
                }
            }
        }

        fn window_event(
            &mut self,
            _el: &ActiveEventLoop,
            _id: winit::window::WindowId,
            _event: winit::event::WindowEvent,
        ) {
        }

        fn about_to_wait(&mut self, el: &ActiveEventLoop) {
            let mut quit = false;
            if let Some(t) = &self.tray {
                t.pump(&mut quit);
            }
            if quit {
                el.exit();
                return;
            }
            // The config handle reloads on a file change (one stat).
            if std::time::Instant::now() >= self.next_hotkey_check {
                self.next_hotkey_check =
                    std::time::Instant::now() + std::time::Duration::from_secs(1);
                self.sync_hotkeys();
            }
            el.set_control_flow(ControlFlow::wait_duration(
                std::time::Duration::from_millis(100),
            ));
        }
    }

    let el = EventLoop::new().map_err(|e| Error::Config(format!("event loop: {e}")))?;
    let hotkeys = match hotkeys::Hotkeys::new() {
        Ok(h) => Some(h),
        Err(e) => {
            tracing::error!("hotkey manager failed: {e}");
            None
        }
    };
    let mut pump = Pump {
        cfg,
        hotkeys,
        next_hotkey_check: std::time::Instant::now(),
        tray: None,
        mcp_enabled: cfg.get().mcp.enabled,
        profile: cfg.get().profile.default.clone(),
        data_root: pixtray_store::default_root().unwrap_or_default(),
        // Isolated test / demo instances never pop the welcome.
        welcome: !cfg.get().general.onboarded && std::env::var_os("PIXTRAY_INSTANCE").is_none(),
    };
    el.run_app(&mut pump)
        .map_err(|e| Error::Config(format!("event loop: {e}")))?;
    Ok(())
}

/// Session keys handed out by `session.bind`: key -> the bound connection.
fn sessions() -> &'static std::sync::Mutex<std::collections::HashMap<String, u64>> {
    static S: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, u64>>> =
        std::sync::OnceLock::new();
    S.get_or_init(Default::default)
}

/// Accept IPC clients, one thread each. A `pixtray mcp` stdio helper
/// sends `session.bind` first: when its connection closes, the agent's
/// session is over and its recordings are stopped (issue #7). Per-request
/// connections (CLI, HTTP bundle links) never bind.
///
/// `session.bind` answers a random session key. The helper opens spare
/// connections when the first one is busy (a permission prompt waiting,
/// issue #36) and joins them to the session with `session.attach`, so
/// they share its "for this session" answers and recordings. A spare
/// connection closing ends nothing; the bound one does.
fn serve_ipc(listener: &pixtray_ipc::Listener, cfg: &std::sync::Arc<pixtray_core::ConfigHandle>) {
    // One thread per connection, at most this many at once (ROB-02).
    const MAX_CONNECTIONS: usize = 64;
    let live = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut next: u64 = 0;
    loop {
        match listener.accept() {
            Ok((stream, peer)) => {
                if live.load(std::sync::atomic::Ordering::SeqCst) >= MAX_CONNECTIONS {
                    tracing::warn!(peer = %peer, "ipc: too many connections, refusing one");
                    drop(stream);
                    continue;
                }
                tracing::info!(peer = %peer, "ipc client accepted");
                next += 1;
                let conn = next;
                let cfg = std::sync::Arc::clone(cfg);
                let live = std::sync::Arc::clone(&live);
                live.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                std::thread::spawn(move || {
                    agent::set_connection(conn);
                    agent::set_peer_pid(peer.pid);
                    // The session key this connection owns, once bound.
                    let owned: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None);
                    let attached = std::cell::Cell::new(false);
                    let _ = pixtray_ipc::handle_connection(stream, |req| {
                        match req.method.as_str() {
                            "session.bind" if !attached.get() => {
                                let mut key = owned.borrow_mut();
                                if key.is_none() {
                                    let k = pixtray_mcp::http::new_token();
                                    if !k.is_empty()
                                        && let Ok(mut m) = sessions().lock()
                                    {
                                        m.insert(k.clone(), conn);
                                    }
                                    *key = Some(k);
                                }
                                let k = key.clone().unwrap_or_default();
                                return Response::ok(req.id, serde_json::json!({ "session": k }));
                            }
                            "session.attach" if owned.borrow().is_none() => {
                                let key = req.params.get("session").and_then(|v| v.as_str());
                                let target = key
                                    .filter(|k| !k.is_empty())
                                    .and_then(|k| sessions().lock().ok()?.get(k).copied());
                                return match target {
                                    Some(c) => {
                                        attached.set(true);
                                        agent::set_connection(c);
                                        Response::ok(req.id, serde_json::json!("attached"))
                                    }
                                    None => Response::err(
                                        req.id,
                                        "NOT_FOUND",
                                        "no such session (it ended)",
                                    ),
                                };
                            }
                            "session.bind" | "session.attach" => {
                                return Response::err(
                                    req.id,
                                    "INVALID_ARGUMENT",
                                    "this connection is already in a session",
                                );
                            }
                            _ => {}
                        }
                        handle_request(req, &cfg)
                    });
                    if let Some(k) = owned.borrow().as_ref()
                        && let Ok(mut m) = sessions().lock()
                    {
                        m.remove(k);
                    }
                    if let Some(h) = agent::hub() {
                        if owned.borrow().is_some() {
                            h.connection_closed(conn);
                        } else if !attached.get() {
                            h.forget_connection(conn);
                        }
                    }
                    live.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                });
            }
            Err(e) => {
                tracing::error!("ipc accept loop: {e}");
                return;
            }
        }
    }
}

/// Method table served over IPC. F2 scope: `ping` and `mcp.status`.
/// Later tasks add capture/bundle/focus methods behind the security layer.
fn handle_request(req: &Request, cfg: &pixtray_core::ConfigHandle) -> Response {
    match req.method.as_str() {
        "ping" => Response::ok(req.id, json!("pong")),
        // F6: live value from config.toml, hot-reloaded on each call.
        // MCP stays OFF until the user enables it in Settings.
        // `config`: the file the app reads, so `pixtray mcp` can name it
        // where there is no Settings window (Linux, issue #42).
        "mcp.status" => Response::ok(
            req.id,
            json!({ "enabled": cfg.get().mcp.enabled, "config": cfg.path() }),
        ),
        // M8: newest user capture id, polled by resource subscriptions.
        "mcp.latest_user" => {
            Response::ok(req.id, json!(agent::hub().and_then(|h| h.latest_capture())))
        }
        // M9: HTTP transport state for the settings page (no token).
        "mcp.http_status" => Response::ok(req.id, mcp_http::status(cfg)),
        "mcp.http_regen" => match mcp_http::regenerate(cfg) {
            Ok(()) => Response::ok(req.id, mcp_http::status(cfg)),
            Err(e) => Response::err(req.id, "INTERNAL", e),
        },
        // M1: tool calls relayed by `pixtray mcp`; policy lives in `agent`.
        // Updates: the tray installs (it restarts itself afterwards).
        #[cfg(target_os = "windows")]
        "update.check" => Response::ok(
            req.id,
            serde_json::to_value(update::check_now()).unwrap_or_default(),
        ),
        // Add-ons: install companion apps (PixPilot) from their releases.
        #[cfg(target_os = "windows")]
        "addons.check" => Response::ok(
            req.id,
            serde_json::to_value(addons::check_now()).unwrap_or_default(),
        ),
        #[cfg(target_os = "windows")]
        "addons.install" => {
            let id = req
                .params
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            tray::install_addon(&id);
            Response::ok(req.id, json!("installing"))
        }
        // PixPilot card: live control state + the one-shot CLI verbs
        // (`PixPilot.exe arm|stop|state|quit` + autostart / uninstall).
        #[cfg(target_os = "windows")]
        "addons.pilot_state" | "addons.pilot" | "addons.uninstall" => addons_control(req),
        #[cfg(target_os = "windows")]
        "update.install" => {
            tray::install_update();
            Response::ok(req.id, json!("installing"))
        }
        // B5: a signed bundle link opened through the HTTP server.
        "bundle.link_read" => match agent::hub() {
            Some(h) => match h.link_read(&req.params) {
                Ok(v) => Response::ok(req.id, v),
                Err(e) => Response::err(req.id, e.code, e.message),
            },
            None => Response::err(req.id, "MCP_DISABLED", "agent hub not started"),
        },
        "mcp.links_revoke" => match mcp_http::revoke_links(cfg) {
            Ok(()) => Response::ok(req.id, json!("revoked")),
            Err(e) => Response::err(req.id, "INTERNAL", e),
        },
        // Linux permission prompt: another `pixtray consent` process of the
        // same user answers while the agent call is blocked on its own
        // connection (one thread per connection).
        #[cfg(not(target_os = "windows"))]
        "consent.pending" => Response::ok(req.id, consent_linux::pending_json()),
        #[cfg(not(target_os = "windows"))]
        "consent.reply" => {
            let answer = req
                .params
                .get("answer")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            match consent_linux::reply(answer) {
                Ok(()) => Response::ok(req.id, json!("ok")),
                Err(e) => Response::err(req.id, "NOT_FOUND", e),
            }
        }
        "mcp.call" => match agent::hub() {
            Some(h) => match h.call(&req.params) {
                Ok(v) => Response::ok(req.id, v),
                Err(e) => Response::err(req.id, e.code, e.message),
            },
            None => Response::err(req.id, "MCP_DISABLED", "agent hub not started"),
        },
        _ => Response::err(
            req.id,
            "UNKNOWN_METHOD",
            format!("unknown method {:?}", req.method),
        ),
    }
}

/// Add-ons control verbs: `PixPilot`'s live state, its one-shot CLI
/// actions and the app's own uninstaller (Windows only).
#[cfg(target_os = "windows")]
fn addons_control(req: &Request) -> Response {
    match req.method.as_str() {
        "addons.pilot_state" => Response::ok(
            req.id,
            serde_json::to_value(addons::pilot_state()).unwrap_or_default(),
        ),
        "addons.pilot" => {
            let action = req
                .params
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            match addons::pilot_do(&action) {
                Ok(s) => Response::ok(req.id, serde_json::to_value(s).unwrap_or_default()),
                Err(e) => Response::err(req.id, "PILOT", e),
            }
        }
        _ => {
            let id = req
                .params
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            match addons::uninstall_now(id) {
                Ok(()) => Response::ok(req.id, json!("uninstalling")),
                Err(e) => Response::err(req.id, "UNINSTALL", e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    fn test_cfg() -> pixtray_core::ConfigHandle {
        let dir = tempfile::tempdir().expect("tmp");
        // Keep the tempdir alive by leaking it in tests.
        let path = dir.keep().join("config.toml");
        let (h, _) = pixtray_core::ConfigHandle::open(path).expect("cfg");
        h
    }

    #[test]
    fn ping_and_unknown_methods() {
        let cfg = test_cfg();
        let pong = super::handle_request(
            &pixtray_ipc::Request::new(1, "ping", serde_json::json!({})),
            &cfg,
        );
        assert_eq!(pong.result, Some(serde_json::json!("pong")));

        let status = super::handle_request(
            &pixtray_ipc::Request::new(2, "mcp.status", serde_json::json!({})),
            &cfg,
        );
        // MCP defaults OFF even with no config file on disk.
        let status = status.result.expect("status");
        assert_eq!(status["enabled"], serde_json::json!(false));
        // The file the app reads, for `pixtray mcp` to name (issue #42).
        assert!(
            status["config"]
                .as_str()
                .is_some_and(|p| p.ends_with("config.toml")),
            "{status}"
        );

        let unknown = super::handle_request(
            &pixtray_ipc::Request::new(3, "nope", serde_json::json!({})),
            &cfg,
        );
        assert_eq!(
            unknown.error.map(|e| e.code),
            Some("UNKNOWN_METHOD".to_string())
        );
    }
}
