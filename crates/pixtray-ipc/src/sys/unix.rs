//! Unix domain-socket backend (F4).
//!
//! Endpoint: `$XDG_RUNTIME_DIR/pixtray.sock` with mode 0600 so only the
//! owning uid can connect. Peer identity comes from `SO_PEERCRED` (Linux)
//! and `/proc/<pid>/exe` for the audit log. A stale socket file left by a
//! crashed app is reclaimed after a failed connect probe.

use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;

use crate::Result;
use crate::error::Error;
use crate::peer::PeerInfo;

/// One duplex connection to a peer (client or accepted server side).
pub type Connection = UnixStream;

/// `pixtray.sock` in the runtime dir, or `pixtray-<uid>.sock` when falling
/// back to a shared directory so two accounts do not collide in `/tmp`.
pub fn endpoint_name() -> String {
    if std::env::var_os("XDG_RUNTIME_DIR").is_some() {
        return "pixtray.sock".to_string();
    }
    let uid = unsafe { libc::getuid() };
    format!("pixtray-{uid}.sock")
}

fn socket_path(name: &str) -> Result<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("TMPDIR").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    if dir.as_os_str().is_empty() {
        return Err(Error::Decode("empty runtime dir".to_string()));
    }
    Ok(dir.join(name))
}

/// Bound unix-socket server, mode 0600 (owner only).
pub struct Listener {
    inner: UnixListener,
    /// Keep the path so `Drop` can unlink the socket file.
    path: PathBuf,
}

impl Listener {
    /// Bind the socket; reclaims a stale file, fails if a live app holds it.
    pub fn bind(name: &str) -> Result<Self> {
        let path = socket_path(name)?;
        if path.exists() {
            match UnixStream::connect(&path) {
                Ok(_) => {
                    return Err(Error::Io(std::io::Error::new(
                        std::io::ErrorKind::AddrInUse,
                        format!("{} is held by a running app", path.display()),
                    )));
                }
                Err(_) => std::fs::remove_file(&path)?,
            }
        }
        let inner = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        Ok(Self { inner, path })
    }

    /// Wait for the next client; returns the stream plus peer credentials.
    pub fn accept(&self) -> Result<(Connection, PeerInfo)> {
        let (stream, _) = self.inner.accept()?;
        let peer = peer_info(&stream);
        Ok((stream, peer))
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// `SO_PEERCRED` on Linux: pid/uid/gid of the connecting process, plus the
/// exe path through `/proc`. Other unixes fill nothing for now (v2).
#[cfg(target_os = "linux")]
fn peer_info(stream: &UnixStream) -> PeerInfo {
    use std::os::unix::io::AsRawFd;

    unsafe {
        let mut cred: libc::ucred = std::mem::zeroed();
        let mut len = u32::try_from(std::mem::size_of::<libc::ucred>()).unwrap_or(0);
        let ok = libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut cred).cast(),
            &raw mut len,
        );
        if ok != 0 || cred.pid <= 0 {
            return PeerInfo::default();
        }
        let pid = u32::try_from(cred.pid).ok();
        PeerInfo {
            pid,
            exe_path: pid.and_then(|p| std::fs::read_link(format!("/proc/{p}/exe")).ok()),
            uid: Some(cred.uid),
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn peer_info(_stream: &UnixStream) -> PeerInfo {
    PeerInfo::default()
}

/// Connect to a running app's unix socket.
pub fn connect(name: &str) -> Result<Connection> {
    let path = socket_path(name)?;
    if !path.exists() {
        return Err(Error::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("{} does not exist", path.display()),
        )));
    }
    let stream = UnixStream::connect(&path)?;
    // Without `$XDG_RUNTIME_DIR` the socket sits in a shared directory
    // (`/tmp`), where another account could create it first and pose as
    // PixTray. Only talk to a server running as this user (issue #44).
    #[cfg(target_os = "linux")]
    {
        let me = unsafe { libc::getuid() };
        if let Some(uid) = peer_info(&stream).uid
            && uid != me
        {
            return Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!(
                    "{} is served by another account (uid {uid}); refusing it. Set XDG_RUNTIME_DIR to a private directory.",
                    path.display()
                ),
            )));
        }
    }
    Ok(stream)
}
