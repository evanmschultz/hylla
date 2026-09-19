//! Client adapter acceptance against an in-process responder: real sockets, real tungstenite,
//! real snow, no desktop app. The responder is the desktop's side of the handshake reduced to
//! what the client can observe: uniform 4000 refusal, one-time offer, enrolled-key RESUME.
#![cfg(feature = "client")]

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use hylla_remote_link::client::{ClientConfig, ClientError, SealedClient};
use hylla_remote_link::handshake::{KEY_LEN, Mode, PSK_LEN, Responder, StaticKeypair};
use hylla_remote_link::link::{PairingLink, PairingSecret};
use hylla_remote_link::record::{Inbound, RecordCodec};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

const PATH: &str = "/term";
const MAX_FRAME: usize = 4 * 1024 * 1024;
const PSK: [u8; PSK_LEN] = [0x5a; PSK_LEN];
/// Frame that makes the responder end the link with a sealed CLOSE.
const CLOSE_ME: &[u8] = b"close-me";
const DESKTOP_CLOSE_CODE: u16 = 4100;
const DESKTOP_CLOSE_REASON: &str = "desktop ended the session";

fn config() -> ClientConfig {
    ClientConfig {
        path: PATH.to_owned(),
        max_frame: MAX_FRAME,
        handshake_timeout: Duration::from_secs(5),
    }
}

#[derive(Debug)]
struct Admitted {
    mode: Mode,
    phone: [u8; KEY_LEN],
    label: Option<String>,
    handshake_hash: [u8; 32],
}

#[derive(Default)]
struct DesktopState {
    offer: Option<[u8; PSK_LEN]>,
    enrolled: Vec<[u8; KEY_LEN]>,
}

struct InProcessDesktop {
    addr: SocketAddr,
    keys: StaticKeypair,
    state: Arc<Mutex<DesktopState>>,
    admitted: mpsc::UnboundedReceiver<Admitted>,
}

impl InProcessDesktop {
    async fn start(offer: Option<[u8; PSK_LEN]>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let keys = StaticKeypair::generate().expect("desktop key");
        let state = Arc::new(Mutex::new(DesktopState {
            offer,
            enrolled: Vec::new(),
        }));
        let (tx, admitted) = mpsc::unbounded_channel();
        let (k, s) = (keys.clone(), state.clone());
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                tokio::spawn(serve(tcp, k.clone(), s.clone(), tx.clone()));
            }
        });
        Self {
            addr,
            keys,
            state,
            admitted,
        }
    }

    fn link(&self, desktop_key: [u8; KEY_LEN]) -> PairingLink {
        PairingLink::new(self.addr, desktop_key, PairingSecret::from_bytes(PSK)).expect("link")
    }

    async fn next_admitted(&mut self) -> Admitted {
        tokio::time::timeout(Duration::from_secs(5), self.admitted.recv())
            .await
            .expect("responder admitted within 5 s")
            .expect("responder alive")
    }
}

async fn serve(
    tcp: TcpStream,
    keys: StaticKeypair,
    state: Arc<Mutex<DesktopState>>,
    admitted: mpsc::UnboundedSender<Admitted>,
) {
    let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(tcp, only_path).await else {
        return;
    };
    let Some(hello) = next_binary(&mut ws).await else {
        return;
    };
    let offer = state.lock().expect("state").offer;
    let responder = match Responder::read_hello(&keys, PATH.as_bytes(), &hello, offer.as_ref()) {
        Ok(r) => r,
        Err(_) => return reject(ws).await,
    };
    let phone = *responder.initiator_static();
    if responder.mode() == Mode::Resume && !state.lock().expect("state").enrolled.contains(&phone) {
        return reject(ws).await;
    }
    let Ok((awaiting, reply)) = responder.respond() else {
        return reject(ws).await;
    };
    if ws.send(Message::binary(reply)).await.is_err() {
        return;
    }
    let Some(confirm) = next_binary(&mut ws).await else {
        return;
    };
    let Ok(session) = awaiting.admit(&confirm) else {
        return reject(ws).await;
    };
    if session.mode() == Mode::Pair {
        // One offer, one phone: a second PAIR racing on the same secret is refused.
        let enrolled = {
            let mut s = state.lock().expect("state");
            let consumed = s.offer.take().is_some();
            if consumed {
                s.enrolled.push(phone);
            }
            consumed
        };
        if !enrolled {
            return reject(ws).await;
        }
    }
    // A dropped receiver means the test already finished with this desktop.
    let _ = admitted.send(Admitted {
        mode: session.mode(),
        phone,
        label: session.device_label().map(str::to_owned),
        handshake_hash: *session.handshake_hash(),
    });
    let mut codec = RecordCodec::new(session, MAX_FRAME);
    while let Some(record) = next_binary(&mut ws).await {
        match codec.open(&record) {
            Ok(None) => {}
            Ok(Some(Inbound::Frame(frame))) if frame == CLOSE_ME => {
                let close = codec
                    .seal_close(DESKTOP_CLOSE_CODE, DESKTOP_CLOSE_REASON)
                    .expect("seal close");
                let _ = ws.send(Message::binary(close)).await;
                let _ = ws.close(Some(bare_normal_close())).await;
                return;
            }
            Ok(Some(Inbound::Frame(frame))) => {
                for r in codec.seal_frame(&frame).expect("seal echo") {
                    if ws.send(Message::binary(r)).await.is_err() {
                        return;
                    }
                }
            }
            Ok(Some(Inbound::Close { .. })) | Err(_) => {
                let _ = ws.close(Some(bare_normal_close())).await;
                return;
            }
        }
    }
}

// The signature is tungstenite's `Callback`; the large error type is theirs.
#[allow(clippy::result_large_err)]
fn only_path(req: &Request, res: Response) -> Result<Response, ErrorResponse> {
    if req.uri().path() == PATH {
        Ok(res)
    } else {
        let mut refusal = ErrorResponse::new(None);
        *refusal.status_mut() = 404u16.try_into().expect("status");
        Err(refusal)
    }
}

async fn next_binary(ws: &mut WebSocketStream<TcpStream>) -> Option<Vec<u8>> {
    loop {
        match ws.next().await? {
            Ok(Message::Binary(b)) => return Some(b.to_vec()),
            Ok(Message::Ping(_) | Message::Pong(_)) => {}
            _ => return None,
        }
    }
}

fn bare_normal_close() -> CloseFrame {
    CloseFrame {
        code: CloseCode::Normal,
        reason: "".into(),
    }
}

/// Teardown sends here and above ignore errors: the peer may already be gone, and every
/// assertion is made on the client side.
async fn reject(mut ws: WebSocketStream<TcpStream>) {
    let _ = ws
        .close(Some(CloseFrame {
            code: CloseCode::Library(4000),
            reason: "rejected".into(),
        }))
        .await;
}

fn patterned(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

fn assert_rejected(result: Result<SealedClient, ClientError>) {
    match result {
        Err(ClientError::Rejected { code, reason }) => {
            assert_eq!((code, reason.as_str()), (4000, "rejected"));
        }
        Err(other) => panic!("expected the uniform 4000 refusal, got {other:?}"),
        Ok(_) => panic!("expected the uniform 4000 refusal, the link was established"),
    }
}

#[tokio::test]
async fn the_client_pairs_then_resumes_against_an_in_process_responder() {
    let mut desktop = InProcessDesktop::start(Some(PSK)).await;
    let link = desktop.link(*desktop.keys.public());
    let phone = StaticKeypair::generate().expect("phone key");

    // PAIR: the desktop authenticates the phone's key and label; both ends agree on the hash.
    let mut client = SealedClient::pair(&link, &phone, "Evan's phone", &config())
        .await
        .expect("pair");
    let seen = desktop.next_admitted().await;
    assert_eq!(seen.mode, Mode::Pair);
    assert_eq!(&seen.phone, phone.public());
    assert_eq!(seen.label.as_deref(), Some("Evan's phone"));
    assert_eq!(&seen.handshake_hash, client.session().handshake_hash());
    assert_eq!(client.session().remote_static(), desktop.keys.public());

    // Frames round-trip sealed, including one that must fragment across records.
    client.send(b"hello").await.expect("send small");
    assert_eq!(
        client.recv().await.expect("recv small"),
        Inbound::Frame(b"hello".to_vec())
    );
    let big = patterned(200 * 1024);
    client.send(&big).await.expect("send big");
    assert_eq!(client.recv().await.expect("recv big"), Inbound::Frame(big));
    client.close(1000, "done").await.expect("close");

    // The offer was one-time: the same link cannot enroll a second phone.
    let intruder = StaticKeypair::generate().expect("intruder key");
    assert_rejected(SealedClient::pair(&link, &intruder, "intruder", &config()).await);

    // RESUME from the pinned desktop key, no secret; a sealed CLOSE surfaces its code and reason.
    let mut resumed = SealedClient::resume(desktop.addr, desktop.keys.public(), &phone, &config())
        .await
        .expect("resume");
    let seen = desktop.next_admitted().await;
    assert_eq!(seen.mode, Mode::Resume);
    assert_eq!(&seen.phone, phone.public());
    assert_eq!(seen.label, None);
    assert_eq!(&seen.handshake_hash, resumed.session().handshake_hash());
    resumed.send(CLOSE_ME).await.expect("send close-me");
    assert_eq!(
        resumed.recv().await.expect("sealed close"),
        Inbound::Close {
            code: DESKTOP_CLOSE_CODE,
            reason: DESKTOP_CLOSE_REASON.to_owned(),
        }
    );

    // An unenrolled phone cannot RESUME.
    assert_rejected(
        SealedClient::resume(desktop.addr, desktop.keys.public(), &intruder, &config()).await,
    );
    assert_eq!(
        desktop.state.lock().expect("state").enrolled,
        vec![*phone.public()]
    );
}

#[tokio::test]
async fn a_client_given_the_wrong_desktop_key_fails_to_pair() {
    let mut desktop = InProcessDesktop::start(Some(PSK)).await;
    let foreign = StaticKeypair::generate().expect("foreign key");
    let phone = StaticKeypair::generate().expect("phone key");

    assert_rejected(
        SealedClient::pair(&desktop.link(*foreign.public()), &phone, "phone", &config()).await,
    );
    {
        let s = desktop.state.lock().expect("state");
        assert_eq!(
            s.offer,
            Some(PSK),
            "a failed pair must not consume the offer"
        );
        assert!(s.enrolled.is_empty());
    }

    // Control: the genuine key pairs with the same offer.
    SealedClient::pair(
        &desktop.link(*desktop.keys.public()),
        &phone,
        "phone",
        &config(),
    )
    .await
    .expect("genuine pair");
    assert_eq!(desktop.next_admitted().await.mode, Mode::Pair);
}

#[tokio::test]
async fn a_desktop_that_never_answers_fails_at_the_declared_handshake_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    // Accepts TCP and holds it silent, so only the client's own bound can end the attempt.
    let hold = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.expect("accept");
        tokio::time::sleep(Duration::from_secs(30)).await;
        drop(tcp);
    });
    let declared = Duration::from_millis(200);
    let cfg = ClientConfig {
        handshake_timeout: declared,
        ..config()
    };
    let phone = StaticKeypair::generate().expect("phone key");
    let desktop = StaticKeypair::generate().expect("desktop key");
    let started = std::time::Instant::now();
    let result = SealedClient::resume(addr, desktop.public(), &phone, &cfg).await;
    let elapsed = started.elapsed();
    match result {
        Err(ClientError::HandshakeTimeout(d)) => assert_eq!(d, declared),
        Err(other) => panic!("expected HandshakeTimeout, got {other:?}"),
        Ok(_) => panic!("expected HandshakeTimeout, the link was established"),
    }
    assert!(elapsed < Duration::from_secs(5), "timeout took {elapsed:?}");
    hold.abort();
}
