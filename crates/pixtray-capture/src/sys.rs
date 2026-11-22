//! OS bits for the capture crate (C1).

/// Declare `PerMonitorV2` awareness so coordinates are physical pixels
/// (required by the documented coordinate space). The exe manifest also
/// declares it (winresource in `pixtray-cli`); this call is the
/// belt-and-braces for embedding contexts/tests.
#[cfg(target_os = "windows")]
#[allow(unsafe_code)] // SAFETY: single-call, no pointers; idempotent per process.
pub fn ensure_dpi_awareness() {
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };
    // Ignore failures: already-aware processes get a no-op, and the worst
    // case is Windows-level DPI virtualization, not unsafety.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Non-Windows: nothing to do; the compositor reports physical pixels.
#[cfg(not(target_os = "windows"))]
pub fn ensure_dpi_awareness() {}
