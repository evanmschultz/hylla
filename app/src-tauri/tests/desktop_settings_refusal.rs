//! Stopping the launch is a PROCESS behaviour: the exit status and the stderr
//! line live in `run`, where no library test can see them.
//!
//! The desktop settings file is retired: every setting is a settings.db row.
//! One that still declares a value stops the launch, naming each key and the
//! command that moves it, rather than running on with that value silently
//! ignored.

use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// Only a refusal is safe to spawn: a launch that got past it would open a
/// window on whoever runs the suite.
fn launch_over_a_declaring_file(data_root: &Path, dialog: &[(&str, &Path)]) -> Output {
    let settings = data_root.join("desktop-settings.toml");
    std::fs::write(&settings, "# kept\n[explorer]\nprotected_paths = []\n")
        .expect("a file that declares a value");

    let mut command = Command::new(env!("CARGO_BIN_EXE_hylla-app"));
    command
        .env_remove("RUST_LOG")
        .env("HYLLA_DATA_DIR", data_root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in dialog {
        command.env(key, value);
    }
    let mut child = command.spawn().expect("the built binary spawns");

    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match child.try_wait().expect("the child is waitable") {
            Some(_) => break,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the launch did not stop at the retired file within the deadline");
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    child
        .wait_with_output()
        .expect("the child's output is readable")
}

#[test]
fn a_retired_file_that_declares_a_value_stops_the_launch_naming_it() {
    let data_root = tempfile::tempdir().expect("a temp data root");
    let out = launch_over_a_declaring_file(
        data_root.path(),
        &[("HYLLA_DESKTOP__REFUSAL_DIALOG", Path::new("none"))],
    );
    let settings = data_root.path().join("desktop-settings.toml");
    let stderr = String::from_utf8(out.stderr).expect("stderr is utf-8");
    let written = std::fs::read_to_string(data_root.path().join("desktop-settings-refusal.txt"))
        .unwrap_or_default();

    let command = format!(
        "explorer.protected_paths\n  HYLLA_DATA_DIR='{}' hylla settings set explorer \
         '{{\"protected_paths\":[]}}'",
        data_root.path().display()
    );
    assert_eq!(
        (
            out.status.code(),
            stderr.contains(settings.to_str().expect("utf-8")),
            stderr.contains(&command),
            !written.is_empty() && stderr.starts_with(&written),
        ),
        (Some(1), true, true, true),
        "stderr: {stderr}"
    );
}

/// The dialog is the only channel a Finder launch sees, so it must carry the
/// refusal stderr carries; `record` witnesses the call without showing UI.
#[test]
fn the_refusal_dialog_is_shown_the_refusal_text() {
    let data_root = tempfile::tempdir().expect("a temp data root");
    let record = tempfile::tempdir().expect("a temp record dir");
    let record_file = record.path().join("dialog.txt");
    let out = launch_over_a_declaring_file(
        data_root.path(),
        &[
            ("HYLLA_DESKTOP__REFUSAL_DIALOG", Path::new("record")),
            ("HYLLA_DESKTOP__REFUSAL_DIALOG_RECORD", &record_file),
        ],
    );
    let stderr = String::from_utf8(out.stderr).expect("stderr is utf-8");
    let written = std::fs::read_to_string(data_root.path().join("desktop-settings-refusal.txt"))
        .unwrap_or_default();
    let shown = std::fs::read_to_string(&record_file).unwrap_or_default();

    assert_eq!(
        (
            out.status.code(),
            !shown.is_empty(),
            shown == written,
            stderr.starts_with(&shown),
            shown.contains("hylla settings set explorer"),
        ),
        (Some(1), true, true, true, true),
        "dialog: {shown:?}\nstderr: {stderr}"
    );
}
