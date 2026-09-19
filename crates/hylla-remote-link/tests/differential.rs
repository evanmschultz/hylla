//! Our handshake against an independent Noise implementation: snow is unaudited, so agreement
//! with a second implementation on the same transcript is the check that our framing, prologue
//! and psk placement are Noise's and not a private dialect.

use hylla_remote_link::handshake::{
    CONFIRM_KIND, Initiator, MAC1_LEN, Mode, PROLOGUE_TAG, PSK_LEN, Responder, StaticKeypair,
    frame_hello,
};
use noise_protocol::patterns::{noise_ik, noise_ik_psk1};
use noise_protocol::{CipherState, HandshakeState, HandshakeStateBuilder, U8Array};
use noise_rust_crypto::{Blake2s, ChaCha20Poly1305, X25519};

type Theirs = HandshakeState<X25519, ChaCha20Poly1305, Blake2s>;
type TheirCipher = CipherState<ChaCha20Poly1305>;

const PATH: &[u8] = b"/ws";
const PSK: [u8; PSK_LEN] = [0x42; PSK_LEN];
const LABEL: &str = "differential phone";

fn prologue(mode: Mode) -> Vec<u8> {
    let mut p = PROLOGUE_TAG.to_vec();
    p.push(mode as u8);
    p.extend_from_slice(PATH);
    p
}

fn theirs(mode: Mode, initiator: bool, local: &StaticKeypair, remote: Option<&[u8; 32]>) -> Theirs {
    let prologue = prologue(mode);
    let mut b = HandshakeStateBuilder::<X25519>::new();
    b.set_pattern(match mode {
        Mode::Pair => noise_ik_psk1(),
        Mode::Resume => noise_ik(),
    })
    .set_is_initiator(initiator)
    .set_prologue(&prologue)
    .set_s(U8Array::from_slice(local.private()));
    if let Some(rs) = remote {
        b.set_rs(*rs);
    }
    let mut hs = b.build_handshake_state::<ChaCha20Poly1305, Blake2s>();
    if mode == Mode::Pair {
        hs.push_psk(&PSK);
    }
    hs
}

fn payload(mode: Mode) -> &'static [u8] {
    match mode {
        Mode::Pair => LABEL.as_bytes(),
        Mode::Resume => b"",
    }
}

/// Our phone against their desktop.
fn ours_initiates(mode: Mode) {
    let phone = StaticKeypair::generate().expect("phone key");
    let desktop = StaticKeypair::generate().expect("desktop key");
    let (initiator, hello) = match mode {
        Mode::Pair => Initiator::pair(&phone, desktop.public(), &PSK, LABEL, PATH),
        Mode::Resume => Initiator::resume(&phone, desktop.public(), PATH),
    }
    .expect("our hello");
    let noise = &hello[2..hello.len() - MAC1_LEN];
    assert_eq!(
        frame_hello(mode, desktop.public(), noise).expect("reframed"),
        hello,
        "our framing is exactly version, mode, noise, mac1"
    );

    let mut their_desktop = theirs(mode, false, &desktop, None);
    let read = their_desktop
        .read_message_vec(noise)
        .expect("they read ours");
    assert_eq!(read, payload(mode));
    assert_eq!(their_desktop.get_rs(), Some(*phone.public()));
    let reply = their_desktop.write_message_vec(&[]).expect("their reply");
    assert!(their_desktop.completed());

    let (mut session, confirm) = initiator.read_reply(&reply).expect("we read theirs");
    assert_eq!(
        session.handshake_hash().as_slice(),
        their_desktop.get_hash()
    );
    let (mut up, mut down): (TheirCipher, TheirCipher) = their_desktop.get_ciphers();
    assert_eq!(
        up.decrypt_vec(&confirm).expect("their open"),
        [CONFIRM_KIND]
    );
    let sealed = session.seal(b"ls -la\n").expect("our seal");
    assert_eq!(up.decrypt_vec(&sealed).expect("their open"), b"ls -la\n");
    let back = down.encrypt_vec(b"total 0\n");
    assert_eq!(session.open(&back).expect("our open"), b"total 0\n");
}

/// Their phone against our desktop.
fn theirs_initiates(mode: Mode) {
    let phone = StaticKeypair::generate().expect("phone key");
    let desktop = StaticKeypair::generate().expect("desktop key");
    let mut their_phone = theirs(mode, true, &phone, Some(desktop.public()));
    let noise = their_phone
        .write_message_vec(payload(mode))
        .expect("their hello");
    let hello = frame_hello(mode, desktop.public(), &noise).expect("framed");

    let psk = (mode == Mode::Pair).then_some(&PSK);
    let responder = Responder::read_hello(&desktop, PATH, &hello, psk).expect("we read theirs");
    assert_eq!(responder.mode(), mode);
    assert_eq!(responder.initiator_static(), phone.public());
    assert_eq!(
        responder.device_label(),
        (mode == Mode::Pair).then_some(LABEL)
    );
    let (awaiting, reply) = responder.respond().expect("our reply");
    assert!(
        their_phone
            .read_message_vec(&reply)
            .expect("they read ours")
            .is_empty()
    );
    assert!(their_phone.completed());

    let (mut up, mut down): (TheirCipher, TheirCipher) = their_phone.get_ciphers();
    let confirm = up.encrypt_vec(&[CONFIRM_KIND]);
    let mut session = awaiting.admit(&confirm).expect("their confirm admits");
    assert_eq!(session.handshake_hash().as_slice(), their_phone.get_hash());
    assert_eq!(session.remote_static(), phone.public());
    let sealed = up.encrypt_vec(b"echo hi\n");
    assert_eq!(session.open(&sealed).expect("our open"), b"echo hi\n");
    let back = session.seal(b"hi\n").expect("our seal");
    assert_eq!(down.decrypt_vec(&back).expect("their open"), b"hi\n");
}

#[test]
fn our_pair_and_resume_handshakes_interoperate_with_noise_protocol_and_derive_the_same_handshake_hash()
 {
    for mode in [Mode::Pair, Mode::Resume] {
        ours_initiates(mode);
        theirs_initiates(mode);
    }
}
