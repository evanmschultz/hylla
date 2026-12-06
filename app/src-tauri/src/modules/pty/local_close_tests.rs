use super::*;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

pub(super) struct Watched {
    pid: libc::pid_t,
    sid: libc::pid_t,
    started: (u64, u64),
    queue: OwnedFd,
    exited: bool,
}

fn born(pid: libc::pid_t) -> Option<(u64, u64)> {
    // SAFETY: this integer-only C structure accepts zero initialization.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of_val(&info) as i32;
    // SAFETY: the output pointer names a live structure of exactly size bytes.
    let got =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    (got == size).then_some((info.pbi_start_tvsec, info.pbi_start_tvusec))
}

impl Watched {
    pub(super) fn new(pid: libc::pid_t, sid: libc::pid_t) -> Self {
        let started = born(pid).expect("nonce-bound process birth identity");
        // SAFETY: kqueue has no arguments and returns a new owned descriptor.
        let fd = unsafe { libc::kqueue() };
        assert!(fd >= 0, "kqueue: {}", io::Error::last_os_error());
        // SAFETY: fd is a newly created descriptor.
        let queue = unsafe { OwnedFd::from_raw_fd(fd) };
        let change = libc::kevent {
            ident: pid as libc::uintptr_t,
            filter: libc::EVFILT_PROC,
            flags: libc::EV_ADD | libc::EV_ONESHOT | libc::EV_RECEIPT,
            fflags: libc::NOTE_EXIT,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        let mut receipt = change;
        let zero = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: both event pointers and the timeout refer to live locals.
        let n = unsafe { libc::kevent(fd, &change, 1, &mut receipt, 1, &zero) };
        assert_eq!(n, 1, "register NOTE_EXIT for owned pid {pid}");
        let error = { receipt.data };
        assert_eq!(error, 0, "owned pid {pid} must be alive when watched");
        // SAFETY: getsid takes a pid and no pointers.
        assert_eq!(unsafe { libc::getsid(pid) }, sid);
        assert_eq!(born(pid), Some(started), "birth changed during watch");
        Self {
            pid,
            sid,
            started,
            queue,
            exited: false,
        }
    }

    pub(super) fn exited_within(&mut self, limit: Duration) -> bool {
        if self.exited {
            return true;
        }
        let deadline = Instant::now() + limit;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let timeout = libc::timespec {
                tv_sec: left.as_secs() as libc::time_t,
                tv_nsec: left.subsec_nanos().into(),
            };
            // SAFETY: zero is a valid empty output event.
            let mut event: libc::kevent = unsafe { std::mem::zeroed() };
            // SAFETY: no changes, one writable event and a live timeout.
            let n = unsafe {
                libc::kevent(
                    self.queue.as_raw_fd(),
                    std::ptr::null(),
                    0,
                    &mut event,
                    1,
                    &timeout,
                )
            };
            if n == 1 {
                assert_eq!({ event.ident }, self.pid as libc::uintptr_t);
                assert_ne!(event.fflags & libc::NOTE_EXIT, 0);
                self.exited = true;
                return true;
            }
            if n == -1 {
                let error = io::Error::last_os_error();
                assert_eq!(
                    error.kind(),
                    io::ErrorKind::Interrupted,
                    "NOTE_EXIT: {error}"
                );
            } else if Instant::now() >= deadline {
                return false;
            }
        }
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        // Birth identity lets an owned descendant be cleaned after setsid,
        // without authorizing a signal to an unrelated reused pid.
        if !self.exited_within(Duration::ZERO)
            && born(self.pid) == Some(self.started)
            // SAFETY: getsid takes no pointers. The recorded session can be
            // the PTY session or the descendant's explicitly owned session.
            && unsafe { libc::getsid(self.pid) } == self.sid
        {
            // SAFETY: this exact nonce-reported birth is still alive in its
            // recorded disposable session; no group or process scan is used.
            assert_eq!(unsafe { libc::kill(self.pid, libc::SIGKILL) }, 0);
            assert!(
                self.exited_within(Duration::from_secs(2)),
                "cleanup pid {}",
                self.pid
            );
        }
    }
}

#[test]
fn local_close_ends_shell_child_and_hup_ignoring_grandchild() {
    close_tree("same-group", false);
}

#[test]
fn local_close_ends_descendants_in_own_job_group() {
    close_tree("job-group", false);
}

#[test]
fn local_close_keeps_descendants_that_left_the_terminal_session() {
    close_tree("own-session", false);
}

#[test]
fn daemon_close_session_ends_shell_child_and_hup_ignoring_grandchild() {
    close_tree("same-group", true);
}

#[test]
fn daemon_close_ends_descendants_in_own_job_group() {
    close_tree("job-group", true);
}

#[test]
fn daemon_close_keeps_descendants_that_left_the_terminal_session() {
    close_tree("own-session", true);
}

fn close_tree(mode: &str, daemon_backed: bool) {
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let grandchild = format!(
        "trap '' HUP; printf '{nonce} grandchild %s %s\\n' \"$$\" \"$PPID\"; exec /bin/sleep 60"
    );
    // Quote nested scripts without interpolating any host data into shell code.
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let child = format!(
        "trap '' HUP; /bin/sh -c {} & printf '{nonce} child %s %s\\n' \"$$\" \"$PPID\"; wait",
        quote(&grandchild)
    );
    let launch = match mode {
        "same-group" => format!("/bin/sh -c {}", quote(&child)),
        "job-group" => format!(
            "/usr/bin/perl -MPOSIX -e {} -- {}",
            quote("POSIX::setpgid(0,0) == 0 or die $!; exec '/bin/sh', '-c', $ARGV[0] or die $!;"),
            quote(&child)
        ),
        "own-session" => format!(
            "/usr/bin/perl -MPOSIX -e {} -- {}",
            quote("POSIX::setsid() > 0 or die $!; exec '/bin/sh', '-c', $ARGV[0] or die $!;"),
            quote(&child)
        ),
        other => panic!("unknown fixture mode {other}"),
    };
    let script = format!("printf '{nonce} shell %s %s\\n' \"$$\" \"$PPID\"; {launch} & wait");
    let mut cmd = CommandBuilder::new("/bin/sh");
    cmd.args(["-c", &script]);
    let output = Arc::new(Mutex::new(Vec::new()));
    let into = output.clone();
    let host = SessionHost {
        on_agent: Box::new(|_| {}),
        on_standing: Box::new(|_| {}),
        on_reaped: Box::new(|| {}),
        on_lost: Box::new(|_| {}),
        on_exited: Box::new(|| {}),
        on_program: Box::new(|| {}),
        on_input_dropped: Box::new(|_| {}),
    };
    let page = Some((
        Channel::<Response>::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Raw(bytes) = body {
                lock(&into).extend_from_slice(&bytes);
            }
            Ok(())
        }),
        Channel::<i32>::new(|_| Ok(())),
    ));
    let size = PtySize {
        rows: 24,
        cols: 80,
        pixel_width: 0,
        pixel_height: 0,
    };
    let private = daemon_backed.then(super::super::daemon::test_support::private);
    let session = if let Some((link, _dir)) = &private {
        spawn_daemon(
            link,
            7310,
            &hylla_config::Cascade::new(),
            &cmd,
            size,
            host,
            None,
            page,
        )
        .expect("real private daemon PTY")
    } else {
        spawn_command(
            7310,
            &hylla_config::Cascade::new(),
            cmd,
            size,
            host,
            None,
            page,
        )
        .expect("real Local PTY")
        .0
    };
    assert_eq!(
        matches!(session.control, Control::Local { .. }),
        !daemon_backed
    );
    let sid = session.shell_pid as libc::pid_t;
    let mut shell = Watched::new(sid, sid);
    let mut owned = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while owned.len() != 2 {
        let bytes = lock(&output).clone();
        let text = String::from_utf8_lossy(&bytes);
        for line in text.lines() {
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.len() != 4 || fields[0] != nonce || fields[1] == "shell" {
                continue;
            }
            let pid = fields[2].parse::<libc::pid_t>().expect("nonce-bound pid");
            if owned.iter().any(|p: &Watched| p.pid == pid) {
                continue;
            }
            let parent = fields[3].parse::<libc::pid_t>().expect("parent pid");
            match fields[1] {
                "child" => assert_eq!(parent, sid),
                "grandchild" => {
                    if !owned.iter().any(|p| p.pid == parent) {
                        continue;
                    }
                }
                role => panic!("unexpected owned role {role}"),
            }
            let expected_sid = if mode == "own-session" {
                if fields[1] == "child" {
                    pid
                } else {
                    parent
                }
            } else {
                sid
            };
            owned.push(Watched::new(pid, expected_sid));
            // SAFETY: getpgid reads the named fixture process only.
            let pgid = unsafe { libc::getpgid(pid) };
            match mode {
                "same-group" => assert_eq!(pgid, sid, "shared shell process group"),
                "job-group" => {
                    assert_ne!(pgid, sid, "new job group in the SAME session");
                    assert_eq!(pgid, if fields[1] == "child" { pid } else { parent });
                }
                "own-session" => {
                    assert_ne!(expected_sid, sid, "setsid leaves the shell session");
                    assert_eq!(pgid, expected_sid, "new session has its own process group");
                }
                _ => unreachable!(),
            }
        }
        assert!(Instant::now() < deadline, "tree readiness: {text}");
        thread::sleep(Duration::from_millis(5));
    }
    assert!(!shell.exited_within(Duration::ZERO));
    assert!(owned.iter_mut().all(|p| !p.exited_within(Duration::ZERO)));

    // Explicit close intent, while the session and PTY remain held. A dropped
    // tab or removed list entry is not evidence that its processes exited.
    if daemon_backed {
        super::super::close_session(7310, session.clone());
    } else {
        session.kill().expect("close Local terminal");
    }
    let shell_exited = shell.exited_within(Duration::from_secs(2));
    let descendants: Vec<_> = owned
        .iter_mut()
        .map(|p| (p.pid, p.exited_within(Duration::from_secs(2))))
        .collect();
    let detached = mode == "own-session";
    assert!(
        shell_exited && descendants.iter().all(|(_, gone)| *gone != detached),
        "close NOTE_EXIT daemon={daemon_backed} mode={mode}: shell {sid}={shell_exited}, descendants={descendants:?}"
    );
    if detached {
        for process in &owned {
            assert_eq!(born(process.pid), Some(process.started));
            // SAFETY: getsid reads this nonce-bound fixture process only.
            assert_eq!(unsafe { libc::getsid(process.pid) }, process.sid);
        }
    }
    drop(owned);
}
