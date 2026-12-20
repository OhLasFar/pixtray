//! Updates from GitHub releases (same method as `ZoneLock`): check at
//! most once a day (Settings > General can turn it off) or on demand,
//! download `pixtray.exe`, verify it against the release's
//! `SHA256SUMS.txt`, swap it in place, restart.
//!
//! This is `PixTray`'s only network use. It talks to api.github.com
//! (releases of `OhLasFar/pixtray`) and downloads that release's assets
//! from github.com. Nothing about the user is sent: a GET with a generic
//! User-Agent. TLS, proxy and certificates are Windows' (`WinHTTP`), no
//! network crate is linked (cargo-deny keeps it that way).
//!
//! Channel: a beta build (`0.1.0-beta.1`) is offered the next beta or the
//! stable release, a stable build only stable releases.
//!
//! Install (installed copy, P1): when `unins000.exe` sits next to the exe
//! and the release has `pixtray-setup-v<version>.exe`, download the setup,
//! verify it the same way and run it silently with `/RELAUNCH=1`; it stops
//! this `PixTray`, updates the files and the "Installed apps" entry, and
//! starts the new version.
//!
//! Install (portable exe): rename the running exe to `pixtray.exe.old`,
//! write the new one in place, start it with `--after-update <pid>` (it
//! waits for us to exit, then deletes `.old`), quit. Processes still
//! running the old file (an agent's `pixtray mcp`) keep working; the
//! leftover is removed at a later start.
//!
//! The pure part (versions, release JSON, checksums, schedule) is
//! unit-tested on every OS; the network part is Windows-only.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// GitHub repository the releases come from.
pub const REPO: &str = "OhLasFar/pixtray";
/// This build's version.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// Release asset that replaces the running exe.
pub const EXE_ASSET: &str = "pixtray.exe";
/// `SHA256SUMS.txt` release asset (add-ons reuse it).
pub const SUMS_ASSET: &str = "SHA256SUMS.txt";
/// Ed25519 signature of `SHA256SUMS.txt` (base64), made by the release
/// workflow with the key in the `RELEASE_SIGNING_KEY` secret.
const SIG_ASSET: &str = "SHA256SUMS.txt.sig";
/// Public half of the release signing key (REL-01). An update whose
/// checksums are not signed by it is refused, even if the hashes match:
/// whoever could swap the files on a release cannot sign them.
const RELEASE_PUBLIC_KEY: &str = "00ff752511b9b69aa05e947728dc4b1cee1b638484cb8c19e192c0bd3e47e0c6";

/// `true` when `sig_b64` is the release key's signature of `sums`.
#[must_use]
pub fn sums_signed(sums: &[u8], sig_b64: &str) -> bool {
    use base64::Engine as _;
    use ed25519_dalek::{Signature, Verifier, VerifyingKey};
    let Some(key) = (0..32)
        .map(|i| u8::from_str_radix(&RELEASE_PUBLIC_KEY[i * 2..i * 2 + 2], 16).ok())
        .collect::<Option<Vec<u8>>>()
        .and_then(|v| <[u8; 32]>::try_from(v).ok())
        .and_then(|k| VerifyingKey::from_bytes(&k).ok())
    else {
        return false;
    };
    let Ok(sig) = base64::engine::general_purpose::STANDARD.decode(sig_b64.trim()) else {
        return false;
    };
    let Ok(sig) = <[u8; 64]>::try_from(sig.as_slice()) else {
        return false;
    };
    key.verify(sums, &Signature::from_bytes(&sig)).is_ok()
}

/// Installer asset of a release (P1).
#[must_use]
pub fn setup_asset(version: &str) -> String {
    format!("pixtray-setup-v{version}.exe")
}
const DAY_MS: i64 = 24 * 3600 * 1000;

// ------------------------------------------------------------------ pure

/// `1.2.3` or `v1.2.3-beta.4` split into numbers and pre-release parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    nums: (u64, u64, u64),
    pre: Vec<String>,
}

impl Version {
    /// Parse a semver-like tag; build metadata (`+...`) is ignored.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().trim_start_matches(['v', 'V']);
        let s = s.split('+').next()?;
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) if !p.is_empty() => (c, p.split('.').map(str::to_string).collect()),
            Some(_) => return None,
            None => (s, Vec::new()),
        };
        let mut it = core.split('.');
        let nums = (
            it.next()?.parse().ok()?,
            it.next()?.parse().ok()?,
            it.next()?.parse().ok()?,
        );
        if it.next().is_some() {
            return None;
        }
        Some(Self { nums, pre })
    }

    /// A pre-release (`-beta.1`, `-rc.2`...).
    #[must_use]
    pub fn is_pre(&self) -> bool {
        !self.pre.is_empty()
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.nums.cmp(&other.nums).then_with(|| {
            match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                // A release ranks above its own pre-releases.
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => {
                    for (a, b) in self.pre.iter().zip(&other.pre) {
                        let o = match (a.parse::<u64>(), b.parse::<u64>()) {
                            (Ok(x), Ok(y)) => x.cmp(&y),
                            (Ok(_), Err(_)) => Ordering::Less,
                            (Err(_), Ok(_)) => Ordering::Greater,
                            (Err(_), Err(_)) => a.cmp(b),
                        };
                        if o != Ordering::Equal {
                            return o;
                        }
                    }
                    self.pre.len().cmp(&other.pre.len())
                }
            }
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Debug, Deserialize)]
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

/// What we need from a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    /// Version without the `v`.
    pub version: String,
    /// Release page (github.com only).
    pub page: String,
    /// `pixtray.exe` download.
    pub exe_url: Option<String>,
    /// `SHA256SUMS.txt` download.
    pub sums_url: Option<String>,
    /// Installer download, for installed copies.
    #[serde(default)]
    pub setup_url: Option<String>,
    /// `SHA256SUMS.txt.sig` download.
    #[serde(default)]
    pub sig_url: Option<String>,
}

/// Newest release in the GitHub `releases` list that `current` should be
/// offered: drafts never, pre-releases only to a pre-release build.
/// `Ok(None)` = nothing newer. Only github.com https links are kept.
pub fn pick_release(json: &str, current: &str) -> Result<Option<Release>, String> {
    let list: Vec<GhRelease> =
        serde_json::from_str(json).map_err(|e| format!("unreadable GitHub answer ({e})"))?;
    let cur = Version::parse(current).ok_or("unreadable local version")?;
    let best = list
        .into_iter()
        .filter(|r| !r.draft && (cur.is_pre() || !r.prerelease))
        .filter_map(|r| Version::parse(&r.tag_name).map(|v| (v, r)))
        .filter(|(v, r)| cur.is_pre() || (!v.is_pre() && !r.prerelease))
        .filter(|(v, _)| *v > cur)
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
        Release {
            setup_url: url_of(&setup_asset(&version)),
            version,
            exe_url: url_of(EXE_ASSET),
            sums_url: url_of(SUMS_ASSET),
            sig_url: url_of(SIG_ASSET),
            page: if r.html_url.starts_with("https://github.com/") {
                r.html_url.clone()
            } else {
                format!("https://github.com/{REPO}/releases")
            },
        }
    }))
}

/// The hex SHA-256 listed for `file` in a `sha256sum`-style text.
#[must_use]
pub fn sum_for(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let mut parts = l.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        (name.eq_ignore_ascii_case(file) && hash.len() == 64).then(|| hash.to_ascii_lowercase())
    })
}

/// Due for an automatic check: never checked, a day passed, or the clock
/// went backwards.
#[must_use]
pub fn due(last_check_ms: i64, now_ms: i64) -> bool {
    last_check_ms == 0 || now_ms < last_check_ms || now_ms - last_check_ms >= DAY_MS
}

// ----------------------------------------------------------------- state

/// What the About page and the tray show; persisted in `update.json`
/// under the data root so every `PixTray` process sees the same state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateState {
    /// This build.
    pub current: String,
    /// `idle`, `uptodate`, `available`, `installing`, `error`.
    pub state: String,
    /// Newer release found by the last check.
    pub release: Option<Release>,
    /// Human message (French).
    pub message: String,
    /// Unix ms of the last successful check (0 = never).
    pub last_check: i64,
    /// Version already announced by a toast (once per version).
    pub announced: String,
}

fn state_path() -> Option<PathBuf> {
    pixtray_store::default_root()
        .ok()
        .map(|r| r.join("update.json"))
}

/// Last known state (a fresh `idle` one when never checked).
#[must_use]
pub fn load() -> UpdateState {
    let mut s: UpdateState = state_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    if s.current != CURRENT {
        // Updated since: what was "available" is now installed.
        s.release = None;
        s.state = "idle".into();
        s.message.clear();
        s.current = CURRENT.into();
    }
    if s.state.is_empty() {
        s.state = "idle".into();
    }
    s
}

#[cfg(target_os = "windows")]
fn save(s: &UpdateState) {
    if let (Some(p), Ok(t)) = (state_path(), serde_json::to_string_pretty(s)) {
        let _ = std::fs::write(p, t);
    }
}

/// Remove the `.old` exe a previous update left behind (best-effort: an
/// agent may still run it; we try again at the next start).
pub fn cleanup_old() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(old_path(&exe));
    }
}

fn old_path(exe: &Path) -> PathBuf {
    exe.with_extension("exe.old")
}

// ------------------------------------------------------- network (Win)

/// Ask GitHub now (blocking, a few hundred ms). Returns the new state.
#[cfg(target_os = "windows")]
pub fn check_now() -> UpdateState {
    let mut s = load();
    let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=20");
    let res = net::get(&url, "application/vnd.github+json")
        .and_then(|b| {
            String::from_utf8(b).map_err(|_| crate::i18n::t("unreadable GitHub answer").to_string())
        })
        .and_then(|t| pick_release(&t, CURRENT));
    match res {
        Ok(found) => {
            s.last_check = pixtray_store::Store::now_ms();
            s.state = if found.is_some() {
                "available"
            } else {
                "uptodate"
            }
            .into();
            s.message = found.as_ref().map_or_else(
                || crate::i18n::t("PixTray is up to date.").to_string(),
                |r| crate::i18n::tf("PixTray {} is available.", &[&r.version]),
            );
            tracing::info!(latest = ?found.as_ref().map(|r| &r.version), "update check");
            s.release = found;
        }
        Err(e) => {
            tracing::warn!("update check failed: {e}");
            s.state = "error".into();
            s.message = crate::i18n::tf("Could not check ({}).", &[&e]);
        }
    }
    save(&s);
    s
}

/// Download, verify and swap the exe found by the last check, then start
/// the new version (`--after-update <our pid>`). The caller quits.
#[cfg(target_os = "windows")]
pub fn install_now() -> Result<String, String> {
    let mut s = load();
    let rel = s
        .release
        .clone()
        .ok_or(crate::i18n::t("nothing to install"))?;
    let url = rel
        .exe_url
        .clone()
        .ok_or(crate::i18n::t("pixtray.exe is missing from the release"))?;
    let sums_url = rel
        .sums_url
        .clone()
        .ok_or(crate::i18n::t("SHA256SUMS.txt is missing from the release"))?;
    let sig_url = rel
        .sig_url
        .clone()
        .ok_or(crate::i18n::t("this release is not signed: update refused"))?;
    s.state = "installing".into();
    s.message = crate::i18n::tf("Installing PixTray {}…", &[&rel.version]);
    save(&s);
    if let (true, Some(setup_url)) = (installed(), rel.setup_url.clone()) {
        let result = install_with_setup(&rel.version, &setup_url, &sums_url, &sig_url);
        if let Err(e) = &result {
            s.state = "error".into();
            s.message = crate::i18n::tf("Update failed: {}", &[&e]);
            save(&s);
        }
        return result;
    }
    let result = (|| {
        let sums = signed_sums(&sums_url, &sig_url)?;
        let want =
            sum_for(&sums, EXE_ASSET).ok_or(crate::i18n::t("no checksum for pixtray.exe"))?;
        let bytes = net::get(&url, "application/octet-stream")?;
        if pixtray_bundle::sha256_hex(&bytes) != want {
            return Err(crate::i18n::t("the download does not match its checksum").to_string());
        }
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let old = old_path(&exe);
        let _ = std::fs::remove_file(&old);
        std::fs::rename(&exe, &old)
            .map_err(|e| crate::i18n::tf("cannot replace the exe ({})", &[&e]))?;
        if let Err(e) = std::fs::write(&exe, &bytes) {
            let _ = std::fs::rename(&old, &exe);
            return Err(crate::i18n::tf("cannot write the new exe ({})", &[&e]));
        }
        crate::child(&exe)
            .args(["--after-update", &std::process::id().to_string()])
            .spawn()
            .map_err(|e| crate::i18n::tf("cannot start the new version ({})", &[&e]))?;
        Ok(rel.version.clone())
    })();
    if let Err(e) = &result {
        s.state = "error".into();
        s.message = crate::i18n::tf("Update failed: {}", &[&e]);
        save(&s);
    }
    result
}

/// The release's checksums, only if the release key signed them (REL-01).
#[cfg(target_os = "windows")]
fn signed_sums(sums_url: &str, sig_url: &str) -> Result<String, String> {
    let sums = net::get(sums_url, "*/*")?;
    let sig = net::get(sig_url, "*/*")?;
    if !sums_signed(&sums, &String::from_utf8_lossy(&sig)) {
        return Err(
            crate::i18n::t("the release signature is not valid: update refused").to_string(),
        );
    }
    String::from_utf8(sums).map_err(|_| crate::i18n::t("unreadable checksums").to_string())
}

/// Installed by the setup (P1): its uninstaller sits next to the exe.
#[cfg(target_os = "windows")]
fn installed() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("unins000.exe").is_file()))
        .unwrap_or(false)
}

/// Download, verify and start the release's installer silently.
#[cfg(target_os = "windows")]
fn install_with_setup(
    version: &str,
    url: &str,
    sums_url: &str,
    sig_url: &str,
) -> Result<String, String> {
    let name = setup_asset(version);
    let sums = signed_sums(sums_url, sig_url)?;
    let want = sum_for(&sums, &name).ok_or(crate::i18n::t("no checksum for the installer"))?;
    let bytes = net::get(url, "application/octet-stream")?;
    if pixtray_bundle::sha256_hex(&bytes) != want {
        return Err(crate::i18n::t("the download does not match its checksum").to_string());
    }
    let path = std::env::temp_dir().join(&name);
    std::fs::write(&path, &bytes)
        .map_err(|e| crate::i18n::tf("cannot write the installer ({})", &[&e]))?;
    crate::child(&path)
        .args([
            "/VERYSILENT",
            "/SUPPRESSMSGBOXES",
            "/NORESTART",
            "/RELAUNCH=1",
        ])
        .spawn()
        .map_err(|e| crate::i18n::tf("cannot start the installer ({})", &[&e]))?;
    Ok(version.to_string())
}

/// `pixtray --after-update <pid>`: wait for the old process to exit (it
/// holds the single-instance pipe), then drop the old exe.
#[cfg(target_os = "windows")]
pub fn after_update(pid: u32) {
    net::wait_pid(pid, 15_000);
    cleanup_old();
}

/// HTTPS GET through `WinHTTP` (system proxy, TLS by Windows).
#[cfg(target_os = "windows")]
#[allow(unsafe_code, clippy::cast_possible_truncation)]
pub(crate) mod net {
    // SAFETY (whole module): every handle is checked for null before use
    // and closed exactly once by `H::drop`; buffers passed to `WinHTTP`
    // are sized by the lengths given with them.
    use std::ffi::c_void;

    use windows::Win32::Networking::WinHttp::{
        INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
        WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders,
        WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    };
    use windows::core::{PCWSTR, w};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    struct H(*mut c_void);
    impl Drop for H {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: non-null handle from WinHttpOpen/Connect/OpenRequest.
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    /// The exe is ~20 MB; anything far above is refused.
    const MAX: usize = 96 * 1024 * 1024;

    pub fn get(url: &str, accept: &str) -> Result<Vec<u8>, String> {
        let rest = url.strip_prefix("https://").ok_or("https only")?;
        let (host, path) = rest
            .find('/')
            .map_or((rest, "/"), |i| (&rest[..i], &rest[i..]));
        if !matches!(host, "api.github.com" | "github.com") {
            return Err(format!("host refused: {host}"));
        }
        let (host_w, path_w) = (wide(host), wide(path));
        let headers = wide(&format!(
            "Accept: {accept}\r\nX-GitHub-Api-Version: 2022-11-28\r\n"
        ));
        // SAFETY: see module docs.
        unsafe {
            let session = H(WinHttpOpen(
                w!("PixTray-updater"),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            ));
            if session.0.is_null() {
                return Err(crate::i18n::t("network unavailable").into());
            }
            let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 60_000);
            let conn = H(WinHttpConnect(
                session.0,
                PCWSTR(host_w.as_ptr()),
                INTERNET_DEFAULT_HTTPS_PORT,
                0,
            ));
            if conn.0.is_null() {
                return Err(crate::i18n::t("GitHub unreachable").into());
            }
            let req = H(WinHttpOpenRequest(
                conn.0,
                w!("GET"),
                PCWSTR(path_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            ));
            if req.0.is_null() {
                return Err("cannot open the request".into());
            }
            WinHttpSendRequest(req.0, Some(&headers[..headers.len() - 1]), None, 0, 0, 0)
                .map_err(|_| crate::i18n::t("no connection to GitHub").to_string())?;
            WinHttpReceiveResponse(req.0, std::ptr::null_mut())
                .map_err(|_| crate::i18n::t("no answer from GitHub").to_string())?;
            let mut status = 0u32;
            let mut len = std::mem::size_of::<u32>() as u32;
            let _ = WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&raw mut status).cast()),
                &raw mut len,
                std::ptr::null_mut(),
            );
            if status != 200 {
                return Err(crate::i18n::tf("GitHub answered {}", &[&status]));
            }
            let mut out = Vec::new();
            loop {
                let mut avail = 0u32;
                WinHttpQueryDataAvailable(req.0, &raw mut avail)
                    .map_err(|_| crate::i18n::t("download interrupted").to_string())?;
                if avail == 0 {
                    break;
                }
                let start = out.len();
                out.resize(start + avail as usize, 0);
                let mut read = 0u32;
                WinHttpReadData(
                    req.0,
                    out[start..].as_mut_ptr().cast(),
                    avail,
                    &raw mut read,
                )
                .map_err(|_| crate::i18n::t("download interrupted").to_string())?;
                out.truncate(start + read as usize);
                if out.len() > MAX {
                    return Err(crate::i18n::t("download too large").into());
                }
            }
            Ok(out)
        }
    }

    pub fn wait_pid(pid: u32, ms: u32) {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
        };
        // SAFETY: the handle is closed right after the wait.
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                let _ = WaitForSingleObject(h, ms);
                let _ = CloseHandle(h);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_release_key_signature_passes() {
        let sums = b"0000  pixtray.exe\n";
        let sig = "paelyCkptmvpx7cZFty0SCnRRp22gSiDGCQ6jBUfxGHhIKPaggEum0zEP1PiH551MiRc2bFBK4FFplLflW3YDw==";
        assert!(sums_signed(sums, sig));
        assert!(!sums_signed(b"1111  pixtray.exe\n", sig));
        assert!(!sums_signed(sums, "not base64"));
        assert!(!sums_signed(sums, ""));
    }

    fn v(s: &str) -> Version {
        Version::parse(s).expect(s)
    }

    #[test]
    fn versions_order_like_semver() {
        assert!(v("0.1.0-beta.2") > v("0.1.0-beta.1"));
        assert!(v("0.1.0-beta.10") > v("0.1.0-beta.9"));
        assert!(v("0.1.0") > v("0.1.0-rc.1"));
        assert!(v("0.1.0-rc.1") > v("0.1.0-beta.3"));
        assert!(v("v0.2.0-beta.1") > v("0.1.9"));
        assert!(v("1.0.0+build") == v("1.0.0"));
        for bad in ["", "1.2", "1.2.3.4", "x.y.z", "1.2.3-"] {
            assert!(Version::parse(bad).is_none(), "{bad}");
        }
    }

    const LIST: &str = r#"[
      {"tag_name":"v0.2.0","html_url":"https://github.com/OhLasFar/pixtray/releases/tag/v0.2.0","prerelease":false,
       "assets":[{"name":"pixtray.exe","browser_download_url":"https://github.com/OhLasFar/pixtray/releases/download/v0.2.0/pixtray.exe"},
                 {"name":"pixtray-setup-v0.2.0.exe","browser_download_url":"https://github.com/OhLasFar/pixtray/releases/download/v0.2.0/pixtray-setup-v0.2.0.exe"},
                 {"name":"SHA256SUMS.txt","browser_download_url":"https://github.com/OhLasFar/pixtray/releases/download/v0.2.0/SHA256SUMS.txt"}]},
      {"tag_name":"v0.3.0-beta.1","prerelease":true,"assets":[]},
      {"tag_name":"v9.0.0","draft":true,"assets":[]},
      {"tag_name":"v0.1.0-beta.2","prerelease":true,"assets":[{"name":"pixtray.exe","browser_download_url":"https://evil.example/pixtray.exe"}]}
    ]"#;

    #[test]
    fn channels_and_safety() {
        // Beta build: offered the newest, pre-releases included.
        let r = pick_release(LIST, "0.1.0-beta.1")
            .expect("ok")
            .expect("newer");
        assert_eq!(r.version, "0.3.0-beta.1");
        // Stable build: stable releases only, never drafts.
        let r = pick_release(LIST, "0.1.0").expect("ok").expect("newer");
        assert_eq!(r.version, "0.2.0");
        assert!(
            r.exe_url
                .as_deref()
                .is_some_and(|u| u.ends_with("/pixtray.exe"))
        );
        assert!(r.sums_url.is_some());
        assert!(
            r.setup_url
                .as_deref()
                .is_some_and(|u| u.ends_with("/pixtray-setup-v0.2.0.exe"))
        );
        assert!(pick_release(LIST, "0.2.0").expect("ok").is_none());
        // Links outside github.com are dropped.
        let one = r#"[{"tag_name":"v0.1.0-beta.2","prerelease":true,"assets":[{"name":"pixtray.exe","browser_download_url":"https://evil.example/x"}]}]"#;
        let r = pick_release(one, "0.1.0-beta.1")
            .expect("ok")
            .expect("newer");
        assert!(r.exe_url.is_none());
        assert!(r.setup_url.is_none());
        assert!(pick_release("not json", "0.1.0").is_err());
    }

    #[test]
    fn checksums_and_schedule() {
        let sums = "aBcd000000000000000000000000000000000000000000000000000000000000  pixtray.exe\n\
                    1111111111111111111111111111111111111111111111111111111111111111 *SHA256SUMS.txt\n";
        assert_eq!(
            sum_for(sums, "PIXTRAY.EXE").as_deref(),
            Some("abcd000000000000000000000000000000000000000000000000000000000000")
        );
        assert!(sum_for(sums, "other.exe").is_none());
        assert!(due(0, 5));
        assert!(!due(1_000, 1_000 + DAY_MS - 1));
        assert!(due(1_000, 1_000 + DAY_MS));
        assert!(due(10_000, 5), "clock went backwards");
    }
}
