//! Add-ons: companion apps the Add-ons page offers to install, straight
//! from their GitHub releases. First one: `PixPilot`, the input driver
//! that lets an agent click and type (`PixTray` itself only shows).
//!
//! Same rules as [`crate::update`]: the only network is a `WinHTTP` GET
//! to api.github.com / github.com, nothing about the user is sent. The
//! installer is checked against the release's `SHA256SUMS.txt` before
//! it runs. `PixPilot` releases are not signed (REL-01 is `PixTray`'s
//! own key): the checksum guarantees the file is the one the release
//! published, not that the release itself is authentic -- same trust
//! level as downloading it by hand.
//!
//! Detection: `PixPilot`'s installer is per-user
//! (`PrivilegesRequired=lowest`), it lands in
//! `%LOCALAPPDATA%\Programs\PixPilot` and registers its uninstall entry
//! under `HKCU` with the app's fixed Inno `AppId`.
//!
//! The pure part (release parsing, version compare) is unit-tested; the
//! network and registry parts are Windows-only.

use serde::Serialize;

use crate::update::Version;

/// A companion app offered on the Add-ons page.
#[derive(Debug, Clone)]
pub struct Addon {
    /// Stable identifier the page passes back on install.
    pub id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// `owner/repo` the releases come from.
    pub repo: &'static str,
    /// Installer assets are `<name>-setup-v<version>.exe`.
    pub setup_prefix: &'static str,
}

/// The add-ons `PixTray` knows. The page renders one card per entry.
pub fn list() -> &'static [Addon] {
    &[Addon {
        id: "pixpilot",
        name: "PixPilot",
        repo: "OhLasFar/PixPilot",
        setup_prefix: "PixPilot-setup-",
    }]
}

/// What the Add-ons page shows for one app.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(default)]
pub struct AddonState {
    /// [`Addon::id`].
    pub id: String,
    /// [`Addon::name`].
    pub name: String,
    /// The app is present on this machine.
    pub installed: bool,
    /// Version installed ("" when unknown).
    pub installed_version: String,
    /// Newest release on GitHub ("" = never checked / check failed).
    pub latest_version: String,
    /// Release page.
    pub page: String,
    /// `idle`, `ok` (checked), `installing`, `error`.
    pub state: String,
    /// Human message.
    pub message: String,
}

// ------------------------------------------------------------------ pure

#[derive(Debug, serde::Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Debug, serde::Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

/// A release's installable payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddonRelease {
    /// Version without the `v`.
    pub version: String,
    /// Release page (github.com only).
    pub page: String,
    /// Installer download.
    pub setup_url: Option<String>,
    /// `SHA256SUMS.txt` download.
    pub sums_url: Option<String>,
}

/// Newest non-draft stable release in a GitHub `releases` JSON list.
/// Only github.com https links are kept.
pub fn latest_release(addon: &Addon, json: &str) -> Result<Option<AddonRelease>, String> {
    let list: Vec<GhRelease> =
        serde_json::from_str(json).map_err(|e| format!("unreadable GitHub answer ({e})"))?;
    let best = list
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| Version::parse(&r.tag_name).map(|v| (v, r)))
        .filter(|(v, _)| !v.is_pre())
        .max_by(|a, b| a.0.cmp(&b.0));
    Ok(best.map(|(_, r)| {
        let url_of = |name: &str| {
            r.assets
                .iter()
                .find(|a| a.name.eq_ignore_ascii_case(name))
                .map(|a| a.browser_download_url.clone())
                .filter(|u| u.starts_with("https://github.com/"))
        };
        let version = r.tag_name.trim_start_matches(['v', 'V']).to_string();
        AddonRelease {
            setup_url: url_of(&format!("{}v{version}.exe", addon.setup_prefix)),
            sums_url: url_of(crate::update::SUMS_ASSET),
            version,
            page: if r.html_url.starts_with("https://github.com/") {
                r.html_url
            } else {
                format!("https://github.com/{}/releases", addon.repo)
            },
        }
    }))
}

/// Installer asset name of a release (`PixPilot-setup-v0.3.0.exe`).
#[must_use]
pub fn setup_asset(addon: &Addon, version: &str) -> String {
    format!("{}v{version}.exe", addon.setup_prefix)
}

/// Is `latest` strictly newer than `installed`? `None` when the
/// installed version is unreadable (page offers "install latest").
#[must_use]
pub fn newer_exists(installed: &str, latest: &str) -> Option<bool> {
    let i = Version::parse(installed)?;
    let l = Version::parse(latest)?;
    Some(l > i)
}

// ------------------------------------------------------- installed (Win)

/// Installed version from the app's uninstall registry entry
/// (per-user Inno setup), `""` when the app is not installed.
#[cfg(target_os = "windows")]
fn installed_version(uninstall_key: &str) -> String {
    reg_sz(uninstall_key, "DisplayVersion").unwrap_or_default()
}

/// A `REG_SZ` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall`.
#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
fn reg_sz(key: &str, value: &str) -> Option<String> {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let sub: Vec<u16> = format!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{key}")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let val: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
    // SAFETY: sub and val are NUL-terminated UTF-16 built above; the
    // two-call pattern asks for the size first, then reads into a
    // buffer of exactly that size. Every pointer is valid.
    unsafe {
        let mut len = 0u32;
        let rc = RegGetValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &raw mut len,
        );
        if rc != ERROR_SUCCESS || len < 2 {
            return None;
        }
        let mut buf = vec![0u16; (len as usize).div_ceil(2)];
        let rc = RegGetValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast::<c_void>(),
            &raw mut len,
        );
        if rc != ERROR_SUCCESS {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }
}

// ------------------------------------------------------- network (Win)

/// Detection + name before any network check.
#[cfg(target_os = "windows")]
fn state_of(a: &Addon) -> AddonState {
    let (installed, ver) = installed(a);
    AddonState {
        id: a.id.into(),
        name: a.name.into(),
        installed,
        installed_version: ver,
        state: "idle".into(),
        ..Default::default()
    }
}

/// `installed` + its version, per app. Only `PixPilot` for now: its Inno
/// `AppId` is [`PILOT_UNINSTALL_KEY`] (packaging).
#[cfg(target_os = "windows")]
fn installed(a: &Addon) -> (bool, String) {
    if a.id != "pixpilot" {
        return (false, String::new());
    }
    let ver = installed_version(PILOT_UNINSTALL_KEY);
    let exe = std::env::var("LOCALAPPDATA").is_ok_and(|d| {
        std::path::Path::new(&d)
            .join("Programs\\PixPilot\\PixPilot.exe")
            .is_file()
    });
    (exe || !ver.is_empty(), ver)
}

/// One `GET` per add-on, a few hundred ms each: fine on an IPC
/// connection's own thread, like `update.check`.
#[cfg(target_os = "windows")]
pub fn check_now() -> Vec<AddonState> {
    list()
        .iter()
        .map(|a| {
            let mut s = state_of(a);
            let url = format!(
                "https://api.github.com/repos/{}/releases?per_page=10",
                a.repo
            );
            let res = crate::update::net::get(&url, "application/vnd.github+json")
                .and_then(|b| {
                    String::from_utf8(b)
                        .map_err(|_| crate::i18n::t("unreadable GitHub answer").to_string())
                })
                .and_then(|t| latest_release(a, &t));
            match res {
                Ok(Some(rel)) => {
                    s.latest_version.clone_from(&rel.version);
                    s.page.clone_from(&rel.page);
                    s.state = "ok".into();
                    s.message = crate::i18n::tf("{} {} is available", &[&a.name, &rel.version]);
                }
                Ok(None) => {
                    s.state = "ok".into();
                    s.message = crate::i18n::tf("No release of {} yet.", &[&a.name]);
                }
                Err(e) => {
                    tracing::warn!("addons check failed ({}): {e}", a.id);
                    s.state = "error".into();
                    s.message = crate::i18n::tf("Could not check ({}).", &[&e]);
                }
            }
            s
        })
        .collect()
}

/// Download, verify and run the app's installer for its newest
/// release. Called on a worker thread (the download is tens of MB).
#[cfg(target_os = "windows")]
pub fn install_now(id: &str) -> Result<String, String> {
    let a = list()
        .iter()
        .find(|a| a.id == id)
        .ok_or_else(|| crate::i18n::t("unknown add-on").to_string())?;
    let url = format!(
        "https://api.github.com/repos/{}/releases?per_page=10",
        a.repo
    );
    let bytes = crate::update::net::get(&url, "application/vnd.github+json")?;
    let text = String::from_utf8(bytes)
        .map_err(|_| crate::i18n::t("unreadable GitHub answer").to_string())?;
    let rel = latest_release(a, &text)?
        .ok_or_else(|| crate::i18n::tf("No release of {} yet.", &[&a.name]))?;
    let setup_url = rel
        .setup_url
        .ok_or_else(|| crate::i18n::t("the installer is missing from the release").to_string())?;
    let sums_url = rel
        .sums_url
        .ok_or_else(|| crate::i18n::t("SHA256SUMS.txt is missing from the release").to_string())?;
    let name = setup_asset(a, &rel.version);
    let sums = crate::update::net::get(&sums_url, "*/*")?;
    let sums =
        String::from_utf8(sums).map_err(|_| crate::i18n::t("unreadable checksums").to_string())?;
    let want = crate::update::sum_for(&sums, &name)
        .ok_or_else(|| crate::i18n::t("no checksum for the installer").to_string())?;
    let bytes = crate::update::net::get(&setup_url, "application/octet-stream")?;
    if pixtray_bundle::sha256_hex(&bytes) != want {
        return Err(crate::i18n::t("the download does not match its checksum").to_string());
    }
    let path = std::env::temp_dir().join(&name);
    std::fs::write(&path, &bytes)
        .map_err(|e| crate::i18n::tf("cannot write the installer ({})", &[&e]))?;
    crate::child(&path)
        .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
        .spawn()
        .map_err(|e| crate::i18n::tf("cannot start the installer ({})", &[&e]))?;
    Ok(format!("{} {}", a.name, rel.version))
}

// ----------------------------------------------------- control (Win)

/// `PixPilot`'s per-user Inno `AppId` uninstall key (packaging).
#[cfg(target_os = "windows")]
const PILOT_UNINSTALL_KEY: &str = "{4B2D9C71-6E53-4A1F-9D2C-8F7A5E31B0D6}_is1";

/// Live state of a companion with a local control contract:
/// `PixPilot.exe arm | stop | state | quit` plus the `Run` key. `PixPilot`
/// owns its session file; `PixTray` only ever calls the exe.
/// Bools: the page renders each flag as its own badge or switch.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools)]
pub struct PilotState {
    /// The app is present on this machine.
    pub installed: bool,
    /// Its tray resident is running.
    pub running: bool,
    /// Agent control is armed.
    pub armed: bool,
    /// The Ctrl+Alt+F10 emergency stop is registered somewhere.
    pub hotkey: bool,
    /// `Run`-key autostart entry present.
    pub autostart: bool,
    /// Installed version.
    pub version: String,
    /// Ready-to-paste MCP client config with the real exe path.
    pub mcp_json: String,
    /// Human message when the last call failed ("" when fine).
    pub message: String,
}

/// `PixPilot.exe` under `%LOCALAPPDATA%\Programs\PixPilot` (per-user
/// Inno install), `None` when absent. `PIXTRAY_PILOT_EXE` overrides the
/// path for tests and isolated instances (like `PIXTRAY_DATA_DIR`).
#[cfg(target_os = "windows")]
fn pilot_exe() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("PIXTRAY_PILOT_EXE") {
        let exe = std::path::PathBuf::from(p);
        return exe.is_file().then_some(exe);
    }
    let exe = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        .join("Programs")
        .join("PixPilot")
        .join("PixPilot.exe");
    exe.is_file().then_some(exe)
}

/// The `mcpServers` JSON snippet a client can paste, with the real exe
/// path (same content the `PixPilot` control window shows).
#[cfg(target_os = "windows")]
fn mcp_snippet(exe: &std::path::Path) -> String {
    let path = exe.display().to_string().replace('\\', "\\\\");
    format!(
        "{{\n  \"mcpServers\": {{\n    \"pixpilot\": {{\n      \"command\": \"{path}\",\n      \"args\": [\"mcp\"]\n    }}\n  }}\n}}"
    )
}

/// `PixPilot.exe state` + `Run` key + install detection.
#[cfg(target_os = "windows")]
pub fn pilot_state() -> PilotState {
    let (installed, ver) = installed(&list()[0]);
    let mut s = PilotState {
        installed,
        version: ver,
        autostart: crate::win_ui::run_key_enabled("PixPilot"),
        ..Default::default()
    };
    let Some(exe) = pilot_exe() else {
        return s;
    };
    s.mcp_json = mcp_snippet(&exe);
    match crate::child(&exe).arg("state").output() {
        Ok(out) => match serde_json::from_slice::<serde_json::Value>(&out.stdout) {
            Ok(v) => {
                let b = |k: &str| {
                    v.get(k)
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false)
                };
                s.running = b("running");
                s.armed = b("armed");
                s.hotkey = b("hotkey");
                if let Some(ver) = v.get("version").and_then(serde_json::Value::as_str) {
                    s.version = ver.to_string();
                }
            }
            Err(_) => s.message = crate::i18n::t("unreadable answer").to_string(),
        },
        Err(e) => s.message = crate::i18n::tf("cannot run PixPilot ({})", &[&e]),
    }
    s
}

/// One control verb on the companion's CLI: `arm` / `stop` / `quit`
/// (answered by the exe), `start` (resident launch), `autostart_on` /
/// `autostart_off` (the `Run` key). The fresh state comes back.
#[cfg(target_os = "windows")]
pub fn pilot_do(action: &str) -> Result<PilotState, String> {
    let exe = pilot_exe().ok_or_else(|| crate::i18n::t("PixPilot is not installed").to_string())?;
    match action {
        "arm" | "stop" | "quit" => {
            let out = crate::child(&exe)
                .arg(action)
                .output()
                .map_err(|e| crate::i18n::tf("cannot run PixPilot ({})", &[&e]))?;
            if !out.status.success() {
                let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(if why.is_empty() {
                    crate::i18n::tf("PixPilot refused ({})", &[&out.status])
                } else {
                    crate::i18n::tf("{} ({})", &[&why, &out.status])
                });
            }
        }
        "start" => {
            crate::child(&exe)
                .spawn()
                .map_err(|e| crate::i18n::tf("cannot start PixPilot ({})", &[&e]))?;
            // The resident needs a moment to register its mutex and the
            // emergency stop before the state refresh reads them.
            std::thread::sleep(std::time::Duration::from_millis(700));
        }
        "autostart_on" | "autostart_off" => {
            crate::win_ui::set_run_key("PixPilot", action == "autostart_on", &exe)?;
        }
        _ => return Err(crate::i18n::t("unknown add-on action").to_string()),
    }
    Ok(pilot_state())
}

/// Launch the app's own Inno uninstaller (it asks for confirmation
/// itself). `id` from [`list`]; only `pixpilot` exists for now.
#[cfg(target_os = "windows")]
pub fn uninstall_now(id: &str) -> Result<(), String> {
    if id != list()[0].id {
        return Err(crate::i18n::t("unknown add-on").to_string());
    }
    let cmd = reg_sz(PILOT_UNINSTALL_KEY, "UninstallString")
        .ok_or_else(|| crate::i18n::t("PixPilot is not installed").to_string())?;
    // `"C:\...\unins000.exe"` possibly followed by arguments: the exe is
    // the quoted head, or the first token when unquoted.
    let exe = cmd
        .strip_prefix('"')
        .and_then(|rest| rest.split('"').next())
        .unwrap_or_else(|| cmd.split(' ').next().unwrap_or(&cmd));
    let path = std::path::PathBuf::from(exe);
    if !path.is_file() {
        return Err(crate::i18n::t("the uninstaller is missing").to_string());
    }
    crate::child(&path)
        .spawn()
        .map_err(|e| crate::i18n::tf("cannot start the uninstaller ({})", &[&e]))?;
    Ok(())
}

/// No companion control off Windows.
#[cfg(not(target_os = "windows"))]
pub fn pilot_state() -> PilotState {
    PilotState::default()
}

/// No companion control off Windows.
#[cfg(not(target_os = "windows"))]
pub fn pilot_do(_action: &str) -> Result<PilotState, String> {
    Err(crate::i18n::t("unsupported on this platform").to_string())
}

/// No companion control off Windows.
#[cfg(not(target_os = "windows"))]
pub fn uninstall_now(_id: &str) -> Result<(), String> {
    Err(crate::i18n::t("unsupported on this platform").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"[
        {"tag_name":"v0.3.0","html_url":"https://github.com/OhLasFar/PixPilot/releases/tag/v0.3.0",
         "draft":false,"prerelease":false,"assets":[
            {"name":"PixPilot-setup-v0.3.0.exe","browser_download_url":"https://github.com/OhLasFar/PixPilot/releases/download/v0.3.0/PixPilot-setup-v0.3.0.exe"},
            {"name":"SHA256SUMS.txt","browser_download_url":"https://github.com/OhLasFar/PixPilot/releases/download/v0.3.0/SHA256SUMS.txt"}]},
        {"tag_name":"v0.2.1","html_url":"https://github.com/OhLasFar/PixPilot/releases/tag/v0.2.1",
         "draft":false,"prerelease":false,"assets":[]},
        {"tag_name":"v9.9.9","html_url":"x","draft":true,"prerelease":false,"assets":[]},
        {"tag_name":"v0.4.0-beta.1","html_url":"x","draft":false,"prerelease":true,"assets":[]}
    ]"#;

    #[test]
    fn picks_newest_stable() {
        let r = latest_release(&list()[0], JSON)
            .unwrap()
            .expect("a release");
        assert_eq!(r.version, "0.3.0");
        assert_eq!(
            r.setup_url.as_deref(),
            Some(
                "https://github.com/OhLasFar/PixPilot/releases/download/v0.3.0/PixPilot-setup-v0.3.0.exe"
            )
        );
        assert!(r.sums_url.is_some());
        assert_eq!(
            r.page,
            "https://github.com/OhLasFar/PixPilot/releases/tag/v0.3.0"
        );
    }

    #[test]
    fn empty_list_and_garbage() {
        assert!(latest_release(&list()[0], "[]").unwrap().is_none());
        assert!(latest_release(&list()[0], "{").is_err());
    }

    #[test]
    fn version_compare() {
        assert_eq!(newer_exists("0.2.1", "0.3.0"), Some(true));
        assert_eq!(newer_exists("0.3.0", "0.3.0"), Some(false));
        assert_eq!(newer_exists("9.9.9", "0.3.0"), Some(false));
        assert_eq!(newer_exists("", "0.3.0"), None);
    }

    #[test]
    fn setup_name() {
        assert_eq!(
            setup_asset(&list()[0], "0.3.0"),
            "PixPilot-setup-v0.3.0.exe"
        );
    }

    /// Live: `PixPilot.exe state` contract + registry + `Run` key.
    /// `cargo test -p pixtray-app --lib addons -- --ignored`
    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "talks to the installed exe"]
    fn live_pilot_state() {
        let s = pilot_state();
        assert!(s.installed, "{s:?}");
        assert!(!s.mcp_json.is_empty(), "{s:?}");
        println!("{s:?}");
    }

    /// Live: real GitHub answer + real registry / FS detection.
    /// `cargo test -p pixtray-app --lib addons -- --ignored`
    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "hits github.com"]
    fn live_github_check() {
        let states = check_now();
        assert_eq!(states.len(), 1);
        let s = &states[0];
        assert_eq!(s.id, "pixpilot");
        assert_eq!(s.state, "ok", "{s:?}");
        assert!(
            Version::parse(&s.latest_version).is_some(),
            "latest: {:?}",
            s.latest_version
        );
        assert!(!s.page.is_empty());
        println!("{s:?}");
    }
}
