//! The loopback server standing in for Apple's push service at the network
//! boundary: HTTPS, HTTP/2 only, recording every request.
//!
//! One copy for every crate that sends Apple push, so the Hylla side of the
//! boundary (sender, settings store, callers) is always the real code.
//!
//! It runs on its own thread with its own runtime, so a caller's runtime
//! flavour, or none, does not matter.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio_rustls::rustls;
use tokio_rustls::rustls::pki_types::pem::PemObject as _;

pub use crate::apns_tls::{CA_PEM, SIGNING_KEY_P8};
use crate::apns_tls::{SERVER_KEY, SERVER_PEM};

/// One request the stand-in received.
#[derive(Debug, Clone)]
pub struct Seen {
    pub method: String,
    pub path: String,
    /// The HTTP version as `http` prints it, e.g. `HTTP/2.0`.
    pub version: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Seen {
    /// The first value of header `name` (lowercase).
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// The provider token in `authorization: bearer <token>`.
    ///
    /// # Panics
    /// When the request carried none.
    #[must_use]
    pub fn bearer(&self) -> &str {
        self.header("authorization")
            .and_then(|v| v.strip_prefix("bearer "))
            .expect("a bearer provider token")
    }
}

/// Every request, in arrival order.
pub type Log = Arc<Mutex<Vec<Seen>>>;
/// How the stand-in answers: `(path, nth request on that path)` to
/// `(status, body)`.
pub type Answer = Arc<dyn Fn(&str, usize) -> (u16, &'static str) + Send + Sync>;

/// Answers 200 with no body to everything.
#[must_use]
pub fn accept_all() -> Answer {
    Arc::new(|_: &str, _: usize| (200, ""))
}

/// Starts a stand-in answering by `answer`; returns its base URL
/// (`https://127.0.0.1:<port>`) and its log.
///
/// # Panics
/// When the fixture identity does not load or the loopback port cannot be
/// bound: the stand-in could not stand in.
#[must_use]
pub fn spawn_apns(answer: Answer) -> (String, Log) {
    let certs = rustls::pki_types::CertificateDer::pem_slice_iter(SERVER_PEM)
        .collect::<Result<Vec<_>, _>>()
        .expect("the server certificate");
    let key = rustls::pki_types::PrivateKeyDer::from_pem_slice(SERVER_KEY).expect("the server key");
    let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("protocol versions")
    .with_no_client_auth()
    .with_single_cert(certs, key)
    .expect("the server identity");
    config.alpn_protocols = vec![b"h2".to_vec()];
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    listener.set_nonblocking(true).expect("nonblocking");
    let port = listener.local_addr().expect("bound address").port();
    let log: Log = Arc::default();
    let seen = Arc::clone(&log);
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("the stand-in's runtime");
        runtime.block_on(serve(listener, acceptor, seen, answer));
    });
    (format!("https://127.0.0.1:{port}"), log)
}

async fn serve(
    listener: std::net::TcpListener,
    acceptor: tokio_rustls::TlsAcceptor,
    seen: Log,
    answer: Answer,
) {
    let listener = tokio::net::TcpListener::from_std(listener).expect("the loopback listener");
    let counts: Arc<Mutex<HashMap<String, usize>>> = Arc::default();
    while let Ok((tcp, _)) = listener.accept().await {
        let (acceptor, seen, answer, counts) = (
            acceptor.clone(),
            Arc::clone(&seen),
            Arc::clone(&answer),
            Arc::clone(&counts),
        );
        tokio::spawn(async move {
            let Ok(tls) = acceptor.accept(tcp).await else {
                return;
            };
            let Ok(mut conn) = h2::server::handshake(tls).await else {
                return;
            };
            while let Some(Ok((request, mut respond))) = conn.accept().await {
                let (seen, answer, counts) =
                    (Arc::clone(&seen), Arc::clone(&answer), Arc::clone(&counts));
                tokio::spawn(async move {
                    let (status, text) = record(request, &seen, &answer, &counts).await;
                    let response = http::Response::builder()
                        .status(status)
                        .body(())
                        .expect("a response");
                    let Ok(mut stream) = respond.send_response(response, text.is_empty()) else {
                        return;
                    };
                    if !text.is_empty() {
                        // WHY ignored: the client hung up; it sees that on its side.
                        let _ = stream.send_data(text.as_bytes().to_vec().into(), true);
                    }
                });
            }
        });
    }
}

/// Reads `request` whole, logs it, and returns what `answer` says to reply.
async fn record(
    request: http::Request<h2::RecvStream>,
    seen: &Log,
    answer: &Answer,
    counts: &Mutex<HashMap<String, usize>>,
) -> (u16, &'static str) {
    let (parts, mut body) = request.into_parts();
    let mut bytes = Vec::new();
    while let Some(Ok(chunk)) = body.data().await {
        // WHY ignored: a release that fails means the stream is gone, and the
        // next `data()` ends the loop.
        let _ = body.flow_control().release_capacity(chunk.len());
        bytes.extend_from_slice(&chunk);
    }
    let path = parts.uri.path().to_owned();
    let nth = {
        let mut counts = counts.lock().expect("counts");
        let n = counts.entry(path.clone()).or_default();
        *n += 1;
        *n
    };
    seen.lock().expect("log").push(Seen {
        method: parts.method.to_string(),
        path: path.clone(),
        version: format!("{:?}", parts.version),
        headers: parts
            .headers
            .iter()
            .map(|(n, v)| (n.as_str().to_owned(), v.to_str().unwrap_or("").to_owned()))
            .collect(),
        body: bytes,
    });
    answer(&path, nth)
}
