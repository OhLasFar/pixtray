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
//!
//! B5: `GET /b/<bundle_id>[/<file>]?t=<signed token>` serves a bundle to
//! an agent that cannot read the Windows disk (SSH tunnel, remote box).
//! No bearer token there: the signed, short-lived token is the credential
//! (see [`crate::links`]). The app checks it and masks the images, so a
//! link shows exactly what `bundle_get` would.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::{Path, Request, State};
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

/// `true` when the request names a loopback host (SEC-12, against DNS
/// rebinding): `localhost`, `127.0.0.1`, `[::1]` or Docker's
/// `host.docker.internal`, any port. HTTP/2 sends it as the URI authority.
#[must_use]
pub fn host_ok(host: Option<&HeaderValue>, authority: Option<&str>) -> bool {
    let Some(h) = host.and_then(|h| h.to_str().ok()).or(authority) else {
        return false;
    };
    let h = h.trim().to_ascii_lowercase();
    let name = if h.starts_with("[::1]") {
        "[::1]"
    } else {
        h.split(':').next().unwrap_or("")
    };
    let rest = &h[name.len()..];
    let port_ok = rest.is_empty()
        || rest
            .strip_prefix(':')
            .is_some_and(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
    port_ok
        && matches!(
            name,
            "localhost" | "127.0.0.1" | "[::1]" | "host.docker.internal"
        )
}

async fn guard(State(gate): State<Arc<Gate>>, req: Request, next: Next) -> Response {
    if !host_ok(
        req.headers().get(header::HOST),
        req.uri()
            .authority()
            .map(axum::http::uri::Authority::as_str),
    ) {
        return status(StatusCode::FORBIDDEN, "host not allowed");
    }
    if !origin_ok(req.headers().get(header::ORIGIN)) {
        return status(StatusCode::FORBIDDEN, "origin not allowed");
    }
    // B5 links carry their own signed token instead of the bearer one.
    if req.uri().path().starts_with("/b/") {
        if !gate.allow() {
            return status(StatusCode::TOO_MANY_REQUESTS, "slow down");
        }
        return next.run(req).await;
    }
    if !authorized(req.headers().get(header::AUTHORIZATION), &gate.token) {
        return status(StatusCode::UNAUTHORIZED, "bearer token required");
    }
    if !gate.allow() {
        return status(StatusCode::TOO_MANY_REQUESTS, "slow down");
    }
    next.run(req).await
}

type Connect = Arc<dyn Fn() -> std::io::Result<pixtray_ipc::Connection> + Send + Sync>;

/// `t=` from a query string.
fn query_token(q: Option<&str>) -> String {
    q.unwrap_or("")
        .split('&')
        .find_map(|kv| kv.strip_prefix("t="))
        .unwrap_or("")
        .chars()
        .take(200)
        .collect()
}

/// B5: ask the app for a bundle part over IPC (blocking, off the runtime).
async fn bundle_part(connect: Connect, id: String, file: Option<String>, t: String) -> Response {
    let res = tokio::task::spawn_blocking(move || {
        let mut conn = connect().map_err(|e| ("UNAVAILABLE".to_string(), e.to_string()))?;
        pixtray_ipc::call(
            &mut conn,
            "bundle.link_read",
            serde_json::json!({ "bundle_id": id, "file": file, "t": t }),
        )
        .map(|r| r.result.unwrap_or_default())
        .map_err(|e| match e {
            pixtray_ipc::Error::Rpc(r) => (r.code, r.message),
            other => ("UNAVAILABLE".to_string(), other.to_string()),
        })
    })
    .await;
    let v = match res {
        Ok(Ok(v)) => v,
        Ok(Err((code, _))) => {
            let (s, msg) = match code.as_str() {
                "LINK_EXPIRED" => (StatusCode::GONE, "link expired"),
                "LINK_INVALID" | "DENIED_BY_POLICY" => (StatusCode::FORBIDDEN, "link refused"),
                "NOT_FOUND" | "INVALID_ARGUMENT" => (StatusCode::NOT_FOUND, "not found"),
                "MCP_DISABLED" => (StatusCode::SERVICE_UNAVAILABLE, "agents are off"),
                _ => (StatusCode::SERVICE_UNAVAILABLE, "PixTray is not answering"),
            };
            return status(s, msg);
        }
        Err(_) => return status(StatusCode::INTERNAL_SERVER_ERROR, "internal error"),
    };
    let mime = v
        .get("mime")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("application/octet-stream")
        .to_string();
    let body = if let Some(t) = v.get("text").and_then(serde_json::Value::as_str) {
        t.as_bytes().to_vec()
    } else {
        {
            use base64::Engine as _;
            let data = v
                .get("data")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let Ok(b) = base64::engine::general_purpose::STANDARD.decode(data) else {
                return status(StatusCode::INTERNAL_SERVER_ERROR, "internal error");
            };
            b
        }
    };
    let mut r = Response::new(Body::from(body));
    if let Ok(h) = HeaderValue::from_str(&mime) {
        r.headers_mut().insert(header::CONTENT_TYPE, h);
    }
    // Links are short-lived and masked on the fly: never cache them.
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    r
}

/// Serve MCP on `127.0.0.1:port/mcp` until `stop` is cancelled. Each
/// session gets a fresh IPC connection from `connect`.
pub async fn serve(
    port: u16,
    token: String,
    stop: CancellationToken,
    connect: impl Fn() -> std::io::Result<pixtray_ipc::Connection> + Send + Sync + 'static,
) -> std::io::Result<()> {
    let connect: Connect = Arc::new(connect);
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
    let c_mcp = connect.clone();
    let service = StreamableHttpService::new(
        move || c_mcp().map(crate::server::PixServer::new),
        Arc::new(LocalSessionManager::default()),
        config,
    );
    let gate = Arc::new(Gate {
        token,
        window: AtomicU64::new(0),
    });
    let (c1, c2) = (connect.clone(), connect);
    let app = axum::Router::new()
        .nest_service("/mcp", service)
        .route(
            "/b/{id}",
            axum::routing::get(move |Path(id): Path<String>, req: Request| {
                let t = query_token(req.uri().query());
                bundle_part(c1.clone(), id, None, t)
            }),
        )
        .route(
            "/b/{id}/{file}",
            axum::routing::get(
                move |Path((id, file)): Path<(String, String)>, req: Request| {
                    let t = query_token(req.uri().query());
                    bundle_part(c2.clone(), id, Some(file), t)
                },
            ),
        )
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
    fn link_token_from_query() {
        assert_eq!(query_token(Some("t=123.abc")), "123.abc");
        assert_eq!(query_token(Some("x=1&t=9.f")), "9.f");
        assert_eq!(query_token(None), "");
        assert_eq!(query_token(Some("tt=1")), "");
    }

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
    fn hosts() {
        let h = |s: &'static str| HeaderValue::from_static(s);
        for ok in [
            "127.0.0.1:39120",
            "localhost:39120",
            "[::1]:39120",
            "localhost",
            "host.docker.internal:39120",
        ] {
            assert!(host_ok(Some(&h(ok)), None), "{ok}");
        }
        for bad in [
            "evil.example:39120",
            "127.0.0.1.nip.io:39120",
            "localhost.evil.example",
            "127.0.0.1:abc",
            "",
        ] {
            assert!(!host_ok(Some(&h(bad)), None), "{bad}");
        }
        assert!(!host_ok(None, None));
        assert!(host_ok(None, Some("127.0.0.1:39120")));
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
