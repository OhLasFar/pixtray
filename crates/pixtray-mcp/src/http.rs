//! M9: optional MCP over HTTP on the loopback interface.
//!
//! `POST/GET/DELETE http://127.0.0.1:<port>/mcp` (Streamable HTTP), for
//! clients that prefer a URL or agents in WSL / a container. Off by
//! default. Every request needs `Authorization: Bearer <token>` (401
//! otherwise); `Host` must be a loopback name and a present `Origin` must
//! be a localhost origin (403 otherwise, against DNS rebinding); requests
//! are rate limited (429). Each MCP session gets its own IPC connection to
//! the app, exactly like the stdio helper, so the policy, confirmations
//! and audit are the same. The token never reaches a log line.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};
use tokio_util::sync::CancellationToken;

/// Requests allowed per second (all clients together).
pub const MAX_PER_SECOND: u64 = 60;

/// A new random token: 32 bytes, hex.
#[must_use]
pub fn new_token() -> String {
    let mut b = [0u8; 32];
    if getrandom::fill(&mut b).is_err() {
        // Never fall back to a weak token: an empty one disables HTTP.
        return String::new();
    }
    b.iter().fold(String::with_capacity(64), |mut s, x| {
        use std::fmt::Write as _;
        let _ = write!(s, "{x:02x}");
        s
    })
}

/// Constant-time comparison (the token must not leak through timing).
fn same(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// `true` when the request carries the right bearer token.
#[must_use]
pub fn authorized(header: Option<&HeaderValue>, token: &str) -> bool {
    if token.is_empty() {
        return false;
    }
    header
        .and_then(|h| h.to_str().ok())
        .and_then(|h| {
            h.strip_prefix("Bearer ")
                .or_else(|| h.strip_prefix("bearer "))
        })
        .is_some_and(|t| same(t.trim().as_bytes(), token.as_bytes()))
}

/// `true` for a missing `Origin` or a localhost one (any port).
#[must_use]
pub fn origin_ok(origin: Option<&HeaderValue>) -> bool {
    let Some(o) = origin else { return true };
    let Ok(o) = o.to_str() else { return false };
    let rest = o
        .strip_prefix("http://")
        .or_else(|| o.strip_prefix("https://"));
    let Some(rest) = rest else { return false };
    let host = rest.split(':').next().unwrap_or("");
    let host = if rest.starts_with("[::1]") {
        "[::1]"
    } else {
        host
    };
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

struct Gate {
    token: String,
    /// `second << 32 | count` of the current second.
    window: AtomicU64,
}

impl Gate {
    fn allow(&self) -> bool {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
            & 0xFFFF_FFFF;
        let mut cur = self.window.load(Ordering::Relaxed);
        loop {
            let (sec, n) = (cur >> 32, cur & 0xFFFF_FFFF);
            let next = if sec == now {
                (sec << 32) | (n + 1)
            } else {
                now << 32 | 1
            };
            match self
                .window
                .compare_exchange(cur, next, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => return (next & 0xFFFF_FFFF) <= MAX_PER_SECOND,
                Err(v) => cur = v,
            }
        }
    }
}

fn status(code: StatusCode, msg: &'static str) -> Response {
    let mut r = Response::new(Body::from(msg));
    *r.status_mut() = code;
    if code == StatusCode::UNAUTHORIZED {
        r.headers_mut()
            .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    }
    r
}

async fn guard(State(gate): State<Arc<Gate>>, req: Request, next: Next) -> Response {
    if !origin_ok(req.headers().get(header::ORIGIN)) {
        return status(StatusCode::FORBIDDEN, "origin not allowed");
    }
    if !authorized(req.headers().get(header::AUTHORIZATION), &gate.token) {
        return status(StatusCode::UNAUTHORIZED, "bearer token required");
    }
    if !gate.allow() {
        return status(StatusCode::TOO_MANY_REQUESTS, "slow down");
    }
    next.run(req).await
}

/// Serve MCP on `127.0.0.1:port/mcp` until `stop` is cancelled. Each
/// session gets a fresh IPC connection from `connect`.
pub async fn serve(
    port: u16,
    token: String,
    stop: CancellationToken,
    connect: impl Fn() -> std::io::Result<pixtray_ipc::Connection> + Send + Sync + 'static,
) -> std::io::Result<()> {
    if token.len() < 32 {
        return Err(std::io::Error::other(
            "refusing to serve HTTP without a strong token",
        ));
    }
    let config = StreamableHttpServerConfig::default()
        .with_cancellation_token(stop.child_token())
        .with_allowed_origins([
            "http://localhost:*",
            "http://127.0.0.1:*",
            "https://localhost:*",
        ])
        .with_max_request_body_bytes(1024 * 1024);
    let service = StreamableHttpService::new(
        move || connect().map(crate::server::PixServer::new),
        Arc::new(LocalSessionManager::default()),
        config,
    );
    let gate = Arc::new(Gate {
        token,
        window: AtomicU64::new(0),
    });
    let app = axum::Router::new()
        .nest_service("/mcp", service)
        .layer(axum::middleware::from_fn_with_state(gate, guard));
    // Loopback only, whatever the config says.
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(async move { stop.cancelled().await })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_long_and_random() {
        let (a, b) = (new_token(), new_token());
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
    }

    #[test]
    fn bearer_check() {
        let t = "a".repeat(64);
        let ok = HeaderValue::from_str(&format!("Bearer {t}")).expect("h");
        let bad = HeaderValue::from_static("Bearer nope");
        assert!(authorized(Some(&ok), &t));
        assert!(!authorized(Some(&bad), &t));
        assert!(!authorized(None, &t));
        assert!(!authorized(Some(&ok), ""));
    }

    #[test]
    fn origins() {
        assert!(origin_ok(None));
        for o in [
            "http://localhost:3000",
            "http://127.0.0.1",
            "https://localhost",
            "http://[::1]:8080",
        ] {
            assert!(origin_ok(Some(&HeaderValue::from_static(o))), "{o}");
        }
        for o in [
            "http://evil.example",
            "http://localhost.evil.example",
            "http://127.0.0.1.nip.io",
            "null",
            "file://",
        ] {
            assert!(!origin_ok(Some(&HeaderValue::from_static(o))), "{o}");
        }
    }
}
