//! The ONE openai-compat loopback WIRE fixture (SF1a / DL-190).
//!
//! Lives here, not in a consumer crate, because it had already forked: two
//! `#[cfg(test)]`-private copies inside `hylla-llm` alone
//! (`openai_compat.rs` and `guard.rs`) had diverged on the non-2xx reason
//! phrase. Same behaviour to a status-parsing client, different bytes on the
//! wire — the exact drift this consolidation kills.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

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
        let mut reader = BufReader::new(stream.try_clone().expect("clone stream for read"));

        // Drain the request line + headers up to the blank line, tracking
        // Content-Length so the request body (the JSON payload the
        // adapter sent) is fully read off the socket before responding —
        // skipping this would leave bytes on the wire and can wedge some
        // HTTP clients waiting on a reused connection.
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
        let mut discard = vec![0u8; content_length];
        let _ = reader.read_exact(&mut discard);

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

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpStream;

    use super::spawn_fixture_server;

    /// Real captured Ollama `/v1/embeddings` body — the SAME artifact
    /// `hylla-llm`'s adapter tests replay, so this test's producer is the
    /// real provider, not an assumed contract. Cross-crate `include_str!` is
    /// deliberate: a moved/renamed fixture must break the build loudly rather
    /// than let this crate drift onto a hand-written stand-in.
    const EMBEDDINGS_FIXTURE: &str =
        include_str!("../../hylla-llm/tests/fixtures/embeddings_response.json");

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
    fn post_embeddings(base_url: &str) -> Vec<u8> {
        let addr = base_url.strip_prefix("http://").expect("http:// base url");
        let payload = br#"{"model":"qwen3-embedding:8b","input":["hello world","second string"]}"#;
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
        let raw = post_embeddings(&base_url);
        let (status_line, headers, body) = split_response(&raw);

        assert_eq!(status_line, "HTTP/1.1 200 OK");
        assert!(
            headers.contains(&format!("Content-Length: {}", EMBEDDINGS_FIXTURE.len())),
            "declared length must match the replayed bytes; headers={headers}"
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
        let raw = post_embeddings(&base_url);
        let (status_line, _, body) = split_response(&raw);

        assert_eq!(status_line, "HTTP/1.1 500 ERROR");
        assert_eq!(body, b"internal error");
    }
}
