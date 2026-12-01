//! The app carries the CLI (DL-403 item 3): the app binary linked onto PATH as `hylla` is the
//! whole `hylla` command, and opens no window. Driven through a real link to the real binary, as
//! "Install hylla command" makes it.
#![cfg(unix)]

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const APP: &str = env!("CARGO_BIN_EXE_hylla-app");

/// Runs `program args` with a throwaway home and data dir, killing it if it outlives the
/// deadline: an app that failed to dispatch opens a window and never exits, and that must fail
/// the test rather than hang it, and must not open anyone's real data while it runs.
fn run(program: &std::path::Path, args: &[&str]) -> (bool, String) {
    let sandbox = tempfile::tempdir().expect("tempdir");
    let mut child = Command::new(program)
        .args(args)
        .env("HOME", sandbox.path())
        .env("HYLLA_DATA_DIR", sandbox.path().join("data"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the linked binary");
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(status) = child.try_wait().expect("poll the child") {
            let out = child.wait_with_output().expect("collect output");
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            return (status.success(), text);
        }
        if Instant::now() > deadline {
            let _ = child.kill(); // WHY: the timeout below is the verdict; a kill error adds nothing.
            let _ = child.wait();
            panic!(
                "{} {args:?} did not exit: it ran as the app, not the CLI",
                program.display()
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_app_binary_linked_as_hylla_is_the_cli() {
    let dir = tempfile::tempdir().expect("tempdir");
    let link = dir.path().join(hylla_cli::host::COMMAND_NAME);
    std::os::unix::fs::symlink(APP, &link).expect("link the app binary as hylla");

    let (ok, version) = run(&link, &["--version"]);
    assert!(ok, "{version}");
    assert!(version.starts_with("hylla "), "{version}");

    // A subcommand only the full CLI has, so this is not `serve` alone answering.
    let (ok, help) = run(&link, &["ingest", "--help"]);
    assert!(ok, "{help}");
    assert!(help.contains("Usage: hylla ingest"), "{help}");
}
