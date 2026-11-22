//! Tray application process and GUI shell.
//!
//! Process model (F2, docs/architecture.md): `pixtray` with no arguments runs
//! this function. It binds the IPC endpoint (`FILE_FLAG_FIRST_PIPE_INSTANCE`
//! doubles as the single-instance guard), serves requests from the CLI and
//! MCP helpers, and will host the tray icon and egui windows (ADR-001).

use pixtray_core::{Error, Result};
use pixtray_ipc::{Request, Response};
use serde_json::json;

/// Run the tray application: bind the IPC endpoint and serve requests.
///
/// Binding fails if another `PixTray` instance already holds the endpoint,
/// which enforces the single-instance rule.
pub fn run() -> Result<()> {
    // F5: create the data root and open the shared catalog before serving.
    // Capture/bundle/MCP tasks write through this same store.
    let store = pixtray_store::Store::open_default().map_err(Error::from)?;
    tracing::info!(root = %store.root().display(), "pixtray store ready");

    let name = pixtray_ipc::endpoint_name();
    let listener = pixtray_ipc::Listener::bind(&name).map_err(|e| {
        Error::Ipc(format!(
            "cannot bind {name}: {e} (another PixTray instance is probably running)"
        ))
    })?;
    tracing::info!(endpoint = %name, "pixtray app listening on ipc");
    pixtray_ipc::accept_loop(&listener, handle_request)
        .map_err(|e| Error::Ipc(format!("ipc accept loop: {e}")))
}

/// Method table served over IPC. F2 scope: `ping` and `mcp.status`.
/// Later tasks add capture/bundle/focus methods behind the security layer.
fn handle_request(req: &Request) -> Response {
    match req.method.as_str() {
        "ping" => Response::ok(req.id, json!("pong")),
        // MCP stays OFF by default until the user enables it in Settings
        // (F6 loads this from config.toml; hard-coded off is the safe default).
        "mcp.status" => Response::ok(req.id, json!({ "enabled": false })),
        _ => Response::err(
            req.id,
            "UNKNOWN_METHOD",
            format!("unknown method {:?}", req.method),
        ),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ping_and_unknown_methods() {
        let pong =
            super::handle_request(&pixtray_ipc::Request::new(1, "ping", serde_json::json!({})));
        assert_eq!(pong.result, Some(serde_json::json!("pong")));

        let status = super::handle_request(&pixtray_ipc::Request::new(
            2,
            "mcp.status",
            serde_json::json!({}),
        ));
        assert_eq!(status.result, Some(serde_json::json!({ "enabled": false })));

        let unknown =
            super::handle_request(&pixtray_ipc::Request::new(3, "nope", serde_json::json!({})));
        assert_eq!(
            unknown.error.map(|e| e.code),
            Some("UNKNOWN_METHOD".to_string())
        );
    }
}
