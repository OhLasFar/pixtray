//! Versioned `config.toml` with safe defaults and hot reload (F6).
//!
//! The file lives at `<data root>/config.toml`. Every default is the safe
//! one: MCP off, HTTP off, upload off. A corrupt or foreign-version file is
//! backed up next to itself and replaced by defaults - never silently
//! half-parsed, never fatal.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// Schema version this build understands.
pub const CONFIG_VERSION: u32 = 1;

fn default_version() -> u32 {
    CONFIG_VERSION
}

/// Root configuration. Unknown fields are ignored so newer files degrade
/// gracefully; all fields have defaults for the same reason.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Schema version; bumped when fields change meaning. A hand-written
    /// file without it is treated as current rather than foreign.
    #[serde(default = "default_version")]
    pub version: u32,
    /// MCP server settings. OFF by default, always.
    pub mcp: McpConfig,
    /// Retention knobs surfaced to `pixtray-store` purge (F5).
    pub storage: StorageConfig,
    /// Logging verbosity.
    pub logging: LoggingConfig,
    /// Global hotkey bindings (H1/H2).
    pub shortcuts: ShortcutsConfig,
    /// Post-capture profile selection (H2).
    pub profile: ProfileConfig,
    /// Any kind of upload. OFF by default; there is no telemetry to gate.
    pub upload: UploadConfig,
    /// What agents may see and how (S2-S5).
    pub security: SecurityConfig,
    /// Startup, language, theme (U1).
    pub general: GeneralConfig,
    /// Capture defaults (U1, C5, C9).
    pub capture: CaptureConfig,
    /// GIF and MP4 recordings (#33) and the microphone (#27).
    pub recording: RecordingConfig,
}

/// Recording settings, for recordings started from the overlay and by
/// agents (#33).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordingConfig {
    /// GIF frames per second, 5 to 30.
    pub gif_fps: u32,
    /// GIF frames wider than this are scaled down, 320 to 1920.
    pub gif_max_width: u32,
    /// MP4 frames per second, 10 to 60.
    pub video_fps: u32,
    /// MP4 quality: `low`, `standard` or `high`.
    pub video_quality: String,
    /// Microphone in MP4 recordings: `""` = none, `"default"` = the
    /// first one Windows lists, or a device endpoint id.
    pub microphone: String,
}

impl Default for RecordingConfig {
    fn default() -> Self {
        Self {
            gif_fps: 12,
            gif_max_width: 960,
            video_fps: 30,
            video_quality: "standard".into(),
            microphone: String::new(),
        }
    }
}

impl RecordingConfig {
    /// MP4 bits per pixel per frame, in hundredths, for `video_quality`.
    #[must_use]
    pub fn video_bpp(&self) -> u32 {
        match self.video_quality.as_str() {
            "low" => 8,
            "high" => 30,
            _ => 15,
        }
    }
}

/// General settings (U1).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralConfig {
    /// Start `PixTray` with Windows (HKCU Run key).
    pub start_with_windows: bool,
    /// UI language: `system` (follow Windows), `en` or `fr`.
    pub language: String,
    /// `system`, `light` or `dark`.
    pub theme: String,
    /// Look for a new `PixTray` on GitHub once a day (the only network
    /// call; nothing about the user is sent).
    pub check_updates: bool,
    /// The first-launch welcome (U2) was finished or skipped.
    pub onboarded: bool,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            start_with_windows: false,
            language: "system".into(),
            theme: "system".into(),
            check_updates: true,
            onboarded: false,
        }
    }
}

/// Capture defaults used by the tray, hotkeys and CLI (U1).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureConfig {
    /// `png`, `jpeg` or `webp`.
    pub format: String,
    /// JPEG/WebP quality 1-100.
    pub quality: u8,
    /// Draw the mouse cursor.
    pub cursor: bool,
    /// Default timer in seconds (C5).
    pub delay_s: u64,
    /// File name template (C9); empty = built-in default.
    pub name_pattern: String,
    /// Output folder (absolute); empty = `<data>/captures`.
    pub folder: String,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            format: "png".into(),
            quality: 90,
            cursor: false,
            delay_s: 0,
            name_pattern: String::new(),
            folder: String::new(),
        }
    }
}

/// Agent visibility policy (S2), redaction (S3), confirmations and audit
/// (S4), quotas (S5). Defaults are the restrictive option.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SecurityConfig {
    /// `denylist` (default: everything except the deny rules) or
    /// `allowlist` (agents only see the allowed processes).
    pub mode: String,
    /// Extra blocked executables (case-insensitive, e.g. `signal.exe`),
    /// on top of the built-in password-manager list.
    pub deny_processes: Vec<String>,
    /// Blocked window titles (regex, case-insensitive).
    pub deny_titles: Vec<String>,
    /// Allowed executables in `allowlist` mode.
    pub allow_processes: Vec<String>,
    /// Per-client rules: `"<client>" = ["proc.exe", ...]` extra denies.
    pub deny_by_client: std::collections::BTreeMap<String, Vec<String>>,
    /// Automatic redaction of images and text sent to agents (S3).
    pub redact: RedactConfig,
    /// Permanent masked zones per app (S3 b).
    pub zones: Vec<ZoneRule>,
    /// Confirmations (S4).
    pub confirm: ConfirmConfig,
    /// Toast when an agent captures; `false` = silent mode (S4).
    pub notify_agent_captures: bool,
    /// Captures per minute and per client (S5).
    pub captures_per_minute: u32,
}

/// S3 redaction switches (independent toggles, hence the bools).
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RedactConfig {
    /// Master switch for agent-bound copies.
    pub enabled: bool,
    /// Also mask e-mail addresses.
    pub emails: bool,
    /// Run OCR to find secrets in pixels (Windows OCR, local).
    pub ocr: bool,
    /// Mask UI Automation password fields.
    pub password_fields: bool,
    /// Extra secret patterns (regex).
    pub patterns: Vec<String>,
    /// Literal strings never masked (false-positive exceptions).
    pub exceptions: Vec<String>,
}

/// A rectangle always masked in one app's window, relative to the
/// window's top-left (S3 b), e.g. a browser URL bar.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZoneRule {
    /// Executable name, case-insensitive.
    pub process: String,
    /// Left, relative to the window.
    pub x: i32,
    /// Top, relative to the window.
    pub y: i32,
    /// Width; `0` = full window width.
    pub w: i32,
    /// Height.
    pub h: i32,
}

/// Which agent actions need an explicit user click (S4).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfirmConfig {
    /// First contact of an unknown MCP client.
    pub new_client: bool,
    /// `focus_window` (always by default).
    pub focus: bool,
    /// Whole-screen captures by an agent.
    pub full_screen: bool,
    /// Clients the user answered "always" for (`client:action`).
    pub always: Vec<String>,
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            mode: "denylist".into(),
            deny_processes: Vec::new(),
            deny_titles: Vec::new(),
            allow_processes: Vec::new(),
            deny_by_client: std::collections::BTreeMap::new(),
            redact: RedactConfig::default(),
            zones: Vec::new(),
            confirm: ConfirmConfig::default(),
            notify_agent_captures: true,
            captures_per_minute: 30,
        }
    }
}

impl Default for RedactConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            emails: false,
            ocr: true,
            password_fields: true,
            patterns: Vec::new(),
            exceptions: Vec::new(),
        }
    }
}

impl Default for ConfirmConfig {
    fn default() -> Self {
        Self {
            new_client: true,
            focus: true,
            full_screen: false,
            always: Vec::new(),
        }
    }
}

/// MCP server configuration. Both transports are disabled by default; the
/// user opts in through Settings.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct McpConfig {
    /// Master switch for the MCP server (stdio helper + optional HTTP).
    pub enabled: bool,
    /// Optional local HTTP transport settings.
    pub http: McpHttpConfig,
}

/// Optional MCP transport: plain HTTP on localhost, token-gated (M12).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct McpHttpConfig {
    /// HTTP transport switch; also off by default.
    pub enabled: bool,
    /// Bind address. Loopback only - binding 0.0.0.0 would leak the
    /// screenshot API onto the LAN and is rejected at startup.
    pub bind: String,
    /// TCP port.
    pub port: u16,
    /// Bearer token required on every request when HTTP is on.
    pub token: Option<String>,
    /// B5: key that signs bundle links (`/b/<id>?t=...`). A new key
    /// revokes every link handed out so far.
    pub link_key: Option<String>,
}

/// History retention (drives `pixtray-store` purge scheduling).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct StorageConfig {
    /// Keep captures this many days; 0 = unlimited.
    pub retention_days: u32,
    /// Cap total capture bytes; 0 = unlimited. Default 2 GiB.
    pub retention_max_bytes: u64,
    /// U3: read the text of captures in the background (local OCR,
    /// secrets masked) so My captures can search it.
    pub index_text: bool,
}

/// Log verbosity (`error`, `warn`, `info`, `debug`, `trace` or a
/// `tracing` filter directive).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LoggingConfig {
    /// Filter string for the rolling file logger.
    pub level: String,
}

/// Global hotkey bindings as `global-hotkey` strings (e.g.
/// `PrintScreen`, `Ctrl+PrintScreen`); parsed by H1/H2.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ShortcutsConfig {
    /// Capture, then put the image on the clipboard.
    pub capture_copy_image: String,
    /// Capture, then put the file/bundle path on the clipboard (agent mode).
    pub capture_copy_path: String,
    /// Clipboard reference format for agent handoff (H4):
    /// `path`, `at`, `uri`, `md`, `wsl`.
    pub agent_ref: String,
    /// Global kill switch: cut every agent's access at once (S4).
    pub agent_kill_switch: String,
}

/// Which post-capture pipeline tray captures follow (H2): `amis`
/// copies the image, `agent` copies the file + text reference,
/// `annoter` opens the annotation editor.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileConfig {
    /// Active profile name: `auto`, `amis`, `agent` or `annoter`.
    pub default: String,
    /// `auto` picks `agent` when the app you came from is one of these
    /// executables (terminals, IDEs, agent apps), `amis` otherwise.
    /// Matched case-insensitively on the file name.
    pub auto_agent_apps: Vec<String>,
}

/// Terminals, editors and agent apps that want a file reference.
pub const DEFAULT_AGENT_APPS: &[&str] = &[
    "WindowsTerminal.exe",
    "wt.exe",
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "conhost.exe",
    "alacritty.exe",
    "wezterm-gui.exe",
    "mintty.exe",
    "Code.exe",
    "Code - Insiders.exe",
    "Cursor.exe",
    "Windsurf.exe",
    "Antigravity.exe",
    "Kiro.exe",
    "Zed.exe",
    "devenv.exe",
    "idea64.exe",
    "pycharm64.exe",
    "rider64.exe",
    "webstorm64.exe",
    "claude.exe",
    "Codex.exe",
];

/// Uploads of any kind. There is no telemetry pipeline; this gates any
/// future user-initiated upload feature and stays off by default.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UploadConfig {
    /// Master switch; nothing leaves the machine while false.
    pub enabled: bool,
}

impl Default for McpHttpConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bind: "127.0.0.1".to_string(),
            port: 39120,
            token: None,
            link_key: None,
        }
    }
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            retention_days: 30,
            retention_max_bytes: 2 * 1024 * 1024 * 1024,
            index_text: true,
        }
    }
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            level: "info".to_string(),
        }
    }
}

impl Default for ProfileConfig {
    fn default() -> Self {
        Self {
            default: "auto".to_string(),
            auto_agent_apps: DEFAULT_AGENT_APPS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        }
    }
}

impl Default for ShortcutsConfig {
    fn default() -> Self {
        Self {
            capture_copy_image: "PrintScreen".to_string(),
            capture_copy_path: "Ctrl+PrintScreen".to_string(),
            agent_ref: "path".to_string(),
            agent_kill_switch: "Ctrl+Alt+Shift+K".to_string(),
        }
    }
}

impl Config {
    /// Safe defaults for every field.
    pub fn safe_defaults() -> Self {
        Self {
            version: CONFIG_VERSION,
            ..Default::default()
        }
    }

    /// Serialize to TOML with a header comment.
    pub fn to_toml(&self) -> Result<String> {
        let body =
            toml::to_string_pretty(self).map_err(|e| Error::Config(format!("serialize: {e}")))?;
        Ok(format!(
            "# PixTray configuration. Unknown keys are ignored.\n{body}"
        ))
    }

    /// Validate cross-field invariants after loading.
    fn validate(&self) -> Result<()> {
        if !matches!(
            self.capture.format.as_str(),
            "png" | "jpeg" | "jpg" | "webp"
        ) {
            return Err(Error::Config(format!(
                "capture.format must be png, jpeg or webp, got {:?}",
                self.capture.format
            )));
        }
        if self.security.mode != "denylist" && self.security.mode != "allowlist" {
            return Err(Error::Config(format!(
                "security.mode must be \"denylist\" or \"allowlist\", got {:?}",
                self.security.mode
            )));
        }
        let r = &self.recording;
        if !(5..=30).contains(&r.gif_fps)
            || !(320..=1920).contains(&r.gif_max_width)
            || !(10..=60).contains(&r.video_fps)
            || !matches!(r.video_quality.as_str(), "low" | "standard" | "high")
        {
            return Err(Error::Config(
                "recording: gif_fps 5-30, gif_max_width 320-1920, video_fps 10-60, video_quality low/standard/high".into(),
            ));
        }
        if self.mcp.http.bind != "127.0.0.1" && self.mcp.http.bind != "localhost" {
            return Err(Error::Config(format!(
                "mcp.http.bind must be a loopback address, got {:?}",
                self.mcp.http.bind
            )));
        }
        Ok(())
    }
}

/// What happened while loading the file, for user notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigStatus {
    /// File loaded as-is.
    Clean,
    /// File did not exist; defaults were written.
    Created,
    /// File was unreadable; it was moved aside to this path and defaults
    /// were written. The user should be told.
    CorruptedBackedUp(PathBuf),
    /// File declared a schema version this build does not understand;
    /// same backup+defaults treatment.
    UnknownVersionBackedUp(PathBuf),
}

/// Load `path`, creating it with defaults if missing and recovering from
/// corruption by backing the file aside. Returns the effective config and
/// a status for the caller to surface (log line now, toast in H5).
pub fn load_or_create(path: &Path) -> Result<(Config, ConfigStatus)> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let cfg = Config::safe_defaults();
            write_atomic(path, &cfg.to_toml()?)?;
            return Ok((cfg, ConfigStatus::Created));
        }
        Err(e) => return Err(Error::Config(format!("read {}: {e}", path.display()))),
    };

    let parsed: std::result::Result<Config, toml::de::Error> = toml::from_str(&text);
    match parsed {
        Ok(cfg) if cfg.version == CONFIG_VERSION => {
            cfg.validate()?;
            Ok((cfg, ConfigStatus::Clean))
        }
        Ok(_) => {
            let backup = backup_aside(path)?;
            let fresh = Config::safe_defaults();
            write_atomic(path, &fresh.to_toml()?)?;
            Ok((fresh, ConfigStatus::UnknownVersionBackedUp(backup)))
        }
        Err(_) => {
            let backup = backup_aside(path)?;
            let fresh = Config::safe_defaults();
            write_atomic(path, &fresh.to_toml()?)?;
            Ok((fresh, ConfigStatus::CorruptedBackedUp(backup)))
        }
    }
}

/// Move the unreadable `path` to `<name>.corrupt-<epoch_ms>.bak`.
fn backup_aside(path: &Path) -> Result<PathBuf> {
    let ms = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let backup = path.with_file_name(format!(
        "{}.corrupt-{ms}.bak",
        path.file_name().unwrap_or_default().to_string_lossy()
    ));
    std::fs::rename(path, &backup)
        .map_err(|e| Error::Config(format!("backup {}: {e}", path.display())))?;
    Ok(backup)
}

/// Write `contents` to `path` via a temp file + rename.
fn write_atomic(path: &Path, contents: &str) -> Result<()> {
    // A unique temp name: two writers never share it (ROB-03).
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| Error::Config(format!("create {}: {e}", dir.display())))?;
    }
    let tmp = path.with_extension(format!(
        "toml.{}-{}.tmp",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::write(&tmp, contents)
        .map_err(|e| Error::Config(format!("write {}: {e}", tmp.display())))?;
    std::fs::rename(&tmp, path)
        .map_err(|e| Error::Config(format!("rename {}: {e}", path.display())))
}

/// Live config that reloads itself when the file changes on disk
/// ("hot reloaded"). Cheap: one `stat` per `get()`, parsed only on
/// change. A corrupt reload recovers exactly like [`load_or_create`].
pub struct ConfigHandle {
    path: PathBuf,
    state: Mutex<HandleState>,
}

struct HandleState {
    cfg: Config,
    mtime: Option<SystemTime>,
    /// Last recovery status, consumed once by [`ConfigHandle::take_notice`].
    pending_notice: Option<ConfigStatus>,
}

impl ConfigHandle {
    /// Open (or create/recover) the config file and wrap it for hot reload.
    pub fn open(path: PathBuf) -> Result<(Self, ConfigStatus)> {
        let (cfg, status) = load_or_create(&path)?;
        let mtime = file_mtime(&path);
        Ok((
            Self {
                path,
                state: Mutex::new(HandleState {
                    cfg,
                    mtime,
                    pending_notice: None,
                }),
            },
            status,
        ))
    }

    /// Current config; transparently reloads if the file was modified.
    /// If the file vanished, the last good config is kept.
    pub fn get(&self) -> Config {
        let new_mtime = file_mtime(&self.path);
        let mut st = match self.state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if new_mtime.is_some() && new_mtime != st.mtime {
            match load_or_create(&self.path) {
                Ok((cfg, status)) => {
                    if !matches!(status, ConfigStatus::Clean) {
                        st.pending_notice = Some(status);
                    }
                    st.cfg = cfg;
                    st.mtime = file_mtime(&self.path);
                }
                Err(e) => {
                    tracing::warn!(error = %e, "config reload failed; keeping current values");
                }
            }
        }
        st.cfg.clone()
    }

    /// Persist a modified config and adopt it immediately.
    pub fn save(&self, cfg: &Config) -> Result<()> {
        cfg.validate()?;
        // Saves are serialised under the state lock (ROB-03).
        let mut st = match self.state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        write_atomic(&self.path, &cfg.to_toml()?)?;
        st.cfg = cfg.clone();
        st.mtime = file_mtime(&self.path);
        Ok(())
    }

    /// Read-modify-write in one step: `f` changes the config as it is on
    /// disk now, so a concurrent change (Settings, another thread) is not
    /// lost (ROB-03). Returns the saved config.
    pub fn update(&self, f: impl FnOnce(&mut Config)) -> Result<Config> {
        let mut st = match self.state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let disk = file_mtime(&self.path);
        if disk.is_some()
            && disk != st.mtime
            && let Ok((fresh, _)) = load_or_create(&self.path)
        {
            st.cfg = fresh;
        }
        let mut cfg = st.cfg.clone();
        f(&mut cfg);
        cfg.validate()?;
        write_atomic(&self.path, &cfg.to_toml()?)?;
        st.cfg = cfg.clone();
        st.mtime = file_mtime(&self.path);
        Ok(cfg)
    }

    /// Take the pending recovery notice (corruption/foreign version seen
    /// during a hot reload). One-shot: callers display it once.
    pub fn take_notice(&self) -> Option<ConfigStatus> {
        match self.state.lock() {
            Ok(mut g) => g.pending_notice.take(),
            Err(_) => None,
        }
    }

    /// Path of the managed file.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_defaults_when_missing() {
        let dir = tempfile::tempdir().expect("tmp");
        let path = dir.path().join("config.toml");
        let (cfg, status) = load_or_create(&path).expect("load");
        assert_eq!(status, ConfigStatus::Created);
        assert!(path.is_file());
        assert!(!cfg.mcp.enabled, "MCP must default OFF");
        assert!(!cfg.mcp.http.enabled, "MCP HTTP must default OFF");
        assert!(!cfg.upload.enabled, "upload must default OFF");
        assert_eq!(cfg.mcp.http.bind, "127.0.0.1");
    }

    #[test]
    fn corrupt_file_is_backed_up_and_defaulted() {
        let dir = tempfile::tempdir().expect("tmp");
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "this is [[ not toml ]").expect("seed corrupt");
        let (cfg, status) = load_or_create(&path).expect("load");
        let ConfigStatus::CorruptedBackedUp(backup) = status else {
            panic!("expected CorruptedBackedUp, got {status:?}");
        };
        assert!(backup.exists(), "corrupt file kept aside");
        assert!(!cfg.mcp.enabled);
        // File now holds valid defaults.
        let (cfg2, status2) = load_or_create(&path).expect("reload");
        assert_eq!(status2, ConfigStatus::Clean);
        assert_eq!(cfg2.storage.retention_days, 30);
    }

    #[test]
    fn unknown_version_is_backed_up() {
        let dir = tempfile::tempdir().expect("tmp");
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "version = 99\n[mcp]\nenabled = true\n").expect("seed");
        let (cfg, status) = load_or_create(&path).expect("load");
        assert!(matches!(status, ConfigStatus::UnknownVersionBackedUp(_)));
        assert!(!cfg.mcp.enabled, "foreign config must not survive");
    }

    #[test]
    fn non_loopback_http_bind_is_rejected() {
        let mut cfg = Config::safe_defaults();
        cfg.mcp.http.bind = "0.0.0.0".to_string();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn handle_hot_reloads_on_change() {
        let dir = tempfile::tempdir().expect("tmp");
        let path = dir.path().join("config.toml");
        let (handle, _) = ConfigHandle::open(path.clone()).expect("open");
        assert!(!handle.get().mcp.enabled);

        // Simulate a settings write from another process.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&path, "version = 1\n[mcp]\nenabled = true\n").expect("write");
        assert!(handle.get().mcp.enabled, "edit must be picked up");

        // Save through the handle too.
        let mut cfg = handle.get();
        cfg.logging.level = "debug".to_string();
        handle.save(&cfg).expect("save");
        assert_eq!(handle.get().logging.level, "debug");
    }

    #[test]
    fn handle_recovers_from_corrupt_reload() {
        let dir = tempfile::tempdir().expect("tmp");
        let path = dir.path().join("config.toml");
        let (handle, _) = ConfigHandle::open(path.clone()).expect("open");
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&path, "broken {").expect("corrupt");
        let _ = handle.get();
        match handle.take_notice() {
            Some(ConfigStatus::CorruptedBackedUp(_)) => {}
            other => panic!("expected corruption notice, got {other:?}"),
        }
        assert!(handle.take_notice().is_none(), "notice consumed once");
    }
}
