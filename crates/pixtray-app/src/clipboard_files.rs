//! Multi-format clipboard (H3): one `EmptyClipboard`, then every format
//! a paste target may want. The app that is pasted into picks its own
//! preferred format: image apps take `PNG`/`CF_DIB`, file managers and
//! mail clients take `CF_HDROP`, terminals and editors take
//! `CF_UNICODETEXT`. `arboard` exposes only one format at a time, hence
//! this small windows-sys module.

#![cfg(target_os = "windows")]
#![allow(unsafe_code)]

use std::path::Path;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatA, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;

/// Put one or more absolute file paths on the clipboard as `CF_HDROP`.
pub fn copy_files(paths: &[&Path]) -> Result<(), String> {
    set_all(&drop_data(paths)?, None, None, None)
}

/// Same as [`copy_files`] plus `CF_UNICODETEXT` carrying `text`, set
/// atomically so callers get the file drop *and* an agent-friendly text
/// reference on the same clipboard.
pub fn copy_file_and_text(paths: &[&Path], text: &str) -> Result<(), String> {
    set_all(&drop_data(paths)?, Some(text), None, None)
}

/// The one capture mode: image *and* file *and* path on the same
/// clipboard, so pasting into Discord lands the picture while pasting
/// into a terminal lands the path. `png` feeds the `PNG` format web
/// apps prefer; `frame` feeds `CF_DIB` for classic apps (Windows
/// synthesises `CF_BITMAP` from it).
pub fn copy_capture(
    frame: &pixtray_capture::Frame,
    png: &[u8],
    path: &Path,
    text: &str,
) -> Result<(), String> {
    let dib = dib_bytes(frame)?;
    set_all(&drop_data(&[path])?, Some(text), Some(&dib), Some(png))
}

/// `DROPFILES` header + the UTF-16 file list, double-NUL terminated.
fn drop_data(paths: &[&Path]) -> Result<Vec<u16>, String> {
    // DWORD pFiles, POINT pt, BOOL fNC, BOOL fWide = 20 bytes = 10 u16.
    let mut data: Vec<u16> = vec![0; 10];
    data[0] = 20; // pFiles offset
    data[8] = 1; // fWide
    for p in paths {
        let s = p.to_string_lossy();
        if s.contains('\0') {
            return Err("path contains NUL".into());
        }
        data.extend(s.encode_utf16());
        data.push(0);
    }
    data.push(0);
    Ok(data)
}

/// `CF_DIB` bytes for an RGBA frame: a 40-byte `BITMAPINFOHEADER`
/// (negative height = top-down rows) then BGRA pixels.
fn dib_bytes(frame: &pixtray_capture::Frame) -> Result<Vec<u8>, String> {
    let pixtray_capture::FrameData::Rgba8(px) = &frame.data else {
        return Err("clipboard image needs rgba8".into());
    };
    let w = i32::try_from(frame.w).map_err(|_| "frame too wide".to_string())?;
    let h = i32::try_from(frame.h).map_err(|_| "frame too tall".to_string())?;
    let mut dib = Vec::with_capacity(40 + px.len());
    dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
    dib.extend_from_slice(&w.to_le_bytes()); // biWidth
    dib.extend_from_slice(&(-h).to_le_bytes()); // biHeight < 0: top-down
    dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    dib.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
    dib.extend_from_slice(
        &u32::try_from(px.len())
            .map_err(|_| "frame too big".to_string())?
            .to_le_bytes(),
    ); // biSizeImage
    dib.extend_from_slice(&[0; 16]); // PelsPerMeter x2, biClrUsed, biClrImportant
    for p in px.chunks_exact(4) {
        dib.extend_from_slice(&[p[2], p[1], p[0], p[3]]); // RGBA -> BGRA
    }
    Ok(dib)
}

/// Move `data` into a global handle the clipboard then owns.
///
/// # Safety
/// Must run inside an open clipboard transaction.
unsafe fn put(fmt: u32, data: &[u8]) -> Result<(), String> {
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, data.len());
        if h.is_null() {
            return Err("GlobalAlloc failed".into());
        }
        let dst = GlobalLock(h).cast::<u8>();
        std::ptr::copy_nonoverlapping(data.as_ptr(), dst, data.len());
        let _ = GlobalUnlock(h);
        if SetClipboardData(fmt, h).is_null() {
            return Err("SetClipboardData failed".into());
        }
        Ok(())
    }
}

/// A `&[u16]` as its little-endian bytes (the clipboard is LE).
fn bytes(s: &[u16]) -> &[u8] {
    // SAFETY: plain data, two bytes per element.
    unsafe { std::slice::from_raw_parts(s.as_ptr().cast::<u8>(), std::mem::size_of_val(s)) }
}

/// One clipboard transaction: empty, then set each format in preference
/// order (image, file, text). Bytes are copied once into global handles
/// the clipboard then owns.
fn set_all(
    drop: &[u16],
    text: Option<&str>,
    dib: Option<&[u8]>,
    png: Option<&[u8]>,
) -> Result<(), String> {
    let text_w: Vec<u16> = text.map_or_else(Vec::new, |s| {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    });
    // Clipboard format id for "PNG" (what browsers and Electron apps
    // look for first); only registered when a PNG payload is given.
    let png_fmt = png.map_or(0, |_| unsafe {
        RegisterClipboardFormatA(c"PNG".as_ptr().cast())
    });

    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return Err("OpenClipboard failed".into());
        }
        EmptyClipboard();
        // Richest first: image, then the file, then plain text.
        let mut r = Ok(());
        if let (Some(png), Some(dib)) = (png, dib) {
            r = put(png_fmt, png).and_then(|()| put(CF_DIB, dib));
        }
        r = r.and_then(|()| put(CF_HDROP, bytes(drop)));
        if !text_w.is_empty() {
            r = r.and_then(|()| put(CF_UNICODETEXT, bytes(&text_w)));
        }
        CloseClipboard();
        r
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dib_has_top_down_bgra() {
        let frame = pixtray_capture::Frame {
            w: 2,
            h: 1,
            scale: 1.0,
            backend: "test",
            origin: (0, 0),
            timestamp: std::time::SystemTime::UNIX_EPOCH,
            hdr: false,
            data: pixtray_capture::FrameData::Rgba8(vec![10, 20, 30, 255, 40, 50, 60, 200]),
        };
        let dib = super::dib_bytes(&frame).expect("dib");
        assert_eq!(&dib[..4], &40u32.to_le_bytes());
        assert_eq!(&dib[8..12], &(-1i32).to_le_bytes()); // height, top-down
        assert_eq!(&dib[20..24], &(8u32).to_le_bytes()); // 2*1*4 bytes
        assert_eq!(&dib[40..], &[30, 20, 10, 255, 60, 50, 40, 200]);
    }
}
