//! Properties the first proof left unguarded: a client killed mid-frame, two
//! clients on one session, a reopen after the shell exits, the replay seam
//! under continuous output, and the daemon's own survival.

#![cfg(unix)]

use std::io::Write;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use hylla_sessions::proto::{self, Tag};
use hylla_sessions::{Client, ClientError, Event, Open};
use hylla_test_support::daemon_fixture::Program;

use crate::common::{HANG, READ, hang_bounds};

const BIN: &str = env!("CARGO_BIN_EXE_hylla-sessions");
const CHILD_SOCKET: &str = "HYLLA_SESSIONS_TEST_CHILD_SOCKET";
const CHILD_READY: &str = "HYLLA_SESSIONS_TEST_CHILD_READY";

struct Daemon {
    child: Child,
    socket: PathBuf,
    _program: Program,
}

impl Daemon {
    fn start(socket: &Path) -> Self {
        Self::start_with(socket, |_| {})
    }

    fn start_with(socket: &Path, configure: impl FnOnce(&mut Command)) -> Self {
        let program = Program::new(Path::new(BIN));
        let mut cmd = Command::new(program.path());
        configure(&mut cmd);
        cmd.args(["serve", "--socket"])
            .arg(socket)
            .args(hang_bounds());
        let child = cmd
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

    fn running(&mut self) -> bool {
        self.child.try_wait().expect("try_wait").is_none()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if self.running() {
            self.child.kill().expect("kill daemon");
            self.child.wait().expect("reap daemon");
        }
    }
}

fn socket_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("hs")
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
        ring_bytes: 1024 * 1024,
        space: None,
        name: None,
        name_max_chars: None,
        requested_space: None,
    }
}

fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only asks whether the pid exists.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

fn read_until(client: &mut Client, needle: &str) -> String {
    let deadline = Instant::now() + HANG;
    let mut seen = Vec::new();
    loop {
        let text = String::from_utf8_lossy(&seen).into_owned();
        if text.contains(needle) {
            return text;
        }
        assert!(Instant::now() < deadline, "no {needle:?} in {text:?}");
        match client.next_event() {
            Ok(Event::Output(bytes)) => seen.extend(bytes),
            Ok(Event::Exit(exit)) => {
                panic!("shell exited ({exit:?}) before {needle:?}; saw {text:?}")
            }
            Ok(dropped @ Event::InputDropped { .. }) => {
                panic!("waiting for {needle:?}: {dropped:?}")
            }
            Err(ClientError::NoReply { .. }) => {}
            Err(e) => panic!("waiting for {needle:?}: {e}"),
        }
    }
}

/// Waits for a new shell's first prompt, which may already be in the replay.
fn wait_prompt(client: &mut Client) {
    if !String::from_utf8_lossy(client.replay()).contains("$ ") {
        read_until(client, "$ ");
    }
}

fn wait_exit(client: &mut Client) -> Option<hylla_sessions::Exited> {
    let deadline = Instant::now() + HANG;
    while Instant::now() < deadline {
        match client.next_event() {
            Ok(Event::Exit(exit)) => return Some(exit),
            Ok(Event::Output(_)) | Err(ClientError::NoReply { .. }) => {}
            Ok(dropped @ Event::InputDropped { .. }) => panic!("waiting for exit: {dropped:?}"),
            Err(e) => panic!("waiting for exit: {e}"),
        }
    }
    None
}

/// A background job a test's shell printed as `job-<pid> bg-7`. It is killed
/// when this goes out of scope, so no job outlives its test.
struct Job {
    pid: libc::pid_t,
    /// The test shell's session, which only this test's job is in.
    sid: libc::pid_t,
}

impl Job {
    fn printed(text: &str, shell: u32) -> Self {
        let pid = text
            .rsplit("job-")
            .next()
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|n| n.parse().ok())
            .unwrap_or_else(|| panic!("no job pid in {text:?}"));
        Self {
            pid,
            sid: shell as libc::pid_t,
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: getsid and kill take a pid and no pointers. A pid reused
        // since is in another session, so it is never signalled.
        unsafe {
            if libc::getsid(self.pid) == self.sid {
                libc::kill(self.pid, libc::SIGKILL);
            }
        }
    }
}

/// Every counter line the stream holds, in order; a partial last line is
/// dropped.
fn counters(bytes: &[u8]) -> Vec<u64> {
    let text = String::from_utf8_lossy(bytes);
    let complete = match text.rfind('\n') {
        Some(end) => &text[..end],
        None => "",
    };
    complete
        .split('\n')
        .filter_map(|line| line.trim_end_matches('\r').strip_prefix('n')?.parse().ok())
        .collect()
}

mod real_program {
    use super::*;

    /// The client half of `a_shell_outlives_a_client_killed_mid_frame`, run in its
    /// own process so the parent can SIGKILL it. Without the env var it is a no-op.
    #[test]
    fn child_client_role() {
        let Some(socket) = std::env::var_os(CHILD_SOCKET) else {
            return;
        };
        let mut stream = UnixStream::connect(socket).expect("connect");
        stream.set_read_timeout(Some(HANG)).expect("timeout");
        proto::write_json(
            &mut stream,
            Tag::Hello,
            &proto::Hello {
                protocol: proto::PROTOCOL,
            },
        )
        .expect("hello");
        proto::write_json(&mut stream, Tag::Open, &shell("main")).expect("open");
        let (tag, body) = proto::read_frame(&mut stream)
            .expect("attached")
            .expect("frame");
        assert_eq!(tag, Tag::Attached);
        let attached: hylla_sessions::Attached = proto::parse(tag, &body).expect("parse");
        let (tag, _) = proto::read_frame(&mut stream)
            .expect("replay")
            .expect("frame");
        assert_eq!(tag, Tag::Replay);
        proto::write_frame(&mut stream, Tag::Input, b"echo child-$((5*5))\n").expect("input");
        let mut seen = Vec::new();
        while !String::from_utf8_lossy(&seen).contains("child-25") {
            let (tag, bytes) = proto::read_frame(&mut stream)
                .expect("output")
                .expect("frame");
            assert_eq!(tag, Tag::Output);
            seen.extend(bytes);
        }
        // Half an Input frame: the header promises 1000 bytes, five arrive, and
        // the process dies before the rest.
        let mut partial = vec![Tag::Input as u8];
        partial.extend_from_slice(&1000u32.to_be_bytes());
        partial.extend_from_slice(b"echo ");
        stream.write_all(&partial).expect("partial frame");
        // A file, not stdout: libtest captures a test's stdout.
        let ready = std::env::var_os(CHILD_READY).expect("ready path");
        std::fs::write(
            format!("{}.tmp", ready.to_string_lossy()),
            attached.pid.to_string(),
        )
        .expect("write ready");
        std::fs::rename(format!("{}.tmp", ready.to_string_lossy()), ready).expect("publish ready");
        thread::sleep(Duration::from_secs(60));
    }

    #[test]
    fn a_shell_outlives_a_client_killed_mid_frame() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));

        let ready = dir.path().join("ready");
        let mut child = Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "r#break::real_program::child_client_role",
                "--test-threads=1",
            ])
            .env(CHILD_SOCKET, &daemon.socket)
            .env(CHILD_READY, &ready)
            .stdout(Stdio::null())
            .spawn()
            .expect("spawn the child client");
        let deadline = Instant::now() + HANG;
        let pid: u32 = loop {
            if let Ok(text) = std::fs::read_to_string(&ready) {
                break text.parse().expect("pid");
            }
            assert!(
                child.try_wait().expect("try_wait").is_none(),
                "child client ended before it was ready"
            );
            assert!(Instant::now() < deadline, "child client never became ready");
            thread::sleep(Duration::from_millis(20));
        };

        // SIGKILL: no destructor, no clean close, a frame left half-written.
        child.kill().expect("SIGKILL the client");
        child.wait().expect("reap the client");
        thread::sleep(Duration::from_millis(300));
        assert!(alive(pid), "shell {pid} died with its SIGKILLed client");

        let mut next = Client::open(&daemon.socket, &shell("main"), READ).expect("reopen");
        let replay = String::from_utf8_lossy(next.replay()).into_owned();
        assert_eq!(
            (next.attached().pid, next.attached().created),
            (pid, false),
            "replay {replay:?}"
        );
        assert!(replay.contains("child-25"), "replay {replay:?}");
        // The half frame never reached the shell, and the shell still answers.
        next.send(b"echo after-$((3*3))\n").expect("send");
        read_until(&mut next, "after-9");
    }

    #[test]
    fn a_second_client_takes_the_session_over_and_the_first_is_told() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));

        let mut first = Client::open(&daemon.socket, &shell("main"), READ).expect("first");
        first.send(b"echo one-$((0+1))\n").expect("send");
        read_until(&mut first, "one-1");

        let mut second = Client::open(&daemon.socket, &shell("main"), READ).expect("second");
        assert_eq!(
            (second.attached().pid, second.attached().created),
            (first.attached().pid, false)
        );

        // The first client's connection ends with its own reason: a takeover
        // read as a dead daemon would have the app restart a healthy one.
        let deadline = Instant::now() + HANG;
        loop {
            assert!(
                Instant::now() < deadline,
                "the first client was never cut off"
            );
            match first.next_event() {
                Ok(Event::Output(_)) => {}
                Err(ClientError::TakenOver) => break,
                Err(ClientError::NoReply { .. }) => {
                    panic!("the first client was starved, not cut off")
                }
                other => panic!("first client: {other:?}"),
            }
        }
        // The first client's detach ran after the takeover; it must not have
        // detached the second.
        thread::sleep(Duration::from_millis(200));
        second.send(b"echo two-$((1+1))\n").expect("send");
        read_until(&mut second, "two-2");
    }

    #[test]
    fn reopening_a_name_after_its_shell_exits_starts_a_new_shell() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));

        let mut client = Client::open(&daemon.socket, &shell("main"), READ).expect("open");
        let old = client.attached().pid;
        client.send(b"exit 0\n").expect("send");
        assert_eq!(wait_exit(&mut client).map(|e| e.code), Some(Some(0)));
        drop(client);
        // Heard, and still kept until the user is done with it.
        let listed = hylla_sessions::list(&daemon.socket, HANG).expect("list");
        assert_eq!(
            listed
                .iter()
                .map(|l| l.exited.is_some())
                .collect::<Vec<_>>(),
            [true],
            "{listed:?}"
        );
        assert!(
            hylla_sessions::dismiss(&daemon.socket, "main", Duration::from_secs(1), HANG)
                .expect("dismiss")
        );

        let mut again = Client::open(&daemon.socket, &shell("main"), READ).expect("reopen");
        assert!(
            again.attached().created && again.attached().pid != old,
            "reopen attached the dead shell: {:?}",
            again.attached()
        );
        again.send(b"echo new-$((2+2))\n").expect("send");
        read_until(&mut again, "new-4");
    }

    #[test]
    fn replay_then_live_output_has_no_gap_and_no_overlap() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        // The ring holds the whole flood, so no attach finds its start overwritten,
        // however far the flood runs ahead of the attaches.
        let open = Open {
            ring_bytes: 8 * 1024 * 1024,
            ..shell("main")
        };

        let mut writer = Client::open(&daemon.socket, &open, READ).expect("open");
        // The terminal echoes input the moment it arrives, so a loop sent before
        // the first prompt puts that prompt on the first counter's line (`$ n1`),
        // and the check below would read that as a lost start.
        wait_prompt(&mut writer);
        // The shell ends with the flood: an attach that outlasts it hears the exit
        // and fails, rather than waiting on output that never comes.
        writer
            .send(b"i=0; while [ $i -lt 400000 ]; do i=$((i+1)); echo n$i; done; exit 0\n")
            .expect("send");
        read_until(&mut writer, "n100\r");
        // A client that stops reading holds the session's output, and each attach
        // behind it, until the daemon drops it; this one has done its part.
        drop(writer);

        for attempt in 0..40 {
            let mut client = Client::open(&daemon.socket, &open, READ).expect("attach");
            assert!(!client.attached().truncated, "ring too small for the check");
            let mut stream = client.replay().to_vec();
            let mut live = 0;
            while live < 5 {
                match client.next_event() {
                    Ok(Event::Output(bytes)) => {
                        stream.extend(bytes);
                        live += 1;
                    }
                    other => panic!("attempt {attempt}: {other:?}"),
                }
            }
            let seen = counters(&stream);
            assert!(seen.len() > 100, "attempt {attempt}: too little output");
            if let Some(bad) = seen.windows(2).find(|w| w[1] != w[0] + 1) {
                panic!("attempt {attempt}: counter went {} -> {}", bad[0], bad[1]);
            }
            assert_eq!(
                seen[0],
                1,
                "attempt {attempt}: replay lost the start; it began {:?}",
                String::from_utf8_lossy(&stream[..stream.len().min(160)])
            );
        }
    }

    /// A replay larger than one frame can carry must not make the session
    /// impossible to attach.
    #[test]
    fn a_session_stays_attachable_after_more_output_than_one_frame_holds() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let big = proto::MAX_FRAME as usize + 1024 * 1024;
        let open = Open {
            ring_bytes: big,
            ..shell("big")
        };

        let mut client = match Client::open(&daemon.socket, &open, READ) {
            // Refusing the declaration up front is a correct answer.
            Err(ClientError::Refused(_)) => return,
            other => other.expect("open"),
        };
        client
            .send(
                format!(
                    "head -c {} /dev/zero | tr '\\0' x; echo; echo done-$((4*4))\n",
                    big + 4096
                )
                .as_bytes(),
            )
            .expect("send");
        let deadline = Instant::now() + HANG;
        let mut tail = Vec::new();
        loop {
            assert!(Instant::now() < deadline, "the flood never finished");
            match client.next_event() {
                Ok(Event::Output(bytes)) => {
                    tail.extend(bytes);
                    if tail.len() > 64 {
                        tail.drain(..tail.len() - 64);
                    }
                    if String::from_utf8_lossy(&tail).contains("done-16") {
                        break;
                    }
                }
                Err(ClientError::NoReply { .. }) => {}
                other => panic!("flood: {other:?}"),
            }
        }
        drop(client);
        let again = Client::open(&daemon.socket, &open, HANG);
        assert!(
            again.is_ok(),
            "session became unattachable: {:?}",
            again.err()
        );
    }

    /// A local client that opens connections and never finishes them costs
    /// descriptors; running out must not take every shell down with the daemon.
    #[test]
    fn running_out_of_descriptors_does_not_kill_the_daemon_or_its_shells() {
        let dir = socket_dir();
        let mut daemon = Daemon::start_with(&dir.path().join("s.sock"), |cmd| {
            // SAFETY: setrlimit is async-signal-safe and touches only the child.
            unsafe {
                cmd.pre_exec(|| {
                    let lim = libc::rlimit {
                        rlim_cur: 32,
                        rlim_max: 32,
                    };
                    if libc::setrlimit(libc::RLIMIT_NOFILE, &lim) == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        });
        let mut keep = Client::open(&daemon.socket, &shell("keep"), READ).expect("open");
        let pid = keep.attached().pid;

        let mut idle = Vec::new();
        for _ in 0..64 {
            if let Ok(stream) = UnixStream::connect(&daemon.socket) {
                idle.push(stream);
            }
            thread::sleep(Duration::from_millis(5));
        }
        thread::sleep(Duration::from_millis(300));
        let (up, shell_up) = (daemon.running(), alive(pid));
        drop(idle);
        assert!(
            up && shell_up,
            "daemon running={up}, shell {pid} alive={shell_up}"
        );
        thread::sleep(Duration::from_millis(300));
        keep.send(b"echo still-$((8+1))\n").expect("send");
        read_until(&mut keep, "still-9");
    }

    /// A background job keeps the PTY open after the shell exits; the client must
    /// still hear of the exit.
    #[test]
    fn the_exit_reaches_the_client_while_a_background_job_holds_the_pty() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let mut client = Client::open(&daemon.socket, &shell("main"), READ).expect("open");
        let shell_pid = client.attached().pid;
        // The job outlives the hang guard many times over, so an exit heard within
        // the guard came while the job still held the PTY.
        client
            .send(b"sleep 600 & echo job-$! bg-$((6+1))\n")
            .expect("send");
        let _job = Job::printed(&read_until(&mut client, "bg-7"), shell_pid);
        client.send(b"exit 0\n").expect("send");
        let exit = wait_exit(&mut client);
        assert!(
            exit.is_some(),
            "no exit within the hang guard while `sleep 600 &` holds the PTY"
        );
    }

    /// With a background job holding the PTY, the reader stops at the end of what
    /// the shell left queued rather than at the end of the terminal; everything
    /// the shell printed must still arrive before its exit.
    #[test]
    fn the_shells_last_output_arrives_before_its_exit_while_a_background_job_holds_the_pty() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        for attempt in 0..20 {
            let mut client =
                Client::open(&daemon.socket, &shell(&format!("s{attempt}")), READ).expect("open");
            let shell_pid = client.attached().pid;
            wait_prompt(&mut client);
            // More output than a PTY queues, so the last of it is still in the
            // kernel when the shell exits; the arithmetic keeps the terminal's
            // echo of this line from matching. The job outlives the hang guard many
            // times over, so the exit comes while it still holds the PTY.
            client
                .send(
                    b"sleep 600 & echo job-$! bg-$((6+1)); \
                  i=0; while [ $i -lt 2000 ]; do i=$((i+1)); echo line-$i; done; \
                  echo last-$((40+2)); exit 0\n",
                )
                .expect("send");
            let deadline = Instant::now() + HANG;
            let mut seen = Vec::new();
            let mut job = None;
            loop {
                assert!(
                    Instant::now() < deadline,
                    "attempt {attempt}: no exit within the hang guard"
                );
                match client.next_event() {
                    Ok(Event::Output(bytes)) => {
                        seen.extend(bytes);
                        if job.is_none() {
                            let text = String::from_utf8_lossy(&seen);
                            if text.contains("bg-7") {
                                job = Some(Job::printed(&text, shell_pid));
                            }
                        }
                    }
                    Ok(Event::Exit(_)) => break,
                    Ok(dropped @ Event::InputDropped { .. }) => {
                        panic!("attempt {attempt}: {dropped:?}")
                    }
                    Err(ClientError::NoReply { .. }) => {}
                    Err(e) => panic!("attempt {attempt}: {e}"),
                }
            }
            assert!(
                String::from_utf8_lossy(&seen).contains("last-42"),
                "attempt {attempt}: the exit came before the shell's last output; it ended {:?}",
                String::from_utf8_lossy(&seen[seen.len().saturating_sub(120)..])
            );
        }
    }
}
