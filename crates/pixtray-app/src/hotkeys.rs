//! Global hotkeys and clipboard handoff (H1-H4).
//!
//! Two distinct shortcuts (spec): `capture_copy_image` runs the region
//! overlay and puts the PNG **image** on the clipboard;
//! `capture_copy_path` runs the same flow, exports the file and puts
//! the **path** on the clipboard for agents. Bindings come from
//! `config.toml` (`PrintScreen` / `Ctrl+PrintScreen` by default).

#[cfg(target_os = "windows")]
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
#[cfg(target_os = "windows")]
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use pixtray_capture::Frame;

/// Parse `Ctrl+Shift+F10`-style strings from the config.
#[must_use]
#[cfg(target_os = "windows")]
pub fn parse(s: &str) -> Option<HotKey> {
    let mut mods = Modifiers::empty();
    let mut code = None;
    for part in s.split('+').map(str::trim) {
        code = match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => {
                mods |= Modifiers::CONTROL;
                continue;
            }
            "shift" => {
                mods |= Modifiers::SHIFT;
                continue;
            }
            "alt" => {
                mods |= Modifiers::ALT;
                continue;
            }
            "win" | "super" | "meta" => {
                mods |= Modifiers::SUPER;
                continue;
            }
            name => Some(key_code(name)?),
        };
    }
    code.map(|c| HotKey::new(Some(mods).filter(|m| !m.is_empty()), c))
}

#[allow(clippy::too_many_lines)]
#[cfg(target_os = "windows")]
fn key_code(name: &str) -> Option<Code> {
    Some(match name {
        "printscreen" => Code::PrintScreen,
        "insert" => Code::Insert,
        "delete" => Code::Delete,
        "home" => Code::Home,
        "end" => Code::End,
        "pageup" => Code::PageUp,
        "pagedown" => Code::PageDown,
        "space" => Code::Space,
        "enter" | "return" => Code::Enter,
        "tab" => Code::Tab,
        "backspace" => Code::Backspace,
        "escape" | "esc" => Code::Escape,
        "up" => Code::ArrowUp,
        "down" => Code::ArrowDown,
        "left" => Code::ArrowLeft,
        "right" => Code::ArrowRight,
        "0" => Code::Digit0,
        "1" => Code::Digit1,
        "2" => Code::Digit2,
        "3" => Code::Digit3,
        "4" => Code::Digit4,
        "5" => Code::Digit5,
        "6" => Code::Digit6,
        "7" => Code::Digit7,
        "8" => Code::Digit8,
        "9" => Code::Digit9,
        n if n.len() == 1 => {
            let c = n.chars().next()?.to_ascii_uppercase();
            match c {
                'A' => Code::KeyA,
                'B' => Code::KeyB,
                'C' => Code::KeyC,
                'D' => Code::KeyD,
                'E' => Code::KeyE,
                'F' => Code::KeyF,
                'G' => Code::KeyG,
                'H' => Code::KeyH,
                'I' => Code::KeyI,
                'J' => Code::KeyJ,
                'K' => Code::KeyK,
                'L' => Code::KeyL,
                'M' => Code::KeyM,
                'N' => Code::KeyN,
                'O' => Code::KeyO,
                'P' => Code::KeyP,
                'Q' => Code::KeyQ,
                'R' => Code::KeyR,
                'S' => Code::KeyS,
                'T' => Code::KeyT,
                'U' => Code::KeyU,
                'V' => Code::KeyV,
                'W' => Code::KeyW,
                'X' => Code::KeyX,
                'Y' => Code::KeyY,
                'Z' => Code::KeyZ,
                _ => return None,
            }
        }
        n if n.starts_with('f') && n.len() <= 3 => {
            let num: u32 = n[1..].parse().ok()?;
            match num {
                1 => Code::F1,
                2 => Code::F2,
                3 => Code::F3,
                4 => Code::F4,
                5 => Code::F5,
                6 => Code::F6,
                7 => Code::F7,
                8 => Code::F8,
                9 => Code::F9,
                10 => Code::F10,
                11 => Code::F11,
                12 => Code::F12,
                _ => return None,
            }
        }
        _ => return None,
    })
}

/// Clipboard modes driven by the two shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(target_os = "windows")]
pub enum ClipMode {
    /// PNG image pixels on the clipboard (humans paste into chats).
    Image,
    /// Exported file path on the clipboard (agent handoff).
    Path,
}

/// Copy a captured frame to the clipboard as image pixels.
#[cfg(target_os = "windows")]
pub fn copy_image(frame: &Frame) -> Result<(), String> {
    let pixtray_capture::FrameData::Rgba8(px) = &frame.data else {
        return Err("clipboard image needs rgba8".into());
    };
    let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    cb.set_image(arboard::ImageData {
        width: frame.w as usize,
        height: frame.h as usize,
        bytes: std::borrow::Cow::Borrowed(px.as_slice()),
    })
    .map_err(|e| e.to_string())
}

/// Agent reference formats (H4): how a capture path lands on the
/// clipboard for agents and scripts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RefFormat {
    /// Plain absolute path (default).
    #[default]
    Path,
    /// `@path` prefix used by some agents.
    AtPath,
    /// `file:///C:/...` URI.
    FileUri,
    /// `![](path)` Markdown image.
    Markdown,
    /// `/mnt/c/...` for WSL agents.
    Wsl,
}

impl RefFormat {
    /// Parse a config/CLI value; unknown values fall back to `Path`.
    #[must_use]
    pub fn parse(s: &str) -> Self {
        match s {
            "at" | "atpath" => Self::AtPath,
            "uri" | "fileuri" => Self::FileUri,
            "md" | "markdown" => Self::Markdown,
            "wsl" => Self::Wsl,
            _ => Self::Path,
        }
    }
}

/// Render `path` as an agent reference.
#[must_use]
pub fn format_ref(path: &std::path::Path, fmt: RefFormat) -> String {
    let s = path.display().to_string();
    match fmt {
        RefFormat::Path => s,
        RefFormat::AtPath => format!("@{s}"),
        RefFormat::FileUri => format!("file:///{}", s.replace('\\', "/")),
        RefFormat::Markdown => format!("![]({s})"),
        RefFormat::Wsl => {
            // C:\foo\bar -> /mnt/c/foo/bar
            let fwd = s.replace('\\', "/");
            let drive = fwd.chars().next().unwrap_or('c').to_ascii_lowercase();
            let rest = fwd.get(2..).unwrap_or("");
            format!("/mnt/{drive}{rest}")
        }
    }
}

/// Windows toast when the tray module exists, log line elsewhere.
fn toast(title: &str, text: &str) {
    #[cfg(target_os = "windows")]
    crate::tray::notify(title, text);
    #[cfg(not(target_os = "windows"))]
    tracing::info!(title, "{text}");
}

/// Success toast, skipped when the tray launched us: it shows its own
/// clickable one (`PIXTRAY_NO_TOAST`). Errors always use [`toast`].
fn toast_ok(text: &str) {
    if std::env::var_os("PIXTRAY_NO_TOAST").is_none() {
        toast("PixTray", text);
    }
}

/// Copy an exported path to the clipboard as text.
#[cfg(target_os = "windows")]
pub fn copy_path(path: &std::path::Path, fmt: RefFormat) -> Result<(), String> {
    let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    cb.set_text(format_ref(path, fmt))
        .map_err(|e| e.to_string())
}

/// Named post-capture profiles (H2). `Annoter` routes to the
/// annotation editor (A* section; opens the file meanwhile).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Profile {
    /// Pick `Agent` or `Amis` from the app you came from (see
    /// [`Profile::resolve`]). Never reaches [`run_profile`] unresolved.
    Auto,
    /// Copy the image: share-friendly default.
    #[default]
    Amis,
    /// Copy the file + agent text reference.
    Agent,
    /// Send the capture to the annotation editor.
    Annoter,
}

impl Profile {
    /// Parse a config/menu value; unknown values fall back to `Amis`.
    #[must_use]
    pub fn parse(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "auto" => Self::Auto,
            "agent" => Self::Agent,
            "annoter" | "annotate" => Self::Annoter,
            _ => Self::Amis,
        }
    }

    /// Stable CLI/config name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Amis => "amis",
            Self::Agent => "agent",
            Self::Annoter => "annoter",
        }
    }

    /// Resolve `Auto`: `Agent` when `came_from` (the executable of the
    /// window you were in) is a terminal, an IDE or an agent app listed
    /// in `agent_apps`, `Amis` otherwise. Other profiles are unchanged.
    #[must_use]
    pub fn resolve(self, came_from: Option<&str>, agent_apps: &[String]) -> Self {
        if self != Self::Auto {
            return self;
        }
        let exe = came_from.map_or("", |p| p.rsplit(['\\', '/']).next().unwrap_or(p));
        if !exe.is_empty() && agent_apps.iter().any(|a| a.eq_ignore_ascii_case(exe)) {
            Self::Agent
        } else {
            Self::Amis
        }
    }
}

/// Route an exported capture through a profile pipeline (H2). Called
/// by the CLI `capture --profile` and the tray submenu.
pub fn run_profile(profile: Profile, frame: &Frame, path: &std::path::Path, ref_fmt: RefFormat) {
    match profile {
        Profile::Auto => {
            // Callers resolve Auto first; stay share-friendly if not.
            run_profile(Profile::Amis, frame, path, ref_fmt);
        }
        #[cfg(not(target_os = "windows"))]
        Profile::Amis => {
            let _ = frame;
            toast("PixTray", "Clipboard image non supporté hors Windows (MVP)");
        }
        #[cfg(target_os = "windows")]
        Profile::Amis => match copy_image(frame) {
            Ok(()) => toast_ok("Image copiée dans le presse-papiers"),
            Err(e) => toast("PixTray", &format!("Clipboard : {e}")),
        },
        Profile::Agent => {
            #[cfg(target_os = "windows")]
            let r = crate::clipboard_files::copy_file_and_text(&[path], &format_ref(path, ref_fmt));
            #[cfg(not(target_os = "windows"))]
            let r: Result<(), String> = {
                let _ = ref_fmt;
                Err("clipboard fichiers hors Windows non supporté (MVP)".into())
            };
            match r {
                Ok(()) => toast_ok(&format!("Référence copiée : {}", path.display())),
                Err(e) => toast("PixTray", &format!("Clipboard : {e}")),
            }
        }
        Profile::Annoter => {
            // A* editor: separate process so the tray loop never blocks.
            match open_editor(path, frame.origin) {
                Ok(()) => {}
                Err(e) => toast("PixTray", &format!("Éditeur : {e}")),
            }
        }
    }
}

/// Launch `pixtray edit <path> --origin x,y` as its own process.
pub fn open_editor(path: &std::path::Path, origin: (i32, i32)) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    std::process::Command::new(exe)
        .arg("edit")
        .arg(path)
        .arg("--origin")
        .arg(format!("{},{}", origin.0, origin.1))
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Export a shortcut capture under `captures/` and record it in the
/// history (U2), so every capture shows up in the gallery.
#[cfg(target_os = "windows")]
fn save_to_history(frame: &Frame) -> Result<std::path::PathBuf, String> {
    let root = pixtray_store::default_root().map_err(|e| e.to_string())?;
    let meta = pixtray_capture::ExportMeta {
        id: pixtray_store::Store::new_id(),
        kind: "region".into(),
        created_ms: pixtray_store::Store::now_ms(),
        ..Default::default()
    };
    let p = pixtray_capture::export(
        frame,
        &crate::gallery::captures_dir(&root),
        None,
        &pixtray_capture::ExportOpts::default(),
        &meta,
    )
    .map_err(|e| e.to_string())?;
    if let Ok(store) = pixtray_store::Store::open(&root) {
        let _ = store.insert_capture(&pixtray_store::NewCapture {
            kind: pixtray_store::CaptureKind::Image,
            path: p.clone(),
            w: Some(frame.w),
            h: Some(frame.h),
            scale: Some(frame.scale),
            sha256: pixtray_store::Store::sha256_file(&p).ok(),
            ..Default::default()
        });
    }
    Ok(p)
}

/// What a shortcut press does end to end (overlay -> capture -> clip).
/// The capture is always kept in the history; the toast opens it there.
#[cfg(target_os = "windows")]
fn run_shortcut(mode: ClipMode, ref_fmt: RefFormat) {
    let backend = crate::capture::default_backend();
    let res = crate::capture::interactive(backend.as_ref(), std::time::Duration::ZERO);
    let Ok(Some((_t, frame))) = res else {
        tracing::warn!("hotkey capture cancelled/failed");
        return;
    };
    let saved = save_to_history(&frame);
    if let Err(e) = &saved {
        tracing::warn!("history: {e}");
    }
    let path = saved.as_ref().ok();
    let result = match mode {
        ClipMode::Image => {
            copy_image(&frame).map(|()| "Image copiée dans le presse-papiers".to_string())
        }
        ClipMode::Path => match path {
            // H3+H4: CF_HDROP file *and* formatted text reference.
            Some(p) => {
                crate::clipboard_files::copy_file_and_text(&[p.as_path()], &format_ref(p, ref_fmt))
                    .map(|()| format!("Référence copiée : {}", p.display()))
            }
            None => Err("export impossible".into()),
        },
    };
    match result {
        Ok(msg) => crate::tray::notify_capture(&msg, path.map(std::path::PathBuf::as_path)),
        Err(e) => toast("PixTray", &format!("Clipboard : {e}")),
    }
}

/// Register both shortcuts; on fire, the flow runs on a worker thread.
/// The returned manager must stay alive for registrations to hold.
#[cfg(target_os = "windows")]
pub fn register(
    image: &str,
    path: &str,
    kill: &str,
    ref_fmt: RefFormat,
) -> Result<GlobalHotKeyManager, String> {
    let mgr = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
    let img_key = parse(image).ok_or(format!("bad hotkey {image:?}"))?;
    let path_key = parse(path).ok_or(format!("bad hotkey {path:?}"))?;
    mgr.register(img_key).map_err(|e| e.to_string())?;
    mgr.register(path_key).map_err(|e| e.to_string())?;
    // S4 kill switch: optional; a conflict must not disable captures.
    let kill_key = parse(kill).filter(|k| mgr.register(*k).is_ok());
    if kill_key.is_none() && !kill.is_empty() {
        tracing::warn!(kill, "agent kill switch hotkey not registered");
    }
    std::thread::spawn(move || {
        while let Ok(ev) = GlobalHotKeyEvent::receiver().recv() {
            if ev.state != HotKeyState::Pressed {
                continue;
            }
            if kill_key.is_some_and(|k| k.id() == ev.id) {
                if let Some(h) = crate::agent::hub() {
                    let msg = match h.set_enabled(false) {
                        Ok(()) => "Accès des agents coupé",
                        Err(_) => "Impossible de couper l'accès des agents",
                    };
                    toast("PixTray", msg);
                }
                continue;
            }
            let mode = if ev.id == img_key.id() {
                ClipMode::Image
            } else if ev.id == path_key.id() {
                ClipMode::Path
            } else {
                continue;
            };
            std::thread::spawn(move || run_shortcut(mode, ref_fmt));
        }
    });
    Ok(mgr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_ref_formats() {
        let p = std::path::Path::new("C:\\cap\\one.png");
        assert_eq!(format_ref(p, RefFormat::Path), "C:\\cap\\one.png");
        assert_eq!(format_ref(p, RefFormat::AtPath), "@C:\\cap\\one.png");
        assert_eq!(format_ref(p, RefFormat::FileUri), "file:///C:/cap/one.png");
        assert_eq!(format_ref(p, RefFormat::Markdown), "![](C:\\cap\\one.png)");
        assert_eq!(format_ref(p, RefFormat::Wsl), "/mnt/c/cap/one.png");
    }

    #[test]
    fn auto_profile_follows_the_app_you_came_from() {
        let apps: Vec<String> = pixtray_core::DEFAULT_AGENT_APPS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        let r = |p: Option<&str>| Profile::Auto.resolve(p, &apps);
        assert_eq!(
            r(Some(r"C:\Program Files\WindowsApps\WindowsTerminal.exe")),
            Profile::Agent
        );
        assert_eq!(r(Some("code.exe")), Profile::Agent);
        assert_eq!(r(Some(r"C:\x\Discord.exe")), Profile::Amis);
        assert_eq!(r(None), Profile::Amis);
        assert_eq!(
            Profile::Annoter.resolve(Some("code.exe"), &apps),
            Profile::Annoter
        );
        assert_eq!(Profile::parse("auto"), Profile::Auto);
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn parses_defaults() {
        assert!(parse("PrintScreen").is_some());
        assert!(parse("Ctrl+PrintScreen").is_some());
        assert!(parse("ctrl+shift+f10").is_some());
        assert!(parse("win+alt+k").is_some());
        assert!(parse("").is_none());
        assert!(parse("notakey").is_none());
    }
}
