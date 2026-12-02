//! Measures what one client that stops reading costs: the daemon's write to
//! it blocks while the session's sink lock is held, for up to the client write
//! bound the app runs with. This module measures; it asserts no speed.

#![cfg(unix)]

use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use hylla_sessions::{Client, ClientError, Event, Open};

use crate::common::{HANG, READ};

const BIN: &str = env!("CARGO_BIN_EXE_hylla-sessions");

/// The client write bound the app starts its daemon with:
/// `client_write_timeout_ms` in `crates/hylla-settings/seed/terminal_sessions.json`,
/// passed as `--client-write-timeout-ms` by `app/src-tauri/src/modules/pty/daemon.rs`.
/// This crate cannot read that seed, so the number is written here.
const PRODUCT_CLIENT_WRITE_MS: u64 = 5000;

/// Long enough for the flood to fill a stopped client's socket: macOS gives a
/// unix stream 8 KiB to send and 8 KiB to receive
/// (`net.local.stream.sendspace`, `recvspace`), Linux about 200 KiB each,
/// and the flood writes megabytes a second. The stall's own length is read
/// from the shell's timestamps, so this wait only has to be long enough.
const FILL: Duration = Duration::from_secs(1);

/// How long a list waits before the second attach to the other session
/// starts, so that attach runs while the list holds the registry.
const LIST_FIRST: Duration = Duration::from_millis(100);

/// Prints the time in microseconds, line after line, as fast as it can.
const FLOOD: &str =
    "use Time::HiRes qw(time); $| = 1; while (1) { printf \"t%d\\n\", time * 1000000 }";

struct Daemon {
    child: Child,
    socket: PathBuf,
}

impl Daemon {
    fn start(socket: &Path) -> Self {
        let hang = HANG.as_millis().to_string();
        let child = Command::new(BIN)
            .args(["serve", "--socket"])
            .arg(socket)
            .args([
                "--client-write-timeout-ms",
                &PRODUCT_CLIENT_WRITE_MS.to_string(),
                "--open-timeout-ms",
                &hang,
                "--input-timeout-ms",
                &hang,
            ])
            .stdin(Stdio::null())
            .spawn()
            .expect("spawn hylla-sessions");
        let deadline = Instant::now() + HANG;
        while UnixStream::connect(socket).is_err() {
            assert!(
                Instant::now() < deadline,
                "daemon never listened on {socket:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
        Self {
            child,
            socket: socket.to_owned(),
        }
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
        ring_bytes: 8 * 1024 * 1024,
        space: None,
        name: None,
        name_max_chars: None,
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

#[test]
fn a_client_that_stops_reading_stalls_its_session_for_the_write_bound() {
    let dir = tempfile::Builder::new()
        .prefix("hs")
        .tempdir()
        .expect("tempdir");
    let daemon = Daemon::start(&dir.path().join("s.sock"));
    let socket = daemon.socket.as_path();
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

    let t_other = timed_open(socket, &other);
    let measured = thread::scope(|scope| {
        let list = scope.spawn(|| {
            let start = Instant::now();
            hylla_sessions::list(socket, HANG).expect("list within the hang guard");
            start.elapsed()
        });
        let other_during_list = scope.spawn(|| {
            thread::sleep(LIST_FIRST);
            timed_open(socket, &other)
        });
        let reader = scope.spawn(|| {
            let start = Instant::now();
            let mut b = Client::open(socket, &flooded, HANG)
                .unwrap_or_else(|e| panic!("B's attach failed within the hang guard: {e}"));
            let t_attach = start.elapsed();
            let since_a = attached_at.elapsed();
            let mut seen = b.replay().to_vec();
            let deadline = Instant::now() + HANG;
            let mut live = 0;
            while live < 200 {
                assert!(Instant::now() < deadline, "B got no live output");
                match b.next_event() {
                    Ok(Event::Output(bytes)) => {
                        seen.extend(bytes);
                        live += 1;
                    }
                    Err(ClientError::NoReply { .. }) => {}
                    got => panic!("B: {got:?}"),
                }
            }
            (t_attach, since_a, seen)
        });
        (
            list.join().expect("the list thread"),
            other_during_list.join().expect("the other attach thread"),
            reader.join().expect("B's thread"),
        )
    });
    let (t_list, t_other_during_list, (t_attach, since_a, seen)) = measured;
    let shell_gap = longest_gap(&stamps(&seen));

    // What became of A: it is dropped, or told it was taken over.
    let deadline = Instant::now() + HANG;
    let a_end = loop {
        assert!(
            Instant::now() < deadline,
            "A was neither dropped nor taken over"
        );
        match stuck.next_event() {
            Ok(_) | Err(ClientError::NoReply { .. }) => {}
            Err(e) => break e,
        }
    };

    eprintln!(
        "stuck_client: bound {PRODUCT_CLIENT_WRITE_MS} ms; \
         t_attach {} ms (B's attach to the stalled session; {} ms after A attached); \
         t_output {} ms (longest time the shell printed nothing); \
         t_other {} ms (attach to another session); \
         t_list {} ms (list during the stall); \
         t_other_during_list {} ms (attach to another session behind that list); \
         A ended: {a_end}",
        t_attach.as_millis(),
        since_a.as_millis(),
        shell_gap.as_millis(),
        t_other.as_millis(),
        t_list.as_millis(),
        t_other_during_list.as_millis(),
    );
}
