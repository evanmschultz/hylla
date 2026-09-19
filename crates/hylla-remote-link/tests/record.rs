//! Record codec acceptance over real snow sessions: fragmentation, the reassembly bound, and
//! every replay, reorder or tamper that must end the link.

use std::time::Duration;

use hylla_remote_link::handshake::{
    CONFIRM_KIND, Initiator, MAX_NOISE_MESSAGE, Responder, Session, StaticKeypair,
};
use hylla_remote_link::record::{
    Inbound, KIND_ADMIT, KIND_CLOSE, KIND_FRAME_LAST, KIND_FRAME_MORE, LinkBounds,
    MAX_FRAGMENT_BODY, RecordCodec, RecordError,
};

const PATH: &[u8] = b"/term";
/// The desktop's existing WebSocket write bound, passed in by the caller in production.
const MAX_FRAME: usize = 4 * 1024 * 1024;

/// (phone session, desktop session) after a genuine RESUME with CONFIRM consumed.
fn sessions() -> (Session, Session) {
    let phone = StaticKeypair::generate().expect("phone key");
    let desktop = StaticKeypair::generate().expect("desktop key");
    let (initiator, hello) =
        Initiator::resume(&phone, desktop.public(), PATH).expect("resume hello");
    let responder = Responder::read_hello(&desktop, PATH, &hello, None).expect("read hello");
    let (awaiting, reply) = responder.respond().expect("respond");
    let (phone, confirm) = initiator.read_reply(&reply).expect("read reply");
    let desktop = awaiting.admit(&confirm).expect("admit");
    (phone, desktop)
}

fn codecs(max_frame: usize) -> (RecordCodec, RecordCodec) {
    let (phone, desktop) = sessions();
    (
        RecordCodec::new(phone, max_frame),
        RecordCodec::new(desktop, max_frame),
    )
}

fn patterned(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

/// Feeds every record; returns the one completed inbound, asserting none arrived early.
fn deliver(rx: &mut RecordCodec, records: &[Vec<u8>]) -> Inbound {
    let (last, head) = records.split_last().expect("at least one record");
    for (i, r) in head.iter().enumerate() {
        assert!(
            rx.open(r).expect("fragment opens").is_none(),
            "record {i} completed a frame early"
        );
    }
    rx.open(last).expect("last opens").expect("frame completes")
}

#[test]
fn a_4_mib_frame_round_trips_in_fragments_and_a_replayed_reordered_or_bit_flipped_record_is_refused()
 {
    // A 4 MiB frame fragments into Noise-sized records and reassembles byte-exact.
    let (mut phone, mut desktop) = codecs(MAX_FRAME);
    let frame = patterned(MAX_FRAME);
    let records = phone.seal_frame(&frame).expect("seal 4 MiB");
    assert_eq!(records.len(), MAX_FRAME.div_ceil(MAX_FRAGMENT_BODY));
    assert!(records.iter().all(|r| r.len() <= MAX_NOISE_MESSAGE));
    assert!(records.len() > 1, "a 4 MiB frame must fragment");
    assert_eq!(deliver(&mut desktop, &records), Inbound::Frame(frame));

    // The other direction on the same link, and a frame after a frame, both still work.
    let back = desktop.seal_frame(b"ok").expect("seal back");
    assert_eq!(deliver(&mut phone, &back), Inbound::Frame(b"ok".to_vec()));
    let empty = phone.seal_frame(&[]).expect("seal empty");
    assert_eq!(empty.len(), 1);
    assert_eq!(deliver(&mut desktop, &empty), Inbound::Frame(Vec::new()));

    // One byte past the receiver's bound is refused, whatever the sender allowed.
    let (phone_s, desktop_s) = sessions();
    let mut lax = RecordCodec::new(phone_s, usize::MAX);
    let mut strict = RecordCodec::new(desktop_s, MAX_FRAME);
    let over = lax.seal_frame(&patterned(MAX_FRAME + 1)).expect("lax seal");
    let refused = over
        .iter()
        .map(|r| strict.open(r))
        .find_map(Result::err)
        .expect("oversize frame refused");
    assert!(
        matches!(refused, RecordError::FrameTooLarge { limit, .. } if limit == MAX_FRAME),
        "{refused:?}"
    );

    // Replay: the same record twice is fatal, and the link stays dead for genuine records.
    let (mut phone, mut desktop) = codecs(MAX_FRAME);
    let a = phone.seal_frame(b"a").expect("seal a");
    let b = phone.seal_frame(b"b").expect("seal b");
    assert_eq!(deliver(&mut desktop, &a), Inbound::Frame(b"a".to_vec()));
    assert!(matches!(desktop.open(&a[0]), Err(RecordError::Open(_))));
    assert!(matches!(desktop.open(&b[0]), Err(RecordError::Dead)));

    // Reorder: the second record delivered first is fatal.
    let (mut phone, mut desktop) = codecs(MAX_FRAME);
    let a = phone.seal_frame(b"a").expect("seal a");
    let b = phone.seal_frame(b"b").expect("seal b");
    assert!(matches!(desktop.open(&b[0]), Err(RecordError::Open(_))));
    assert!(matches!(desktop.open(&a[0]), Err(RecordError::Dead)));

    // Bit flip, in the body and in the tag: fatal, and the untouched original is refused after,
    // even though snow leaves its nonce where it was on a failed decrypt.
    for position in [0usize, usize::MAX] {
        let (mut phone, mut desktop) = codecs(MAX_FRAME);
        let a = phone.seal_frame(b"hello").expect("seal");
        let mut flipped = a[0].clone();
        let at = position.min(flipped.len() - 1);
        flipped[at] ^= 0x01;
        assert!(matches!(desktop.open(&flipped), Err(RecordError::Open(_))));
        assert!(matches!(desktop.open(&a[0]), Err(RecordError::Dead)));
    }
}

fn admit_body(max_frame: u64, ms: u64) -> Vec<u8> {
    let mut body = max_frame.to_be_bytes().to_vec();
    body.extend_from_slice(&ms.to_be_bytes());
    body
}

#[test]
fn admit_carries_the_desktops_declared_bounds_and_bounds_the_phones_codec() {
    let declared = LinkBounds {
        max_frame: 70_000,
        handshake_timeout: Duration::from_millis(1234),
    };
    let (phone, desktop) = sessions();
    let mut desktop = RecordCodec::new(desktop, declared.max_frame);
    let admit = desktop
        .seal_admit(declared.handshake_timeout)
        .expect("seal admit");
    let (mut phone, bounds) = RecordCodec::admitted(phone, &admit).expect("admitted");
    assert_eq!(bounds, declared);

    // The phone's codec holds the desktop's bound, not one of its own.
    let at_bound = phone
        .seal_frame(&patterned(declared.max_frame))
        .expect("at bound");
    assert_eq!(
        deliver(&mut desktop, &at_bound),
        Inbound::Frame(patterned(declared.max_frame))
    );
    let over = phone.seal_frame(&patterned(declared.max_frame + 1));
    assert!(
        matches!(over, Err(RecordError::FrameTooLarge { limit, .. }) if limit == declared.max_frame),
        "{over:?}"
    );
}

#[test]
fn a_first_record_that_is_not_a_complete_admit_is_refused() {
    type Expect = fn(&RecordError) -> bool;
    let mut short = vec![KIND_ADMIT];
    short.extend_from_slice(&4096u64.to_be_bytes());
    let mut zero_frame = vec![KIND_ADMIT];
    zero_frame.extend_from_slice(&admit_body(0, 5000));
    let mut zero_timeout = vec![KIND_ADMIT];
    zero_timeout.extend_from_slice(&admit_body(4096, 0));
    let mut long = vec![KIND_ADMIT];
    long.extend_from_slice(&admit_body(4096, 5000));
    long.push(0);
    let bad: [(Vec<u8>, Expect); 6] = [
        (vec![], |e| matches!(e, RecordError::Empty)),
        (vec![KIND_ADMIT], |e| {
            matches!(e, RecordError::AdmitLength { len: 0 })
        }),
        (short, |e| matches!(e, RecordError::AdmitLength { len: 8 })),
        (long, |e| matches!(e, RecordError::AdmitLength { len: 17 })),
        (zero_frame, |e| {
            matches!(e, RecordError::AdmitBound("max_frame"))
        }),
        (zero_timeout, |e| {
            matches!(e, RecordError::AdmitBound("handshake timeout"))
        }),
    ];
    for (plaintext, expected) in &bad {
        let (phone, mut desktop) = sessions();
        let record = desktop.seal(plaintext).expect("raw seal");
        let err = RecordCodec::admitted(phone, &record).expect_err("refused");
        assert!(expected(&err), "{plaintext:?} gave {err:?}");
    }
    // A frame where ADMIT belongs: the desktop never admitted.
    let (phone, mut desktop) = sessions();
    let frame = desktop.seal(&[KIND_FRAME_LAST, 1]).expect("raw seal");
    let err = RecordCodec::admitted(phone, &frame).expect_err("refused");
    assert!(
        matches!(err, RecordError::NotAdmitted(KIND_FRAME_LAST)),
        "{err:?}"
    );

    // The desktop cannot declare a bound the wire cannot carry.
    let (_, desktop) = sessions();
    let mut desktop = RecordCodec::new(desktop, MAX_FRAME);
    for bad in [Duration::ZERO, Duration::from_micros(1500)] {
        assert!(matches!(
            desktop.seal_admit(bad),
            Err(RecordError::AdmitBound("handshake timeout"))
        ));
    }
}

#[test]
fn a_sealed_close_carries_its_code_and_reason_and_ends_the_inbound_side() {
    let (mut phone, mut desktop) = codecs(MAX_FRAME);
    let close = desktop
        .seal_close(4001, "device revoked")
        .expect("seal close");
    assert_eq!(
        phone.open(&close).expect("open close"),
        Some(Inbound::Close {
            code: 4001,
            reason: "device revoked".to_owned()
        })
    );
    let late = desktop.seal_frame(b"late");
    assert!(matches!(late, Err(RecordError::Closed)), "{late:?}");
    assert!(matches!(
        desktop.seal_close(1000, ""),
        Err(RecordError::Closed)
    ));
}

#[test]
fn a_record_that_decrypts_but_breaks_the_grammar_is_fatal() {
    type Expect = fn(&RecordError) -> bool;
    let bad: [(&[u8], Expect); 5] = [
        (&[], |e| matches!(e, RecordError::Empty)),
        (&[0x7f], |e| matches!(e, RecordError::UnknownKind(0x7f))),
        (&[CONFIRM_KIND], |e| {
            matches!(e, RecordError::UnexpectedConfirm)
        }),
        (&[KIND_CLOSE, 0x0f], |e| {
            matches!(e, RecordError::CloseTruncated)
        }),
        (&[KIND_CLOSE, 0x03, 0xe8, 0xff], |e| {
            matches!(e, RecordError::CloseReasonNotUtf8)
        }),
    ];
    for (plaintext, expected) in &bad {
        let (mut phone, desktop) = sessions();
        let mut desktop = RecordCodec::new(desktop, MAX_FRAME);
        let record = phone.seal(plaintext).expect("raw seal");
        let err = desktop
            .open(&record)
            .expect_err("grammar violation refused");
        assert!(expected(&err), "{plaintext:?} gave {err:?}");
        let follow = phone.seal(&[KIND_FRAME_LAST]).expect("raw seal");
        assert!(matches!(desktop.open(&follow), Err(RecordError::Dead)));
    }
    // ADMIT after admission, from either side, is refused the same way.
    let (mut phone, desktop) = sessions();
    let mut desktop = RecordCodec::new(desktop, MAX_FRAME);
    let mut admit = vec![KIND_ADMIT];
    admit.extend_from_slice(&admit_body(1, 1));
    let record = phone.seal(&admit).expect("raw seal");
    assert!(matches!(
        desktop.open(&record),
        Err(RecordError::UnexpectedAdmit)
    ));
    // CONFIRM in the middle of a fragmented frame is refused the same way.
    let (mut phone, desktop) = sessions();
    let mut desktop = RecordCodec::new(desktop, MAX_FRAME);
    let more = phone.seal(&[KIND_FRAME_MORE, 1]).expect("raw seal");
    assert_eq!(desktop.open(&more).expect("fragment"), None);
    let confirm = phone.seal(&[CONFIRM_KIND]).expect("raw seal");
    assert!(matches!(
        desktop.open(&confirm),
        Err(RecordError::UnexpectedConfirm)
    ));
}
