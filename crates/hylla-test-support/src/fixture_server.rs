//! The ONE openai-compat loopback WIRE fixture (SF1a / DL-190).
//!
//! Lives here, not in a consumer crate, because it had already forked: two
//! `#[cfg(test)]`-private copies inside `hylla-llm` alone
//! (`openai_compat.rs` and `guard.rs`) had diverged on the non-2xx reason
//! phrase. Same behaviour to a status-parsing client, different bytes on the
//! wire — the exact drift this consolidation kills.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Drains request line, headers and body off `stream`.
///
/// The body must leave the socket even where the reply ignores it: leftover
/// bytes wedge clients that reuse a connection. The request line comes back so
/// an endpoint can refuse a method or path it does not serve.
fn read_request(stream: &TcpStream) -> (String, Vec<(String, String)>, Vec<u8>) {
    let mut reader = BufReader::new(stream.try_clone().expect("clone stream for read"));
    let mut request_line = String::new();
    let mut headers = Vec::new();
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).unwrap_or(0);
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if request_line.is_empty() {
            request_line = line.trim_end().to_string();
            continue;
        }
        if let Some((name, value)) = line.trim_end().split_once(':') {
            let name = name.trim().to_ascii_lowercase();
            if name == "content-length" {
                content_length = value.trim().parse().unwrap_or(0);
            }
            headers.push((name, value.trim().to_owned()));
        }
    }
    let mut body = vec![0u8; content_length];
    // A short read means the peer hung up mid-body; the caller answers on the
    // truncated bytes rather than killing this detached thread.
    let _ = reader.read_exact(&mut body);
    (request_line, headers, body)
}

/// Reason phrase for `status`.
///
/// Single-sourced so no endpoint here can drift into answering a non-2xx with
/// `OK` — bytes that read identical to a status-parsing client while hiding a
/// wire-level divergence between fixtures.
fn reason_phrase(status: u16) -> &'static str {
    if (200..300).contains(&status) {
        "OK"
    } else {
        "ERROR"
    }
}

/// Spins up a one-shot HTTP/1.1 server on an OS-assigned loopback port,
/// accepts exactly one connection, and replays `status`/`body` verbatim.
/// Returns its `http://addr` base URL.
///
/// SINGLE shared substrate (DL-190) — **copying this anywhere recreates the
/// two-diverged-copies defect it was consolidated to end.**
///
/// A **WIRE** fixture, NOT a model double: it never branches on request
/// content and never synthesizes provider-shaped data, so it cannot be cited
/// as evidence of model or provider semantics. It exists so an adapter's
/// URL formation, HTTP send, status branch, JSON decode and empty-result
/// guards run under the fast tier against exact bytes captured from a real
/// provider — coverage the `#[ignore]`d live tier cannot supply (opt-in,
/// skipped by the merge gate).
///
/// `std::net` only — deliberately no mock-HTTP crate anywhere in the tree.
pub fn spawn_fixture_server(status: u16, body: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback port");
    let addr = listener.local_addr().expect("read bound addr");

    std::thread::spawn(move || {
        let (stream, _) = match listener.accept() {
            Ok(pair) => pair,
            // Test process exit racing the listener teardown is the only
            // realistic cause; there is no result to report to (this runs
            // detached on a background thread), so this is an intentional
            // no-op rather than a panic that would only kill this thread.
            Err(_) => return,
        };
        // Request is read and discarded: this entry point replays `body`
        // verbatim, serves whatever route the caller dials, and never branches
        // on what was posted.
        let _ = read_request(&stream);

        let mut stream = stream;
        let header = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n",
            reason = reason_phrase(status),
            len = body.len(),
        );
        // Best-effort write on a detached background thread — if the test
        // has already dropped its client, there is nowhere to surface a
        // write failure, so it's intentionally not propagated.
        let _ = stream.write_all(header.as_bytes());
        let _ = stream.write_all(&body);
    });

    format!("http://{addr}")
}

/// Spins up a MULTI-connection server on an OS-assigned loopback port,
/// replaying `status`/`body` verbatim to EVERY connection. Returns its
/// `http://addr` base URL.
///
/// The multi-connection sibling of [`spawn_fixture_server`], for callers that
/// issue several requests against one endpoint — a bisect recursion splits a
/// batch into halves then singletons, each its own `Connection: close` request,
/// and the one-shot port is gone after the first.
///
/// Byte REPLAY, like the one-shot: same bytes to every connection, no branch on
/// request content, no synthesized provider-shaped values, so it is a **WIRE**
/// fixture and cannot be cited as evidence of provider semantics. Route-agnostic
/// for the same reason the one-shot is — the caller's bytes decide the reply,
/// so this serves whatever path is dialed.
///
/// `std::net` only — deliberately no mock-HTTP crate anywhere in the tree.
pub fn spawn_repeating_fixture_server(status: u16, body: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback port");
    let addr = listener.local_addr().expect("read bound addr");

    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let _ = read_request(&stream);
            let header = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n",
                reason = reason_phrase(status),
                len = body.len(),
            );
            // Best-effort write on a detached background thread — a client that
            // already hung up leaves nowhere to surface a write failure.
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body);
        }
    });

    format!("http://{addr}")
}

/// One request this fixture received, as it arrived on the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedRequest {
    /// The HTTP request line, e.g. `POST /v1/chat/completions HTTP/1.1`.
    pub request_line: String,
    /// Every header in arrival order, names lowercased, values trimmed.
    pub headers: Vec<(String, String)>,
    /// The request body bytes, undecoded.
    pub body: Vec<u8>,
}

impl RecordedRequest {
    /// Every value sent under `name`, matched case-insensitively.
    #[must_use]
    pub fn header_values(&self, name: &str) -> Vec<&str> {
        let name = name.to_ascii_lowercase();
        self.headers
            .iter()
            .filter(|(n, _)| *n == name)
            .map(|(_, v)| v.as_str())
            .collect()
    }

    /// The body decoded as JSON.
    ///
    /// # Panics
    /// If the body is not valid JSON — a caller asserting on request SHAPE has
    /// no fallback worth taking, and a silent `None` would read as "the field
    /// was absent" when the truth is "nothing was parsed".
    #[must_use]
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).expect("recorded request body is JSON")
    }
}

/// [`spawn_repeating_fixture_server`] that also RECORDS every request it
/// received, newest last. Returns its `http://addr` base URL and the log.
///
/// What a byte-replay server cannot show: that a value the caller DECLARED
/// actually left the machine. A test asserting on an adapter's own struct
/// re-implements the adapter instead of observing it, so deleting the line that
/// fills the field stays invisible; only the posted bytes can catch that.
///
/// Still a **WIRE** fixture: the reply never branches on what was recorded, so
/// nothing here can be cited as provider semantics.
///
/// `std::net` only — deliberately no mock-HTTP crate anywhere in the tree.
pub fn spawn_recording_fixture_server(
    status: u16,
    body: Vec<u8>,
) -> (String, Arc<Mutex<Vec<RecordedRequest>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback port");
    let addr = listener.local_addr().expect("read bound addr");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);

    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let (request_line, headers, request_body) = read_request(&stream);
            // A poisoned log means an asserting test already panicked; there is
            // nowhere to surface that from this detached thread.
            if let Ok(mut entries) = log.lock() {
                entries.push(RecordedRequest {
                    request_line,
                    headers,
                    body: request_body,
                });
            }
            let header = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n",
                reason = reason_phrase(status),
                len = body.len(),
            );
            // Best-effort write on a detached background thread — a client that
            // already hung up leaves nowhere to surface a write failure.
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body);
        }
    });

    (format!("http://{addr}"), seen)
}

/// Spins up a loopback server that ACCEPTS every connection, drains the
/// request, and NEVER answers. Returns its `http://addr` base URL.
///
/// The hung-provider case: an untimed client waits on it forever, so only a
/// declared timeout can end the call. Accepted streams are held for the life
/// of the process — dropping one would close the socket and turn the hang into
/// a transport error, which is a different failure class.
///
/// `std::net` only — deliberately no mock-HTTP crate anywhere in the tree.
pub fn spawn_silent_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback port");
    let addr = listener.local_addr().expect("read bound addr");

    std::thread::spawn(move || {
        let mut held = Vec::new();
        while let Ok((stream, _)) = listener.accept() {
            let _ = read_request(&stream);
            held.push(stream);
        }
    });

    format!("http://{addr}")
}

/// Spins up a MULTI-connection `/v1/embeddings` endpoint on an OS-assigned
/// loopback port, answering every request with exactly as many `dim`-wide
/// vectors as the posted `input` carried. Returns its `http://addr` base URL.
///
/// ARITY, NOT SEMANTICS. Every vector is the same constant, so this stays a
/// **WIRE** fixture and can never be cited as evidence of embedding behaviour.
/// The count must nevertheless follow the request: the openai-compat adapter
/// sends a whole batch in ONE call and hard-rejects a count mismatch, while
/// consumers size their own batch from a real corpus — so no count can be
/// pinned into a static body.
///
/// Multi-connection because consumers ingest repeatedly and some dial this
/// port from a spawned child process.
///
/// An `input` that is neither array nor string is answered 400 rather than
/// silently coerced to some count.
///
/// Only `POST /v1/embeddings` is served: a fixture answering any method on any
/// path proves a loopback dial, not that the adapter formed the declared
/// embeddings route. Method and path are PROTOCOL, so checking them keeps the
/// **WIRE**-fixture boundary.
///
/// `std::net` only — deliberately no mock-HTTP crate anywhere in the tree.
pub fn spawn_echo_embeddings_server(dim: usize) -> String {
    spawn_counting_echo_embeddings_server(dim).0
}

/// [`spawn_echo_embeddings_server`] plus a count of every request it accepted,
/// on or off route.
///
/// A refusal that claims to happen before any provider spend is only
/// observable from the provider's side: an in-process double proves nothing
/// about bytes that left the machine.
pub fn spawn_counting_echo_embeddings_server(dim: usize) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback port");
    let addr = listener.local_addr().expect("read bound addr");
    let requests = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&requests);

    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            counter.fetch_add(1, Ordering::SeqCst);
            let (request_line, _headers, request) = read_request(&stream);
            write_echo_reply(&mut stream, &request_line, &request, dim);
        }
    });

    (format!("http://{addr}"), requests)
}

/// [`spawn_echo_embeddings_server`] that also RECORDS every request, newest
/// last: a request-shape claim on a path whose batch size follows a real corpus
/// needs both an arity-following reply and the posted bytes.
pub fn spawn_recording_echo_embeddings_server(
    dim: usize,
) -> (String, Arc<Mutex<Vec<RecordedRequest>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback port");
    let addr = listener.local_addr().expect("read bound addr");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);

    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let (request_line, headers, body) = read_request(&stream);
            // Logged BEFORE the reply, so a caller whose call returned can read
            // its own entry without racing this thread.
            if let Ok(mut entries) = log.lock() {
                entries.push(RecordedRequest {
                    request_line: request_line.clone(),
                    headers,
                    body: body.clone(),
                });
            }
            write_echo_reply(&mut stream, &request_line, &body, dim);
        }
    });

    (format!("http://{addr}"), seen)
}

fn write_echo_reply(stream: &mut TcpStream, request_line: &str, request: &[u8], dim: usize) {
    let mut target = request_line.split_whitespace();
    let on_route = target.next() == Some("POST") && target.next() == Some("/v1/embeddings");
    let count = serde_json::from_slice::<serde_json::Value>(request)
        .ok()
        .and_then(|v| match &v["input"] {
            serde_json::Value::Array(items) => Some(items.len()),
            serde_json::Value::String(_) => Some(1),
            _ => None,
        });
    let (status, body) = match (on_route, count) {
        (false, _) => (
            404,
            format!(
                r#"{{"error":{{"message":"fixture serves POST /v1/embeddings only; got {request_line}"}}}}"#
            ),
        ),
        (true, Some(n)) => {
            let data: Vec<serde_json::Value> = (0..n)
                .map(|_| {
                    serde_json::json!({
                        "object": "embedding",
                        "embedding": vec![0.5f32; dim],
                    })
                })
                .collect();
            let payload = serde_json::json!({ "object": "list", "data": data });
            (200, payload.to_string())
        }
        (true, None) => (
            400,
            r#"{"error":{"message":"request carried no decodable `input`"}}"#.to_string(),
        ),
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n",
        reason = reason_phrase(status),
        len = body.len(),
    );
    // Best-effort write on a detached background thread — a client that
    // already hung up leaves nowhere to surface a write failure.
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body.as_bytes());
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpStream;

    use super::{
        spawn_echo_embeddings_server, spawn_fixture_server, spawn_recording_fixture_server,
        spawn_repeating_fixture_server,
    };

    /// Real captured Ollama `/v1/embeddings` body — the SAME artifact
    /// `hylla-llm`'s adapter tests replay, so this test's producer is the
    /// real provider, not an assumed contract. Cross-crate `include_str!` is
    /// deliberate: a moved/renamed fixture must break the build loudly rather
    /// than let this crate drift onto a hand-written stand-in.
    const EMBEDDINGS_FIXTURE: &str =
        include_str!("../../hylla-llm/tests/fixtures/embeddings_response.json");

    /// Real captured provider 400 for an over-length input — the SAME artifact
    /// `hylla-llm`'s bisect test replays over five connections, so the multi-
    /// connection lock below runs on the bytes a real provider emitted.
    const LENGTH_REJECTION_FIXTURE: &[u8] =
        include_bytes!("../../hylla-llm/tests/fixtures/openai_input_too_long_400.json");

    const TWO_INPUT_PAYLOAD: &[u8] =
        br#"{"model":"qwen3-embedding:8b","input":["hello world","second string"]}"#;

    /// Reads the WHOLE declared `Content-Length` value.
    ///
    /// Substring containment would accept a header that merely STARTS WITH the
    /// expected digits, so `102400` would satisfy an expectation of `1024`.
    fn declared_content_length(headers: &str) -> usize {
        let values: Vec<&str> = headers
            .lines()
            .filter_map(|l| l.strip_prefix("Content-Length: "))
            .collect();
        assert_eq!(
            values.len(),
            1,
            "exactly one Content-Length; got {values:?}"
        );
        values[0].parse().expect("numeric Content-Length")
    }

    /// Posts `n` inputs and returns the decoded `data` array.
    fn echo_data(base_url: &str, n: usize) -> Vec<serde_json::Value> {
        let inputs: Vec<String> = (0..n).map(|i| format!("input {i}")).collect();
        let payload = serde_json::json!({ "model": "any", "input": inputs }).to_string();
        let raw = post_embeddings(base_url, payload.as_bytes());
        let (status_line, _, body) = split_response(&raw);
        assert_eq!(status_line, "HTTP/1.1 200 OK");
        let parsed: serde_json::Value = serde_json::from_slice(&body).expect("decode as JSON");
        parsed["data"].as_array().expect("`data` array").clone()
    }

    /// Splits a raw HTTP/1.1 response into (status line, header block, body).
    fn split_response(raw: &[u8]) -> (String, String, Vec<u8>) {
        let sep = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("header/body separator");
        let head = String::from_utf8(raw[..sep].to_vec()).expect("ascii head");
        let (status_line, headers) = head.split_once("\r\n").expect("status line + headers");
        (
            status_line.to_string(),
            headers.to_string(),
            raw[sep + 4..].to_vec(),
        )
    }

    /// Posts to the declared embeddings route.
    fn post_embeddings(base_url: &str, payload: &[u8]) -> Vec<u8> {
        request(base_url, "POST", "/v1/embeddings", payload)
    }

    /// Hand-rolled request over `std::net::TcpStream` — this crate has no HTTP
    /// client and must not gain one. Returns the raw response bytes.
    ///
    /// Method and path are parameters so a test can dial a route the endpoint
    /// does not serve.
    fn request(base_url: &str, method: &str, path: &str, payload: &[u8]) -> Vec<u8> {
        let addr = base_url.strip_prefix("http://").expect("http:// base url");
        let mut sock = TcpStream::connect(addr).expect("connect fixture server");
        let req = format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n",
            len = payload.len(),
        );
        sock.write_all(req.as_bytes()).expect("write request head");
        sock.write_all(payload).expect("write request body");
        let mut raw = Vec::new();
        sock.read_to_end(&mut raw).expect("read response");
        raw
    }

    /// SF1a behaviour lock: the consolidated server actually SERVES an
    /// openai-compat embeddings response — 200 line, honest Content-Length,
    /// byte-exact 102 KB body, decoding to the fixture's real vector arity.
    /// Compiling is not evidence; serving is.
    #[test]
    fn serves_real_openai_compat_embeddings_response_verbatim() {
        let base_url = spawn_fixture_server(200, EMBEDDINGS_FIXTURE.as_bytes().to_vec());
        let raw = post_embeddings(&base_url, TWO_INPUT_PAYLOAD);
        let (status_line, headers, body) = split_response(&raw);

        assert_eq!(status_line, "HTTP/1.1 200 OK");
        assert_eq!(
            declared_content_length(&headers),
            EMBEDDINGS_FIXTURE.len(),
            "declared length must equal the replayed byte count; headers={headers}"
        );
        assert_eq!(
            body,
            EMBEDDINGS_FIXTURE.as_bytes(),
            "body replayed verbatim"
        );

        let parsed: serde_json::Value = serde_json::from_slice(&body).expect("decode as JSON");
        let data = parsed["data"].as_array().expect("`data` array");
        assert_eq!(data.len(), 2, "fixture captured two inputs");
        let arities: Vec<usize> = data
            .iter()
            .map(|d| d["embedding"].as_array().expect("`embedding` array").len())
            .collect();
        assert!(arities[0] > 0, "vectors must be non-empty");
        assert_eq!(arities[0], arities[1], "one model => one dimension");
    }

    /// Locks the reason phrase for a non-2xx status at `ERROR`.
    ///
    /// A fixture answering `500 OK` looks identical to a status-parsing client,
    /// so nothing downstream can catch that drift — only this assertion can.
    #[test]
    fn non_success_status_uses_error_reason_phrase() {
        let base_url = spawn_fixture_server(500, b"internal error".to_vec());
        let raw = post_embeddings(&base_url, TWO_INPUT_PAYLOAD);
        let (status_line, _, body) = split_response(&raw);

        assert_eq!(status_line, "HTTP/1.1 500 ERROR");
        assert_eq!(body, b"internal error");
    }

    /// The echo server answers the REQUEST, not a constant: two different input
    /// counts over two connections to ONE server yield two different arities.
    /// A server replaying a fixed body cannot pass both halves.
    #[test]
    fn echo_arity_follows_each_request_across_connections() {
        let base_url = spawn_echo_embeddings_server(7);

        assert_eq!(echo_data(&base_url, 2).len(), 2);
        let many = echo_data(&base_url, 291);
        assert_eq!(many.len(), 291, "no count is pinned into the fixture");

        let widths: Vec<usize> = many
            .iter()
            .map(|d| d["embedding"].as_array().expect("`embedding` array").len())
            .collect();
        assert_eq!(widths, vec![7; 291], "every vector at the declared width");
    }

    /// FIVE connections to ONE repeating server each get the identical
    /// caller-supplied bytes, with the non-2xx reason phrase on every one.
    ///
    /// Five is the request count a bisect over three inputs issues (batch,
    /// halves, singletons), each `Connection: close`. A one-shot server cannot
    /// pass this: connection 2 finds the listener dropped.
    #[test]
    fn repeating_server_replays_identical_bytes_to_five_connections() {
        let base_url = spawn_repeating_fixture_server(400, LENGTH_REJECTION_FIXTURE.to_vec());

        for connection in 0..5 {
            let raw = request(&base_url, "POST", "/embeddings", TWO_INPUT_PAYLOAD);
            let (status_line, headers, body) = split_response(&raw);
            assert_eq!(status_line, "HTTP/1.1 400 ERROR", "connection {connection}");
            assert_eq!(
                declared_content_length(&headers),
                LENGTH_REJECTION_FIXTURE.len(),
                "connection {connection}"
            );
            assert_eq!(
                body, LENGTH_REJECTION_FIXTURE,
                "connection {connection} got different bytes"
            );
        }
    }

    /// The echo endpoint serves `POST /v1/embeddings` and nothing else: a body
    /// with countable `input` is not enough to earn a 200 off-route.
    #[test]
    fn echo_server_refuses_requests_off_the_embeddings_route() {
        let base_url = spawn_echo_embeddings_server(4);
        let countable = br#"{"model":"any","input":["only one"]}"#;

        let (on_route, _, _) =
            split_response(&request(&base_url, "POST", "/v1/embeddings", countable));
        assert_eq!(on_route, "HTTP/1.1 200 OK", "control: the served route");

        let (wrong_path, _, _) = split_response(&request(
            &base_url,
            "POST",
            "/v1/chat/completions",
            countable,
        ));
        assert_eq!(wrong_path, "HTTP/1.1 404 ERROR");

        let (wrong_method, _, _) =
            split_response(&request(&base_url, "GET", "/v1/embeddings", countable));
        assert_eq!(wrong_method, "HTTP/1.1 404 ERROR");
    }

    /// The recorder is only worth trusting if it distinguishes requests: two
    /// different bodies over two connections come back in order, each with its
    /// own request line, while the REPLY stays the caller's constant bytes.
    ///
    /// A recorder that returned the same entry twice, or dropped one, would let
    /// a consumer's "the declared value rode the wire" assertion pass on the
    /// wrong request.
    #[test]
    fn the_recorder_keeps_every_request_distinct_and_in_order() {
        let (base_url, seen) = spawn_recording_fixture_server(200, br#"{"ok":true}"#.to_vec());

        let first = request(&base_url, "POST", "/v1/chat/completions", br#"{"n":1}"#);
        let (status_line, _, reply) = split_response(&first);
        assert_eq!(status_line, "HTTP/1.1 200 OK");
        assert_eq!(reply, br#"{"ok":true}"#, "the reply is the caller's bytes");

        let _ = request(&base_url, "GET", "/v1/models", br#"{"n":2}"#);

        let entries = seen.lock().expect("recorder log").clone();
        assert_eq!(entries.len(), 2, "one entry per connection: {entries:?}");
        assert_eq!(
            entries[0].request_line,
            "POST /v1/chat/completions HTTP/1.1"
        );
        assert_eq!(entries[0].json()["n"], 1);
        assert_eq!(entries[1].request_line, "GET /v1/models HTTP/1.1");
        assert_eq!(entries[1].json()["n"], 2);
    }

    /// An `input` the fixture cannot count is refused, never coerced to a count
    /// the caller did not ask for.
    #[test]
    fn uncountable_input_is_refused() {
        let base_url = spawn_echo_embeddings_server(4);
        let raw = post_embeddings(&base_url, br#"{"model":"any","input":{"oops":1}}"#);
        let (status_line, _, _) = split_response(&raw);

        assert_eq!(status_line, "HTTP/1.1 400 ERROR");
    }
}
