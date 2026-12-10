//! Cross-platform backend on top of `xcap` (C1).
//!
//! xcap gives us display/window enumeration and single captures on every
//! OS (WGC underneath on Windows). C2 adds the dedicated Windows backend
//! (WGC + DXGI/GDI fallbacks, border/cursor control, better metadata);
//! this one stays the reference implementation and the macOS/Linux path.

use std::time::SystemTime;

use xcap::XCapResult;

use crate::backend::CaptureBackend;
use crate::error::{Error, Result};
use crate::types::{CaptureOpts, CaptureTarget, Display, Frame, FrameData, Rect, WindowInfo};

/// `xcap`-powered backend. Reports as `xcap` in frame metadata.
pub struct XcapBackend;

fn xc<T>(r: XCapResult<T>) -> Result<T> {
    r.map_err(|e| Error::Backend(e.to_string()))
}

/// Why capture cannot run on this Linux session, or `None` to proceed.
///
/// X11 (`DISPLAY` set) is the supported path. A Wayland session with no
/// X11 display cannot list monitors through xcap (it still needs X11 for
/// enumeration). When both are present, xcap itself sends screen grabs to
/// xdg-desktop-portal; failures from that path are rewritten by
/// [`explain`].
#[cfg(target_os = "linux")]
pub(crate) fn capture_blocker(
    display: Option<&str>,
    session: Option<&str>,
    wayland: Option<&str>,
) -> Option<&'static str> {
    let has_display = display.is_some_and(|d| !d.is_empty());
    if has_display {
        return None;
    }
    let wayland = session.is_some_and(|s| s.eq_ignore_ascii_case("wayland"))
        || wayland.is_some_and(|w| w.to_ascii_lowercase().contains("wayland"));
    if wayland {
        Some(
            "Wayland session and DISPLAY is unset. PixTray lists windows and captures screens through X11. xdg-desktop-portal is only tried when X11 is also available (XWayland). Start an X11 session, or XWayland, and set DISPLAY.",
        )
    } else {
        Some("no X11 display: set DISPLAY. PixTray on Linux captures through X11.")
    }
}

#[cfg(target_os = "linux")]
fn ensure_x11() -> Result<()> {
    if let Some(msg) = capture_blocker(
        std::env::var("DISPLAY").ok().as_deref(),
        std::env::var("XDG_SESSION_TYPE").ok().as_deref(),
        std::env::var("WAYLAND_DISPLAY").ok().as_deref(),
    ) {
        return Err(Error::Unsupported(msg.to_string()));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn wayland_session() -> bool {
    std::env::var("XDG_SESSION_TYPE")
        .ok()
        .is_some_and(|s| s.eq_ignore_ascii_case("wayland"))
        || std::env::var("WAYLAND_DISPLAY")
            .ok()
            .is_some_and(|w| w.to_ascii_lowercase().contains("wayland"))
}

/// Attach a Wayland hint when the portal path failed. No-op off Linux
/// and on a plain X11 session.
fn explain(e: Error) -> Error {
    #[cfg(target_os = "linux")]
    {
        if !wayland_session() {
            return e;
        }
        let msg = match e {
            Error::Backend(s) | Error::Unsupported(s) => s,
            other => return other,
        };
        Error::Backend(format!(
            "{msg}. Wayland screen capture goes through xdg-desktop-portal and fails when the portal is missing or the permission was refused. Window listing is X11/XWayland only. For a direct X11 capture, unset WAYLAND_DISPLAY, set XDG_SESSION_TYPE=x11 and set DISPLAY."
        ))
    }
    #[cfg(not(target_os = "linux"))]
    {
        e
    }
}

impl XcapBackend {
    /// Constructor; performs DPI-awareness setup on Windows first.
    #[must_use]
    pub fn new() -> Self {
        #[cfg(target_os = "windows")]
        crate::sys::ensure_dpi_awareness();
        Self
    }

    fn monitor(id: &str) -> Result<(xcap::Monitor, Display)> {
        for m in xc(xcap::Monitor::all())? {
            let d = to_display(&m)?;
            if d.id == id || d.name == id {
                return Ok((m, d));
            }
        }
        Err(Error::NotFound(format!("display {id}")))
    }
}

impl Default for XcapBackend {
    fn default() -> Self {
        Self::new()
    }
}

fn to_display(m: &xcap::Monitor) -> Result<Display> {
    let (x, y) = (xc(m.x())?, xc(m.y())?);
    let phys = Rect::new(
        x,
        y,
        x + i32::try_from(xc(m.width())?).unwrap_or(i32::MAX),
        y + i32::try_from(xc(m.height())?).unwrap_or(i32::MAX),
    );
    let scale = f64::from(xc(m.scale_factor())?);
    Ok(Display {
        id: xc(m.id())?.to_string(),
        name: xc(m.name())?,
        primary: xc(m.is_primary())?,
        bounds_physical: phys,
        bounds_logical: phys.to_logical(scale),
        scale,
        refresh_hz: m.frequency().ok().map(f64::from),
        hdr: false, // xcap does not report HDR; the C2 backend fills this
        #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
        rotation: xc(m.rotation())?.clamp(0.0, 360.0) as u16,
        virtual_display: false, // refined by the Windows backend (EDID)
    })
}

fn to_window(w: &xcap::Window) -> Result<WindowInfo> {
    let (x, y) = (xc(w.x())?, xc(w.y())?);
    Ok(WindowInfo {
        hwnd: u64::from(xc(w.id())?),
        title: xc(w.title())?,
        process: xc(w.app_name())?,
        pid: xc(w.pid())?,
        bounds: Rect::new(
            x,
            y,
            x + i32::try_from(xc(w.width())?).unwrap_or(i32::MAX),
            y + i32::try_from(xc(w.height())?).unwrap_or(i32::MAX),
        ),
        minimized: xc(w.is_minimized())?,
        maximized: xc(w.is_maximized())?,
        z_order: xc(w.z())
            .ok()
            .and_then(|z| u32::try_from(z).ok())
            .unwrap_or(0),
        display_id: w
            .current_monitor()
            .ok()
            .and_then(|m| m.id().ok())
            .map(|i| i.to_string()),
    })
}

fn to_frame(img: image::RgbaImage, origin: (i32, i32), scale: f64) -> Frame {
    Frame {
        w: img.width(),
        h: img.height(),
        data: FrameData::Rgba8(img.into_raw()),
        scale,
        origin,
        timestamp: SystemTime::now(),
        backend: "xcap",
        hdr: false,
    }
}

impl CaptureBackend for XcapBackend {
    fn name(&self) -> &'static str {
        "xcap"
    }

    fn displays(&self) -> Result<Vec<Display>> {
        #[cfg(target_os = "linux")]
        ensure_x11()?;
        let mut out: Vec<Display> = xc(xcap::Monitor::all())
            .map_err(explain)?
            .iter()
            .filter_map(|m| to_display(m).ok())
            .collect();
        // Some X11 servers (and Xvfb) never mark a primary. Agents still
        // need exactly one default screen: the origin, else the first.
        // A server that already named a primary is left alone.
        if !out.iter().any(|d| d.primary) {
            let idx = out
                .iter()
                .position(|d| d.bounds_physical.left == 0 && d.bounds_physical.top == 0)
                .unwrap_or(0);
            if let Some(d) = out.get_mut(idx) {
                d.primary = true;
            }
        }
        out.sort_by_key(|d| !d.primary); // primary first
        Ok(out)
    }

    fn windows(&self) -> Result<Vec<WindowInfo>> {
        #[cfg(target_os = "linux")]
        ensure_x11()?;
        let mut out: Vec<WindowInfo> = xc(xcap::Window::all())
            .map_err(explain)?
            .iter()
            .filter_map(|w| to_window(w).ok())
            .filter(|w| !w.bounds.is_empty())
            .collect();
        out.sort_by_key(|w| w.hwnd);
        Ok(out)
    }

    fn focused_window_id(&self) -> Result<Option<u64>> {
        #[cfg(target_os = "linux")]
        ensure_x11()?;
        let wins = xc(xcap::Window::all()).map_err(explain)?;
        for w in wins {
            if w.is_focused().unwrap_or(false) {
                return Ok(w.id().ok().map(u64::from));
            }
        }
        Ok(None)
    }

    fn capture(&self, target: &CaptureTarget, opts: &CaptureOpts) -> Result<Frame> {
        #[cfg(target_os = "linux")]
        ensure_x11()?;
        let _ = opts; // xcap has no cursor option; C2's WGC backend will
        match target {
            CaptureTarget::Display(id) => {
                let (m, d) = Self::monitor(id)?;
                let img = xc(m.capture_image()).map_err(explain)?;
                Ok(to_frame(
                    img,
                    (d.bounds_physical.left, d.bounds_physical.top),
                    d.scale,
                ))
            }
            CaptureTarget::Window(hwnd) => {
                let w = xc(xcap::Window::all())?
                    .into_iter()
                    .find(|w| w.id().map(u64::from).unwrap_or(0) == *hwnd)
                    .ok_or_else(|| Error::NotFound(format!("window {hwnd}")))?;
                if xc(w.is_minimized())? {
                    return Err(Error::WindowMinimized);
                }
                let b = to_window(&w)?.bounds;
                let img = xc(w.capture_image()).map_err(explain)?;
                Ok(to_frame(img, (b.left, b.top), 1.0))
            }
            CaptureTarget::Region(_) | CaptureTarget::VirtualDesktop => {
                self.capture_composite(target, opts)
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod linux_session_tests {
    use super::capture_blocker;

    #[test]
    fn x11_display_is_accepted() {
        assert!(capture_blocker(Some(":0"), None, None).is_none());
        // XWayland: DISPLAY is set, so capture proceeds (xcap may use the portal).
        assert!(capture_blocker(Some(":1"), Some("wayland"), Some("wayland-0")).is_none());
    }

    #[test]
    fn missing_display_names_the_session() {
        let x11 = capture_blocker(None, Some("x11"), None).expect("blocked");
        assert!(x11.contains("DISPLAY"), "{x11}");
        let wayland = capture_blocker(None, Some("wayland"), Some("wayland-0")).expect("blocked");
        assert!(wayland.contains("Wayland"), "{wayland}");
        assert!(wayland.contains("xdg-desktop-portal"), "{wayland}");
        assert!(capture_blocker(Some(""), None, None).is_some());
    }
}
