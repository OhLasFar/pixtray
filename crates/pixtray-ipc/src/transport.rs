//! Wire layer: length-prefixed JSON frames over the platform connection.
//!
//! Frame: `u32` little-endian byte length followed by the UTF-8 JSON
//! envelope. Connections support sequential request/response exchanges;
//! a `None`-returning read means an orderly peer shutdown. Responses may
//! carry `progress` frames before the terminal `result`/`error` frame for
//! long-running operations (recording progress, F4).

use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

use crate::Result;
use crate::error::Error;
use crate::proto::{PROTOCOL_VERSION, Request, Response};
use crate::sys::{self, Connection, Listener};

/// Hard cap on a single frame; bulk payloads travel as file paths (F4).
const MAX_FRAME_BYTES: u32 = 8 * 1024 * 1024;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Default IPC endpoint name, unique per user on the machine.
///
/// Windows: `pixtray-<SID>` (pipe secured by a DACL limited to that SID).
/// Unix: `pixtray.sock` under `$XDG_RUNTIME_DIR` (mode 0600).
///
/// `PIXTRAY_INSTANCE` (alphanumeric, tests and portable installs only)
/// suffixes the name so an isolated instance never collides with the
/// user's running app. The DACL still restricts the pipe to the user.
pub fn endpoint_name() -> String {
    let base = sys::endpoint_name();
    match std::env::var("PIXTRAY_INSTANCE") {
        Ok(i) if !i.is_empty() && i.len() <= 32 && i.chars().all(|c| c.is_ascii_alphanumeric()) => {
            match base.strip_suffix(".sock") {
                Some(stem) => format!("{stem}-{i}.sock"),
                None => format!("{base}-{i}"),
            }
        }
        _ => base,
    }
}

/// Connect to a running app's IPC endpoint.
pub fn connect(name: &str) -> Result<Connection> {
    sys::connect(name)
}

/// Server-side dispatch: read one request, run `handler`, write the response.
/// Returns `Ok(false)` when the peer closed the connection.
fn round_trip(
    stream: &mut (impl Read + Write),
    handler: &dyn Fn(&Request) -> Response,
) -> Result<bool> {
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
            format!("protocol v{PROTOCOL_VERSION} required, got v{}", req.v),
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
pub fn handle_connection(
    mut stream: Connection,
    handler: impl Fn(&Request) -> Response,
) -> Result<()> {
    while round_trip(&mut stream, &handler)? {}
    Ok(())
}

/// Accept loop: each connection is served on its own thread so several
/// MCP helpers / CLI invocations can coexist (F2). Peer identity (PID, exe)
/// is logged for the audit trail (F4). `handler` must be `Sync` because it
/// is shared across connection threads; the app serializes capture
/// operations internally.
pub fn accept_loop(
    listener: &Listener,
    handler: impl Fn(&Request) -> Response + Send + Sync + 'static,
) -> Result<()> {
    let handler = std::sync::Arc::new(handler);
    loop {
        match listener.accept() {
            Ok((stream, peer)) => {
                tracing::info!(peer = %peer, "ipc client accepted");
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
pub fn send_request(stream: &mut impl Write, req: &Request) -> Result<()> {
    write_frame(
        stream,
        &serde_json::to_vec(req).map_err(|e| Error::Decode(e.to_string()))?,
    )
}

/// Read the next [`Request`]; `None` on orderly peer shutdown.
pub fn recv_request(stream: &mut impl Read) -> Result<Option<Request>> {
    let Some(frame) = read_frame(stream)? else {
        return Ok(None);
    };
    Ok(Some(
        serde_json::from_slice(&frame).map_err(|e| Error::Decode(e.to_string()))?,
    ))
}

/// Write a [`Response`] frame on an open `stream`.
pub fn send_response(stream: &mut impl Write, resp: &Response) -> Result<()> {
    write_frame(
        stream,
        &serde_json::to_vec(resp).map_err(|e| Error::Decode(e.to_string()))?,
    )
}

/// Write a progress frame for request `id` (F4 streaming). The terminal
/// answer is a normal `result`/`error` [`Response`] with the same `id`.
pub fn send_progress(stream: &mut impl Write, id: u64, progress: serde_json::Value) -> Result<()> {
    send_response(stream, &Response::progress(id, progress))
}

/// Read the next [`Response`]; `None` on orderly peer shutdown.
pub fn recv_response(stream: &mut impl Read) -> Result<Option<Response>> {
    let Some(frame) = read_frame(stream)? else {
        return Ok(None);
    };
    Ok(Some(
        serde_json::from_slice(&frame).map_err(|e| Error::Decode(e.to_string()))?,
    ))
}

/// Turn a terminal [`Response`] into `Result`, mapping the structured error.
fn finish(resp: Response) -> Result<Response> {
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

/// Blocking request/response on an open `stream`.
pub fn call(
    stream: &mut (impl Read + Write),
    method: &str,
    params: serde_json::Value,
) -> Result<Response> {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    send_request(stream, &Request::new(id, method, params))?;
    let resp = recv_response(stream)?.ok_or_else(|| {
        Error::Io(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "peer closed the connection without a response",
        ))
    })?;
    finish(resp)
}

/// Like [`call`] but invokes `on_progress` for each `progress` frame the
/// server emits before the terminal response (F4 streaming).
pub fn call_streaming(
    stream: &mut (impl Read + Write),
    method: &str,
    params: serde_json::Value,
    on_progress: &mut dyn FnMut(&serde_json::Value),
) -> Result<Response> {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    send_request(stream, &Request::new(id, method, params))?;
    loop {
        let resp = recv_response(stream)?.ok_or_else(|| {
            Error::Io(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "peer closed the connection mid-stream",
            ))
        })?;
        if let Some(progress) = &resp.progress {
            if resp.result.is_none() && resp.error.is_none() {
                on_progress(progress);
                continue;
            }
        }
        return finish(resp);
    }
}

fn write_frame(stream: &mut impl Write, payload: &[u8]) -> Result<()> {
    // Same limit as the reader: never send what the other side drops
    // (ROB-01).
    let len = u32::try_from(payload.len())
        .ok()
        .filter(|l| *l <= MAX_FRAME_BYTES)
        .ok_or_else(|| Error::Decode(format!("frame exceeds {MAX_FRAME_BYTES} bytes")))?;
    stream.write_all(&len.to_le_bytes())?;
    stream.write_all(payload)?;
    stream.flush()?;
    Ok(())
}

/// Read one frame; `Ok(None)` on a clean EOF before the length prefix.
/// A `len` above [`MAX_FRAME_BYTES`] is rejected without allocating.
fn read_frame(stream: &mut impl Read) -> Result<Option<Vec<u8>>> {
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

/// Parser entry points shared by the `cargo-fuzz` target and the
/// deterministic corpus test. Hidden API, not semver-stable.
#[doc(hidden)]
pub mod fuzz {
    use std::io::Cursor;

    /// Feed `data` to the frame parser as a byte stream, frame after frame.
    /// Must never panic on arbitrary input.
    pub fn decode_frames(data: &[u8]) {
        let mut cursor = Cursor::new(data);
        while let Ok(Some(_)) = super::read_frame(&mut cursor) {}
    }

    /// Feed `data` to the request decoder. Must never panic.
    pub fn decode_request(data: &[u8]) {
        let _ = serde_json::from_slice::<crate::proto::Request>(data);
        let _ = serde_json::from_slice::<crate::proto::Response>(data);
    }
}
