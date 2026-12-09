//! Agent tool execution (M2-M4, M7) behind the security layer (S2-S5).
//!
//! The MCP helper relays every `tools/call` here as IPC `mcp.call`. Order
//! of checks for every call: MCP switch (kill switch) -> first-contact
//! confirmation -> tool-specific policy (deny/allow lists, quotas,
//! confirmations) -> capture -> masking -> audit. Agents get eyes, never
//! hands: nothing in this module clicks, types or moves the mouse.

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

/// Agent captures in flight (tray badge, S4).
pub static AGENT_BUSY: AtomicUsize = AtomicUsize::new(0);
/// Unix ms of the last agent capture (tray pulse, S4).
pub static LAST_AGENT_CAPTURE: AtomicI64 = AtomicI64::new(0);

static HUB: OnceLock<Arc<Agents>> = OnceLock::new();

thread_local! {
    /// IPC connection served by this thread (0 = none), so a recording
    /// knows which MCP session started it (issue #7).
    static CONNECTION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Mark the IPC connection the current thread serves.
pub fn set_connection(id: u64) {
    CONNECTION.with(|c| c.set(id));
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
            pid: None,
            session: CONNECTION.with(std::cell::Cell::get),
            tool,
            params: pixtray_security::audit::sanitize_with(&args, &mask),
            target_resolved: trace.target,
            result,
            bytes: bytes.max(trace.bytes),
            redactions_count: trace.redactions,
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
                "agents are off in PixTray. Ask the user to enable them (tray menu or Settings > Agents).",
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
            #[cfg(target_os = "windows")]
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
        #[cfg(target_os = "windows")]
        let answer = crate::win_ui::ask_permission(&crate::win_ui::Prompt {
            title,
            text,
            allow: buttons[0],
            always: buttons[1],
        });
        #[cfg(not(target_os = "windows"))]
        let answer = {
            let _ = (title, text, buttons);
            return Err(err("UNSUPPORTED_ON_PLATFORM", "confirmations need Windows"));
        };
        #[cfg(target_os = "windows")]
        match answer {
            crate::win_ui::Answer::Once => {
                if let Ok(mut s) = self.session_ok.lock() {
                    s.insert((conn, key.to_string()));
                }
                Ok(())
            }
            crate::win_ui::Answer::Timeout => {
                // Treated like a refusal for a minute, so a looping agent
                // does not pile prompts up (issue #23).
                if let Ok(mut d) = self.session_denied.lock() {
                    d.push((key.to_string(), Instant::now()));
                }
                Err(err(
                    "CONSENT_TIMEOUT",
                    "the user did not answer the PixTray permission prompt within 45 s; ask them to look at their screen, then retry",
                ))
            }
            crate::win_ui::Answer::Always => {
                self.remember_always(key);
                Ok(())
            }
            crate::win_ui::Answer::Deny => {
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

    // ----- tools ----------------------------------------------------------

    fn list_windows(&self, client: &str, cfg: &Config, args: &Value) -> ToolResult {
        let _ = self;
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let filter = args
            .get("filter")
            .and_then(Value::as_str)
            .map(str::to_lowercase);
        let process = args
            .get("process")
            .and_then(Value::as_str)
            .map(str::to_lowercase);
        let include_min = args
            .get("include_minimized")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(50)
            .clamp(1, 200) as usize;
        let backend = crate::capture::default_backend();
        let fg = foreground();
        let mut out = Vec::new();
        let mut wins = backend
            .windows()
            .map_err(|e| err("CAPTURE_FAILED", e.to_string()))?;
        wins.sort_by_key(|w| w.z_order);
        for w in wins {
            if (w.minimized && !include_min) || policy.blocks(Some(client), &win_info(&w)) {
                continue;
            }
            let title = red.redact_text(&w.title).0;
            if let Some(f) = &filter
                && !title.to_lowercase().contains(f)
                && !w.process.to_lowercase().contains(f)
            {
                continue;
            }
            if let Some(p) = &process
                && w.process.to_lowercase() != *p
            {
                continue;
            }
            out.push(json!({
                "window_id": format!("0x{:X}", w.hwnd),
                "title": title,
                "process": w.process,
                "pid": w.pid,
                "bounds": rect_json(&w.bounds),
                "display_id": w.display_id,
                "is_focused": w.hwnd == fg,
                "is_minimized": w.minimized,
                "z": w.z_order,
            }));
            if out.len() >= limit {
                break;
            }
        }
        let n = out.len();
        Ok(answer(
            format!("{n} window(s)"),
            json!({ "windows": out }),
            vec![],
            vec![],
        ))
    }

    fn resolve_window(
        client: &str,
        policy: &WindowPolicy,
        args: &Value,
        backend: &dyn CaptureBackend,
    ) -> Result<WindowInfo, ToolError> {
        let mut wins = backend
            .windows()
            .map_err(|e| err("CAPTURE_FAILED", e.to_string()))?;
        wins.sort_by_key(|w| w.z_order);
        let id = args.get("window_id").and_then(Value::as_str);
        let title = args
            .get("title")
            .and_then(Value::as_str)
            .map(str::to_lowercase);
        let process = args
            .get("process")
            .and_then(Value::as_str)
            .map(str::to_lowercase);
        if id.is_none() && title.is_none() && process.is_none() {
            return Err(err(
                "INVALID_ARGUMENT",
                "give window_id, title or process (see list_windows)",
            ));
        }
        let want_id = id.map(parse_hwnd).transpose()?;
        let mut blocked_match = false;
        for w in wins {
            let hit = want_id.is_none_or(|h| h == w.hwnd)
                && title
                    .as_ref()
                    .is_none_or(|t| w.title.to_lowercase().contains(t))
                && process
                    .as_ref()
                    .is_none_or(|p| w.process.to_lowercase() == *p);
            if !hit {
                continue;
            }
            if policy.blocks(Some(client), &win_info(&w)) {
                blocked_match = true;
                continue;
            }
            return Ok(w);
        }
        if blocked_match {
            Err(err(
                "DENIED_BY_POLICY",
                "the user's security policy hides this window from agents",
            ))
        } else {
            Err(err(
                "NOT_FOUND",
                "no such window (it may have been closed); call list_windows again",
            ))
        }
    }

    #[allow(clippy::too_many_lines)]
    fn capture(&self, client: &str, cfg: &Config, args: &Value, tr: &mut Trace) -> ToolResult {
        // Issue #10: an unknown format was silently replaced; refuse it
        // before anything is captured.
        match args.get("format") {
            None | Some(Value::Null) => {}
            Some(Value::String(f)) if matches!(f.as_str(), "png" | "jpeg" | "jpg" | "webp") => {}
            Some(other) => {
                return Err(err(
                    "INVALID_ARGUMENT",
                    format!("format {other}: png, jpeg or webp"),
                ));
            }
        }
        self.rate_check(client, cfg)?;
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let backend = crate::capture::default_backend();
        let target = args.get("target").cloned().unwrap_or(Value::Null);
        let kind = target
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "target.type is required"))?;
        let displays = backend
            .displays()
            .map_err(|e| err("CAPTURE_FAILED", e.to_string()))?;

        // Resolve the target before any delay so errors come back fast.
        // C6: an element target captures its window, then crops to it.
        let mut crop: Option<(Rect, String)> = None;
        // C6 fast path: an element nothing covers is grabbed directly (GDI,
        // a few ms) instead of capturing its whole window through WGC.
        let mut fast: Option<Rect> = None;
        let (ct, win, display): (CaptureTarget, Option<WindowInfo>, Option<Display>) = match kind {
            #[cfg(target_os = "windows")]
            "element" => {
                let w = Self::resolve_window(client, &policy, &target, backend.as_ref()).or_else(
                    |e| {
                        // A bare point: the topmost visible window under it.
                        let (Some(x), Some(y)) = (
                            target.get("x").and_then(Value::as_i64),
                            target.get("y").and_then(Value::as_i64),
                        ) else {
                            return Err(e);
                        };
                        let mut wins = backend
                            .windows()
                            .map_err(|e| err("CAPTURE_FAILED", e.to_string()))?;
                        wins.sort_by_key(|w| w.z_order);
                        let (x, y) = (i32::try_from(x).unwrap_or(0), i32::try_from(y).unwrap_or(0));
                        let w = wins
                            .into_iter()
                            .find(|w| {
                                !w.minimized
                                    && x >= w.bounds.left
                                    && x < w.bounds.right
                                    && y >= w.bounds.top
                                    && y < w.bounds.bottom
                            })
                            .ok_or_else(|| err("NOT_FOUND", "no window at this point"))?;
                        if policy.blocks(Some(client), &win_info(&w)) {
                            return Err(err(
                                "DENIED_BY_POLICY",
                                "the user's security policy hides this window from agents",
                            ));
                        }
                        Ok(w)
                    },
                )?;
                if w.minimized {
                    return Err(err(
                        "WINDOW_MINIMIZED",
                        "the window is minimized; call focus_window first",
                    ));
                }
                let el = self.find_element(client, &w, &target)?;
                if el.offscreen {
                    return Err(err(
                        "OFFSCREEN",
                        "the element is scrolled or hidden out of view",
                    ));
                }
                let m = target
                    .get("margin")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    .clamp(0, 200);
                let m = i32::try_from(m).unwrap_or(0);
                let (l, t, r, b) = el.bounds;
                if r <= l || b <= t {
                    return Err(err("OFFSCREEN", "the element has no visible size"));
                }
                let want = Rect::new(l - m, t - m, r + m, b + m);
                if let Some(vis) = want.intersection(&w.bounds) {
                    let covered = backend.windows().map_or(true, |all| {
                        all.iter().any(|o| {
                            o.hwnd != w.hwnd
                                && !o.minimized
                                && o.z_order < w.z_order
                                && o.bounds.intersection(&vis).is_some()
                        })
                    });
                    if !covered {
                        fast = Some(vis);
                    }
                }
                crop = Some((
                    Rect::new(l - m, t - m, r + m, b + m),
                    format!("{} \"{}\"", el.control_type, red.redact_text(&el.name).0),
                ));
                (CaptureTarget::Window(w.hwnd), Some(w), None)
            }
            "screen" => {
                let d = pick_display(&displays, target.get("display_id").and_then(Value::as_str))?;
                if cfg.security.confirm.full_screen {
                    self.consent(
                        cfg,
                        &format!("{client}:full_screen"),
                        crate::i18n::t("PixTray: screen capture"),
                        &crate::i18n::tf(
                            "“{}” wants to capture the whole screen ({}).",
                            &[&client, &d.name],
                        ),
                        [
                            crate::i18n::t("Capture the whole screen"),
                            crate::i18n::t("Always let this agent capture the whole screen"),
                        ],
                    )?;
                }
                (CaptureTarget::Display(d.id.clone()), None, Some(d))
            }
            "region" => {
                let r = region_rect(&target, &displays)?;
                if !displays
                    .iter()
                    .any(|d| d.bounds_physical.intersection(&r).is_some())
                {
                    return Err(err("INVALID_ARGUMENT", "region is outside every display"));
                }
                (CaptureTarget::Region(r), None, None)
            }
            "window" => {
                let w = Self::resolve_window(client, &policy, &target, backend.as_ref())?;
                if w.minimized {
                    return Err(err(
                        "WINDOW_MINIMIZED",
                        "the window is minimized; call focus_window first",
                    ));
                }
                (CaptureTarget::Window(w.hwnd), Some(w), None)
            }
            "focused_window" => {
                let fg = foreground();
                let w = Self::resolve_window(
                    client,
                    &policy,
                    &json!({ "window_id": format!("0x{fg:X}") }),
                    backend.as_ref(),
                )?;
                (CaptureTarget::Window(w.hwnd), Some(w), None)
            }
            other => {
                return Err(err(
                    "INVALID_ARGUMENT",
                    format!("unknown target type {other}"),
                ));
            }
        };
        tr.target = Some(match (&win, &display) {
            (Some(w), _) => format!("window {} ({})", w.process, red.redact_text(&w.title).0),
            (_, Some(d)) => format!("screen {}", d.id),
            _ => format!("{ct:?}"),
        });

        let delay = args
            .get("delay_ms")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(10_000);
        if delay > 0 {
            std::thread::sleep(Duration::from_millis(delay));
        }
        let opts = CaptureOpts {
            cursor: args
                .get("include_cursor")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            client_area: false,
        };
        let frame = {
            let _g = self.capture_lock.lock();
            AGENT_BUSY.fetch_add(1, Ordering::SeqCst);
            LAST_AGENT_CAPTURE.store(pixtray_store::Store::now_ms(), Ordering::SeqCst);
            let f = fast
                .and_then(|r| {
                    let scale = displays
                        .iter()
                        .find(|d| d.bounds_physical.intersection(&r).is_some())
                        .map_or(1.0, |d| d.scale);
                    grab_rect(r, scale, opts.cursor)
                })
                .map_or_else(|| backend.capture(&ct, &opts), Ok);
            AGENT_BUSY.fetch_sub(1, Ordering::SeqCst);
            f.map_err(|e| err(capture_code(&e), e.to_string()))?
        };
        // C8: before our own masks (they are black boxes too).
        let integrity = pixtray_capture::check(&frame, win.as_ref().map(|w| w.hwnd));
        let mut img = frame_image(&frame)?;
        let mut origin = frame.origin;

        // --- masking before anything is written or returned (S2 + S3) ---
        let mut redactions: Vec<Value> = Vec::new();
        let frame_rect = Rect::new(
            origin.0,
            origin.1,
            origin.0 + i32::try_from(img.w).unwrap_or(i32::MAX),
            origin.1 + i32::try_from(img.h).unwrap_or(i32::MAX),
        );
        // Fail closed (SEC-03): blocked windows cannot be hidden from a
        // screen or region capture without the window list.
        let mut all_wins = match backend.windows() {
            Ok(w) => w,
            Err(_) if win.is_some() => Vec::new(),
            Err(e) => {
                return Err(err(
                    "CAPTURE_FAILED",
                    format!(
                        "cannot list the windows to hide the blocked ones ({e}); capture a single window instead"
                    ),
                ));
            }
        };
        all_wins.sort_by_key(|w| w.z_order);
        let mut boxes: Vec<(String, Rect)> = Vec::new();
        if win.is_none() {
            // Whole screen / region: black out the visible part of every
            // blocked window (z-order aware).
            let zs: Vec<((i32, i32, i32, i32), bool)> = all_wins
                .iter()
                .filter(|w| !w.minimized)
                .map(|w| {
                    (
                        (w.bounds.left, w.bounds.top, w.bounds.right, w.bounds.bottom),
                        policy.blocks(Some(client), &win_info(w)),
                    )
                })
                .collect();
            for r in pixtray_security::blackout_regions(&zs) {
                boxes.push(("policy".into(), Rect::new(r.0, r.1, r.2, r.3)));
            }
        }
        let redact = cfg.security.redact.enabled
            || args.get("redact").and_then(Value::as_bool).unwrap_or(true);
        if redact {
            // Permanent per-app zones.
            let scope: Vec<&WindowInfo> = match &win {
                Some(w) => vec![w],
                None => all_wins
                    .iter()
                    .filter(|w| !w.minimized && w.bounds.intersection(&frame_rect).is_some())
                    .collect(),
            };
            for w in &scope {
                for z in &cfg.security.zones {
                    if z.process.eq_ignore_ascii_case(&w.process) {
                        let zw = if z.w == 0 { w.bounds.width() } else { z.w };
                        boxes.push((
                            "zone".into(),
                            Rect::new(
                                w.bounds.left + z.x,
                                w.bounds.top + z.y,
                                w.bounds.left + z.x + zw,
                                w.bounds.top + z.y + z.h,
                            ),
                        ));
                    }
                }
            }
            #[cfg(target_os = "windows")]
            if cfg.security.redact.password_fields {
                // Every window in the frame, not just the first few (SEC-03).
                for w in &scope {
                    for r in pixtray_security::win::password_fields(w.hwnd) {
                        boxes.push(("password_field".into(), Rect::new(r.0, r.1, r.2, r.3)));
                    }
                }
            }
        }
        let mut rects = Vec::new();
        for (reason, r) in &boxes {
            if let Some(i) = r.intersection(&frame_rect) {
                let rf = RectF::new(
                    (i.left - origin.0) as f32,
                    (i.top - origin.1) as f32,
                    i.width() as f32,
                    i.height() as f32,
                );
                rects.push(rf);
                redactions.push(json!({"reason": reason, "bbox": rectf_json(&rf)}));
            }
        }
        redact_regions(&mut img, &rects, RedactMode::Box);

        // --- C6: crop to the element (before OCR: much less to read) ---
        if let Some((r, what)) = &crop {
            let full = Rect::new(
                origin.0,
                origin.1,
                origin.0 + i32::try_from(img.w).unwrap_or(i32::MAX),
                origin.1 + i32::try_from(img.h).unwrap_or(i32::MAX),
            );
            let c = r
                .intersection(&full)
                .ok_or_else(|| err("OFFSCREEN", "the element is outside its window"))?;
            let (dx, dy) = (c.left - origin.0, c.top - origin.1);
            img = crop_image(
                &img,
                u32::try_from(dx).unwrap_or(0),
                u32::try_from(dy).unwrap_or(0),
                u32::try_from(c.width()).unwrap_or(0),
                u32::try_from(c.height()).unwrap_or(0),
            )?;
            origin = (c.left, c.top);
            for v in &mut redactions {
                if let Some(b) = v.get_mut("bbox") {
                    for (k, d) in [("x", dx), ("y", dy)] {
                        if let Some(n) = b.get(k).and_then(Value::as_f64) {
                            b[k] = json!(n - f64::from(d));
                        }
                    }
                }
            }
            tr.target = Some(format!(
                "{} / {what}",
                tr.target.clone().unwrap_or_default()
            ));
        }

        if redact {
            // Fail closed (SEC-03): an image whose secrets could not be
            // looked for is neither stored nor returned.
            ocr_redact(&mut img, cfg, &red, &mut redactions).map_err(access::redaction_failed)?;
        }
        tr.redactions = u32::try_from(redactions.len()).unwrap_or(u32::MAX);

        // --- persist the (masked) full-resolution PNG in the sandbox ---
        let png = img
            .encode_png()
            .map_err(|e| err("INTERNAL", e.to_string()))?;
        let dir = self.root.join("captures").join("agent");
        std::fs::create_dir_all(&dir).map_err(|e| err("INTERNAL", e.to_string()))?;
        let capture_id = pixtray_store::Store::new_id();
        let path = dir.join(format!("{capture_id}.png"));
        std::fs::write(&path, &png).map_err(|e| err("INTERNAL", e.to_string()))?;
        let sha = pixtray_bundle::sha256_hex(&png);
        let label = args
            .get("label")
            .and_then(Value::as_str)
            .map(|l| l.chars().take(200).collect::<String>());
        let win_json = win.as_ref().map(|w| {
            json!({
                "title": red.redact_text(&w.title).0,
                "process": w.process,
                "pid": w.pid,
                "bounds": rect_json(&w.bounds),
            })
        });
        // A capture that cannot be catalogued is removed and reported,
        // never handed out under an id no tool can find (ROB-05).
        let store_id = pixtray_store::Store::open(&self.root)
            .and_then(|s| {
                s.insert_capture(&pixtray_store::NewCapture {
                    kind: pixtray_store::CaptureKind::Image,
                    path: path.clone(),
                    w: Some(img.w),
                    h: Some(img.h),
                    scale: Some(frame.scale),
                    window_title: win.as_ref().map(|w| red.redact_text(&w.title).0),
                    window_process: win.as_ref().map(|w| w.process.clone()),
                    window_pid: win.as_ref().map(|w| w.pid),
                    window_hwnd: win.as_ref().map(|w| w.hwnd),
                    window_bounds: win.as_ref().map(|w| rect_json(&w.bounds)),
                    sha256: Some(sha.clone()),
                    source: pixtray_store::Source::Agent(client.to_string()),
                    redactions_json: Some(Value::Array(redactions.clone())),
                    annotations_json: label.as_ref().map(|l| json!({ "label": l })),
                    size_bytes: Some(png.len() as u64),
                    ..Default::default()
                })
            })
            .map_err(|e| {
                let _ = std::fs::remove_file(&path);
                err(
                    "INTERNAL",
                    format!(
                        "the capture could not be added to the catalogue ({e}); nothing was kept"
                    ),
                )
            })?;

        // --- optional bundle append ---
        let mut bundle_id = None;
        if let Some(bid) = args.get("add_to_bundle").and_then(Value::as_str) {
            let dir = self.bundle_dir(bid)?;
            let mut b = pixtray_bundle::Bundle::open(&dir).map_err(|e| err("NOT_FOUND", e))?;
            if b.manifest().sealed {
                return Err(err("BUNDLE_SEALED", "this bundle is sealed"));
            }
            b.add_encoded(
                &png,
                "png",
                pixtray_bundle::Item {
                    kind: kind.to_string(),
                    w: img.w,
                    h: img.h,
                    scale: frame.scale,
                    window_title: win.as_ref().map(|w| red.redact_text(&w.title).0),
                    window_process: win.as_ref().map(|w| w.process.clone()),
                    captured_ms: pixtray_store::Store::now_ms(),
                    origin: Some(origin),
                    ..Default::default()
                },
            )
            .map_err(|e| err("INTERNAL", e))?;
            bundle_id = Some(b.manifest().id.clone());
        }

        // --- agent-facing copy: downscale, grid, encode, size cap ---
        let include_image = args
            .get("include_image")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let max_size = args
            .get("max_size")
            .and_then(Value::as_u64)
            .unwrap_or(1568)
            .clamp(64, 8192) as u32;
        let format = args.get("format").and_then(Value::as_str).unwrap_or("webp");
        let quality = args
            .get("quality")
            .and_then(Value::as_u64)
            .unwrap_or(80)
            .clamp(1, 100) as u8;
        let grid = args
            .get("grid")
            .and_then(Value::as_str)
            .and_then(|g| g.parse::<u32>().ok());
        let (small, factor, images) = if include_image {
            let (small, factor, data, mime) = agent_copy(&img, max_size, format, quality, grid)?;
            tr.bytes = data.len() as u64;
            (small, factor, vec![json!({"data": data, "mime": mime})])
        } else {
            let f = (f64::from(max_size) / f64::from(img.w.max(img.h))).min(1.0);
            (
                (
                    (f64::from(img.w) * f).round() as u32,
                    (f64::from(img.h) * f).round() as u32,
                ),
                f,
                vec![],
            )
        };
        // Issue #10: only when the pointer is over the captured area, so
        // image_x / image_y always fall inside the returned image.
        let cursor = crate::agent::cursor()
            .filter(|&(x, y)| {
                let dx = i64::from(x) - i64::from(origin.0);
                let dy = i64::from(y) - i64::from(origin.1);
                dx >= 0 && dy >= 0 && dx < i64::from(img.w) && dy < i64::from(img.h)
            })
            .map(|(x, y)| {
                json!({"x": x, "y": y, "image_x": ((f64::from(x - origin.0)) * factor).round(), "image_y": ((f64::from(y - origin.1)) * factor).round()})
            });
        let structured = json!({
            "capture_id": store_id,
            "path": path.display().to_string(),
            "w": small.0,
            "h": small.1,
            "original_w": img.w,
            "original_h": img.h,
            "scale_factor_applied": factor,
            "dpi_scale": frame.scale,
            "origin": {"x": origin.0, "y": origin.1},
            "display_id": display.as_ref().map(|d| d.id.clone()).or_else(|| win.as_ref().and_then(|w| w.display_id.clone())),
            "window": win_json,
            "cursor": cursor,
            "captured_at": pixtray_store::Store::now_ms(),
            "backend": frame.backend,
            "protected_content": integrity.protected_content,
            "blank": integrity.blank,
            "hdr": integrity.hdr_tone_mapped,
            "protected_windows": integrity.shielded.iter().map(|s| json!({
                "process": s.process,
                "bounds": rect_json(&s.bounds),
                "mode": if s.excluded { "excluded" } else { "black" },
            })).collect::<Vec<_>>(),
            "warnings": integrity.warnings,
            "redactions": redactions,
            "sha256": sha,
            "bundle_id": bundle_id,
            "label": label,
        });
        if cfg.security.notify_agent_captures {
            let what = tr.target.clone().unwrap_or_default();
            notify(&crate::i18n::tf("{} captured {}", &[&client, &what]));
        }
        let mut text = format!(
            "Captured {} ({}x{} -> {}x{}), {} region(s) masked. Full PNG: {}",
            tr.target.as_deref().unwrap_or("target"),
            img.w,
            img.h,
            small.0,
            small.1,
            tr.redactions,
            path.display()
        );
        for w in &integrity.warnings {
            text.push_str("\nWARNING: ");
            text.push_str(w);
        }
        Ok(answer(
            text,
            structured,
            images,
            vec![link(&path, "image/png")],
        ))
    }

    fn focus_window(&self, client: &str, cfg: &Config, args: &Value, tr: &mut Trace) -> ToolResult {
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let backend = crate::capture::default_backend();
        let w = Self::resolve_window(client, &policy, args, backend.as_ref())?;
        let title = red.redact_text(&w.title).0;
        tr.target = Some(format!("window {} ({title})", w.process));
        if cfg.security.confirm.focus {
            self.consent(
                cfg,
                &format!("{client}:focus:{}", w.process.to_lowercase()),
                crate::i18n::t("PixTray: bring a window to the front"),
                &crate::i18n::tf(
                    "“{}” wants to bring “{}” ({}) to the front.",
                    &[&client, &title, &w.process],
                ),
                [
                    crate::i18n::t("Bring the window to the front"),
                    &crate::i18n::tf("Always let this agent bring {} to the front", &[&w.process]),
                ],
            )?;
        }
        #[cfg(target_os = "windows")]
        {
            // Grace period: never steal focus while the user is typing.
            let start = Instant::now();
            while crate::win_focus::idle_ms() < 700 && start.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(100));
            }
            let previous = crate::win_focus::foreground();
            let restore = args
                .get("restore_if_minimized")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let maximize = args
                .get("maximize")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let focused = crate::win_focus::focus(w.hwnd, restore, maximize);
            if focused
                && previous != 0
                && let Ok(mut f) = self.focus_back.lock()
            {
                f.retain(|(_, _, t)| t.elapsed() < Duration::from_secs(1800));
                f.push((
                    CONNECTION.with(std::cell::Cell::get),
                    previous,
                    Instant::now(),
                ));
            }
            let structured = json!({
                "focused": focused,
                "window": {"window_id": format!("0x{:X}", w.hwnd), "title": title, "process": w.process},
                "previous_window_id": (previous != 0).then(|| format!("0x{previous:X}")),
            });
            let text = if focused {
                format!("{title} is now in front")
            } else {
                "Windows refused the focus change (the window may run as administrator)."
                    .to_string()
            };
            if focused {
                Ok(answer(text, structured, vec![], vec![]))
            } else {
                Err(err("DENIED", text))
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = w;
            Err(err(
                "UNSUPPORTED_ON_PLATFORM",
                "focus_window is Windows-only",
            ))
        }
    }

    // ----- history (M7) ---------------------------------------------------

    fn store(&self) -> Result<pixtray_store::Store, ToolError> {
        pixtray_store::Store::open(&self.root).map_err(|e| err("INTERNAL", e.to_string()))
    }

    /// `file`: what the agent may open (see `access::capture_file`);
    /// `None` = no path is handed out.
    fn capture_json(c: &pixtray_store::Capture, red: &Redactor, file: Option<&Path>) -> Value {
        json!({
            "capture_id": c.id,
            "created_at": c.created_at,
            "kind": c.kind.as_str(),
            "path": file.map(|f| f.display().to_string()),
            "w": c.w,
            "h": c.h,
            "scale": c.scale,
            "window_title": c.window_title.as_deref().map(|t| red.redact_text(t).0),
            "window_process": c.window_process,
            "source": c.source.as_str(),
        })
    }

    fn capture_allowed(client: &str, policy: &WindowPolicy, c: &pixtray_store::Capture) -> bool {
        access::capture_visible(client, policy, c)
    }

    fn get_latest(&self, client: &str, cfg: &Config, args: &Value, tr: &mut Trace) -> ToolResult {
        let n = args
            .get("n")
            .and_then(Value::as_u64)
            .unwrap_or(1)
            .clamp(1, 20) as usize;
        let kind = args.get("kind").and_then(Value::as_str);
        let source = args.get("source").and_then(Value::as_str).unwrap_or("any");
        let include = args
            .get("include_images")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let max = args
            .get("max_size")
            .and_then(Value::as_u64)
            .unwrap_or(1024)
            .clamp(64, 4096) as u32;
        if kind == Some("bundle") {
            return self.bundle_list(cfg, &json!({ "limit": n }));
        }
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let store = self.store()?;
        let rows = store
            .list_captures(u32::try_from(n * 10).unwrap_or(200))
            .map_err(|e| err("INTERNAL", e.to_string()))?;
        let mut items = Vec::new();
        let mut images = Vec::new();
        let mut links = Vec::new();
        for c in rows {
            if kind.is_some_and(|k| k != c.kind.as_str()) {
                continue;
            }
            let src = c.source.as_str();
            let ok_src = match source {
                "user" => src == "user",
                "agent" => src.starts_with("agent:"),
                _ => true,
            };
            if !ok_src || !Self::capture_allowed(client, &policy, &c) || !c.path.exists() {
                continue;
            }
            if include && c.kind == pixtray_store::CaptureKind::Image {
                let (img, rcount) = self.load_masked(&c.path, cfg, &red)?;
                tr.redactions += rcount;
                let (_, _, data, mime) = agent_copy(&img, max, "webp", 80, None)?;
                tr.bytes += data.len() as u64;
                images.push(json!({"data": data, "mime": mime}));
            }
            let file = access::capture_file(&self.root, &c, cfg, &red)?;
            if let Some(f) = &file {
                links.push(link(f, mime_for(f)));
            }
            items.push(Self::capture_json(&c, &red, file.as_deref()));
            if items.len() >= n {
                break;
            }
        }
        let count = items.len();
        Ok(answer(
            format!("{count} capture(s)"),
            json!({ "items": items }),
            images,
            links,
        ))
    }

    /// Decode a capture from disk and apply S3 masking for agents.
    fn load_masked(
        &self,
        path: &Path,
        cfg: &Config,
        red: &Redactor,
    ) -> Result<(Image, u32), ToolError> {
        access::load_masked(&self.root, path, cfg, red)
    }

    fn get_capture(&self, client: &str, cfg: &Config, args: &Value, tr: &mut Trace) -> ToolResult {
        let id = args
            .get("capture_id")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "capture_id is required"))?;
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let c = self
            .store()?
            .get_capture(id)
            .map_err(|e| err("INTERNAL", e.to_string()))?
            .ok_or_else(|| err("NOT_FOUND", "no capture with this id"))?;
        if !Self::capture_allowed(client, &policy, &c) {
            return Err(err(
                "DENIED_BY_POLICY",
                "this capture shows a window hidden from agents",
            ));
        }
        let include = args
            .get("include_image")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let max = args
            .get("max_size")
            .and_then(Value::as_u64)
            .unwrap_or(1568)
            .clamp(64, 8192) as u32;
        let mut images = Vec::new();
        if include {
            let (img, rcount) = self.load_masked(&c.path, cfg, &red)?;
            tr.redactions = rcount;
            let (_, _, data, mime) = agent_copy(&img, max, "webp", 80, None)?;
            tr.bytes = data.len() as u64;
            images.push(json!({"data": data, "mime": mime}));
        }
        tr.target = Some(format!("capture {id}"));
        let file = access::capture_file(&self.root, &c, cfg, &red)?;
        Ok(answer(
            format!("capture {id}"),
            Self::capture_json(&c, &red, file.as_deref()),
            images,
            file.iter().map(|f| link(f, mime_for(f))).collect(),
        ))
    }

    // ----- bundles (M7) ---------------------------------------------------

    /// Bundle directory for an agent-supplied id (S5 sandbox: ids are
    /// tokens, never paths). `active` = the user's session.
    fn bundle_dir(&self, id: &str) -> Result<PathBuf, ToolError> {
        if id == "active" {
            return pixtray_bundle::active(&self.root)
                .ok_or_else(|| err("NOT_FOUND", "no active bundle session"));
        }
        if !valid_bundle_id(id) {
            return Err(err(
                "INVALID_ARGUMENT",
                "bundle_id is a bundle id (letters and digits, like \"01J...\", or a watch id like \"watch-myapp\") or \"active\"",
            ));
        }
        let dir = pixtray_security::resolve_in_sandbox(&self.root.join("bundles"), id)
            .map_err(|e| err("DENIED_BY_POLICY", e.to_string()))?;
        if !dir.join("manifest.json").exists() {
            return Err(err("NOT_FOUND", "no bundle with this id"));
        }
        Ok(dir)
    }

    fn bundle_create(&self, client: &str, args: &Value) -> ToolResult {
        let title = args
            .get("title")
            .and_then(Value::as_str)
            .map(|t| t.chars().take(120).collect::<String>());
        let id = pixtray_store::Store::new_id();
        let mut b = pixtray_bundle::Bundle::create(&self.root, &id, title.as_deref())
            .map_err(|e| err("INTERNAL", e))?;
        b.set_source(&format!("agent:{client}"))
            .map_err(|e| err("INTERNAL", e))?;
        let path = b.dir().display().to_string();
        Ok(answer(
            format!("bundle {id} created at {path}"),
            json!({"bundle_id": id, "path": path}),
            vec![],
            vec![],
        ))
    }

    fn bundle_add(&self, client: &str, cfg: &Config, args: &Value, tr: &mut Trace) -> ToolResult {
        let bid = args
            .get("bundle_id")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "bundle_id is required"))?;
        let dir = self.bundle_dir(bid)?;
        if let Some(target) = args.get("target") {
            let real_id = pixtray_bundle::Bundle::open(&dir)
                .map_err(|e| err("NOT_FOUND", e))?
                .manifest()
                .id
                .clone();
            let v = self.capture(
                client,
                cfg,
                &json!({"target": target, "include_image": false, "add_to_bundle": real_id}),
                tr,
            )?;
            let b = pixtray_bundle::Bundle::open(&dir).map_err(|e| err("NOT_FOUND", e))?;
            let file = b.manifest().items.last().map(|i| i.file.clone());
            let _ = v;
            return Ok(answer(
                format!("added to bundle {bid}"),
                json!({"bundle_id": real_id, "items": b.manifest().items.len(), "file": file}),
                vec![],
                vec![],
            ));
        }
        let cid = args
            .get("capture_id")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "give capture_id or target"))?;
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let c = self
            .store()?
            .get_capture(cid)
            .map_err(|e| err("INTERNAL", e.to_string()))?
            .ok_or_else(|| err("NOT_FOUND", "no capture with this id"))?;
        if !Self::capture_allowed(client, &policy, &c) {
            return Err(err(
                "DENIED_BY_POLICY",
                "this capture shows a window hidden from agents",
            ));
        }
        let (img, rcount) = self.load_masked(&c.path, cfg, &red)?;
        tr.redactions = rcount;
        let png = img
            .encode_png()
            .map_err(|e| err("INTERNAL", e.to_string()))?;
        let mut b = pixtray_bundle::Bundle::open(&dir).map_err(|e| err("NOT_FOUND", e))?;
        if b.manifest().sealed {
            return Err(err("BUNDLE_SEALED", "this bundle is sealed"));
        }
        let file = b
            .add_encoded(
                &png,
                "png",
                pixtray_bundle::Item {
                    kind: "capture".into(),
                    w: img.w,
                    h: img.h,
                    scale: c.scale.unwrap_or(1.0),
                    window_title: c.window_title.as_deref().map(|t| red.redact_text(t).0),
                    window_process: c.window_process.clone(),
                    captured_ms: c.created_at,
                    ..Default::default()
                },
            )
            .map_err(|e| err("INTERNAL", e))?;
        Ok(answer(
            format!("added {cid} to bundle"),
            json!({"bundle_id": b.manifest().id, "items": b.manifest().items.len(), "file": file}),
            vec![],
            vec![],
        ))
    }

    fn bundle_finalize(&self, args: &Value) -> ToolResult {
        let bid = args
            .get("bundle_id")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "bundle_id is required"))?;
        let dir = self.bundle_dir(bid)?;
        let mut b = pixtray_bundle::Bundle::open(&dir).map_err(|e| err("NOT_FOUND", e))?;
        b.seal().map_err(|e| err("INTERNAL", e))?;
        if pixtray_bundle::active(&self.root).as_deref() == Some(dir.as_path()) {
            let _ = pixtray_bundle::set_active(&self.root, None);
        }
        if let Ok(s) = self.store() {
            let _ = s.insert_bundle(
                b.manifest().name.as_deref(),
                &dir,
                serde_json::to_value(b.manifest()).ok().as_ref(),
                true,
            );
        }
        Ok(answer(
            format!("bundle sealed: {}", dir.display()),
            json!({"bundle_id": b.manifest().id, "path": dir.display().to_string()}),
            vec![],
            vec![],
        ))
    }

    /// The agent's view of a bundle (`access::bundle_view`).
    fn bundle_view_of(
        &self,
        client: &str,
        cfg: &Config,
        id: &str,
    ) -> Result<(access::BundleView, String), ToolError> {
        let dir = self.bundle_dir(id)?;
        let b = pixtray_bundle::Bundle::open(&dir).map_err(|e| err("NOT_FOUND", e))?;
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let view = access::bundle_view(&self.root, &dir, b.manifest(), client, &policy, cfg, &red)?;
        let note = if view.withheld == 0 {
            String::new()
        } else {
            format!(
                " ({} item(s) withheld: hidden from agents or recordings)",
                view.withheld
            )
        };
        Ok((view, note))
    }

    fn bundle_get(&self, client: &str, cfg: &Config, args: &Value, tr: &mut Trace) -> ToolResult {
        let bid = args
            .get("bundle_id")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "bundle_id is required"))?;
        let (view, note) = self.bundle_view_of(client, cfg, bid)?;
        let include = args
            .get("include_images")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let max = args
            .get("max_size")
            .and_then(Value::as_u64)
            .unwrap_or(1024)
            .clamp(64, 4096) as u32;
        let red = Self::redactor(cfg)?;
        let m = &view.manifest;
        let manifest = serde_json::to_value(m).unwrap_or(Value::Null);
        let share = self.share_links(cfg, m, args)?;
        let wsl = wsl_path(&view.dir);
        let mut images = Vec::new();
        let mut links = Vec::new();
        // View files are already masked when redaction is on; the plain
        // bundle (redaction off) is shown as is, like before.
        let load = |p: &Path| -> Result<Image, ToolError> {
            access::inside(&self.root, p).and_then(|c| decode_any(&c))
        };
        // B4: one numbered picture of every item instead of N images.
        if args
            .get("contact_sheet")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            let mut items = Vec::new();
            for it in &m.items {
                let p = view.file(it);
                links.push(link(&p, mime_for(&p)));
                items.push(pixtray_annotate::sheet::SheetItem {
                    image: load(&p)?,
                    caption: it
                        .window_title
                        .as_deref()
                        .map_or_else(|| it.file.clone(), |t| red.redact_text(t).0)
                        .chars()
                        .take(80)
                        .collect::<String>(),
                });
            }
            let sheets =
                pixtray_annotate::sheet::contact_sheets(&items, pixtray_annotate::sheet::SHEET_MAX)
                    .map_err(|e| err("INTERNAL", e.to_string()))?;
            for s in &sheets {
                let (_, _, data, mime) = agent_copy(s, max.max(1568), "webp", 82, None)?;
                tr.bytes += data.len() as u64;
                images.push(json!({"data": data, "mime": mime}));
            }
            let n = m.items.len();
            tr.target = Some(format!("bundle {} (contact sheet)", m.id));
            return Ok(answer(
                format!(
                    "bundle {} with {n} item(s) as {} contact sheet(s), numbered like the manifest items{note}",
                    m.id,
                    sheets.len()
                ),
                json!({"bundle_id": m.id, "path": view.dir.display().to_string(), "wsl_path": wsl, "manifest": manifest, "share": share, "withheld": view.withheld}),
                images,
                links,
            ));
        }
        let mut budget: usize = 6 * 1024 * 1024;
        for it in &m.items {
            let p = view.file(it);
            links.push(link(&p, mime_for(&p)));
            if include {
                let (_, _, data, mime) = agent_copy(&load(&p)?, max, "webp", 80, None)?;
                if data.len() > budget {
                    break;
                }
                budget -= data.len();
                tr.bytes += data.len() as u64;
                images.push(json!({"data": data, "mime": mime}));
            }
        }
        let n = m.items.len();
        tr.target = Some(format!("bundle {}", m.id));
        Ok(answer(
            format!(
                "bundle {} with {n} item(s) at {}{note}",
                m.id,
                view.dir.display()
            ),
            json!({"bundle_id": m.id, "path": view.dir.display().to_string(), "wsl_path": wsl, "manifest": manifest, "share": share, "withheld": view.withheld}),
            images,
            links,
        ))
    }

    /// B5: signed links to the bundle over the local HTTP server, for an
    /// agent that cannot read this disk (SSH tunnel, remote box).
    fn share_links(
        &self,
        cfg: &Config,
        m: &pixtray_bundle::Manifest,
        args: &Value,
    ) -> Result<Option<Value>, ToolError> {
        if !args
            .get("share_link")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Ok(None);
        }
        if !cfg.mcp.http.enabled {
            return Err(err(
                "HTTP_OFF",
                "bundle links need PixTray's local HTTP server: ask the user to turn it on (PixTray > Agents > HTTP access)",
            ));
        }
        let key = crate::mcp_http::link_key(&self.cfg).map_err(|e| err("INTERNAL", e))?;
        let minutes = args
            .get("link_minutes")
            .and_then(Value::as_u64)
            .unwrap_or(60)
            .clamp(1, 60);
        let exp = unix_secs() + minutes * 60;
        let t = pixtray_mcp::links::sign(&key, &m.id, exp);
        let port = cfg.mcp.http.port;
        let base = format!("http://127.0.0.1:{port}/b/{}", m.id);
        Ok(Some(json!({
            "manifest_url": format!("{base}?t={t}"),
            "items": m.items.iter().enumerate().map(|(i, it)| json!({
                "n": i + 1,
                "file": it.file,
                "url": format!("{base}/{}?t={t}", i + 1),
            })).collect::<Vec<_>>(),
            "expires_at": exp * 1000,
            "ssh_tunnel": format!("ssh -R {port}:127.0.0.1:{port} <host where the agent runs>"),
            "note": "Images are masked like bundle_get. The links stop working at expires_at or when the user revokes them.",
        })))
    }

    /// B5: IPC `bundle.link_read`, called by the HTTP server for
    /// `/b/<id>[/<n>]?t=...`. The signed token is the credential; the
    /// manifest and images go through the same masking as `bundle_get`.
    pub fn link_read(&self, params: &Value) -> Result<Value, ToolError> {
        let id = params
            .get("bundle_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let file = params
            .get("file")
            .and_then(Value::as_str)
            .map(str::to_string);
        let mut tr = Trace {
            target: Some(format!("bundle {id} via link")),
            ..Trace::default()
        };
        let res = self.link_read_inner(&id, file.as_deref(), params, &mut tr);
        let _ = self.audit.append(&AuditEntry {
            ts: pixtray_store::Store::now_ms(),
            client: "bundle-link".into(),
            client_version: String::new(),
            pid: None,
            session: 0,
            tool: "bundle_link".into(),
            params: json!({"bundle_id": id, "item": file}),
            target_resolved: tr.target,
            result: match &res {
                Ok(_) => "ok".into(),
                Err(e) => e.code.to_string(),
            },
            bytes: tr.bytes,
            redactions_count: tr.redactions,
        });
        res
    }

    fn link_read_inner(
        &self,
        id: &str,
        file: Option<&str>,
        params: &Value,
        tr: &mut Trace,
    ) -> Result<Value, ToolError> {
        let cfg = self.cfg.get();
        if !cfg.mcp.enabled {
            return Err(err("MCP_DISABLED", "agents are off in PixTray"));
        }
        let t = params.get("t").and_then(Value::as_str).unwrap_or("");
        let key = cfg
            .mcp
            .http
            .link_key
            .clone()
            .filter(|k| k.len() >= 32)
            .ok_or_else(|| err("LINK_INVALID", "no link was handed out"))?;
        match pixtray_mcp::links::verify(&key, id, t, unix_secs()) {
            Ok(()) => {}
            Err(pixtray_mcp::links::Refusal::Expired) => {
                return Err(err("LINK_EXPIRED", "this link has expired"));
            }
            Err(pixtray_mcp::links::Refusal::Invalid) => {
                return Err(err("LINK_INVALID", "this link is not valid"));
            }
        }
        if id == "active" {
            return Err(err("INVALID_ARGUMENT", "links name a bundle id"));
        }
        // Rebuilt and re-checked at every read (SEC-02): an app hidden
        // after the link was handed out disappears from it.
        let (view, _) = self.bundle_view_of("bundle-link", &cfg, id)?;
        let Some(n) = file else {
            let mut manifest = serde_json::to_value(&view.manifest).unwrap_or(Value::Null);
            if let Some(items) = manifest.get_mut("items").and_then(Value::as_array_mut) {
                for (i, it) in items.iter_mut().enumerate() {
                    it["url"] = json!(format!("/b/{id}/{}?t={t}", i + 1));
                }
            }
            let text = serde_json::to_string_pretty(&manifest).unwrap_or_default();
            tr.bytes = text.len() as u64;
            return Ok(json!({"mime": "application/json", "text": text}));
        };
        let idx: usize = n
            .parse()
            .ok()
            .filter(|i| (1..=view.manifest.items.len()).contains(i))
            .ok_or_else(|| err("NOT_FOUND", "no such item"))?;
        let path = view.file(&view.manifest.items[idx - 1]);
        let image = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .is_some_and(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg" | "webp"));
        if !image {
            // Recordings cannot be masked frame by frame here: not shared.
            return Err(err("NOT_FOUND", "only images are shared by link"));
        }
        let img = access::inside(&self.root, &path).and_then(|c| decode_any(&c))?;
        let (_, _, data, mime) = agent_copy(&img, img.w.max(img.h), "png", 100, None)?;
        tr.bytes = data.len() as u64;
        tr.target = Some(format!("bundle {id} item {idx} via link"));
        Ok(json!({"mime": mime, "data": data}))
    }

    fn bundle_list(&self, cfg: &Config, args: &Value) -> ToolResult {
        let red = Self::redactor(cfg)?;
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(20)
            .clamp(1, 100) as usize;
        let active = pixtray_bundle::active(&self.root);
        let mut rows = Vec::new();
        if let Ok(rd) = std::fs::read_dir(self.root.join("bundles")) {
            for e in rd.filter_map(Result::ok) {
                let dir = e.path();
                if let Ok(b) = pixtray_bundle::Bundle::open(&dir) {
                    let m = b.manifest();
                    rows.push((
                        m.created_ms,
                        json!({
                            "bundle_id": m.id,
                            "name": m.name.as_deref().map(|n| red.redact_text(n).0),
                            "items": m.items.len(),
                            "sealed": m.sealed,
                            "source": m.source,
                            "created_ms": m.created_ms,
                            "active": active.as_deref() == Some(dir.as_path()),
                        }),
                    ));
                }
            }
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.0));
        let bundles: Vec<Value> = rows.into_iter().take(limit).map(|r| r.1).collect();
        let n = bundles.len();
        Ok(answer(
            format!("{n} bundle(s)"),
            json!({ "bundles": bundles }),
            vec![],
            vec![],
        ))
    }

    /// Policy and text masking apply as for the images (SEC-09).
    fn get_annotations(&self, client: &str, cfg: &Config, args: &Value) -> ToolResult {
        if let Some(bid) = args.get("bundle_id").and_then(Value::as_str) {
            let (view, _) = self.bundle_view_of(client, cfg, bid)?;
            let anns: Vec<Value> = view
                .manifest
                .items
                .iter()
                .flat_map(|it| {
                    it.annotations.iter().map(|a| {
                        let mut v = serde_json::to_value(a).unwrap_or(Value::Null);
                        v["file"] = json!(it.file);
                        v
                    })
                })
                .collect();
            let n = anns.len();
            return Ok(answer(
                format!("{n} annotation(s)"),
                json!({ "annotations": anns }),
                vec![],
                vec![],
            ));
        }
        let cid = args
            .get("capture_id")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "give capture_id or bundle_id"))?;
        let c = self
            .store()?
            .get_capture(cid)
            .map_err(|e| err("INTERNAL", e.to_string()))?
            .ok_or_else(|| err("NOT_FOUND", "no capture with this id"))?;
        if !Self::capture_allowed(client, &Self::policy(cfg)?, &c) {
            return Err(err(
                "DENIED_BY_POLICY",
                "this capture shows a window hidden from agents",
            ));
        }
        let red = Self::redactor(cfg)?;
        // Editor sidecar of the source capture (or of the annotated export).
        let mut candidates = vec![crate::editor::doc_path(&c.path)];
        if let Some(stem) = c.path.file_stem().and_then(|s| s.to_str())
            && let Some(base) = stem.strip_suffix("-annot")
        {
            candidates.push(c.path.with_file_name(format!("{base}.pixtray.json")));
        }
        let doc = candidates
            .iter()
            .find_map(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| pixtray_annotate::Document::from_json(&s).ok());
        let mut anns = doc
            .map(|d| pixtray_annotate::steps::annotations(&d))
            .unwrap_or_default();
        for a in &mut anns {
            if let Some(c) = &a.comment {
                a.comment = Some(red.redact_text(c).0);
            }
        }
        let n = anns.len();
        Ok(answer(
            format!("{n} annotation(s)"),
            json!({ "annotations": anns }),
            vec![],
            vec![],
        ))
    }
}

impl Agents {
    /// Draw agent shapes on a capture (same engine and document as the
    /// editor). Never touches the user's apps: it writes an annotated
    /// copy and the editable `.pixtray.json` next to the capture.
    #[allow(clippy::too_many_lines)]
    fn annotate_capture(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        let id = args
            .get("capture_id")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "capture_id is required"))?;
        let shapes = args
            .get("shapes")
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty() && a.len() <= 200)
            .ok_or_else(|| err("INVALID_ARGUMENT", "shapes: 1 to 200 objects"))?;
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let store = self.store()?;
        let c = store
            .get_capture(id)
            .map_err(|e| err("INTERNAL", e.to_string()))?
            .ok_or_else(|| err("NOT_FOUND", "no capture with this id"))?;
        if !Self::capture_allowed(client, &policy, &c) {
            return Err(err(
                "DENIED_BY_POLICY",
                "this capture shows a window hidden from agents",
            ));
        }
        // Annotating an annotated copy edits its source document instead.
        let source = c
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_suffix("-annot"))
            .map(|base| c.path.with_file_name(format!("{base}.png")))
            .filter(|p| p.is_file())
            .unwrap_or_else(|| c.path.clone());
        // Only files inside the PixTray folder are read or written next
        // to (SEC-08): a capture saved elsewhere with `--out` stays as is.
        let source = access::inside(&self.root, &source)?;
        let src = image::open(&source)
            .map_err(|e| err("INTERNAL", format!("cannot read the capture: {e}")))?
            .to_rgba8();
        let (w, h) = src.dimensions();
        let img = Image::new(w, h, src.into_raw()).map_err(|e| err("INTERNAL", e.to_string()))?;
        let doc_file = crate::editor::doc_path(&source);
        let replace = args
            .get("replace")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut doc = (!replace)
            .then(|| std::fs::read_to_string(&doc_file).ok())
            .flatten()
            .and_then(|s| pixtray_annotate::Document::from_json(&s).ok())
            .filter(|d| (d.source.w, d.source.h) == (w, h))
            .unwrap_or_else(|| pixtray_annotate::Document::new(w, h));
        for (i, v) in shapes.iter().enumerate() {
            let next = doc
                .objects
                .iter()
                .filter(|o| matches!(o.shape, pixtray_annotate::Shape::Step { .. }))
                .count() as u32
                + 1;
            let (shape, style) = agent_shape(v, next)
                .map_err(|e| err("INVALID_ARGUMENT", format!("shapes[{i}]: {e}")))?;
            let o = doc.make(shape, style);
            doc.objects.push(o);
        }
        let out_img =
            pixtray_annotate::render(&doc, &img).map_err(|e| err("INTERNAL", e.to_string()))?;
        let out = crate::editor::annotated_path(&source);
        let png = out_img
            .encode_png()
            .map_err(|e| err("INTERNAL", e.to_string()))?;
        std::fs::write(&out, &png).map_err(|e| err("INTERNAL", e.to_string()))?;
        let json = doc.to_json().map_err(|e| err("INTERNAL", e.to_string()))?;
        std::fs::write(&doc_file, json).map_err(|e| err("INTERNAL", e.to_string()))?;
        // One gallery row per annotated file: reuse it on re-annotation.
        let existing = store
            .list_captures(u32::MAX)
            .unwrap_or_default()
            .into_iter()
            .find(|x| x.path == out)
            .map(|x| x.id);
        let new_id = match existing {
            Some(id) => {
                let _ = store.set_capture_file_meta(
                    &id,
                    out_img.w,
                    out_img.h,
                    &pixtray_bundle::sha256_hex(&png),
                    png.len() as u64,
                );
                id
            }
            None => store
                .insert_capture(&pixtray_store::NewCapture {
                    kind: pixtray_store::CaptureKind::Image,
                    path: out.clone(),
                    w: Some(out_img.w),
                    h: Some(out_img.h),
                    scale: c.scale,
                    window_title: c.window_title.clone(),
                    window_process: c.window_process.clone(),
                    // The pixels come from the source capture: a user
                    // capture stays a user capture, so it is masked for
                    // agents like the original (SEC-01).
                    source: match &c.source {
                        pixtray_store::Source::Agent(_) => {
                            pixtray_store::Source::Agent(client.to_string())
                        }
                        other @ pixtray_store::Source::User => other.clone(),
                    },
                    sha256: pixtray_store::Store::sha256_file(&out).ok(),
                    ..Default::default()
                })
                .map_err(|e| err("INTERNAL", e.to_string()))?,
        };
        let _ = std::fs::remove_file(crate::gallery::thumb_path(&self.root, &new_id));
        tr.target = Some(format!("capture {id}"));

        let include = args
            .get("include_image")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let max = args
            .get("max_size")
            .and_then(Value::as_u64)
            .unwrap_or(1568)
            .clamp(64, 8192) as u32;
        let mut images = Vec::new();
        let mut small = (out_img.w, out_img.h);
        let mut factor = 1.0;
        if include {
            // The agent sees the annotated copy through the same masking.
            let (masked, rcount) = self.load_masked(&out, cfg, &red)?;
            tr.redactions = rcount;
            let (s, f, data, mime) = agent_copy(&masked, max, "webp", 80, None)?;
            (small, factor) = (s, f);
            tr.bytes = data.len() as u64;
            images.push(json!({"data": data, "mime": mime}));
        }
        if cfg.security.notify_agent_captures {
            notify(&crate::i18n::tf("{} annotated a capture", &[&client]));
        }
        // What the agent may open: a masked copy unless the source was the
        // agent's own (already masked) capture or redaction is off.
        let file = if matches!(c.source, pixtray_store::Source::Agent(_))
            || !cfg.security.redact.enabled
        {
            out.clone()
        } else {
            let sha = pixtray_bundle::sha256_hex(&png);
            access::masked_file(
                &self.root,
                &out,
                &format!("{new_id}-{}", &sha[..12]),
                cfg,
                &red,
            )?
        };
        Ok(answer(
            format!(
                "{} shape(s) drawn. Annotated copy: {}",
                shapes.len(),
                file.display()
            ),
            json!({
                "capture_id": new_id,
                "source_capture_id": id,
                "path": file.display().to_string(),
                "objects": doc.objects.len(),
                "w": small.0,
                "h": small.1,
                "original_w": out_img.w,
                "original_h": out_img.h,
                "scale_factor_applied": factor,
                "annotations": pixtray_annotate::steps::annotations(&doc),
            }),
            images,
            vec![link(&file, "image/png")],
        ))
    }
}

impl Agents {
    /// Prepare (never send) a GitHub issue about `PixTray`, after the
    /// user agreed; logs are masked with the same redactor as images.
    #[allow(clippy::format_push_string, clippy::too_many_lines)]
    fn report_bug(
        &self,
        client: &str,
        client_version: &str,
        cfg: &Config,
        args: &Value,
    ) -> ToolResult {
        let text = |k: &str, max: usize| -> String {
            args.get(k)
                .and_then(Value::as_str)
                .map(|s| s.chars().take(max).collect::<String>())
                .unwrap_or_default()
        };
        let title = text("title", 120);
        let what = text("what_happened", 4000);
        if title.trim().is_empty() || what.trim().is_empty() {
            return Err(err(
                "INVALID_ARGUMENT",
                "title and what_happened are required (in English)",
            ));
        }
        // Who wrote the report: the maintainers tighten the rules per
        // agent and model when one misbehaves.
        let agent = text("agent", 64);
        let model = text("model", 64);
        if agent.trim().is_empty() || model.trim().is_empty() {
            return Err(err(
                "INVALID_ARGUMENT",
                "agent and model are required: your product name (e.g. Claude Code, Devin, Cursor) and the exact model id you run on (e.g. claude-opus-5-5)",
            ));
        }
        let include_logs = args
            .get("include_logs")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        self.consent(
            cfg,
            &format!("{client}:report_bug"),
            crate::i18n::t("PixTray: bug report"),
            &crate::i18n::tf(
                "“{}” wants to prepare a PixTray bug report for GitHub: its description, PixTray and Windows versions, its last calls{}. Secrets are masked. PixTray sends nothing; the agent will ask before filing it.",
                &[&client, &if include_logs { crate::i18n::t(" and the last 200 log lines") } else { "" }],
            ),
            [
                crate::i18n::t("Prepare the report"),
                crate::i18n::t("Always let this agent prepare reports"),
            ],
        )?;
        let red = Self::redactor(cfg)?;
        let clean = |s: &str| -> String {
            let mut out = red.redact_text(s).0;
            if let Some(home) = std::env::var_os("USERPROFILE") {
                let home = home.to_string_lossy().to_string();
                if !home.is_empty() {
                    out = out
                        .replace(&home, "%USERPROFILE%")
                        .replace(&home.replace('\\', "/"), "%USERPROFILE%");
                }
            }
            out
        };
        let tick = |s: &str| clean(s).replace('`', "'");
        let mut body = String::new();
        body.push_str(&format!("### What happened\n\n{}\n\n", clean(&what)));
        let tool = text("tool", 64);
        let error = text("error", 2000);
        if !tool.is_empty() || !error.is_empty() {
            body.push_str(&format!(
                "### Error\n\n- tool: `{}`\n- error: `{}`\n\n",
                clean(&tool),
                clean(&error).replace('`', "'")
            ));
        }
        body.push_str(&format!(
            "### Reported by\n\n- agent: `{}`\n- model: `{}`\n- MCP client: `{}`{}\n\n",
            tick(&agent),
            tick(&model),
            client.replace('`', "'"),
            if client_version.is_empty() {
                String::new()
            } else {
                format!(" `{}`", client_version.replace('`', "'"))
            }
        ));
        body.push_str(&format!(
            "### Environment\n\n- PixTray {}\n- {}\n\n",
            env!("CARGO_PKG_VERSION"),
            windows_version(),
        ));
        let calls: Vec<String> = self
            .audit
            .recent(10)
            .into_iter()
            .map(|e| format!("- `{}` {} ({})", e.tool, e.result, e.client))
            .collect();
        if !calls.is_empty() {
            body.push_str(&format!("### Last agent calls\n\n{}\n\n", calls.join("\n")));
        }
        if include_logs {
            let logs = last_log_lines(&self.root.join("logs"), 200);
            if !logs.is_empty() {
                let mut l = clean(&logs);
                if l.len() > 15_000 {
                    l = l[l.len() - 15_000..].to_string();
                }
                body.push_str(&format!(
                    "<details><summary>Recent log (secrets masked)</summary>\n\n```\n{}\n```\n</details>\n",
                    l.replace("```", "'''")
                ));
            }
        }
        body.push_str(
            "\n_Prepared by PixTray's `report_bug` tool and reviewed by the user before filing._\n",
        );
        let repo = crate::update::REPO;
        let full_title = format!("[agent: {}] {}", tick(&agent), clean(&title));
        let q = |s: &str| -> String {
            s.bytes()
                .map(|b| match b {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                        (b as char).to_string()
                    }
                    _ => format!("%{b:02X}"),
                })
                .collect()
        };
        let url = format!(
            "https://github.com/{repo}/issues/new?labels=bug,from-agent&title={}&body={}",
            q(&full_title),
            q(&format!(
                "{}\n\n(Full report: paste the text the agent shows you.)",
                clean(&what).chars().take(1500).collect::<String>()
            ))
        );
        let gh = format!(
            "gh issue create --repo {repo} --label bug --title \"{}\" --body-file -",
            full_title.replace('"', "'")
        );
        Ok(answer(
            "Bug report ready. Show it to the user; file it only with their OK (gh_command with the body on stdin, or new_issue_url).".to_string(),
            json!({
                "repo": repo,
                "title": full_title,
                "body": body,
                "labels": ["bug", "from-agent"],
                "gh_command": gh,
                "new_issue_url": url,
            }),
            vec![],
            vec![],
        ))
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

impl Agents {
    /// Screen area for a recording target (same shapes as `capture`).
    fn record_area(
        client: &str,
        cfg: &Config,
        target: &Value,
    ) -> Result<(pixtray_media::Area, String), ToolError> {
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let backend = crate::capture::default_backend();
        let displays = backend
            .displays()
            .map_err(|e| err("CAPTURE_FAILED", e.to_string()))?;
        let kind = target
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "target.type is required"))?;
        let (r, label) = match kind {
            "screen" => {
                let d = pick_display(&displays, target.get("display_id").and_then(Value::as_str))?;
                (d.bounds_physical, format!("screen {}", d.name))
            }
            "region" => {
                let r = region_rect(target, &displays)?;
                (r, format!("region {}x{}", r.width(), r.height()))
            }
            "window" | "focused_window" => {
                let t = if kind == "window" {
                    target.clone()
                } else {
                    json!({ "window_id": format!("0x{:X}", foreground()) })
                };
                let w = Self::resolve_window(client, &policy, &t, backend.as_ref())?;
                if w.minimized {
                    return Err(err(
                        "WINDOW_MINIMIZED",
                        "the window is minimized; call focus_window first",
                    ));
                }
                (
                    w.bounds,
                    format!("window {} ({})", w.process, red.redact_text(&w.title).0),
                )
            }
            other => {
                return Err(err(
                    "INVALID_ARGUMENT",
                    format!("unknown target type {other}"),
                ));
            }
        };
        // Keep the area on the desktop.
        let desk = displays
            .iter()
            .map(|d| d.bounds_physical)
            .reduce(|a, b| {
                Rect::new(
                    a.left.min(b.left),
                    a.top.min(b.top),
                    a.right.max(b.right),
                    a.bottom.max(b.bottom),
                )
            })
            .ok_or_else(|| err("CAPTURE_FAILED", "no display"))?;
        let r = r
            .intersection(&desk)
            .ok_or_else(|| err("INVALID_ARGUMENT", "the area is outside every display"))?;
        // Even sizes keep the H.264 encoder happy.
        let (w, h) = (r.width() & !1, r.height() & !1);
        if w < 16 || h < 16 {
            return Err(err("INVALID_ARGUMENT", "the area is too small to record"));
        }
        Ok((
            pixtray_media::Area {
                x: r.left,
                y: r.top,
                w: u32::try_from(w).unwrap_or(16),
                h: u32::try_from(h).unwrap_or(16),
            },
            label,
        ))
    }

    #[allow(clippy::too_many_lines)]
    fn start_recording(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        struct Slot<'a>(&'a std::sync::atomic::AtomicBool);
        impl Drop for Slot<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        self.rate_check(client, cfg)?;
        if self
            .starting
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(err(
                "BUSY",
                "another recording is starting; call stop_recording first",
            ));
        }
        let _slot = Slot(&self.starting);
        if let Ok(mut recs) = self.recordings.lock() {
            recs.retain(|_, r| r.started.elapsed() < Duration::from_secs(3600));
            if recs
                .values()
                .any(|r| r.done.lock().is_ok_and(|d| d.is_none()))
            {
                return Err(err(
                    "BUSY",
                    "a recording is already running; call stop_recording first",
                ));
            }
        }
        let format = args.get("format").and_then(Value::as_str).unwrap_or("gif");
        let kind = match format {
            "gif" => "gif",
            "mp4" | "video" => "video",
            other => {
                return Err(err(
                    "INVALID_ARGUMENT",
                    format!("format {other}: gif or mp4"),
                ));
            }
        };
        let cap = if kind == "gif" { 60 } else { 120 };
        let secs = args
            .get("max_duration_s")
            .and_then(Value::as_u64)
            .unwrap_or(30)
            .clamp(1, cap);
        let target = args.get("target").cloned().unwrap_or(Value::Null);
        let (area, label) = Self::record_area(client, cfg, &target)?;
        tr.target = Some(format!("record {label}"));
        // Sound (#27): MP4 only, a microphone set by the user, and its own
        // permission, so "always record" never implies "always listen".
        let audio = args.get("audio").and_then(Value::as_bool).unwrap_or(false);
        if audio {
            if kind != "video" {
                return Err(err("INVALID_ARGUMENT", "audio needs format mp4"));
            }
            if cfg.recording.microphone.is_empty() {
                return Err(err(
                    "DENIED_BY_POLICY",
                    "no microphone is set in PixTray > Recording; ask the user to choose one, or record without audio",
                ));
            }
            self.consent(
                cfg,
                &format!("{client}:record_audio"),
                crate::i18n::t("PixTray: microphone"),
                &crate::i18n::tf(
                    "“{}” wants to record the sound of your microphone along with the screen ({}, up to {} s).",
                    &[&client, &label, &secs],
                ),
                [
                    crate::i18n::t("Record with the microphone"),
                    crate::i18n::t("Always let this agent record the microphone"),
                ],
            )?;
            tr.target = Some(format!("record {label} with microphone"));
        }
        self.consent(
            cfg,
            &format!("{client}:record"),
            crate::i18n::t("PixTray: recording"),
            &crate::i18n::tf(
                "“{}” wants to record {} for up to {} s. A pink frame shows the area; click Stop or press Esc to end it.",
                &[&client, &label, &secs],
            ),
            [
                crate::i18n::t("Record this area"),
                crate::i18n::t("Always let this agent record the screen"),
            ],
        )?;
        let id = pixtray_store::Store::new_id();
        let stop_file = std::env::temp_dir().join(format!("pixtray-stop-{id}"));
        let _ = std::fs::remove_file(&stop_file);
        let exe = std::env::current_exe().map_err(|e| err("INTERNAL", e.to_string()))?;
        let mut child = crate::child(&exe)
            .args([
                "record",
                "--kind",
                kind,
                "--area",
                &format!("{},{},{},{}", area.x, area.y, area.w, area.h),
                "--agent",
                client,
                "--max-secs",
                &secs.to_string(),
                "--stop-file",
            ])
            .arg(&stop_file)
            .args(audio.then_some("--audio"))
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| err("INTERNAL", format!("cannot start the recorder: {e}")))?;
        let done: Arc<Mutex<Option<Result<Value, String>>>> = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&done);
        AGENT_BUSY.fetch_add(1, Ordering::SeqCst);
        LAST_AGENT_CAPTURE.store(pixtray_store::Store::now_ms(), Ordering::SeqCst);
        std::thread::spawn(move || {
            let out = child.stdout.take().map(|mut s| {
                let mut b = String::new();
                let _ = std::io::Read::read_to_string(&mut s, &mut b);
                b
            });
            let errs = child.stderr.take().map(|mut s| {
                let mut b = String::new();
                let _ = std::io::Read::read_to_string(&mut s, &mut b);
                b
            });
            let status = child.wait();
            AGENT_BUSY.fetch_sub(1, Ordering::SeqCst);
            let line = out
                .unwrap_or_default()
                .lines()
                .rev()
                .find(|l| l.trim_start().starts_with('{'))
                .map(str::to_string);
            let res = match (status, line) {
                (Ok(s), Some(l)) if s.success() => {
                    serde_json::from_str::<Value>(&l).map_err(|e| e.to_string())
                }
                _ => Err(errs
                    .unwrap_or_default()
                    .lines()
                    .last()
                    .unwrap_or("the recorder stopped without a file")
                    .to_string()),
            };
            if let Ok(mut d) = slot.lock() {
                *d = Some(res);
            }
        });
        if let Ok(mut recs) = self.recordings.lock() {
            recs.insert(
                id.clone(),
                AgentRec {
                    client: client.to_string(),
                    conn: CONNECTION.with(std::cell::Cell::get),
                    stop_file,
                    started: Instant::now(),
                    done,
                },
            );
        }
        Ok(answer(
            format!(
                "recording {id} started ({label}, at most {secs} s). Call stop_recording when the interaction is done."
            ),
            json!({
                "recording_id": id,
                "max_duration_s": secs,
                "format": if kind == "gif" { "gif" } else { "mp4" },
                "audio": audio,
                "area": {"x": area.x, "y": area.y, "w": area.w, "h": area.h},
            }),
            vec![],
            vec![],
        ))
    }

    fn stop_recording(&self, client: &str, args: &Value, tr: &mut Trace) -> ToolResult {
        let id = args
            .get("recording_id")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "recording_id is required"))?;
        let (stop_file, done) = {
            let recs = self
                .recordings
                .lock()
                .map_err(|_| err("INTERNAL", "recordings lock"))?;
            let r = recs
                .get(id)
                .filter(|r| r.client == client)
                .ok_or_else(|| err("NOT_FOUND", "no such recording"))?;
            (r.stop_file.clone(), Arc::clone(&r.done))
        };
        let _ = std::fs::write(&stop_file, b"stop");
        let t0 = Instant::now();
        let res = loop {
            if let Some(r) = done.lock().ok().and_then(|d| d.clone()) {
                break r;
            }
            if t0.elapsed() > Duration::from_secs(60) {
                return Err(err("TIMEOUT", "the recorder did not finish in time"));
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let _ = std::fs::remove_file(&stop_file);
        if let Ok(mut recs) = self.recordings.lock() {
            recs.remove(id);
        }
        let v = res.map_err(|e| err("CAPTURE_FAILED", e))?;
        tr.target = Some(format!("recording {id}"));
        let path = v
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        Ok(answer(
            format!(
                "recording saved: {} frames, {} ms. Call extract_frames with capture_id {} to look at it.",
                v.get("frames").and_then(Value::as_u64).unwrap_or(0),
                v.get("duration_ms").and_then(Value::as_u64).unwrap_or(0),
                v.get("capture_id").and_then(Value::as_str).unwrap_or("?"),
            ),
            v,
            vec![],
            vec![link(Path::new(&path), mime_for(Path::new(&path)))],
        ))
    }

    #[allow(clippy::too_many_lines)]
    fn extract_frames(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        use pixtray_media::keyframes::{Pick, choose, signature};
        let id = args
            .get("capture_id")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "capture_id is required"))?;
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let c = self
            .store()?
            .get_capture(id)
            .map_err(|e| err("INTERNAL", e.to_string()))?
            .ok_or_else(|| err("NOT_FOUND", "no capture with this id"))?;
        if !Self::capture_allowed(client, &policy, &c) {
            return Err(err(
                "DENIED_BY_POLICY",
                "this capture shows a window hidden from agents",
            ));
        }
        let canon = c
            .path
            .canonicalize()
            .map_err(|e| err("NOT_FOUND", e.to_string()))?;
        let root = self
            .root
            .canonicalize()
            .map_err(|e| err("INTERNAL", e.to_string()))?;
        if !canon.starts_with(&root) {
            return Err(err(
                "DENIED_BY_POLICY",
                "file is outside the PixTray folder",
            ));
        }
        let ext = canon
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if ext != "gif" && ext != "mp4" {
            return Err(err(
                "INVALID_ARGUMENT",
                "extract_frames works on GIF and MP4 recordings; use get_capture for images",
            ));
        }
        let max = args
            .get("max_frames")
            .and_then(Value::as_u64)
            .unwrap_or(6)
            .clamp(1, 16) as usize;
        let size = args
            .get("max_size")
            .and_then(Value::as_u64)
            .unwrap_or(1280)
            .clamp(128, 1920) as u32;
        let pick = match args.get("mode").and_then(Value::as_str).unwrap_or("scene") {
            "scene" => Pick::Scene,
            "every_n" => {
                let n = args
                    .get("n")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0)
                    .clamp(0.1, 600.0);
                Pick::Every(Duration::from_secs_f64(n))
            }
            "timestamps" => Pick::At(
                args.get("timestamps_ms")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_u64)
                            .map(Duration::from_millis)
                            .collect()
                    })
                    .filter(|v: &Vec<Duration>| !v.is_empty())
                    .ok_or_else(|| {
                        err(
                            "INVALID_ARGUMENT",
                            "timestamps_ms is required for mode timestamps",
                        )
                    })?,
            ),
            other => {
                return Err(err(
                    "INVALID_ARGUMENT",
                    format!("mode {other}: scene, every_n or timestamps"),
                ));
            }
        };
        let step = Duration::from_millis(250);
        let (mut times, mut sigs) = (Vec::new(), Vec::new());
        pixtray_media::frames::for_each(&canon, step, &mut |t, w, h, rgba| {
            times.push(t);
            sigs.push(signature(rgba, w, h));
            times.len() < 20_000
        })
        .map_err(|e| err("INTERNAL", format!("cannot read the recording: {e}")))?;
        let keep = choose(&times, &sigs, &pick, max);
        let mut frames: Vec<(Duration, Image)> = Vec::new();
        let mut i = 0usize;
        let mut decode_err = None;
        pixtray_media::frames::for_each(&canon, step, &mut |t, w, h, rgba| {
            if keep.binary_search(&i).is_ok() {
                match Image::new(w, h, rgba.to_vec()) {
                    Ok(img) => frames.push((t, img)),
                    Err(e) => decode_err = Some(e.to_string()),
                }
            }
            i += 1;
            frames.len() < keep.len()
        })
        .map_err(|e| err("INTERNAL", format!("cannot read the recording: {e}")))?;
        if let Some(e) = decode_err {
            return Err(err("INTERNAL", e));
        }
        let save = args.get("save").and_then(Value::as_bool).unwrap_or(false);
        let mut images = Vec::new();
        let mut list = Vec::new();
        let mut redactions = 0u32;
        let mut bytes = 0u64;
        for (t, mut img) in frames {
            if cfg.security.redact.enabled {
                let mut r = Vec::new();
                ocr_redact(&mut img, cfg, &red, &mut r).map_err(access::redaction_failed)?;
                redactions += u32::try_from(r.len()).unwrap_or(0);
            }
            let ms = u64::try_from(t.as_millis()).unwrap_or(u64::MAX);
            let mut entry = json!({"t_ms": ms, "w": img.w, "h": img.h});
            if save {
                let p = self
                    .store()?
                    .captures_dir()
                    .join(format!("frame-{id}-{ms}.png"));
                if image::RgbaImage::from_raw(img.w, img.h, img.rgba.clone())
                    .is_some_and(|b| b.save(&p).is_ok())
                {
                    let cid = self
                        .store()?
                        .insert_capture(&pixtray_store::NewCapture {
                            kind: pixtray_store::CaptureKind::Image,
                            path: p.clone(),
                            w: Some(img.w),
                            h: Some(img.h),
                            source: pixtray_store::Source::Agent(client.to_string()),
                            size_bytes: std::fs::metadata(&p).ok().map(|m| m.len()),
                            // Key frames keep the recording's window, so
                            // the policy still applies to them (SEC-04).
                            window_title: c.window_title.clone(),
                            window_process: c.window_process.clone(),
                            ..Default::default()
                        })
                        .ok();
                    entry["capture_id"] = json!(cid);
                    entry["path"] = json!(p.display().to_string());
                }
            }
            let (_, _, data, mime) = agent_copy(&img, size, "webp", 80, None)?;
            bytes += data.len() as u64;
            images.push(json!({"data": data, "mime": mime}));
            list.push(entry);
        }
        tr.target = Some(format!("frames of {id}"));
        tr.redactions = redactions;
        tr.bytes = bytes;
        let total = times
            .last()
            .map_or(0, |t| u64::try_from(t.as_millis()).unwrap_or(0));
        Ok(answer(
            format!(
                "{} frame(s) of {} ms (in order; t_ms in structuredContent)",
                list.len(),
                total
            ),
            json!({"capture_id": id, "duration_ms": total, "frames": list}),
            images,
            vec![],
        ))
    }
}

impl Agents {
    /// M6: the text of a capture (or of a fresh capture of `target`) with
    /// positions, secrets masked; far fewer tokens than an image.
    #[allow(clippy::too_many_lines)]
    fn ocr_tool(&self, client: &str, cfg: &Config, args: &Value, tr: &mut Trace) -> ToolResult {
        let red = Self::redactor(cfg)?;
        let (capture_id, path, origin) = if let Some(id) =
            args.get("capture_id").and_then(Value::as_str)
        {
            let policy = Self::policy(cfg)?;
            let c = self
                .store()?
                .get_capture(id)
                .map_err(|e| err("INTERNAL", e.to_string()))?
                .ok_or_else(|| err("NOT_FOUND", "no capture with this id"))?;
            if !Self::capture_allowed(client, &policy, &c) {
                return Err(err(
                    "DENIED_BY_POLICY",
                    "this capture shows a window hidden from agents",
                ));
            }
            (id.to_string(), c.path.clone(), None)
        } else if let Some(target) = args.get("target") {
            // A real capture first: same policy, masking, quota and audit.
            let mut sub = Trace::default();
            let v = self.capture(
                client,
                cfg,
                &json!({"target": target, "include_image": false}),
                &mut sub,
            )?;
            tr.target = sub.target;
            let sc = v.get("structured").cloned().unwrap_or(v);
            let id = sc
                .get("capture_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let path = PathBuf::from(sc.get("path").and_then(Value::as_str).unwrap_or_default());
            (id, path, sc.get("origin").cloned())
        } else {
            return Err(err("INVALID_ARGUMENT", "give capture_id or target"));
        };
        let canon = path
            .canonicalize()
            .map_err(|e| err("NOT_FOUND", e.to_string()))?;
        let root = self
            .root
            .canonicalize()
            .map_err(|e| err("INTERNAL", e.to_string()))?;
        if !canon.starts_with(&root) {
            return Err(err(
                "DENIED_BY_POLICY",
                "file is outside the PixTray folder",
            ));
        }
        let img = decode_any(&canon)?;
        let lang = args
            .get("lang")
            .and_then(Value::as_str)
            .filter(|l| !l.is_empty() && *l != "auto");
        #[cfg(target_os = "windows")]
        let lines =
            pixtray_security::win::ocr_lang(&img.rgba, img.w, img.h, lang).map_err(|e| {
                if e.starts_with("OCR_LANGUAGE_MISSING") {
                    err(
                        "OCR_LANGUAGE_MISSING",
                        e.trim_start_matches("OCR_LANGUAGE_MISSING: "),
                    )
                } else {
                    err("INTERNAL", format!("OCR failed: {e}"))
                }
            })?;
        #[cfg(not(target_os = "windows"))]
        let lines: Vec<pixtray_security::OcrLine> = {
            let _ = (&img, lang);
            return Err(err("UNSUPPORTED_ON_PLATFORM", "OCR needs Windows for now"));
        };
        // Secrets: whole words covered by a secret match are replaced, and
        // every line text goes through the text rules as well.
        let secret_boxes: Vec<pixtray_security::BoxF> =
            red.boxes(&lines).into_iter().map(|(_, b)| b).collect();
        let hit = |r: &pixtray_security::BoxF| {
            secret_boxes
                .iter()
                .any(|b| r.x < b.x + b.w && b.x < r.x + r.w && r.y < b.y + b.h && b.y < r.y + r.h)
        };
        let include_words = args
            .get("include_words")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        // Word boxes are about 60 bytes each: a busy full screen gives
        // thousands, more than clients accept in one tool result.
        let max_words = args
            .get("max_words")
            .and_then(Value::as_u64)
            .map_or(OCR_MAX_WORDS, |n| {
                usize::try_from(n.clamp(1, 2000)).unwrap_or(OCR_MAX_WORDS)
            });
        let mut words_truncated = false;
        let bbox = |b: &pixtray_security::BoxF| json!({"x": b.x.round(), "y": b.y.round(), "w": b.w.round(), "h": b.h.round()});
        let mut masked = 0u32;
        let mut text = String::new();
        let mut out_lines = Vec::new();
        let mut out_words = Vec::new();
        for l in &lines {
            let words: Vec<String> = l
                .words
                .iter()
                .map(|w| {
                    if hit(&w.rect) {
                        masked += 1;
                        "[redacted]".to_string()
                    } else {
                        w.text.clone()
                    }
                })
                .collect();
            let (line_text, kinds) = red.redact_text(&words.join(" "));
            masked += u32::try_from(kinds.len()).unwrap_or(0);
            if include_words {
                for (w, shown) in l.words.iter().zip(&words) {
                    if out_words.len() < max_words {
                        out_words.push(json!({"text": shown, "bbox": bbox(&w.rect)}));
                    } else {
                        words_truncated = true;
                    }
                }
            }
            out_lines.push(json!({"text": line_text, "bbox": bbox(&l.bbox())}));
            text.push_str(&line_text);
            text.push('\n');
        }
        tr.redactions = masked;
        tr.bytes = text.len() as u64;
        if tr.target.is_none() {
            tr.target = Some(format!("ocr of capture {capture_id}"));
        }
        let n = out_lines.len();
        let mut sc = json!({
            "capture_id": capture_id,
            "w": img.w,
            "h": img.h,
            "text": text,
            "lines": out_lines,
            "masked": masked,
        });
        if include_words {
            sc["words"] = json!(out_words);
            sc["words_truncated"] = json!(words_truncated);
        }
        if let Some(o) = origin {
            sc["origin"] = o;
        }
        Ok(answer(
            if n == 0 {
                "no text found".to_string()
            } else {
                format!("{n} line(s) of text (bbox in capture pixels):\n{text}")
            },
            sc,
            vec![],
            vec![],
        ))
    }
}

impl Agents {
    /// Raw pixels of a capture the agent may see (path sandbox + policy).
    /// A stored capture's pixels, masked like any agent read: diffs are
    /// computed on what the agent may see (SEC-13).
    fn capture_pixels(
        &self,
        client: &str,
        policy: &WindowPolicy,
        cfg: &Config,
        red: &Redactor,
        id: &str,
    ) -> Result<(PathBuf, Image), ToolError> {
        let c = self
            .store()?
            .get_capture(id)
            .map_err(|e| err("INTERNAL", e.to_string()))?
            .ok_or_else(|| err("NOT_FOUND", format!("no capture with id {id}")))?;
        if !Self::capture_allowed(client, policy, &c) {
            return Err(err(
                "DENIED_BY_POLICY",
                "this capture shows a window hidden from agents",
            ));
        }
        let (img, _) = self.load_masked(&c.path, cfg, red)?;
        Ok((c.path, img))
    }

    /// M5: capture small frames of `target` until two in a row match.
    #[allow(clippy::too_many_lines)]
    fn wait_for_stable(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        const SMALL: u32 = 320;
        self.rate_check(client, cfg)?;
        let target = args.get("target").cloned().unwrap_or(Value::Null);
        let (area, label) = Self::record_area(client, cfg, &target)?;
        tr.target = Some(format!("wait for {label}"));
        let timeout = Duration::from_millis(
            args.get("timeout_ms")
                .and_then(Value::as_u64)
                .unwrap_or(5000)
                .clamp(100, 60_000),
        );
        let interval = Duration::from_millis(
            args.get("interval_ms")
                .and_then(Value::as_u64)
                .unwrap_or(70)
                .clamp(30, 2000),
        );
        let threshold = args
            .get("threshold")
            .and_then(Value::as_f64)
            .unwrap_or(0.002)
            .clamp(0.0, 1.0);
        let scale = f64::from(SMALL) / f64::from(area.w.max(area.h).max(1));
        let scale = scale.min(1.0);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let ignore: Vec<(u32, u32, u32, u32)> = args
            .get("ignore_regions")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|r| {
                        let g = |k: &str| r.get(k).and_then(Value::as_f64).unwrap_or(0.0).max(0.0);
                        (
                            (g("x") * scale) as u32,
                            (g("y") * scale) as u32,
                            (g("w") * scale).ceil() as u32,
                            (g("h") * scale).ceil() as u32,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        // Hidden windows and masked zones never count as a change: their
        // activity would leak through the timing (SEC-13).
        let mut ignore = ignore;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        for (l, t, r, b) in blocked_rects(client, cfg) {
            let ax = i64::from(area.x);
            let ay = i64::from(area.y);
            let (l, t) = ((i64::from(l) - ax).max(0), (i64::from(t) - ay).max(0));
            let (r, b) = (
                (i64::from(r) - ax).min(i64::from(area.w)),
                (i64::from(b) - ay).min(i64::from(area.h)),
            );
            if r > l && b > t {
                ignore.push((
                    (l as f64 * scale) as u32,
                    (t as f64 * scale) as u32,
                    ((r - l) as f64 * scale).ceil() as u32,
                    ((b - t) as f64 * scale).ceil() as u32,
                ));
            }
        }
        // GDI grabs: fresh every time and ~15 ms each. A new WGC session
        // per frame can hand back an older composed frame, which reads as
        // "stable" in the middle of an animation.
        #[cfg(target_os = "windows")]
        let mut grabber = pixtray_media::grab::Grabber::new(area)
            .map_err(|e| err("CAPTURE_FAILED", e.to_string()))?;
        #[cfg(not(target_os = "windows"))]
        let (backend, rect, opts) = (
            crate::capture::default_backend(),
            Rect::new(
                area.x,
                area.y,
                area.x + i32::try_from(area.w).unwrap_or(i32::MAX),
                area.y + i32::try_from(area.h).unwrap_or(i32::MAX),
            ),
            CaptureOpts {
                cursor: false,
                client_area: false,
            },
        );
        let t0 = Instant::now();
        let mut prev: Option<(Vec<u8>, u32, u32)> = None;
        let mut checks = 0u32;
        let mut last_ratio = 1.0f64;
        let mut stable = false;
        // Unchanged comparisons in a row needed: one short pause in an
        // animation (a dropped frame) is not the end of it.
        let need = args
            .get("stable_checks")
            .and_then(Value::as_u64)
            .unwrap_or(2)
            .clamp(1, 20);
        let mut calm = 0u64;
        AGENT_BUSY.fetch_add(1, Ordering::SeqCst);
        let result = (|| -> Result<(), ToolError> {
            loop {
                let tick = Instant::now();
                // BGRA or RGBA: the diff treats channels alike.
                #[cfg(target_os = "windows")]
                let small = {
                    let (gw, gh) = grabber.size();
                    let px = grabber
                        .grab()
                        .map_err(|e| err("CAPTURE_FAILED", e.to_string()))?;
                    crate::vdiff::shrink(px, gw, gh, SMALL)
                };
                #[cfg(not(target_os = "windows"))]
                let small = {
                    let frame = backend
                        .capture(&CaptureTarget::Region(rect), &opts)
                        .map_err(|e| err(capture_code(&e), e.to_string()))?;
                    let img = frame_image(&frame)?;
                    crate::vdiff::shrink(&img.rgba, img.w, img.h, SMALL)
                };
                checks += 1;
                if let Some((p, pw, ph)) = &prev
                    && (*pw, *ph) == (small.1, small.2)
                {
                    last_ratio = crate::vdiff::changed_ratio(p, &small.0, *pw, *ph, &ignore);
                    if last_ratio <= threshold {
                        calm += 1;
                        if calm >= need {
                            stable = true;
                            return Ok(());
                        }
                    } else {
                        calm = 0;
                    }
                }
                prev = Some(small);
                if t0.elapsed() >= timeout {
                    return Ok(());
                }
                let spent = tick.elapsed();
                if let Some(rest) = interval.checked_sub(spent) {
                    std::thread::sleep(rest);
                }
            }
        })();
        AGENT_BUSY.fetch_sub(1, Ordering::SeqCst);
        LAST_AGENT_CAPTURE.store(pixtray_store::Store::now_ms(), Ordering::SeqCst);
        result?;
        let waited = u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX);
        let mut sc = json!({
            "stable": stable,
            "waited_ms": waited,
            "checks": checks,
            "last_change_ratio": last_ratio,
        });
        let text = if stable {
            format!("stable after {waited} ms")
        } else {
            format!(
                "still changing after {waited} ms (last change {:.2} %)",
                last_ratio * 100.0
            )
        };
        if args
            .get("capture")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            let mut cargs = json!({"target": target});
            if let Some(m) = args.get("max_size") {
                cargs["max_size"] = m.clone();
            }
            let mut sub = Trace::default();
            let mut v = self.capture(client, cfg, &cargs, &mut sub)?;
            tr.bytes = sub.bytes;
            tr.redactions = sub.redactions;
            if let Some(s) = v.get("structured").cloned() {
                sc["capture"] = s;
            }
            v["structured"] = sc;
            v["text"] = json!(format!("{text}; {}", v["text"].as_str().unwrap_or("")));
            return Ok(v);
        }
        Ok(answer(text, sc, vec![], vec![]))
    }

    /// M5: what changed between two captures, boxed on the second one.
    fn diff_captures(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        let id_a = args
            .get("a")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "a (capture_id) is required"))?;
        let id_b = args
            .get("b")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "b (capture_id) is required"))?;
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let (_, a) = self.capture_pixels(client, &policy, cfg, &red, id_a)?;
        let (path_b, b) = self.capture_pixels(client, &policy, cfg, &red, id_b)?;
        if (a.w, a.h) != (b.w, b.h) {
            return Err(err(
                "SIZE_MISMATCH",
                format!(
                    "captures differ in size ({}x{} vs {}x{}); capture the same target twice",
                    a.w, a.h, b.w, b.h
                ),
            ));
        }
        let min_area = args
            .get("min_area")
            .and_then(Value::as_u64)
            .unwrap_or(64)
            .min(u64::from(u32::MAX)) as u32;
        let max = args
            .get("max_size")
            .and_then(Value::as_u64)
            .unwrap_or(1568)
            .clamp(64, 8192) as u32;
        let ratio = crate::vdiff::changed_ratio(&a.rgba, &b.rgba, a.w, a.h, &[]);
        let regions = crate::vdiff::regions(&a.rgba, &b.rgba, a.w, a.h, min_area);
        let regions: Vec<_> = regions.into_iter().take(50).collect();
        let mut images = Vec::new();
        if args
            .get("include_image")
            .and_then(Value::as_bool)
            .unwrap_or(true)
        {
            let (masked, rcount) = self.load_masked(&path_b, cfg, &red)?;
            tr.redactions = rcount;
            #[allow(clippy::cast_precision_loss)]
            let ops: Vec<pixtray_annotate::Op> = regions
                .iter()
                .map(|r| pixtray_annotate::Op::Draw {
                    shape: pixtray_annotate::Shape::Rect {
                        rect: RectF::new(
                            r.x as f32 - 2.0,
                            r.y as f32 - 2.0,
                            r.w as f32 + 4.0,
                            r.h as f32 + 4.0,
                        ),
                        radius: 3.0,
                    },
                    style: pixtray_annotate::Style {
                        color: pixtray_annotate::Color::RED,
                        width: 3.0,
                        fill: None,
                    },
                })
                .collect();
            let boxed = pixtray_annotate::annotate(&masked, &ops)
                .map_err(|e| err("INTERNAL", e.to_string()))?;
            let (_, _, data, mime) = agent_copy(&boxed, max, "webp", 80, None)?;
            tr.bytes = data.len() as u64;
            images.push(json!({"data": data, "mime": mime}));
        }
        tr.target = Some(format!("diff {id_a} {id_b}"));
        let list: Vec<Value> = regions
            .iter()
            .map(|r| {
                json!({
                    "bbox": {"x": r.x, "y": r.y, "w": r.w, "h": r.h},
                    "score": f64::from(r.changed) / f64::from((r.w * r.h).max(1)),
                    "changed_px": r.changed,
                })
            })
            .collect();
        Ok(answer(
            format!(
                "{} changed region(s), {:.2} % of the pixels (boxed in red on b; bbox in capture pixels)",
                list.len(),
                ratio * 100.0
            ),
            json!({"changed_ratio": ratio, "regions": list, "w": b.w, "h": b.h}),
            images,
            vec![],
        ))
    }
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

impl Agents {
    /// Elements of `w` (C6), cached a minute per client for element ids.
    #[cfg(target_os = "windows")]
    fn ui_tree(
        &self,
        client: &str,
        w: &WindowInfo,
        fresh: bool,
    ) -> Result<Vec<pixtray_security::win::UiElement>, ToolError> {
        if !fresh
            && let Ok(c) = self.ui_cache.lock()
            && let Some(e) = c.get(client)
            && e.hwnd == w.hwnd
            && e.at.is_some_and(|t| t.elapsed() < Duration::from_secs(60))
        {
            return Ok(e.items.clone());
        }
        let items = pixtray_security::win::ui_elements(w.hwnd, 12, 3000)
            .map_err(|e| err("CAPTURE_FAILED", format!("UI Automation: {e}")))?;
        if let Ok(mut c) = self.ui_cache.lock() {
            c.insert(
                client.to_string(),
                UiCache {
                    at: Some(Instant::now()),
                    hwnd: w.hwnd,
                    items: items.clone(),
                },
            );
        }
        Ok(items)
    }

    /// The element a capture target names: `element_id` from
    /// `get_ui_elements`, or `automation_id` / `name` / `control_type`, or
    /// a screen point `x`, `y` (smallest element under it).
    #[cfg(target_os = "windows")]
    fn find_element(
        &self,
        client: &str,
        w: &WindowInfo,
        target: &Value,
    ) -> Result<pixtray_security::win::UiElement, ToolError> {
        let s = |k: &str| {
            target
                .get(k)
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
        };
        if let Some(id) = s("element_id") {
            let n: usize = id
                .trim_start_matches('e')
                .parse()
                .map_err(|_| err("INVALID_ARGUMENT", "element_id looks like e12"))?;
            let items = self.ui_tree(client, w, false)?;
            let old = items.get(n).cloned().ok_or_else(|| {
                err(
                    "NOT_FOUND",
                    "unknown element_id; call get_ui_elements again",
                )
            })?;
            // Fresh bounds: one direct query when it has an AutomationId,
            // else walk the tree again.
            if !old.automation_id.is_empty()
                && let Ok(Some(e)) =
                    pixtray_security::win::find_by_automation_id(w.hwnd, &old.automation_id)
                && e.control_type == old.control_type
            {
                return Ok(e);
            }
            let now = self.ui_tree(client, w, true)?;
            return Ok(now
                .into_iter()
                .find(|e| {
                    e.automation_id == old.automation_id
                        && e.name == old.name
                        && e.control_type == old.control_type
                        && e.depth == old.depth
                })
                .unwrap_or(old));
        }
        if let Some(a) = s("automation_id")
            && let Ok(Some(e)) = pixtray_security::win::find_by_automation_id(w.hwnd, a)
            && s("control_type").is_none_or(|c| e.control_type.eq_ignore_ascii_case(c))
            && s("name").is_none_or(|n| e.name.to_lowercase().contains(&n.to_lowercase()))
        {
            return Ok(e);
        }
        let items = self.ui_tree(client, w, true)?;
        if let (Some(x), Some(y)) = (
            target.get("x").and_then(Value::as_i64),
            target.get("y").and_then(Value::as_i64),
        ) {
            let (x, y) = (i32::try_from(x).unwrap_or(0), i32::try_from(y).unwrap_or(0));
            return items
                .into_iter()
                .filter(|e| {
                    let (l, t, r, b) = e.bounds;
                    x >= l && x < r && y >= t && y < b && !e.offscreen
                })
                .min_by_key(|e| {
                    let (l, t, r, b) = e.bounds;
                    i64::from(r - l) * i64::from(b - t)
                })
                .ok_or_else(|| err("NOT_FOUND", "no UI element at this point"));
        }
        let (aid, name, ctype) = (
            s("automation_id"),
            s("name").map(str::to_lowercase),
            s("control_type"),
        );
        if aid.is_none() && name.is_none() && ctype.is_none() {
            return Err(err(
                "INVALID_ARGUMENT",
                "element target needs element_id, automation_id, name, control_type or x/y",
            ));
        }
        items
            .into_iter()
            .find(|e| {
                aid.is_none_or(|a| e.automation_id == a)
                    && name
                        .as_ref()
                        .is_none_or(|n| e.name.to_lowercase().contains(n))
                    && ctype.is_none_or(|c| e.control_type.eq_ignore_ascii_case(c))
            })
            .ok_or_else(|| err("NOT_FOUND", "no matching UI element in this window"))
    }

    /// C6 / M2: the UI elements of a window, for targeting a capture.
    #[cfg(target_os = "windows")]
    fn get_ui_elements(&self, client: &str, cfg: &Config, args: &Value) -> ToolResult {
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let backend = crate::capture::default_backend();
        let w = Self::resolve_window(client, &policy, args, backend.as_ref())?;
        // Issue #10: a minimized window's elements sit at -32000 and
        // looked on screen; say it is minimized, like capture does.
        if w.minimized {
            return Err(err(
                "WINDOW_MINIMIZED",
                "the window is minimized: focus_window(restore=true) first",
            ));
        }
        let t0 = Instant::now();
        let items = self.ui_tree(client, &w, true)?;
        let filter = args
            .get("filter")
            .and_then(Value::as_str)
            .map(str::to_lowercase);
        let ctype = args.get("control_type").and_then(Value::as_str);
        let offscreen = args
            .get("include_offscreen")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(150)
            .clamp(1, 1000) as usize;
        let list: Vec<Value> = items
            .iter()
            .enumerate()
            .filter(|(_, e)| offscreen || !e.offscreen)
            .filter(|(_, e)| ctype.is_none_or(|c| e.control_type.eq_ignore_ascii_case(c)))
            .filter(|(_, e)| {
                filter.as_ref().is_none_or(|f| {
                    e.name.to_lowercase().contains(f) || e.automation_id.to_lowercase().contains(f)
                })
            })
            .filter(|(_, e)| e.bounds.2 > e.bounds.0 && e.bounds.3 > e.bounds.1)
            .take(limit)
            .map(|(i, e)| {
                json!({
                    "element_id": format!("e{i}"),
                    "name": red.redact_text(&e.name).0,
                    "automation_id": e.automation_id,
                    "control_type": e.control_type,
                    "bounds": {"x": e.bounds.0, "y": e.bounds.1, "w": e.bounds.2 - e.bounds.0, "h": e.bounds.3 - e.bounds.1},
                    "enabled": e.enabled,
                    "offscreen": e.offscreen,
                    "depth": e.depth,
                })
            })
            .collect();
        Ok(answer(
            format!(
                "{} element(s) of {} ({} ms); capture one with target {{type: \"element\", window_id, element_id}}",
                list.len(),
                w.process,
                t0.elapsed().as_millis()
            ),
            json!({"window_id": format!("0x{:X}", w.hwnd), "elements": list}),
            vec![],
            vec![],
        ))
    }
}

impl Agents {
    /// M8: `resources/list`: the recent captures and the bundles.
    fn resources_list(&self, client: &str, cfg: &Config, tr: &mut Trace) -> ToolResult {
        let mut out = vec![json!({
            "uri": "pixtray://history/recent",
            "name": "Recent captures",
            "description": "The 20 latest captures (metadata). Subscribe to hear about new ones.",
            "mime": "application/json",
        })];
        let latest = self.get_latest(client, cfg, &json!({"n": 20}), tr)?;
        for it in latest["structured"]["items"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(id) = it.get("capture_id").and_then(Value::as_str) {
                let name = it
                    .get("path")
                    .and_then(Value::as_str)
                    .and_then(|p| Path::new(p).file_name())
                    .map_or_else(|| id.to_string(), |n| n.to_string_lossy().into_owned());
                let path = it.get("path").and_then(Value::as_str).unwrap_or("");
                // `resources/read` returns a masked webp copy (the first
                // frame for a video), so that is what is announced.
                let video = is_video(Path::new(path));
                out.push(json!({
                    "uri": format!("pixtray://captures/{id}"),
                    "name": if video { format!("{name} (first frame)") } else { name },
                    "mime": "image/webp",
                }));
            }
        }
        let bundles = self.bundle_list(cfg, &json!({"limit": 20}))?;
        for b in bundles["structured"]["bundles"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(id) = b.get("bundle_id").and_then(Value::as_str) {
                out.push(json!({
                    "uri": format!("pixtray://bundles/{id}"),
                    "name": b.get("name").and_then(Value::as_str).unwrap_or(id),
                    "mime": "application/json",
                }));
            }
        }
        tr.target = Some("resources/list".into());
        Ok(json!({"resources": out}))
    }

    /// M8: `resources/read` for the `pixtray://` URIs.
    fn resource_read(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        let uri = args
            .get("uri")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "uri is required"))?;
        let text = |v: &Value| json!({"contents": [{"uri": uri, "mime": "application/json", "text": v.to_string()}]});
        let rest = uri
            .strip_prefix("pixtray://")
            .ok_or_else(|| err("NOT_FOUND", "unknown resource"))?;
        let parts: Vec<&str> = rest.split('/').collect();
        tr.target = Some(format!("resource {uri}"));
        match parts.as_slice() {
            ["history", "recent"] => {
                let v = self.get_latest(client, cfg, &json!({"n": 20}), tr)?;
                Ok(text(&v["structured"]))
            }
            ["captures", id, "meta"] => {
                let v = self.get_capture(
                    client,
                    cfg,
                    &json!({"capture_id": id, "include_image": false}),
                    tr,
                )?;
                Ok(text(&v["structured"]))
            }
            ["captures", id] => {
                let v = self.get_capture(
                    client,
                    cfg,
                    &json!({"capture_id": id, "include_image": true}),
                    tr,
                )?;
                let img = &v["images"][0];
                Ok(json!({"contents": [{
                    "uri": uri,
                    "mime": img["mime"].as_str().unwrap_or("image/webp"),
                    "blob": img["data"].as_str().unwrap_or(""),
                }]}))
            }
            ["bundles", id, "manifest"] => {
                // The filtered manifest, never the raw file (SEC-09).
                let (view, _) = self.bundle_view_of(client, cfg, id)?;
                let m = serde_json::to_string_pretty(&view.manifest)
                    .map_err(|e| err("INTERNAL", e.to_string()))?;
                Ok(json!({"contents": [{"uri": uri, "mime": "application/json", "text": m}]}))
            }
            ["bundles", id] => {
                let v = self.bundle_get(client, cfg, &json!({"bundle_id": id}), tr)?;
                Ok(text(&v["structured"]))
            }
            _ => Err(err("NOT_FOUND", format!("unknown resource {uri}"))),
        }
    }

    /// M8: id of the newest capture, by the user or an agent: what
    /// `pixtray://history/recent` lists, so a subscriber hears about every
    /// change to it (issue #24). Subscriptions poll this cheaply; nothing
    /// about the capture is returned.
    pub fn latest_capture(&self) -> Option<String> {
        if !self.cfg.get().mcp.enabled {
            return None;
        }
        self.store()
            .ok()?
            .list_captures(1)
            .ok()?
            .into_iter()
            .next()
            .map(|c| c.id)
    }
}

impl Agents {
    /// M13: the newest capture of a `pixtray watch`, or the list of watches.
    fn get_watch_latest(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        let watches = crate::script::list_watches(&self.root);
        let now = pixtray_store::Store::now_ms();
        let summary = |w: &crate::script::WatchState| {
            json!({
                "watch_id": w.watch_id,
                "window": w.window,
                "trigger": w.trigger,
                "count": w.count,
                "latest_ms": w.latest_ms,
                "bundle_id": w.bundle_dir.file_name().map(|n| n.to_string_lossy().into_owned()),
                "running": now - w.updated_ms < 24 * 3600 * 1000 && pid_alive(w.pid),
            })
        };
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let hidden = |w: &crate::script::WatchState| {
            let info = pixtray_security::WinInfo {
                hwnd: 0,
                process: w.process.clone(),
                title: w.title.clone(),
                bounds: (0, 0, 0, 0),
                excluded_from_capture: false,
            };
            !w.process.is_empty() && policy.blocks(Some(client), &info)
        };
        let Some(id) = args.get("watch_id").and_then(Value::as_str) else {
            // Watches of hidden apps are not even listed (SEC-09).
            let list: Vec<Value> = watches.iter().filter(|w| !hidden(w)).map(summary).collect();
            return Ok(answer(
                format!(
                    "{} watch(es); start one with `pixtray watch --window <app> --on-file-change <dist>`",
                    list.len()
                ),
                json!({"watches": list}),
                vec![],
                vec![],
            ));
        };
        let w = watches.iter().find(|w| w.watch_id == id).ok_or_else(|| {
            err(
                "NOT_FOUND",
                format!("no watch {id}; call get_watch_latest without watch_id"),
            )
        })?;
        if hidden(w) {
            return Err(err(
                "DENIED_BY_POLICY",
                "this watch captures a window hidden from agents",
            ));
        }
        let path = w
            .latest
            .clone()
            .ok_or_else(|| err("NOT_FOUND", "this watch has no capture yet"))?;
        let mut images = Vec::new();
        if args
            .get("include_image")
            .and_then(Value::as_bool)
            .unwrap_or(true)
        {
            let max = args
                .get("max_size")
                .and_then(Value::as_u64)
                .unwrap_or(1568)
                .clamp(64, 8192) as u32;
            let (img, n) = self.load_masked(&path, cfg, &red)?;
            tr.redactions = n;
            let (_, _, data, mime) = agent_copy(&img, max, "webp", 80, None)?;
            tr.bytes = data.len() as u64;
            images.push(json!({"data": data, "mime": mime}));
        }
        tr.target = Some(format!("watch {id}"));
        // A masked copy, not the watch's own file (SEC-01).
        let file = if cfg.security.redact.enabled {
            access::masked_file(
                &self.root,
                &path,
                &format!("{id}-{}", w.latest_ms),
                cfg,
                &red,
            )?
        } else {
            path.clone()
        };
        let mut sc = summary(w);
        sc["path"] = json!(file.display().to_string());
        sc["title"] = json!(red.redact_text(&w.title).0);
        Ok(answer(
            format!(
                "latest capture of {id} (#{}, {} s ago)",
                w.count,
                (now - w.latest_ms) / 1000
            ),
            sc,
            images,
            vec![link(&file, mime_for(&file))],
        ))
    }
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

/// "Windows 11 24H2 (build 26200)" from the registry, without a console.
fn windows_version() -> String {
    let out = crate::child(std::path::Path::new("reg"))
        .args([
            "query",
            r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        ])
        .output();
    let Ok(o) = out else {
        return "Windows".into();
    };
    let txt = String::from_utf8_lossy(&o.stdout);
    let val = |k: &str| {
        txt.lines()
            .find(|l| l.split_whitespace().next() == Some(k))
            .and_then(|l| l.split_whitespace().nth(2).map(str::to_string))
    };
    let build: u32 = val("CurrentBuild")
        .and_then(|b| b.parse().ok())
        .unwrap_or(0);
    let name = if build >= 22_000 {
        "Windows 11"
    } else {
        "Windows 10"
    };
    format!(
        "{name} {} (build {build})",
        val("DisplayVersion").unwrap_or_default()
    )
}

/// The last `n` lines of the newest log file.
fn last_log_lines(dir: &Path, n: usize) -> String {
    let newest = std::fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("pixtray.log"))
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());
    let Some(f) = newest else {
        return String::new();
    };
    let text = std::fs::read_to_string(f.path()).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// One agent shape (`{"type": "rect", "rect": {...}, "color": "#ff0000"}`)
/// to the editor model. Colours may be `#RRGGBB(AA)` strings; steps are
/// numbered from `next_step` when `n` is absent.
fn agent_shape(
    v: &Value,
    next_step: u32,
) -> Result<(pixtray_annotate::Shape, pixtray_annotate::Style), String> {
    use pixtray_annotate::{Color, Style};
    let mut o = v.as_object().cloned().ok_or("expected an object")?;
    let color = |v: Option<Value>| -> Result<Option<Color>, String> {
        match v {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Color::parse_hex(&s)
                .map(Some)
                .ok_or(format!("bad colour {s}")),
            Some(other) => serde_json::from_value(other)
                .map(Some)
                .map_err(|e| e.to_string()),
        }
    };
    let mut style = Style::default();
    if let Some(c) = color(o.remove("color"))? {
        style.color = c;
    }
    if let Some(wd) = o.remove("width").and_then(|w| w.as_f64()) {
        style.width = (wd as f32).clamp(1.0, 40.0);
    }
    style.fill = color(o.remove("fill"))?;
    for key in ["bubble", "outline"] {
        if let Some(c) = color(o.remove(key))? {
            o.insert(
                key.into(),
                serde_json::to_value(c).map_err(|e| e.to_string())?,
            );
        }
    }
    match o.get("type").and_then(Value::as_str) {
        Some("step") => {
            o.entry("n").or_insert(json!(next_step));
        }
        Some("text") => {
            o.entry("size").or_insert(json!(28.0));
        }
        Some("blur") => {
            o.entry("sigma").or_insert(json!(12.0));
        }
        Some("pixelate") => {
            o.entry("block").or_insert(json!(14));
        }
        Some("magnifier") => {
            let zoom = o.get("zoom").and_then(Value::as_f64).unwrap_or(2.0);
            o.insert("zoom".into(), json!(zoom.clamp(2.0, 4.0)));
            if !o.contains_key("at")
                && let Ok(r) =
                    serde_json::from_value::<RectF>(o.get("rect").cloned().unwrap_or_default())
            {
                // Lens to the right of the area by default.
                #[allow(clippy::cast_possible_truncation)]
                let rad = pixtray_annotate::lens_radius(&r, zoom as f32);
                o.insert(
                    "at".into(),
                    json!({"x": r.x + r.w + rad + 16.0, "y": r.y + r.h / 2.0}),
                );
            }
        }
        _ => {}
    }
    let shape: pixtray_annotate::Shape =
        serde_json::from_value(Value::Object(o)).map_err(|e| e.to_string())?;
    // Issue #10: empty shapes were drawn as nothing and left empty layers.
    match &shape {
        pixtray_annotate::Shape::Text { text, .. } if text.trim().is_empty() => {
            return Err("text is empty".into());
        }
        pixtray_annotate::Shape::Stroke { points, .. }
        | pixtray_annotate::Shape::Highlighter { points }
            if points.len() < 2 =>
        {
            return Err("points: at least 2".into());
        }
        _ => {}
    }
    Ok((shape, style))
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
        0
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

impl Agents {
    /// Give the focus back to the window `focus_window` took it from, in
    /// this session, once, and only if the policy still allows it (SEC-06).
    fn restore_focus(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        let id = args
            .get("previous_window_id")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "previous_window_id is required"))?;
        let hwnd = parse_hwnd(id)?;
        let conn = CONNECTION.with(std::cell::Cell::get);
        let known = self.focus_back.lock().is_ok_and(|mut f| {
            f.retain(|(_, _, t)| t.elapsed() < Duration::from_secs(1800));
            match f.iter().position(|(c, h, _)| *c == conn && *h == hwnd) {
                Some(i) => {
                    f.remove(i);
                    true
                }
                None => false,
            }
        });
        if !known {
            return Err(err(
                "DENIED",
                "restore_focus only takes the previous_window_id that focus_window returned in this session, once",
            ));
        }
        let policy = Self::policy(cfg)?;
        let backend = crate::capture::default_backend();
        if let Some(w) = backend
            .windows()
            .unwrap_or_default()
            .into_iter()
            .find(|w| w.hwnd == hwnd)
        {
            if policy.blocks(Some(client), &win_info(&w)) {
                return Err(err("DENIED_BY_POLICY", "that window is hidden from agents"));
            }
            tr.target = Some(format!("window {}", w.process));
        }
        restore_focus_to(hwnd)
    }
}

fn restore_focus_to(hwnd: u64) -> ToolResult {
    #[cfg(target_os = "windows")]
    {
        if !crate::win_focus::exists(hwnd) {
            return Err(err("NOT_FOUND", "that window no longer exists"));
        }
        let focused = crate::win_focus::focus(hwnd, true, false);
        Ok(answer(
            if focused {
                "focus restored"
            } else {
                "Windows refused the focus change"
            }
            .into(),
            json!({ "focused": focused }),
            vec![],
            vec![],
        ))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        Err(err(
            "UNSUPPORTED_ON_PLATFORM",
            "restore_focus is Windows-only",
        ))
    }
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
    // No OCR engine outside Windows (agents are Windows-only for now).
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (img, red, out);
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

/// A bundle id an agent may name: what `bundle_create` makes (letters and
/// digits) or what `pixtray watch` makes (`watch-` + lowercase words joined
/// by single dashes, issue #37). Never a path: no dot, slash or backslash.
fn valid_bundle_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 64 {
        return false;
    }
    if id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return true;
    }
    id.strip_prefix("watch-").is_some_and(|rest| {
        !rest.is_empty()
            && rest.split('-').all(|w| {
                !w.is_empty()
                    && w.chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            })
    })
}

#[cfg(test)]
mod tests {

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
}
