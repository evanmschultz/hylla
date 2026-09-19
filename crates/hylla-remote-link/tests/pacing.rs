//! Keystroke-timing protection on a virtual clock: the phone's records leave on a fixed tick
//! whatever the typing rhythm, and the desktop's echo waits for the same tick.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use hylla_remote_link::handshake::{Initiator, Responder, Session, StaticKeypair};
use hylla_remote_link::pacing::{
    EchoPacer, InputPacer, KeystrokePolicy, OsTail, PacingError, PolicyError, TailSource,
};
use hylla_remote_link::record::{Inbound, RecordBuckets, RecordCodec};

const PATH: &[u8] = b"/rpc";
/// ChaCha20-Poly1305 tag: ciphertext length is plaintext length plus this.
const TAG: usize = 16;
const MAX_FRAME: usize = 100_000;
const TICK_MS: u64 = 20;
const TAIL: Duration = Duration::from_millis(1100);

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

fn buckets() -> RecordBuckets {
    RecordBuckets::new(vec![64, 256, 1024, 65519]).expect("buckets")
}

fn policy() -> KeystrokePolicy {
    KeystrokePolicy::from_millis(TICK_MS, 1024, 3072, 256, &buckets()).expect("policy")
}

fn codecs() -> (RecordCodec, RecordCodec) {
    let (phone, desktop) = sessions();
    (
        RecordCodec::new(phone, MAX_FRAME, buckets()),
        RecordCodec::new(desktop, MAX_FRAME, buckets()),
    )
}

/// A fixed tail, so a schedule is exactly predictable.
struct FixedTail(Duration);

impl TailSource for FixedTail {
    fn tail(&mut self, _: &KeystrokePolicy) -> Result<Duration, PacingError> {
        Ok(self.0)
    }
}

fn ms(base: Instant, at: Instant) -> u64 {
    u64::try_from(at.duration_since(base).as_millis()).expect("small")
}

/// A keystroke frame the size a `pty_write` call carries.
fn keystroke(n: u8) -> Vec<u8> {
    let mut frame = vec![0x42; 90];
    frame.push(n);
    frame
}

struct Wire {
    /// `(ms after base, ciphertext length)` of every record the phone emitted.
    schedule: Vec<(u64, usize)>,
    frames: Vec<Vec<u8>>,
    /// The desktop codec's `peer_in_burst` after each record.
    flags: Vec<bool>,
}

/// Steps a 1 ms virtual clock; a keystroke is queued at its millisecond, then the pacer is asked
/// for whatever is due.
fn type_on_the_phone(keys: &[u64], until_ms: u64) -> Wire {
    let (mut phone, mut desktop) = codecs();
    let mut pacer = InputPacer::new(policy(), Box::new(FixedTail(TAIL)));
    let base = Instant::now();
    let mut wire = Wire {
        schedule: Vec::new(),
        frames: Vec::new(),
        flags: Vec::new(),
    };
    for t in 0..=until_ms {
        let now = base + Duration::from_millis(t);
        for (n, _) in keys.iter().enumerate().filter(|(_, at)| **at == t) {
            let frame = keystroke(u8::try_from(n).expect("few keys"));
            assert!(pacer.paces(&frame), "a keystroke frame is paced");
            pacer.enqueue(frame, now);
        }
        while let Some(record) = pacer.on_tick(now, &mut phone).expect("tick") {
            wire.schedule.push((ms(base, now), record.len()));
            if let Some(Inbound::Frame(frame)) = desktop.open(&record).expect("opens") {
                wire.frames.push(frame);
            }
            wire.flags.push(desktop.peer_in_burst());
        }
    }
    wire
}

#[test]
fn while_typing_the_phone_emits_one_bucketed_record_per_tick_regardless_of_keystroke_timing() {
    let record_len = policy().record() + TAG;
    // Two rhythms an observer of unpaced traffic would tell apart at once.
    let steady = [0, 5, 10, 13];
    let bursty = [0, 1, 2, 19];
    let until = 2000;
    let a = type_on_the_phone(&steady, until);
    let b = type_on_the_phone(&bursty, until);

    // The wire is identical: same instants, same sizes.
    assert_eq!(a.schedule, b.schedule, "the typing rhythm reached the wire");

    // One record per tick, every one the declared size, from the first keystroke until the
    // tail ends: the last real record left at 60 ms, so chaff runs to 60 + TAIL.
    let last_real = 3 * TICK_MS;
    let end = last_real + u64::try_from(TAIL.as_millis()).expect("small");
    let expected: Vec<(u64, usize)> = (0..=end / TICK_MS)
        .map(|k| (k * TICK_MS, record_len))
        .collect();
    assert_eq!(a.schedule, expected);

    // Every keystroke arrived, in order, and nothing else did.
    let typed: Vec<Vec<u8>> = (0..4).map(keystroke).collect();
    assert_eq!(a.frames, typed);
    assert_eq!(b.frames, typed);

    // The desktop sees the burst on every record but the last, which ends it.
    let (last, during) = a.flags.split_last().expect("records");
    assert!(
        during.iter().all(|&f| f),
        "a record inside the burst was unflagged"
    );
    assert!(!last, "the final chaff record did not end the burst");

    // A keystroke after the burst ended starts a new one at once.
    let again = type_on_the_phone(&[0, end + 50], end + 60);
    assert_eq!(again.schedule.last(), Some(&(end + 50, record_len)));
    assert_eq!(again.frames.len(), 2);
}

#[test]
fn during_an_input_burst_desktop_output_records_leave_only_on_tick_boundaries() {
    let (mut phone, mut desktop) = codecs();
    let mut input = InputPacer::new(policy(), Box::new(FixedTail(TAIL)));
    let mut echo = EchoPacer::new(&policy());
    let base = Instant::now();
    // Irregular keystrokes, and a jittered network delay: TCP keeps order, so a record never
    // lands before the one sent ahead of it.
    let keys = [3u64, 11, 12, 47, 90];
    let jitter = [7u64, 13, 4, 18, 9, 2];
    let mut sent = 0usize;
    let mut last_arrival = base;
    let mut in_flight: VecDeque<(Instant, Vec<u8>)> = VecDeque::new();
    let mut anchor = None;
    // `(arrived, released)` for every echo, and for output after the burst ended.
    let mut echoes = Vec::new();
    let mut after_burst = Vec::new();
    let tail_ms = u64::try_from(TAIL.as_millis()).expect("small");
    for t in 0..=(200 + tail_ms) {
        let now = base + Duration::from_millis(t);
        if keys.contains(&t) {
            input.enqueue(keystroke(0), now);
        }
        while let Some(record) = input.on_tick(now, &mut phone).expect("tick") {
            let delay = Duration::from_millis(jitter[sent % jitter.len()]);
            sent += 1;
            last_arrival = last_arrival.max(now + delay);
            in_flight.push_back((last_arrival, record));
        }
        while in_flight.front().is_some_and(|(at, _)| *at <= now) {
            let (_, record) = in_flight.pop_front().expect("front");
            let opened = desktop.open(&record).expect("opens");
            echo.observe(desktop.peer_in_burst(), now);
            if desktop.peer_in_burst() && anchor.is_none() {
                anchor = Some(now);
            }
            if let Some(Inbound::Frame(_)) = opened {
                // The shell echoes the keystroke the instant it lands.
                let released = echo.release_at(now);
                echoes.push((now, released));
                let sealed = desktop.seal_frame(b"x").expect("echo seals");
                assert!(
                    sealed
                        .iter()
                        .all(|r| buckets().sizes().contains(&(r.len() - TAG))),
                    "an echo record is not a declared bucket"
                );
            }
        }
        if anchor.is_some() && !desktop.peer_in_burst() {
            after_burst.push((now, echo.release_at(now)));
        }
    }

    let anchor = anchor.expect("the burst reached the desktop");
    assert_eq!(echoes.len(), keys.len());
    let tick = Duration::from_millis(TICK_MS);
    for (arrived, released) in &echoes {
        let offset = released.duration_since(anchor);
        assert_eq!(
            offset.as_nanos() % tick.as_nanos(),
            0,
            "an echo arriving {} ms in left {} ms in, off the tick grid",
            ms(anchor, *arrived),
            ms(anchor, *released)
        );
        assert!(released >= arrived, "an echo left before it existed");
        assert!(
            released.duration_since(*arrived) < tick,
            "an echo waited a whole tick or more"
        );
    }
    // Control: the arrivals themselves are off the grid, so the grid is the pacer's doing.
    assert!(
        echoes
            .iter()
            .any(|(arrived, _)| arrived.duration_since(anchor).as_nanos() % tick.as_nanos() != 0),
        "the arrivals were already on the grid; the test proves nothing"
    );
    // Once the phone's unflagged chaff ends the burst, output leaves at once.
    assert!(!after_burst.is_empty(), "the burst never ended");
    assert!(after_burst.iter().all(|(now, released)| now == released));
}

#[test]
fn the_os_chaff_tail_is_drawn_within_the_declared_range_and_a_bad_policy_is_refused() {
    let policy = policy();
    let mut tail = OsTail::new().expect("os randomness");
    let draws: Vec<Duration> = (0..500)
        .map(|_| tail.tail(&policy).expect("draw"))
        .collect();
    let (min, max) = (Duration::from_millis(1024), Duration::from_millis(3072));
    assert!(draws.iter().all(|d| (min..=max).contains(d)), "{draws:?}");
    // Randomized, not a constant: 500 draws over 2049 values share few.
    let mut distinct = draws.clone();
    distinct.sort();
    distinct.dedup();
    assert!(distinct.len() > 300, "{} distinct tails", distinct.len());

    assert_eq!(
        KeystrokePolicy::from_millis(0, 1, 2, 256, &buckets()),
        Err(PolicyError::ZeroTick)
    );
    assert_eq!(
        KeystrokePolicy::from_millis(20, 3, 2, 256, &buckets()),
        Err(PolicyError::TailInverted {
            min_ms: 3,
            max_ms: 2
        })
    );
    assert_eq!(
        KeystrokePolicy::from_millis(20, 1, 2, 255, &buckets()),
        Err(PolicyError::NotABucket { record: 255 })
    );
}
