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
