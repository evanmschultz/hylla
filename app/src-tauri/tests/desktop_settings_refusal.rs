//! Stopping the launch is a PROCESS behaviour: the exit status and the stderr
//! line live in `run`, where no library test can see them.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Only a refusal is safe to spawn: a launch that got past it would open a
/// window on whoever runs the suite.
#[test]
fn an_invalid_desktop_settings_file_stops_the_launch_naming_the_file() {
    let data_root = tempfile::tempdir().expect("a temp data root");
    let settings = data_root.path().join("desktop-settings.toml");
    std::fs::write(&settings, "[remote_terminal\nbind = ").expect("a malformed file");

    let mut child = Command::new(env!("CARGO_BIN_EXE_terax"))
        .env_remove("RUST_LOG")
        .env("HYLLA_DATA_DIR", data_root.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the built binary spawns");

    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        match child.try_wait().expect("the child is waitable") {
            Some(status) => break status,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the launch did not stop at the invalid file within the deadline");
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    let out = child
        .wait_with_output()
        .expect("the child's output is readable");
    let stderr = String::from_utf8(out.stderr).expect("stderr is utf-8");
    let written = std::fs::read_to_string(data_root.path().join("desktop-settings-refusal.txt"))
        .unwrap_or_default();

    assert_eq!(
        (
            status.code(),
            stderr.contains(settings.to_str().expect("utf-8")),
            stderr.contains("failed to parse TOML"),
            !written.is_empty() && stderr.starts_with(&written),
        ),
        (Some(1), true, true, true),
        "stderr: {stderr}"
    );
}
