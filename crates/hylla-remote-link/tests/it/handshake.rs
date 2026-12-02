//! Handshake acceptance: PAIR and RESUME against real snow, with every tamper that must fail.

use hylla_remote_link::handshake::{
    Initiator, LinkError, MAC1_LEN, MAX_DEVICE_LABEL_BYTES, Mode, PAIR_PATTERN, PROLOGUE_TAG,
    PSK_LEN, Responder, Session, StaticKeypair, WIRE_VERSION, frame_hello,
};

const PATH: &[u8] = b"/term";
const PSK: [u8; PSK_LEN] = [7; PSK_LEN];

struct Parties {
    phone: StaticKeypair,
    desktop: StaticKeypair,
}

fn parties() -> Parties {
    Parties {
        phone: StaticKeypair::generate().expect("phone key"),
        desktop: StaticKeypair::generate().expect("desktop key"),
    }
}

fn pair_hello(p: &Parties, label: &str) -> (Initiator, Vec<u8>) {
    Initiator::pair(&p.phone, p.desktop.public(), &PSK, label, PATH).expect("pair hello")
}

fn resume_hello(p: &Parties) -> (Initiator, Vec<u8>) {
    Initiator::resume(&p.phone, p.desktop.public(), PATH).expect("resume hello")
}

/// Runs the whole exchange; returns (phone session, desktop session).
fn complete(
    p: &Parties,
    initiator: Initiator,
    hello: &[u8],
    psk: Option<&[u8; PSK_LEN]>,
) -> (Session, Session) {
    let responder = Responder::read_hello(&p.desktop, PATH, hello, psk).expect("read hello");
    assert_eq!(responder.initiator_static(), p.phone.public());
    let (awaiting, reply) = responder.respond().expect("respond");
    let (phone, confirm) = initiator.read_reply(&reply).expect("read reply");
    let desktop = awaiting.admit(&confirm).expect("admit");
    (phone, desktop)
}

fn assert_agree(mut phone: Session, mut desktop: Session, p: &Parties) {
    assert_eq!(phone.handshake_hash(), desktop.handshake_hash());
    assert_eq!(phone.remote_static(), p.desktop.public());
    assert_eq!(desktop.remote_static(), p.phone.public());
    let up = phone.seal(b"ls\n").expect("seal up");
    assert_eq!(desktop.open(&up).expect("open up"), b"ls\n");
    let down = desktop.seal(b"ok").expect("seal down");
    assert_eq!(phone.open(&down).expect("open down"), b"ok");
}

fn with_mode_byte(hello: &[u8], mode: u8) -> Vec<u8> {
    let mut out = hello.to_vec();
    out[1] = mode;
    out
}

/// Noise message 1 alone, without the version, mode and mac1 framing.
fn noise_of(hello: &[u8]) -> &[u8] {
    &hello[2..hello.len() - MAC1_LEN]
}

/// Re-framed with a valid mac1 for `desktop`: what a sender who knows the desktop's public key
/// can put on the wire, so Noise itself is what must refuse.
fn reframed(hello: &[u8], mode: Mode, desktop: &StaticKeypair) -> Vec<u8> {
    frame_hello(mode, desktop.public(), noise_of(hello)).expect("framed")
}

#[test]
fn a_flipped_mode_byte_wrong_psk_or_foreign_desktop_key_fails_and_the_genuine_pair_agrees_on_the_handshake_hash()
 {
    let p = parties();

    let (initiator, hello) = pair_hello(&p, "Evan's iPhone");
    assert_eq!(hello[0], WIRE_VERSION);
    assert_eq!(hello[1], Mode::Pair as u8);
    let responder = Responder::read_hello(&p.desktop, PATH, &hello, Some(&PSK)).expect("read");
    assert_eq!(responder.mode(), Mode::Pair);
    assert_eq!(responder.device_label(), Some("Evan's iPhone"));
    let (awaiting, reply) = responder.respond().expect("respond");
    let (phone, confirm) = initiator.read_reply(&reply).expect("reply");
    let desktop = awaiting.admit(&confirm).expect("admit");
    assert_eq!(desktop.device_label(), Some("Evan's iPhone"));
    assert_eq!(desktop.mode(), Mode::Pair);
    assert_agree(phone, desktop, &p);

    let (initiator, hello) = resume_hello(&p);
    assert_eq!(hello[1], Mode::Resume as u8);
    let (phone, desktop) = complete(&p, initiator, &hello, None);
    assert_eq!(desktop.device_label(), None);
    assert_agree(phone, desktop, &p);

    // Flipped mode byte, both directions: mac1 refuses the bare flip, and the prologue refuses
    // a flip re-framed by someone who knows the desktop key.
    let (_, hello) = pair_hello(&p, "x");
    let flipped = with_mode_byte(&hello, Mode::Resume as u8);
    assert!(matches!(
        Responder::read_hello(&p.desktop, PATH, &flipped, Some(&PSK)),
        Err(LinkError::Mac1Mismatch)
    ));
    assert!(matches!(
        Responder::read_hello(
            &p.desktop,
            PATH,
            &reframed(&hello, Mode::Resume, &p.desktop),
            Some(&PSK)
        ),
        Err(LinkError::Handshake(_))
    ));
    let (_, hello) = resume_hello(&p);
    let flipped = with_mode_byte(&hello, Mode::Pair as u8);
    assert!(matches!(
        Responder::read_hello(&p.desktop, PATH, &flipped, Some(&PSK)),
        Err(LinkError::Mac1Mismatch)
    ));
    assert!(matches!(
        Responder::read_hello(
            &p.desktop,
            PATH,
            &reframed(&hello, Mode::Pair, &p.desktop),
            Some(&PSK)
        ),
        Err(LinkError::Handshake(_))
    ));

    // Wrong psk.
    let (_, hello) = pair_hello(&p, "x");
    let wrong = [8; PSK_LEN];
    assert!(matches!(
        Responder::read_hello(&p.desktop, PATH, &hello, Some(&wrong)),
        Err(LinkError::Handshake(_))
    ));

    // The phone pinned a foreign desktop key: the real desktop cannot read it, at mac1 or,
    // re-framed, at Noise.
    let foreign = StaticKeypair::generate().expect("foreign");
    let (_, hello) = Initiator::pair(&p.phone, foreign.public(), &PSK, "x", PATH).expect("hello");
    assert!(matches!(
        Responder::read_hello(&p.desktop, PATH, &hello, Some(&PSK)),
        Err(LinkError::Mac1Mismatch)
    ));
    assert!(matches!(
        Responder::read_hello(
            &p.desktop,
            PATH,
            &reframed(&hello, Mode::Pair, &p.desktop),
            Some(&PSK)
        ),
        Err(LinkError::Handshake(_))
    ));
    let (_, hello) = Initiator::resume(&p.phone, foreign.public(), PATH).expect("hello");
    assert!(matches!(
        Responder::read_hello(&p.desktop, PATH, &hello, None),
        Err(LinkError::Mac1Mismatch)
    ));
    assert!(matches!(
        Responder::read_hello(
            &p.desktop,
            PATH,
            &reframed(&hello, Mode::Resume, &p.desktop),
            None
        ),
        Err(LinkError::Handshake(_))
    ));

    // An impostor desktop holding the psk still cannot read a hello pinned to the real one.
    let (_, hello) = pair_hello(&p, "x");
    assert!(matches!(
        Responder::read_hello(&foreign, PATH, &hello, Some(&PSK)),
        Err(LinkError::Mac1Mismatch)
    ));
    assert!(matches!(
        Responder::read_hello(
            &foreign,
            PATH,
            &reframed(&hello, Mode::Pair, &foreign),
            Some(&PSK)
        ),
        Err(LinkError::Handshake(_))
    ));

    // A hello spliced onto another endpoint fails.
    let (_, hello) = resume_hello(&p);
    assert!(matches!(
        Responder::read_hello(&p.desktop, b"/rpc", &hello, None),
        Err(LinkError::Handshake(_))
    ));
}

#[test]
fn a_replayed_message_1_cannot_produce_a_valid_confirm() {
    let p = parties();
    for mode in [Mode::Pair, Mode::Resume] {
        let (initiator, hello) = match mode {
            Mode::Pair => pair_hello(&p, "phone"),
            Mode::Resume => resume_hello(&p),
        };
        let psk = (mode == Mode::Pair).then_some(&PSK);
        let responder = Responder::read_hello(&p.desktop, PATH, &hello, psk).expect("read");
        let (awaiting, reply) = responder.respond().expect("respond");
        let (_phone, genuine_confirm) = initiator.read_reply(&reply).expect("reply");
        awaiting.admit(&genuine_confirm).expect("genuine admit");

        // The replayer holds only captured bytes: message 1 and the old CONFIRM.
        let replayed = Responder::read_hello(&p.desktop, PATH, &hello, psk).expect("replay reads");
        let (awaiting, _fresh_reply) = replayed.respond().expect("respond");
        assert!(matches!(
            awaiting.admit(&genuine_confirm),
            Err(LinkError::ConfirmRejected)
        ));

        let replayed = Responder::read_hello(&p.desktop, PATH, &hello, psk).expect("replay reads");
        let (awaiting, _) = replayed.respond().expect("respond");
        assert!(matches!(
            awaiting.admit(&[0u8; 17]),
            Err(LinkError::ConfirmRejected)
        ));
    }
}

#[test]
fn a_malformed_first_message_is_a_typed_refusal() {
    let p = parties();
    let (_, hello) = resume_hello(&p);
    assert!(matches!(
        Responder::read_hello(&p.desktop, PATH, &[], None),
        Err(LinkError::Truncated)
    ));
    assert!(matches!(
        Responder::read_hello(&p.desktop, PATH, &hello[..1], None),
        Err(LinkError::Truncated)
    ));
    for old in [0x01, 0x02] {
        let mut stale = hello.clone();
        stale[0] = old;
        assert!(matches!(
            Responder::read_hello(&p.desktop, PATH, &stale, None),
            Err(LinkError::UnsupportedVersion(v)) if v == old
        ));
    }
    assert!(matches!(
        Responder::read_hello(&p.desktop, PATH, &with_mode_byte(&hello, 0x7f), None),
        Err(LinkError::UnknownMode(0x7f))
    ));
    // Too short to carry any noise beside the mac1.
    assert!(matches!(
        Responder::read_hello(&p.desktop, PATH, &hello[..2 + MAC1_LEN], None),
        Err(LinkError::Truncated)
    ));
    assert!(matches!(
        Responder::read_hello(&p.desktop, PATH, &hello[..10], None),
        Err(LinkError::Truncated)
    ));
    let short =
        frame_hello(Mode::Resume, p.desktop.public(), &noise_of(&hello)[..8]).expect("framed");
    assert!(matches!(
        Responder::read_hello(&p.desktop, PATH, &short, None),
        Err(LinkError::Handshake(_))
    ));
    let (_, pair) = pair_hello(&p, "x");
    assert!(matches!(
        Responder::read_hello(&p.desktop, PATH, &pair, None),
        Err(LinkError::NoPairingOffer)
    ));
    let oversized = vec![0u8; 70_000];
    assert!(Responder::read_hello(&p.desktop, PATH, &oversized, None).is_err());
}

#[test]
fn a_device_label_over_64_bytes_is_refused_on_both_sides() {
    let p = parties();
    let long = "é".repeat(MAX_DEVICE_LABEL_BYTES / 2 + 1);
    assert!(matches!(
        Initiator::pair(&p.phone, p.desktop.public(), &PSK, &long, PATH),
        Err(LinkError::LabelTooLong { .. })
    ));
    let max = "a".repeat(MAX_DEVICE_LABEL_BYTES);
    let (initiator, hello) = pair_hello(&p, &max);
    let (_, desktop) = complete(&p, initiator, &hello, Some(&PSK));
    assert_eq!(desktop.device_label(), Some(max.as_str()));

    // A hand-built hello bypassing the initiator's check.
    let crafted = crafted_pair_hello(&p, &[b'a'; MAX_DEVICE_LABEL_BYTES + 1]);
    assert!(matches!(
        Responder::read_hello(&p.desktop, PATH, &crafted, Some(&PSK)),
        Err(LinkError::LabelTooLong { .. })
    ));
    let crafted = crafted_pair_hello(&p, &[0xff, 0xfe]);
    assert!(matches!(
        Responder::read_hello(&p.desktop, PATH, &crafted, Some(&PSK)),
        Err(LinkError::LabelNotUtf8)
    ));
}

#[test]
fn a_resume_hello_carrying_a_payload_is_refused() {
    let p = parties();
    let mut prologue = PROLOGUE_TAG.to_vec();
    prologue.push(Mode::Resume as u8);
    prologue.extend_from_slice(PATH);
    let mut hs = snow::Builder::new(
        hylla_remote_link::handshake::RESUME_PATTERN
            .parse()
            .expect("params"),
    )
    .local_private_key(p.phone.private())
    .and_then(|b| b.remote_public_key(p.desktop.public()))
    .and_then(|b| b.prologue(&prologue))
    .and_then(|b| b.build_initiator())
    .expect("snow initiator");
    let mut buf = vec![0u8; 65535];
    let n = hs.write_message(b"smuggled", &mut buf).expect("write");
    let hello = frame_hello(Mode::Resume, p.desktop.public(), &buf[..n]).expect("framed");
    assert!(matches!(
        Responder::read_hello(&p.desktop, PATH, &hello, None),
        Err(LinkError::UnexpectedPayload)
    ));
}

fn crafted_pair_hello(p: &Parties, payload: &[u8]) -> Vec<u8> {
    let mut prologue = PROLOGUE_TAG.to_vec();
    prologue.push(Mode::Pair as u8);
    prologue.extend_from_slice(PATH);
    let mut hs = snow::Builder::new(PAIR_PATTERN.parse().expect("params"))
        .local_private_key(p.phone.private())
        .and_then(|b| b.remote_public_key(p.desktop.public()))
        .and_then(|b| b.psk(1, &PSK))
        .and_then(|b| b.prologue(&prologue))
        .and_then(|b| b.build_initiator())
        .expect("snow initiator");
    let mut buf = vec![0u8; 65535];
    let n = hs.write_message(payload, &mut buf).expect("write");
    frame_hello(Mode::Pair, p.desktop.public(), &buf[..n]).expect("framed")
}
