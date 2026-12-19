//! One client that stops reading: the daemon's write to it blocks while
//! the session's sink lock is held, for up to the client write bound the app
//! runs with. Nothing else waits that long behind it: an attach to its session,
//! a list, an attach to another session, a dismissal of its session. With
//! nobody taking over, it is dropped after the bound.
//!
//! "Fast" here is under half the bound, [`FAST`], while an answer that waits
//! behind the stuck write waits most of the bound: a wide margin both ways, so
//! a loaded runner neither fails a fast answer nor passes a stalled one.

#![cfg(unix)]

use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use hylla_sessions::{Client, ClientError, Event, Open};
use hylla_test_support::daemon_fixture::Program;

use crate::common::{HANG, READ};

const BIN: &str = env!("CARGO_BIN_EXE_hylla-sessions");

/// The client write bound the app starts its daemon with:
/// `client_write_timeout_ms` in `crates/hylla-settings/seed/terminal_sessions.json`,
/// passed as `--client-write-timeout-ms` by `app/src-tauri/src/modules/pty/daemon.rs`,
/// read from that seed, so the tests run with the bound the product ships.
///
/// # Panics
/// If the seed cannot be read, has no such number, or the bound is under
/// twice [`FAST`]: then a fast answer and one that waited behind the stuck
/// write could not be told apart.
fn product_client_write_ms() -> u64 {
    let seed =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../hylla-settings/seed/terminal_sessions.json");
    let text =
        std::fs::read_to_string(&seed).unwrap_or_else(|e| panic!("read {}: {e}", seed.display()));
    let json: serde_json::Value =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", seed.display()));
    let ms = json["client_write_timeout_ms"]
        .as_u64()
        .unwrap_or_else(|| panic!("{} has no client_write_timeout_ms number", seed.display()));
    assert!(
        ms >= 2 * FAST_MS,
        "the client write bound {ms} ms is under twice FAST ({FAST_MS} ms)"
    );
    ms
}

/// Each answer a stuck client must not hold up comes in under this: half the
/// bound, while one that waits behind the stuck write waits most of it.
const FAST_MS: u64 = 2500;
const FAST: Duration = Duration::from_millis(FAST_MS);

/// Long enough for the flood to fill a stopped client's socket: macOS gives a
/// unix stream 8 KiB to send and 8 KiB to receive
/// (`net.local.stream.sendspace`, `recvspace`), Linux about 200 KiB each,
/// and the flood writes about 2 MB a second. The stall's own length is read
/// from the shell's timestamps, so this wait only has to be long enough.
const FILL: Duration = Duration::from_secs(1);

/// How long a list waits before the second attach to the other session
/// starts, so that attach runs while the list holds the registry.
const LIST_FIRST: Duration = Duration::from_millis(100);

/// Prints the time in microseconds and 4000 bytes of padding, every 2 ms:
/// about 2 MB a second, so the ring holds the whole test and a stall shows as
/// a gap in the times.
const FLOOD: &str = "use Time::HiRes qw(time sleep); $| = 1; my $pad = 'x' x 4000; \
                     while (1) { printf \"t%d\\n%s\\n\", time * 1000000, $pad; sleep 0.002 }";

struct Daemon {
    child: Child,
    socket: PathBuf,
    _program: Program,
}

impl Daemon {
    fn start(socket: &Path) -> Self {
        let hang = HANG.as_millis().to_string();
        let bound = product_client_write_ms().to_string();
        let program = Program::new(Path::new(BIN));
        let child = Command::new(program.path())
            .args(["serve", "--socket"])
            .arg(socket)
            .args([
                "--client-write-timeout-ms",
                &bound,
                "--open-timeout-ms",
                &hang,
                "--input-timeout-ms",
                &hang,
            ])
            .stdin(Stdio::null())
            .spawn()
            .expect("spawn hylla-sessions");
        let daemon = Self {
            child,
            socket: socket.to_owned(),
            _program: program,
        };
        let deadline = Instant::now() + HANG;
        while UnixStream::connect(socket).is_err() {
            assert!(
                Instant::now() < deadline,
                "daemon never listened on {socket:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
        daemon
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if self.child.try_wait().expect("try_wait").is_none() {
            self.child.kill().expect("kill daemon");
            self.child.wait().expect("reap daemon");
        }
    }
}

/// A session's leader, killed when this goes out of scope if it outlived its
/// daemon, so no flood runs on after the test.
struct Leader(libc::pid_t);

impl Leader {
    fn of(client: &Client) -> Self {
        Self(libc::pid_t::try_from(client.attached().pid).expect("a pid"))
    }
}

impl Drop for Leader {
    fn drop(&mut self) {
        // SAFETY: getsid and kill take a pid and no pointers. A pid reused
        // since leads no session of its own, so it is never signalled.
        unsafe {
            if libc::getsid(self.0) == self.0 {
                libc::kill(self.0, libc::SIGKILL);
            }
        }
    }
}

fn open(session: &str, argv: &[&str]) -> Open {
    Open {
        session: session.into(),
        argv: argv.iter().map(|&a| a.into()).collect(),
        cwd: None,
        env: vec![("PS1".into(), "$ ".into()), ("TERM".into(), "dumb".into())],
        cols: 80,
        rows: 24,
        // Holds the whole flood up to the stall and past it, so the replay
        // shows the stall's gap.
        ring_bytes: 32 * 1024 * 1024,
        space: None,
        name: None,
        name_max_chars: None,
        requested_space: None,
    }
}

/// Every timestamp line, in order; a partial line is dropped.
fn stamps(bytes: &[u8]) -> Vec<u64> {
    String::from_utf8_lossy(bytes)
        .split('\n')
        .filter_map(|line| line.trim_end_matches('\r').strip_prefix('t')?.parse().ok())
        .collect()
}

/// The longest time the shell printed nothing, from its own timestamps.
fn longest_gap(stamps: &[u64]) -> Duration {
    let micros = stamps
        .windows(2)
        .map(|w| w[1].saturating_sub(w[0]))
        .max()
        .unwrap_or(0);
    Duration::from_micros(micros)
}

/// Times an attach that ends with its reply; the client goes when it returns.
fn timed_open(socket: &Path, open: &Open) -> Duration {
    let start = Instant::now();
    let client = Client::open(socket, open, HANG);
    let took = start.elapsed();
    if let Err(e) = client {
        panic!(
            "{}: the attach failed within the hang guard: {e}",
            open.session
        );
    }
    took
}

/// Reads `client` until it ends, and gives the error it ended with.
fn its_end(client: &mut Client) -> ClientError {
    let deadline = Instant::now() + HANG;
    loop {
        assert!(Instant::now() < deadline, "the client never ended");
        match client.next_event() {
            Ok(_) | Err(ClientError::NoReply { .. }) => {}
            Err(e) => break e,
        }
    }
}

/// Reads `client`'s replay and then `live` chunks of its output.
fn replay_and_live(client: &mut Client, live: usize) -> Vec<u8> {
    let mut seen = client.replay().to_vec();
    let deadline = Instant::now() + HANG;
    let mut got = 0;
    while got < live {
        assert!(Instant::now() < deadline, "no live output");
        match client.next_event() {
            Ok(Event::Output(bytes)) => {
                seen.extend(bytes);
                got += 1;
            }
            Err(ClientError::NoReply { .. }) => {}
            other => panic!("live output: {other:?}"),
        }
    }
    seen
}

fn assert_fast(what: &str, took: Duration) {
    assert!(
        took < FAST,
        "{what} took {} ms, not under {} ms: it waited behind the stuck client",
        took.as_millis(),
        FAST.as_millis()
    );
}

mod real_program {
    use super::*;

    /// While client A is stuck and its write holds the sink, an attach to
    /// another session, a list, and an attach to another session during that
    /// list are each answered fast; then B's attach to A's session is answered
    /// fast too, cuts A off, and the shell runs on.
    #[test]
    fn a_client_that_stops_reading_holds_up_no_attach_and_no_list() {
        let dir = tempfile::Builder::new()
            .prefix("hs")
            .tempdir()
            .expect("tempdir");
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let socket = daemon.socket.as_path();
        let bound = Duration::from_millis(product_client_write_ms());
        let other = open("other", &["/bin/sh"]);
        let flooded = open("flood", &["/usr/bin/perl", "-e", FLOOD]);

        // Made first, so attaching to it later goes through no create.
        let other_first = Client::open(socket, &other, READ).expect("open the other session");
        let _other_leader = Leader::of(&other_first);
        drop(other_first);

        // A: attached, and never reads again.
        let mut stuck = Client::open(socket, &flooded, READ).expect("open the flood");
        let attached_at = Instant::now();
        let _flood_leader = Leader::of(&stuck);
        thread::sleep(FILL);

        // Nothing takes A's session over yet, so its write still blocks.
        let t_other = timed_open(socket, &other);
        let (t_list, t_other_during_list) = thread::scope(|scope| {
            let list = scope.spawn(|| {
                let start = Instant::now();
                hylla_sessions::list(socket, HANG).expect("list within the hang guard");
                start.elapsed()
            });
            let other_during_list = scope.spawn(|| {
                thread::sleep(LIST_FIRST);
                timed_open(socket, &other)
            });
            (
                list.join().expect("the list thread"),
                other_during_list.join().expect("the other attach thread"),
            )
        });
        let listed_by = attached_at.elapsed();

        let start = Instant::now();
        let mut b = Client::open(socket, &flooded, HANG)
            .unwrap_or_else(|e| panic!("B's attach failed within the hang guard: {e}"));
        let t_attach = start.elapsed();
        let shell_gap = longest_gap(&stamps(&replay_and_live(&mut b, 200)));
        let a_end = its_end(&mut stuck);

        eprintln!(
            "stuck_client: bound {} ms; \
         t_other {} ms (attach to another session); \
         t_list {} ms (list during the stall); \
         t_other_during_list {} ms (attach to another session behind that list); \
         listed {} ms after A attached; \
         t_attach {} ms (B's attach to the stalled session); \
         t_output {} ms (longest time the shell printed nothing); \
         A ended: {a_end}",
            bound.as_millis(),
            t_other.as_millis(),
            t_list.as_millis(),
            t_other_during_list.as_millis(),
            listed_by.as_millis(),
            t_attach.as_millis(),
            shell_gap.as_millis(),
        );
        // Those three ran inside the stall, or they prove nothing.
        assert!(
            listed_by < bound,
            "the list ended {} ms after A attached: A may have been dropped before it",
            listed_by.as_millis()
        );
        assert_fast("an attach to another session", t_other);
        assert_fast("a list", t_list);
        assert_fast(
            "an attach to another session during a list",
            t_other_during_list,
        );
        assert_fast("B's attach to the stuck client's session", t_attach);
        assert!(
            !matches!(a_end, ClientError::TakenOver),
            "A stopped reading, so nothing more could reach it: {a_end}"
        );
    }

    /// With nobody taking over, client A that stopped reading is dropped after
    /// the write bound, and the shell stalls about that long. B attaches after
    /// that, so its replay holds the stall.
    #[test]
    fn a_client_that_stops_reading_is_dropped_after_the_write_bound() {
        let dir = tempfile::Builder::new()
            .prefix("hs")
            .tempdir()
            .expect("tempdir");
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let socket = daemon.socket.as_path();
        let bound = Duration::from_millis(product_client_write_ms());
        let flooded = open("flood", &["/usr/bin/perl", "-e", FLOOD]);

        let mut stuck = Client::open(socket, &flooded, READ).expect("open the flood");
        let _flood_leader = Leader::of(&stuck);
        // Past the bound with room to spare, so A is dropped before B comes.
        thread::sleep(FILL + bound + FILL + FILL);

        let mut b = Client::open(socket, &flooded, HANG)
            .unwrap_or_else(|e| panic!("B's attach failed within the hang guard: {e}"));
        let shell_gap = longest_gap(&stamps(&replay_and_live(&mut b, 200)));
        let a_end = its_end(&mut stuck);
        eprintln!(
            "stuck_client: bound {} ms; t_output {} ms (longest time the shell printed nothing, \
         nobody taking over); A ended: {a_end}",
            bound.as_millis(),
            shell_gap.as_millis()
        );
        assert!(
            !matches!(a_end, ClientError::TakenOver),
            "A was dropped before B came, so it was never taken over: {a_end}"
        );
        // The stall lasts the bound less the moment the buffers took to fill;
        // half the bound is a wide margin under that and far over a normal pause.
        assert!(
            shell_gap >= FAST,
            "the shell stalled only {} ms: A was dropped before the write bound",
            shell_gap.as_millis()
        );
    }

    /// While client A is stuck and its write holds the sink, a dismissal of A's
    /// session, a list, and an attach to another session during that dismissal
    /// are each answered fast: the dismissal reads the session's exit without
    /// its sink, and the shell's exit it brings about is written to A with the
    /// registry let go.
    #[test]
    fn a_client_that_stops_reading_holds_up_no_dismissal_of_its_session() {
        let dir = tempfile::Builder::new()
            .prefix("hs")
            .tempdir()
            .expect("tempdir");
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let socket = daemon.socket.as_path();
        let bound = Duration::from_millis(product_client_write_ms());
        let other = open("other", &["/bin/sh"]);
        let flooded = open("flood", &["/usr/bin/perl", "-e", FLOOD]);

        let other_first = Client::open(socket, &other, READ).expect("open the other session");
        let _other_leader = Leader::of(&other_first);
        drop(other_first);

        let stuck = Client::open(socket, &flooded, READ).expect("open the flood");
        let attached_at = Instant::now();
        let _flood_leader = Leader::of(&stuck);
        thread::sleep(FILL);

        let (t_dismiss, t_list, t_other_during_dismiss) = thread::scope(|scope| {
            let dismissal = scope.spawn(|| {
                let start = Instant::now();
                hylla_sessions::dismiss(socket, "flood", Duration::from_millis(100), HANG)
                    .expect("dismiss within the hang guard");
                start.elapsed()
            });
            let list = scope.spawn(|| {
                thread::sleep(LIST_FIRST);
                let start = Instant::now();
                hylla_sessions::list(socket, HANG).expect("list within the hang guard");
                start.elapsed()
            });
            let other_during_dismiss = scope.spawn(|| {
                thread::sleep(LIST_FIRST);
                timed_open(socket, &other)
            });
            (
                dismissal.join().expect("the dismissal thread"),
                list.join().expect("the list thread"),
                other_during_dismiss
                    .join()
                    .expect("the other attach thread"),
            )
        });
        let answered_by = attached_at.elapsed();
        drop(stuck);

        eprintln!(
            "stuck_client: bound {} ms; \
         t_dismiss {} ms (dismissal of the stalled session); \
         t_list {} ms (list during that dismissal); \
         t_other_during_dismiss {} ms (attach to another session during it); \
         answered {} ms after A attached",
            bound.as_millis(),
            t_dismiss.as_millis(),
            t_list.as_millis(),
            t_other_during_dismiss.as_millis(),
            answered_by.as_millis(),
        );
        assert!(
            answered_by < bound,
            "the answers ended {} ms after A attached: A may have been dropped before them",
            answered_by.as_millis()
        );
        assert_fast("a dismissal of the stuck client's session", t_dismiss);
        assert_fast("a list during that dismissal", t_list);
        assert_fast(
            "an attach to another session during that dismissal",
            t_other_during_dismiss,
        );
    }
}
