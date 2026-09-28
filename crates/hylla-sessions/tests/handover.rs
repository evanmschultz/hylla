//! A newer daemon taking every session over from an older one: the real
//! binary, real shells on real PTYs. Nothing a shell printed may be lost or
//! repeated, no shell may die, an attached client follows on its own, and a
//! handover that fails anywhere leaves the old daemon serving everything.
//! macOS only: it is the one system that tells a non-parent a shell's exit
//! status, which a handover needs.

#![cfg(target_os = "macos")]

use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use hylla_sessions::client::{Reader, Writer};
use hylla_sessions::{Client, ClientError, Event, Handover, Listed, Open, dismiss, identify, list};

const BIN: &str = env!("CARGO_BIN_EXE_hylla-sessions");
const TIMEOUT: Duration = Duration::from_secs(5);
const FAULT_ENV: &str = "HYLLA_SESSIONS_TEST_IMPORT_FAULT";

struct Daemon {
    child: Child,
}

impl Daemon {
    fn start(socket: &Path, fault: Option<&str>) -> Self {
        let mut cmd = Command::new(BIN);
        cmd.args(["serve", "--socket"])
            .arg(socket)
            .args([
                "--client-write-timeout-ms",
                "2000",
                "--open-timeout-ms",
                "2000",
                "--input-timeout-ms",
                "2000",
            ])
            .stdin(Stdio::null());
        if let Some(fault) = fault {
            cmd.env(FAULT_ENV, fault);
        }
        let child = cmd.spawn().expect("spawn hylla-sessions");
        let deadline = Instant::now() + Duration::from_secs(10);
        while UnixStream::connect(socket).is_err() {
            assert!(Instant::now() < deadline, "never listened on {socket:?}");
            thread::sleep(Duration::from_millis(10));
        }
        Self { child }
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    /// The exit status once the process has gone, within `limit`.
    fn gone_within(&mut self, limit: Duration) -> Option<std::process::ExitStatus> {
        let deadline = Instant::now() + limit;
        loop {
            if let Some(status) = self.child.try_wait().expect("try_wait") {
                return Some(status);
            }
            if Instant::now() >= deadline {
                return None;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        // Already gone is fine; a kill that fails otherwise leaves nothing to do.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A daemon a handover started: no child of this test, so ended by pid.
struct Adopted(u32);

impl Drop for Adopted {
    fn drop(&mut self) {
        // SAFETY: kill(2) on the pid a handover reported as its new daemon.
        unsafe { libc::kill(self.0 as libc::pid_t, libc::SIGKILL) };
    }
}

fn socket_dir() -> tempfile::TempDir {
    // Short: a unix socket path is capped near 104 bytes on macOS.
    tempfile::Builder::new()
        .prefix("hh")
        .tempdir()
        .expect("tempdir")
}

fn shell(session: &str) -> Open {
    Open {
        session: session.into(),
        argv: vec!["/bin/sh".into()],
        cwd: None,
        env: vec![("PS1".into(), "$ ".into()), ("TERM".into(), "dumb".into())],
        cols: 80,
        rows: 24,
        ring_bytes: 256 * 1024,
    }
}

fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only asks whether the pid exists.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

fn hand_over(socket: &Path, timeout_ms: u64) -> Result<u32, ClientError> {
    let request = Handover {
        exe: BIN.into(),
        timeout_ms,
        client_write_timeout_ms: None,
        open_timeout_ms: None,
        input_timeout_ms: None,
    };
    hylla_sessions::handover(
        socket,
        &request,
        Duration::from_millis(timeout_ms) * 2 + TIMEOUT,
    )
}

/// Everything a split client has been handed, as it arrives, on a thread of
/// its own: a move happens inside its reads.
struct Watching {
    seen: Arc<Mutex<Vec<u8>>>,
    ended: Arc<Mutex<Option<Result<Event, String>>>>,
    writer: Writer,
}

impl Watching {
    fn start(client: Client) -> Self {
        let parts = client.into_parts().expect("split");
        let seen = Arc::new(Mutex::new(parts.replay));
        let ended = Arc::new(Mutex::new(None));
        let (into, end) = (seen.clone(), ended.clone());
        let mut reader: Reader = parts.reader;
        thread::spawn(move || {
            loop {
                match reader.next_event() {
                    Ok(Event::Output(bytes)) => into.lock().unwrap().extend(bytes),
                    Ok(exit @ Event::Exit(_)) => {
                        *end.lock().unwrap() = Some(Ok(exit));
                        return;
                    }
                    Err(e) => {
                        *end.lock().unwrap() = Some(Err(e.to_string()));
                        return;
                    }
                }
            }
        });
        Self {
            seen,
            ended,
            writer: parts.writer,
        }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.seen.lock().unwrap()).into_owned()
    }

    fn wait_for(&self, what: &str, ready: impl Fn(&str) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let text = self.text();
            if ready(&text) {
                return;
            }
            if let Some(end) = &*self.ended.lock().unwrap() {
                panic!("ended ({end:?}) before {what}; saw {:?}", tail(&text));
            }
            assert!(
                Instant::now() < deadline,
                "never {what}; saw {:?}",
                tail(&text)
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn ended(&self) -> Option<Result<Event, String>> {
        self.ended.lock().unwrap().clone()
    }
}

fn tail(text: &str) -> &str {
    let start = text.len().saturating_sub(400);
    let mut at = start;
    while !text.is_char_boundary(at) {
        at += 1;
    }
    &text[at..]
}

/// Every `tick-N` line the shell printed, in order.
fn ticks(text: &str) -> Vec<u64> {
    text.split(['\r', '\n'])
        .filter_map(|l| l.strip_prefix("tick-")?.parse().ok())
        .collect()
}

/// Ticks from 1 with no number missing or repeated.
fn assert_unbroken(text: &str) -> u64 {
    let got = ticks(text);
    assert!(!got.is_empty(), "no ticks at all");
    for (i, n) in got.iter().enumerate() {
        assert_eq!(
            *n,
            i as u64 + 1,
            "tick {} is {n}: a gap or a repeat around {:?}",
            i + 1,
            &got[i.saturating_sub(3)..(i + 3).min(got.len())]
        );
    }
    *got.last().unwrap()
}

fn last_tick(text: &str) -> u64 {
    ticks(text).last().copied().unwrap_or(0)
}

/// A counter printing a numbered line every 5 ms, for as long as the test.
fn counter(socket: &Path, name: &str) -> Watching {
    let mut client = Client::open(socket, &shell(name), TIMEOUT).expect("open the counter");
    client
        .send(b"i=0; while [ $i -lt 1000000 ]; do i=$((i+1)); echo tick-$i; sleep 0.005; done\n")
        .expect("start the counter");
    let watching = Watching::start(client);
    watching.wait_for("the first ticks", |t| last_tick(t) >= 20);
    watching
}

fn ptmx_count(pid: u32) -> usize {
    let out = Command::new("/usr/sbin/lsof")
        .args(["-n", "-P", "-p", &pid.to_string()])
        .output()
        .expect("lsof");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.contains("/dev/ptmx"))
        .count()
}

fn listed_until(socket: &Path, what: &str, ready: impl Fn(&[Listed]) -> bool) -> Vec<Listed> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let now = list(socket, TIMEOUT).expect("list");
        if ready(&now) {
            return now;
        }
        assert!(Instant::now() < deadline, "never {what}: {now:?}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn replay_of(socket: &Path, name: &str) -> Vec<u8> {
    Client::attach(socket, name, TIMEOUT)
        .expect("attach")
        .replay()
        .to_vec()
}

/// Output until `needle`; the typed command is echoed too, so needles are
/// what only the shell's arithmetic prints.
fn read_until(client: &mut Client, needle: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seen = Vec::new();
    while !String::from_utf8_lossy(&seen).contains(needle) {
        assert!(Instant::now() < deadline, "no {needle:?}");
        match client.next_event() {
            Ok(Event::Output(bytes)) => seen.extend(bytes),
            Err(ClientError::NoReply { .. }) => {}
            other => panic!("waiting for {needle:?}: {other:?}"),
        }
    }
}

/// The exit a watched client was told, within ten seconds.
fn exited(watching: &Watching) -> hylla_sessions::Exited {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match watching.ended() {
            Some(Ok(Event::Exit(exit))) => return exit,
            Some(other) => panic!("ended without an exit: {other:?}"),
            None => {}
        }
        assert!(
            Instant::now() < deadline,
            "no exit; saw {:?}",
            tail(&watching.text())
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn exit_code(watching: &Watching) -> Option<i32> {
    exited(watching).code
}

fn exit_of(client: &mut Client) -> hylla_sessions::Exited {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline, "no exit");
        match client.next_event() {
            Ok(Event::Output(_)) | Err(ClientError::NoReply { .. }) => {}
            Ok(Event::Exit(exit)) => return exit,
            Err(e) => panic!("waiting for the exit: {e}"),
        }
    }
}

/// The children of `pid` whose command line holds `import`: a new daemon
/// that outlived its handover.
fn imports_of(pid: u32) -> Vec<u32> {
    let out = Command::new("/usr/bin/pgrep")
        .args(["-P", &pid.to_string(), "-f", "import"])
        .output()
        .expect("pgrep");
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .filter_map(|p| p.parse().ok())
        .collect()
}

#[test]
fn a_counter_runs_through_a_handover_with_no_gap_and_the_new_daemon_serves_everything() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let mut old = Daemon::start(&socket, None);
    let count = counter(&socket, "count");

    let mut still = Client::open(&socket, &shell("still"), TIMEOUT).expect("open still");
    still
        .send(b"echo st$((1+1))ill; tput cup 5 10 2>/dev/null; echo here\n")
        .expect("send");
    read_until(&mut still, "st2ill");
    drop(still);
    thread::sleep(Duration::from_millis(200));
    let still_before = replay_of(&socket, "still");

    let mut ended = Client::open(&socket, &shell("ended"), TIMEOUT).expect("open ended");
    ended.send(b"echo by$((2+3))e; exit 3\n").expect("send");
    assert_eq!(exit_of(&mut ended).code, Some(3));
    drop(ended);

    let before = list(&socket, TIMEOUT).expect("list");
    let old_ptmx = ptmx_count(old.pid());
    assert!(old_ptmx >= before.len(), "lsof saw {old_ptmx} masters");
    let identity = identify(&socket, TIMEOUT).expect("identify");
    assert_eq!(identity.pid, old.pid());
    assert!(identity.can_hand_over, "{identity:?}");
    let ticks_before = last_tick(&count.text());

    let new_pid = hand_over(&socket, 10_000).expect("the handover");
    let _new = Adopted(new_pid);
    assert_ne!(new_pid, old.pid());
    let status = old
        .gone_within(Duration::from_secs(5))
        .expect("the old daemon exits");
    assert!(status.success(), "{status}");
    assert!(alive(new_pid));
    assert_eq!(identify(&socket, TIMEOUT).expect("identify").pid, new_pid);

    // The attached client followed by itself, and the counter never stopped.
    count.wait_for("ticks after the handover", |t| {
        last_tick(t) > ticks_before + 150
    });
    let last = assert_unbroken(&count.text());
    assert!(count.ended().is_none(), "{:?}", count.ended());

    let after = list(&socket, TIMEOUT).expect("list");
    assert_eq!(after, before, "the same sessions, shells and ended states");
    for listed in &after {
        if listed.exited.is_none() {
            assert!(alive(listed.pid), "{} died", listed.session);
        }
    }
    assert_eq!(
        after
            .iter()
            .find(|l| l.session == "ended")
            .and_then(|l| l.exited)
            .and_then(|e| e.code),
        Some(3)
    );
    assert_eq!(
        replay_of(&socket, "still"),
        still_before,
        "the ring moved byte for byte"
    );
    assert_eq!(
        ptmx_count(new_pid),
        old_ptmx,
        "every master arrived, and no other"
    );

    // Input still reaches the counter's shell through the moved client.
    let mut writer = count.writer;
    writer.send(b"\x03").expect("interrupt the counter");
    writer
        .send(b"echo do$((4+5))ne\n")
        .expect("type after the move");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !count.seen.lock().unwrap().windows(4).any(|w| w == b"do9n") {
        assert!(
            Instant::now() < deadline,
            "typing after the move reached nothing"
        );
        thread::sleep(Duration::from_millis(10));
    }
    assert!(last >= ticks_before + 150);
    for listed in after {
        dismiss(&socket, &listed.session, TIMEOUT).expect("dismiss");
    }
}

#[test]
fn exit_codes_and_hang_ups_stay_right_across_a_chain_of_handovers() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let mut first = Daemon::start(&socket, None);
    let open = |name: &str| {
        let client = Client::open(&socket, &shell(name), TIMEOUT).expect("open");
        let pid = client.attached().pid;
        (Watching::start(client), pid)
    };
    let (mut seven, seven_pid) = open("seven");
    seven.writer.send(b"echo re$((2+2))dy\n").expect("send");
    seven.wait_for("the prompt", |t| t.contains("re4dy"));
    let (mut closing, closing_pid) = open("closing");
    let (mut between, _) = open("between");

    let second = hand_over(&socket, 10_000).expect("first handover");
    let _second = Adopted(second);
    first
        .gone_within(Duration::from_secs(5))
        .expect("the first daemon exits");
    // Ends while the second daemon holds it, which is not its parent.
    between.writer.send(b"exit 5\n").expect("send");
    assert_eq!(exit_code(&between), Some(5), "an exit in the second daemon");

    let third = hand_over(&socket, 10_000).expect("second handover");
    let _third = Adopted(third);
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(second) {
        assert!(Instant::now() < deadline, "the second daemon never exited");
        thread::sleep(Duration::from_millis(10));
    }
    let listed = list(&socket, TIMEOUT).expect("list");
    assert_eq!(
        listed
            .iter()
            .find(|l| l.session == "between")
            .and_then(|l| l.exited)
            .and_then(|e| e.code),
        Some(5),
        "an ended session and its code crossed the second handover: {listed:?}"
    );

    seven
        .writer
        .send(b"exit 7\n")
        .expect("send after two moves");
    assert_eq!(
        exit_code(&seven),
        Some(7),
        "the exit code after two handovers"
    );
    assert!(!alive(seven_pid));

    closing.writer.close().expect("close after two moves");
    let exit = exited(&closing);
    assert_eq!(exit.signal, Some(libc::SIGHUP), "{exit:?}");
    assert!(
        !alive(closing_pid),
        "a close after the handovers left pid {closing_pid} running"
    );
    listed_until(&socket, "the closed session gone", |l| {
        !l.iter().any(|s| s.session == "closing")
    });
}

/// A shell printing as fast as it can into a ring far smaller than what it
/// prints while its client reconnects: the moved client still gets every
/// byte, because nothing is read past its offset until it is back.
#[test]
fn a_flood_into_a_tiny_ring_crosses_a_handover_with_every_byte() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    // The new daemon serves its first connection late, so the flood keeps
    // coming while the moved client waits.
    let _old = Daemon::start(&socket, Some("slow-accept"));
    let mut open = shell("flood");
    open.ring_bytes = 1024;
    let mut client = Client::open(&socket, &open, TIMEOUT).expect("open");
    client
        .send(b"i=0; while [ $i -lt 400000 ]; do i=$((i+1)); echo tick-$i; done\n")
        .expect("start the flood");
    let flood = Watching::start(client);
    flood.wait_for("the flood", |t| last_tick(t) >= 2000);
    let at = last_tick(&flood.text());
    let new_pid = hand_over(&socket, 10_000).expect("the handover");
    let _new = Adopted(new_pid);
    flood.wait_for("the flood after the handover", |t| {
        last_tick(t) > at + 20_000
    });
    assert!(flood.ended().is_none(), "{:?}", flood.ended());
    assert_unbroken(&flood.text());
}

/// A shell that ends after the old daemon counted it but before the new one
/// could watch it: its status must travel with it, or its exit code is lost.
#[test]
fn a_shell_that_ends_mid_handover_keeps_its_exit_code() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    // The old daemon records the exit it knows only after the new one is
    // told what to watch, the window its status must cross.
    let _old = Daemon::start(&socket, Some("slow-watch,slow-record"));
    let mut late = Client::open(&socket, &shell("late"), TIMEOUT).expect("open");
    late.send(b"sleep 0.3; echo la$((3+3))te; exit 6\n")
        .expect("send");
    let pid = late.attached().pid;
    drop(late);
    let new_pid = hand_over(&socket, 10_000).expect("the handover");
    let _new = Adopted(new_pid);
    assert!(
        !alive(pid),
        "the shell was meant to end during the handover"
    );
    let listed = listed_until(&socket, "the late shell ended", |l| {
        l.iter().any(|s| s.session == "late" && s.exited.is_some())
    });
    assert_eq!(
        listed[0].exited.and_then(|e| e.code),
        Some(6),
        "the code of a shell that ended mid-handover: {listed:?}"
    );
    assert!(String::from_utf8_lossy(&replay_of(&socket, "late")).contains("la6te"));
}

/// Every way the new daemon can fail, before or after the commit: the old
/// daemon keeps every session, the counter never skips, and no second daemon
/// is left running.
#[test]
fn every_failed_handover_leaves_the_old_daemon_serving_with_nothing_lost() {
    for fault in [
        "exit-at-start",
        "unknown-version",
        "hang-after-ready",
        "cut-fds",
        "exit-after-restored",
        "exit-after-commit",
    ] {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut old = Daemon::start(&socket, Some(fault));
        let count = counter(&socket, "count");
        let before = list(&socket, TIMEOUT).expect("list");
        let ticks_before = last_tick(&count.text());

        let timeout_ms = if fault == "hang-after-ready" {
            1500
        } else {
            10_000
        };
        let asking = {
            let socket = socket.clone();
            thread::spawn(move || hand_over(&socket, timeout_ms))
        };
        // A connection made while the handover runs waits in the queue and
        // is served once it is over.
        let queued = {
            let socket = socket.clone();
            thread::spawn(move || list(&socket, Duration::from_secs(20)))
        };
        let got = asking.join().expect("the asking thread");
        match got {
            Err(ClientError::HandoverFailed(why)) => {
                assert!(!why.is_empty(), "{fault}: no reason");
            }
            other => panic!("{fault}: {other:?}"),
        }
        assert!(
            old.gone_within(Duration::from_millis(200)).is_none(),
            "{fault}: the old daemon exited"
        );
        assert_eq!(
            queued
                .join()
                .expect("the queued thread")
                .expect("the queued list"),
            before,
            "{fault}"
        );
        assert_eq!(
            identify(&socket, TIMEOUT).expect("identify").pid,
            old.pid(),
            "{fault}"
        );
        assert!(
            imports_of(old.pid()).is_empty(),
            "{fault}: a new daemon was left running"
        );
        count.wait_for("ticks after the rollback", |t| {
            last_tick(t) > ticks_before + 100
        });
        assert_unbroken(&count.text());
        assert!(count.ended().is_none(), "{fault}: {:?}", count.ended());
        for listed in before {
            assert!(alive(listed.pid), "{fault}: {} died", listed.session);
        }
    }
}

/// While a handover runs, the socket's lock is held throughout, so a third
/// daemon started then refuses rather than splitting the sessions.
#[test]
fn a_daemon_started_during_a_handover_refuses_to_serve() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let old = Daemon::start(&socket, Some("hang-after-ready"));
    let asking = {
        let socket = socket.clone();
        thread::spawn(move || hand_over(&socket, 3000))
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while imports_of(old.pid()).is_empty() {
        assert!(Instant::now() < deadline, "the new daemon never started");
        thread::sleep(Duration::from_millis(5));
    }
    let third = Command::new(BIN)
        .args(["serve", "--socket"])
        .arg(&socket)
        .args([
            "--client-write-timeout-ms",
            "2000",
            "--open-timeout-ms",
            "2000",
            "--input-timeout-ms",
            "2000",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("a third daemon");
    assert!(!third.status.success());
    let said = String::from_utf8_lossy(&third.stderr);
    assert!(said.contains("already serving"), "{said}");
    assert!(matches!(
        asking.join().expect("the asking thread"),
        Err(ClientError::HandoverFailed(_))
    ));
}

/// More sessions than one descriptor message carries.
#[test]
fn seventy_sessions_all_move() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let _old = Daemon::start(&socket, None);
    let names: Vec<String> = (0..70).map(|i| format!("s{i:02}")).collect();
    for name in &names {
        let mut client = Client::open(&socket, &shell(name), TIMEOUT).expect("open");
        client
            .send(format!("echo mark-{name}\n").as_bytes())
            .expect("send");
    }
    let before = list(&socket, TIMEOUT).expect("list");
    assert_eq!(before.len(), 70);
    let new_pid = hand_over(&socket, 20_000).expect("the handover");
    let _new = Adopted(new_pid);
    assert_eq!(list(&socket, TIMEOUT).expect("list"), before);
    for listed in &before {
        assert!(alive(listed.pid), "{} died", listed.session);
    }
    assert_eq!(ptmx_count(new_pid), 3 * 70);
    let mut last = Client::attach(&socket, "s69", TIMEOUT).expect("attach");
    last.send(b"echo al$((1+1))ive\n").expect("send");
    read_until(&mut last, "al2ive");
}

/// A shell that ignores hang-ups outlives its close; once it ends in the new
/// daemon, its closed mark sends it away rather than leaving it listed.
#[test]
fn a_closed_shell_still_running_is_forgotten_when_it_ends_in_the_new_daemon() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let _old = Daemon::start(&socket, None);
    let mut stubborn = Client::open(&socket, &shell("stubborn"), TIMEOUT).expect("open");
    stubborn
        .send(b"trap '' HUP; echo tr$((1+1))apped; sleep 1.5; exit 4\n")
        .expect("send");
    read_until(&mut stubborn, "tr2apped");
    let pid = stubborn.attached().pid;
    stubborn.close().expect("close");
    thread::sleep(Duration::from_millis(100));
    assert!(alive(pid), "the shell was meant to ignore its hang-up");
    drop(stubborn);
    let new_pid = hand_over(&socket, 10_000).expect("the handover");
    let _new = Adopted(new_pid);
    assert!(alive(pid), "the handover ended a closed shell early");
    listed_until(&socket, "the closed shell gone", <[Listed]>::is_empty);
    assert!(!alive(pid));
}

/// Only the program the daemon started from may be started: anything else
/// is refused before a thing is touched.
#[test]
fn a_handover_to_another_program_is_refused_and_nothing_moves() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let old = Daemon::start(&socket, None);
    let count = counter(&socket, "count");
    let request = Handover {
        exe: "/bin/sh".into(),
        timeout_ms: 5000,
        client_write_timeout_ms: None,
        open_timeout_ms: None,
        input_timeout_ms: None,
    };
    match hylla_sessions::handover(&socket, &request, TIMEOUT) {
        Err(ClientError::HandoverFailed(why)) => {
            assert!(
                why.contains("/bin/sh") && why.contains("started from"),
                "{why}"
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(imports_of(old.pid()).is_empty());
    let at = last_tick(&count.text());
    count.wait_for("the counter going on", |t| last_tick(t) > at + 20);
    assert_unbroken(&count.text());
}
