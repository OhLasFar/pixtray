//! `CF_HDROP` file clipboard (H3): copying the capture *file* so
//! pasting into Explorer/Outlook drops a real file. `arboard` does not
//! expose HDROP, hence this small windows-sys module.

#![cfg(target_os = "windows")]
#![allow(unsafe_code)]

use std::path::Path;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};

const CF_HDROP: u32 = 15;
const CF_UNICODETEXT: u32 = 13;

/// Put one or more absolute file paths on the clipboard as `CF_HDROP`.
pub fn copy_files(paths: &[&Path]) -> Result<(), String> {
    set_all(paths, None)
}

/// Same as [`copy_files`] plus `CF_UNICODETEXT` carrying `text`, set
/// atomically so callers get the file drop *and* an agent-friendly text
/// reference on the same clipboard.
pub fn copy_file_and_text(paths: &[&Path], text: &str) -> Result<(), String> {
    set_all(paths, Some(text))
}

fn set_all(paths: &[&Path], text: Option<&str>) -> Result<(), String> {
    // DROPFILES header: DWORD pFiles, POINT pt, BOOL fNC, BOOL fWide
    // = 20 bytes = 10 u16 slots; the file list follows, double-NUL end.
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
    let text_w: Vec<u16> = text.map_or_else(Vec::new, |s| {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    });

    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return Err("OpenClipboard failed".into());
        }
        EmptyClipboard();
        let h = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2);
        if h.is_null() {
            CloseClipboard();
            return Err("GlobalAlloc failed".into());
        }
        let dst = GlobalLock(h).cast::<u16>();
        std::ptr::copy_nonoverlapping(data.as_ptr(), dst, data.len());
        let _ = GlobalUnlock(h);
        if SetClipboardData(CF_HDROP, h).is_null() {
            CloseClipboard();
            return Err("SetClipboardData failed".into());
        }
        if !text_w.is_empty() {
            let ht = GlobalAlloc(GMEM_MOVEABLE, text_w.len() * 2);
            if !ht.is_null() {
                let dt = GlobalLock(ht).cast::<u16>();
                std::ptr::copy_nonoverlapping(text_w.as_ptr(), dt, text_w.len());
                let _ = GlobalUnlock(ht);
                let _ = SetClipboardData(CF_UNICODETEXT, ht);
            }
        }
        CloseClipboard();
    }
    Ok(())
}
