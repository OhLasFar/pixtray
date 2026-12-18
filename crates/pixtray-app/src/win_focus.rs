//! Win32 window queries and the legitimate foreground switch used by the
//! MCP `focus_window` tool (M4). No input is ever synthesized: no click,
//! no key, no mouse move.
//!
//! SAFETY (whole module): every call takes an HWND value as an opaque
//! handle; Win32 validates it and fails cleanly on stale handles. Out
//! parameters are stack-owned and correctly sized.

#![allow(unsafe_code)]

use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetCursorPos, GetForegroundWindow, GetWindowDisplayAffinity,
    GetWindowThreadProcessId, IsIconic, IsWindow, SW_MAXIMIZE, SW_RESTORE, SetForegroundWindow,
    ShowWindow, WDA_EXCLUDEFROMCAPTURE,
};

#[allow(clippy::cast_possible_truncation)] // HWNDs fit in a pointer by definition
fn h(hwnd: u64) -> HWND {
    hwnd as usize as HWND
}

/// Current foreground window handle (0 when none).
pub fn foreground() -> u64 {
    // SAFETY: no arguments.
    unsafe { GetForegroundWindow() as usize as u64 }
}

/// Window still exists.
pub fn exists(hwnd: u64) -> bool {
    // SAFETY: opaque handle check.
    unsafe { IsWindow(h(hwnd)) != 0 }
}

/// The window opted out of screen capture (`WDA_EXCLUDEFROMCAPTURE`).
pub fn excluded_from_capture(hwnd: u64) -> bool {
    let mut aff: u32 = 0;
    // SAFETY: `aff` is a valid out pointer.
    let ok = unsafe { GetWindowDisplayAffinity(h(hwnd), &raw mut aff) };
    ok != 0 && aff == WDA_EXCLUDEFROMCAPTURE
}

/// Milliseconds since the last keyboard/mouse input.
pub fn idle_ms() -> u32 {
    let mut lii = LASTINPUTINFO {
        cbSize: u32::try_from(std::mem::size_of::<LASTINPUTINFO>()).unwrap_or(8),
        dwTime: 0,
    };
    // SAFETY: `lii` is initialized with its size.
    let ok = unsafe { GetLastInputInfo(&raw mut lii) };
    if ok == 0 {
        return u32::MAX;
    }
    // SAFETY: no arguments.
    let now = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount() };
    now.wrapping_sub(lii.dwTime)
}

/// Cursor position in virtual-desktop pixels.
pub fn cursor() -> Option<(i32, i32)> {
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: valid out pointer.
    (unsafe { GetCursorPos(&raw mut p) } != 0).then_some((p.x, p.y))
}

/// Bring `hwnd` to the foreground with the documented legitimate path:
/// restore if minimized, attach our input queue to the current
/// foreground thread for the duration of the call, `SetForegroundWindow`,
/// then verify. Returns whether it is now the foreground window.
pub fn focus(hwnd: u64, restore_if_minimized: bool, maximize: bool) -> bool {
    use windows_sys::Win32::System::Threading::AttachThreadInput;
    let target = h(hwnd);
    // SAFETY: see module docs; AttachThreadInput is undone before return.
    unsafe {
        if restore_if_minimized && IsIconic(target) != 0 {
            ShowWindow(target, SW_RESTORE);
        }
        if maximize {
            ShowWindow(target, SW_MAXIMIZE);
        }
        let fg = GetForegroundWindow();
        let fg_thread = GetWindowThreadProcessId(fg, std::ptr::null_mut());
        let me = GetCurrentThreadId();
        let attached =
            fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, 1) != 0;
        BringWindowToTop(target);
        SetForegroundWindow(target);
        if attached {
            AttachThreadInput(me, fg_thread, 0);
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(60));
    foreground() == hwnd
}
