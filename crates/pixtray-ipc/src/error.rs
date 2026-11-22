//! IPC error type.

/// Failures on the local IPC transport or protocol.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Underlying I/O failure (including a vanished peer).
    #[error("ipc io error: {0}")]
    Io(#[from] std::io::Error),

    /// The peer's protocol version differs from [`crate::PROTOCOL_VERSION`].
    #[error("protocol version mismatch: peer={peer}, local={local}")]
    VersionMismatch {
        /// Version reported by the peer.
        peer: u16,
        /// Version of this build.
        local: u16,
    },

    /// The response could not be decoded.
    #[error("ipc decode error: {0}")]
    Decode(String),

    /// The peer returned a structured error.
    #[error("{0}")]
    Rpc(#[from] crate::proto::RpcError),

    /// The app did not become reachable in time.
    #[error("pixtray app did not answer within the deadline")]
    Timeout,
}

impl From<Error> for pixtray_core::Error {
    fn from(e: Error) -> Self {
        pixtray_core::Error::Ipc(e.to_string())
    }
}
