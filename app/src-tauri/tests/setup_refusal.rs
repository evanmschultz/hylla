//! A refusal raised inside Tauri setup exits through the running app, whose
//! runtime drops the requested code; only the process status shows whether the
//! refusal survived that path.
//!
//! The Native dialog itself is unreachable headless: nobody can dismiss it, so
//! `record` witnesses the call instead. The pre-build `none` path is locked by
//! `desktop_settings_refusal.rs`.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A bind with a zero expiry recheck is refused by `RemoteHost::new`, which runs
/// in setup. The config windows are `visible: false` and setup destroys them
/// before any paint, so the spawn opens nothing on the machine running it.
#[test]
fn a_setup_refusal_exits_one_with_the_dialog_shown_the_refusal() {
    let data_root = tempfile::tempdir().expect("a temp data root");
    let record = tempfile::tempdir().expect("a temp record dir");
    let record_file = record.path().join("dialog.txt");

    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla-app"))
        .env_remove("RUST_LOG")
        .env("HYLLA_DATA_DIR", data_root.path())
        .env("HYLLA_REMOTE_TERMINAL__BIND", "127.0.0.1:0")
        .env("HYLLA_REMOTE_TERMINAL__EXPIRY_RECHECK_SECS", "0")
        .env("HYLLA_DESKTOP__REFUSAL_DIALOG", "record")
        .env("HYLLA_DESKTOP__REFUSAL_DIALOG_RECORD", &record_file)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the built binary spawns");

    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        match child.try_wait().expect("the child is waitable") {
            Some(_) => break,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the launch did not stop at the setup refusal within the deadline");
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    let out = child
        .wait_with_output()
        .expect("the child's output is readable");
    let stderr = String::from_utf8(out.stderr).expect("stderr is utf-8");
    let written =
        std::fs::read_to_string(data_root.path().join("startup-refusal.txt")).unwrap_or_default();
    let shown = std::fs::read_to_string(&record_file).unwrap_or_default();

    assert_eq!(
        (
            out.status.code(),
            shown.starts_with("Hylla could not start"),
            shown == written,
            stderr.contains("panicked at"),
        ),
        (Some(1), true, true, false),
        "dialog: {shown:?}\nstderr: {stderr}"
    );
}
