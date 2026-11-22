//! The `CaptureBackend` trait (C1): one abstraction for every OS and
//! every capture source. The MCP server, the region overlay and the
//! video path all go through it.
//!
//! Contract:
//! - Coordinates are always virtual-desktop **physical** pixels; every
//!   [`Display`] also exposes logical bounds for DPI-aware callers.
//! - `displays()` and `windows()` re-enumerate on each call so a monitor
//!   plugged or unplugged mid-session is reflected on the next call.
//! - `capture()` produces one frame; `stream()` is the recording path
//!   (GIF/video, v1 - backends may return `Unsupported` in MVP).

use crate::error::Result;
use crate::types::{CaptureOpts, CaptureTarget, Display, Frame, WindowInfo};

/// A frame source: enumeration + single captures (+ streams later).
pub trait CaptureBackend: Send + Sync {
    /// Backend name for metadata (`xcap`, `wgc`, `dxgi`, `gdi`).
    fn name(&self) -> &'static str;

    /// All connected displays, primary first when the OS reports one.
    fn displays(&self) -> Result<Vec<Display>>;

    /// Visible, capturable top-level windows (tool windows, cloaked UWP
    /// shells and our own overlay filtered out by the backend).
    fn windows(&self) -> Result<Vec<WindowInfo>>;

    /// One frame of `target`.
    fn capture(&self, target: &CaptureTarget, opts: &CaptureOpts) -> Result<Frame>;

    /// Frame stream for recording (GIF/video, v1).
    fn stream(
        &self,
        target: &CaptureTarget,
        _opts: &CaptureOpts,
    ) -> Result<Box<dyn std::any::Any + Send>> {
        let _ = target;
        Err(crate::error::Error::Unsupported(format!(
            "{} does not stream yet (v1)",
            self.name()
        )))
    }
}
