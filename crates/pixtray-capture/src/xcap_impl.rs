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
    }
}

impl CaptureBackend for XcapBackend {
    fn name(&self) -> &'static str {
        "xcap"
    }

    fn displays(&self) -> Result<Vec<Display>> {
        let mut out: Vec<Display> = xc(xcap::Monitor::all())?
            .iter()
            .filter_map(|m| to_display(m).ok())
            .collect();
        out.sort_by_key(|d| !d.primary); // primary first
        Ok(out)
    }

    fn windows(&self) -> Result<Vec<WindowInfo>> {
        let mut out: Vec<WindowInfo> = xc(xcap::Window::all())?
            .iter()
            .filter_map(|w| to_window(w).ok())
            .filter(|w| !w.bounds.is_empty())
            .collect();
        out.sort_by_key(|w| w.hwnd);
        Ok(out)
    }

    fn capture(&self, target: &CaptureTarget, opts: &CaptureOpts) -> Result<Frame> {
        let _ = opts; // xcap has no cursor option; C2's WGC backend will
        match target {
            CaptureTarget::Display(id) => {
                let (m, d) = Self::monitor(id)?;
                let img = xc(m.capture_image())?;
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
                let img = xc(w.capture_image())?;
                Ok(to_frame(img, (b.left, b.top), 1.0))
            }
            CaptureTarget::Region(_) | CaptureTarget::VirtualDesktop => Err(Error::Unsupported(
                format!("{target:?} via xcap is C5 work"),
            )),
        }
    }
}
