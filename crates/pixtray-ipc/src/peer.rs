//! Identity of a connected IPC peer, collected at accept time for the audit
//! log (F4). Best effort: individual fields are `None` when the OS could not
//! provide them.

use std::fmt;
use std::path::PathBuf;

/// What the server knows about the process on the other end of a connection.
///
/// Windows fills `pid` via `GetNamedPipeClientProcessId` and `exe_path` via
/// `QueryFullProcessImageNameW`. Linux fills `pid`/`uid` via `SO_PEERCRED`
/// and `exe_path` via `/proc/<pid>/exe`.
#[derive(Debug, Clone, Default)]
pub struct PeerInfo {
    /// OS process id of the client, if known.
    pub pid: Option<u32>,
    /// Resolved executable image path of the client, if known.
    pub exe_path: Option<PathBuf>,
    /// Unix uid of the client (`SO_PEERCRED`); always `None` on Windows.
    pub uid: Option<u32>,
}

impl PeerInfo {
    /// `true` when nothing could be determined about the peer.
    pub fn is_empty(&self) -> bool {
        self.pid.is_none() && self.exe_path.is_none() && self.uid.is_none()
    }
}

impl fmt::Display for PeerInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        let mut part = |f: &mut fmt::Formatter<'_>, label: &str, value: &dyn fmt::Display| {
            if !std::mem::replace(&mut first, false) {
                write!(f, " ")?;
            }
            write!(f, "{label}={value}")
        };
        if let Some(pid) = self.pid {
            part(f, "pid", &pid)?;
        }
        if let Some(exe) = &self.exe_path {
            part(f, "exe", &exe.display())?;
        }
        if let Some(uid) = self.uid {
            part(f, "uid", &uid)?;
        }
        if first {
            write!(f, "unknown")?;
        }
        Ok(())
    }
}
