//! Runs a freshly built or freshly written program once, outside any bound, before a test starts
//! it under one.
//!
//! macOS checks a program file the first time it starts. While its policy service is busy, as it
//! is beside any Rust build, that first start can take tens of seconds before any of the program's
//! code runs. A test that proves "this code starts that program" must not depend on how fast that
//! check is, so the first start is paid here, under a bound of its own that names the machine.

use std::collections::BTreeSet;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long the warm-up itself may take before it fails the test rather than hang it.
const WARM_UP_DEADLINE: Duration = Duration::from_secs(60);

/// How long macOS may take to admit a program file it has never started. This bounds the OS,
/// never the code under test: past it the machine is at fault, and the failure says so. It is
/// not a limit on our code and must never be used to cover a wait on it.
pub const ADMISSION_BOUND: Duration = Duration::from_secs(120);

/// The argument [`admit`] passes to a test's own script. A script that starts with
/// [`SCRIPT_ADMIT_LINE`] exits 0 on it at once, before it leaves any evidence a test reads.
pub const ADMIT_ARG: &str = "--hylla-test-admit";

/// The first line after a test script's shebang: it ends the script at once when [`admit`] runs
/// it with [`ADMIT_ARG`], so the warm-up writes nothing the test later asserts on.
pub const SCRIPT_ADMIT_LINE: &str = "[ \"$1\" = --hylla-test-admit ] && exit 0\n";

static WARMED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// Runs `program --version` once per test process. The OS's first run of a newly built program
/// file costs seconds before any of its code runs, so it is paid here, before any timed start.
///
/// `arg0`, when given, is the name the program sees itself started as: the app binary answers
/// `--version` only when started as `hylla`.
///
/// # Panics
/// When `program` cannot be spawned, exits non-zero, or has not exited within a minute, naming
/// the path and status.
pub fn warm_up(program: &Path, arg0: Option<&str>) {
    let mut warmed = WARMED.lock().unwrap_or_else(PoisonError::into_inner);
    if warmed.contains(program) {
        return;
    }
    let mut command = Command::new(program);
    if let Some(arg0) = arg0 {
        command.arg0(arg0);
    }
    let child = command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("warm-up: cannot start {}: {e}", program.display()));
    let shown = format!("{} --version", program.display());
    let deadline = Instant::now() + WARM_UP_DEADLINE;
    finish(child, &shown, deadline, || {
        format!("warm-up: {shown} did not exit within {WARM_UP_DEADLINE:?}")
    });
    warmed.insert(program.to_path_buf());
}

/// Starts `program` with `args` once and waits for it to exit 0, so macOS has admitted this file
/// before a test starts it under the test's own limit. Call it after each write or copy of the
/// file: a new file, even at an old path, is checked again. Pass arguments that make the program
/// exit at once and leave nothing behind: [`ADMIT_ARG`] for a script that begins with
/// [`SCRIPT_ADMIT_LINE`], or `--help` for a real binary.
///
/// The start runs on a thread of its own, since the OS may hold the start itself, so the whole
/// warm-up is bounded by [`ADMISSION_BOUND`].
///
/// # Panics
/// When `program` cannot start, exits non-zero, or has not started and exited within
/// [`ADMISSION_BOUND`]. That last message says macOS did not start the file in time.
pub fn admit(program: &Path, args: &[&str]) {
    let shown = std::iter::once(program.display().to_string())
        .chain(args.iter().map(|a| (*a).to_owned()))
        .collect::<Vec<_>>()
        .join(" ");
    let late = || {
        format!(
            "macOS did not start a new program file within {}s: `{shown}`. This bounds the OS's \
             check of a new file, not the code under test",
            ADMISSION_BOUND.as_secs()
        )
    };
    let deadline = Instant::now() + ADMISSION_BOUND;
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let (started, spawned) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        // WHY: the receiver is gone only once the test has already failed on the bound.
        let _ = started.send(command.spawn());
    });
    // A start still held past the bound is left to its thread: the test fails here either way,
    // and the program exits at once on these arguments once the OS lets it run.
    let child = spawned
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .unwrap_or_else(|_| panic!("{}", late()))
        .unwrap_or_else(|e| panic!("admit: cannot start `{shown}`: {e}"));
    finish(child, &shown, deadline, late);
}

/// Waits for `child` to exit 0 by `deadline`, killing it and panicking with `late()` past it.
fn finish(mut child: Child, shown: &str, deadline: Instant, late: impl FnOnce() -> String) {
    let status = loop {
        if let Some(status) = child
            .try_wait()
            .unwrap_or_else(|e| panic!("cannot poll `{shown}`: {e}"))
        {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill(); // WHY: the panic below is the verdict; a kill error adds nothing.
            let _ = child.wait();
            panic!("{}", late());
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let stderr = child
        .wait_with_output()
        .map(|out| String::from_utf8_lossy(&out.stderr).into_owned())
        .unwrap_or_default();
    assert!(status.success(), "`{shown}` exited {status}: {stderr}");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The script line and the argument are two spellings of one word: a
    /// mismatch would run the whole script on every warm-up.
    #[test]
    fn the_script_line_ends_on_the_admit_argument() {
        assert_eq!(
            SCRIPT_ADMIT_LINE,
            format!("[ \"$1\" = {ADMIT_ARG} ] && exit 0\n")
        );
    }
}
