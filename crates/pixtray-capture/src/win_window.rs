//! Window enumeration and geometry for C4 (port of `ZoneLock`
//! `wininfo.rs`, GPL-3.0, same author).
//!
//! `EnumWindows` order IS z-order (topmost first), so the index doubles
//! as `WindowInfo::z_order`. Filtering: visible, non-tool, non-cloaked,
//! non-child, not our own process, not shell/UI pseudo-windows.
//! Geometry uses `DWMWA_EXTENDED_FRAME_BOUNDS`: the *visible* frame
//! without the invisible resize borders `GetWindowRect` reports.
//! Everything here is read-only: no activation, no focus stealing.

use crate::hard::ShieldedWindow;
use crate::types::{Rect, WindowInfo};

/// Window classes that are never user windows: shells, IME, UWP hosts,
/// our own overlays.
const BUILTIN_CLASS_DENYLIST: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "DV2ControlHost",
    "MsgrIMEWindowClass",
    "Windows.UI.Core.CoreWindow",
    "ApplicationFrameWindow",
    "PixTrayOverlay",
    "ForegroundStaging",
    "DummyDWMListeningWindow",
];

/// All capturable top-level windows, in z-order (index 0 = topmost).
#[allow(unsafe_code)]
pub fn enumerate_windows() -> Vec<WindowInfo> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, IsWindowVisible};
    use windows_sys::core::BOOL;

    unsafe extern "system" fn cb(hwnd: HWND, data: LPARAM) -> BOOL {
        // SAFETY: `data` is a valid `*mut Vec<WindowInfo>`.
        unsafe {
            let out = &mut *(data as *mut Vec<WindowInfo>);
            if let Some(info) = inspect(hwnd) {
                out.push(info);
            }
        }
        1
    }

    let mut out: Vec<WindowInfo> = Vec::new();
    // SAFETY: callback matches WNDENUMPROC; `out` outlives the call.
    unsafe {
        let _ = EnumWindows(Some(cb), &raw mut out as LPARAM);
    }
    out.iter_mut()
        .enumerate()
        .for_each(|(i, w)| w.z_order = u32::try_from(i).unwrap_or(0));
    let _ = IsWindowVisible; // silence: visibility checked in inspect
    out
}

/// One window inspection; `None` when the window should be filtered out.
#[allow(unsafe_code)]
fn inspect(hwnd: windows_sys::Win32::Foundation::HWND) -> Option<WindowInfo> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetWindowLongPtrW, GetWindowThreadProcessId,
        IsIconic, IsWindowVisible, IsZoomed, WS_CHILD, WS_EX_TOOLWINDOW, WS_VISIBLE,
    };

    // SAFETY: all queries are read-only on `hwnd`.
    unsafe {
        if IsWindowVisible(hwnd) == 0 {
            return None;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as i64;
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as i64;
        if style & i64::from(WS_CHILD) != 0
            || style & i64::from(WS_VISIBLE) == 0
            || ex_style & i64::from(WS_EX_TOOLWINDOW) != 0
        {
            return None;
        }

        let mut class_buf = [0u16; 256];
        let n = GetClassNameW(hwnd, class_buf.as_mut_ptr(), 256);
        let class = String::from_utf16_lossy(&class_buf[..usize::try_from(n).unwrap_or(0)]);
        if BUILTIN_CLASS_DENYLIST.iter().any(|c| class.starts_with(c)) {
            return None;
        }

        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &raw mut pid);
        if pid == std::process::id() {
            return None; // never capture our own windows/overlay
        }

        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&raw mut cloaked).cast(),
            u32::try_from(std::mem::size_of::<u32>()).unwrap_or(0),
        );
        if cloaked != 0 {
            return None;
        }

        // DWM visible frame bounds (no invisible resize border).
        let mut rc: RECT = std::mem::zeroed();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            (&raw mut rc).cast(),
            u32::try_from(std::mem::size_of::<RECT>()).unwrap_or(0),
        ) != 0
        {
            get_window_rect_fallback(hwnd, &mut rc);
        }
        let bounds = Rect::new(rc.left, rc.top, rc.right, rc.bottom);
        if bounds.is_empty() {
            return None;
        }

        let mut title_buf = [0u16; 512];
        let tn = windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW(
            hwnd,
            title_buf.as_mut_ptr(),
            512,
        );
        let title = String::from_utf16_lossy(&title_buf[..usize::try_from(tn).unwrap_or(0)]);

        Some(WindowInfo {
            hwnd: hwnd as u64,
            title,
            process: process_exe(pid),
            pid,
            bounds,
            minimized: IsIconic(hwnd) != 0,
            maximized: IsZoomed(hwnd) != 0,
            z_order: 0, // filled by enumerate_windows after ordering
            display_id: super::win::monitor_device_for_rect(&bounds),
        })
    }
}

/// `GetWindowRect` fallback when DWM extended bounds are unavailable.
#[allow(unsafe_code)]
fn get_window_rect_fallback(
    hwnd: windows_sys::Win32::Foundation::HWND,
    rc: &mut windows_sys::Win32::Foundation::RECT,
) {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
    unsafe {
        let _ = GetWindowRect(hwnd, rc);
    }
}

/// Executable name for `pid` (`chrome.exe`), empty on access denied.
#[allow(unsafe_code)]
fn process_exe(pid: u32) -> String {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return String::new();
        }
        let mut buf = vec![0u16; 512];
        let mut len = u32::try_from(buf.len()).unwrap_or(0);
        let name =
            if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &raw mut len)
                != 0
            {
                let full = String::from_utf16_lossy(&buf[..usize::try_from(len).unwrap_or(0)]);
                full.rsplit('\\').next().unwrap_or("").to_string()
            } else {
                String::new()
            };
        let _ = CloseHandle(h);
        name
    }
}

/// Windows over `area` (or the single `only` window) whose display
/// affinity keeps them out of captures. Read-only: we report the
/// protection, never work around it.
#[allow(unsafe_code)]
pub fn shielded_windows(area: Rect, only: Option<u64>) -> Vec<ShieldedWindow> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    };
    enumerate_windows()
        .into_iter()
        .filter(|w| !w.minimized && only.is_none_or(|h| h == w.hwnd))
        // Our own overlays exclude themselves on purpose.
        .filter(|w| !w.process.eq_ignore_ascii_case("pixtray.exe"))
        .filter(|w| w.bounds.intersection(&area).is_some())
        .filter_map(|w| {
            let mut aff = 0u32;
            // SAFETY: read-only query on a window handle from EnumWindows;
            // a stale handle just fails.
            let ok = unsafe { GetWindowDisplayAffinity(w.hwnd as _, &raw mut aff) } != 0;
            (ok && aff != WDA_NONE).then_some(ShieldedWindow {
                hwnd: w.hwnd,
                process: w.process,
                bounds: w.bounds,
                excluded: aff == WDA_EXCLUDEFROMCAPTURE,
            })
        })
        .collect()
}
