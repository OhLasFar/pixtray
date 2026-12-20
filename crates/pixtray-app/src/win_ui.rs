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

/// A permission prompt (#25): what is asked, and buttons that say what
/// they do instead of Yes / No.
pub struct Prompt<'a> {
    /// Window title.
    pub title: &'a str,
    /// What the agent wants, in one or two sentences.
    pub text: &'a str,
    /// Button that allows it for this session, e.g. "Record this area".
    pub allow: &'a str,
    /// Button that always allows it, with its scope, e.g. "Always let
    /// this agent record".
    pub always: &'a str,
}

/// Ask the user. Default answer: deny; no answer in 45 s: timeout.
/// First choice: `PixTray`'s own styled prompt (`pixtray consent`); without
/// `WebView2` (or outside the real app), the Windows task dialog, then a
/// message box.
pub fn ask_permission(p: &Prompt<'_>) -> Answer {
    web_prompt(p)
        .or_else(|| task_dialog(p))
        .unwrap_or_else(|| ask_with_message_box(p.title, p.text))
}

/// Run `pixtray consent` and wait for its answer. `None` when it cannot
/// run or gives no answer (the caller falls back).
fn web_prompt(p: &Prompt<'_>) -> Option<Answer> {
    use std::io::{Read as _, Write as _};
    let exe = std::env::current_exe().ok()?;
    let is_app = exe
        .file_stem()
        .is_some_and(|s| s.eq_ignore_ascii_case("pixtray"));
    if !is_app || !crate::webhost::runtime_available() {
        return None;
    }
    let ask = crate::consent_ui::Ask {
        title: p.title.to_string(),
        text: p.text.to_string(),
        allow: p.allow.to_string(),
        always: p.always.to_string(),
        seconds: PROMPT_TIMEOUT_MS / 1000,
    };
    let mut child = std::process::Command::new(&exe)
        .arg("consent")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    {
        let mut stdin = child.stdin.take()?;
        let _ = stdin.write_all(serde_json::to_string(&ask).ok()?.as_bytes());
    }
    // The page answers `timeout` itself; this is the backstop.
    let deadline = std::time::Instant::now()
        + std::time::Duration::from_millis(u64::from(PROMPT_TIMEOUT_MS) + 8_000);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Some(Answer::Timeout);
            }
        }
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    let v: serde_json::Value = out
        .lines()
        .rev()
        .find_map(|l| serde_json::from_str(l).ok())?;
    Some(match v.get("answer").and_then(serde_json::Value::as_str)? {
        "once" => Answer::Once,
        "always" => Answer::Always,
        "timeout" => Answer::Timeout,
        _ => Answer::Deny,
    })
}

/// Put a window on top and give it the focus (prompts).
pub fn bring_to_front(hwnd: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetWindowPos,
    };
    let h = hwnd as windows_sys::Win32::Foundation::HWND;
    // SAFETY: plain calls on a window handle; a stale handle just fails.
    unsafe {
        SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        SetForegroundWindow(h);
    }
}

const ID_ALLOW: i32 = 1001;
const ID_ALWAYS: i32 = 1002;
const ID_DENY: i32 = 1003;

/// State shared with the task dialog callback.
struct PromptState {
    timed_out: std::cell::Cell<bool>,
}

unsafe extern "system" fn prompt_callback(
    hwnd: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    wparam: usize,
    _lparam: isize,
    data: isize,
) -> i32 {
    use windows_sys::Win32::UI::Controls::{TDM_CLICK_BUTTON, TDN_CREATED, TDN_TIMER};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_TOPMOST, IsIconic, SW_RESTORE, SW_SHOWNORMAL, SWP_NOMOVE, SWP_NOSIZE, SendMessageW,
        SetForegroundWindow, SetWindowPos, ShowWindow,
    };
    // SAFETY: `data` is the address of the `PromptState` that outlives the
    // `TaskDialogIndirect` call running this callback; `hwnd` is the live
    // dialog window Windows passes in.
    unsafe {
        if msg == TDN_CREATED as u32 {
            // Visible and on top whatever the app was started with: a
            // prompt nobody sees can only time out.
            ShowWindow(hwnd, SW_SHOWNORMAL);
            SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            SetForegroundWindow(hwnd);
        } else if msg == TDN_TIMER as u32 && IsIconic(hwnd) != 0 {
            // Started minimized (the app's start-up show state applies to
            // its first window): bring the prompt back up.
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
        }
        if msg == TDN_TIMER as u32 && wparam >= PROMPT_TIMEOUT_MS as usize {
            if let Some(st) = (data as *const PromptState).as_ref() {
                st.timed_out.set(true);
            }
            SendMessageW(hwnd, TDM_CLICK_BUTTON as u32, ID_DENY as usize, 0);
        }
    }
    0
}

/// The Windows task dialog with labelled buttons. `None` when it is not
/// available (no common controls 6 in this process, e.g. test runs): the
/// caller falls back to a message box.
fn task_dialog(p: &Prompt<'_>) -> Option<Answer> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows_sys::Win32::UI::Controls::{
        TASKDIALOG_BUTTON, TASKDIALOGCONFIG, TD_INFORMATION_ICON, TDF_ALLOW_DIALOG_CANCELLATION,
        TDF_CALLBACK_TIMER, TDF_USE_COMMAND_LINKS,
    };
    type TaskDialogIndirect =
        unsafe extern "system" fn(*const TASKDIALOGCONFIG, *mut i32, *mut i32, *mut i32) -> i32;
    let lib = wide("comctl32.dll");
    let footer = crate::i18n::t(
        "No answer within 45 s counts as a refusal. Undo “Always” in PixTray > Agents > Permanent permissions; Ctrl+Alt+Shift+K turns every agent off.",
    );
    let (title, text, allow, always, deny, footer) = (
        wide(p.title),
        wide(p.text),
        wide(p.allow),
        wide(p.always),
        wide(crate::i18n::t("Deny")),
        wide(footer),
    );
    let buttons = [
        TASKDIALOG_BUTTON {
            nButtonID: ID_ALLOW,
            pszButtonText: allow.as_ptr(),
        },
        TASKDIALOG_BUTTON {
            nButtonID: ID_ALWAYS,
            pszButtonText: always.as_ptr(),
        },
        TASKDIALOG_BUTTON {
            nButtonID: ID_DENY,
            pszButtonText: deny.as_ptr(),
        },
    ];
    let state = PromptState {
        timed_out: std::cell::Cell::new(false),
    };
    // SAFETY: `TaskDialogIndirect` is looked up by name in comctl32 and
    // only called when found (version 6); every pointer in the config
    // points at a local buffer or array that outlives the modal call; the
    // callback data is `&state`, alive for the whole call.
    unsafe {
        let module = LoadLibraryW(lib.as_ptr());
        if module.is_null() {
            return None;
        }
        let f = GetProcAddress(module, c"TaskDialogIndirect".as_ptr().cast())?;
        let f: TaskDialogIndirect = std::mem::transmute(f);
        let mut cfg: TASKDIALOGCONFIG = std::mem::zeroed();
        cfg.cbSize = u32::try_from(std::mem::size_of::<TASKDIALOGCONFIG>()).unwrap_or(0);
        cfg.dwFlags = TDF_USE_COMMAND_LINKS | TDF_CALLBACK_TIMER | TDF_ALLOW_DIALOG_CANCELLATION;
        cfg.pszWindowTitle = title.as_ptr();
        cfg.Anonymous1.pszMainIcon = TD_INFORMATION_ICON;
        cfg.pszMainInstruction = text.as_ptr();
        cfg.cButtons = 3;
        cfg.pButtons = buttons.as_ptr();
        cfg.nDefaultButton = ID_DENY;
        cfg.pszFooter = footer.as_ptr();
        cfg.pfCallback = Some(prompt_callback);
        cfg.lpCallbackData = &raw const state as isize;
        let mut pressed = 0i32;
        if f(
            &raw const cfg,
            &raw mut pressed,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ) != 0
        {
            return None;
        }
        Some(if state.timed_out.get() {
            Answer::Timeout
        } else {
            match pressed {
                ID_ALLOW => Answer::Once,
                ID_ALWAYS => Answer::Always,
                _ => Answer::Deny,
            }
        })
    }
}

/// Fallback prompt (no task dialog): Yes = allow for this session, No =
/// always for this client, Cancel = deny. The text spells the mapping out
/// because `MessageBoxW` buttons cannot be relabelled. Default: Cancel.
fn ask_with_message_box(title: &str, text: &str) -> Answer {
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
    run_key_enabled("PixTray")
}

/// Is `name` set under the per-user `Run` key? Shared with the add-ons
/// page, which toggles `PixPilot`'s entry the same way.
pub fn run_key_enabled(name: &str) -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let name = wide(name);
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
    set_run_key("PixTray", enabled, exe)
}

/// Add or remove `name` under the per-user `Run` key, pointing at `exe`
/// (quoted). Used for `PixTray` and for the `PixPilot` card's autostart
/// toggle on the add-ons page.
pub fn set_run_key(name: &str, enabled: bool, exe: &std::path::Path) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW,
    };
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let name = wide(name);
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
