//! M9: runs the optional MCP HTTP transport inside the tray app and keeps
//! it in step with the config (Settings > Agents > HTTP): started, stopped
//! or restarted within a second of a change. Off by default. A token is
//! generated the first time HTTP is turned on; it stays in `config.toml`
//! (user-only folder) and never reaches a log line or the settings page.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use pixtray_core::ConfigHandle;
use tokio_util::sync::CancellationToken;

static STATUS: Mutex<String> = Mutex::new(String::new());

fn set_status(s: String) {
    if let Ok(mut g) = STATUS.lock() {
        *g = s;
    }
}

/// `off`, `listening` or an error sentence, plus the URL.
#[must_use]
pub fn status(cfg: &ConfigHandle) -> serde_json::Value {
    let c = cfg.get();
    let s = STATUS.lock().map(|g| g.clone()).unwrap_or_default();
    serde_json::json!({
        "state": if s.is_empty() { "off".to_string() } else { s },
        "url": format!("http://127.0.0.1:{}/mcp", c.mcp.http.port),
        "has_token": c.mcp.http.token.as_ref().is_some_and(|t| t.len() >= 32),
    })
}

/// Client command with the token, for the clipboard (never shown).
#[must_use]
pub fn client_command(cfg: &ConfigHandle) -> Option<String> {
    let c = cfg.get();
    let t = c.mcp.http.token.filter(|t| t.len() >= 32)?;
    Some(format!(
        "claude mcp add --transport http pixtray http://127.0.0.1:{}/mcp --header \"Authorization: Bearer {t}\"",
        c.mcp.http.port
    ))
}

/// Replace the token (the running server restarts with the new one).
pub fn regenerate(cfg: &ConfigHandle) -> Result<(), String> {
    let mut c = cfg.get();
    let t = pixtray_mcp::http::new_token();
    if t.is_empty() {
        return Err("no random source".into());
    }
    c.mcp.http.token = Some(t);
    cfg.save(&c).map_err(|e| e.to_string())
}

/// B5: the key that signs bundle links, made on first use.
pub fn link_key(cfg: &ConfigHandle) -> Result<String, String> {
    if let Some(k) = cfg.get().mcp.http.link_key.filter(|k| k.len() >= 32) {
        return Ok(k);
    }
    revoke_links(cfg)?;
    cfg.get()
        .mcp
        .http
        .link_key
        .ok_or_else(|| "no link key".to_string())
}

/// B5: a new link key: every bundle link handed out so far stops working.
pub fn revoke_links(cfg: &ConfigHandle) -> Result<(), String> {
    let mut c = cfg.get();
    let k = pixtray_mcp::http::new_token();
    if k.is_empty() {
        return Err("no random source".into());
    }
    c.mcp.http.link_key = Some(k);
    cfg.save(&c).map_err(|e| e.to_string())
}

struct Running {
    key: (u16, String),
    stop: CancellationToken,
    thread: std::thread::JoinHandle<()>,
}

/// Start the supervisor thread.
pub fn spawn(cfg: Arc<ConfigHandle>) {
    std::thread::Builder::new()
        .name("pixtray-mcp-http".into())
        .spawn(move || {
            let mut cur: Option<Running> = None;
            loop {
                let c = cfg.get();
                let want = c.mcp.http.enabled;
                if want && c.mcp.http.token.as_ref().is_none_or(|t| t.len() < 32) {
                    if let Err(e) = regenerate(&cfg) {
                        set_status(format!("error: {e}"));
                    }
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                let key = (
                    c.mcp.http.port,
                    c.mcp.http.token.clone().unwrap_or_default(),
                );
                // A server that stopped on an error (port in use) is not
                // retried until the port or the token changes.
                let same = cur.as_ref().is_some_and(|r| r.key == key);
                if !want || !same {
                    if let Some(r) = cur.take() {
                        r.stop.cancel();
                        let _ = r.thread.join();
                        set_status(String::new());
                    }
                }
                if want && cur.is_none() {
                    cur = Some(start(key));
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        })
        .map_err(|e| tracing::error!("mcp http supervisor: {e}"))
        .ok();
}

fn start(key: (u16, String)) -> Running {
    let stop = CancellationToken::new();
    let (port, token) = key.clone();
    let s2 = stop.clone();
    let thread = std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(e) => {
                set_status(format!("error: {e}"));
                return;
            }
        };
        set_status("listening".into());
        tracing::info!(port, "MCP HTTP transport listening on 127.0.0.1");
        let res = rt.block_on(pixtray_mcp::http::serve(port, token, s2, || {
            let mut c = pixtray_ipc::connect(&pixtray_ipc::endpoint_name())
                .map_err(|e| std::io::Error::other(e.to_string()))?;
            // One IPC connection per MCP session, bound like the stdio
            // helper's: when the session ends, its recordings stop and its
            // "for this session" answers are dropped (SEC-07, issue #7).
            let _ = pixtray_ipc::call(&mut c, "session.bind", serde_json::json!({}));
            Ok(c)
        }));
        match res {
            Ok(()) => set_status(String::new()),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                tracing::warn!(port, "MCP HTTP port in use");
                set_status(format!("error: port {port} is in use; pick another one"));
            }
            Err(e) => {
                tracing::warn!("MCP HTTP transport stopped: {e}");
                set_status(format!("error: {e}"));
            }
        }
    });
    Running { key, stop, thread }
}
