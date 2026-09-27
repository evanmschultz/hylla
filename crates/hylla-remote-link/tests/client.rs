//! Client adapter acceptance against the crate's in-process responder: real sockets, real
//! tungstenite, real snow, no desktop app.
#![cfg(feature = "test-responder")]

use std::time::Duration;

use hylla_remote_link::client::{ClientError, PinnedDesktop, SealedClient};
use hylla_remote_link::handshake::{Mode, PSK_LEN, StaticKeypair};
use hylla_remote_link::pacing::KeystrokePolicy;
use hylla_remote_link::record::{Inbound, LinkBounds, RecordBuckets};
use hylla_remote_link::test_responder::{InProcessDesktop, REJECT_CODE, REJECT_REASON};
use tokio::net::TcpListener;

const PATH: &str = "/term";
/// Distinct from any bound the client could hold on its own, so a pass proves it read the
/// desktop's declaration.
fn declared_bounds() -> LinkBounds {
    let buckets = RecordBuckets::new(vec![61, 777, 40_009]).expect("buckets");
    LinkBounds {
        max_frame: 3 * 1024 * 1024 + 7,
        handshake_timeout: Duration::from_millis(4321),
        keystrokes: KeystrokePolicy::from_millis(3, 41, 97, 777, &buckets).expect("policy"),
        buckets,
    }
}
const PSK: [u8; PSK_LEN] = [0x5a; PSK_LEN];
const DESKTOP_CLOSE_CODE: u16 = 4100;
const DESKTOP_CLOSE_REASON: &str = "desktop ended the session";

async fn desktop_with_offer() -> InProcessDesktop {
    InProcessDesktop::start(PATH, declared_bounds(), Some(PSK)).await
}

fn patterned(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

fn assert_rejected(result: Result<SealedClient, ClientError>) {
    match result {
        Err(ClientError::Rejected { code, reason }) => {
            assert_eq!((code, reason.as_str()), (REJECT_CODE, REJECT_REASON));
        }
        Err(other) => panic!("expected the uniform 4000 refusal, got {other:?}"),
        Ok(_) => panic!("expected the uniform 4000 refusal, the link was established"),
    }
}

#[tokio::test]
async fn the_client_pairs_then_resumes_against_an_in_process_responder() {
    let mut desktop = desktop_with_offer().await;
    let link = desktop.link(*desktop.public(), PSK);
    let phone = StaticKeypair::generate().expect("phone key");

    // PAIR: the desktop authenticates the phone's key and label; both ends agree on the hash.
    let mut client = SealedClient::pair(&link, &phone, "Evan's phone", PATH)
        .await
        .expect("pair");
    let mut seen = desktop.next_admitted().await;
    assert_eq!(seen.mode, Mode::Pair);
    assert_eq!(&seen.phone, phone.public());
    assert_eq!(seen.label.as_deref(), Some("Evan's phone"));
    assert_eq!(&seen.handshake_hash, client.session().handshake_hash());
    assert_eq!(client.session().remote_static(), desktop.public());
    // The bounds are the desktop's, carried sealed in ADMIT.
    assert_eq!(client.bounds(), &declared_bounds());
    let pinned = client.pinned();
    assert_eq!(
        pinned,
        PinnedDesktop {
            addr: desktop.addr(),
            also: Vec::new(),
            public: *desktop.public(),
            handshake_timeout: declared_bounds().handshake_timeout,
        }
    );

    // Frames cross sealed both ways, including one that must fragment across records.
    client.send(b"hello").await.expect("send small");
    assert_eq!(
        seen.link.next().await,
        Some(Inbound::Frame(b"hello".to_vec()))
    );
    seen.link.send(b"hi phone");
    assert_eq!(
        client.recv().await.expect("recv small"),
        Inbound::Frame(b"hi phone".to_vec())
    );
    let big = patterned(200 * 1024);
    client.send(&big).await.expect("send big");
    assert_eq!(seen.link.next().await, Some(Inbound::Frame(big.clone())));
    seen.link.send(&big);
    assert_eq!(client.recv().await.expect("recv big"), Inbound::Frame(big));
    client.close(1000, "done").await.expect("close");
    assert_eq!(
        seen.link.next().await,
        Some(Inbound::Close {
            code: 1000,
            reason: "done".to_owned(),
        })
    );

    // The offer was one-time: the same link cannot enroll a second phone.
    let intruder = StaticKeypair::generate().expect("intruder key");
    assert_rejected(SealedClient::pair(&link, &intruder, "intruder", PATH).await);

    // RESUME from the pin, no secret; a sealed CLOSE surfaces its code and reason.
    let mut resumed = SealedClient::resume(&pinned, &phone, PATH)
        .await
        .expect("resume");
    assert_eq!(resumed.bounds(), &declared_bounds());
    let seen = desktop.next_admitted().await;
    assert_eq!(seen.mode, Mode::Resume);
    assert_eq!(&seen.phone, phone.public());
    assert_eq!(seen.label, None);
    assert_eq!(&seen.handshake_hash, resumed.session().handshake_hash());
    seen.link.close(DESKTOP_CLOSE_CODE, DESKTOP_CLOSE_REASON);
    assert_eq!(
        resumed.recv().await.expect("sealed close"),
        Inbound::Close {
            code: DESKTOP_CLOSE_CODE,
            reason: DESKTOP_CLOSE_REASON.to_owned(),
        }
    );

    // An unenrolled phone cannot RESUME.
    assert_rejected(SealedClient::resume(&pinned, &intruder, PATH).await);
    assert_eq!(desktop.state().enrolled, vec![*phone.public()]);
}

#[tokio::test]
async fn a_pair_refused_after_confirm_is_a_refusal_not_a_link() {
    let desktop = desktop_with_offer().await;
    desktop.state().refuse_admission = true;
    let phone = StaticKeypair::generate().expect("phone key");

    assert_rejected(
        SealedClient::pair(&desktop.link(*desktop.public(), PSK), &phone, "phone", PATH).await,
    );

    // Control: the same desktop admitting lets the same pair through.
    desktop.state().refuse_admission = false;
    SealedClient::pair(&desktop.link(*desktop.public(), PSK), &phone, "phone", PATH)
        .await
        .expect("admitted pair");
}

#[tokio::test]
async fn a_client_given_the_wrong_desktop_key_fails_to_pair() {
    let mut desktop = desktop_with_offer().await;
    let foreign = StaticKeypair::generate().expect("foreign key");
    let phone = StaticKeypair::generate().expect("phone key");

    assert_rejected(
        SealedClient::pair(&desktop.link(*foreign.public(), PSK), &phone, "phone", PATH).await,
    );
    {
        let s = desktop.state();
        assert_eq!(
            s.offer,
            Some(PSK),
            "a failed pair must not consume the offer"
        );
        assert!(s.enrolled.is_empty());
    }

    // Control: the genuine key pairs with the same offer.
    SealedClient::pair(&desktop.link(*desktop.public(), PSK), &phone, "phone", PATH)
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
    let phone = StaticKeypair::generate().expect("phone key");
    let desktop = StaticKeypair::generate().expect("desktop key");
    let pinned = PinnedDesktop {
        addr,
        also: Vec::new(),
        public: *desktop.public(),
        handshake_timeout: declared,
    };
    let started = std::time::Instant::now();
    let result = SealedClient::resume(&pinned, &phone, PATH).await;
    let elapsed = started.elapsed();
    match result {
        Err(ClientError::HandshakeTimeout(d)) => assert_eq!(d, declared),
        Err(other) => panic!("expected HandshakeTimeout, got {other:?}"),
        Ok(_) => panic!("expected HandshakeTimeout, the link was established"),
    }
    assert!(elapsed < Duration::from_secs(5), "timeout took {elapsed:?}");
    hold.abort();
}

/// A port nothing listens on: bound once for a free number, then released.
async fn closed_port() -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    listener.local_addr().expect("addr")
}

/// The link's host is dead — a phone off the LAN — and a further address answers: the phone
/// pairs through it, pins every address, and resumes the same way.
#[tokio::test]
async fn a_dead_host_is_passed_over_for_a_further_address_on_pair_and_resume() {
    let mut desktop = desktop_with_offer().await;
    let dead = closed_port().await;
    let link = hylla_remote_link::link::PairingLink::new(
        dead,
        *desktop.public(),
        hylla_remote_link::link::PairingSecret::from_bytes(PSK),
        declared_bounds().handshake_timeout,
    )
    .expect("link")
    .with_also(vec![desktop.addr()])
    .expect("addresses");
    let phone = StaticKeypair::generate().expect("phone key");

    let client = SealedClient::pair(&link, &phone, "phone", PATH)
        .await
        .expect("pair through the further address");
    let paired = desktop.next_admitted().await.mode;
    let pinned = client.pinned();
    let resumed = SealedClient::resume(&pinned, &phone, PATH).await.is_ok();

    assert_eq!(
        (paired, pinned.addr, pinned.also, resumed),
        (Mode::Pair, dead, vec![desktop.addr()], true)
    );
}

/// Another host holding one of the desktop's addresses: it takes the WebSocket, counts the hello
/// it can never read, and refuses the way any Hylla desktop refuses a key that is not its own.
/// `silent` holds the connection instead, so only the phone's bound can end the attempt.
async fn impostor(
    silent: bool,
) -> (
    std::net::SocketAddr,
    std::sync::Arc<std::sync::atomic::AtomicUsize>,
) {
    use futures::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::protocol::CloseFrame;
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let hellos = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = hellos.clone();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let seen = seen.clone();
            tokio::spawn(async move {
                let Ok(mut ws) = tokio_tungstenite::accept_async(tcp).await else {
                    return;
                };
                if silent {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    return;
                }
                if let Some(Ok(Message::Binary(_))) = ws.next().await {
                    seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                // The phone may already have moved on; the refusal is best effort.
                let _ = ws
                    .send(Message::Close(Some(CloseFrame {
                        code: REJECT_CODE.into(),
                        reason: REJECT_REASON.into(),
                    })))
                    .await;
            });
        }
    });
    (addr, hellos)
}

fn link_to(
    desktop: &InProcessDesktop,
    first: std::net::SocketAddr,
    then: std::net::SocketAddr,
    bound: Duration,
) -> hylla_remote_link::link::PairingLink {
    hylla_remote_link::link::PairingLink::new(
        first,
        *desktop.public(),
        hylla_remote_link::link::PairingSecret::from_bytes(PSK),
        bound,
    )
    .expect("link")
    .with_also(vec![then])
    .expect("addresses")
}

/// Runs of each race: the first-listed address usually takes TCP first, so across these the
/// impostor is met before the desktop at least once, which the tests assert rather than assume.
const RACES: usize = 5;

/// A different host answering at the link's first address — another desktop, or whatever holds
/// that LAN address on the network the phone is on — never stops pairing through the next.
#[tokio::test]
async fn an_impostor_at_the_first_address_does_not_stop_pairing_through_the_next() {
    let (first, hellos) = impostor(false).await;
    let mut paired = Vec::new();
    for _ in 0..RACES {
        let mut desktop = desktop_with_offer().await;
        let link = link_to(
            &desktop,
            first,
            desktop.addr(),
            declared_bounds().handshake_timeout,
        );
        let phone = StaticKeypair::generate().expect("phone key");
        let client = SealedClient::pair(&link, &phone, "phone", PATH).await;
        paired.push((
            client.map(|c| c.pinned().public).ok(),
            desktop
                .admitted_within(Duration::from_secs(5))
                .await
                .map(|a| a.mode),
        ));
        assert_eq!(paired.last().expect("run").0, Some(*desktop.public()));
    }
    assert!(
        paired.iter().all(|p| p.1 == Some(Mode::Pair)),
        "every run paired through the desktop: {paired:?}"
    );
    assert!(
        hellos.load(std::sync::atomic::Ordering::SeqCst) >= 1,
        "the impostor was never met first, so the fallback went unexercised"
    );
}

/// A host that takes the connection and never answers costs one declared bound, then the phone
/// pairs through the next address.
#[tokio::test]
async fn a_silent_host_at_the_first_address_costs_one_bound_then_the_next_pairs() {
    let (first, _) = impostor(true).await;
    let bound = Duration::from_millis(300);
    let mut desktop = desktop_with_offer().await;
    let link = link_to(&desktop, first, desktop.addr(), bound);
    let phone = StaticKeypair::generate().expect("phone key");
    let started = std::time::Instant::now();

    SealedClient::pair(&link, &phone, "phone", PATH)
        .await
        .expect("pair through the second address");

    assert_eq!(desktop.next_admitted().await.mode, Mode::Pair);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "took {:?}",
        started.elapsed()
    );
}

/// Once the reply proves the desktop's key, its refusal is its answer: the phone does not ask
/// the same desktop again over another network, and does not ask anyone else.
#[tokio::test]
async fn a_refusal_from_the_proven_desktop_is_final() {
    let (second, hellos) = impostor(false).await;
    for _ in 0..RACES {
        let desktop = desktop_with_offer().await;
        desktop.state().refuse_admission = true;
        let link = link_to(
            &desktop,
            desktop.addr(),
            second,
            declared_bounds().handshake_timeout,
        );
        let phone = StaticKeypair::generate().expect("phone key");
        assert_rejected(SealedClient::pair(&link, &phone, "phone", PATH).await);
    }
    assert!(
        hellos.load(std::sync::atomic::Ordering::SeqCst) < RACES,
        "the phone went on to the second address after the desktop had answered"
    );
}

/// Every address refused: each is named with its own OS error, in the link's order, so the
/// phone can say which network failed and why.
#[tokio::test]
async fn when_no_address_answers_each_is_reported_with_its_own_error() {
    let (first, second) = (closed_port().await, closed_port().await);
    let desktop = StaticKeypair::generate().expect("desktop key");
    let pinned = PinnedDesktop {
        addr: first,
        also: vec![second],
        public: *desktop.public(),
        handshake_timeout: Duration::from_secs(5),
    };
    let phone = StaticKeypair::generate().expect("phone key");

    let reported = match SealedClient::resume(&pinned, &phone, PATH).await {
        Err(ClientError::Unreachable(tried)) => tried
            .iter()
            .map(|t| (t.addr, t.error.kind()))
            .collect::<Vec<_>>(),
        Err(other) => panic!("expected Unreachable, got {other:?}"),
        Ok(_) => panic!("expected Unreachable, the link was established"),
    };

    assert_eq!(
        reported,
        vec![
            (first, std::io::ErrorKind::ConnectionRefused),
            (second, std::io::ErrorKind::ConnectionRefused),
        ]
    );
}
