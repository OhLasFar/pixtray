//! Screen and window capture (C1).
//!
//! One `CaptureBackend` abstraction for every OS and every source:
//! displays and windows enumerated in virtual-desktop physical pixels
//! (negative coordinates allowed on multi-display setups), frames with
//! their scale/origin/backend metadata. The `xcap` backend is the
//! cross-platform baseline; `wgc` (dedicated Windows Graphics Capture)
//! lands in C2, region/virtual-desktop compositing in C5, streaming in v1.

mod backend;
mod compose;
mod error;
mod export;
mod hard;
mod png;
mod sys;
mod types;
#[cfg(target_os = "windows")]
mod win;
#[cfg(target_os = "windows")]
mod win_window;
mod xcap_impl;

pub use backend::CaptureBackend;
pub use compose::{composite, crop};
pub use error::{Error, Result};
pub use export::{
    DEFAULT_NAME_PATTERN, ExportFormat, ExportMeta, ExportOpts, encode, export, render_name,
};
pub use hard::{Blank, Integrity, ShieldedWindow, assess, blank_kind, check, tone_map_scrgb};
pub use png::frame_to_png;
pub use sys::ensure_dpi_awareness;
pub use types::{CaptureOpts, CaptureTarget, Display, Frame, FrameData, Rect, WindowInfo};
#[cfg(target_os = "windows")]
pub use win::WindowsBackend;
pub use xcap_impl::XcapBackend;

/// What part of the screen a capture targets (user-facing kind; maps to
/// [`CaptureTarget`] once the concrete rect/handle is resolved).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CaptureKind {
    /// User-drawn rectangle on a region overlay.
    Region,
    /// A single window, by handle, including occluded windows when the
    /// backend allows it.
    Window,
    /// One whole display.
    Display,
    /// All displays composited into one image.
    AllDisplays,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_kind_serializes_as_snake_case() {
        let json = serde_json::to_string(&CaptureKind::AllDisplays)
            .expect("enum serialization is infallible");
        assert_eq!(json, "\"all_displays\"");
    }

    #[test]
    fn error_codes_are_stable() {
        assert_eq!(Error::WindowMinimized.code(), "WINDOW_MINIMIZED");
        assert_eq!(Error::DesktopSecure.code(), "DESKTOP_SECURE");
        assert_eq!(Error::NotFound("x".into()).code(), "NOT_FOUND");
    }
}
