//! Small Win32 UI helpers: yes/no confirmation, Save As dialog, system
//! theme. One audited `unsafe` island; every call is a plain Win32 API
//! with stack-owned, NUL-terminated buffers.

#![allow(unsafe_code)]

use std::path::PathBuf;

use windows_sys::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, MB_YESNOCANCEL,
    MessageBoxW,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Modal Yes/No question. Returns `true` on Yes. Default button is No so
/// a stray Enter never confirms.
pub fn confirm(title: &str, text: &str) -> bool {
    let (t, m) = (wide(title), wide(text));
    // SAFETY: both pointers are valid NUL-terminated UTF-16 buffers that
    // outlive the call; a null owner HWND is allowed.
    let r = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            m.as_ptr(),
            t.as_ptr(),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_TOPMOST | MB_SETFOREGROUND,
        )
    };
    r == IDYES
}

/// Three-way answer for permission prompts (S4/M4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// Allow for this MCP session (this IPC connection).
    Once,
    /// Allow and remember for this client.
    Always,
    /// Deny.
    Deny,
    /// Nobody answered in time (headless run, dialog missed).
    Timeout,
}

/// How long a permission prompt waits before giving up (issue #23): an
/// agent must get an answer, not a call that hangs until its own timeout.
pub const PROMPT_TIMEOUT_MS: u32 = 45_000;

#[link(name = "user32")]
unsafe extern "system" {
    /// `MessageBoxW` with a timeout; exported by user32 since Windows XP
    /// (not in the SDK headers). Returns 32000 when it times out.
    fn MessageBoxTimeoutW(
        hwnd: *mut core::ffi::c_void,
        text: *const u16,
        caption: *const u16,
        utype: u32,
        language: u16,
        timeout_ms: u32,
    ) -> i32;
}

const MB_TIMEDOUT: i32 = 32000;

/// Permission prompt: Yes = allow for this session, No = always for this client,
/// Cancel = deny. The text spells the mapping out because `MessageBoxW`
/// buttons cannot be relabelled. Default is Cancel (deny).
pub fn ask_permission(title: &str, text: &str) -> Answer {
    let body = crate::i18n::tf(
        "{}\n\nYes: allow for this session\nNo: always allow for this client\nCancel: deny\n\nNo answer within 45 s counts as a refusal.",
        &[&text],
    );
    let (t, m) = (wide(title), wide(&body));
    // SAFETY (timeout variant): same buffers and contract as MessageBoxW,
    // plus a language id (0 = default) and a timeout in milliseconds.
    let r = unsafe {
        MessageBoxTimeoutW(
            std::ptr::null_mut(),
            m.as_ptr(),
            t.as_ptr(),
            MB_YESNOCANCEL
                | MB_ICONQUESTION
                | windows_sys::Win32::UI::WindowsAndMessaging::MB_DEFBUTTON3
                | MB_TOPMOST
                | MB_SETFOREGROUND,
            0,
            PROMPT_TIMEOUT_MS,
        )
    };
    match r {
        MB_TIMEDOUT => Answer::Timeout,
        IDYES => Answer::Once,
        windows_sys::Win32::UI::WindowsAndMessaging::IDNO => Answer::Always,
        _ => Answer::Deny,
    }
}

/// "Save As" dialog. `default_name` pre-fills the file name; returns the
/// chosen path or `None` on cancel.
pub fn save_as(default_name: &str, initial_dir: Option<&std::path::Path>) -> Option<PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetSaveFileNameW, OFN_EXPLORER, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST,
        OPENFILENAMEW,
    };
    let mut file = [0u16; 1024];
    for (i, c) in default_name.encode_utf16().take(1000).enumerate() {
        file[i] = c;
    }
    let filter: Vec<u16> = "PNG\0*.png\0JPEG\0*.jpg;*.jpeg\0WebP\0*.webp\0\0"
        .encode_utf16()
        .collect();
    let def_ext = wide("png");
    let dir = initial_dir.map(|d| wide(&d.display().to_string()));
    // SAFETY: OPENFILENAMEW is a plain C struct; all-zero is a valid
    // initial state. Every pointer stored in it references a local buffer
    // that lives until after GetSaveFileNameW returns.
    let ok = unsafe {
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = u32::try_from(std::mem::size_of::<OPENFILENAMEW>()).unwrap_or(0);
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = file.as_mut_ptr();
        ofn.nMaxFile = u32::try_from(file.len()).unwrap_or(0);
        ofn.lpstrDefExt = def_ext.as_ptr();
        if let Some(d) = &dir {
            ofn.lpstrInitialDir = d.as_ptr();
        }
        ofn.Flags = OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
        GetSaveFileNameW(&raw mut ofn)
    };
    if ok == 0 {
        return None;
    }
    let len = file.iter().position(|&c| c == 0).unwrap_or(file.len());
    Some(PathBuf::from(String::from_utf16_lossy(&file[..len])))
}

/// The configured theme resolved to light (`light`, or `system` while
/// Windows apps use the light mode).
#[must_use]
pub fn light_theme_setting() -> bool {
    let theme = pixtray_store::default_root()
        .ok()
        .and_then(|r| pixtray_core::ConfigHandle::open(r.join("config.toml")).ok())
        .map_or_else(|| "system".to_string(), |(c, _)| c.get().general.theme);
    match theme.as_str() {
        "light" => true,
        "dark" => false,
        _ => system_light_theme(),
    }
}

/// `true` when Windows apps use the light theme (A9: editor follows it).
pub fn system_light_theme() -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let val = wide("AppsUseLightTheme");
    let mut data: u32 = 1;
    let mut size = u32::try_from(std::mem::size_of::<u32>()).unwrap_or(4);
    // SAFETY: key/value names are NUL-terminated; `data` is a valid u32
    // out-buffer and `size` holds its byte length.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut data).cast(),
            &raw mut size,
        )
    };
    r != 0 || data != 0
}

const KEYBOARD_KEY: &str = r"Control Panel\Keyboard";
const SNIPPING_VALUE: &str = "PrintScreenKeyForSnippingEnabled";

/// Windows 11 "Use the Print Screen key to open screen capture": when on,
/// the Snipping Tool takes the key before `PixTray` (U2).
pub fn print_screen_opens_snipping() -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let key = wide(KEYBOARD_KEY);
    let val = wide(SNIPPING_VALUE);
    let mut data: u32 = 0;
    let mut size = u32::try_from(std::mem::size_of::<u32>()).unwrap_or(4);
    // SAFETY: key/value names are NUL-terminated; `data` is a valid u32
    // out-buffer and `size` holds its byte length.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut data).cast(),
            &raw mut size,
        )
    };
    r == 0 && data != 0
}

/// Give Print Screen back to apps (per-user setting, same switch as
/// Windows Settings > Accessibility > Keyboard).
pub fn set_print_screen_opens_snipping(on: bool) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_DWORD, RegSetKeyValueW};
    let key = wide(KEYBOARD_KEY);
    let name = wide(SNIPPING_VALUE);
    let data: u32 = u32::from(on);
    // SAFETY: NUL-terminated key/name; `data` is a live u32 of 4 bytes.
    let r = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            REG_DWORD,
            (&raw const data).cast(),
            4,
        )
    };
    if r == 0 {
        Ok(())
    } else {
        Err(format!("registry error {r}"))
    }
}

/// Is there a `PixTray` value under the per-user `Run` key (set by the
/// app or by the installer)?
pub fn autostart_enabled() -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let name = wide("PixTray");
    // SAFETY: NUL-terminated key/name; null data pointer = existence probe.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    r == 0
}

/// Start with Windows (U1): add or remove `PixTray` under the per-user
/// `Run` key, pointing at `exe` (quoted).
pub fn set_autostart(enabled: bool, exe: &std::path::Path) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW,
    };
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let name = wide("PixTray");
    let r = if enabled {
        let val = wide(&format!("\"{}\"", exe.display()));
        let bytes = u32::try_from(val.len() * 2).map_err(|e| e.to_string())?;
        // SAFETY: NUL-terminated key/name; `val` is a NUL-terminated UTF-16
        // buffer whose byte length (terminator included) is `bytes`.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                val.as_ptr().cast(),
                bytes,
            )
        }
    } else {
        // SAFETY: NUL-terminated key/name.
        let r = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
        // ERROR_FILE_NOT_FOUND: already absent.
        if r == 2 { 0 } else { r }
    };
    if r == 0 {
        Ok(())
    } else {
        Err(format!("registry error {r}"))
    }
}
