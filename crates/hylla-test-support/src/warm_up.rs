//! Runs a freshly built program once, outside any bound, before a test starts it under one.

use std::collections::BTreeSet;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long the warm-up itself may take before it fails the test rather than hang it.
const WARM_UP_DEADLINE: Duration = Duration::from_secs(60);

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
    let mut child = command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("warm-up: cannot start {}: {e}", program.display()));
    let deadline = Instant::now() + WARM_UP_DEADLINE;
    let status = loop {
        if let Some(status) = child
            .try_wait()
            .unwrap_or_else(|e| panic!("warm-up: cannot poll {}: {e}", program.display()))
        {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill(); // WHY: the panic below is the verdict; a kill error adds nothing.
            let _ = child.wait();
            panic!(
                "warm-up: {} --version did not exit within {WARM_UP_DEADLINE:?}",
                program.display()
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let stderr = child
        .wait_with_output()
        .map(|out| String::from_utf8_lossy(&out.stderr).into_owned())
        .unwrap_or_default();
    assert!(
        status.success(),
        "warm-up: {} --version exited {status}: {stderr}",
        program.display()
    );
    warmed.insert(program.to_path_buf());
}
