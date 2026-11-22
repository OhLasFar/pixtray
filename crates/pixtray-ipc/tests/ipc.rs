//! IPC integration tests: round-trip, concurrent helpers, peer death,
//! version mismatch, streaming, and peer audit (F4).

use std::io::Write;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pixtray_ipc::{
    Error, Listener, Request, Response, accept_loop, call, call_streaming, connect, recv_request,
    recv_response, send_progress, send_request, send_response,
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
        let (_stream, _peer) = listener.accept().expect("accept");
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

#[test]
fn accept_reports_peer_process_id() {
    let name = unique_name("peer");
    let listener = Listener::bind(&name).expect("bind");
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let (_stream, peer) = listener.accept().expect("accept");
        tx.send(peer).expect("send peer");
    });
    thread::sleep(Duration::from_millis(50));

    let _conn = connect(&name).expect("connect");
    let peer = rx.recv_timeout(Duration::from_secs(2)).expect("peer info");
    // Client is this same test process, so the audited pid must be ours.
    assert_eq!(peer.pid, Some(std::process::id()));
}

#[test]
fn streaming_progress_frames() {
    let name = unique_name("stream");
    let listener = Listener::bind(&name).expect("bind");
    thread::spawn(move || {
        let (mut stream, _peer) = listener.accept().expect("accept");
        let req = recv_request(&mut stream).expect("recv").expect("request");
        for step in 0..3u32 {
            send_progress(
                &mut stream,
                req.id,
                serde_json::json!({ "done": step, "total": 3 }),
            )
            .expect("progress");
        }
        send_response(
            &mut stream,
            &Response::ok(req.id, serde_json::json!("done")),
        )
        .expect("terminal");
    });
    thread::sleep(Duration::from_millis(50));

    let mut conn = connect(&name).expect("connect");
    let mut seen = Vec::new();
    let mut on_progress = |p: &serde_json::Value| seen.push(p.clone());
    let resp = call_streaming(&mut conn, "record", serde_json::json!({}), &mut on_progress)
        .expect("streaming call");
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[2]["done"], serde_json::json!(2));
    assert_eq!(resp.result, Some(serde_json::json!("done")));
}

#[test]
fn garbage_frames_do_not_panic_the_server() {
    let name = unique_name("fuzz");
    serve(&name, |req| Response::ok(req.id, serde_json::json!("pong")));

    let mut conn = connect(&name).expect("connect");
    // Absurd length prefix then garbage, in a single write so it lands before
    // the server reacts; the server must close cleanly, not panic or allocate.
    let mut junk = u32::MAX.to_le_bytes().to_vec();
    junk.extend_from_slice(&[0xAA; 64]);
    let _ = conn.write_all(&junk);

    // Either a clean EOF or a transport error, never a hang or a result.
    match recv_response(&mut conn) {
        Err(_) | Ok(None) => {}
        Ok(Some(resp)) => panic!("server answered garbage: {resp:?}"),
    }

    // The endpoint still serves well-formed clients afterwards.
    let mut conn2 = connect(&name).expect("reconnect");
    let resp = call(&mut conn2, "ping", serde_json::json!({})).expect("call");
    assert_eq!(resp.result, Some(serde_json::json!("pong")));
}

/// Deterministic corpus hammering the same parser the libfuzzer target uses
/// (`fuzz/fuzz_targets/frame_parser.rs`). Keeps the fuzzed code path covered
/// in CI without needing a nightly toolchain.
#[test]
fn parser_survives_arbitrary_bytes() {
    let mut state = 0x853c_49e6_748f_ea9b_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..512 {
        let len = (next() % 2048) as usize;
        let data: Vec<u8> = (0..len).map(|_| next().to_le_bytes()[0]).collect();
        pixtray_ipc::fuzz::decode_frames(&data);
        pixtray_ipc::fuzz::decode_request(&data);
    }
    // Structured edge cases: valid frame of max size, len=0, truncated.
    pixtray_ipc::fuzz::decode_frames(&u32::MAX.to_le_bytes());
    pixtray_ipc::fuzz::decode_frames(&0u32.to_le_bytes());
    pixtray_ipc::fuzz::decode_frames(&[7, 0, 0]);
}
