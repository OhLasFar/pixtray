//! Versioned message envelope shared by all IPC peers.

/// Wire protocol version, sent as `v` in every message and checked on receipt.
/// Bump on any breaking change; F4 adds a dedicated handshake.
pub const PROTOCOL_VERSION: u16 = 1;

/// Request envelope: `{v, id, method, params}`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Request {
    /// Protocol version, always [`PROTOCOL_VERSION`] when writing.
    pub v: u16,
    /// Correlates a [`Response`] to this request.
    pub id: u64,
    /// Method name, e.g. `ping` or `mcp.status`.
    pub method: String,
    /// Method parameters.
    pub params: serde_json::Value,
}

/// Response envelope: `{id, result | error}`, optionally preceded by
/// `progress` frames sharing the same `id` (F4 streaming).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Response {
    /// Id of the [`Request`] this answers.
    pub id: u64,
    /// Method result on success.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    /// Structured error on failure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
    /// Progress payload for streaming calls; a frame carrying only this
    /// field is not terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<serde_json::Value>,
}

/// Structured error inside a [`Response`].
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, thiserror::Error)]
#[error("{code}: {message}")]
pub struct RpcError {
    /// Stable machine-readable code, e.g. `MCP_DISABLED`.
    pub code: String,
    /// Human-readable, actionable message.
    pub message: String,
}

impl Request {
    /// Build a request at the current protocol version.
    pub fn new(id: u64, method: impl Into<String>, params: serde_json::Value) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            id,
            method: method.into(),
            params,
        }
    }
}

impl Response {
    /// Successful response carrying `result`.
    pub fn ok(id: u64, result: serde_json::Value) -> Self {
        Self {
            id,
            result: Some(result),
            error: None,
            progress: None,
        }
    }

    /// Failed response carrying a structured error.
    pub fn err(id: u64, code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            id,
            result: None,
            error: Some(RpcError {
                code: code.into(),
                message: message.into(),
            }),
            progress: None,
        }
    }

    /// Non-terminal progress frame for request `id` (F4 streaming).
    pub fn progress(id: u64, progress: serde_json::Value) -> Self {
        Self {
            id,
            result: None,
            error: None,
            progress: Some(progress),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_roundtrips_through_json() {
        let req = Request::new(7, "ping", serde_json::json!({}));
        let json = serde_json::to_string(&req).expect("serialization is infallible");
        let back: Request = serde_json::from_str(&json).expect("valid request json");
        assert_eq!(back, req);
        assert_eq!(back.v, PROTOCOL_VERSION);
    }

    #[test]
    fn response_serializes_result_or_error() {
        let ok = Response::ok(1, serde_json::json!("pong"));
        assert!(
            serde_json::to_string(&ok)
                .expect("ser")
                .contains("\"result\":\"pong\"")
        );
        let err = Response::err(1, "MCP_DISABLED", "enable in Settings");
        let json = serde_json::to_string(&err).expect("ser");
        assert!(json.contains("MCP_DISABLED") && !json.contains("result"));
    }
}
