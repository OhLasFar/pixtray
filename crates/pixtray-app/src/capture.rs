//! Interactive capture flow (C3 + C5): backend -> delay -> overlay -> capture.

use std::time::Duration;

use pixtray_capture::{CaptureBackend, CaptureKind, CaptureOpts, CaptureTarget, Frame};

/// The platform backend: WGC+DXGI+GDI on Windows, xcap elsewhere.
pub fn default_backend() -> Box<dyn CaptureBackend> {
    #[cfg(target_os = "windows")]
    {
        Box::new(pixtray_capture::WindowsBackend)
    }
    #[cfg(not(target_os = "windows"))]
    {
        Box::new(pixtray_capture::XcapBackend)
    }
}

/// Capture options from Settings (U1): cursor on/off.
fn opts() -> CaptureOpts {
    let cursor = pixtray_store::default_root()
        .ok()
        .and_then(|r| pixtray_core::ConfigHandle::open(r.join("config.toml")).ok())
        .is_some_and(|(c, _)| c.get().capture.cursor);
    CaptureOpts {
        cursor,
        ..CaptureOpts::default()
    }
}

/// One scripted capture without the overlay (display / all-displays).
///
/// `delay` is the C5 timer: seconds to wait before grabbing.
pub fn capture(
    backend: &dyn CaptureBackend,
    kind: CaptureKind,
    delay: Duration,
) -> pixtray_capture::Result<Frame> {
    if !delay.is_zero() {
        std::thread::sleep(delay);
    }
    let target = match kind {
        CaptureKind::AllDisplays => CaptureTarget::VirtualDesktop,
        CaptureKind::Display => {
            let displays = backend.displays()?;
            let id = displays
                .iter()
                .find(|d| d.primary)
                .or_else(|| displays.first())
                .ok_or_else(|| pixtray_capture::Error::NotFound("no display".into()))?
                .id
                .clone();
            CaptureTarget::Display(id)
        }
        other => {
            return Err(pixtray_capture::Error::Unsupported(format!(
                "{other:?} needs the interactive overlay"
            )));
        }
    };
    backend.capture(&target, &opts())
}

/// Interactive capture: delay, then the selection overlay, then the grab.
///
/// Returns `Ok(None)` when the user cancels the overlay.
#[cfg(target_os = "windows")]
pub fn interactive(
    backend: &dyn CaptureBackend,
    delay: Duration,
) -> pixtray_capture::Result<Option<(CaptureTarget, Frame)>> {
    if !delay.is_zero() {
        std::thread::sleep(delay);
    }
    let displays = backend.displays()?;
    let windows = backend.windows()?;
    let Some(sel) =
        crate::overlay::select(displays, windows).map_err(pixtray_capture::Error::Backend)?
    else {
        return Ok(None);
    };
    tracing::info!(ready_ms = sel.ready_ms, "overlay ready");
    let frame = backend.capture(&sel.target, &opts())?;
    Ok(Some((sel.target, frame)))
}

/// Off-Windows the overlay is unimplemented: no interactive capture.
#[cfg(not(target_os = "windows"))]
pub fn interactive(
    _backend: &dyn CaptureBackend,
    _delay: Duration,
) -> pixtray_capture::Result<Option<(CaptureTarget, Frame)>> {
    Err(pixtray_capture::Error::Unsupported(
        "interactive overlay is Windows-only for MVP".into(),
    ))
}
