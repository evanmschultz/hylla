//! The ONE openai-compat loopback WIRE fixture (SF1a / DL-190).
//!
//! Lives here, not in a consumer crate, because it had already forked: two
//! `#[cfg(test)]`-private copies inside `hylla-llm` alone
//! (`openai_compat.rs` and `guard.rs`) had diverged on the non-2xx reason
//! phrase. Same behaviour to a status-parsing client, different bytes on the
//! wire — the exact drift this consolidation kills.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

/// Drains request line, headers and body off `stream`, returning the body bytes.
///
/// The body must leave the socket even where the reply ignores it: leftover
/// bytes wedge clients that reuse a connection.
fn read_request_body(stream: &TcpStream) -> Vec<u8> {
    let mut reader = BufReader::new(stream.try_clone().expect("clone stream for read"));
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).unwrap_or(0);
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            content_length = rest.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0u8; content_length];
    // A short read means the peer hung up mid-body; the caller answers on the
    // truncated bytes rather than killing this detached thread.
    let _ = reader.read_exact(&mut body);
    body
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
        // verbatim and never branches on what was posted.
        let _ = read_request_body(&stream);

        let mut stream = stream;
        let header = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n",
            reason = if (200..300).contains(&status) {
                "OK"
            } else {
                "ERROR"
            },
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
/// `std::net` only — deliberately no mock-HTTP crate anywhere in the tree.
pub fn spawn_echo_embeddings_server(dim: usize) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback port");
    let addr = listener.local_addr().expect("read bound addr");

    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let request = read_request_body(&stream);
            let count = serde_json::from_slice::<serde_json::Value>(&request)
                .ok()
                .and_then(|v| match &v["input"] {
                    serde_json::Value::Array(items) => Some(items.len()),
                    serde_json::Value::String(_) => Some(1),
                    _ => None,
                });
            let (status, reason, body) = match count {
                Some(n) => {
                    let data: Vec<serde_json::Value> = (0..n)
                        .map(|_| {
                            serde_json::json!({
                                "object": "embedding",
                                "embedding": vec![0.5f32; dim],
                            })
                        })
                        .collect();
                    let payload = serde_json::json!({ "object": "list", "data": data });
                    (200, "OK", payload.to_string())
                }
                None => (
                    400,
                    "ERROR",
                    r#"{"error":{"message":"request carried no decodable `input`"}}"#.to_string(),
                ),
            };
            let header = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n",
                len = body.len(),
            );
            // Best-effort write on a detached background thread — a client that
            // already hung up leaves nowhere to surface a write failure.
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(body.as_bytes());
        }
    });

    format!("http://{addr}")
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpStream;

    use super::{spawn_echo_embeddings_server, spawn_fixture_server};

    /// Real captured Ollama `/v1/embeddings` body — the SAME artifact
    /// `hylla-llm`'s adapter tests replay, so this test's producer is the
    /// real provider, not an assumed contract. Cross-crate `include_str!` is
    /// deliberate: a moved/renamed fixture must break the build loudly rather
    /// than let this crate drift onto a hand-written stand-in.
    const EMBEDDINGS_FIXTURE: &str =
        include_str!("../../hylla-llm/tests/fixtures/embeddings_response.json");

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

    /// Hand-rolled request over `std::net::TcpStream` — this crate has no HTTP
    /// client and must not gain one. Returns the raw response bytes.
    fn post_embeddings(base_url: &str, payload: &[u8]) -> Vec<u8> {
        let addr = base_url.strip_prefix("http://").expect("http:// base url");
        let mut sock = TcpStream::connect(addr).expect("connect fixture server");
        let req = format!(
            "POST /v1/embeddings HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n",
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

    /// Locks the SURVIVING (superset) variant: non-2xx gets reason `ERROR`.
    /// The deleted `guard.rs` copy emitted `OK` for every status — the
    /// divergence DL-190 exists to prevent recurring.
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
