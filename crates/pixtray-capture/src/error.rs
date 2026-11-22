//! Capture error type with stable machine-readable codes (C1).
//!
//! Codes are the contract the MCP tools and the UI read; keep them stable.

/// Capture failures. `code()` is the stable wire name (e.g. for IPC/MCP).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Target (display id, window handle, region) does not exist anymore.
    #[error("capture target not found: {0}")]
    NotFound(String),

    /// A minimized window cannot be captured (WGC refuses it); restoring
    /// requires user confirmation (M4).
    #[error("window is minimized")]
    WindowMinimized,

    /// Secure desktop (lock screen, UAC prompt): captures come back black.
    #[error("secure desktop (locked session or UAC)")]
    DesktopSecure,

    /// The window/display is DRM-protected and refused capture (C8, v1).
    #[error("protected content refused capture")]
    ProtectedContent,

    /// The backend does not support this operation on this platform.
    #[error("unsupported by backend: {0}")]
    Unsupported(String),

    /// Anything else the backend reported.
    #[error("backend error: {0}")]
    Backend(String),
}

impl Error {
    /// Stable machine code for IPC/MCP error payloads.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound(_) => "NOT_FOUND",
            Self::WindowMinimized => "WINDOW_MINIMIZED",
            Self::DesktopSecure => "DESKTOP_SECURE",
            Self::ProtectedContent => "PROTECTED_CONTENT",
            Self::Unsupported(_) => "UNSUPPORTED",
            Self::Backend(_) => "BACKEND_ERROR",
        }
    }
}

/// Result alias for capture operations.
pub type Result<T> = std::result::Result<T, Error>;

impl From<Error> for pixtray_core::Error {
    fn from(e: Error) -> Self {
        pixtray_core::Error::Capture(format!("{}: {e}", e.code()))
    }
}
