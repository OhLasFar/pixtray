//! Security policy for everything an agent sees (S1-S5).
//!
//! Product commitment: nothing leaves the machine by default, agents get
//! eyes and never hands. Defaults in this crate are the most restrictive
//! option. Threat model: `docs/security/threat-model.md`.
//!
//! - [`policy`]: window allow/deny lists and blackout geometry (S2)
//! - [`redact`]: secret detection for text, titles and OCR (S3)
//! - [`scale`]: small-image magnification before OCR (issue #67)
//! - [`audit`]: JSONL journal of every agent call (S4)
//! - [`limits`]: per-client quotas and the path sandbox (S5)
//! - `win` (Windows): local OCR and UIA password fields (S3)

pub mod audit;
pub mod limits;
pub mod policy;
pub mod redact;
pub mod scale;
#[cfg(target_os = "windows")]
pub mod win;

pub use audit::{AuditEntry, AuditLog};
pub use limits::{RateLimiter, SandboxError, resolve_in_sandbox};
pub use policy::{WinInfo, WindowPolicy, blackout_regions};
pub use redact::{BoxF, OcrLine, OcrWord, Redactor};

/// Runtime security policy flags not covered by config sections.
///
/// The derived default must stay the most restrictive option. Do not add
/// a field whose `Default` is permissive.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Policy {
    /// Any network egress is forbidden while `false`.
    #[serde(default)]
    pub network_allowed: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_denies_network_by_default() {
        assert!(!Policy::default().network_allowed);
    }

    #[test]
    fn defaults_are_restrictive() {
        let c = pixtray_core::SecurityConfig::default();
        assert_eq!(c.mode, "denylist");
        assert!(c.redact.enabled && c.redact.ocr && c.redact.password_fields);
        assert!(c.confirm.new_client && c.confirm.focus);
        assert!(c.notify_agent_captures);
        assert_eq!(c.captures_per_minute, 30);
    }
}
