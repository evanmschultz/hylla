//! A committed corpus of hostile first messages and record plaintexts, plus deterministic
//! mutations of each (truncated, oversized, bit-flipped, wrong mode, replayed), replayed through
//! the responder's hello parser and both record parsers. The oracle is no panic anywhere; the
//! outcome tally is the positive control that the corpus reaches past each early refusal.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::panic::{AssertUnwindSafe, catch_unwind};

use hylla_remote_link::handshake::{
    CONFIRM_KIND, Initiator, KEY_LEN, LinkError, MAC1_LEN, MAX_NOISE_MESSAGE, MAX_RECORD_PLAINTEXT,
    Mode, PSK_LEN, Responder, Session, StaticKeypair, WIRE_VERSION, frame_hello,
};
use hylla_remote_link::record::{RecordBuckets, RecordCodec};

const HELLO_CORPUS: &str = include_str!("corpus/responder_hello.txt");
const RECORD_CORPUS: &str = include_str!("corpus/record_plaintext.txt");
const PATH: &[u8] = b"/ws";
const PSK: [u8; PSK_LEN] = [0x42; PSK_LEN];
const MAX_FRAME: usize = 1 << 20;
/// RFC 7748 §6.1 Bob: the desktop every committed hello is keyed to.
const DESKTOP_PRIVATE: &str = "5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb";
/// RFC 7748 §6.1 Alice: the phone that sent the committed genuine hellos.
const PHONE_PRIVATE: &str = "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a";

fn key(hex: &str) -> [u8; KEY_LEN] {
    parse_tokens(hex).try_into().expect("a 32-byte key in hex")
}

fn desktop() -> StaticKeypair {
    StaticKeypair::from_private(key(DESKTOP_PRIVATE)).expect("desktop key")
}

fn buckets() -> RecordBuckets {
    RecordBuckets::new(vec![64, 256, 1024, 4096, 16384, MAX_RECORD_PLAINTEXT]).expect("buckets")
}

/// `NN*count` is a run, `-` is nothing, anything else is hex bytes.
fn parse_tokens(tokens: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for token in tokens.split_whitespace() {
        if token == "-" {
            continue;
        }
        if let Some((byte, count)) = token.split_once('*') {
            let byte = u8::from_str_radix(byte, 16).expect("a run byte");
            out.resize(
                out.len() + count.parse::<usize>().expect("a run count"),
                byte,
            );
            continue;
        }
        assert!(token.len() % 2 == 0, "odd hex token {token:?}");
        for pair in token.as_bytes().chunks(2) {
            let pair = std::str::from_utf8(pair).expect("ascii");
            out.push(u8::from_str_radix(pair, 16).expect("hex"));
        }
    }
    out
}

fn corpus(text: &str) -> Vec<(String, Vec<u8>)> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let (label, tokens) = l.split_once(' ').unwrap_or((l, "-"));
            (label.to_owned(), parse_tokens(tokens))
        })
        .collect()
}

#[derive(Default)]
struct Tally {
    cases: usize,
    outcomes: BTreeMap<String, usize>,
    panics: Vec<String>,
}

impl Tally {
    /// Runs one case, counting its outcome by variant name; a panic is recorded, not raised, so
    /// one run names every panicking case.
    fn run<T, E: Debug>(&mut self, case: &str, f: impl FnOnce() -> Result<T, E>) -> Option<T> {
        self.cases += 1;
        match catch_unwind(AssertUnwindSafe(f)) {
            Ok(Ok(v)) => {
                *self.outcomes.entry("Ok".to_owned()).or_default() += 1;
                Some(v)
            }
            Ok(Err(e)) => {
                let debug = format!("{e:?}");
                let name: String = debug
                    .chars()
                    .take_while(char::is_ascii_alphanumeric)
                    .collect();
                *self.outcomes.entry(name).or_default() += 1;
                None
            }
            Err(_) => {
                self.panics.push(case.to_owned());
                None
            }
        }
    }

    fn assert_reached(&self, what: &str, expected: &[&str]) {
        assert!(
            self.panics.is_empty(),
            "{what}: {} of {} cases panicked: {:?}",
            self.panics.len(),
            self.cases,
            self.panics
        );
        for name in expected {
            assert!(
                self.outcomes.contains_key(*name),
                "{what}: no case reached {name}; outcomes {:?}",
                self.outcomes
            );
        }
    }
}

fn mode_of(byte: u8) -> Option<Mode> {
    match byte {
        0x01 => Some(Mode::Pair),
        0x02 => Some(Mode::Resume),
        _ => None,
    }
}

fn flips(bytes: &[u8], positions: impl Iterator<Item = usize>) -> Vec<(String, Vec<u8>)> {
    positions
        .flat_map(|at| {
            (0..8).map(move |bit| {
                let mut v = bytes.to_vec();
                v[at] ^= 1 << bit;
                (format!("flip {at}.{bit}"), v)
            })
        })
        .collect()
}

/// Every truncation, every single-bit flip, two extensions and an oversize of the whole
/// message; then, for a seed with a parseable header, the same over its Noise body re-framed
/// under a VALID mac1 so the mutation reaches snow instead of stopping at the mac, in both modes.
fn hello_variants(desktop_public: &[u8; KEY_LEN], seed: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut out = vec![("as committed".to_owned(), seed.to_vec())];
    out.extend((0..seed.len()).map(|n| (format!("truncated to {n}"), seed[..n].to_vec())));
    out.extend(flips(seed, 0..seed.len()));
    for (what, tail) in [("+00", vec![0u8]), ("+ff", vec![0xff])] {
        out.push((what.to_owned(), [seed, &tail].concat()));
    }
    let mut oversized = seed.to_vec();
    oversized.resize(MAX_NOISE_MESSAGE + 1, 0xa5);
    out.push(("oversized".to_owned(), oversized));

    let framed = seed.len() > 2 + MAC1_LEN && seed[0] == WIRE_VERSION;
    let Some(mode) = seed.get(1).copied().and_then(mode_of).filter(|_| framed) else {
        return out;
    };
    let noise = &seed[2..seed.len() - MAC1_LEN];
    let remac = |m: Mode, body: &[u8]| frame_hello(m, desktop_public, body).expect("frame");
    for m in [Mode::Pair, Mode::Resume] {
        let label = if m == mode { "same mode" } else { "wrong mode" };
        out.push((format!("re-mac {label}"), remac(m, noise)));
        let mut big = noise.to_vec();
        big.resize(MAX_NOISE_MESSAGE, 0);
        out.push((format!("re-mac {label} noise oversized"), remac(m, &big)));
    }
    out.extend((0..noise.len()).map(|n| {
        (
            format!("re-mac noise truncated to {n}"),
            remac(mode, &noise[..n]),
        )
    }));
    out.extend(
        flips(noise, 0..noise.len())
            .into_iter()
            .map(|(what, body)| (format!("re-mac noise {what}"), remac(mode, &body))),
    );
    out
}

fn sessions() -> (Session, Session) {
    let phone = StaticKeypair::generate().expect("phone key");
    let desktop = StaticKeypair::generate().expect("desktop key");
    let (initiator, hello) = Initiator::resume(&phone, desktop.public(), PATH).expect("hello");
    let responder = Responder::read_hello(&desktop, PATH, &hello, None).expect("read hello");
    let (awaiting, reply) = responder.respond().expect("respond");
    let (phone, confirm) = initiator.read_reply(&reply).expect("reply");
    (phone, awaiting.admit(&confirm).expect("admit"))
}

/// Few truncations and flips at both ends only: a record parser reads the header, the declared
/// length and the tail, and the largest entry is a whole Noise message.
fn record_variants(seed: &[u8]) -> Vec<(String, Vec<u8>)> {
    let len = seed.len();
    let mut out = vec![("as committed".to_owned(), seed.to_vec())];
    let mut cuts: Vec<usize> = [0, 1, 2, 3, 4, len / 2, len.saturating_sub(1)]
        .into_iter()
        .filter(|&n| n < len)
        .collect();
    cuts.dedup();
    out.extend(
        cuts.into_iter()
            .map(|n| (format!("truncated to {n}"), seed[..n].to_vec())),
    );
    let mut ends: Vec<usize> = (0..len.min(8)).chain(len.saturating_sub(4)..len).collect();
    ends.dedup();
    out.extend(flips(seed, ends.into_iter()));
    for (what, tail) in [("+00", 0u8), ("+01", 1)] {
        let mut v = seed.to_vec();
        v.push(tail);
        out.push((what.to_owned(), v));
    }
    out
}

#[test]
fn responder_hello_corpus_replays_without_panic() {
    let desktop = desktop();
    let seeds = corpus(HELLO_CORPUS);
    assert!(
        seeds.iter().any(|(l, _)| l.starts_with("genuine-")),
        "the corpus carries no genuine hello, so nothing can reach past mac1"
    );

    let mut hellos = Tally::default();
    for (label, seed) in &seeds {
        for (what, hello) in hello_variants(desktop.public(), seed) {
            for offer in [None, Some(&PSK)] {
                let case = format!("hello {label} {what} offer={}", offer.is_some());
                let desktop = &desktop;
                let Some(responder) = hellos.run(&case, || {
                    Responder::read_hello(desktop, PATH, &hello, offer)
                }) else {
                    continue;
                };
                // Past message 1 a replay costs the responder its reply; it must still refuse
                // a CONFIRM it cannot open.
                let confirm = hellos.run(&format!("{case} respond"), || responder.respond());
                if let Some((awaiting, _)) = confirm {
                    let refused = hellos.run(&format!("{case} forged confirm"), || {
                        awaiting.admit(&[CONFIRM_KIND])
                    });
                    assert!(refused.is_none(), "{case}: a forged CONFIRM admitted");
                }
            }
        }
    }
    hellos.assert_reached(
        "hellos",
        &[
            "Ok",
            "Truncated",
            "UnsupportedVersion",
            "UnknownMode",
            "Mac1Mismatch",
            "NoPairingOffer",
            "Handshake",
            "ConfirmRejected",
        ],
    );

    // A captured message 1 replayed live: accepted at message 1 by design, refused at CONFIRM,
    // because the replayer holds none of the original's keys.
    let phone = StaticKeypair::from_private(key(PHONE_PRIVATE)).expect("phone key");
    let (initiator, hello) = Initiator::resume(&phone, desktop.public(), PATH).expect("hello");
    let (awaiting, reply) = Responder::read_hello(&desktop, PATH, &hello, None)
        .expect("genuine")
        .respond()
        .expect("respond");
    let (_, confirm) = initiator.read_reply(&reply).expect("reply");
    let (replayed, _) = Responder::read_hello(&desktop, PATH, &hello, None)
        .expect("a replayed message 1 reads")
        .respond()
        .expect("respond");
    assert!(matches!(
        replayed.admit(&confirm),
        Err(LinkError::ConfirmRejected)
    ));
    awaiting
        .admit(&confirm)
        .expect("the genuine CONFIRM admits");

    let mut records = Tally::default();
    for (label, seed) in corpus(RECORD_CORPUS) {
        for (what, plain) in record_variants(&seed) {
            if plain.len() > MAX_RECORD_PLAINTEXT {
                continue;
            }
            let case = format!("record {label} {what}");
            let (mut phone_s, desktop_s) = sessions();
            let mut desktop = RecordCodec::new(desktop_s, MAX_FRAME, buckets());
            let record = phone_s.seal(&plain).expect("raw seal");
            records.run(&format!("{case} desktop"), || desktop.open(&record));
            let follow = phone_s.seal(&[0; 64]).expect("raw seal");
            records.run(&format!("{case} desktop follow"), || desktop.open(&follow));

            let (phone_s, mut desktop_s) = sessions();
            let record = desktop_s.seal(&plain).expect("raw seal");
            records.run(&format!("{case} phone admit"), || {
                RecordCodec::admitted(phone_s, &record)
            });
        }
    }

    // Ciphertext hostility: every truncation and bit flip of a genuine sealed record, replay,
    // and a message past Noise's limit.
    let (phone_s, desktop_s) = sessions();
    let mut phone = RecordCodec::new(phone_s, MAX_FRAME, buckets());
    let mut desktop = RecordCodec::new(desktop_s, MAX_FRAME, buckets());
    let genuine = phone.seal_frame(b"typed").expect("seal").remove(0);
    records.run("replay first", || desktop.open(&genuine));
    records.run("replay second", || desktop.open(&genuine));
    let mut hostile: Vec<(String, Vec<u8>)> = (0..genuine.len())
        .map(|n| (format!("cipher truncated to {n}"), genuine[..n].to_vec()))
        .collect();
    hostile.extend(flips(&genuine, 0..genuine.len()));
    hostile.push((
        "cipher oversized".to_owned(),
        vec![0x5a; MAX_NOISE_MESSAGE + 1],
    ));
    for (what, cipher) in hostile {
        let (phone_s, desktop_s) = sessions();
        let mut phone = RecordCodec::new(phone_s, MAX_FRAME, buckets());
        let mut desktop = RecordCodec::new(desktop_s, MAX_FRAME, buckets());
        let _ = phone.seal_frame(b"typed").expect("seal");
        records.run(&what, || desktop.open(&cipher));
        let (phone_s, _) = sessions();
        records.run(&format!("{what} as admit"), || {
            RecordCodec::admitted(phone_s, &cipher)
        });
    }
    records.assert_reached(
        "records",
        &[
            "Ok",
            "Open",
            "Dead",
            "NotABucket",
            "HeaderTruncated",
            "BodyOverrun",
            "NonzeroPadding",
            "UnknownKind",
            "UnexpectedConfirm",
            "UnexpectedAdmit",
            "CloseTruncated",
            "CloseReasonNotUtf8",
            "NotAdmitted",
            "AdmitLength",
            "AdmitBound",
            "AdmitBuckets",
            "AdmitKeystrokes",
            "PadBody",
        ],
    );
}

/// Prints the committed genuine hellos for `corpus/responder_hello.txt`: message 1 is sealed to
/// a fresh ephemeral key, so these cannot be derived at test time and are regenerated only on
/// purpose (`cargo nextest run --run-ignored only -E 'test(print_genuine_hellos)' --no-capture`).
#[test]
#[ignore = "regenerates corpus entries; run on purpose"]
fn print_genuine_hellos() {
    let desktop = desktop();
    let phone = StaticKeypair::from_private(key(PHONE_PRIVATE)).expect("phone key");
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    let (_, pair) =
        Initiator::pair(&phone, desktop.public(), &PSK, "corpus phone", PATH).expect("pair");
    let (_, resume) = Initiator::resume(&phone, desktop.public(), PATH).expect("resume");
    println!("genuine-pair {}", hex(&pair));
    println!("genuine-resume {}", hex(&resume));
}
