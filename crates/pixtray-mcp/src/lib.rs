//! MCP server built on the official `rmcp` SDK.
//!
//! Hard rule: the server lets agents *see* (capture, list windows/displays,
//! OCR, diff) and focus windows. It must never gain click or keyboard input.
//! Disabled by default; enabled explicitly in Settings (task U1).

/// Whether the MCP server accepts connections.
///
/// Security-critical: the derived default must stay `false` (task M1, U1).
/// Do not add a field whose `Default` is `true` or a non-empty value.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct McpConfig {
    /// Master switch read from `config.toml`. Defaults to `false`.
    #[serde(default)]
    pub enabled: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_is_disabled_by_default() {
        assert!(!McpConfig::default().enabled);
    }
}
