//! Windows named-pipe backend (F4).
//!
//! Endpoint: `\\.\pipe\<name>` where the default name is `pixtray-<SID>`.
//! Every pipe instance is created with a DACL (`D:P(A;;GA;;;<SID>)`) that
//! grants access to the current user's SID only, `PIPE_REJECT_REMOTE_CLIENTS`
//! keeps remote sessions out, and the first instance uses
//! `FILE_FLAG_FIRST_PIPE_INSTANCE` so a squatted pipe name fails the bind and
//! doubles as the single-instance guard.
//!
//! Accept path: one server instance is kept pending; `ConnectNamedPipe`
//! returns when a client attaches, the peer PID is read for the audit log,
//! and a fresh pending instance is created for the next client. A client that
//! hits `ERROR_PIPE_BUSY` during the hand-off retries through
//! `WaitNamedPipe`.

use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    WaitNamedPipeW,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};

use crate::Result;
use crate::error::Error;
use crate::peer::PeerInfo;

/// `ERROR_PIPE_BUSY`: all server instances are momentarily taken.
const ERROR_PIPE_BUSY_I32: i32 = 231;
/// `ERROR_PIPE_CONNECTED` from `ConnectNamedPipe`: client attached already.
const ERROR_PIPE_CONNECTED_U32: u32 = 535;
/// How long a client retries a busy pipe before giving up.
const BUSY_RETRY_BUDGET: Duration = Duration::from_secs(5);

/// One duplex connection to a peer (client or accepted server side).
pub type Connection = File;

/// `pixtray-<SID of the current user>`; unique per account, DACL-compatible.
///
/// Falls back to the login name if the token query fails, so the error only
/// surfaces at bind/connect time rather than here.
pub fn endpoint_name() -> String {
    if let Ok(sid) = current_user_sid() {
        return format!("pixtray-{sid}");
    }
    tracing::warn!("could not read user SID; IPC endpoint falls back to login name");
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".to_string());
    format!("pixtray-{}", sanitize(&user))
}

fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn pipe_path(name: &str) -> String {
    format!(r"\\.\pipe\{name}")
}

fn pipe_path_wide(name: &str) -> Vec<u16> {
    OsStr::new(&pipe_path(name))
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn io_err(context: &str) -> Error {
    let e = std::io::Error::last_os_error();
    Error::Io(std::io::Error::new(e.kind(), format!("{context}: {e}")))
}

/// Closes a Win32 handle on drop.
struct HandleGuard(HANDLE);

impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CloseHandle(self.0) };
        }
    }
}

/// Frees a `LocalAlloc` security descriptor on drop.
struct OwnedSd(*mut core::ffi::c_void);

impl Drop for OwnedSd {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { LocalFree(self.0.cast()) };
        }
    }
}

/// SID string of the account owning this process, e.g. `S-1-5-21-...`.
fn current_user_sid() -> Result<String> {
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) == 0 {
            return Err(io_err("OpenProcessToken"));
        }
        let _token = HandleGuard(token);

        let mut len = 0u32;
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &raw mut len);
        if len == 0 {
            return Err(io_err("GetTokenInformation size"));
        }
        // Buffer as u64 so the token data is 8-aligned for TOKEN_USER.
        let words = len as usize / 8 + 1;
        let mut buf = vec![0u64; words];
        if GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), len, &raw mut len) == 0 {
            return Err(io_err("GetTokenInformation"));
        }
        let user = &*buf.as_ptr().cast::<TOKEN_USER>();

        let mut sid_w = std::ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &raw mut sid_w) == 0 {
            return Err(io_err("ConvertSidToStringSidW"));
        }
        let mut n = 0usize;
        while *sid_w.add(n) != 0 {
            n += 1;
        }
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(sid_w, n));
        LocalFree(sid_w.cast());
        Ok(sid)
    }
}

/// Security attributes restricting the pipe to the calling user's SID.
fn pipe_security(sid: &str) -> Result<(SECURITY_ATTRIBUTES, OwnedSd)> {
    // D:P  protected DACL (no inheritance)
    // (A;;GA;;;<sid>)  allow GENERIC_ALL to the user SID only
    let sddl = format!("D:P(A;;GA;;;{sid})");
    let sddl_w: Vec<u16> = OsStr::new(&sddl)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let mut sd = std::ptr::null_mut();
        let mut sd_len = 0u32;
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl_w.as_ptr(),
            SDDL_REVISION_1,
            &raw mut sd,
            &raw mut sd_len,
        ) == 0
        {
            return Err(io_err(
                "ConvertStringSecurityDescriptorToSecurityDescriptorW",
            ));
        }
        let sd = OwnedSd(sd);
        let sa = SECURITY_ATTRIBUTES {
            nLength: u32::try_from(std::mem::size_of::<SECURITY_ATTRIBUTES>())
                .map_err(|_| Error::Decode("SECURITY_ATTRIBUTES size".to_string()))?,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: 0,
        };
        Ok((sa, sd))
    }
}

/// Bound pipe server. One pending instance at a time; `accept` hands each
/// connected instance to the caller and immediately recreates a pending one.
pub struct Listener {
    wide: Vec<u16>,
    sa: SECURITY_ATTRIBUTES,
    /// Holds the SD pointed to by `sa.lpSecurityDescriptor`; must outlive `sa`.
    #[allow(dead_code)]
    sd: OwnedSd,
    pending: Mutex<Option<File>>,
}

// SAFETY: `sa`/`sd` are only ever read after construction (the SD memory is
// owned by `sd` and immutable), and `pending` is guarded by its `Mutex`, so
// sharing `&Listener` across threads is sound.
unsafe impl Send for Listener {}
// SAFETY: see `Send`.
unsafe impl Sync for Listener {}

impl Listener {
    /// Bind `\\.\pipe\<name>` restricted to the current user's SID.
    ///
    /// Fails when the name is already taken: `FILE_FLAG_FIRST_PIPE_INSTANCE`
    /// makes the first `CreateNamedPipeW` fail if a pipe with this name
    /// exists, which covers both single-instance and squat protection.
    pub fn bind(name: &str) -> Result<Self> {
        let sid = current_user_sid()?;
        let (sa, sd) = pipe_security(&sid)?;
        let listener = Self {
            wide: pipe_path_wide(name),
            sa,
            sd,
            pending: Mutex::new(None),
        };
        let first = listener.create_instance(true)?;
        *listener
            .pending
            .lock()
            .map_err(|_| Error::Decode("listener lock poisoned".to_string()))? = Some(first);
        Ok(listener)
    }

    fn create_instance(&self, first: bool) -> Result<File> {
        let open_mode = if first {
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE
        } else {
            PIPE_ACCESS_DUPLEX
        };
        let h = unsafe {
            CreateNamedPipeW(
                self.wide.as_ptr(),
                open_mode,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                64 * 1024,
                64 * 1024,
                0,
                &raw const self.sa,
            )
        };
        if h == INVALID_HANDLE_VALUE || h.is_null() {
            return Err(io_err("CreateNamedPipeW"));
        }
        Ok(unsafe { File::from_raw_handle(h) })
    }

    /// Wait for the next client; returns the stream plus audited peer info.
    pub fn accept(&self) -> Result<(Connection, PeerInfo)> {
        let pending = self
            .pending
            .lock()
            .map_err(|_| Error::Decode("listener lock poisoned".to_string()))?
            .take()
            .ok_or_else(|| Error::Decode("listener has no pending instance".to_string()))?;
        let ok = unsafe { ConnectNamedPipe(pending.as_raw_handle(), std::ptr::null_mut()) };
        if ok == 0 && unsafe { GetLastError() } != ERROR_PIPE_CONNECTED_U32 {
            return Err(io_err("ConnectNamedPipe"));
        }
        let peer = peer_info(pending.as_raw_handle());
        let next = self.create_instance(false)?;
        *self
            .pending
            .lock()
            .map_err(|_| Error::Decode("listener lock poisoned".to_string()))? = Some(next);
        Ok((pending, peer))
    }
}

/// Peer PID via `GetNamedPipeClientProcessId`, then the exe image path for
/// the audit log. Best effort: `None` fields when Windows declines.
fn peer_info(pipe: HANDLE) -> PeerInfo {
    unsafe {
        let mut pid = 0u32;
        if GetNamedPipeClientProcessId(pipe, &raw mut pid) == 0 || pid == 0 {
            return PeerInfo::default();
        }
        PeerInfo {
            pid: Some(pid),
            exe_path: exe_path_of(pid),
            uid: None,
        }
    }
}

fn exe_path_of(pid: u32) -> Option<PathBuf> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let _proc = HandleGuard(h);
        let mut buf = [0u16; 1024];
        let mut len = u32::try_from(buf.len()).ok()?;
        if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &raw mut len) == 0 {
            return None;
        }
        Some(PathBuf::from(String::from_utf16_lossy(
            &buf[..len as usize],
        )))
    }
}

/// Connect to `\\.\pipe\<name>`; retries `ERROR_PIPE_BUSY` for a few seconds
/// while the server swaps its pending instance.
pub fn connect(name: &str) -> Result<Connection> {
    let path = pipe_path(name);
    let deadline = Instant::now() + BUSY_RETRY_BUDGET;
    loop {
        match OpenOptions::new().read(true).write(true).open(&path) {
            Ok(f) => return Ok(f),
            Err(e) => {
                if e.raw_os_error() != Some(ERROR_PIPE_BUSY_I32) || Instant::now() >= deadline {
                    return Err(Error::Io(e));
                }
                let wide = pipe_path_wide(name);
                unsafe { WaitNamedPipeW(wide.as_ptr(), 100) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACL, DACL_SECURITY_INFORMATION, GetAce, GetKernelObjectSecurity,
        GetSecurityDescriptorDacl,
    };

    use super::*;

    /// The bound pipe must carry exactly the DACL we built: one ACE granting
    /// the current user's SID, nothing else.
    #[test]
    fn bind_applies_user_only_dacl() {
        let name = format!("pixtray-test-dacl-{}", std::process::id());
        let listener = Listener::bind(&name).expect("bind");
        let guard = listener.pending.lock().expect("lock");
        let h = guard.as_ref().expect("pending instance").as_raw_handle();

        unsafe {
            let mut needed = 0u32;
            GetKernelObjectSecurity(
                h,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                0,
                &raw mut needed,
            );
            assert!(needed > 0, "no security descriptor on the pipe");
            let mut buf = vec![0u64; needed as usize / 8 + 1];
            assert_ne!(
                GetKernelObjectSecurity(
                    h,
                    DACL_SECURITY_INFORMATION,
                    buf.as_mut_ptr().cast(),
                    needed,
                    &raw mut needed,
                ),
                0
            );

            let mut present = 0;
            let mut acl: *mut ACL = std::ptr::null_mut();
            let mut defaulted = 0;
            assert_ne!(
                GetSecurityDescriptorDacl(
                    buf.as_mut_ptr().cast(),
                    &raw mut present,
                    &raw mut acl,
                    &raw mut defaulted,
                ),
                0
            );
            assert_ne!(present, 0, "pipe has no DACL");
            assert!(!acl.is_null());
            assert_eq!((*acl).AceCount, 1, "DACL must hold exactly one ACE");

            let mut ace: *mut core::ffi::c_void = std::ptr::null_mut();
            assert_ne!(GetAce(acl, 0, &raw mut ace), 0);
            let ace = &*ace.cast::<ACCESS_ALLOWED_ACE>();
            // The SID begins in-place at the SidStart field.
            let mut sid_w = std::ptr::null_mut();
            assert_ne!(
                ConvertSidToStringSidW((&raw const ace.SidStart).cast_mut().cast(), &raw mut sid_w),
                0
            );
            let mut n = 0usize;
            while *sid_w.add(n) != 0 {
                n += 1;
            }
            let ace_sid = String::from_utf16_lossy(std::slice::from_raw_parts(sid_w, n));
            LocalFree(sid_w.cast());
            assert_eq!(ace_sid, current_user_sid().expect("own sid"));
        }
    }
}
