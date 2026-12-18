//! Global hotkeys and clipboard handoff (H1-H4).
//!
//! One capture shortcut (spec): `capture` runs the region overlay and
//! puts **everything** on the clipboard - `PNG`/`CF_DIB` for image
//! pasters, `CF_HDROP` for file pasters, `CF_UNICODETEXT` (the path) for
//! terminals. The app pasted into picks the format it supports, so the
//! same capture lands as an image in Discord and as a path in a CLI.
//! Binding comes from `config.toml` (`PrintScreen` by default).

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
    /// Image + file + path on the same clipboard: the paste target
    /// picks the format it supports.
    #[default]
    Clipboard,
    /// Send the capture to the annotation editor.
    Annoter,
}

impl Profile {
    /// Parse a config/menu value; the retired `auto`, `amis` and
    /// `agent` names all map to [`Profile::Clipboard`].
    #[must_use]
    pub fn parse(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "annoter" | "annotate" => Self::Annoter,
            _ => Self::Clipboard,
        }
    }

    /// Stable CLI/config name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Clipboard => "clipboard",
            Self::Annoter => "annoter",
        }
    }
}

/// Route an exported capture through a profile pipeline (H2). Called
/// by the CLI `capture --profile` and the tray submenu.
pub fn run_profile(profile: Profile, frame: &Frame, path: &std::path::Path, ref_fmt: RefFormat) {
    match profile {
        Profile::Clipboard => {
            #[cfg(target_os = "windows")]
            let r = match png_clipboard_bytes(frame, path) {
                Some(png) => crate::clipboard_files::copy_capture(
                    frame,
                    &png,
                    path,
                    &format_ref(path, ref_fmt),
                ),
                None => {
                    crate::clipboard_files::copy_file_and_text(&[path], &format_ref(path, ref_fmt))
                }
            };
            #[cfg(not(target_os = "windows"))]
            let r: Result<(), String> = {
                let _ = (frame, ref_fmt);
                Err("clipboard fichiers hors Windows non supporté (MVP)".into())
            };
            match r {
                Ok(()) => toast_ok(crate::i18n::t("Image, file and path copied")),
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

/// PNG bytes for the `PNG` clipboard format: the exported file itself
/// when it already is a PNG, a fresh encode otherwise (JPEG export...).
#[cfg(target_os = "windows")]
fn png_clipboard_bytes(frame: &Frame, path: &std::path::Path) -> Option<Vec<u8>> {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
    {
        std::fs::read(path).ok()
    } else {
        pixtray_capture::frame_to_png(frame).ok()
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
/// Follows the configured after-capture profile and routes into the
/// active bundle session when one runs.
#[cfg(target_os = "windows")]
pub(crate) fn run_shortcut() {
    let (profile, bundle) = pixtray_store::default_root()
        .ok()
        .map(|r| {
            let profile = pixtray_core::ConfigHandle::open(r.join("config.toml"))
                .ok()
                .map(|(c, _)| Profile::parse(&c.get().profile.default))
                .unwrap_or_default();
            (profile, pixtray_bundle::active(&r).is_some())
        })
        .unwrap_or_default();
    crate::tray::cli_capture("region", profile, bundle);
}

/// The shortcuts currently held, read by the listener on every press.
#[cfg(target_os = "windows")]
#[derive(Clone, Copy, Default)]
struct Bound {
    capture: Option<HotKey>,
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
    applied: Option<[String; 2]>,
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
                } else if is(now.capture) {
                    run_shortcut();
                }
            }
        });
        Ok(Self {
            mgr,
            bound,
            applied: None,
        })
    }

    /// Bind the capture and kill-switch shortcuts (empty = none).
    /// Does nothing when they did not change since the last call.
    /// Returns one message per shortcut that could not be registered.
    pub fn apply(&mut self, capture: &str, kill: &str) -> Vec<String> {
        let want = [capture.to_string(), kill.to_string()];
        if self.applied.as_ref() == Some(&want) {
            return Vec::new();
        }
        let old = *self
            .bound
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for k in [old.capture, old.kill].into_iter().flatten() {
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
            capture: bind(capture),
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
    fn legacy_profile_names_map_to_clipboard() {
        for legacy in ["auto", "amis", "agent", "clipboard", "", "other"] {
            assert_eq!(Profile::parse(legacy), Profile::Clipboard);
        }
        assert_eq!(Profile::parse("annoter"), Profile::Annoter);
        assert_eq!(Profile::parse("Annotate"), Profile::Annoter);
        assert_eq!(Profile::Clipboard.name(), "clipboard");
        assert_eq!(Profile::Annoter.name(), "annoter");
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
