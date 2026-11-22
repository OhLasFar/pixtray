//! Multi-capture bundles: one directory plus one `manifest.json`.
//!
//! A bundle is exposed to agents and scripts as a single path or a single MCP
//! resource. The JSON schema is formalized by task B1.

/// Current bundle manifest schema version.
pub const MANIFEST_VERSION: u32 = 1;

/// `manifest.json` at the root of a bundle directory.
///
/// Field set is provisional until task B1 freezes the JSON Schema.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Manifest {
    /// Schema version, always [`MANIFEST_VERSION`] when writing.
    pub version: u32,
    /// Ordered relative paths of the captures in this bundle.
    pub captures: Vec<String>,
}

impl Manifest {
    /// An empty manifest at the current schema version.
    pub fn new() -> Self {
        Self {
            version: MANIFEST_VERSION,
            captures: Vec::new(),
        }
    }
}

impl Default for Manifest {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_manifest_uses_current_version() {
        assert_eq!(Manifest::new().version, MANIFEST_VERSION);
    }
}
