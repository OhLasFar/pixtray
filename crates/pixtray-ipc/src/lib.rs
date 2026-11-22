//! Local IPC between the tray app, the `pixtray` CLI and the MCP helper.
//!
//! Windows: `\\.\pipe\pixtray-<name>` restricted to the current user.
//! Unix: a socket in the runtime directory. The transport is `interprocess`
//! local sockets so this crate stays free of `unsafe`.
//!
//! F2 ships the versioned envelope plus length-prefixed JSON framing and a
//! working `ping`. F4 upgrades the endpoint to `pixtray-<SID>` with a DACL
//! limited to the user's SID, reads the peer PID for the audit log, and adds
//! streaming for long-running operations.

mod error;
mod proto;
mod transport;

pub use error::Error;
pub use proto::{PROTOCOL_VERSION, Request, Response, RpcError};
pub use transport::{
    Listener, accept_loop, call, connect, endpoint_name, handle_connection, recv_response,
    send_request,
};

/// One IPC connection (client or accepted server side).
pub type Connection = interprocess::local_socket::Stream;

/// Result alias for IPC operations.
pub type Result<T> = std::result::Result<T, Error>;
