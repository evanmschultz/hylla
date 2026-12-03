//! Shared by the test binaries that start the real daemon.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// A hang guard, not a performance claim: every wait it bounds ends on its own
/// event (a reply, the bytes looked for, an exit), and only a hang lasts this
/// long. It stays under nextest's slow-timeout, so a hang fails with the
/// test's own words.
pub const HANG: Duration = Duration::from_secs(60);

/// The bound on one read of a client that a loop reads until its own [`HANG`]
/// deadline. A read that starts just before that deadline still ends at
/// HANG + READ = 80 s, inside nextest's 90 s kill, so the loop's own panic
/// prints and the test's daemon is dropped. It is a hang guard too: every read
/// it bounds ends on its own event.
#[allow(dead_code, reason = "the race binary opens no client")]
pub const READ: Duration = Duration::from_secs(20);

/// What is left of `deadline`, as the bound of one call inside a loop that
/// checks it, so no single call outlasts the loop. Never zero: a socket
/// refuses a zero timeout.
pub fn left(deadline: Instant) -> Duration {
    deadline
        .saturating_duration_since(Instant::now())
        .max(Duration::from_millis(1))
}

/// The daemon's three client bounds, each at [`HANG`], for a test that is
/// about none of them: the daemon never drops a client because the machine ran
/// the test slowly.
pub fn hang_bounds() -> [String; 6] {
    let ms = HANG.as_millis().to_string();
    [
        "--client-write-timeout-ms".into(),
        ms.clone(),
        "--open-timeout-ms".into(),
        ms.clone(),
        "--input-timeout-ms".into(),
        ms,
    ]
}

/// Reports once a daemon has settled: `true` with its stderr once it says it
/// is serving, `false` once it has exited without saying so. Both are final,
/// so a test judges what the daemon did, never how long a start took under
/// load.
pub fn settle(child: &mut Child) -> mpsc::Receiver<(bool, String)> {
    let stderr = child.stderr.take().expect("piped stderr");
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut seen = String::new();
        let mut lines = BufReader::new(stderr);
        let serving = loop {
            let mut line = String::new();
            match lines.read_line(&mut line) {
                Ok(0) => break false,
                Ok(_) => {
                    seen.push_str(&line);
                    // Printed only after this daemon's own bind succeeded.
                    if line.contains("hylla-sessions: serving") {
                        break true;
                    }
                }
                Err(e) => panic!("reading a daemon's stderr: {e}"),
            }
        };
        // The receiver is dropped only when the test has already failed.
        let _ = tx.send((serving, seen));
    });
    rx
}

/// How long a shell may stay unreaped after its exit is told: the waiter
/// reaps it right after, or launchd does once the daemon that started it has
/// exited. The rest is slack for a loaded machine.
#[cfg(unix)]
#[allow(dead_code, reason = "the race binary starts no shell")]
pub const REAPED_AFTER_EXIT: Duration = Duration::from_secs(5);

/// Whether `pid` exists: a process still running, or a zombie no one has
/// reaped yet.
#[cfg(unix)]
#[allow(dead_code, reason = "the race binary starts no shell")]
pub fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only asks whether the pid exists.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

/// Waits until `pid` is gone, ended and reaped, for at most `bound`. A
/// daemon tells a shell's exit, or forgets a closed session, before its
/// waiter reaps the shell, and a daemon that exits first leaves the reap to
/// launchd; until then the shell is a zombie, which signal 0 still finds. The
/// error says what the process still is.
#[cfg(unix)]
#[allow(dead_code, reason = "the race binary starts no shell")]
pub fn reaped_within(pid: u32, bound: Duration) -> Result<(), String> {
    let deadline = Instant::now() + bound;
    while alive(pid) {
        if Instant::now() >= deadline {
            return Err(format!("pid {pid} is {} after {bound:?}", state_of(pid)));
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

/// What a process that outlived its bound is, read from `ps`, for the
/// failure message only.
#[cfg(unix)]
#[allow(dead_code, reason = "the race binary starts no shell")]
fn state_of(pid: u32) -> &'static str {
    let stat = Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output();
    match stat.map(|out| String::from_utf8_lossy(&out.stdout).trim().chars().next()) {
        Ok(Some('Z')) => "an unreaped zombie",
        Ok(Some(_)) => "still running",
        Ok(None) => "gone only after its bound",
        Err(_) => "alive, its state unread",
    }
}
