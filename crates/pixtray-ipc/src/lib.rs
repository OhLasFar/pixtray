//! Local IPC between the tray app, the `pixtray` CLI and the MCP helper.
//!
//! Windows: `\\.\pipe\pixtray-<SID>` restricted to the current user.
//! Unix: `$XDG_RUNTIME_DIR/pixtray.sock` mode 0600. Task F4 implements the
//! transport; only the versioned message envelope lives here for now.

/// Wire protocol version, sent as `v` in every message and checked during
/// the handshake. Bump on any breaking change (task F4).
pub const PROTOCOL_VERSION: u16 = 1;

/// Request envelope: `{v, id, method, params}`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Request {
    /// Protocol version, always [`PROTOCOL_VERSION`] when writing.
    pub v: u16,
    /// Correlates a [`Response`] to this request.
    pub id: u64,
    /// Method name, e.g. `ping` or `capture`.
    pub method: String,
    /// Method parameters.
    pub params: serde_json::Value,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_roundtrips_through_json() {
        let req = Request {
            v: PROTOCOL_VERSION,
            id: 7,
            method: "ping".to_string(),
            params: serde_json::json!({}),
        };
        let json = serde_json::to_string(&req).expect("serialization is infallible");
        let back: Request = serde_json::from_str(&json).expect("valid request json");
        assert_eq!(back, req);
    }
}
