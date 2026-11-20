use super::*;
use std::io::{Read, Write};

const LIMIT: Duration = Duration::from_secs(2);

fn peer(server: &GatedEmbeddingsServer) -> TcpStream {
    let address = server
        .base_url()
        .strip_prefix("http://")
        .unwrap()
        .parse()
        .unwrap();
    let peer = TcpStream::connect_timeout(&address, LIMIT).unwrap();
    peer.set_read_timeout(Some(LIMIT)).unwrap();
    peer.set_write_timeout(Some(LIMIT)).unwrap();
    peer
}

fn post(peer: &mut TcpStream) {
    let body = br#"{"model":"wire","input":["first","second"]}"#;
    write!(
        peer,
        "POST /v1/embeddings HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .unwrap();
    peer.write_all(body).unwrap();
}

fn closed(peer: &mut TcpStream) {
    match peer.read(&mut [0]) {
        Ok(0) => {}
        Err(error) if error.kind() == io::ErrorKind::ConnectionReset => {}
        other => panic!("expected peer close, got {other:?}"),
    }
}

#[test]
fn valid_response_and_arrival_before_response() {
    let server = GatedEmbeddingsServer::bind().unwrap();
    let mut client = peer(&server);
    post(&mut client);
    let hold = server.next_call(LIMIT).unwrap();
    assert_eq!(hold.call().inputs, ["first", "second"]);
    assert_eq!(hold.call().model, "wire");
    let mut snapshot = server.requests();
    assert_eq!(snapshot, [hold.call().clone()]);
    snapshot.clear();
    assert_eq!(server.requests().len(), 1);
    client
        .set_read_timeout(Some(Duration::from_millis(20)))
        .unwrap();
    assert!(matches!(
        client.read(&mut [0]).unwrap_err().kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    ));
    client.set_read_timeout(Some(LIMIT)).unwrap();
    hold.respond(EmbeddingsReply::Vectors(vec![
        vec![1.0, 0.0],
        vec![0.0, 1.0],
    ]))
    .unwrap();
    let mut raw = String::new();
    client.read_to_string(&mut raw).unwrap();
    let (headers, body) = raw.split_once("\r\n\r\n").unwrap();
    assert!(headers.starts_with("HTTP/1.1 200 OK\r\n"));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(body).unwrap(),
        serde_json::json!({
            "object": "list", "data": [
                {"object":"embedding", "index":0, "embedding":[1.0,0.0]},
                {"object":"embedding", "index":1, "embedding":[0.0,1.0]}
            ]
        })
    );
}

#[test]
fn dropped_hold_cancels_then_next_request_can_respond() {
    let server = GatedEmbeddingsServer::bind().unwrap();
    let mut first = peer(&server);
    post(&mut first);
    drop(server.next_call(LIMIT).unwrap());
    closed(&mut first);
    let mut second = peer(&server);
    post(&mut second);
    let hold = server.next_call(LIMIT).unwrap();
    assert_eq!(hold.call().call, 2);
    hold.respond(EmbeddingsReply::Status(503, "{}".into()))
        .unwrap();
    let mut raw = String::new();
    second.read_to_string(&mut raw).unwrap();
    assert!(raw.starts_with("HTTP/1.1 503 ERROR\r\n"));
}

// These observations establish setup phases, not a replacement for wire assertions.
fn observe(server: &GatedEmbeddingsServer, reached: impl Fn(&State) -> bool) {
    let (state, _) = server
        .shared
        .changed
        .wait_timeout_while(server.shared.lock(), LIMIT, |state| !reached(state))
        .unwrap();
    assert!(reached(&state), "worker did not reach the required phase");
}

fn listener_closed(url: &str) {
    let address = url.strip_prefix("http://").unwrap().parse().unwrap();
    let error = TcpStream::connect_timeout(&address, LIMIT).expect_err("listener must be closed");
    assert_eq!(error.kind(), io::ErrorKind::ConnectionRefused);
}

fn shutdown(server: GatedEmbeddingsServer) {
    let (tx, rx) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        drop(server);
        tx.send(()).unwrap();
    });
    let result = rx.recv_timeout(LIMIT);
    // Bound observation before joining. A truly deadlocked worker still needs the runner timeout.
    result.expect("server shutdown joined its worker");
    worker.join().unwrap();
}

#[test]
fn idle_shutdown_and_bounded_next_call() {
    let server = GatedEmbeddingsServer::bind().unwrap();
    assert!(matches!(
        server.next_call(Duration::ZERO),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    shutdown(server);
}

#[test]
fn unconsumed_arrival_shutdown() {
    let server = GatedEmbeddingsServer::bind().unwrap();
    let mut client = peer(&server);
    post(&mut client);
    assert!(server.wait_for_arrivals(1, LIMIT));
    shutdown(server);
    closed(&mut client);
}

#[test]
fn live_hold_shutdown_rejects_late_response() {
    let server = GatedEmbeddingsServer::bind().unwrap();
    let mut client = peer(&server);
    post(&mut client);
    let hold = server.next_call(LIMIT).unwrap();
    shutdown(server);
    assert_eq!(
        hold.respond(EmbeddingsReply::Vectors(vec![]))
            .unwrap_err()
            .kind(),
        io::ErrorKind::BrokenPipe
    );
    closed(&mut client);
}

#[test]
fn partial_headers_and_body_shutdown() {
    for bytes in [
        &b"POST /v1/embeddings HTTP/1.1\r\nContent-Len"[..],
        &b"POST /v1/embeddings HTTP/1.1\r\nContent-Length: 99\r\n\r\n{"[..],
    ] {
        let server = GatedEmbeddingsServer::bind().unwrap();
        let mut client = peer(&server);
        client.write_all(bytes).unwrap();
        // Require an accepted, registered socket; this does not distinguish header/body reads.
        observe(&server, |state| state.socket.is_some());
        shutdown(server);
        closed(&mut client);
    }
}

#[test]
fn unwind_closes_live_hold_and_listener_in_both_drop_orders() {
    for server_first in [false, true] {
        let server = GatedEmbeddingsServer::bind().unwrap();
        let url = server.base_url().to_owned();
        let mut client = peer(&server);
        post(&mut client);
        let hold = server.next_call(LIMIT).unwrap();
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                if server_first {
                    let _hold = hold;
                    let _server = server;
                    panic!("caller assertion");
                } else {
                    let _server = server;
                    let _hold = hold;
                    panic!("caller assertion");
                }
            }));
            tx.send(result.is_err()).unwrap();
        });
        // A deadlocked destructor cannot be cancelled here; the runner remains the outer bound.
        assert!(
            rx.recv_timeout(LIMIT)
                .expect("unwind finished both destructors")
        );
        worker.join().unwrap();
        closed(&mut client);
        listener_closed(&url);
    }
}

#[test]
fn shutdown_after_response_writing_reached_with_nonreading_peer() {
    let server = GatedEmbeddingsServer::bind().unwrap();
    let url = server.base_url().to_owned();
    let mut client = peer(&server);
    post(&mut client);
    server
        .next_call(LIMIT)
        .unwrap()
        .respond(EmbeddingsReply::Status(503, "x".repeat(16 * 1024 * 1024)))
        .unwrap();
    // A successful header write proves response I/O began while the client read nothing.
    // It does not prove that the kernel blocked the body write at the shutdown instant.
    observe(&server, |state| state.response_header_written);
    shutdown(server);
    listener_closed(&url);
    drop(client);
}

#[test]
fn malformed_and_off_route_requests_leave_valid_control_usable() {
    let server = GatedEmbeddingsServer::bind().unwrap();
    for (method, path, body, status) in [
        ("POST", "/v1/embeddings", "{", 400),
        ("POST", "/v1/embeddings", r#"{"input":["ok",1]}"#, 400),
        ("POST", "/other", r#"{"input":"ok"}"#, 404),
        ("GET", "/v1/embeddings", r#"{"input":"ok"}"#, 404),
    ] {
        let mut client = peer(&server);
        write!(
            client,
            "{method} {path} HTTP/1.1\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut raw = String::new();
        client.read_to_string(&mut raw).unwrap();
        assert!(raw.starts_with(&format!("HTTP/1.1 {status} ERROR\r\n")));
        assert!(server.requests().is_empty());
        assert!(matches!(
            server.next_call(Duration::ZERO),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
    }
    let mut client = peer(&server);
    post(&mut client);
    let hold = server.next_call(LIMIT).unwrap();
    assert_eq!(hold.call().call, 1);
    assert_eq!(hold.call().inputs, ["first", "second"]);
    hold.respond(EmbeddingsReply::Vectors(vec![vec![1.0], vec![2.0]]))
        .unwrap();
    let mut raw = String::new();
    client.read_to_string(&mut raw).unwrap();
    assert!(raw.starts_with("HTTP/1.1 200 OK\r\n"));
    assert_eq!(server.requests().len(), 1);
}
