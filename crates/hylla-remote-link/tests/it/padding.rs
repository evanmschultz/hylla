//! Padded record plaintext: a record's length says which declared bucket its body fits, never
//! the body's length (Noise rev 34 §"Application responsibilities" recommends a padded payload
//! format for exactly this).

use std::time::Duration;

use hylla_remote_link::handshake::{Initiator, Responder, Session, StaticKeypair};
use hylla_remote_link::pacing::KeystrokePolicy;
use hylla_remote_link::record::{
    BucketError, Inbound, KIND_ADMIT, KIND_FRAME_LAST, LinkBounds, RECORD_HEADER_LEN,
    RecordBuckets, RecordCodec, RecordError,
};

const PATH: &[u8] = b"/term";
/// Chacha20-Poly1305 tag: ciphertext length is plaintext length plus this.
const TAG: usize = 16;
const MAX_FRAME: usize = 100_000;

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

fn declared() -> RecordBuckets {
    RecordBuckets::new(vec![48, 200, 1500, 9000]).expect("a valid declaration")
}

fn patterned(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8 | 1).collect()
}

/// Every record's plaintext length, asserted to be a declared bucket.
fn assert_bucketed(buckets: &RecordBuckets, records: &[Vec<u8>], what: &str) -> Vec<usize> {
    records
        .iter()
        .map(|r| {
            let plain = r.len() - TAG;
            assert!(
                buckets.sizes().contains(&plain),
                "{what}: a {plain}-byte plaintext is not one of {:?}",
                buckets.sizes()
            );
            plain
        })
        .collect()
}

fn admitted_pair(buckets: &RecordBuckets) -> (RecordCodec, RecordCodec, Vec<u8>) {
    let (phone, desktop) = sessions();
    let mut desktop = RecordCodec::new(desktop, MAX_FRAME, buckets.clone());
    let keystrokes = KeystrokePolicy::from_millis(20, 1024, 3072, 200, buckets).expect("policy");
    let admit = desktop
        .seal_admit(Duration::from_millis(777), &keystrokes)
        .expect("seal admit");
    let (phone, bounds) = RecordCodec::admitted(phone, &admit).expect("admitted");
    assert_eq!(
        bounds,
        LinkBounds {
            max_frame: MAX_FRAME,
            handshake_timeout: Duration::from_millis(777),
            buckets: buckets.clone(),
            keystrokes,
        }
    );
    (phone, desktop, admit)
}

#[test]
fn every_sealed_record_length_is_a_declared_bucket_and_nonzero_padding_is_refused() {
    let buckets = declared();
    let max_body = 9000 - RECORD_HEADER_LEN;
    let (mut phone, mut desktop, admit) = admitted_pair(&buckets);
    assert_bucketed(&buckets, &[admit], "ADMIT");

    // Each body lands in the SMALLEST bucket that holds it, so one bucket covers a range of
    // lengths and the record length tells an observer only the range.
    let fits = |body: usize| {
        *buckets
            .sizes()
            .iter()
            .find(|&&b| b >= body + RECORD_HEADER_LEN)
            .expect("a bucket")
    };
    for len in [
        0,
        1,
        48 - RECORD_HEADER_LEN,
        48 - RECORD_HEADER_LEN + 1,
        200 - RECORD_HEADER_LEN,
        1000,
        max_body - 1,
        max_body,
        max_body + 1,
        3 * max_body + 7,
        MAX_FRAME,
    ] {
        let frame = patterned(len);
        let records = phone.seal_frame(&frame).expect("seal");
        let sizes = assert_bucketed(&buckets, &records, &format!("a {len}-byte frame"));
        assert_eq!(records.len(), len.div_ceil(max_body).max(1), "{len}");
        let last_body = len - (records.len() - 1) * max_body;
        assert_eq!(*sizes.last().expect("one"), fits(last_body), "{len}");
        let mut got = None;
        for r in &records {
            got = desktop.open(r).expect("opens");
        }
        assert_eq!(got, Some(Inbound::Frame(frame)), "{len}");
    }
    let close = desktop.seal_close(4001, "bye").expect("seal close");
    assert_bucketed(&buckets, std::slice::from_ref(&close), "CLOSE");
    assert_eq!(
        phone.open(&close).expect("close opens"),
        Some(Inbound::Close {
            code: 4001,
            reason: "bye".to_owned()
        })
    );

    // A raw plaintext in a bucket-sized buffer, header then body, then padding.
    let padded = |kind: u8, body_len: u16, body: &[u8], size: usize, pad: u8| {
        let mut p = vec![kind];
        p.extend_from_slice(&body_len.to_be_bytes());
        p.extend_from_slice(body);
        p.resize(size, pad);
        p
    };
    type Expect = fn(&RecordError) -> bool;
    let refused: [(Vec<u8>, Expect); 5] = [
        (padded(KIND_FRAME_LAST, 1, b"x", 48, 0x01), |e| {
            matches!(e, RecordError::NonzeroPadding)
        }),
        (
            {
                let mut p = padded(KIND_FRAME_LAST, 1, b"x", 48, 0);
                p[47] = 0x80;
                p
            },
            |e| matches!(e, RecordError::NonzeroPadding),
        ),
        (padded(KIND_FRAME_LAST, 1, b"x", 49, 0), |e| {
            matches!(e, RecordError::NotABucket { len: 49 })
        }),
        (padded(KIND_FRAME_LAST, 46, b"x", 48, 0), |e| {
            matches!(
                e,
                RecordError::BodyOverrun {
                    body_len: 46,
                    room: 45
                }
            )
        }),
        (padded(KIND_FRAME_LAST, 0, b"", 2, 0), |e| {
            matches!(e, RecordError::NotABucket { len: 2 })
        }),
    ];
    for (plain, expected) in &refused {
        let (mut phone_s, desktop_s) = sessions();
        let mut desktop = RecordCodec::new(desktop_s, MAX_FRAME, buckets.clone());
        let record = phone_s.seal(plain).expect("raw seal");
        let err = desktop.open(&record).expect_err("refused");
        assert!(expected(&err), "{} bytes gave {err:?}", plain.len());
        let good = phone_s
            .seal(&padded(KIND_FRAME_LAST, 0, b"", 48, 0))
            .expect("raw seal");
        assert!(matches!(desktop.open(&good), Err(RecordError::Dead)));
    }

    // The phone holds no buckets before ADMIT, so ADMIT's own padding and length are checked
    // against the set it declares.
    let admit_body = |sizes: &[u16]| {
        let mut b = Vec::new();
        for n in [MAX_FRAME as u64, 777, 20, 1024, 3072] {
            b.extend_from_slice(&n.to_be_bytes());
        }
        b.extend_from_slice(&200u16.to_be_bytes());
        b.extend_from_slice(&(sizes.len() as u16).to_be_bytes());
        for s in sizes {
            b.extend_from_slice(&s.to_be_bytes());
        }
        b
    };
    let body = admit_body(&[48, 200]);
    let admits: [(Vec<u8>, Expect); 3] = [
        (
            padded(KIND_ADMIT, body.len() as u16, &body, 200, 0xff),
            |e| matches!(e, RecordError::NonzeroPadding),
        ),
        (padded(KIND_ADMIT, body.len() as u16, &body, 64, 0), |e| {
            matches!(e, RecordError::NotABucket { len: 64 })
        }),
        (
            {
                let b = admit_body(&[200, 48]);
                padded(KIND_ADMIT, b.len() as u16, &b, 200, 0)
            },
            |e| {
                matches!(
                    e,
                    RecordError::AdmitBuckets(BucketError::NotAscending {
                        previous: 200,
                        next: 48
                    })
                )
            },
        ),
    ];
    for (plain, expected) in &admits {
        let (phone_s, mut desktop_s) = sessions();
        let record = desktop_s.seal(plain).expect("raw seal");
        let err = RecordCodec::admitted(phone_s, &record).expect_err("refused");
        assert!(expected(&err), "{err:?}");
    }
    let (phone_s, mut desktop_s) = sessions();
    let record = desktop_s
        .seal(&padded(KIND_ADMIT, body.len() as u16, &body, 200, 0))
        .expect("raw seal");
    let (_, bounds) = RecordCodec::admitted(phone_s, &record).expect("a zero-padded ADMIT");
    assert_eq!(bounds.buckets.sizes(), &[48, 200]);
}

#[test]
fn a_bucket_declaration_the_wire_cannot_carry_is_refused() {
    type Expect = fn(&BucketError) -> bool;
    let bad: [(Vec<usize>, Expect); 5] = [
        (vec![], |e| matches!(e, BucketError::Empty)),
        (vec![RECORD_HEADER_LEN, 64], |e| {
            matches!(e, BucketError::TooSmall { bucket: 3 })
        }),
        (vec![64, 65520], |e| {
            matches!(e, BucketError::TooLarge { bucket: 65520 })
        }),
        (vec![64, 64], |e| {
            matches!(
                e,
                BucketError::NotAscending {
                    previous: 64,
                    next: 64
                }
            )
        }),
        // ADMIT with one bucket is header 3 + five u64 bounds 40 + paced record 2 + count 2 +
        // one bucket 2.
        (vec![48], |e| {
            matches!(
                e,
                BucketError::AdmitDoesNotFit {
                    largest: 48,
                    needed: 49
                }
            )
        }),
    ];
    for (sizes, expected) in bad {
        let err = RecordBuckets::new(sizes.clone()).expect_err("refused");
        assert!(expected(&err), "{sizes:?} gave {err:?}");
    }
    assert_eq!(RecordBuckets::new(vec![49]).expect("fits").sizes(), &[49]);
}
