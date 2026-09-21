//! The refusal is a PROCESS behaviour — delivery, the stderr line and the
//! non-zero exit all live in `run`'s call site, and a library test of the
//! writer helper can see none of them.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A windowless launch leaves the file as the only readable trace, so the path
/// the operator is told about must actually hold the refusal.
#[test]
fn a_refused_log_declaration_exits_one_and_leaves_the_named_file() {
    let data_root = tempfile::tempdir().expect("a temp data root");
    // `HYLLA_DATA_DIR` is the root verbatim, never `-dev`-suffixed, so the
    // refusal lands exactly here.
    let refusal_file = data_root.path().join("log-refusal.txt");

    // NO VALID-DECLARATION CONTROL, and no second spawn on the blank `" , "`
    // declaration: both continue past the refusal into `Builder::run` and open
    // a window on whoever is running the suite. The single arm is the seam —
    // the refusal exits before `Builder`, which is why this spawn is safe.
    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla-app"))
        .env("RUST_LOG", "hylla_llm::guard=offf")
        .env("HYLLA_DATA_DIR", data_root.path())
        // Nobody is at the suite to dismiss a native dialog.
        .env("HYLLA_DESKTOP__REFUSAL_DIALOG", "none")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the built binary spawns");

    // Bounded: a regression reaching `Builder::run` would otherwise hang the
    // suite behind a window instead of failing.
    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        match child.try_wait().expect("the child is waitable") {
            Some(status) => break status,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the launch did not exit at the refusal within the deadline");
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    };

    assert_eq!(
        status.code(),
        Some(1),
        "the refusal did not exit 1, so a launcher cannot tell a typo from a crash"
    );

    let out = child
        .wait_with_output()
        .expect("the child's output is readable");
    let stderr = String::from_utf8(out.stderr).expect("stderr is utf-8");
    let written = std::fs::read_to_string(&refusal_file).expect("the refusal file is readable");

    assert!(
        written.contains("hylla_llm::guard=offf"),
        "the file does not name the refused declaration, so it tells the operator nothing: {written:?}"
    );
    assert_eq!(
        stderr,
        format!(
            "{written}\nrefusal written to {}\n",
            refusal_file.display()
        ),
        "stderr and the file disagree, so the operator is sent to the wrong place or shown a different error"
    );
}
