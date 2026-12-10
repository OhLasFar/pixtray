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

/// Run an xcap call that may panic instead of failing: its Wayland path
/// (libwayshot) panics when the compositor lacks a protocol version. A
/// panic must end as an error for this one call, not take the IPC
/// connection thread down with it.
fn guarded<T>(f: impl FnOnce() -> XCapResult<T>) -> Result<T> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(r) => xc(r),
        Err(p) => {
            let why = p
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| p.downcast_ref::<&str>().copied())
                .unwrap_or("unknown panic");
            Err(Error::Backend(format!(
                "screen capture library failed: {why}"
            )))
        }
    }
}

/// Rewrite "no `_NET_CLIENT_LIST_STACKING`" (a bare X server with no
/// window manager) into something a user can act on (issue #48).
#[cfg(target_os = "linux")]
fn explain_window_list(e: Error) -> Error {
    match e {
        Error::Backend(s) if s.contains("_NET_CLIENT_LIST_STACKING") => {
            let display = std::env::var("DISPLAY").unwrap_or_default();
            Error::Unsupported(format!(
                "no EWMH window manager on DISPLAY={display} (_NET_CLIENT_LIST_STACKING is missing). PixTray needs one to know which windows to hide. Start a window manager or a desktop session, then retry"
            ))
        }
        other => other,
    }
}

/// Screen and region captures on a Wayland session (see `capture`).
#[cfg(target_os = "linux")]
const WAYLAND_SCREEN: &str = "screen and region captures are off on a Wayland session: PixTray cannot see native Wayland windows, so it could not hide the ones the user blocked. Capture a single window (X11 / XWayland apps), or log in to an X11 session";

/// Why capture cannot run on this Linux session, or `None` to proceed.
///
/// X11 (`DISPLAY` set) is the supported path. A Wayland session with no
/// X11 display cannot list monitors or windows through xcap (it still
/// needs X11 for enumeration). With `XWayland`, windows of X11 apps can be
/// listed and captured; screen and region captures are refused there
/// (see [`WAYLAND_SCREEN`]).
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
            "Wayland session and DISPLAY is unset. PixTray lists and captures windows through X11 (XWayland). Log in to an X11 session, or make sure XWayland runs and DISPLAY is set.",
        )
    } else {
        Some("no X11 display: set DISPLAY. PixTray on Linux captures through X11.")
    }
}

/// Direct X11 reads that xcap does not do.
#[cfg(target_os = "linux")]
mod x11 {
    use xcb::XidNew as _;
    use xcb::x;

    /// `WM_NAME` whatever its type (`STRING` is Latin-1, the usual type
    /// for Xt / Motif / plain Xlib apps). `None` when unset or empty.
    pub(super) fn wm_name(id: u32) -> Option<String> {
        let (conn, _) = xcb::Connection::connect(None).ok()?;
        let cookie = conn.send_request(&x::GetProperty {
            delete: false,
            window: x::Window::new(id),
            property: x::ATOM_WM_NAME,
            r#type: x::ATOM_ANY,
            long_offset: 0,
            long_length: 1024,
        });
        let reply = conn.wait_for_reply(cookie).ok()?;
        if reply.format() != 8 {
            return None;
        }
        let bytes: &[u8] = reply.value();
        let name = if reply.r#type() == x::ATOM_STRING {
            bytes.iter().map(|&b| char::from(b)).collect()
        } else {
            String::from_utf8_lossy(bytes).into_owned()
        };
        Some(name).filter(|n| !n.is_empty())
    }
}

/// Every top-level window, topmost first, with clear errors.
fn all_windows() -> Result<Vec<xcap::Window>> {
    let r = guarded(xcap::Window::all);
    #[cfg(target_os = "linux")]
    let r = r.map_err(explain_window_list);
    r.map_err(explain)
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

/// Attach a Wayland hint when xcap's Wayland path failed. No-op off Linux
/// and on a plain X11 session.
fn explain(e: Error) -> Error {
    #[cfg(target_os = "linux")]
    {
        if !wayland_session() {
            return e;
        }
        let msg = match e {
            Error::Backend(s) => s,
            other => return other,
        };
        Error::Backend(format!(
            "{msg}. On a Wayland session PixTray only sees X11 (XWayland) windows; log in to an X11 session for full support."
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
        for m in guarded(xcap::Monitor::all).map_err(explain)? {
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
    let id = xc(w.id())?;
    // X11: a window without `_NET_WM_PID` or `WM_CLASS` must stay in the
    // list (empty values), or it is neither shown nor masked. A missing
    // title falls back to `WM_NAME` of any type (xcap only reads
    // `COMPOUND_TEXT` there), or a deny-title rule would miss it.
    #[cfg(target_os = "linux")]
    let (title, process, pid) = {
        let title = w.title().ok().filter(|t| !t.is_empty());
        (
            title.or_else(|| x11::wm_name(id)).unwrap_or_default(),
            w.app_name().unwrap_or_default(),
            w.pid().unwrap_or(0),
        )
    };
    #[cfg(not(target_os = "linux"))]
    let (title, process, pid) = (xc(w.title())?, xc(w.app_name())?, xc(w.pid())?);
    Ok(WindowInfo {
        hwnd: u64::from(id),
        title,
        process,
        pid,
        bounds: Rect::new(
            x,
            y,
            x + i32::try_from(xc(w.width())?).unwrap_or(i32::MAX),
            y + i32::try_from(xc(w.height())?).unwrap_or(i32::MAX),
        ),
        minimized: xc(w.is_minimized())?,
        maximized: xc(w.is_maximized())?,
        z_order: 0, // set by `windows()` from the stacking order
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
        let mut out: Vec<Display> = guarded(xcap::Monitor::all)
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
        // `Window::all()` is topmost first on every OS (xcap reverses
        // `_NET_CLIENT_LIST_STACKING`, which is bottom first). Its index is
        // our `z_order` (0 = topmost, like `EnumWindows`). Not `Window::z()`:
        // that one counts the other way (bigger = in front), so a blocked
        // window above another one was left unmasked (issue #43), and it
        // lists every window again for each call.
        let mut out: Vec<WindowInfo> = all_windows()?
            .iter()
            .enumerate()
            .filter_map(|(i, w)| {
                let mut info = to_window(w).ok()?;
                info.z_order = u32::try_from(i).unwrap_or(u32::MAX);
                Some(info)
            })
            .filter(|w| !w.bounds.is_empty())
            .collect();
        out.sort_by_key(|w| w.hwnd);
        Ok(out)
    }

    fn focused_window_id(&self) -> Result<Option<u64>> {
        #[cfg(target_os = "linux")]
        ensure_x11()?;
        let wins = all_windows()?;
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
                // Fail closed on Wayland: xcap takes the screen image from
                // the compositor, so native Wayland windows are in it, but
                // the window list (and so the deny list) only sees X11
                // windows. A Wayland password manager would not be masked.
                // Regions are cut from this capture, so they stop here too.
                #[cfg(target_os = "linux")]
                if wayland_session() {
                    return Err(Error::Unsupported(WAYLAND_SCREEN.to_string()));
                }
                let (m, d) = Self::monitor(id)?;
                let img = guarded(|| m.capture_image()).map_err(explain)?;
                Ok(to_frame(
                    img,
                    (d.bounds_physical.left, d.bounds_physical.top),
                    d.scale,
                ))
            }
            CaptureTarget::Window(hwnd) => {
                let w = all_windows()?
                    .into_iter()
                    .find(|w| w.id().map(u64::from).unwrap_or(0) == *hwnd)
                    .ok_or_else(|| Error::NotFound(format!("window {hwnd}")))?;
                if xc(w.is_minimized())? {
                    return Err(Error::WindowMinimized);
                }
                let b = to_window(&w)?.bounds;
                let img = guarded(|| w.capture_image()).map_err(explain)?;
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
        assert!(wayland.contains("XWayland"), "{wayland}");
        assert!(capture_blocker(Some(""), None, None).is_some());
    }

    #[test]
    fn a_panic_in_xcap_is_an_error() {
        let r: crate::error::Result<u8> = super::guarded(|| panic!("UnsupportedVersion"));
        let e = r.expect_err("panic becomes an error").to_string();
        assert!(e.contains("UnsupportedVersion"), "{e}");
    }

    #[test]
    fn missing_window_manager_is_named() {
        let e = super::explain_window_list(crate::error::Error::Backend(
            "_NET_CLIENT_LIST_STACKING not supported".into(),
        ))
        .to_string();
        assert!(e.contains("no EWMH window manager"), "{e}");
        assert!(e.contains("Start a window manager"), "{e}");
    }
}
