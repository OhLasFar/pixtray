//! Typed arguments of the tools that act on the user's screen: bring a
//! window to the front, give the focus back, start and stop a recording
//! (#18). Every field is optional and keeps the default the handler used;
//! the MCP server has already checked the arguments against each tool's
//! schema, so a wrong type here only comes from a caller that skipped it,
//! and is refused instead of silently replaced by the default.

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::{ToolError, err};

/// Parse `args` (an object; `null` reads as `{}`). Unknown fields are left
/// alone: the window or target fields are read by the shared resolvers.
fn parse<T: DeserializeOwned>(tool: &str, args: &Value) -> Result<T, ToolError> {
    let v = if args.is_null() {
        Value::Object(serde_json::Map::new())
    } else {
        args.clone()
    };
    serde_json::from_value(v).map_err(|e| err("INVALID_ARGUMENT", format!("{tool}: {e}")))
}

/// A whole, non-negative number (`30` or `30.0`); anything else is absent.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn whole(v: Option<f64>) -> Option<u64> {
    v.filter(|f| f.is_finite() && f.fract() == 0.0 && *f >= 0.0 && *f <= u64::MAX as f64)
        .map(|f| f as u64)
}

/// `focus_window`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[derive(Debug, Default, Deserialize)]
pub(super) struct FocusArgs {
    restore_if_minimized: Option<bool>,
    maximize: Option<bool>,
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
impl FocusArgs {
    pub(super) fn parse(args: &Value) -> Result<Self, ToolError> {
        parse("focus_window", args)
    }

    /// Restore a minimized window first (default yes).
    pub(super) fn restore_if_minimized(&self) -> bool {
        self.restore_if_minimized.unwrap_or(true)
    }

    /// Maximize it (default no).
    pub(super) fn maximize(&self) -> bool {
        self.maximize.unwrap_or(false)
    }
}

/// `restore_focus`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[derive(Debug, Default, Deserialize)]
pub(super) struct RestoreFocusArgs {
    previous_window_id: Option<String>,
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
impl RestoreFocusArgs {
    pub(super) fn parse(args: &Value) -> Result<Self, ToolError> {
        parse("restore_focus", args)
    }

    /// The id `focus_window` returned (required).
    pub(super) fn previous_window_id(&self) -> Result<&str, ToolError> {
        self.previous_window_id
            .as_deref()
            .ok_or_else(|| err("INVALID_ARGUMENT", "previous_window_id is required"))
    }
}

/// `start_recording`.
#[derive(Debug, Default, Deserialize)]
pub(super) struct StartRecordingArgs {
    format: Option<String>,
    max_duration_s: Option<f64>,
    target: Option<Value>,
    audio: Option<bool>,
}

impl StartRecordingArgs {
    pub(super) fn parse(args: &Value) -> Result<Self, ToolError> {
        parse("start_recording", args)
    }

    /// `gif` (default), `mp4` or `video`; checked by the handler.
    pub(super) fn format(&self) -> &str {
        self.format.as_deref().unwrap_or("gif")
    }

    /// Longest recording in seconds, default 30, clamped to `1..=cap`.
    pub(super) fn max_duration_s(&self, cap: u64) -> u64 {
        whole(self.max_duration_s).unwrap_or(30).clamp(1, cap)
    }

    /// What to record (`null` when absent: the area resolver refuses it).
    pub(super) fn target(&self) -> Value {
        self.target.clone().unwrap_or(Value::Null)
    }

    /// Also record the microphone (default no).
    pub(super) fn audio(&self) -> bool {
        self.audio.unwrap_or(false)
    }
}

/// `stop_recording`.
#[derive(Debug, Default, Deserialize)]
pub(super) struct StopRecordingArgs {
    recording_id: Option<String>,
}

impl StopRecordingArgs {
    pub(super) fn parse(args: &Value) -> Result<Self, ToolError> {
        parse("stop_recording", args)
    }

    /// The id `start_recording` returned (required).
    pub(super) fn recording_id(&self) -> Result<&str, ToolError> {
        self.recording_id
            .as_deref()
            .ok_or_else(|| err("INVALID_ARGUMENT", "recording_id is required"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_match_the_old_handlers() {
        let f = FocusArgs::parse(&json!({"window_id": "0x1"})).expect("focus");
        assert!(f.restore_if_minimized() && !f.maximize());
        let f = FocusArgs::parse(&json!({"restore_if_minimized": false, "maximize": true}))
            .expect("focus");
        assert!(!f.restore_if_minimized() && f.maximize());
        // `null` values read as absent, as `as_bool()` did.
        let f = FocusArgs::parse(&json!({"maximize": null})).expect("null");
        assert!(!f.maximize());

        let r = StartRecordingArgs::parse(&json!({"target": {"type": "screen"}})).expect("rec");
        assert_eq!(r.format(), "gif");
        assert_eq!(r.max_duration_s(60), 30);
        assert!(!r.audio());
        assert_eq!(r.target(), json!({"type": "screen"}));
        let r = StartRecordingArgs::parse(
            &json!({"format": "mp4", "max_duration_s": 500, "audio": true}),
        )
        .expect("rec");
        assert_eq!(
            (r.format(), r.max_duration_s(120), r.audio()),
            ("mp4", 120, true)
        );
        assert_eq!(r.target(), Value::Null);
        for (v, want) in [
            (json!(0), 1),
            (json!(45), 45),
            (json!(45.0), 45),
            (json!(2.5), 30),
            (json!(-3), 30),
        ] {
            let r = StartRecordingArgs::parse(&json!({"max_duration_s": v})).expect("secs");
            assert_eq!(r.max_duration_s(60), want, "{v}");
        }
        assert_eq!(
            StartRecordingArgs::parse(&Value::Null)
                .expect("null")
                .format(),
            "gif"
        );
    }

    #[test]
    fn required_ids_and_wrong_types_are_refused() {
        let e = RestoreFocusArgs::parse(&json!({}))
            .expect("parse")
            .previous_window_id()
            .map(str::to_string)
            .expect_err("missing");
        assert_eq!(
            (e.code, e.message.as_str()),
            ("INVALID_ARGUMENT", "previous_window_id is required")
        );
        let e = StopRecordingArgs::parse(&json!({}))
            .expect("parse")
            .recording_id()
            .map(str::to_string)
            .expect_err("missing");
        assert_eq!(e.message, "recording_id is required");
        assert_eq!(
            StopRecordingArgs::parse(&json!({"recording_id": "r1"}))
                .expect("ok")
                .recording_id()
                .expect("id"),
            "r1"
        );
        for bad in [
            json!({"maximize": "yes"}),
            json!({"restore_if_minimized": 1}),
        ] {
            assert_eq!(
                FocusArgs::parse(&bad).expect_err("type").code,
                "INVALID_ARGUMENT"
            );
        }
        assert!(StartRecordingArgs::parse(&json!({"audio": "on"})).is_err());
        assert!(RestoreFocusArgs::parse(&json!({"previous_window_id": 12})).is_err());
    }
}
