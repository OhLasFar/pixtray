//! IPC integration tests (F2): round-trip, concurrent helpers, peer death.

use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pixtray_ipc::{
    Error, Listener, Request, Response, accept_loop, call, connect, recv_response, send_request,
};

fn unique_name(tag: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("pixtray-test-{}-{nanos}-{tag}", std::process::id())
}

fn serve(name: &str, handler: impl Fn(&Request) -> Response + Send + Sync + 'static) {
    let listener = Listener::bind(name).expect("bind test endpoint");
    thread::spawn(move || {
        let _ = accept_loop(&listener, handler);
    });
    // Give the listener a beat to be ready before clients connect.
    thread::sleep(Duration::from_millis(50));
}

#[test]
fn ping_pong_roundtrip() {
    let name = unique_name("rt");
    serve(&name, |req| Response::ok(req.id, serde_json::json!("pong")));

    let mut conn = connect(&name).expect("connect");
    let resp = call(&mut conn, "ping", serde_json::json!({})).expect("call");
    assert_eq!(resp.result, Some(serde_json::json!("pong")));
}

#[test]
fn two_helpers_in_parallel() {
    let name = unique_name("par");
    serve(&name, |req| Response::ok(req.id, serde_json::json!("pong")));

    let mut handles = Vec::new();
    for _ in 0..2 {
        let name = name.clone();
        handles.push(thread::spawn(move || {
            let mut conn = connect(&name).expect("connect");
            for _ in 0..3 {
                call(&mut conn, "ping", serde_json::json!({})).expect("call");
            }
        }));
    }
    for h in handles {
        h.join().expect("client thread");
    }
}

#[test]
fn dead_peer_returns_clean_error() {
    let name = unique_name("dead");
    // Accept one connection then drop it without responding.
    let listener = Listener::bind(&name).expect("bind");
    thread::spawn(move || {
        let _stream = listener.accept().expect("accept");
        // `_stream` is dropped here: client sees EOF mid-call.
    });
    thread::sleep(Duration::from_millis(50));

    let mut conn = connect(&name).expect("connect");
    let err = call(&mut conn, "ping", serde_json::json!({})).expect_err("must fail");
    assert!(
        matches!(err, Error::Io(_)),
        "expected io error, got {err:?}"
    );
}

#[test]
fn version_mismatch_is_reported() {
    let name = unique_name("ver");
    serve(&name, |req| Response::ok(req.id, serde_json::json!("pong")));

    let mut conn = connect(&name).expect("connect");
    let bogus = Request {
        v: 99,
        id: 42,
        method: "ping".to_string(),
        params: serde_json::json!({}),
    };
    send_request(&mut conn, &bogus).expect("send");
    let resp = recv_response(&mut conn).expect("recv").expect("response");
    assert_eq!(
        resp.error.map(|e| e.code),
        Some("VERSION_MISMATCH".to_string())
    );
}

#[test]
fn second_bind_on_same_name_fails() {
    let name = unique_name("dup");
    let _first = Listener::bind(&name).expect("first bind");
    assert!(Listener::bind(&name).is_err(), "duplicate bind must fail");
}
