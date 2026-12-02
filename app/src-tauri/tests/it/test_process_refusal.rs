//! A launch from inside a test run must refuse on stderr and its exit status, never in a dialog:
//! nobody is at a suite to dismiss one, and a stray launch would put it on the screen of whoever
//! runs the suite. Only the built binary shows which presentation the process chose.
//!
//! The launch declares no data root and no dialog mode, which is exactly the shape of a test that
//! forgot its data root. A native dialog blocks until someone dismisses it, so a prompt exit is
//! the observable that none was shown.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const NAMED_MARKER: &str = "HYLLA_TEST_NO_REAL_DATA_DIR";
const NEXTEST_MARKER: &str = "NEXTEST";

/// `(exit code, stderr)` of the app launched with `marker` as its only test-runner signal, under
/// a throwaway `HOME`, with `dialog` as its declared refusal dialog.
fn launch_marked(marker: &str, home: &Path, dialog: Option<&str>) -> (Option<i32>, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hylla-app"));
    if let Some(dialog) = dialog {
        command.env("HYLLA_DESKTOP__REFUSAL_DIALOG", dialog);
    } else {
        command.env_remove("HYLLA_DESKTOP__REFUSAL_DIALOG");
    }
    let mut child = command
        .env("HOME", home)
        .env_remove("HYLLA_DATA_DIR")
        .env_remove("XDG_DATA_HOME")
        .env_remove("RUST_LOG")
        .env_remove("HYLLA_DESKTOP__REFUSAL_DIALOG_RECORD")
        .env_remove(NAMED_MARKER)
        .env_remove(NEXTEST_MARKER)
        .env(marker, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the built binary spawns");

    // The refusal comes before the app is built; a launch still running here is waiting on a
    // dialog, and the kill is what takes it off the screen.
    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        match child.try_wait().expect("the child is waitable") {
            Some(status) => break status,
            None if Instant::now() >= deadline => {
                // WHY: the panic is the verdict; a kill or wait error adds nothing to it.
                let _ = child.kill();
                let _ = child.wait();
                panic!(
                    "under {marker} the launch did not exit at its refusal: a dialog is waiting"
                );
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    let out = child
        .wait_with_output()
        .expect("the child's output is readable");
    (
        status.code(),
        String::from_utf8(out.stderr).expect("stderr is utf-8"),
    )
}

#[test]
fn a_launch_marked_as_a_test_refuses_without_a_dialog_under_either_marker() {
    for marker in [NAMED_MARKER, NEXTEST_MARKER] {
        let home = tempfile::tempdir().expect("a throwaway home");
        let (code, stderr) = launch_marked(marker, home.path(), None);
        assert_eq!(
            (
                code,
                stderr.contains("refused to resolve the real platform data directory"),
                stderr.contains(&format!("({marker} is set)")),
                stderr.contains("panicked at"),
            ),
            (Some(1), true, true, false),
            "under {marker}, stderr: {stderr}"
        );
        // The refusal came before anything claimed the platform root under this home. The OS may
        // leave its own files here, so only Hylla's app id is looked for.
        let claimed: Vec<_> = walk(home.path())
            .into_iter()
            .filter(|p| p.to_string_lossy().contains("io.hylla.app"))
            .collect();
        assert!(
            claimed.is_empty(),
            "under {marker} the refused launch wrote {claimed:?}"
        );
    }
}

/// A declared `native` is refused in a test process, and that refusal's own fallback is not the
/// dialog it refused: both the launch refusal and the declaration's refusal reach stderr.
#[test]
fn a_declared_native_dialog_in_a_test_process_is_refused_without_a_dialog() {
    let home = tempfile::tempdir().expect("a throwaway home");
    let (code, stderr) = launch_marked(NEXTEST_MARKER, home.path(), Some("native"));
    assert_eq!(
        (
            code,
            stderr.contains("refused to resolve the real platform data directory"),
            stderr.contains("HYLLA_DESKTOP__REFUSAL_DIALOG=native is refused in a test process"),
        ),
        (Some(1), true, true),
        "stderr: {stderr}"
    );
}

/// Every file and directory beneath `root`.
fn walk(root: &Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).expect("read a dir under the throwaway home") {
            let path = entry.expect("a dir entry").path();
            if path.is_dir() {
                pending.push(path.clone());
            }
            found.push(path);
        }
    }
    found
}
