//! Dedicated Windows capture backend (C2).
//!
//! Fallback order per spec:
//! 1. **WGC** (`windows-capture` crate): session started, first valid
//!    frame taken, session closed.
//! 2. **DXGI Desktop Duplication** for screens (`DxgiDuplicationApi`).
//! 3. **GDI** `BitBlt` for screens / `PrintWindow(PW_RENDERFULLCONTENT)`
//!    for background windows.
//!
//! Secure desktops (lock screen, UAC) are detected up front via
//! `OpenInputDesktop` and reported as `DESKTOP_SECURE`; minimized windows
//! report `WINDOW_MINIMIZED` (WGC refuses them and restoring requires
//! user confirmation - M4).
//!
//! Known limitation (documented in the Asana task): on Windows 10 WGC
//! can draw the yellow capture border; `IsBorderRequired=false` is set
//! but the OS may ignore it below 22H2.

use std::sync::mpsc;
use std::time::SystemTime;

use crate::backend::CaptureBackend;
use crate::error::{Error, Result};
use crate::types::{CaptureOpts, CaptureTarget, Display, Frame, FrameData, Rect, WindowInfo};

/// Windows backend: WGC, then DXGI duplication, then GDI.
pub struct WindowsBackend;

impl WindowsBackend {
    /// Constructor; sets `PerMonitorV2` awareness first.
    #[must_use]
    pub fn new() -> Self {
        crate::sys::ensure_dpi_awareness();
        Self
    }
}

impl Default for WindowsBackend {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------- enums

/// One enumerated monitor: metadata + the `HMONITOR` used to build the
/// `windows-capture` `Monitor` item.
struct Mon {
    info: Display,
    hmon: windows_sys::Win32::Graphics::Gdi::HMONITOR,
}

#[allow(unsafe_code)]
fn enumerate_monitors() -> Result<Vec<Mon>> {
    use windows_sys::Win32::Foundation::{LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
    };
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows_sys::core::BOOL;

    unsafe extern "system" fn cb(
        hmon: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        // SAFETY: `data` is a valid `*mut Vec<Mon>` for the enumeration.
        unsafe {
            let out = &mut *(data as *mut Vec<Mon>);
            let mut mi: MONITORINFOEXW = std::mem::zeroed();
            mi.monitorInfo.cbSize =
                u32::try_from(std::mem::size_of::<MONITORINFOEXW>()).unwrap_or(0);
            if GetMonitorInfoW(hmon, (&raw mut mi).cast()) == 0 {
                return 1; // keep enumerating
            }
            let r = mi.monitorInfo.rcMonitor;
            let bounds = Rect::new(r.left, r.top, r.right, r.bottom);
            let name = wide_to_string(&mi.szDevice);
            let (mut dx, mut dy) = (0u32, 0u32);
            let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &raw mut dx, &raw mut dy);
            let scale = if dx == 0 { 1.0 } else { f64::from(dx) / 96.0 };
            let (refresh, rotation) = display_mode(&name);
            out.push(Mon {
                info: Display {
                    id: name.clone(),
                    name: display_friendly_name(&name).unwrap_or_default(),
                    primary: mi.monitorInfo.dwFlags & 1 != 0, // MONITORINFOF_PRIMARY
                    bounds_physical: bounds,
                    bounds_logical: bounds.to_logical(scale),
                    scale,
                    refresh_hz: refresh,
                    hdr: advanced_color_enabled(&name),
                    rotation,
                    virtual_display: false, // EDID pass from ZoneLock lands with C4
                },
                hmon,
            });
        }
        1
    }

    let mut out: Vec<Mon> = Vec::new();
    // SAFETY: callback signature matches MONITORENUMPROC; `out` outlives
    // the call.
    unsafe {
        let _ = EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(cb),
            &raw mut out as LPARAM,
        );
    }
    if out.is_empty() {
        return Err(Error::Backend("no display enumerated".into()));
    }
    out.sort_by_key(|m| !m.info.primary);
    Ok(out)
}

#[allow(unsafe_code)]
fn wide_to_string(w: &[u16]) -> String {
    let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..end])
}

/// `EnumDisplaySettingsW`: refresh + rotation for `\\.\DISPLAYn`.
#[allow(unsafe_code)]
fn display_mode(device: &str) -> (Option<f64>, u16) {
    use windows_sys::Win32::Graphics::Gdi::{
        DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW,
    };
    let mut wide: Vec<u16> = device.encode_utf16().chain(Some(0)).collect();
    // SAFETY: DEVMODE is POD; EnumDisplaySettingsW only writes to it.
    unsafe {
        let mut dm: DEVMODEW = std::mem::zeroed();
        dm.dmSize = u16::try_from(std::mem::size_of::<DEVMODEW>()).unwrap_or(0);
        if EnumDisplaySettingsW(wide.as_mut_ptr(), ENUM_CURRENT_SETTINGS, &raw mut dm) == 0 {
            return (None, 0);
        }
        let hz = (dm.dmDisplayFrequency != 0).then(|| f64::from(dm.dmDisplayFrequency));
        // dmDisplayOrientation: 0,1,2,3 -> 0/90/180/270 deg.
        let rot = (dm.Anonymous1.Anonymous2.dmDisplayOrientation % 4) * 90;
        (hz, u16::try_from(rot).unwrap_or(0))
    }
}

/// `EnumDisplayDevicesW` friendly name for `\\.\DISPLAYn`.
#[allow(unsafe_code)]
fn display_friendly_name(device: &str) -> Option<String> {
    use windows_sys::Win32::Graphics::Gdi::{DISPLAY_DEVICEW, EnumDisplayDevicesW};
    let mut wide: Vec<u16> = device.encode_utf16().chain(Some(0)).collect();
    // SAFETY: DISPLAY_DEVICEW is POD.
    unsafe {
        let mut dd: DISPLAY_DEVICEW = std::mem::zeroed();
        dd.cb = u32::try_from(std::mem::size_of::<DISPLAY_DEVICEW>()).unwrap_or(0);
        if EnumDisplayDevicesW(wide.as_mut_ptr(), 0, &raw mut dd, 0) == 0 {
            return None;
        }
        Some(wide_to_string(&dd.DeviceString))
    }
}

/// HDR (advanced colour) on for `\\.\DISPLAYn`.
fn advanced_color_enabled(device: &str) -> bool {
    hdr_white(device).is_some()
}

/// `Some(SDR white level in scRGB units)` when advanced colour (HDR) is
/// on for `\\.\DISPLAYn`, via `QueryDisplayConfig` on the path whose
/// source GDI name matches. 1.0 = 80 nits; Windows defaults to 2.5.
#[allow(unsafe_code)]
fn hdr_white(device: &str) -> Option<f32> {
    use windows_sys::Win32::Devices::Display::DISPLAYCONFIG_DEVICE_INFO_HEADER;
    use windows_sys::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
        DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
        DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
        DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
        DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS,
        QueryDisplayConfig,
    };

    // SAFETY: buffers sized by GetDisplayConfigBufferSizes; POD structs.
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        // Sizes come from GetDisplayConfigBufferSizes: QueryDisplayConfig
        // rejects null buffers (ERROR_INVALID_PARAMETER).
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &raw mut np, &raw mut nm) != 0 {
            return None;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &raw mut np,
            paths.as_mut_ptr(),
            &raw mut nm,
            modes.as_mut_ptr(),
            std::ptr::null_mut(),
        ) != 0
        {
            return None;
        }
        for p in &paths {
            let mut src: DISPLAYCONFIG_SOURCE_DEVICE_NAME = std::mem::zeroed();
            src.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: u32::try_from(std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>())
                    .unwrap_or(0),
                adapterId: p.sourceInfo.adapterId,
                id: p.sourceInfo.id,
            };
            if DisplayConfigGetDeviceInfo(&raw mut src.header) != 0 {
                continue;
            }
            if wide_to_string(&src.viewGdiDeviceName) != device {
                continue;
            }
            let mut aci: DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO = std::mem::zeroed();
            aci.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
                size: u32::try_from(std::mem::size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>())
                    .unwrap_or(0),
                adapterId: p.targetInfo.adapterId,
                id: p.targetInfo.id,
            };
            // bit 0 = advancedColorSupported, bit 1 = enabled: only an
            // enabled one changes what a capture sees.
            if DisplayConfigGetDeviceInfo(&raw mut aci.header) != 0
                || aci.Anonymous.value & 0b10 == 0
            {
                return None;
            }
            let mut white: DISPLAYCONFIG_SDR_WHITE_LEVEL = std::mem::zeroed();
            white.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                size: u32::try_from(std::mem::size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>())
                    .unwrap_or(0),
                adapterId: p.targetInfo.adapterId,
                id: p.targetInfo.id,
            };
            let level = if DisplayConfigGetDeviceInfo(&raw mut white.header) == 0
                && white.SDRWhiteLevel > 0
            {
                #[allow(clippy::cast_precision_loss)]
                let l = white.SDRWhiteLevel as f32 / 1000.0;
                l
            } else {
                2.5
            };
            return Some(level);
        }
        None
    }
}

// ------------------------------------------------- secure desktop check

#[allow(unsafe_code)]
fn secure_desktop() -> bool {
    use windows_sys::Win32::System::StationsAndDesktops::{CloseDesktop, OpenInputDesktop};
    // SAFETY: no pointers outlived; handle closed when non-null.
    unsafe {
        let hdesk = OpenInputDesktop(0, 0, 0);
        if hdesk.is_null() {
            return true;
        }
        let _ = CloseDesktop(hdesk);
        false
    }
}

/// Device name of the monitor nearest to `rect` (`MONITOR_DEFAULTTONEAREST`).
#[allow(unsafe_code)]
pub fn monitor_device_for_rect(rect: &Rect) -> Option<String> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromRect,
    };
    unsafe {
        let rc = RECT {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        };
        let hmon = MonitorFromRect(&raw const rc, MONITOR_DEFAULTTONEAREST);
        if hmon.is_null() {
            return None;
        }
        let mut mi: MONITORINFOEXW = std::mem::zeroed();
        mi.monitorInfo.cbSize = u32::try_from(std::mem::size_of::<MONITORINFOEXW>()).unwrap_or(0);
        if GetMonitorInfoW(hmon, (&raw mut mi).cast()) == 0 {
            return None;
        }
        Some(wide_to_string(&mi.szDevice))
    }
}

// ---------------------------------------------------------- WGC oneshot

use windows_capture::capture::{Context, GraphicsCaptureApiHandler};
use windows_capture::graphics_capture_api::InternalCaptureControl;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
    GraphicsCaptureItemType, MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};

type FrameTx = mpsc::Sender<std::result::Result<(u32, u32, Vec<u8>), String>>;

struct FirstFrame {
    tx: FrameTx,
}

impl GraphicsCaptureApiHandler for FirstFrame {
    type Error = Box<dyn std::error::Error + Send + Sync>;
    type Flags = FrameTx;

    fn new(ctx: Context<Self::Flags>) -> std::result::Result<Self, Self::Error> {
        Ok(Self { tx: ctx.flags })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut windows_capture::frame::Frame,
        capture_control: InternalCaptureControl,
    ) -> std::result::Result<(), Self::Error> {
        let buf = frame.buffer()?;
        let (w, h) = (buf.width(), buf.height());
        let mut data = Vec::new();
        let px = buf.as_nopadding_buffer(&mut data).to_vec();
        let _ = self.tx.send(Ok((w, h, px)));
        capture_control.stop();
        Ok(())
    }
}

/// The optional WGC settings this Windows build accepts. windows-capture
/// refuses the whole session when a non-default setting is not supported
/// (secondary windows need 11 24H2, the border toggle and the cursor
/// toggle need 11 / 10 2004+), so each one falls back to `Default` instead
/// of failing every capture (issue #1).
fn wgc_supported_settings(
    cursor: CursorCaptureSettings,
) -> (
    CursorCaptureSettings,
    DrawBorderSettings,
    SecondaryWindowSettings,
) {
    use windows_capture::graphics_capture_api::GraphicsCaptureApi as Api;
    let cursor = if Api::is_cursor_settings_supported().unwrap_or(false) {
        cursor
    } else {
        CursorCaptureSettings::Default
    };
    let border = if Api::is_border_settings_supported().unwrap_or(false) {
        DrawBorderSettings::WithoutBorder // IsBorderRequired=false
    } else {
        DrawBorderSettings::Default
    };
    let secondary = if Api::is_secondary_windows_supported().unwrap_or(false) {
        SecondaryWindowSettings::Exclude
    } else {
        SecondaryWindowSettings::Default
    };
    (cursor, border, secondary)
}

/// One-shot WGC capture: spawn a thread (the API owns it), wait for the
/// first frame or the session's error, then close the session.
///
/// `hdr` = the display's SDR white level when advanced colour is on: the
/// frame is then taken as scRGB FP16 and tone mapped to sRGB (C8), since
/// an 8-bit grab of an HDR desktop comes back washed out.
fn wgc_frame<I>(item: I, opts: &CaptureOpts, hdr: Option<f32>) -> Result<(u32, u32, Vec<u8>)>
where
    I: TryInto<GraphicsCaptureItemType> + Send + 'static,
    <I as TryInto<GraphicsCaptureItemType>>::Error: std::fmt::Debug,
{
    let (tx, rx) = mpsc::channel::<std::result::Result<(u32, u32, Vec<u8>), String>>();
    let tx_err = tx.clone();
    let cursor = if opts.cursor {
        CursorCaptureSettings::WithCursor
    } else {
        CursorCaptureSettings::WithoutCursor
    };
    let (cursor, border, secondary) = wgc_supported_settings(cursor);
    std::thread::spawn(move || {
        let settings = Settings::new(
            item,
            cursor,
            border,
            secondary,
            MinimumUpdateIntervalSettings::Default,
            DirtyRegionSettings::Default,
            if hdr.is_some() {
                ColorFormat::Rgba16F
            } else {
                ColorFormat::Rgba8
            },
            tx,
        );
        if let Err(e) = FirstFrame::start(settings) {
            let _ = tx_err.send(Err(e.to_string()));
        }
    });
    let (w, h, px) = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .map_err(|_| Error::Backend("WGC timed out waiting for a frame".into()))?
        .map_err(Error::Backend)?;
    Ok(match hdr {
        Some(white) => (w, h, crate::hard::tone_map_scrgb(w, h, &px, white)),
        None => (w, h, px),
    })
}

// ------------------------------------------------------------- GDI path

/// `BitBlt` a virtual-desktop rectangle into an RGBA8 buffer.
#[allow(unsafe_code)]
fn gdi_capture_rect(rect: Rect) -> Result<(u32, u32, Vec<u8>)> {
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        ReleaseDC, SRCCOPY, SelectObject,
    };
    if rect.is_empty() {
        return Err(Error::NotFound("empty rect".into()));
    }
    let w = u32::try_from(rect.width()).unwrap_or(1);
    let h = u32::try_from(rect.height()).unwrap_or(1);
    let (wi, hi) = (i32::try_from(w).unwrap_or(0), i32::try_from(h).unwrap_or(0));
    // SAFETY: all handles checked non-null and released before return.
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        if screen.is_null() {
            return Err(Error::Backend("GetDC failed".into()));
        }
        let dc = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, wi, hi);
        if dc.is_null() || bmp.is_null() {
            let _ = DeleteObject(bmp);
            let _ = DeleteDC(dc);
            ReleaseDC(std::ptr::null_mut(), screen);
            return Err(Error::Backend("GDI setup failed".into()));
        }
        let old = SelectObject(dc, bmp.cast());
        let ok = BitBlt(dc, 0, 0, wi, hi, screen, rect.left, rect.top, SRCCOPY);
        SelectObject(dc, old);
        ReleaseDC(std::ptr::null_mut(), screen);
        if ok == 0 {
            let _ = DeleteObject(bmp);
            let _ = DeleteDC(dc);
            return Err(Error::Backend("BitBlt failed".into()));
        }
        let px = dib_to_rgba(dc, bmp, w, h)?;
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(dc);
        Ok((w, h, px))
    }
}

/// `PrintWindow` `PW_RENDERFULLCONTENT` into a DIB, for occluded windows.
#[allow(unsafe_code)]
fn print_window(hwnd: *mut core::ffi::c_void, rect: Rect) -> Result<(u32, u32, Vec<u8>)> {
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, ReleaseDC,
        SelectObject,
    };
    use windows_sys::Win32::Storage::Xps::PrintWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::PW_RENDERFULLCONTENT;
    if rect.is_empty() {
        return Err(Error::NotFound("empty window rect".into()));
    }
    let w = u32::try_from(rect.width()).unwrap_or(1);
    let h = u32::try_from(rect.height()).unwrap_or(1);
    let (wi, hi) = (i32::try_from(w).unwrap_or(0), i32::try_from(h).unwrap_or(0));
    // SAFETY: handles checked and released; hwnd comes from EnumWindows.
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, wi, hi);
        SelectObject(dc, bmp.cast());
        let ok = PrintWindow(hwnd, dc, PW_RENDERFULLCONTENT);
        ReleaseDC(std::ptr::null_mut(), screen);
        if ok == 0 {
            let _ = DeleteObject(bmp);
            let _ = DeleteDC(dc);
            return Err(Error::Backend("PrintWindow failed".into()));
        }
        let px = dib_to_rgba(dc, bmp, w, h)?;
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(dc);
        Ok((w, h, px))
    }
}

/// Read a 32bpp GDI bitmap out as RGBA8.
#[allow(unsafe_code)]
fn dib_to_rgba(
    dc: windows_sys::Win32::Graphics::Gdi::HDC,
    bmp: windows_sys::Win32::Graphics::Gdi::HBITMAP,
    w: u32,
    h: u32,
) -> Result<Vec<u8>> {
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, GetDIBits,
    };
    // SAFETY: bmi is POD; buffer sized w*h*4.
    unsafe {
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).unwrap_or(0),
            biWidth: i32::try_from(w).unwrap_or(0),
            biHeight: -i32::try_from(h).unwrap_or(0), // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut buf =
            vec![0u8; usize::try_from(w.saturating_mul(h).saturating_mul(4)).unwrap_or(0)];
        let n = GetDIBits(
            dc,
            bmp,
            0,
            h,
            buf.as_mut_ptr().cast(),
            &raw mut bmi,
            DIB_RGB_COLORS,
        );
        if n == 0 {
            return Err(Error::Backend("GetDIBits failed".into()));
        }
        for px in buf.chunks_exact_mut(4) {
            px.swap(0, 2); // BGRA -> RGBA
            px[3] = 255;
        }
        Ok(buf)
    }
}

// ------------------------------------------------------- backend impl

impl CaptureBackend for WindowsBackend {
    fn name(&self) -> &'static str {
        "wgc"
    }

    fn displays(&self) -> Result<Vec<Display>> {
        Ok(enumerate_monitors()?.into_iter().map(|m| m.info).collect())
    }

    /// Native `EnumWindows` enumeration (C4): visible, non-tool,
    /// non-cloaked, DWM frame bounds, z-order.
    fn windows(&self) -> Result<Vec<WindowInfo>> {
        Ok(crate::win_window::enumerate_windows())
    }

    fn capture(&self, target: &CaptureTarget, opts: &CaptureOpts) -> Result<Frame> {
        if secure_desktop() {
            return Err(Error::DesktopSecure);
        }
        match target {
            CaptureTarget::Display(id) => Self::capture_display(id, opts),
            CaptureTarget::Window(hwnd) => Self::capture_window(*hwnd, opts),
            CaptureTarget::Region(_) | CaptureTarget::VirtualDesktop => {
                self.capture_composite(target, opts)
            }
        }
    }
}

impl WindowsBackend {
    fn capture_display(id: &str, opts: &CaptureOpts) -> Result<Frame> {
        let mons = enumerate_monitors()?;
        let mon = mons
            .into_iter()
            .find(|m| m.info.id == id)
            .ok_or_else(|| Error::NotFound(format!("display {id}")))?;
        let origin = (mon.info.bounds_physical.left, mon.info.bounds_physical.top);
        let scale = mon.info.scale;
        let hdr = hdr_white(&mon.info.id);

        let frame = |px: Vec<u8>, w: u32, h: u32, backend: &'static str, hdr: bool| Frame {
            data: FrameData::Rgba8(px),
            w,
            h,
            scale,
            origin,
            timestamp: SystemTime::now(),
            backend,
            hdr,
        };

        // 1. WGC, then 2. DXGI Desktop Duplication.
        let item = windows_capture::monitor::Monitor::from_raw_hmonitor(mon.hmon);
        let fast = match wgc_frame(item, opts, hdr) {
            Ok((w, h, px)) => Some(frame(px, w, h, "wgc", hdr.is_some())),
            Err(e) => {
                tracing::warn!(err = %e, "WGC display capture failed, trying DXGI");
                match dxgi_frame(item, hdr) {
                    Ok((w, h, px, tone_mapped)) => Some(frame(px, w, h, "dxgi", tone_mapped)),
                    Err(e) => {
                        tracing::warn!(err = %e, "DXGI duplication failed, falling back to GDI");
                        None
                    }
                }
            }
        };

        // A whole display that comes back black is far more often a failed
        // grab than protected content (issue #1): ask GDI before trusting it.
        if let Some(f) = fast {
            if !matches!(&f.data, FrameData::Rgba8(px) if all_black(px)) {
                return Ok(f);
            }
            tracing::warn!(
                backend = f.backend,
                "display frame is all black, trying GDI"
            );
            return match gdi_capture_rect(mon.info.bounds_physical) {
                Ok((w, h, px)) if !all_black(&px) => Ok(frame(px, w, h, "gdi", false)),
                _ => Ok(f),
            };
        }

        // 3. GDI BitBlt
        let (w, h, px) = gdi_capture_rect(mon.info.bounds_physical)?;
        Ok(frame(px, w, h, "gdi", false))
    }

    fn capture_window(hwnd: u64, opts: &CaptureOpts) -> Result<Frame> {
        use windows_sys::Win32::Foundation::{HWND, RECT};
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic};
        let h: HWND = hwnd as HWND;
        #[allow(unsafe_code)]
        // SAFETY: IsIconic/GetWindowRect are safe for any HWND value.
        let (minimized, bounds) = unsafe {
            let mut r: RECT = std::mem::zeroed();
            (
                IsIconic(h) != 0,
                (GetWindowRect(h, &raw mut r) != 0)
                    .then(|| Rect::new(r.left, r.top, r.right, r.bottom)),
            )
        };
        if minimized {
            return Err(Error::WindowMinimized);
        }
        let bounds = bounds.ok_or_else(|| Error::NotFound(format!("window {hwnd}")))?;
        let origin = (bounds.left, bounds.top);
        let hdr = monitor_device_for_rect(&bounds).and_then(|d| hdr_white(&d));
        let scale = window_monitor_scale(h);

        // 1. WGC on the window
        let item = windows_capture::window::Window::from_raw_hwnd(hwnd as *mut core::ffi::c_void);
        let wgc = wgc_frame(item, opts, hdr);
        if let Ok((w, h, px)) = wgc {
            return Ok(Frame {
                data: FrameData::Rgba8(px),
                w,
                h,
                scale,
                origin,
                timestamp: SystemTime::now(),
                backend: "wgc",
                hdr: hdr.is_some(),
            });
        }
        if let Err(e) = &wgc {
            tracing::warn!(err = %e, "WGC window capture failed, trying PrintWindow");
        }

        // 2. PrintWindow (background windows)
        let (w, h, px) = print_window(hwnd as *mut core::ffi::c_void, bounds)?;
        Ok(Frame {
            data: FrameData::Rgba8(px),
            w,
            h,
            scale,
            origin,
            timestamp: SystemTime::now(),
            backend: "gdi",
            hdr: false,
        })
    }
}

/// Every pixel is black (RGB all zero), whatever the alpha.
fn all_black(rgba: &[u8]) -> bool {
    rgba.chunks_exact(4)
        .all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0)
}

/// DPI scale of the monitor that holds most of a window (1.0 = 96 DPI).
fn window_monitor_scale(hwnd: windows_sys::Win32::Foundation::HWND) -> f64 {
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    let (mut dx, mut dy) = (0u32, 0u32);
    #[allow(unsafe_code)]
    // SAFETY: MonitorFromWindow accepts any HWND (nearest monitor as a
    // fallback); GetDpiForMonitor writes two u32 we own.
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &raw mut dx, &raw mut dy);
    }
    if dx == 0 { 1.0 } else { f64::from(dx) / 96.0 }
}

/// DXGI Desktop Duplication fallback: one frame with a 500 ms wait.
/// Duplication hands back whatever format the desktop is in (FP16 on an
/// HDR display, BGRA or RGBA otherwise): everything ends up RGBA8 sRGB.
/// Also returns whether the frame was tone mapped from HDR.
fn dxgi_frame(
    item: windows_capture::monitor::Monitor,
    hdr: Option<f32>,
) -> Result<(u32, u32, Vec<u8>, bool)> {
    use windows_capture::dxgi_duplication_api::{DxgiDuplicationApi, DxgiDuplicationFormat};
    let mut api = DxgiDuplicationApi::new(item).map_err(|e| Error::Backend(e.to_string()))?;
    // The first frame of a new duplication can carry only pointer data
    // (LastPresentTime == 0) and an empty, black texture (issue #1): skip
    // such frames until one holds a desktop image, within a time budget.
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1500);
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Err(Error::Backend("DXGI gave no desktop image in time".into()));
        }
        let timeout = u32::try_from(left.as_millis()).unwrap_or(500).max(1);
        let mut frame = api
            .acquire_next_frame(timeout)
            .map_err(|e| Error::Backend(e.to_string()))?;
        if frame.frame_info().LastPresentTime == 0 {
            continue;
        }
        let buf = frame.buffer().map_err(|e| Error::Backend(e.to_string()))?;
        let (w, h) = (buf.width(), buf.height());
        let mut data = Vec::new();
        let mut px = buf.as_nopadding_buffer(&mut data).to_vec();
        return Ok(match buf.format() {
            DxgiDuplicationFormat::Rgba16F => {
                let white = hdr.unwrap_or(1.0);
                (w, h, crate::hard::tone_map_scrgb(w, h, &px, white), true)
            }
            DxgiDuplicationFormat::Bgra8 => {
                for p in px.chunks_exact_mut(4) {
                    p.swap(0, 2);
                }
                (w, h, px, false)
            }
            DxgiDuplicationFormat::Rgba8 => (w, h, px, false),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// C8 check for the FP16 path on any machine: an SDR desktop taken
    /// as scRGB FP16 and tone mapped (white = 1.0) must match the 8-bit
    /// grab. Needs a real desktop: `cargo test -p pixtray-capture --
    /// --ignored fp16_path`.
    #[test]
    #[ignore = "needs an interactive desktop"]
    #[allow(clippy::many_single_char_names)]
    fn fp16_path_matches_8_bit_on_sdr() {
        let mons = enumerate_monitors().expect("monitors");
        let m = &mons[0];
        let opts = CaptureOpts::default();
        let item = || windows_capture::monitor::Monitor::from_raw_hmonitor(m.hmon);
        let (w, h, a) = wgc_frame(item(), &opts, None).expect("8-bit");
        let (w2, h2, b) = wgc_frame(item(), &opts, Some(1.0)).expect("fp16");
        assert_eq!((w, h), (w2, h2));
        let diff: u64 = a
            .iter()
            .zip(&b)
            .map(|(x, y)| u64::from(x.abs_diff(*y)))
            .sum();
        #[allow(clippy::cast_precision_loss)]
        let mean = diff as f64 / a.len() as f64;
        eprintln!("mean abs diff {mean:.3} over {w}x{h}");
        assert!(mean < 2.0, "mean abs diff {mean}");
    }

    #[test]
    fn all_black_ignores_alpha() {
        assert!(all_black(&[0, 0, 0, 255, 0, 0, 0, 0]));
        assert!(!all_black(&[0, 0, 0, 255, 0, 1, 0, 255]));
        assert!(all_black(&[]));
    }

    #[test]
    #[ignore = "needs a real display: `cargo test -p pixtray-capture -- --ignored hdr_state`"]
    fn hdr_state_of_every_display() {
        for d in WindowsBackend.displays().unwrap_or_default() {
            eprintln!("{} hdr={} white={:?}", d.id, d.hdr, hdr_white(&d.id));
        }
    }
}
