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
pub(crate) fn toast(title: &str, text: &str) {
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
            Ok(()) => toast_ok(crate::i18n::t("Image copied to the clipboard")),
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
                Ok(()) => toast_ok(&crate::i18n::tf("Reference copied: {}", &[&path.display()])),
                Err(e) => toast("PixTray", &format!("Clipboard : {e}")),
            }
        }
        Profile::Annoter => {
            // A* editor: separate process so the tray loop never blocks.
            match open_editor(path, frame.origin) {
                Ok(()) => {}
                Err(e) => toast("PixTray", &crate::i18n::tf("Editor: {}", &[&e])),
            }
        }
    }
}

/// Launch `pixtray edit <path> --origin x,y` as its own process.
pub fn open_editor(path: &std::path::Path, origin: (i32, i32)) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    crate::child(&exe)
        .arg("edit")
        .arg(path)
        .arg("--origin")
        .arg(format!("{},{}", origin.0, origin.1))
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// What a shortcut press does: the overlay runs in a `pixtray capture`
/// child process (the tray process already owns the window loop, so an
/// overlay here could never open), which exports, records the capture in
/// the history and fills the clipboard; the tray shows a clickable toast.
#[cfg(target_os = "windows")]
pub(crate) fn run_shortcut(mode: ClipMode) {
    let profile = match mode {
        ClipMode::Image => Profile::Amis,
        ClipMode::Path => Profile::Agent,
    };
    let bundle = pixtray_store::default_root()
        .ok()
        .is_some_and(|r| pixtray_bundle::active(&r).is_some() && mode == ClipMode::Path);
    crate::tray::cli_capture("region", profile, bundle);
}

/// The shortcuts currently held, read by the listener on every press.
#[cfg(target_os = "windows")]
#[derive(Clone, Copy, Default)]
struct Bound {
    image: Option<HotKey>,
    path: Option<HotKey>,
    kill: Option<HotKey>,
}

/// The live global shortcuts (H1-H4). Each one is registered on its own,
/// so a conflict only loses that one, and [`Hotkeys::apply`] re-binds
/// them after a Settings change without a restart (issue #2).
///
/// Create and use it on the thread that pumps messages (the tray's main
/// thread): Windows ties a hotkey to the thread that registered it.
#[cfg(target_os = "windows")]
pub struct Hotkeys {
    mgr: GlobalHotKeyManager,
    bound: std::sync::Arc<std::sync::Mutex<Bound>>,
    applied: Option<[String; 3]>,
}

#[cfg(target_os = "windows")]
impl Hotkeys {
    /// Start the listener; nothing is bound until [`Hotkeys::apply`].
    ///
    /// # Errors
    /// The hotkey manager could not be created.
    pub fn new() -> Result<Self, String> {
        let mgr = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
        let bound = std::sync::Arc::new(std::sync::Mutex::new(Bound::default()));
        let shared = std::sync::Arc::clone(&bound);
        std::thread::spawn(move || {
            while let Ok(ev) = GlobalHotKeyEvent::receiver().recv() {
                if ev.state != HotKeyState::Pressed {
                    continue;
                }
                let now = *shared
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let is = |k: Option<HotKey>| k.is_some_and(|k| k.id() == ev.id);
                if is(now.kill) {
                    if let Some(h) = crate::agent::hub() {
                        let msg = match h.set_enabled(false) {
                            Ok(()) => crate::i18n::t("Agent access cut"),
                            Err(_) => crate::i18n::t("Could not cut agent access"),
                        };
                        toast("PixTray", msg);
                    }
                } else if is(now.image) {
                    run_shortcut(ClipMode::Image);
                } else if is(now.path) {
                    run_shortcut(ClipMode::Path);
                }
            }
        });
        Ok(Self {
            mgr,
            bound,
            applied: None,
        })
    }

    /// Bind the image, path and kill-switch shortcuts (empty = none).
    /// Does nothing when they did not change since the last call.
    /// Returns one message per shortcut that could not be registered.
    pub fn apply(&mut self, image: &str, path: &str, kill: &str) -> Vec<String> {
        let want = [image.to_string(), path.to_string(), kill.to_string()];
        if self.applied.as_ref() == Some(&want) {
            return Vec::new();
        }
        let old = *self
            .bound
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for k in [old.image, old.path, old.kill].into_iter().flatten() {
            let _ = self.mgr.unregister(k);
        }
        let mut errors = Vec::new();
        let mut bind = |s: &str| -> Option<HotKey> {
            if s.is_empty() {
                return None;
            }
            let Some(k) = parse(s) else {
                errors.push(crate::i18n::tf("Invalid shortcut: {}", &[&s]));
                return None;
            };
            match self.mgr.register(k) {
                Ok(()) => Some(k),
                Err(e) => {
                    tracing::warn!(shortcut = s, err = %e, "hotkey not registered");
                    errors.push(crate::i18n::tf(
                        "Shortcut {} is used by another app: pick another one in Settings",
                        &[&s],
                    ));
                    None
                }
            }
        };
        let now = Bound {
            image: bind(image),
            path: bind(path),
            kill: bind(kill),
        };
        *self
            .bound
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = now;
        self.applied = Some(want);
        errors
    }
}

/// Whether `shortcut` can be registered right now, i.e. no other app
/// holds it. Used by Settings before saving a changed shortcut.
#[cfg(target_os = "windows")]
#[must_use]
pub fn is_free(shortcut: &str) -> bool {
    let Some(k) = parse(shortcut) else {
        return false;
    };
    let Ok(m) = GlobalHotKeyManager::new() else {
        return true;
    };
    let ok = m.register(k).is_ok();
    if ok {
        let _ = m.unregister(k);
    }
    ok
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
