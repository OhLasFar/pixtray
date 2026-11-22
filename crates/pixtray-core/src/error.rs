//! Central error type for the workspace.
//!
//! Each crate adds a variant here only when the error crosses a crate
//! boundary; internal failures keep their own `thiserror` types.

/// Errors that can cross crate boundaries.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Local IPC between the tray app, the CLI and the MCP helper failed.
    #[error("ipc error: {0}")]
    Ipc(String),

    /// Screen or window capture failed.
    #[error("capture error: {0}")]
    Capture(String),

    /// Configuration could not be loaded or saved.
    #[error("config error: {0}")]
    Config(String),

    /// Bundle read/write failed.
    #[error("bundle error: {0}")]
    Bundle(String),

    /// The local store (`SQLite`, capture files) failed.
    #[error("store error: {0}")]
    Store(String),

    /// The MCP server or transport failed.
    #[error("mcp error: {0}")]
    Mcp(String),

    /// A security policy denied the operation.
    #[error("operation denied by security policy: {0}")]
    Denied(String),
}

/// Convenient alias used across the workspace.
pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_displays_variant_and_message() {
        let err = Error::Capture("no display".to_string());
        assert_eq!(err.to_string(), "capture error: no display");
    }
}
