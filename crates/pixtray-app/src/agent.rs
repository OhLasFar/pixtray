//! Agent tool execution (M2-M4, M7) behind the security layer (S2-S5).
//!
//! The MCP helper relays every `tools/call` here as IPC `mcp.call`. Order
//! of checks for every call: MCP switch (kill switch) -> first-contact
//! confirmation -> tool-specific policy (deny/allow lists, quotas,
//! confirmations) -> capture -> masking -> audit. Agents get eyes, never
//! hands: nothing in this module clicks, types or moves the mouse.
//! `security.confirm.bypass_all` turns every confirmation into an
//! automatic approval; the audit entry then lists the bypassed prompts.

// Pixel geometry is bounded by screen sizes (< 2^24), so these casts are
// exact; tool helpers keep uniform `Result` signatures for dispatch.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::many_single_char_names,
    clippy::unnecessary_wraps,
    clippy::needless_pass_by_value
)]

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine as _;
use pixtray_annotate::{Image, RectF, RedactMode, redact_regions};
use pixtray_capture::{CaptureBackend, CaptureOpts, CaptureTarget, Display, Rect, WindowInfo};
use pixtray_core::{Config, ConfigHandle};
use pixtray_security::{AuditEntry, AuditLog, RateLimiter, Redactor, WinInfo, WindowPolicy};
use serde_json::{Value, json};

mod access;
mod annotate;
mod args;
mod bundles;
mod capture;
mod elements;
mod history;
mod ocr;
mod recording;
mod report;
mod resources;
mod stability;

/// Agent captures in flight (tray badge, S4).
pub static AGENT_BUSY: AtomicUsize = AtomicUsize::new(0);
/// Unix ms of the last agent capture (tray pulse, S4).
pub static LAST_AGENT_CAPTURE: AtomicI64 = AtomicI64::new(0);

static HUB: OnceLock<Arc<Agents>> = OnceLock::new();

thread_local! {
    /// IPC connection served by this thread (0 = none), so a recording
    /// knows which MCP session started it (issue #7).
    static CONNECTION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// OS process id on the other end of that connection, as the OS
    /// reported it (named pipe client id, `SO_PEERCRED`). For a stdio agent
    /// this is the `pixtray mcp` process the agent started (issue #45).
    static PEER_PID: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    /// Consent prompts `security.confirm.bypass_all` auto-approved on
    /// this thread during the call being served: the audit entry lists
    /// them, so a bypass never reads as a user click.
    static CONSENT_BYPASSED: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Mark the IPC connection the current thread serves.
pub fn set_connection(id: u64) {
    CONNECTION.with(|c| c.set(id));
}

/// Record the OS-verified process id of the current thread's IPC peer, for
/// the audit log and the Linux permission prompt.
pub fn set_peer_pid(pid: Option<u32>) {
    PEER_PID.with(|c| c.set(pid));
}

/// Install the process-wide hub (app startup).
pub fn install(hub: Arc<Agents>) {
    let _ = HUB.set(hub);
}

/// The hub, once installed.
pub fn hub() -> Option<&'static Arc<Agents>> {
    HUB.get()
}

/// A tool failure the agent can read.
#[derive(Debug, Clone)]
pub struct ToolError {
    /// Stable code (`MCP_DISABLED`, `NOT_FOUND`, `DENIED_BY_POLICY`, ...).
    pub code: &'static str,
    /// Human message.
    pub message: String,
}

fn err(code: &'static str, message: impl Into<String>) -> ToolError {
    ToolError {
        code,
        message: message.into(),
    }
}

type ToolResult = Result<Value, ToolError>;

/// Shared state for agent calls.
pub struct Agents {
    cfg: Arc<ConfigHandle>,
    root: PathBuf,
    audit: AuditLog,
    limiter: Mutex<(u32, Arc<RateLimiter>)>,
    /// "Allow for this session" answers, per IPC connection (SEC-05).
    session_ok: Mutex<HashSet<(u64, String)>>,
    session_denied: Mutex<Vec<(String, Instant)>>,
    /// Windows `focus_window` moved away from: `(connection, hwnd, when)`.
    /// `restore_focus` only takes these, once (SEC-06).
    focus_back: Mutex<Vec<(u64, u64, Instant)>>,
    clients: Mutex<HashSet<String>>,
    capture_lock: Mutex<()>,
    recordings: Mutex<std::collections::HashMap<String, AgentRec>>,
    /// Held from the BUSY check until the new recording is registered, so
    /// two simultaneous starts cannot both pass (ROB-03).
    starting: std::sync::atomic::AtomicBool,
    #[cfg(target_os = "windows")]
    ui_cache: Mutex<std::collections::HashMap<String, UiCache>>,
}

/// Per-call bookkeeping for the audit line.
#[derive(Default)]
struct Trace {
    /// MCP `clientInfo.version` of the caller.
    client_version: String,
    target: Option<String>,
    bytes: u64,
    redactions: u32,
}

/// Default cap on OCR word boxes in one answer (`max_words`).
const OCR_MAX_WORDS: usize = 300;

impl Agents {
    /// Build the hub over the live config and data root.
    pub fn new(cfg: Arc<ConfigHandle>, root: &Path) -> Self {
        let per_min = cfg.get().security.captures_per_minute;
        Self {
            audit: AuditLog::new(&root.join("audit")),
            root: root.to_path_buf(),
            cfg,
            limiter: Mutex::new((
                per_min,
                Arc::new(RateLimiter::new(per_min, Duration::from_secs(60))),
            )),
            session_ok: Mutex::new(HashSet::new()),
            session_denied: Mutex::new(Vec::new()),
            focus_back: Mutex::new(Vec::new()),
            clients: Mutex::new(HashSet::new()),
            capture_lock: Mutex::new(()),
            recordings: Mutex::new(std::collections::HashMap::new()),
            starting: std::sync::atomic::AtomicBool::new(false),
            #[cfg(target_os = "windows")]
            ui_cache: Mutex::new(std::collections::HashMap::new()),
        }
    }

    /// Distinct clients seen since startup (tray label).
    pub fn client_count(&self) -> usize {
        self.clients.lock().map_or(0, |c| c.len())
    }

    /// Whether agents are currently allowed (MCP switch).
    pub fn enabled(&self) -> bool {
        self.cfg.get().mcp.enabled
    }

    /// Kill switch / re-enable (S4): persisted to `config.toml`, effective
    /// for the very next call (config is re-read on every call).
    pub fn set_enabled(&self, on: bool) -> Result<(), String> {
        let saved = self
            .cfg
            .update(|c| c.mcp.enabled = on)
            .map(|_| ())
            .map_err(|e| e.to_string());
        if !on {
            // The kill switch also ends what already started (SEC-07).
            self.stop_all_recordings();
        }
        saved
    }

    /// Stop every running agent recording (kill switch, agents off).
    pub fn stop_all_recordings(&self) {
        let Ok(recs) = self.recordings.lock() else {
            return;
        };
        for (id, r) in recs.iter() {
            if r.done.lock().is_ok_and(|d| d.is_none()) {
                tracing::warn!(recording = %id, client = %r.client, "agents turned off, stopping the recording");
                let _ = std::fs::write(&r.stop_file, b"stop");
            }
        }
    }

    /// The MCP session on IPC connection `conn` ended (client closed,
    /// crashed or was killed): stop every recording it left running, so
    /// none keeps filming the screen with nobody to stop it (issue #7).
    /// The recorder finishes the file as on a normal stop.
    pub fn connection_closed(&self, conn: u64) {
        if conn == 0 {
            return;
        }
        self.forget_connection(conn);
        let Ok(recs) = self.recordings.lock() else {
            return;
        };
        for (id, r) in recs.iter() {
            let running = r.done.lock().is_ok_and(|d| d.is_none());
            if r.conn == conn && running {
                tracing::warn!(recording = %id, client = %r.client, "agent session ended, stopping its recording");
                let _ = std::fs::write(&r.stop_file, b"stop");
            }
        }
    }

    /// An unbound IPC connection closed: drop its session answers.
    pub fn forget_connection(&self, conn: u64) {
        if let Ok(mut s) = self.session_ok.lock() {
            s.retain(|(c, _)| *c != conn);
        }
        if let Ok(mut f) = self.focus_back.lock() {
            f.retain(|(c, _, _)| *c != conn);
        }
    }

    /// Entry point for IPC `mcp.call`.
    pub fn call(&self, params: &Value) -> Result<Value, ToolError> {
        let client = params
            .get("client")
            .and_then(Value::as_str)
            .unwrap_or("mcp-client")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || "-_. ".contains(*c))
            .take(64)
            .collect::<String>();
        let version = params
            .get("client_version")
            .and_then(Value::as_str)
            .unwrap_or("")
            .chars()
            .take(32)
            .collect::<String>();
        let tool = params
            .get("tool")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let args = params.get("args").cloned().unwrap_or_else(|| json!({}));
        if let Ok(mut c) = self.clients.lock() {
            c.insert(client.clone());
        }
        let mut trace = Trace {
            client_version: version.clone(),
            ..Trace::default()
        };
        let res = self
            .dispatch(&client, &tool, &args, &mut trace)
            .map(fit_budget);
        let bypassed = CONSENT_BYPASSED.with(std::cell::RefCell::take);
        let (result, bytes) = match &res {
            Ok(v) => ("ok".to_string(), v.to_string().len() as u64),
            Err(e) => (e.code.to_string(), 0),
        };
        let red = Redactor::new(&self.cfg.get().security.redact).ok();
        let mask = |t: &str| {
            red.as_ref()
                .map_or_else(|| t.to_string(), |r| r.redact_text(t).0)
        };
        let logged = self.audit.append(&AuditEntry {
            ts: pixtray_store::Store::now_ms(),
            client,
            client_version: version,
            pid: PEER_PID.with(std::cell::Cell::get),
            session: CONNECTION.with(std::cell::Cell::get),
            tool,
            params: pixtray_security::audit::sanitize_with(&args, &mask),
            target_resolved: trace.target,
            result,
            bytes: bytes.max(trace.bytes),
            redactions_count: trace.redactions,
            bypassed_consents: bypassed,
        });
        if let Err(e) = logged {
            // Never silent (SEC-10): the call went through unaudited.
            tracing::error!("agent audit log: cannot write ({e})");
        }
        res
    }

    fn dispatch(&self, client: &str, tool: &str, args: &Value, tr: &mut Trace) -> ToolResult {
        let cfg = self.cfg.get();
        if !cfg.mcp.enabled {
            return Err(err(
                "MCP_DISABLED",
                format!(
                    "agents are off in PixTray. Ask the user to {}.",
                    where_to_set(
                        "enable them (tray menu or Settings > Agents)",
                        "[mcp] enabled = true",
                        Some(self.cfg.path()),
                    )
                ),
            ));
        }
        self.first_contact(client, &cfg)?;
        match tool {
            "list_displays" => list_displays(),
            "list_windows" => self.list_windows(client, &cfg, args),
            "capture" => self.capture(client, &cfg, args, tr),
            "focus_window" => self.focus_window(client, &cfg, args, tr),
            "restore_focus" => self.restore_focus(client, &cfg, args, tr),
            "get_latest" => self.get_latest(client, &cfg, args, tr),
            "get_capture" => self.get_capture(client, &cfg, args, tr),
            "bundle_create" => self.bundle_create(client, args),
            "bundle_add" => self.bundle_add(client, &cfg, args, tr),
            "bundle_finalize" => self.bundle_finalize(args),
            "bundle_get" => self.bundle_get(client, &cfg, args, tr),
            "bundle_list" => self.bundle_list(&cfg, args),
            "get_annotations" => self.get_annotations(client, &cfg, args),
            "annotate_capture" => self.annotate_capture(client, &cfg, args, tr),
            "report_bug" => self.report_bug(client, &tr.client_version.clone(), &cfg, args),
            // M8: resources (not in tools/list; the MCP server maps
            // resources/list and resources/read onto these).
            "_resources_list" => self.resources_list(client, &cfg, tr),
            "_resource_read" => self.resource_read(client, &cfg, args, tr),
            "start_recording" => self.start_recording(client, &cfg, args, tr),
            "stop_recording" => self.stop_recording(client, args, tr),
            "extract_frames" => self.extract_frames(client, &cfg, args, tr),
            "ocr" => self.ocr_tool(client, &cfg, args, tr),
            "get_watch_latest" => self.get_watch_latest(client, &cfg, args, tr),
            "wait_for_stable" => self.wait_for_stable(client, &cfg, args, tr),
            "diff_captures" => self.diff_captures(client, &cfg, args, tr),
            "get_ui_elements" => self.get_ui_elements(client, &cfg, args),
            other => Err(err("NOT_FOUND", format!("unknown tool {other}"))),
        }
    }

    // ----- consent ------------------------------------------------------

    fn always(cfg: &Config, key: &str) -> bool {
        cfg.security.confirm.always.iter().any(|a| a == key)
    }

    fn remember_always(&self, key: &str) {
        let _ = self.cfg.update(|c| {
            if !c.security.confirm.always.iter().any(|a| a == key) {
                c.security.confirm.always.push(key.to_string());
            }
        });
    }

    /// Ask the user (S4). `key` identifies the rule for "always".
    /// `buttons`: the "allow for this session" and "always allow" labels,
    /// saying what each one does (#25).
    fn consent(
        &self,
        cfg: &Config,
        key: &str,
        title: &str,
        text: &str,
        buttons: [&str; 2],
    ) -> Result<(), ToolError> {
        // The user turned every prompt off: approve like an "always"
        // answer, without a dialog. Deny lists, masking and quotas are
        // policy, not prompts; they still apply (SEC-02/03/05).
        if cfg.security.confirm.bypass_all {
            CONSENT_BYPASSED.with(|b| b.borrow_mut().push(key.to_string()));
            return Ok(());
        }
        let conn = CONNECTION.with(std::cell::Cell::get);
        if Self::always(cfg, key)
            || self
                .session_ok
                .lock()
                .is_ok_and(|s| s.contains(&(conn, key.to_string())))
        {
            return Ok(());
        }
        // A refusal sticks for a minute so a looping agent cannot spam
        // the user with dialogs.
        if let Ok(mut d) = self.session_denied.lock() {
            d.retain(|(_, t)| t.elapsed() < Duration::from_secs(60));
            if d.iter().any(|(k, _)| k == key) {
                return Err(err("USER_DECLINED", "the user refused this a moment ago"));
            }
        }
        let choice = consent_choice(title, text, buttons);
        match choice {
            ConsentChoice::Once => {
                if let Ok(mut s) = self.session_ok.lock() {
                    s.insert((conn, key.to_string()));
                }
                Ok(())
            }
            ConsentChoice::Timeout | ConsentChoice::NoDialog => {
                // Treated like a refusal for a minute, so a looping agent
                // does not pile prompts up (issue #23).
                if let Ok(mut d) = self.session_denied.lock() {
                    d.push((key.to_string(), Instant::now()));
                }
                Err(err(
                    "CONSENT_TIMEOUT",
                    if matches!(choice, ConsentChoice::NoDialog) {
                        "PixTray could not show its permission dialog (zenity is missing or the display cannot be reached) and nobody answered from a terminal within 45 s. Ask the user to run `pixtray consent` in a terminal to see the question, then `pixtray consent allow`, `always` or `deny`, and retry."
                    } else {
                        "the user did not answer the PixTray permission prompt within 45 s; ask them to look at their screen, then retry"
                    },
                ))
            }
            ConsentChoice::Always => {
                self.remember_always(key);
                Ok(())
            }
            ConsentChoice::Deny => {
                if let Ok(mut d) = self.session_denied.lock() {
                    d.push((key.to_string(), Instant::now()));
                }
                Err(err("USER_DECLINED", "the user refused"))
            }
        }
    }

    fn first_contact(&self, client: &str, cfg: &Config) -> Result<(), ToolError> {
        if !cfg.security.confirm.new_client {
            return Ok(());
        }
        self.consent(
            cfg,
            &format!("{client}:connect"),
            crate::i18n::t("PixTray: new agent"),
            &crate::i18n::tf(
                "“{}” wants to see your screen through PixTray (captures, window list, your captures and bundles). It can neither click nor type.",
                &[&client],
            ),
            [
                crate::i18n::t("Let it see the screen for this session"),
                crate::i18n::t("Always trust this agent"),
            ],
        )
    }

    // ----- policy helpers -------------------------------------------------

    fn policy(cfg: &Config) -> Result<WindowPolicy, ToolError> {
        WindowPolicy::from_config(&cfg.security).map_err(|e| {
            err(
                "POLICY_ERROR",
                format!("invalid security rule in config: {e}"),
            )
        })
    }

    fn redactor(cfg: &Config) -> Result<Redactor, ToolError> {
        Redactor::new(&cfg.security.redact).map_err(|e| {
            err(
                "POLICY_ERROR",
                format!("invalid redaction rule in config: {e}"),
            )
        })
    }

    fn rate_check(&self, client: &str, cfg: &Config) -> Result<(), ToolError> {
        let per = cfg.security.captures_per_minute;
        let limiter = {
            let Ok(mut l) = self.limiter.lock() else {
                return Err(err("INTERNAL", "limiter lock"));
            };
            if l.0 != per {
                *l = (
                    per,
                    Arc::new(RateLimiter::new(per, Duration::from_secs(60))),
                );
            }
            Arc::clone(&l.1)
        };
        limiter.check(client).map_err(|retry| {
            err(
                "RATE_LIMITED",
                format!(
                    "capture quota reached ({per}/min); retry in {} s",
                    retry.as_secs().max(1)
                ),
            )
        })
    }
}

/// An agent recording running in a `pixtray record` child (M10).
struct AgentRec {
    client: String,
    /// IPC connection of the MCP session that started it (0 = unknown).
    conn: u64,
    stop_file: PathBuf,
    started: Instant,
    /// Filled by the watcher thread when the child exits.
    done: Arc<Mutex<Option<Result<Value, String>>>>,
}

/// Screen rectangles of windows hidden from `client`, z-order aware: what
/// a full-screen capture would black out. Used live while recording.
#[must_use]
pub fn blocked_rects(client: &str, cfg: &Config) -> Vec<(i32, i32, i32, i32)> {
    let Ok(policy) = WindowPolicy::from_config(&cfg.security) else {
        // A broken rule hides everything rather than nothing.
        return vec![(i32::MIN / 2, i32::MIN / 2, i32::MAX / 2, i32::MAX / 2)];
    };
    let backend = crate::capture::default_backend();
    // Fail closed (SEC-03): without the window list, hide everything.
    let Ok(mut wins) = backend.windows() else {
        return vec![(i32::MIN / 2, i32::MIN / 2, i32::MAX / 2, i32::MAX / 2)];
    };
    wins.sort_by_key(|w| w.z_order);
    let zs: Vec<((i32, i32, i32, i32), bool)> = wins
        .iter()
        .filter(|w| !w.minimized)
        .map(|w| {
            (
                (w.bounds.left, w.bounds.top, w.bounds.right, w.bounds.bottom),
                policy.blocks(Some(client), &win_info(w)),
            )
        })
        .collect();
    let mut out = pixtray_security::blackout_regions(&zs);
    // Permanent per-app zones apply to recordings too (SEC-07).
    if cfg.security.redact.enabled {
        for w in wins.iter().filter(|w| !w.minimized) {
            for z in &cfg.security.zones {
                if z.process.eq_ignore_ascii_case(&w.process) {
                    let zw = if z.w == 0 { w.bounds.width() } else { z.w };
                    out.push((
                        w.bounds.left + z.x,
                        w.bounds.top + z.y,
                        w.bounds.left + z.x + zw,
                        w.bounds.top + z.y + z.h,
                    ));
                }
            }
        }
    }
    out
}

/// UI elements an agent listed recently (C6): ids stay valid a minute.
#[cfg(target_os = "windows")]
#[derive(Default)]
struct UiCache {
    at: Option<Instant>,
    hwnd: u64,
    items: Vec<pixtray_security::win::UiElement>,
}

/// A screen rectangle grabbed with GDI as a capture frame (C6 fast path);
/// `None` lets the caller fall back to the normal backend.
#[cfg(target_os = "windows")]
fn grab_rect(r: Rect, scale: f64, cursor: bool) -> Option<pixtray_capture::Frame> {
    let area = pixtray_media::Area {
        x: r.left,
        y: r.top,
        w: u32::try_from(r.width()).ok()?,
        h: u32::try_from(r.height()).ok()?,
    };
    let mut g = pixtray_media::grab::Grabber::with(area, false, cursor).ok()?;
    let (w, h) = g.size();
    let mut px = g.grab().ok()?.to_vec();
    for p in px.chunks_exact_mut(4) {
        p.swap(0, 2);
        p[3] = 255;
    }
    Some(pixtray_capture::Frame {
        data: pixtray_capture::FrameData::Rgba8(px),
        w,
        h,
        scale,
        origin: (r.left, r.top),
        timestamp: std::time::SystemTime::now(),
        backend: "gdi",
        hdr: false,
    })
}

#[cfg(not(target_os = "windows"))]
fn grab_rect(_: Rect, _: f64, _: bool) -> Option<pixtray_capture::Frame> {
    None
}

/// Copy of `img` limited to `r` (image pixels, clamped).
fn crop_image(img: &Image, x: u32, y: u32, w: u32, h: u32) -> Result<Image, ToolError> {
    let (x, y) = (x.min(img.w), y.min(img.h));
    let (w, h) = (w.min(img.w - x), h.min(img.h - y));
    if w == 0 || h == 0 {
        return Err(err(
            "OFFSCREEN",
            "the element is outside the captured window",
        ));
    }
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for row in y..y + h {
        let i = ((row * img.w + x) * 4) as usize;
        px.extend_from_slice(&img.rgba[i..i + (w * 4) as usize]);
    }
    Image::new(w, h, px).map_err(|e| err("INTERNAL", e.to_string()))
}

/// Is a process still running (a watch's CLI)?
fn pid_alive(pid: u32) -> bool {
    #[cfg(target_os = "windows")]
    #[allow(unsafe_code)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // SAFETY: a query-only handle that is closed right after; the exit
        // code is written to a local u32.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return false;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(h, &raw mut code) != 0;
            CloseHandle(h);
            // 259 = STILL_ACTIVE
            ok && code == 259
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::path::Path::new(&format!("/proc/{pid}")).exists()
    }
}

// ----- free helpers -----------------------------------------------------

/// Largest answer sent back over IPC: under the 8 MiB frame limit, with
/// room for the JSON envelope (ROB-01).
const ANSWER_BUDGET: usize = 7 * 1024 * 1024;

/// Drop trailing images until the answer fits [`ANSWER_BUDGET`], and say
/// so, instead of sending a frame the helper would refuse.
fn fit_budget(mut v: Value) -> Value {
    let size = |v: &Value| serde_json::to_vec(v).map_or(usize::MAX, |b| b.len());
    let mut dropped = 0usize;
    while size(&v) > ANSWER_BUDGET {
        let popped = v
            .get_mut("images")
            .and_then(Value::as_array_mut)
            .and_then(Vec::pop);
        if popped.is_none() {
            break;
        }
        dropped += 1;
    }
    if dropped > 0 {
        let note = format!(
            " ({dropped} image(s) left out: the answer was too large; ask for fewer or smaller images)"
        );
        if let Some(t) = v.get("text").and_then(Value::as_str) {
            v["text"] = json!(format!("{t}{note}"));
        }
        if let Some(s) = v.get_mut("structured").and_then(Value::as_object_mut) {
            s.insert("images_omitted".into(), json!(dropped));
        }
    }
    v
}

fn answer(text: String, structured: Value, images: Vec<Value>, links: Vec<Value>) -> Value {
    json!({"text": text, "structured": structured, "images": images, "links": links, "is_error": false})
}

fn unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// B5: the same folder seen from WSL (`C:\x` -> `/mnt/c/x`).
fn wsl_path(p: &Path) -> Option<String> {
    let s = p.display().to_string();
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
    let mut chars = s.chars();
    let drive = chars.next().filter(char::is_ascii_alphabetic)?;
    if chars.next() != Some(':') {
        return None;
    }
    Some(format!(
        "/mnt/{}{}",
        drive.to_ascii_lowercase(),
        chars.as_str().replace('\\', "/")
    ))
}

fn link(path: &Path, mime: &str) -> Value {
    let uri = format!(
        "file:///{}",
        path.display()
            .to_string()
            .replace('\\', "/")
            .trim_start_matches('/')
    );
    json!({
        "uri": uri,
        "name": path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        "mime": mime,
    })
}

fn mime_for(p: &Path) -> &'static str {
    match p
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .as_deref()
    {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("mp4") => "video/mp4",
        _ => "image/png",
    }
}

fn rect_json(r: &Rect) -> Value {
    json!({"x": r.left, "y": r.top, "w": r.width(), "h": r.height()})
}

fn rectf_json(r: &RectF) -> Value {
    json!({"x": r.x.round(), "y": r.y.round(), "w": r.w.round(), "h": r.h.round()})
}

fn win_info(w: &WindowInfo) -> WinInfo {
    WinInfo {
        hwnd: w.hwnd,
        process: w.process.clone(),
        title: w.title.clone(),
        bounds: (w.bounds.left, w.bounds.top, w.bounds.right, w.bounds.bottom),
        excluded_from_capture: excluded(w.hwnd),
    }
}

fn excluded(hwnd: u64) -> bool {
    #[cfg(target_os = "windows")]
    {
        crate::win_focus::excluded_from_capture(hwnd)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        false
    }
}

fn foreground() -> u64 {
    #[cfg(target_os = "windows")]
    {
        crate::win_focus::foreground()
    }
    #[cfg(not(target_os = "windows"))]
    {
        // Read-only: which X11 window is focused. Never raises it.
        crate::capture::default_backend()
            .focused_window_id()
            .ok()
            .flatten()
            .unwrap_or(0)
    }
}

/// Where the user changes a setting, for error messages: the Settings page
/// on Windows, `config.toml` elsewhere (no Settings window, issue #46).
fn where_to_set(windows: &str, toml: &str, config: Option<&std::path::Path>) -> String {
    if cfg!(target_os = "windows") {
        windows.to_string()
    } else {
        let file = config.map_or_else(|| "config.toml".to_string(), |p| p.display().to_string());
        format!("set {toml} in {file} (read live, no restart)")
    }
}

/// `WINDOW_MINIMIZED`: on Windows the agent can restore the window itself;
/// on Linux it cannot (`PixTray` never raises a window there).
pub(super) const MINIMIZED: &str = if cfg!(target_os = "windows") {
    "the window is minimized; call focus_window first"
} else {
    "the window is minimized; ask the user to restore it (PixTray never raises a window on Linux)"
};

/// What the permission prompt returned, independent of the OS dialog.
enum ConsentChoice {
    Once,
    Always,
    Deny,
    Timeout,
    /// Linux: no dialog could be shown and nobody answered from a terminal.
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    NoDialog,
}

fn consent_choice(title: &str, text: &str, buttons: [&str; 2]) -> ConsentChoice {
    #[cfg(target_os = "windows")]
    {
        match crate::win_ui::ask_permission(&crate::win_ui::Prompt {
            title,
            text,
            allow: buttons[0],
            always: buttons[1],
        }) {
            crate::win_ui::Answer::Once => ConsentChoice::Once,
            crate::win_ui::Answer::Always => ConsentChoice::Always,
            crate::win_ui::Answer::Deny => ConsentChoice::Deny,
            crate::win_ui::Answer::Timeout => ConsentChoice::Timeout,
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        // The MCP name is whatever the client declared; the program path
        // comes from the kernel (issue #45).
        let program = PEER_PID
            .with(std::cell::Cell::get)
            .and_then(crate::consent_linux::peer_program);
        let text = match program {
            Some(p) => format!("{text}\n\n{}", crate::i18n::tf("Program: {}", &[&p])),
            None => text.to_string(),
        };
        match crate::consent_linux::ask(title, &text, buttons[0], buttons[1]) {
            crate::consent_linux::Answer::Once => ConsentChoice::Once,
            crate::consent_linux::Answer::Always => ConsentChoice::Always,
            crate::consent_linux::Answer::Deny => ConsentChoice::Deny,
            crate::consent_linux::Answer::Timeout => ConsentChoice::Timeout,
            crate::consent_linux::Answer::NoDialog => ConsentChoice::NoDialog,
        }
    }
}

fn cursor() -> Option<(i32, i32)> {
    #[cfg(target_os = "windows")]
    {
        crate::win_focus::cursor()
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

fn notify(text: &str) {
    #[cfg(target_os = "windows")]
    crate::tray::notify("PixTray", text);
    #[cfg(not(target_os = "windows"))]
    tracing::info!("{text}");
}

fn parse_hwnd(s: &str) -> Result<u64, ToolError> {
    let t = s.trim();
    let r = if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        u64::from_str_radix(h, 16)
    } else {
        t.parse::<u64>()
    };
    r.map_err(|_| err("INVALID_ARGUMENT", format!("bad window_id {s:?}")))
}

/// A `region` target as a screen rectangle, checked before any
/// arithmetic (ROB-04): coordinates within the virtual-screen range,
/// sides from 1 to 32768 px, no overflow, and the result is refused
/// rather than silently clamped.
fn region_rect(target: &Value, displays: &[Display]) -> Result<Rect, ToolError> {
    const COORD: i64 = 1 << 20;
    const SIDE: i64 = 32_768;
    let g = |k: &str| -> Result<i64, ToolError> {
        target
            .get(k)
            .and_then(Value::as_i64)
            .ok_or_else(|| err("INVALID_ARGUMENT", format!("region needs an integer {k}")))
    };
    let (mut x, mut y, w, h) = (g("x")?, g("y")?, g("w")?, g("h")?);
    if !(1..=SIDE).contains(&w) || !(1..=SIDE).contains(&h) {
        return Err(err(
            "INVALID_ARGUMENT",
            format!("region w and h must be 1 to {SIDE}"),
        ));
    }
    if !(-COORD..=COORD).contains(&x) || !(-COORD..=COORD).contains(&y) {
        return Err(err("INVALID_ARGUMENT", "region x/y are out of range"));
    }
    if let Some(id) = target.get("display_id").and_then(Value::as_str) {
        let d = pick_display(displays, Some(id))?;
        x += i64::from(d.bounds_physical.left);
        y += i64::from(d.bounds_physical.top);
    }
    let c =
        |v: i64| i32::try_from(v).map_err(|_| err("INVALID_ARGUMENT", "region is out of range"));
    Ok(Rect::new(c(x)?, c(y)?, c(x + w)?, c(y + h)?))
}

fn pick_display(displays: &[Display], id: Option<&str>) -> Result<Display, ToolError> {
    match id {
        Some(id) => displays
            .iter()
            .find(|d| d.id == id || d.id.ends_with(id))
            .cloned()
            .ok_or_else(|| err("NOT_FOUND", format!("no display {id}; see list_displays"))),
        None => displays
            .iter()
            .find(|d| d.primary)
            .or_else(|| displays.first())
            .cloned()
            .ok_or_else(|| err("NOT_FOUND", "no display")),
    }
}

fn list_displays() -> ToolResult {
    let backend = crate::capture::default_backend();
    let ds = backend
        .displays()
        .map_err(|e| err("CAPTURE_FAILED", e.to_string()))?;
    let list: Vec<Value> = ds
        .iter()
        .map(|d| {
            json!({
                "id": d.id,
                "name": d.name,
                "primary": d.primary,
                "bounds": rect_json(&d.bounds_physical),
                "logical_bounds": rect_json(&d.bounds_logical),
                "scale": d.scale,
                "hdr": d.hdr,
            })
        })
        .collect();
    let n = list.len();
    Ok(answer(
        format!("{n} display(s)"),
        json!({ "displays": list }),
        vec![],
        vec![],
    ))
}

fn capture_code(e: &pixtray_capture::Error) -> &'static str {
    match e.code() {
        "NOT_FOUND" => "NOT_FOUND",
        "WINDOW_MINIMIZED" => "WINDOW_MINIMIZED",
        "DESKTOP_SECURE" => "PROTECTED_CONTENT",
        "UNSUPPORTED" => "UNSUPPORTED_ON_PLATFORM",
        _ => "CAPTURE_FAILED",
    }
}

fn frame_image(f: &pixtray_capture::Frame) -> Result<Image, ToolError> {
    match &f.data {
        pixtray_capture::FrameData::Rgba8(px) => {
            Image::new(f.w, f.h, px.clone()).map_err(|e| err("INTERNAL", e.to_string()))
        }
        pixtray_capture::FrameData::F16(_) => Err(err(
            "UNSUPPORTED_ON_PLATFORM",
            "HDR frames are not supported yet",
        )),
    }
}

fn decode_any(path: &Path) -> Result<Image, ToolError> {
    if is_video(path) {
        return first_video_frame(path);
    }
    let bytes = std::fs::read(path).map_err(|e| err("NOT_FOUND", e.to_string()))?;
    let dynimg = image::load_from_memory(&bytes).map_err(|e| err("INTERNAL", e.to_string()))?;
    let rgba = dynimg.to_rgba8();
    let (w, h) = rgba.dimensions();
    Image::new(w, h, rgba.into_raw()).map_err(|e| err("INTERNAL", e.to_string()))
}

fn is_video(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4"))
}

/// The first frame of an MP4 recording: what an agent gets when it asks
/// for the image of a video capture (issue #22).
fn first_video_frame(path: &Path) -> Result<Image, ToolError> {
    let mut first: Option<(u32, u32, Vec<u8>)> = None;
    let _ = pixtray_media::frames::for_each(path, Duration::ZERO, &mut |_, w, h, rgba| {
        first = Some((w, h, rgba.to_vec()));
        false
    });
    let (w, h, rgba) = first.ok_or_else(|| {
        err(
            "CAPTURE_FAILED",
            "this recording has no readable frame; try extract_frames",
        )
    })?;
    Image::new(w, h, rgba).map_err(|e| err("INTERNAL", e.to_string()))
}

/// OCR + secret rules on the image (S3 c). Returns (count, note).
fn ocr_redact(
    img: &mut Image,
    cfg: &Config,
    red: &Redactor,
    out: &mut Vec<Value>,
) -> Result<usize, String> {
    if !cfg.security.redact.ocr {
        return Ok(0);
    }
    #[cfg(target_os = "windows")]
    {
        let lines = pixtray_security::win::ocr(&img.rgba, img.w, img.h)?;
        let boxes = red.boxes(&lines);
        let rects: Vec<RectF> = boxes
            .iter()
            .map(|(_, b)| {
                let b = b.inflate(3.0);
                RectF::new(b.x, b.y, b.w, b.h)
            })
            .collect();
        redact_regions(img, &rects, RedactMode::Box);
        for ((kind, _), r) in boxes.iter().zip(&rects) {
            out.push(json!({"reason": format!("secret:{kind}"), "bbox": rectf_json(r)}));
        }
        Ok(rects.len())
    }
    // No OCR engine on Linux. Sharing the image would skip a check the
    // user left enabled (SEC-03): fail closed. Titles and the deny list
    // still run. `security.redact.ocr = false` is the explicit opt-out.
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (img, red, out);
        if cfg.security.redact.ocr {
            return Err(
                "Linux has no OCR engine, so PixTray cannot look for secrets in this image. Nothing is shared. Set security.redact.ocr = false in config.toml to capture without OCR masking; the window deny list still applies."
                    .into(),
            );
        }
        Ok(0)
    }
}

/// Downscale (longest side <= `max`), optional grid, encode, enforce a
/// 5 MB base64 ceiling. Returns ((w, h), factor, base64, mime).
/// Agent-facing image: `((w, h), factor, base64, mime)`.
type AgentCopy = ((u32, u32), f64, String, &'static str);

fn agent_copy(
    img: &Image,
    max: u32,
    format: &str,
    quality: u8,
    grid: Option<u32>,
) -> Result<AgentCopy, ToolError> {
    let mut max = max;
    loop {
        let longest = img.w.max(img.h).max(1);
        let factor = (f64::from(max) / f64::from(longest)).min(1.0);
        let (w, h) = (
            ((f64::from(img.w) * factor).round() as u32).max(1),
            ((f64::from(img.h) * factor).round() as u32).max(1),
        );
        let mut small = if factor < 1.0 {
            let pm = img
                .to_pixmap()
                .map_err(|e| err("INTERNAL", e.to_string()))?;
            Image::from_pixmap(
                &pixtray_annotate::transform::resize(&pm, w, h)
                    .map_err(|e| err("INTERNAL", e.to_string()))?,
            )
        } else {
            img.clone()
        };
        if let Some(step) = grid.filter(|s| *s >= 10) {
            draw_grid(&mut small, step);
        }
        let (bytes, mime) = encode(&small, format, quality)?;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        if b64.len() <= 5 * 1024 * 1024 || max <= 256 {
            return Ok(((small.w, small.h), factor, b64, mime));
        }
        max = max * 3 / 4;
    }
}

fn encode(img: &Image, format: &str, quality: u8) -> Result<(Vec<u8>, &'static str), ToolError> {
    let (fmt, mime) = match format {
        "png" => ("png", "image/png"),
        "jpeg" | "jpg" => ("jpeg", "image/jpeg"),
        _ => ("webp", "image/webp"),
    };
    let frame = pixtray_capture::Frame {
        data: pixtray_capture::FrameData::Rgba8(img.rgba.clone()),
        w: img.w,
        h: img.h,
        scale: 1.0,
        origin: (0, 0),
        timestamp: std::time::SystemTime::now(),
        backend: "agent",
        hdr: false,
    };
    let f = pixtray_capture::ExportFormat::parse(fmt, quality)
        .map_err(|e| err("INVALID_ARGUMENT", e.to_string()))?;
    let bytes = pixtray_capture::encode(
        &frame,
        &pixtray_capture::ExportOpts {
            format: f,
            metadata: false,
            optimize_png: false,
        },
        &pixtray_capture::ExportMeta::default(),
    )
    .map_err(|e| err("INTERNAL", e.to_string()))?;
    Ok((bytes, mime))
}

/// Coordinate grid (M3): thin lines every `step` px, labels every 100 px.
fn draw_grid(img: &mut Image, step: u32) {
    let (w, h) = (img.w, img.h);
    let blend = |px: &mut [u8], c: [u8; 3], a: u32| {
        for i in 0..3 {
            px[i] = ((u32::from(px[i]) * (255 - a) + u32::from(c[i]) * a) / 255) as u8;
        }
    };
    for y in 0..h {
        for x in 0..w {
            let major = x % 100 == 0 || y % 100 == 0;
            let minor = x % step == 0 || y % step == 0;
            if major || minor {
                let i = ((y * w + x) * 4) as usize;
                blend(
                    &mut img.rgba[i..i + 4],
                    [255, 0, 160],
                    if major { 150 } else { 60 },
                );
            }
        }
    }
    // Labels: draw on a pixmap with the shared text engine.
    let Ok(mut pm) = img.to_pixmap() else {
        return;
    };
    let mut y = 0;
    while y < h {
        let mut x = 0;
        while x < w {
            if x % 100 == 0 && y % 100 == 0 {
                let label = format!("{x},{y}");
                pixtray_annotate::text::draw(
                    pm.data_mut(),
                    w,
                    h,
                    x as f32 + 2.0,
                    y as f32 + 1.0,
                    &label,
                    11.0,
                    true,
                    [255, 0, 160, 255],
                );
            }
            x += 100;
        }
        y += 100;
    }
    *img = Image::from_pixmap(&pm);
}

#[cfg(test)]
mod budget_tests {
    use super::*;

    #[test]
    fn extreme_regions_are_refused_not_clamped() {
        let d: Vec<Display> = Vec::new();
        for t in [
            json!({"type": "region", "x": i64::MAX, "y": 0, "w": 10, "h": 10}),
            json!({"type": "region", "x": 0, "y": 0, "w": 0, "h": 10}),
            json!({"type": "region", "x": 0, "y": 0, "w": 100_000, "h": 10}),
            json!({"type": "region", "x": -5_000_000, "y": 0, "w": 10, "h": 10}),
            json!({"type": "region", "x": "1", "y": 0, "w": 10, "h": 10}),
        ] {
            assert!(region_rect(&t, &d).is_err(), "{t}");
        }
        let r = region_rect(
            &json!({"type": "region", "x": -1920, "y": 0, "w": 800, "h": 600}),
            &d,
        )
        .expect("ok");
        assert_eq!((r.left, r.right), (-1920, -1120));
    }

    #[test]
    fn answers_are_cut_to_the_ipc_budget() {
        let big = "A".repeat(2 * 1024 * 1024);
        let imgs: Vec<Value> = (0..6)
            .map(|_| json!({"data": big, "mime": "image/webp"}))
            .collect();
        let v = fit_budget(answer(
            "6 capture(s)".into(),
            json!({"items": []}),
            imgs,
            vec![],
        ));
        assert!(serde_json::to_vec(&v).expect("json").len() <= ANSWER_BUDGET);
        assert_eq!(v["structured"]["images_omitted"], json!(3));
        assert!(v["text"].as_str().is_some_and(|t| t.contains("left out")));
    }
}

#[cfg(test)]
mod tests {
    use super::annotate::agent_shape;
    use super::bundles::valid_bundle_id;

    #[test]
    fn bundle_ids_take_watch_ids_but_never_paths() {
        assert!(valid_bundle_id("01JXYZ0123ABCDEF"));
        assert!(valid_bundle_id("watch-windowsterminal-exe"));
        assert!(valid_bundle_id("watch-my-app-dev"));
        for bad in [
            "",
            "watch-",
            "watch--a",
            "watch-a-",
            "watch-A",
            "../x",
            "watch-..",
            "a.b",
            "watch-a/b",
            "x-y",
            "-watch-a",
        ] {
            assert!(!valid_bundle_id(bad), "{bad}");
        }
    }
    use super::*;

    #[test]
    fn hwnd_parsing() {
        assert_eq!(parse_hwnd("0x3A0B2").ok(), Some(0x3A0B2));
        assert_eq!(parse_hwnd("1234").ok(), Some(1234));
        assert!(parse_hwnd("zz").is_err());
    }

    #[test]
    fn agent_shapes_map_to_the_editor_model() {
        use pixtray_annotate::Shape;
        let (s, st) = agent_shape(
            &json!({"type": "rect", "rect": {"x": 10, "y": 20, "w": 30, "h": 40}, "color": "#00ff00", "width": 6}),
            1,
        )
        .expect("rect");
        assert!(matches!(s, Shape::Rect { .. }));
        assert_eq!((st.color.g, st.width), (255, 6.0));
        let (s, _) = agent_shape(
            &json!({"type": "step", "at": {"x": 5, "y": 5}, "comment": "ici"}),
            3,
        )
        .expect("step");
        assert!(matches!(s, Shape::Step { n: 3, .. }));
        let (s, _) = agent_shape(
            &json!({"type": "blur", "rect": {"x": 0, "y": 0, "w": 9, "h": 9}}),
            1,
        )
        .expect("blur");
        assert!(matches!(s, Shape::Blur { .. }));
        let (s, _) = agent_shape(
            &json!({"type": "text", "at": {"x": 1, "y": 1}, "text": "Bug", "bubble": "#ffffff"}),
            1,
        )
        .expect("text");
        assert!(matches!(
            s,
            Shape::Text {
                bubble: Some(_),
                ..
            }
        ));
        assert!(agent_shape(&json!({"type": "click", "at": {"x": 1, "y": 1}}), 1).is_err());
        assert!(agent_shape(&json!({"type": "rect"}), 1).is_err());
        assert!(agent_shape(&json!({"type": "rect", "rect": {"x": 0, "y": 0, "w": 1, "h": 1}, "color": "rouge"}), 1).is_err());
        // Issue #10: empty shapes are refused, not drawn as empty layers.
        assert!(
            agent_shape(
                &json!({"type": "text", "at": {"x": 1, "y": 1}, "text": "  "}),
                1
            )
            .is_err()
        );
        assert!(agent_shape(&json!({"type": "stroke", "points": []}), 1).is_err());
        assert!(
            agent_shape(
                &json!({"type": "highlighter", "points": [{"x": 1, "y": 1}]}),
                1
            )
            .is_err()
        );
        assert!(
            agent_shape(
                &json!({"type": "stroke", "points": [{"x": 1, "y": 1}, {"x": 5, "y": 5}]}),
                1
            )
            .is_ok()
        );
    }

    #[test]
    fn agent_copy_downscales_and_stays_small() {
        let img = Image::filled(3000, 2000, pixtray_annotate::Color::WHITE);
        let ((w, h), f, b64, mime) = agent_copy(&img, 1568, "webp", 80, Some(50)).expect("copy");
        assert_eq!((w, h), (1568, 1045));
        assert!((f - 1568.0 / 3000.0).abs() < 1e-9);
        assert_eq!(mime, "image/webp");
        assert!(b64.len() < 1024 * 1024, "{} bytes", b64.len());
    }

    fn hub(enabled: bool) -> (tempfile::TempDir, Agents) {
        let dir = tempfile::tempdir().expect("tmp");
        let (h, _) = ConfigHandle::open(dir.path().join("config.toml")).expect("cfg");
        let mut c = h.get();
        c.mcp.enabled = enabled;
        c.security.confirm.new_client = false;
        h.save(&c).expect("save");
        let a = Agents::new(Arc::new(h), dir.path());
        (dir, a)
    }

    /// Tool names the dispatcher routes, read from its source.
    fn routed_tools() -> Vec<String> {
        let src = include_str!("agent.rs");
        let start = src.find("fn dispatch(").expect("dispatch");
        let end = start + src[start..].find("other => Err").expect("fallback arm");
        src[start..end]
            .lines()
            .filter_map(|l| {
                let l = l.trim_start();
                let rest = l.strip_prefix('"')?;
                let (name, tail) = rest.split_once('"')?;
                tail.trim_start()
                    .starts_with("=>")
                    .then(|| name.to_string())
            })
            .collect()
    }

    /// #18: every tool the MCP server lists goes through the one
    /// dispatcher, behind the kill switch and the audit log; nothing is
    /// routed that the catalogue does not describe (`_` = resource ops).
    #[test]
    fn every_catalogued_tool_is_routed_gated_and_audited() {
        let catalogue: Vec<&str> = pixtray_mcp::tools::all().iter().map(|t| t.name).collect();
        let routed = routed_tools();
        assert!(routed.len() > 20, "{routed:?}");
        for t in &catalogue {
            assert!(
                routed.iter().any(|r| r == t),
                "{t} is listed but not routed"
            );
        }
        for r in &routed {
            assert!(
                r.starts_with('_') || catalogue.contains(&r.as_str()),
                "{r} is routed but not in the catalogue"
            );
        }
        let (dir, a) = hub(false);
        for t in &catalogue {
            let e = a
                .call(&json!({"client": "test", "tool": t, "args": {}}))
                .expect_err("agents are off");
            assert_eq!(e.code, "MCP_DISABLED", "{t}");
        }
        let log = AuditLog::new(&dir.path().join("audit")).recent(catalogue.len() + 10);
        assert_eq!(log.len(), catalogue.len());
        assert!(log.iter().all(|e| e.result == "MCP_DISABLED"));
    }

    #[test]
    fn disabled_means_mcp_disabled_and_is_audited() {
        let (dir, a) = hub(false);
        let e = a
            .call(&json!({"client": "test", "tool": "list_displays", "args": {}}))
            .expect_err("off");
        assert_eq!(e.code, "MCP_DISABLED");
        let log = AuditLog::new(&dir.path().join("audit")).recent(5);
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].result, "MCP_DISABLED");
        // Kill switch flip takes effect on the very next call.
        a.set_enabled(true).expect("on");
        assert!(a.enabled());
        a.set_enabled(false).expect("off");
        assert!(!a.enabled());
    }

    #[test]
    fn bundle_tools_roundtrip_and_reject_traversal() {
        let (_dir, a) = hub(true);
        let created = a
            .call(&json!({"client": "t", "tool": "bundle_create", "args": {"title": "demo"}}))
            .expect("create");
        let id = created["structured"]["bundle_id"]
            .as_str()
            .expect("id")
            .to_string();
        let listed = a
            .call(&json!({"client": "t", "tool": "bundle_list", "args": {}}))
            .expect("list");
        assert_eq!(listed["structured"]["bundles"][0]["bundle_id"], json!(id));
        assert_eq!(
            listed["structured"]["bundles"][0]["source"],
            json!("agent:t")
        );
        let got = a
            .call(&json!({"client": "t", "tool": "bundle_get", "args": {"bundle_id": id}}))
            .expect("get");
        assert_eq!(got["structured"]["manifest"]["name"], json!("demo"));
        let sealed = a
            .call(&json!({"client": "t", "tool": "bundle_finalize", "args": {"bundle_id": id}}))
            .expect("seal");
        assert!(sealed["structured"]["path"].as_str().is_some());
        for bad in ["../x", "..", "C:\\x", "a/b"] {
            let e = a
                .call(&json!({"client": "t", "tool": "bundle_get", "args": {"bundle_id": bad}}))
                .expect_err("traversal");
            assert_eq!(e.code, "INVALID_ARGUMENT", "{bad}");
        }
        let anns = a
            .call(&json!({"client": "t", "tool": "get_annotations", "args": {"bundle_id": id}}))
            .expect("anns");
        assert_eq!(anns["structured"]["annotations"], json!([]));
    }

    #[test]
    fn rate_limit_kicks_in() {
        let (_dir, a) = hub(true);
        let mut c = a.cfg.get();
        c.security.captures_per_minute = 2;
        a.cfg.save(&c).expect("save");
        let cfg = a.cfg.get();
        assert!(a.rate_check("x", &cfg).is_ok());
        assert!(a.rate_check("x", &cfg).is_ok());
        assert_eq!(
            a.rate_check("x", &cfg).map_err(|e| e.code),
            Err("RATE_LIMITED")
        );
    }

    /// `bypass_all` skips every prompt, writes no "always" grant and
    /// beats a refusal that stuck; the audit names what it skipped (S4).
    #[test]
    fn bypass_all_auto_approves_and_the_audit_says_so() {
        let (dir, a) = hub(true);
        let mut c = a.cfg.get();
        c.security.confirm.new_client = true;
        c.security.confirm.bypass_all = true;
        a.cfg.save(&c).expect("save");
        // A refusal sticks the key for a minute; bypass is evaluated
        // first and must not be blocked by it.
        a.session_denied
            .lock()
            .expect("denied")
            .push(("t:connect".to_string(), Instant::now()));
        let v = a
            .call(&json!({"client": "t", "tool": "bundle_list", "args": {}}))
            .expect("bypassed call");
        assert_eq!(v["structured"]["bundles"], json!([]));
        // Nobody answered "always": no permanent grant was written.
        assert!(a.cfg.get().security.confirm.always.is_empty());
        let log = AuditLog::new(&dir.path().join("audit")).recent(5);
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].result, "ok");
        assert_eq!(log[0].bypassed_consents, ["t:connect".to_string()]);
    }

    /// Deny lists are policy, not prompts: bypass never lifts them.
    #[test]
    fn bypass_all_never_lifts_a_deny() {
        let (dir, a) = hub(true);
        let mut c = a.cfg.get();
        c.security.confirm.new_client = true;
        c.security.confirm.bypass_all = true;
        c.security.deny_processes = vec!["secret-app.exe".into()];
        a.cfg.save(&c).expect("save");
        let id = a
            .store()
            .expect("store")
            .insert_capture(&pixtray_store::NewCapture {
                kind: pixtray_store::CaptureKind::Image,
                path: dir.path().join("captures").join("x.png"),
                window_process: Some("secret-app.exe".into()),
                ..Default::default()
            })
            .expect("insert");
        let e = a
            .call(&json!({"client": "t", "tool": "get_capture", "args": {"capture_id": id}}))
            .expect_err("denied");
        assert_eq!(e.code, "DENIED_BY_POLICY");
        // The connect prompt was bypassed, then the deny list won.
        let log = AuditLog::new(&dir.path().join("audit")).recent(5);
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].result, "DENIED_BY_POLICY");
        assert_eq!(log[0].bypassed_consents, ["t:connect".to_string()]);
    }
}

/// Linux MCP: X11 capture, and Windows-only tools that must not pretend
/// to work. Redaction checks that cannot run share nothing.
#[cfg(all(test, not(target_os = "windows")))]
mod linux_mcp {
    use super::*;

    fn hub(ocr: bool, password_fields: bool) -> (tempfile::TempDir, Agents) {
        let dir = tempfile::tempdir().expect("tmp");
        let (h, _) = ConfigHandle::open(dir.path().join("config.toml")).expect("cfg");
        let mut c = h.get();
        c.mcp.enabled = true;
        c.security.confirm.new_client = false;
        c.security.confirm.full_screen = false;
        c.security.confirm.focus = false;
        c.security.redact.ocr = ocr;
        c.security.redact.password_fields = password_fields;
        h.save(&c).expect("save");
        let agents = Agents::new(Arc::new(h), dir.path());
        (dir, agents)
    }

    fn tool(a: &Agents, name: &str, args: Value) -> Result<Value, ToolError> {
        a.call(&json!({"client": "linux-test", "tool": name, "args": args}))
    }

    #[test]
    fn windows_only_tools_say_so() {
        let (_dir, a) = hub(false, false);
        for name in [
            "get_ui_elements",
            "focus_window",
            "restore_focus",
            "ocr",
            "start_recording",
            "stop_recording",
        ] {
            let err = tool(&a, name, json!({})).expect_err(name);
            assert_eq!(
                err.code, "UNSUPPORTED_ON_PLATFORM",
                "{name}: {}",
                err.message
            );
        }
        let err = tool(
            &a,
            "capture",
            json!({"target": {"type": "element", "window_id": "0x1"}}),
        )
        .expect_err("element");
        assert_eq!(err.code, "UNSUPPORTED_ON_PLATFORM");
    }

    /// A small region on the first display. Xvfb is not always at (0, 0).
    fn region_on_first_display(a: &Agents) -> Value {
        let listed = tool(a, "list_displays", json!({})).expect("displays");
        let b = &listed["structured"]["displays"][0]["bounds"];
        let x = b["x"].as_i64().unwrap_or(0);
        let y = b["y"].as_i64().unwrap_or(0);
        let w = b["w"].as_i64().unwrap_or(64).clamp(1, 64);
        let h = b["h"].as_i64().unwrap_or(48).clamp(1, 48);
        json!({"type": "region", "x": x, "y": y, "w": w, "h": h})
    }

    #[test]
    fn redaction_that_cannot_run_shares_nothing() {
        if std::env::var_os("DISPLAY").is_none() {
            return;
        }
        let (_dir, ocr_on) = hub(true, false);
        let region = region_on_first_display(&ocr_on);
        let err = tool(
            &ocr_on,
            "capture",
            json!({"target": region, "include_image": false}),
        )
        .expect_err("ocr");
        // No EWMH window list (bare Xvfb): the screen is not shared at all.
        // A real session reaches the OCR check and fails closed there.
        assert!(
            err.code == "REDACTION_FAILED" || err.code == "CAPTURE_FAILED",
            "{}",
            err.message
        );
        if err.code == "REDACTION_FAILED" {
            assert!(err.message.contains("ocr"), "{}", err.message);
        }

        let (_dir, pw_on) = hub(false, true);
        let region = region_on_first_display(&pw_on);
        let err = tool(
            &pw_on,
            "capture",
            json!({"target": region, "include_image": false}),
        )
        .expect_err("password");
        assert!(
            err.code == "REDACTION_FAILED" || err.code == "CAPTURE_FAILED",
            "{}",
            err.message
        );
        if err.code == "REDACTION_FAILED" {
            assert!(err.message.contains("password"), "{}", err.message);
        }
    }

    /// An X11 test window (`xmessage`, x11-utils), closed on drop.
    struct XWin(std::process::Child);

    impl XWin {
        fn open(title: &str, geometry: &str) -> Option<Self> {
            std::process::Command::new("xmessage")
                .args(["-geometry", geometry, "-title", title, title])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .ok()
                .map(Self)
        }
    }

    impl Drop for XWin {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn wait_for_window(title: &str) -> bool {
        (0..50).any(|_| {
            let seen = crate::capture::default_backend()
                .windows()
                .is_ok_and(|w| w.iter().any(|w| w.title == title));
            if !seen {
                std::thread::sleep(Duration::from_millis(100));
            }
            seen
        })
    }

    /// Issue #43: a blocked window stacked above another one is blacked
    /// out of a region capture (the z-order was read upside down on X11).
    #[test]
    fn a_blocked_window_on_top_is_masked() {
        if std::env::var_os("DISPLAY").is_none() {
            return;
        }
        let dir = tempfile::tempdir().expect("tmp");
        let (h, _) = ConfigHandle::open(dir.path().join("config.toml")).expect("cfg");
        let mut c = h.get();
        c.mcp.enabled = true;
        c.security.confirm.new_client = false;
        c.security.confirm.full_screen = false;
        c.security.redact.ocr = false;
        c.security.redact.password_fields = false;
        c.security.deny_titles = vec!["pixtray-z-secret".into()];
        h.save(&c).expect("save");
        let a = Agents::new(Arc::new(h), dir.path());

        let Some(_below) = XWin::open("pixtray-z-visible", "240x160+200+200") else {
            return; // no xmessage on this machine
        };
        if !wait_for_window("pixtray-z-visible") {
            return; // no EWMH window manager: covered by the fail-closed test
        }
        let _above = XWin::open("pixtray-z-secret", "240x160+200+200").expect("xmessage");
        assert!(
            wait_for_window("pixtray-z-secret"),
            "secret window never mapped"
        );
        std::thread::sleep(Duration::from_millis(300));

        let wins = crate::capture::default_backend()
            .windows()
            .expect("windows");
        let z = |t: &str| wins.iter().find(|w| w.title == t).map(|w| w.z_order);
        assert!(
            z("pixtray-z-secret") < z("pixtray-z-visible"),
            "the newer window must be in front (0 = topmost): {:?} {:?}",
            z("pixtray-z-secret"),
            z("pixtray-z-visible")
        );

        let shot = tool(
            &a,
            "capture",
            json!({
                "target": {"type": "region", "x": 150, "y": 150, "w": 400, "h": 300},
                "format": "png",
                "include_image": false
            }),
        )
        .expect("region capture");
        let red = shot["structured"]["redactions"]
            .as_array()
            .expect("redactions");
        assert!(
            !red.is_empty(),
            "the blocked window on top was not masked: {shot}"
        );
    }

    #[test]
    fn lists_displays_and_returns_a_png() {
        if std::env::var_os("DISPLAY").is_none() {
            return;
        }
        let (_dir, a) = hub(false, false);
        let listed = tool(&a, "list_displays", json!({})).expect("displays");
        let displays = listed["structured"]["displays"]
            .as_array()
            .expect("displays array");
        assert!(!displays.is_empty());
        let id = displays[0]["id"].as_str().expect("id").to_string();
        // Without _NET_CLIENT_LIST_STACKING the window list cannot be
        // trusted, so a screen capture must share nothing.
        let windows = match tool(&a, "list_windows", json!({})) {
            Ok(v) => v,
            Err(err) => {
                let shot = tool(
                    &a,
                    "capture",
                    json!({
                        "target": {"type": "screen", "display_id": id},
                        "format": "png",
                        "include_image": false
                    }),
                )
                .expect_err("fail closed");
                assert_eq!(
                    shot.code, "CAPTURE_FAILED",
                    "{} / {}",
                    shot.message, err.message
                );
                return;
            }
        };
        let shot = tool(
            &a,
            "capture",
            json!({
                "target": {"type": "screen", "display_id": id},
                "format": "png",
                "include_image": false,
                "max_size": 64
            }),
        )
        .expect("screen");
        let path = shot["structured"]["path"].as_str().expect("path");
        let bytes = std::fs::read(path).expect("read png");
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");

        let region = region_on_first_display(&a);
        let region_shot = tool(
            &a,
            "capture",
            json!({
                "target": region,
                "format": "png",
                "include_image": false
            }),
        )
        .expect("region");
        let region_path = region_shot["structured"]["path"]
            .as_str()
            .expect("region path");
        let region_bytes = std::fs::read(region_path).expect("region png");
        assert_eq!(&region_bytes[..4], b"\x89PNG");

        if let Some(id) = windows["structured"]["windows"]
            .as_array()
            .and_then(|w| w.first())
            .and_then(|w| w.get("window_id"))
            .and_then(Value::as_str)
        {
            let win = tool(
                &a,
                "capture",
                json!({
                    "target": {"type": "window", "window_id": id},
                    "format": "png",
                    "include_image": false
                }),
            );
            if let Ok(win) = win {
                let p = win["structured"]["path"].as_str().expect("window path");
                let b = std::fs::read(p).expect("window png");
                assert_eq!(&b[..4], b"\x89PNG");
            }
        }
    }
}
