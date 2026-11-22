//! Row types for the capture/bundle/audit tables (F5).
//!
//! Timestamps are unix epoch milliseconds (`i64`). Optional JSON columns
//! (`window_bounds`, `cursor`, `annotations_json`, `redactions_json`,
//! `manifest_json`) are stored as raw [`serde_json::Value`] so the wire and
//! file formats can evolve without schema churn.

use crate::error::Error;

/// `kind` of a capture row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptureKind {
    /// Still image (PNG).
    #[default]
    Image,
    /// Animated GIF.
    Gif,
    /// Video recording.
    Video,
}

impl CaptureKind {
    /// Wire/storage spelling (`image`, `gif`, `video`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Gif => "gif",
            Self::Video => "video",
        }
    }
}

impl std::fmt::Display for CaptureKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for CaptureKind {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "image" => Ok(Self::Image),
            "gif" => Ok(Self::Gif),
            "video" => Ok(Self::Video),
            other => Err(Error::Decode(format!("unknown capture kind {other:?}"))),
        }
    }
}

/// Who created a capture: the user, or an agent through MCP (`agent:<client>`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Source {
    /// Human via hotkey/tray/CLI.
    #[default]
    User,
    /// An MCP client; the string is the client name (`agent:claude-code`).
    Agent(String),
}

impl Source {
    /// Storage spelling.
    pub fn as_str(&self) -> String {
        match self {
            Self::User => "user".to_string(),
            Self::Agent(client) => format!("agent:{client}"),
        }
    }
}

impl std::str::FromStr for Source {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s == "user" {
            Ok(Self::User)
        } else if let Some(client) = s.strip_prefix("agent:") {
            Ok(Self::Agent(client.to_string()))
        } else {
            Err(Error::Decode(format!("unknown capture source {s:?}")))
        }
    }
}

/// A new capture row to insert. `id`/`created_at` are assigned by the store.
#[derive(Debug, Clone, Default)]
pub struct NewCapture {
    /// Capture media kind.
    pub kind: CaptureKind,
    /// File path, expected under `captures/` or `bundles/`.
    pub path: std::path::PathBuf,
    /// Pixel width.
    pub w: Option<u32>,
    /// Pixel height.
    pub h: Option<u32>,
    /// DPI scale factor (1.0, 1.5, 2.0).
    pub scale: Option<f64>,
    /// Display index the capture came from.
    pub display_id: Option<u32>,
    /// Window title when the target was a window.
    pub window_title: Option<String>,
    /// Window process name (e.g. `Code.exe`).
    pub window_process: Option<String>,
    /// Window process id.
    pub window_pid: Option<u32>,
    /// Window handle (HWND, host order).
    pub window_hwnd: Option<u64>,
    /// Window bounds `{x, y, w, h}` in physical pixels.
    pub window_bounds: Option<serde_json::Value>,
    /// Cursor metadata (position, visibility).
    pub cursor: Option<serde_json::Value>,
    /// SHA-256 of the file, hex; see [`crate::Store::sha256_file`].
    pub sha256: Option<String>,
    /// Creator: user or `agent:<client>`.
    pub source: Source,
    /// OCR text when extracted later (v1 OCR task).
    pub ocr_text: Option<String>,
    /// Annotation layers JSON (editor state).
    pub annotations_json: Option<serde_json::Value>,
    /// Redaction regions applied at export `[{x,y,w,h,kind}]`.
    pub redactions_json: Option<serde_json::Value>,
    /// File size in bytes when known.
    pub size_bytes: Option<u64>,
}

/// A capture row as read back from the store.
#[derive(Debug, Clone)]
pub struct Capture {
    /// ULID, sortable by creation time.
    pub id: String,
    /// Unix epoch milliseconds.
    pub created_at: i64,
    /// Media kind.
    pub kind: CaptureKind,
    /// File path on disk.
    pub path: std::path::PathBuf,
    /// Pixel width.
    pub w: Option<u32>,
    /// Pixel height.
    pub h: Option<u32>,
    /// DPI scale factor.
    pub scale: Option<f64>,
    /// Display index.
    pub display_id: Option<u32>,
    /// Window title.
    pub window_title: Option<String>,
    /// Window process name.
    pub window_process: Option<String>,
    /// Window process id.
    pub window_pid: Option<u32>,
    /// Window handle.
    pub window_hwnd: Option<u64>,
    /// Window bounds JSON.
    pub window_bounds: Option<serde_json::Value>,
    /// Cursor metadata JSON.
    pub cursor: Option<serde_json::Value>,
    /// SHA-256 hex of the file.
    pub sha256: Option<String>,
    /// Creator.
    pub source: Source,
    /// OCR text.
    pub ocr_text: Option<String>,
    /// Annotation layers JSON.
    pub annotations_json: Option<serde_json::Value>,
    /// Redaction regions JSON.
    pub redactions_json: Option<serde_json::Value>,
    /// `true` while pinned ("keep"): purge never removes it.
    pub pinned: bool,
    /// File size in bytes.
    pub size_bytes: Option<u64>,
}

/// A bundle row: a multi-capture collection exposed as one directory.
#[derive(Debug, Clone)]
pub struct Bundle {
    /// ULID.
    pub id: String,
    /// Unix epoch milliseconds.
    pub created_at: i64,
    /// Display name from the user or manifest.
    pub name: Option<String>,
    /// Bundle directory path.
    pub path: std::path::PathBuf,
    /// Raw `manifest.json` contents.
    pub manifest_json: Option<serde_json::Value>,
    /// `true` once the bundle is sealed (no more captures added).
    pub sealed: bool,
    /// Total payload size in bytes when known.
    pub size_bytes: Option<u64>,
}
