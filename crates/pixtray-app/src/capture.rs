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

/// What the overlay produced: a still image, or a recording to start.
pub enum Picked {
    /// Screenshot taken.
    Image(CaptureTarget, Frame),
    /// GIF or video of this screen area.
    Record(pixtray_media::Area, pixtray_media::MediaKind),
    /// C10: screenshot to pin on screen at its place.
    Pin(CaptureTarget, Frame),
    /// C10: colour or measurement, already on the clipboard.
    Info(String),
}

/// Screen area of a target, for recordings.
#[cfg(target_os = "windows")]
fn area_of(
    target: &CaptureTarget,
    displays: &[pixtray_capture::Display],
    windows: &[pixtray_capture::WindowInfo],
) -> Option<pixtray_media::Area> {
    let r = match target {
        CaptureTarget::Region(r) => *r,
        CaptureTarget::Window(h) => windows.iter().find(|w| w.hwnd == *h)?.bounds,
        CaptureTarget::Display(id) => displays.iter().find(|d| &d.id == id)?.bounds_physical,
        CaptureTarget::VirtualDesktop => return None,
    };
    Some(pixtray_media::Area {
        x: r.left,
        y: r.top,
        w: u32::try_from(r.width()).ok()?,
        h: u32::try_from(r.height()).ok()?,
    })
}

/// Interactive capture: delay, then the selection overlay (with its
/// Screenshot / GIF / Video bar), then the grab.
///
/// Returns `Ok(None)` when the user cancels the overlay.
#[cfg(target_os = "windows")]
pub fn interactive(
    backend: &dyn CaptureBackend,
    delay: Duration,
) -> pixtray_capture::Result<Option<Picked>> {
    if !delay.is_zero() {
        std::thread::sleep(delay);
    }
    let displays = backend.displays()?;
    let windows = backend.windows()?;
    let Some(sel) = crate::overlay::select(displays.clone(), windows.clone())
        .map_err(pixtray_capture::Error::Backend)?
    else {
        return Ok(None);
    };
    tracing::info!(ready_ms = sel.ready_ms, "overlay ready");
    if let Some(text) = sel.info {
        let _ = arboard::Clipboard::new().and_then(|mut c| c.set_text(text.clone()));
        return Ok(Some(Picked::Info(text)));
    }
    let kind = match sel.output {
        crate::overlay::Output::Pin => {
            let frame = backend.capture(&sel.target, &opts())?;
            return Ok(Some(Picked::Pin(sel.target, frame)));
        }
        crate::overlay::Output::Shot => {
            let t = std::time::Instant::now();
            let frame = backend.capture(&sel.target, &opts())?;
            tracing::info!(
                grab_ms = t.elapsed().as_secs_f64() * 1000.0,
                backend = frame.backend,
                "capture grabbed"
            );
            return Ok(Some(Picked::Image(sel.target, frame)));
        }
        crate::overlay::Output::Gif => pixtray_media::MediaKind::Gif,
        crate::overlay::Output::Video => pixtray_media::MediaKind::Mp4,
    };
    let area = area_of(&sel.target, &displays, &windows)
        .ok_or_else(|| pixtray_capture::Error::NotFound("recording area".into()))?;
    Ok(Some(Picked::Record(area, kind)))
}

/// Off-Windows the overlay is unimplemented: no interactive capture.
#[cfg(not(target_os = "windows"))]
pub fn interactive(
    _backend: &dyn CaptureBackend,
    _delay: Duration,
) -> pixtray_capture::Result<Option<Picked>> {
    Err(pixtray_capture::Error::Unsupported(
        "interactive overlay is Windows-only for MVP".into(),
    ))
}
