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
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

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

/// One request to a [`spawn_embeddings_server`] endpoint, decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddingsCall {
    /// 1-based count of requests on the route, this one included.
    pub call: usize,
    /// The `model` the request named.
    pub model: String,
    /// The `input` texts, in order.
    pub inputs: Vec<String>,
}

/// How a [`spawn_embeddings_server`] endpoint answers one request.
#[derive(Debug, Clone, PartialEq)]
pub enum EmbeddingsReply {
    /// One vector per input, in order.
    Vectors(Vec<Vec<f32>>),
    /// A non-2xx status with this JSON body, as a provider refuses.
    Status(u16, String),
}

/// A MULTI-connection `POST /v1/embeddings` endpoint that answers each request
/// with `answer`, recording every decoded request. Returns its `http://addr`
/// base URL and the log, newest last.
///
/// A PROVIDER DOUBLE at the wire: the caller's own client builds the request
/// and parses the reply, so everything Hylla does is exercised; only the
/// provider is stood in for. Its vectors are never evidence of a real model's
/// behaviour.
///
/// Off-route requests get 404 and undecodable bodies 400, uncounted.
///
/// `std::net` only — deliberately no mock-HTTP crate anywhere in the tree.
pub fn spawn_embeddings_server<F>(answer: F) -> (String, Arc<Mutex<Vec<EmbeddingsCall>>>)
where
    F: Fn(&EmbeddingsCall) -> EmbeddingsReply + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback port");
    let addr = listener.local_addr().expect("read bound addr");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);

    std::thread::spawn(move || {
        let mut calls = 0_usize;
        while let Ok((mut stream, _)) = listener.accept() {
            let (request_line, _headers, request) = read_request(&stream);
            let mut target = request_line.split_whitespace();
            let on_route = target.next() == Some("POST") && target.next() == Some("/v1/embeddings");
            let decoded = serde_json::from_slice::<serde_json::Value>(&request)
                .ok()
                .and_then(|v| {
                    let inputs: Option<Vec<String>> = match &v["input"] {
                        serde_json::Value::Array(items) => items
                            .iter()
                            .map(|t| t.as_str().map(str::to_owned))
                            .collect(),
                        serde_json::Value::String(s) => Some(vec![s.clone()]),
                        _ => None,
                    };
                    Some((v["model"].as_str().unwrap_or_default().to_owned(), inputs?))
                });
            let (status, body) = match (on_route, decoded) {
                (false, _) => (
                    404,
                    r#"{"error":{"message":"fixture serves POST /v1/embeddings only"}}"#.to_owned(),
                ),
                (true, None) => (
                    400,
                    r#"{"error":{"message":"request carried no decodable `input`"}}"#.to_owned(),
                ),
                (true, Some((model, inputs))) => {
                    calls += 1;
                    let call = EmbeddingsCall {
                        call: calls,
                        model,
                        inputs,
                    };
                    let reply = answer(&call);
                    // Logged BEFORE the reply, so a caller whose call returned
                    // can read its own entry without racing this thread.
                    if let Ok(mut entries) = log.lock() {
                        entries.push(call);
                    }
                    match reply {
                        EmbeddingsReply::Vectors(vectors) => {
                            let data: Vec<serde_json::Value> = vectors
                                .into_iter()
                                .enumerate()
                                .map(|(index, embedding)| {
                                    serde_json::json!({
                                        "object": "embedding",
                                        "index": index,
                                        "embedding": embedding,
                                    })
                                })
                                .collect();
                            (
                                200,
                                serde_json::json!({ "object": "list", "data": data }).to_string(),
                            )
                        }
                        EmbeddingsReply::Status(status, body) => (status, body),
                    }
                }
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
    });

    (format!("http://{addr}"), seen)
}

/// One answer of a [`spawn_concurrent_embeddings_server`] endpoint: status,
/// extra headers and body, exactly as written to the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireReply {
    /// The HTTP status.
    pub status: u16,
    /// Extra response headers, in order.
    pub headers: Vec<(String, String)>,
    /// The body bytes, as text.
    pub body: String,
}

impl WireReply {
    /// One vector per input, each keyed by its `index`, in order.
    #[must_use]
    pub fn vectors(vectors: Vec<Vec<f32>>) -> Self {
        let data: Vec<serde_json::Value> = vectors
            .into_iter()
            .enumerate()
            .map(|(index, embedding)| {
                serde_json::json!({ "object": "embedding", "index": index, "embedding": embedding })
            })
            .collect();
        Self {
            status: 200,
            headers: Vec::new(),
            body: serde_json::json!({ "object": "list", "data": data }).to_string(),
        }
    }

    /// A non-2xx status with this JSON body, as a provider refuses.
    #[must_use]
    pub fn status(status: u16, body: &str) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.to_owned(),
        }
    }

    /// Adds one response header.
    #[must_use]
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }

    /// Sets the top-level `model` a success names, as a provider does.
    ///
    /// # Panics
    /// If the body is not a JSON object.
    #[must_use]
    pub fn with_model(mut self, model: &str) -> Self {
        let mut body: serde_json::Value =
            serde_json::from_str(&self.body).expect("reply body is JSON");
        body["model"] = serde_json::Value::String(model.to_owned());
        self.body = body.to_string();
        self
    }
}

/// A running [`spawn_concurrent_embeddings_server`].
#[derive(Debug, Clone)]
pub struct ConcurrentEmbeddings {
    /// Its `http://addr/v1` base URL, the form a client is declared with.
    pub base_url: String,
    /// Every decoded request, in arrival order.
    pub calls: Arc<Mutex<Vec<EmbeddingsCall>>>,
    /// Requests received and not yet answered, now.
    pub in_flight: Arc<AtomicUsize>,
    /// The most requests ever received and not yet answered at once.
    pub peak_in_flight: Arc<AtomicUsize>,
}

/// A `POST /v1/embeddings` endpoint that answers each connection on its OWN
/// thread, so requests a client sends at once are open at once. `answer` runs
/// on that thread and may block, which is how a test holds requests open to
/// count them. The in-flight gauge counts a request from the moment it is
/// read until its answer is written, so it measures the client's
/// concurrency as the provider sees it.
///
/// A PROVIDER DOUBLE at the wire, like [`spawn_embeddings_server`]: the
/// caller's own client builds the request and parses the reply. Its vectors
/// and headers are never evidence of a real provider's behaviour.
///
/// Off-route requests get 404 and undecodable bodies 400, uncounted.
///
/// `std::net` only — deliberately no mock-HTTP crate anywhere in the tree.
pub fn spawn_concurrent_embeddings_server<F>(answer: F) -> ConcurrentEmbeddings
where
    F: Fn(&EmbeddingsCall) -> WireReply + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback port");
    let addr = listener.local_addr().expect("read bound addr");
    let server = ConcurrentEmbeddings {
        base_url: format!("http://{addr}/v1"),
        calls: Arc::new(Mutex::new(Vec::new())),
        in_flight: Arc::new(AtomicUsize::new(0)),
        peak_in_flight: Arc::new(AtomicUsize::new(0)),
    };
    let answer = Arc::new(answer);
    let numbering = Arc::new(AtomicUsize::new(0));
    let shared = server.clone();
    std::thread::spawn(move || {
        while let Ok((stream, _)) = listener.accept() {
            let (answer, numbering, shared) =
                (Arc::clone(&answer), Arc::clone(&numbering), shared.clone());
            std::thread::spawn(move || serve_one(stream, &*answer, &numbering, &shared));
        }
    });
    server
}

fn serve_one<F>(
    mut stream: TcpStream,
    answer: &F,
    numbering: &AtomicUsize,
    shared: &ConcurrentEmbeddings,
) where
    F: Fn(&EmbeddingsCall) -> WireReply,
{
    let (request_line, _headers, request) = read_request(&stream);
    let mut target = request_line.split_whitespace();
    let on_route = target.next() == Some("POST") && target.next() == Some("/v1/embeddings");
    let decoded = serde_json::from_slice::<serde_json::Value>(&request)
        .ok()
        .and_then(|v| {
            let inputs: Option<Vec<String>> = match &v["input"] {
                serde_json::Value::Array(items) => items
                    .iter()
                    .map(|t| t.as_str().map(str::to_owned))
                    .collect(),
                serde_json::Value::String(s) => Some(vec![s.clone()]),
                _ => None,
            };
            Some((v["model"].as_str().unwrap_or_default().to_owned(), inputs?))
        });
    let reply = match (on_route, decoded) {
        (false, _) => WireReply::status(
            404,
            r#"{"error":{"message":"fixture serves POST /v1/embeddings only"}}"#,
        ),
        (true, None) => WireReply::status(
            400,
            r#"{"error":{"message":"request carried no decodable `input`"}}"#,
        ),
        (true, Some((model, inputs))) => {
            let now = shared.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            shared.peak_in_flight.fetch_max(now, Ordering::SeqCst);
            let call = EmbeddingsCall {
                call: numbering.fetch_add(1, Ordering::SeqCst) + 1,
                model,
                inputs,
            };
            // Logged BEFORE the answer, so a test blocked in `answer` can
            // already see this request.
            if let Ok(mut entries) = shared.calls.lock() {
                entries.push(call.clone());
            }
            let reply = answer(&call);
            write_reply(&mut stream, &reply);
            shared.in_flight.fetch_sub(1, Ordering::SeqCst);
            return;
        }
    };
    write_reply(&mut stream, &reply);
}

fn write_reply(stream: &mut TcpStream, reply: &WireReply) {
    let mut header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {len}\r\nConnection: close\r\n",
        status = reply.status,
        reason = reason_phrase(reply.status),
        len = reply.body.len(),
    );
    for (name, value) in &reply.headers {
        header.push_str(&format!("{name}: {value}\r\n"));
    }
    header.push_str("\r\n");
    // Best-effort write on a detached background thread — a client that
    // already hung up leaves nowhere to surface a write failure.
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(reply.body.as_bytes());
}

/// One request to a [`spawn_chat_server`] endpoint, decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatCall {
    /// 1-based count of requests on the route, this one included.
    pub call: usize,
    /// The `model` the request named.
    pub model: String,
    /// Every message's `content`, joined by newlines, in order.
    pub prompt: String,
}

/// How a [`spawn_chat_server`] endpoint answers one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatReply {
    /// A 200 whose first choice's message carries this text.
    Content(String),
    /// A non-2xx status with this JSON body, as a provider refuses.
    Status(u16, String),
}

/// A MULTI-connection `POST /v1/chat/completions` endpoint that answers each
/// request with `answer`, recording every decoded request. Returns its
/// `http://addr` base URL and the log, newest last.
///
/// A PROVIDER DOUBLE at the wire, the chat sibling of
/// [`spawn_embeddings_server`]: the caller's own client builds the request and
/// parses the reply, so everything Hylla does is exercised; only the model is
/// stood in for. What `answer` says is never evidence of a real model's
/// judgement.
///
/// Off-route requests get 404 and undecodable bodies 400, uncounted.
///
/// `std::net` only — deliberately no mock-HTTP crate anywhere in the tree.
pub fn spawn_chat_server<F>(answer: F) -> (String, Arc<Mutex<Vec<ChatCall>>>)
where
    F: Fn(&ChatCall) -> ChatReply + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback port");
    let addr = listener.local_addr().expect("read bound addr");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);

    std::thread::spawn(move || {
        let mut calls = 0_usize;
        while let Ok((mut stream, _)) = listener.accept() {
            let (request_line, _headers, request) = read_request(&stream);
            let mut target = request_line.split_whitespace();
            let on_route =
                target.next() == Some("POST") && target.next() == Some("/v1/chat/completions");
            let decoded = serde_json::from_slice::<serde_json::Value>(&request)
                .ok()
                .and_then(|v| {
                    let parts: Option<Vec<&str>> = v["messages"]
                        .as_array()?
                        .iter()
                        .map(|m| m["content"].as_str())
                        .collect();
                    Some((
                        v["model"].as_str().unwrap_or_default().to_owned(),
                        parts?.join("\n"),
                    ))
                });
            let (status, body) = match (on_route, decoded) {
                (false, _) => (
                    404,
                    r#"{"error":{"message":"fixture serves POST /v1/chat/completions only"}}"#
                        .to_owned(),
                ),
                (true, None) => (
                    400,
                    r#"{"error":{"message":"request carried no decodable `messages`"}}"#.to_owned(),
                ),
                (true, Some((model, prompt))) => {
                    calls += 1;
                    let call = ChatCall {
                        call: calls,
                        model,
                        prompt,
                    };
                    let reply = answer(&call);
                    // Logged BEFORE the reply, so a caller whose call returned
                    // can read its own entry without racing this thread.
                    if let Ok(mut entries) = log.lock() {
                        entries.push(call);
                    }
                    match reply {
                        ChatReply::Content(text) => (
                            200,
                            serde_json::json!({
                                "choices": [{
                                    "message": {"role": "assistant", "content": text},
                                    "finish_reason": "stop",
                                }],
                            })
                            .to_string(),
                        ),
                        ChatReply::Status(status, body) => (status, body),
                    }
                }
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
    });

    (format!("http://{addr}"), seen)
}

/// A running [`spawn_bag_of_words_embeddings_server`]: its base URL and what it
/// has served so far.
#[derive(Debug)]
pub struct BagOfWordsServer {
    /// `http://addr`, to declare as the provider's `base_url` plus `/v1`.
    pub base_url: String,
    /// Requests accepted on the embeddings route, failed ones included.
    pub calls: AtomicUsize,
    /// Texts answered with a vector.
    pub embedded: AtomicUsize,
    /// Requests refused as too long because a text carried the marker.
    pub refused_sends: AtomicUsize,
}

/// A point a [`spawn_bag_of_words_embeddings_server_holding`] server stops
/// at: the first request carrying `marker` in any text waits, unanswered,
/// until the test releases it, so the test can change what the client is
/// embedding while the client waits on the model.
#[derive(Debug)]
pub struct EmbedHold {
    marker: &'static str,
    state: Mutex<(bool, bool)>,
    changed: Condvar,
}

/// How long a held request waits for its release before it is answered
/// anyway, so a test that never releases fails on its own assertion rather
/// than hanging.
const HOLD_GIVE_UP: Duration = Duration::from_secs(30);

impl EmbedHold {
    /// A hold on the first request carrying `marker`.
    #[must_use]
    pub fn on(marker: &'static str) -> Arc<Self> {
        Arc::new(Self {
            marker,
            state: Mutex::new((false, false)),
            changed: Condvar::new(),
        })
    }

    /// Waits up to `limit` for a request to be held; true once one is.
    #[must_use]
    pub fn wait_held(&self, limit: Duration) -> bool {
        let state = self.state.lock().expect("hold state");
        let (state, _) = self
            .changed
            .wait_timeout_while(state, limit, |(held, _)| !*held)
            .expect("hold state");
        state.0
    }

    /// Lets the held request, and every later one, be answered.
    pub fn release(&self) {
        self.state.lock().expect("hold state").1 = true;
        self.changed.notify_all();
    }

    /// Holds this request if it is the one marked and the hold is not
    /// released yet.
    fn hold(&self, texts: &[String]) {
        if !texts.iter().any(|t| t.contains(self.marker)) {
            return;
        }
        let mut state = self.state.lock().expect("hold state");
        if state.1 {
            return;
        }
        state.0 = true;
        self.changed.notify_all();
        // A test that never releases is answered after the give-up, so it
        // fails on what it asserts instead of hanging.
        let _ = self
            .changed
            .wait_timeout_while(state, HOLD_GIVE_UP, |(_, released)| !*released)
            .expect("hold state");
    }
}

/// The vector the bag-of-words server answers `text` with: each word adds one
/// to a slot chosen by its hash, so two texts sharing words point the same
/// way. Public so a test can compute the vector a text will get.
#[must_use]
pub fn bag_of_words_vector(text: &str, dim: usize) -> Vec<f32> {
    let mut v = vec![0.0_f32; dim];
    for word in text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        let slot = word
            .to_lowercase()
            .bytes()
            .fold(7_u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
        v[slot as usize % dim] += 1.0;
    }
    v
}

/// The body an OpenAI-compatible provider answers an over-long input with,
/// as OpenAI words it.
pub const CONTEXT_LENGTH_EXCEEDED: &str = r#"{"error":{"message":"This model's maximum context length is 8192 tokens, however you requested 10247 tokens (10247 in your prompt). Please reduce the length of your input.","type":"invalid_request_error","param":null,"code":"context_length_exceeded"}}"#;

/// A MULTI-connection `POST /v1/embeddings` endpoint that answers each text
/// with [`bag_of_words_vector`], so a consumer's ranking can be exercised
/// through its real HTTP client.
///
/// A PROVIDER DOUBLE at the wire, unlike the byte-replay fixtures above: it
/// branches on content. Its vectors stand in for a model's meaning only in a
/// test that asserts on word overlap; they are never evidence of a real
/// model's behaviour.
///
/// From request `fail_from_call` (1-based) on, every request is answered 503.
/// A request carrying `refuse_marker` in any text is answered 400
/// `context_length_exceeded`, the way a provider refuses what a local token
/// count let through.
///
/// `std::net` only — deliberately no mock-HTTP crate anywhere in the tree.
pub fn spawn_bag_of_words_embeddings_server(
    dim: usize,
    fail_from_call: Option<usize>,
    refuse_marker: &'static str,
) -> Arc<BagOfWordsServer> {
    spawn_bag_of_words(dim, fail_from_call, refuse_marker, None)
}

/// [`spawn_bag_of_words_embeddings_server`] whose first request carrying
/// `hold`'s marker waits for [`EmbedHold::release`] before it is answered.
pub fn spawn_bag_of_words_embeddings_server_holding(
    dim: usize,
    refuse_marker: &'static str,
    hold: Arc<EmbedHold>,
) -> Arc<BagOfWordsServer> {
    spawn_bag_of_words(dim, None, refuse_marker, Some(hold))
}

fn spawn_bag_of_words(
    dim: usize,
    fail_from_call: Option<usize>,
    refuse_marker: &'static str,
    hold: Option<Arc<EmbedHold>>,
) -> Arc<BagOfWordsServer> {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback port");
    let addr = listener.local_addr().expect("read bound addr");
    let server = Arc::new(BagOfWordsServer {
        base_url: format!("http://{addr}"),
        calls: AtomicUsize::new(0),
        embedded: AtomicUsize::new(0),
        refused_sends: AtomicUsize::new(0),
    });
    let counters = Arc::clone(&server);

    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let (request_line, _headers, request) = read_request(&stream);
            let mut target = request_line.split_whitespace();
            let on_route = target.next() == Some("POST") && target.next() == Some("/v1/embeddings");
            let texts: Option<Vec<String>> = serde_json::from_slice::<serde_json::Value>(&request)
                .ok()
                .and_then(|v| match &v["input"] {
                    serde_json::Value::Array(items) => items
                        .iter()
                        .map(|t| t.as_str().map(str::to_owned))
                        .collect(),
                    serde_json::Value::String(s) => Some(vec![s.clone()]),
                    _ => None,
                });
            let (status, body) = match (on_route, texts) {
                (false, _) => (
                    404,
                    r#"{"error":{"message":"fixture serves POST /v1/embeddings only"}}"#.to_owned(),
                ),
                (true, None) => (
                    400,
                    r#"{"error":{"message":"request carried no decodable `input`"}}"#.to_owned(),
                ),
                (true, Some(texts)) => {
                    let call = counters.calls.fetch_add(1, Ordering::SeqCst) + 1;
                    if let Some(hold) = &hold {
                        hold.hold(&texts);
                    }
                    if fail_from_call.is_some_and(|from| call >= from) {
                        (
                            503,
                            r#"{"error":{"message":"fixture provider is down"}}"#.to_owned(),
                        )
                    } else if texts.iter().any(|t| t.contains(refuse_marker)) {
                        counters.refused_sends.fetch_add(1, Ordering::SeqCst);
                        (400, CONTEXT_LENGTH_EXCEEDED.to_owned())
                    } else {
                        counters.embedded.fetch_add(texts.len(), Ordering::SeqCst);
                        let data: Vec<serde_json::Value> = texts
                            .iter()
                            .enumerate()
                            .map(|(index, text)| {
                                serde_json::json!({
                                    "object": "embedding",
                                    "index": index,
                                    "embedding": bag_of_words_vector(text, dim),
                                })
                            })
                            .collect();
                        (
                            200,
                            serde_json::json!({ "object": "list", "data": data }).to_string(),
                        )
                    }
                }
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
    });

    server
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
                .map(|index| {
                    serde_json::json!({
                        "object": "embedding",
                        "index": index,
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

    use std::sync::atomic::Ordering;

    use super::{
        ChatReply, EmbeddingsReply, bag_of_words_vector, spawn_bag_of_words_embeddings_server,
        spawn_chat_server, spawn_echo_embeddings_server, spawn_embeddings_server,
        spawn_fixture_server, spawn_recording_fixture_server, spawn_repeating_fixture_server,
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

    /// The chat endpoint answers each request from what it was sent, records
    /// it, and refuses a route it does not serve without counting it.
    #[test]
    fn the_chat_server_answers_records_and_refuses_off_route() {
        let (base_url, seen) = spawn_chat_server(|call| {
            if call.prompt.contains("refuse") {
                ChatReply::Status(429, r#"{"error":{"message":"slow down"}}"#.into())
            } else {
                ChatReply::Content(format!("{} said {}", call.model, call.prompt))
            }
        });
        let ask = |prompt: &str| {
            let body = serde_json::json!({
                "model": "m",
                "messages": [{"role": "user", "content": prompt}],
            });
            split_response(&request(
                &base_url,
                "POST",
                "/v1/chat/completions",
                body.to_string().as_bytes(),
            ))
        };
        let (status, _, body) = ask("hi");
        assert_eq!(status, "HTTP/1.1 200 OK");
        let parsed: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(parsed["choices"][0]["message"]["content"], "m said hi");
        let (status, _, _) = ask("refuse this");
        assert_eq!(status, "HTTP/1.1 429 ERROR");
        let (status, _, _) = split_response(&request(&base_url, "POST", "/v1/embeddings", b"{}"));
        assert_eq!(status, "HTTP/1.1 404 ERROR");
        let log = seen.lock().expect("log").clone();
        assert_eq!(
            log.iter()
                .map(|c| (c.call, c.prompt.as_str()))
                .collect::<Vec<_>>(),
            [(1, "hi"), (2, "refuse this")]
        );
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

    /// The answering endpoint replies with what the caller's function returns
    /// for each decoded request, and logs the call number, model and inputs.
    #[test]
    fn the_answering_endpoint_replies_per_request_and_logs_each_call() {
        let (base_url, seen) = spawn_embeddings_server(|call| {
            if call.call == 2 {
                EmbeddingsReply::Status(503, r#"{"error":{"message":"down"}}"#.to_owned())
            } else {
                EmbeddingsReply::Vectors(
                    call.inputs
                        .iter()
                        .map(|t| vec![f32::from(u8::try_from(t.len()).expect("short")), 0.0])
                        .collect(),
                )
            }
        });
        let raw = post_embeddings(&base_url, TWO_INPUT_PAYLOAD);
        let (status_line, _, body) = split_response(&raw);
        assert_eq!(status_line, "HTTP/1.1 200 OK");
        let parsed: serde_json::Value = serde_json::from_slice(&body).expect("json");
        assert_eq!(parsed["data"][0]["embedding"][0], 11.0);
        assert_eq!(parsed["data"][1]["embedding"][0], 13.0);
        let (down, _, _) = split_response(&post_embeddings(&base_url, TWO_INPUT_PAYLOAD));
        assert_eq!(down, "HTTP/1.1 503 ERROR");
        let log = seen.lock().expect("log").clone();
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].call, 1);
        assert_eq!(log[0].model, "qwen3-embedding:8b");
        assert_eq!(log[0].inputs, vec!["hello world", "second string"]);
        assert_eq!(log[1].call, 2);
    }

    /// Texts sharing words get vectors pointing the same way; the marker is
    /// refused as too long; from the declared call on, every request fails.
    #[test]
    fn the_bag_of_words_endpoint_follows_words_refuses_the_marker_and_fails_on_cue() {
        let server = spawn_bag_of_words_embeddings_server(16, Some(3), "refuseme");
        let ok = echo_data(&server.base_url, 2);
        assert_eq!(ok.len(), 2);
        assert_eq!(
            ok[0]["embedding"],
            serde_json::json!(bag_of_words_vector("input 0", 16))
        );
        assert_eq!(server.embedded.load(Ordering::SeqCst), 2);
        let (refused, _, body) = split_response(&post_embeddings(
            &server.base_url,
            br#"{"model":"any","input":["fine","refuseme please"]}"#,
        ));
        assert_eq!(refused, "HTTP/1.1 400 ERROR");
        assert!(String::from_utf8_lossy(&body).contains("context_length_exceeded"));
        assert_eq!(server.refused_sends.load(Ordering::SeqCst), 1);
        let (down, _, _) = split_response(&post_embeddings(&server.base_url, TWO_INPUT_PAYLOAD));
        assert_eq!(down, "HTTP/1.1 503 ERROR");
        assert_eq!(server.calls.load(Ordering::SeqCst), 3);
        assert_eq!(
            bag_of_words_vector("Heron heron", 16),
            bag_of_words_vector("heron", 16)
                .iter()
                .map(|c| c * 2.0)
                .collect::<Vec<_>>()
        );
    }
}
