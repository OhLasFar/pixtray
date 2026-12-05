//! Screen-area grabber: one `BitBlt` from the screen DC into a reused
//! top-down 32-bit DIB per frame (a few ms at 1080p), cursor drawn on top.
//! Windows marked `WDA_EXCLUDEFROMCAPTURE` (the recording frame and its
//! controls) never appear.
//!
//! SAFETY (whole module): GDI handles are created in `new`, used only on
//! the recorder thread and released once in `Drop`; `bits` points at the
//! DIB's `w*h*4` bytes for the grabber's lifetime.

#![allow(unsafe_code, clippy::cast_possible_wrap, clippy::cast_sign_loss)]

use std::ffi::c_void;

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP, HDC, HGDIOBJ, ReleaseDC, SRCCOPY,
    SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, DI_NORMAL, DrawIconEx, GetCursorInfo, GetIconInfo, HICON, ICONINFO,
};

use crate::{Area, Error, Result};

pub struct Grabber {
    area: Area,
    screen: HDC,
    mem: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    len: usize,
    cursor: bool,
}

impl Grabber {
    pub fn new(area: Area) -> Result<Self> {
        Self::with(area, true, true)
    }

    /// `even`: round the size down to even numbers (H.264); `cursor`:
    /// draw the mouse pointer in.
    pub fn with(area: Area, even: bool, cursor: bool) -> Result<Self> {
        let (w, h) = if even {
            ((area.w & !1).max(2), (area.h & !1).max(2))
        } else {
            (area.w.max(1), area.h.max(1))
        };
        let area = Area { w, h, ..area };
        // SAFETY: see module docs.
        unsafe {
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader.biSize =
                u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).unwrap_or(40);
            bmi.bmiHeader.biWidth = w as i32;
            bmi.bmiHeader.biHeight = -(h as i32);
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB.0;
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(
                Some(mem),
                &raw const bmi,
                DIB_RGB_COLORS,
                &raw mut bits,
                None,
                0,
            )
            .map_err(|e| Error::Grab(e.to_string()))?;
            if bits.is_null() {
                let _ = DeleteDC(mem);
                ReleaseDC(None, screen);
                return Err(Error::Grab("no DIB memory".into()));
            }
            let old = SelectObject(mem, bmp.into());
            Ok(Self {
                area,
                screen,
                mem,
                bmp,
                old,
                bits: bits.cast(),
                len: (w * h * 4) as usize,
                cursor,
            })
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.area.w, self.area.h)
    }

    /// Grab one frame; returns top-down BGRA (alpha undefined).
    pub fn grab(&mut self) -> Result<&[u8]> {
        let a = self.area;
        // SAFETY: see module docs.
        unsafe {
            BitBlt(
                self.mem,
                0,
                0,
                a.w as i32,
                a.h as i32,
                Some(self.screen),
                a.x,
                a.y,
                SRCCOPY,
            )
            .map_err(|e| Error::Grab(e.to_string()))?;
            let mut ci = CURSORINFO {
                cbSize: u32::try_from(std::mem::size_of::<CURSORINFO>()).unwrap_or(24),
                ..Default::default()
            };
            if self.cursor && GetCursorInfo(&raw mut ci).is_ok() && ci.flags == CURSOR_SHOWING {
                let icon = HICON(ci.hCursor.0);
                let mut ii = ICONINFO::default();
                if GetIconInfo(icon, &raw mut ii).is_ok() {
                    let (hx, hy) = (ii.xHotspot as i32, ii.yHotspot as i32);
                    if !ii.hbmMask.is_invalid() {
                        let _ = DeleteObject(ii.hbmMask.into());
                    }
                    if !ii.hbmColor.is_invalid() {
                        let _ = DeleteObject(ii.hbmColor.into());
                    }
                    let _ = DrawIconEx(
                        self.mem,
                        ci.ptScreenPos.x - a.x - hx,
                        ci.ptScreenPos.y - a.y - hy,
                        icon,
                        0,
                        0,
                        0,
                        None,
                        DI_NORMAL,
                    );
                }
            }
            Ok(std::slice::from_raw_parts(self.bits, self.len))
        }
    }
}

impl Drop for Grabber {
    fn drop(&mut self) {
        // SAFETY: handles from `new`, released exactly once.
        unsafe {
            SelectObject(self.mem, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.mem);
            ReleaseDC(None, self.screen);
        }
    }
}
