//! Local-socket transport: length-prefixed JSON frames.
//!
//! Frame: `u32` little-endian byte length followed by the UTF-8 JSON
//! envelope. Connections support sequential request/response exchanges;
//! a `None`-returning read means an orderly peer shutdown.

use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

use interprocess::local_socket::{
    GenericNamespaced, ListenerOptions, Stream, ToNsName,
    traits::{Listener as _, Stream as _},
};

use crate::Result;
use crate::error::Error;
use crate::proto::{PROTOCOL_VERSION, Request, Response};

/// Hard cap on a single frame; bulk payloads travel as file paths (F4).
const MAX_FRAME_BYTES: u32 = 8 * 1024 * 1024;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// IPC endpoint name, unique per user on the machine.
///
/// F2 uses the login name. F4 switches to `pixtray-<SID>` plus a DACL so
/// only the owning SID may connect.
pub fn endpoint_name() -> String {
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "user".to_string());
    let user: String = user
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("pixtray-{user}")
}

/// Bound IPC listener, one per running app instance.
///
/// Creating it fails if another live instance holds the name, which doubles
/// as the single-instance guard for `pixtray` with no arguments.
pub struct Listener(interprocess::local_socket::Listener);

impl Listener {
    /// Bind `name` (usually [`endpoint_name`]); fails if already bound.
    pub fn bind(name: &str) -> Result<Self> {
        let ns = name
            .to_ns_name::<GenericNamespaced>()
            .map_err(|e| Error::Decode(format!("bad endpoint name: {e}")))?;
        let inner = ListenerOptions::new().name(ns).create_sync()?;
        Ok(Self(inner))
    }

    /// Wait for the next client connection.
    pub fn accept(&self) -> Result<Stream> {
        Ok(self.0.accept()?)
    }
}

/// Connect to a running app's IPC endpoint.
pub fn connect(name: &str) -> Result<Stream> {
    let ns = name
        .to_ns_name::<GenericNamespaced>()
        .map_err(|e| Error::Decode(format!("bad endpoint name: {e}")))?;
    Ok(Stream::connect(ns)?)
}

/// Server-side dispatch: read one request, run `handler`, write the response.
/// Returns `Ok(false)` when the peer closed the connection.
fn round_trip(stream: &mut Stream, handler: &dyn Fn(&Request) -> Response) -> Result<bool> {
    let Some(frame) = read_frame(stream)? else {
        return Ok(false);
    };
    let req: Request = serde_json::from_slice(&frame).map_err(|e| Error::Decode(e.to_string()))?;
    let resp = if req.v == PROTOCOL_VERSION {
        handler(&req)
    } else {
        Response::err(
            req.id,
            "VERSION_MISMATCH",
            format!("protocol v{} required, got v{}", PROTOCOL_VERSION, req.v),
        )
    };
    write_frame(
        stream,
        &serde_json::to_vec(&resp).map_err(|e| Error::Decode(e.to_string()))?,
    )?;
    Ok(true)
}

/// Serve `handler` on `stream` until the peer disconnects.
/// Handler runs on the calling thread; the app threads connections.
pub fn handle_connection(mut stream: Stream, handler: impl Fn(&Request) -> Response) -> Result<()> {
    while round_trip(&mut stream, &handler)? {}
    Ok(())
}

/// Accept loop: each connection is served on its own thread so several
/// MCP helpers / CLI invocations can coexist (F2). `handler` must be `Sync`
/// because it is shared across connection threads; the app serializes
/// capture operations internally.
pub fn accept_loop(
    listener: &Listener,
    handler: impl Fn(&Request) -> Response + Send + Sync + 'static,
) -> Result<()> {
    let handler = std::sync::Arc::new(handler);
    loop {
        match listener.accept() {
            Ok(stream) => {
                let handler = std::sync::Arc::clone(&handler);
                thread::spawn(move || {
                    let _ = handle_connection(stream, move |req| handler(req));
                });
            }
            Err(e) => return Err(e),
        }
    }
}

/// Send a [`Request`] on an open `stream` (used by [`call`]; exposed for
/// tests that must craft non-standard envelopes).
pub fn send_request(stream: &mut Stream, req: &Request) -> Result<()> {
    write_frame(
        stream,
        &serde_json::to_vec(req).map_err(|e| Error::Decode(e.to_string()))?,
    )
}

/// Read the next [`Response`]; `None` on orderly peer shutdown.
pub fn recv_response(stream: &mut Stream) -> Result<Option<Response>> {
    let frame = read_frame(stream)?;
    match frame {
        Some(f) => Ok(Some(
            serde_json::from_slice(&f).map_err(|e| Error::Decode(e.to_string()))?,
        )),
        None => Ok(None),
    }
}

/// Blocking request/response on an open `stream`.
pub fn call(stream: &mut Stream, method: &str, params: serde_json::Value) -> Result<Response> {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    send_request(stream, &Request::new(id, method, params))?;
    let resp = recv_response(stream)?.ok_or_else(|| {
        Error::Io(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "peer closed the connection without a response",
        ))
    })?;
    if let Some(err) = resp.error {
        if err.code == "VERSION_MISMATCH" {
            return Err(Error::VersionMismatch {
                peer: 0,
                local: PROTOCOL_VERSION,
            });
        }
        return Err(Error::Rpc(err));
    }
    Ok(resp)
}

fn write_frame(stream: &mut Stream, payload: &[u8]) -> Result<()> {
    let len =
        u32::try_from(payload.len()).map_err(|_| Error::Decode("frame too large".to_string()))?;
    stream.write_all(&len.to_le_bytes())?;
    stream.write_all(payload)?;
    stream.flush()?;
    Ok(())
}

fn read_frame(stream: &mut Stream) -> Result<Option<Vec<u8>>> {
    let mut len_buf = [0u8; 4];
    match stream.read_exact(&mut len_buf) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(Error::Io(e)),
    }
    let len = u32::from_le_bytes(len_buf);
    if len > MAX_FRAME_BYTES {
        return Err(Error::Decode(format!(
            "frame exceeds {MAX_FRAME_BYTES} bytes"
        )));
    }
    let mut buf = vec![0u8; len as usize];
    stream.read_exact(&mut buf)?;
    Ok(Some(buf))
}
