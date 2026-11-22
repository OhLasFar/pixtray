//! Security policy: window allow/deny lists, audit log, redaction.
//!
//! Product commitment: nothing leaves the machine by default (task S5).
//! Defaults in this crate must stay the most restrictive option.

/// Runtime security policy applied to every capture and IPC request.
///
/// Fields land incrementally with tasks S1 to S5; the derived default must
/// stay the most restrictive option. Do not add a field whose `Default`
/// is permissive.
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
}
