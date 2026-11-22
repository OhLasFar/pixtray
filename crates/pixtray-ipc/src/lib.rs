//! Local IPC between the tray app, the `pixtray` CLI and the MCP helper.
//!
//! Windows: `\\.\pipe\pixtray-<SID>` with a DACL limited to the owning user
//! SID; the client PID and exe path are read for the audit log (F4).
//! Unix: `$XDG_RUNTIME_DIR/pixtray.sock` mode 0600 plus `SO_PEERCRED`.
//!
//! The envelope is versioned (`{v, id, method, params}` to `{id, result |
//! error}`) over length-prefixed JSON frames capped at 8 MiB. Bulk payloads
//! travel as file paths, never inline. Responses may emit `progress` frames
//! before the terminal one for long-running operations.

mod error;
mod peer;
mod proto;
mod sys;
mod transport;

pub use error::Error;
pub use peer::PeerInfo;
pub use proto::{PROTOCOL_VERSION, Request, Response, RpcError};
pub use sys::{Connection, Listener};
pub use transport::{
    accept_loop, call, call_streaming, connect, endpoint_name, fuzz, handle_connection,
    recv_request, recv_response, send_progress, send_request, send_response,
};

/// Result alias for IPC operations.
pub type Result<T> = std::result::Result<T, Error>;
