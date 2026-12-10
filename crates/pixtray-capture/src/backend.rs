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

    /// Id of the focused window, when the backend can see focus.
    /// `Ok(None)` when nothing is focused. The default is "unknown"
    /// (callers keep their own OS query).
    fn focused_window_id(&self) -> Result<Option<u64>> {
        Ok(None)
    }

    /// One frame of `target`.
    fn capture(&self, target: &CaptureTarget, opts: &CaptureOpts) -> Result<Frame>;

    /// Region / virtual-desktop compositing (C5): captures the displays
    /// intersecting the target, crops, stitches in physical pixels.
    /// Backends get this for free; single-frame `capture()` dispatches
    /// `Region` and `VirtualDesktop` here.
    fn capture_composite(&self, target: &CaptureTarget, opts: &CaptureOpts) -> Result<Frame> {
        let rect = match target {
            CaptureTarget::Region(r) => Some(*r),
            CaptureTarget::VirtualDesktop => None,
            other => {
                return Err(crate::error::Error::Unsupported(format!(
                    "{other:?} is not a composite target"
                )));
            }
        };
        let displays = self.displays()?;
        let mut frames = Vec::new();
        for d in &displays {
            let hit = rect.is_none_or(|r| r.intersection(&d.bounds_physical).is_some());
            if !hit {
                continue;
            }
            let f = self.capture(&CaptureTarget::Display(d.id.clone()), opts)?;
            frames.push(match rect {
                Some(r) => crate::compose::crop(&f, r)?,
                None => f,
            });
        }
        if frames.is_empty() {
            return Err(crate::error::Error::NotFound(
                "no display intersects the target".into(),
            ));
        }
        match (frames.len(), rect) {
            (1, Some(_)) => Ok(frames.into_iter().next().unwrap_or_else(|| unreachable!())),
            _ => crate::compose::composite(&frames),
        }
    }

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
