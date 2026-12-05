//! Shared capture data types (C1).
//!
//! Coordinate system: the **virtual desktop** is one rectangle in physical
//! pixels whose origin is the primary display's top-left. Secondary
//! displays can have negative coordinates (a display to the left of the
//! primary is `x < 0`). Every [`Display`] carries both `bounds_physical`
//! and `bounds_logical` (`physical / scale`); callers choose. Fractional
//! logical values round toward -inf like Windows' own conversions.

use std::time::SystemTime;

/// Physical-pixel rectangle, exclusive right/bottom like `Win32`'s `RECT`.
/// Ported from `ZoneLock` `rect.rs` (GPL-3.0, same author).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct Rect {
    /// Left edge (can be negative on multi-display setups).
    pub left: i32,
    /// Top edge.
    pub top: i32,
    /// Right edge, exclusive.
    pub right: i32,
    /// Bottom edge, exclusive.
    pub bottom: i32,
}

impl Rect {
    /// All-zero rectangle.
    pub const ZERO: Rect = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };

    /// Build from edges.
    #[must_use]
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Width in pixels.
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    /// Height in pixels.
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    /// Degenerate or inverted rectangle.
    pub fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }

    /// Centre point.
    pub fn center(&self) -> (i32, i32) {
        (self.left + self.width() / 2, self.top + self.height() / 2)
    }

    /// Point inside the rect (exclusive right/bottom).
    pub fn contains_point(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    /// Largest overlap with `other`, if any.
    pub fn intersection(&self, other: &Rect) -> Option<Rect> {
        let r = Rect::new(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        );
        (!r.is_empty()).then_some(r)
    }

    /// Smallest rect covering both.
    #[must_use]
    pub fn union(&self, other: &Rect) -> Rect {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        Rect::new(
            self.left.min(other.left),
            self.top.min(other.top),
            self.right.max(other.right),
            self.bottom.max(other.bottom),
        )
    }

    /// Physical -> logical using a DPI `scale` (1.0 = 96 DPI).
    /// Negative coordinates divide toward -inf like Windows.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)] // display bounds are far inside i32
    pub fn to_logical(&self, scale: f64) -> Rect {
        let c = |v: i32| (f64::from(v) / scale).floor() as i32;
        Rect::new(c(self.left), c(self.top), c(self.right), c(self.bottom))
    }

    /// Logical -> physical.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)] // display bounds are far inside i32
    pub fn to_physical(&self, scale: f64) -> Rect {
        let c = |v: i32| (f64::from(v) * scale).round() as i32;
        Rect::new(c(self.left), c(self.top), c(self.right), c(self.bottom))
    }
}

/// Stable-ish display identifier (backend-defined; on Windows the GDI
/// device name `\\.\DISPLAYn` for now, `EDID` `hw_id` in a later pass - the
/// `ZoneLock` port in F7 lists why names alone are flaky).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Display {
    /// Backend id (`\\.\DISPLAY1` on Windows today).
    pub id: String,
    /// Human name from the driver/EDID when known.
    pub name: String,
    /// Windows primary display.
    pub primary: bool,
    /// Bounds in the virtual desktop, physical pixels.
    pub bounds_physical: Rect,
    /// Same bounds in logical (DPI-scaled) units.
    pub bounds_logical: Rect,
    /// DPI scale factor (1.0, 1.25, 1.5, 2.0).
    pub scale: f64,
    /// Refresh rate in Hz when reported.
    pub refresh_hz: Option<f64>,
    /// HDR (advanced colour) turned on for this display.
    pub hdr: bool,
    /// Display rotation in degrees (0, 90, 180, 270).
    pub rotation: u16,
    /// A virtual display (Parsec, RDP, streaming) - never the default
    /// capture target.
    pub virtual_display: bool,
}

/// Stable-ish window identifier (HWND value as an integer on Windows).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct WindowInfo {
    /// OS handle (HWND on Windows).
    pub hwnd: u64,
    /// Window title.
    pub title: String,
    /// Owning process executable name (`Code.exe`).
    pub process: String,
    /// Owning process id.
    pub pid: u32,
    /// Visible bounds in virtual-desktop physical pixels (DWM frame
    /// bounds where available).
    pub bounds: Rect,
    /// Minimized state (WGC cannot capture those).
    pub minimized: bool,
    /// Maximized state.
    pub maximized: bool,
    /// Z-order index among top-level windows (0 = topmost), `EnumWindows`
    /// order on Windows.
    pub z_order: u32,
    /// Display the window mostly sits on, when resolved.
    pub display_id: Option<String>,
}

/// What a capture targets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureTarget {
    /// Rectangle in virtual-desktop physical pixels.
    Region(Rect),
    /// One window by handle.
    Window(u64),
    /// One display by id.
    Display(String),
    /// The whole virtual desktop composited into one image.
    VirtualDesktop,
}

/// Per-capture options.
#[derive(Debug, Clone, Default)]
pub struct CaptureOpts {
    /// Draw the cursor into the frame (WGC `IsCursorCaptureEnabled`).
    pub cursor: bool,
    /// Window captures: crop to the client area only (no title bar,
    /// no border, no rounded-corner margin). Default keeps the DWM
    /// extended frame bounds.
    pub client_area: bool,
}

/// Pixel payload of a captured frame.
#[derive(Debug, Clone)]
pub enum FrameData {
    /// 8-bit RGBA, tightly packed, `w * h * 4` bytes.
    Rgba8(Vec<u8>),
    /// 16-bit float (HDR path, v1); stored as raw bytes.
    F16(Vec<u8>),
}

/// One captured frame in physical pixels.
#[derive(Debug, Clone)]
pub struct Frame {
    /// Pixel data.
    pub data: FrameData,
    /// Width in physical pixels.
    pub w: u32,
    /// Height in physical pixels.
    pub h: u32,
    /// DPI scale of the source display (1.0 = 96 DPI).
    pub scale: f64,
    /// Top-left corner in virtual-desktop physical pixels.
    pub origin: (i32, i32),
    /// Capture time.
    pub timestamp: SystemTime,
    /// Which backend produced it (`xcap`, `wgc`, `dxgi`, `gdi`).
    pub backend: &'static str,
    /// Taken from an HDR (advanced colour) display and tone mapped to
    /// 8-bit sRGB (C8).
    pub hdr: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_physical_roundtrip_at_150_percent() {
        // A display at 150%: 1920x1080 physical = 1280x720 logical.
        let phys = Rect::new(-1920, 0, 0, 1080); // secondary left of primary
        let log = phys.to_logical(1.5);
        assert_eq!(log, Rect::new(-1280, 0, 0, 720));
        assert_eq!(log.to_physical(1.5), phys);
    }

    #[test]
    fn negative_coordinates_survive() {
        let phys = Rect::new(-500, -300, -100, -50);
        let log = phys.to_logical(2.0);
        assert_eq!(log, Rect::new(-250, -150, -50, -25));
    }

    #[test]
    fn union_and_intersection() {
        let a = Rect::new(0, 0, 100, 100);
        let b = Rect::new(50, 50, 200, 200);
        assert_eq!(a.intersection(&b), Some(Rect::new(50, 50, 100, 100)));
        assert_eq!(a.union(&b), Rect::new(0, 0, 200, 200));
        assert_eq!(a.intersection(&Rect::new(300, 300, 400, 400)), None);
    }
}
