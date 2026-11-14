//! Keystroke-timing protection on a virtual clock: the phone's records leave on a fixed tick
//! whatever the typing rhythm, and the desktop's echo waits for the same tick.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use hylla_remote_link::handshake::{Initiator, Responder, Session, StaticKeypair};
use hylla_remote_link::pacing::{
    EchoPacer, InputPacer, KeystrokePolicy, OsTail, Pace, PacingError, PolicyError, TailSource,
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
        for record in pacer.on_tick(now, &mut phone).expect("tick") {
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
        for record in input.on_tick(now, &mut phone).expect("tick") {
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

/// A reproducible draw over the declared range, so two runs share one tail sequence.
struct SeededTail(u64);

impl TailSource for SeededTail {
    fn tail(&mut self, policy: &KeystrokePolicy) -> Result<Duration, PacingError> {
        // xorshift64: any fixed sequence will do, as long as both runs draw the same one.
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        let span = policy.tail_max_ms() - policy.tail_min_ms() + 1;
        Ok(Duration::from_millis(policy.tail_min_ms() + self.0 % span))
    }
}

/// A frame the app sends on its own timer, the size of a board check.
fn timer_frame(n: u8) -> Vec<u8> {
    let mut frame = vec![0x51; 47];
    frame.push(n);
    frame
}

/// On the wire: one paced record, and the 48-byte timer frame sealed unpaced in the 64 bucket.
const PACED_LEN: usize = 256 + TAG;
const TIMER_LEN: usize = 64 + TAG;

/// One record the phone emitted, as the desktop saw it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Sent {
    at: u64,
    len: usize,
    /// The desktop codec's `peer_in_burst` after it.
    flagged: bool,
    /// The frame it completed; `None` for chaff.
    frame: Option<Vec<u8>>,
}

impl Sent {
    fn wire(&self) -> (u64, usize, bool) {
        (self.at, self.len, self.flagged)
    }
}

/// Steps a 1 ms virtual clock to `until_ms`: each send is handed to the pacer at its
/// millisecond, then whatever is due is sealed and opened by the desktop in send order.
fn drive(sends: &[(u64, Pace, Vec<u8>)], until_ms: u64, tail: Box<dyn TailSource>) -> Vec<Sent> {
    let (mut phone, mut desktop) = codecs();
    let mut pacer = InputPacer::new(policy(), tail);
    let base = Instant::now();
    let mut out = Vec::new();
    for t in 0..=until_ms {
        let now = base + Duration::from_millis(t);
        let mut records = Vec::new();
        for (_, pace, frame) in sends.iter().filter(|(at, ..)| *at == t) {
            assert!(pacer.paces(frame), "a test frame is small enough to pace");
            match pace {
                Pace::Typed => pacer.enqueue(frame.clone(), now),
                Pace::Quiet => {
                    let unpaced = pacer.quiet(frame.clone(), &mut phone).expect("quiet");
                    records.extend(unpaced);
                }
            }
        }
        records.extend(pacer.on_tick(now, &mut phone).expect("tick"));
        for record in records {
            let frame = match desktop.open(&record).expect("opens") {
                Some(Inbound::Frame(frame)) => Some(frame),
                _ => None,
            };
            out.push(Sent {
                at: t,
                len: record.len(),
                flagged: desktop.peer_in_burst(),
                frame,
            });
        }
    }
    out
}

/// One 48-byte frame a second for a minute, nothing typed.
fn a_frame_a_second_for_a_minute(pace: Pace) -> Vec<Sent> {
    let sends: Vec<_> = (0..60u8)
        .map(|s| (u64::from(s) * 1000, pace, timer_frame(s)))
        .collect();
    drive(&sends, 59_999, Box::new(SeededTail(0x9e37_79b9_7f4a_7c15)))
}

fn per_minute(sent: &[Sent]) -> (usize, usize) {
    (sent.len(), sent.iter().map(|s| s.len).sum())
}

/// Unmarked, every timer frame counts as typing and restarts the tail, so the beat never
/// stops: one paced record per tick for the whole minute.
#[test]
fn linkbeat_unmarked_timer_frames_keep_the_beat_running_all_minute() {
    let sent = a_frame_a_second_for_a_minute(Pace::Typed);
    let (records, bytes) = per_minute(&sent);
    println!("LINKBEAT records_per_min={records} bytes_per_min={bytes}");
    assert_eq!((records, bytes), (3_000, 816_000));
    assert!(sent.iter().all(|s| s.len == PACED_LEN && s.flagged));
}

/// Marked quiet, each timer frame is one small unflagged record at its own instant: no burst,
/// no chaff.
#[test]
fn linkquiet_quiet_timer_frames_send_one_record_each_and_no_chaff() {
    let sent = a_frame_a_second_for_a_minute(Pace::Quiet);
    let (records, bytes) = per_minute(&sent);
    println!("LINKQUIET records_per_min={records} bytes_per_min={bytes}");
    assert_eq!((records, bytes), (60, 60 * TIMER_LEN));
    let expected: Vec<Sent> = (0..60u8)
        .map(|s| Sent {
            at: u64::from(s) * 1000,
            len: TIMER_LEN,
            flagged: false,
            frame: Some(timer_frame(s)),
        })
        .collect();
    assert_eq!(sent, expected);
}

/// Quiet frames during a burst take ticks that would have carried chaff and never extend the
/// tail; after it they leave at once, unflagged.
#[test]
fn quiet_frames_during_a_burst_neither_extend_it_nor_add_records_and_leave_at_once_after_it() {
    let keys: Vec<(u64, Pace, Vec<u8>)> = [0u64, 37, 300]
        .iter()
        .zip(0u8..)
        .map(|(&at, n)| (at, Pace::Typed, keystroke(n)))
        .collect();
    let timers: Vec<(u64, Pace, Vec<u8>)> = (0..10u8)
        .map(|s| (500 + u64::from(s) * 1000, Pace::Quiet, timer_frame(s)))
        .collect();
    let mut both = keys.clone();
    both.extend(timers.iter().cloned());
    let typed_only = drive(&keys, 10_000, Box::new(SeededTail(7)));
    let with_timers = drive(&both, 10_000, Box::new(SeededTail(7)));

    let last = typed_only.last().expect("the burst");
    assert!(!last.flagged, "the burst never ended");
    let end = last.at;
    let (during, after): (Vec<&Sent>, Vec<&Sent>) = with_timers.iter().partition(|s| s.at <= end);

    // The burst is the same on the wire: same instants, sizes and flags, and so the same end.
    let during_wire: Vec<_> = during.iter().map(|s| s.wire()).collect();
    let typed_wire: Vec<_> = typed_only.iter().map(Sent::wire).collect();
    assert_eq!(during_wire, typed_wire);
    let rode = timers.iter().filter(|(at, ..)| *at <= end).count();
    assert!(
        rode > 0,
        "no timer frame fell inside the burst; the test proves nothing"
    );

    // After it, each timer frame is one small unflagged record at its own instant.
    let expected: Vec<Sent> = timers
        .iter()
        .filter(|(at, ..)| *at > end)
        .map(|(at, _, frame)| Sent {
            at: *at,
            len: TIMER_LEN,
            flagged: false,
            frame: Some(frame.clone()),
        })
        .collect();
    assert!(
        !expected.is_empty(),
        "the burst outlasted every timer frame"
    );
    assert_eq!(after.into_iter().cloned().collect::<Vec<_>>(), expected);

    // Every frame arrived once, in the order it was sent.
    let mut in_order = both.clone();
    in_order.sort_by_key(|(at, ..)| *at);
    let arrived: Vec<&Vec<u8>> = with_timers.iter().flat_map(|s| &s.frame).collect();
    let sent: Vec<&Vec<u8>> = in_order.iter().map(|(_, _, frame)| frame).collect();
    assert_eq!(arrived, sent);
}

/// Inside a burst a quiet frame is one paced record on the next free tick, in order with the
/// typed frames around it, and flagged like them.
#[test]
fn a_quiet_frame_inside_a_burst_rides_a_tick_in_order_in_one_paced_record() {
    let sends = [
        (0, Pace::Typed, keystroke(0)),
        (1, Pace::Quiet, timer_frame(0)),
        (2, Pace::Typed, keystroke(1)),
    ];
    let sent = drive(&sends, 100, Box::new(FixedTail(TAIL)));
    let first: Vec<_> = sent.iter().take(3).cloned().collect();
    let expected: Vec<Sent> = [(0, keystroke(0)), (20, timer_frame(0)), (40, keystroke(1))]
        .into_iter()
        .map(|(at, frame)| Sent {
            at,
            len: PACED_LEN,
            flagged: true,
            frame: Some(frame),
        })
        .collect();
    assert_eq!(first, expected);
    assert!(
        sent.iter()
            .all(|s| s.at % TICK_MS == 0 && s.len == PACED_LEN)
    );
}

/// A quiet frame queued behind typed ones waits its turn: nothing leaves off the tick, and
/// each tick carries one record.
#[test]
fn a_quiet_frame_never_flushes_queued_typed_frames_off_the_tick() {
    let sends = [
        (0, Pace::Typed, keystroke(0)),
        (0, Pace::Typed, keystroke(1)),
        (0, Pace::Typed, keystroke(2)),
        (1, Pace::Quiet, timer_frame(0)),
    ];
    let sent = drive(&sends, 200, Box::new(FixedTail(TAIL)));
    let ticks: Vec<u64> = sent.iter().map(|s| s.at).collect();
    let expected: Vec<u64> = (0..=10).map(|k| k * TICK_MS).collect();
    assert_eq!(
        ticks, expected,
        "a record left off the tick or two shared one"
    );
    let frames: Vec<Option<Vec<u8>>> = sent.iter().take(4).map(|s| s.frame.clone()).collect();
    assert_eq!(
        frames,
        [keystroke(0), keystroke(1), keystroke(2), timer_frame(0)].map(Some)
    );
    assert!(sent.iter().all(|s| s.len == PACED_LEN && s.flagged));
}

/// A quiet frame waiting when the tail runs out rides the burst's last tick, in the unflagged
/// record that ends it, so the wire matches a burst without it; one sent after that tick
/// leaves at once.
#[test]
fn a_quiet_frame_as_the_tail_runs_out_rides_the_last_tick_and_one_after_it_leaves_at_once() {
    let key = (0, Pace::Typed, keystroke(0));
    let tail = u64::try_from(TAIL.as_millis()).expect("small");
    let alone = drive(std::slice::from_ref(&key), 2_000, Box::new(FixedTail(TAIL)));
    let last = alone.last().expect("records");
    assert_eq!((last.at, last.flagged, &last.frame), (tail, false, &None));

    for queued_at in [tail - 10, tail] {
        let sends = [key.clone(), (queued_at, Pace::Quiet, timer_frame(0))];
        let sent = drive(&sends, 2_000, Box::new(FixedTail(TAIL)));
        let wire: Vec<_> = sent.iter().map(Sent::wire).collect();
        let alone_wire: Vec<_> = alone.iter().map(Sent::wire).collect();
        assert_eq!(wire, alone_wire, "queued at {queued_at} ms");
        assert_eq!(sent.last().expect("records").frame, Some(timer_frame(0)));
    }

    let sends = [key.clone(), (tail + 1, Pace::Quiet, timer_frame(0))];
    let sent = drive(&sends, 2_000, Box::new(FixedTail(TAIL)));
    let mut expected = alone.clone();
    expected.push(Sent {
        at: tail + 1,
        len: TIMER_LEN,
        flagged: false,
        frame: Some(timer_frame(0)),
    });
    assert_eq!(sent, expected);
}

/// The desktop holds its output to the tick only while the phone's records carry the burst
/// flag, so quiet frames alone must never put it there, at any timing.
#[test]
fn a_run_of_quiet_frames_never_puts_the_desktop_into_a_burst() {
    let wait = Duration::from_millis(7);
    let replay = |sent: &[Sent]| {
        let mut echo = EchoPacer::new(&policy());
        let base = Instant::now();
        sent.iter().any(|s| {
            let now = base + Duration::from_millis(s.at);
            echo.observe(s.flagged, now);
            echo.release_at(now + wait) != now + wait
        })
    };
    let quiet: Vec<(u64, Pace, Vec<u8>)> = [0u64, 7, 19, 1000, 1003, 2500]
        .iter()
        .zip(0u8..)
        .map(|(&at, n)| (at, Pace::Quiet, timer_frame(n)))
        .collect();
    let sent = drive(&quiet, 3_000, Box::new(FixedTail(TAIL)));
    assert_eq!(sent.len(), quiet.len());
    assert!(
        !replay(&sent),
        "a quiet frame made the desktop pace its output"
    );

    // Control: one keystroke among them does put it there.
    let mut typed = quiet.clone();
    typed.push((500, Pace::Typed, keystroke(0)));
    let sent = drive(&typed, 3_000, Box::new(FixedTail(TAIL)));
    assert!(replay(&sent), "the replay cannot see a burst at all");
}

/// One keystroke's burst on the fixed tail, nothing else sent: its records and its last instant.
fn one_key_alone() -> (Vec<Sent>, u64) {
    let key = [(0, Pace::Typed, keystroke(0))];
    let alone = drive(&key, 2_000, Box::new(FixedTail(TAIL)));
    let end = alone.last().expect("records").at;
    (alone, end)
}

fn small(at: u64, frame: Vec<u8>) -> Sent {
    Sent {
        at,
        len: TIMER_LEN,
        flagged: false,
        frame: Some(frame),
    }
}

/// Two quiet frames waiting as the tail runs out do not keep the burst: it ends on the same tick
/// as alone, its unflagged last record carries the first, and the second leaves right after it.
#[test]
fn two_quiet_frames_as_the_tail_runs_out_end_the_burst_on_time_and_both_arrive_in_order() {
    let (alone, end) = one_key_alone();
    let sends = [
        (0, Pace::Typed, keystroke(0)),
        (end - 10, Pace::Quiet, timer_frame(0)),
        (end - 10, Pace::Quiet, timer_frame(1)),
    ];
    let sent = drive(&sends, 2_000, Box::new(FixedTail(TAIL)));
    let mut expected = alone.clone();
    expected.last_mut().expect("records").frame = Some(timer_frame(0));
    expected.push(small(end, timer_frame(1)));
    assert_eq!(sent, expected);
}

/// A 48-byte quiet frame, numbered past what [`timer_frame`] holds.
fn numbered(n: u16) -> Vec<u8> {
    let mut frame = vec![0x51; 46];
    frame.extend(n.to_be_bytes());
    frame
}

/// Quiet frames every 5 ms, four to a tick, never keep the beat: the burst ends when the one
/// key's alone does, and every frame arrives once, in order.
#[test]
fn a_stream_of_quiet_frames_faster_than_the_tick_never_keeps_the_burst_going() {
    let (alone, end) = one_key_alone();
    let quiet: Vec<(u64, Pace, Vec<u8>)> = (0..2_000u16)
        .map(|n| (1 + 5 * u64::from(n), Pace::Quiet, numbered(n)))
        .collect();
    let mut sends = vec![(0, Pace::Typed, keystroke(0))];
    sends.extend(quiet.iter().cloned());
    let sent = drive(&sends, 10_000, Box::new(FixedTail(TAIL)));

    let wire = |s: &[Sent]| s.iter().map(Sent::wire).collect::<Vec<_>>();
    let (burst, after) = sent.split_at(alone.len());
    assert_eq!(
        wire(burst),
        wire(alone.as_slice()),
        "the quiet frames changed the burst"
    );
    // Quiet frames rode its ticks in order; each one left over is then one small unflagged
    // record, at the burst's end if it waited for it, else at its own instant.
    let rode = burst.iter().filter(|s| s.frame.is_some()).count() - 1;
    assert!(rode > 0, "no quiet frame rode the burst");
    let expected: Vec<Sent> = quiet[rode..]
        .iter()
        .map(|(at, _, frame)| small((*at).max(end), frame.clone()))
        .collect();
    assert!(
        expected.iter().take_while(|s| s.at == end).count() > 1,
        "too few frames waited for the end; the test proves nothing"
    );
    assert_eq!(after, expected.as_slice());

    let arrived: Vec<&Vec<u8>> = sent.iter().flat_map(|s| &s.frame).collect();
    let all: Vec<&Vec<u8>> = sends.iter().map(|(_, _, frame)| frame).collect();
    assert_eq!(arrived, all);
}

/// The tick that ends a burst leaves nothing queued, so the client's loop, "while queued, wait
/// for the deadline and tick", always has a deadline to wait for and ends.
#[test]
fn a_burst_that_ends_with_quiet_frames_waiting_leaves_nothing_queued_and_the_send_loop_ends() {
    let (mut phone, mut desktop) = codecs();
    let mut pacer = InputPacer::new(policy(), Box::new(FixedTail(TAIL)));
    let base = Instant::now();
    pacer.enqueue(keystroke(0), base);
    let mut records = pacer.on_tick(base, &mut phone).expect("tick");
    let late = base + TAIL - Duration::from_millis(10);
    while let Some(due) = pacer.deadline().filter(|&due| due < late) {
        records.extend(pacer.on_tick(due, &mut phone).expect("chaff"));
    }
    for frame in [timer_frame(0), Vec::new(), timer_frame(1)] {
        let at_once = pacer.quiet(frame, &mut phone).expect("quiet");
        assert!(at_once.is_empty(), "a quiet frame left off the tick");
    }
    let mut ticks = 0;
    while pacer.has_queued() {
        let due = pacer.deadline().expect("queued with no deadline");
        records.extend(pacer.on_tick(due, &mut phone).expect("tick"));
        ticks += 1;
        assert!(ticks <= 3, "the burst outlived its tail");
    }
    assert_eq!((pacer.deadline(), pacer.has_queued()), (None, false));

    let lens: Vec<usize> = records[records.len() - 3..].iter().map(Vec::len).collect();
    assert_eq!(lens, [PACED_LEN, TIMER_LEN, TIMER_LEN]);
    let arrived: Vec<Vec<u8>> = records
        .iter()
        .filter_map(|r| match desktop.open(r).expect("opens") {
            Some(Inbound::Frame(frame)) => Some(frame),
            _ => None,
        })
        .collect();
    let sent = [keystroke(0), timer_frame(0), Vec::new(), timer_frame(1)];
    assert_eq!(arrived, sent);
    assert!(!desktop.peer_in_burst(), "the burst never ended");
}

/// A key the instant after a burst ended with quiet frames left over starts a new burst at
/// once, behind them on the wire, and a quiet frame after it rides the new burst's next tick.
#[test]
fn a_key_right_after_a_burst_ended_with_leftovers_starts_a_new_burst_behind_them() {
    let (alone, end) = one_key_alone();
    let sends = [
        (0, Pace::Typed, keystroke(0)),
        (end - 10, Pace::Quiet, timer_frame(0)),
        (end - 10, Pace::Quiet, timer_frame(1)),
        (end + 1, Pace::Typed, keystroke(1)),
        (end + 2, Pace::Quiet, timer_frame(2)),
    ];
    let sent = drive(&sends, end + 21, Box::new(FixedTail(TAIL)));
    let paced = |at, flagged, frame| Sent {
        at,
        len: PACED_LEN,
        flagged,
        frame: Some(frame),
    };
    let expected = [
        paced(end, false, timer_frame(0)),
        small(end, timer_frame(1)),
        paced(end + 1, true, keystroke(1)),
        paced(end + 21, true, timer_frame(2)),
    ];
    assert_eq!(sent[alone.len() - 1..], expected);
}

/// An empty frame is one record, quiet or typed: small and unflagged outside a burst, paced and
/// flagged inside one.
#[test]
fn an_empty_frame_quiet_or_typed_takes_one_record() {
    let sends = [
        (0, Pace::Quiet, Vec::new()),
        (100, Pace::Typed, Vec::new()),
        (101, Pace::Quiet, Vec::new()),
    ];
    let sent = drive(&sends, 2_000, Box::new(FixedTail(TAIL)));
    let tail = u64::try_from(TAIL.as_millis()).expect("small");
    let paced = |at, flagged, frame| Sent {
        at,
        len: PACED_LEN,
        flagged,
        frame,
    };
    // The empty quiet frame fits the smallest bucket, as the timer frame does.
    let mut expected = vec![
        small(0, Vec::new()),
        paced(100, true, Some(Vec::new())),
        paced(120, true, Some(Vec::new())),
    ];
    expected.extend(
        (140..100 + tail)
            .step_by(usize::try_from(TICK_MS).expect("small"))
            .map(|at| paced(at, true, None)),
    );
    expected.push(paced(100 + tail, false, None));
    assert_eq!(sent, expected);
}
