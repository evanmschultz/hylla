//! The mutant memory watchdog's controls and fail-closed rules, run against
//! the two binaries of this crate with synthetic memory workloads, so no test
//! here can itself run the machine out of memory. The watchdog is macOS-only.
#![cfg(target_os = "macos")]

use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

const MIB: u64 = 1024 * 1024;

fn watchdog() -> &'static str {
    env!("CARGO_BIN_EXE_hylla-mutant-watch")
}

fn burner() -> &'static str {
    env!("CARGO_BIN_EXE_hylla-mem-burn")
}

fn scratch() -> tempfile::TempDir {
    tempfile::tempdir().expect("temp scratch root")
}

fn write_guards(root: &Path, body: &str) {
    std::fs::write(root.join(xtask::mutant_watch::CAP_GUARDS_FILE), body)
        .expect("write the cap file");
}

/// One live watch: the watchdog process and threads draining its pipes into
/// bounded receivers, so a child that never exits cannot hang a test.
struct Watch {
    child: Child,
    stdout: Receiver<String>,
    stderr: Receiver<String>,
}

fn drain<R: std::io::Read + Send + 'static>(out: R) -> Receiver<String> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines() {
            if tx.send(line.unwrap_or_default()).is_err() {
                return;
            }
        }
    });
    rx
}

fn start(scratch: &Path, args: &[&str]) -> Watch {
    let mut child = Command::new(watchdog())
        .args(args)
        .env("CASCADE_SCRATCH_ROOT", scratch)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the watchdog");
    let stdout = drain(child.stdout.take().expect("stdout"));
    let stderr = drain(child.stderr.take().expect("stderr"));
    Watch {
        child,
        stdout,
        stderr,
    }
}

fn line_within(rx: &Receiver<String>, needle: &str, within: Duration) -> String {
    let deadline = Instant::now() + within;
    loop {
        let left = deadline
            .checked_duration_since(Instant::now())
            .unwrap_or(Duration::ZERO);
        match rx.recv_timeout(left) {
            Ok(line) => {
                if line.contains(needle) {
                    return line;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                panic!("no line naming {needle} within {within:?}");
            }
            Err(RecvTimeoutError::Disconnected) => {
                panic!("the pipe closed before a line naming {needle}");
            }
        }
    }
}

fn exit_code(child: &mut Child, within: Duration) -> i32 {
    let deadline = Instant::now() + within;
    loop {
        match child.try_wait().expect("try_wait refused") {
            Some(status) => return status.code().unwrap_or(-1),
            None if Instant::now() >= deadline => panic!("the watchdog did not exit in time"),
            None => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// The checked operand for any test signal; a pid with no valid target is
/// never signalled.
fn target(pid: u32) -> libc::pid_t {
    xtask::mutant_watch::signal_target(pid)
        .unwrap_or_else(|| panic!("pid {pid} is not a valid signal target; nothing signalled"))
        .get()
}

fn alive(pid: u32) -> bool {
    // SAFETY: `kill` with signal 0 is a plain liveness probe of one process.
    unsafe { libc::kill(target(pid), 0) == 0 }
}

/// Whether `pid` is gone within `within`. `alive` counts a zombie as alive
/// (`kill(pid, 0)` succeeds on one), and a killed pid whose parent died with
/// it lingers as a zombie until launchd reaps it, so a killed pid is polled
/// rather than read once. Launchd reaps within moments; the deadline is
/// generous so a loaded machine cannot fail a correct kill.
fn gone_within(pid: u32, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while alive(pid) {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    true
}

fn kill_quietly(pid: u32) {
    // SAFETY: a plain kill to one pid the test itself recorded.
    unsafe { libc::kill(target(pid), libc::SIGKILL) };
}

/// The whole token after `marker` in `line`.
fn token_after(line: &str, marker: &str) -> Option<u32> {
    line.split_once(marker)?
        .1
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// Everything the pipe still holds once every writer is gone.
fn drain_rest(rx: &Receiver<String>) -> String {
    let mut text = String::new();
    loop {
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(line) => {
                text.push_str(&line);
                text.push('\n');
            }
            Err(RecvTimeoutError::Timeout) => break,
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    text
}

/// CONTROL (a): a runaway tree — a process that `setsid`s a burning child of
/// its own — is killed whole and reported as a memory cap.
#[test]
fn a_runaway_tree_is_killed_and_named_memory_cap() {
    let root = scratch();
    write_guards(root.path(), r#"{"mutants_memory_cap_bytes": 100663296}"#); // 96 MiB
    let mut watch = start(
        root.path(),
        &[
            "run",
            "--",
            burner(),
            "spawn",
            "--child-mib",
            "64",
            "--step-ms",
            "50",
            "--setsid-child",
        ],
    );
    let parent_line = line_within(&watch.stdout, "parent ", Duration::from_secs(30));
    let parent = token_after(&parent_line, "parent ").expect("the burn named its parent pid");
    let child = token_after(&parent_line, "child ").expect("the burn named its child pid");
    let cap_line = line_within(&watch.stderr, "MEMORY CAP", Duration::from_secs(30));
    let code = exit_code(&mut watch.child, Duration::from_secs(30));
    // The evidence is read before any cleanup: both counted pids are gone.
    assert!(
        gone_within(parent, Duration::from_secs(10)),
        "burn parent {parent} survived the cap kill"
    );
    assert!(
        gone_within(child, Duration::from_secs(10)),
        "setsid burn child {child} survived the cap kill"
    );
    // The watchdog is reaped, so its pid is no longer the test's to signal.
    // The held child's own kill signals nothing once the exit was read.
    let _ = watch.child.kill();
    assert_eq!(
        code, 90,
        "a cap kill exits the cap code, with line: {cap_line}"
    );
    let stderr = drain_rest(&watch.stderr);
    assert!(
        stderr.contains("peak tree footprint"),
        "the cap report names the peak the tree reached: {stderr}"
    );
}

/// CONTROL (b): a real-but-bounded workload under the same cap passes with no
/// kill, and the report names the peak it saw.
#[test]
fn a_bounded_run_under_the_cap_passes_and_names_its_peak() {
    let root = scratch();
    write_guards(root.path(), r#"{"mutants_memory_cap_bytes": 268435456}"#); // 256 MiB
    let mut watch = start(
        root.path(),
        &["run", "--", burner(), "hold", "--mib", "128", "--secs", "2"],
    );
    let code = exit_code(&mut watch.child, Duration::from_secs(30));
    assert_eq!(code, 0, "a run under the cap passes untouched");
    let stderr = drain_rest(&watch.stderr);
    assert!(
        !stderr.contains("MEMORY CAP"),
        "no cap kill was reported: {stderr}"
    );
    let peak_line = stderr
        .lines()
        .find(|l| l.contains("peak tree footprint"))
        .expect("the run names the peak it saw")
        .to_owned();
    let numbers: Vec<u64> = peak_line
        .replace("bytes", " ")
        .split_whitespace()
        .filter_map(|word| word.parse::<u64>().ok())
        .collect();
    assert!(
        numbers.len() >= 2,
        "the peak line names the peak and the cap: {peak_line}"
    );
    let (peak, cap) = (numbers[0], numbers[1]);
    assert!(
        peak >= 128 * MIB,
        "the peak saw the held memory: {peak_line}"
    );
    assert!(
        peak < cap,
        "the peak stayed under the declared cap: {peak_line}"
    );
    assert_eq!(cap, 268435456, "the cap is the declared one: {peak_line}");
}

/// The cap is the guards file's declared value; a scratch root that does not
/// declare one — no file, no key, or no scratch root at all — uses the ruled
/// default of 4 GiB.
#[test]
fn the_cap_is_the_declared_value_and_defaults_to_4_gib_when_unset() {
    let declared = scratch();
    write_guards(
        declared.path(),
        r#"{"mutants_memory_cap_bytes": 268435456}"#,
    );
    let mut watch = start(
        declared.path(),
        &["run", "--", burner(), "hold", "--mib", "8", "--secs", "1"],
    );
    let code = exit_code(&mut watch.child, Duration::from_secs(30));
    assert_eq!(code, 0);
    let stderr = drain_rest(&watch.stderr);
    assert!(
        stderr.contains("(cap 268435456 bytes)"),
        "the cap is the declared value: {stderr}"
    );

    let no_key = scratch();
    write_guards(no_key.path(), r#"{"app_memory_limit_bytes": 17179869184}"#);
    let mut watch = start(
        no_key.path(),
        &["run", "--", burner(), "hold", "--mib", "8", "--secs", "1"],
    );
    let code = exit_code(&mut watch.child, Duration::from_secs(30));
    assert_eq!(code, 0);
    let stderr = drain_rest(&watch.stderr);
    assert!(
        stderr.contains("(cap 4294967296 bytes)"),
        "a guards file without the key uses the ruled 4 GiB default: {stderr}"
    );

    let mut child = Command::new(watchdog())
        .args(["run", "--", burner(), "hold", "--mib", "8", "--secs", "1"])
        .env_remove("CASCADE_SCRATCH_ROOT")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the watchdog without a scratch root");
    let code = exit_code(&mut child, Duration::from_secs(30));
    assert_eq!(code, 0, "a run with no declared scratch root still passes");
}

/// A guards file that cannot be read fails closed: nothing starts, and the
/// refusal is named.
#[test]
fn a_malformed_guards_file_refuses_before_anything_starts() {
    let root = scratch();
    write_guards(root.path(), "this is not json");
    let mut watch = start(
        root.path(),
        &["run", "--", burner(), "hold", "--mib", "8", "--secs", "1"],
    );
    let code = exit_code(&mut watch.child, Duration::from_secs(30));
    assert_eq!(code, 3, "a broken guards file refuses");
    let stderr = drain_rest(&watch.stderr);
    assert!(
        stderr.contains("not readable JSON"),
        "the refusal names the unreadable file: {stderr}"
    );
    assert!(
        !stderr.contains("hylla-mem-burn:"),
        "nothing was started: {stderr}"
    );
}

/// FAIL CLOSED: a watchdog that dies does not leave its run running unwatched.
#[test]
fn a_dead_watchdog_stops_the_run_it_was_watching() {
    let root = scratch();
    write_guards(root.path(), r#"{"mutants_memory_cap_bytes": 100663296}"#);
    let watch = start(
        root.path(),
        &[
            "run",
            "--",
            burner(),
            "hold",
            "--mib",
            "16",
            "--secs",
            "600",
        ],
    );
    let hold_line = line_within(&watch.stdout, "holding 16 MiB", Duration::from_secs(30));
    let child_pid = token_after(&hold_line, "pid ").expect("the burn named its pid");
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        alive(watch.child.id()),
        "the control: the watchdog is running"
    );
    // The sentinel's one job fires here: the watchdog is killed outright.
    kill_quietly(watch.child.id());
    let deadline = Instant::now() + Duration::from_secs(10);
    while alive(child_pid) {
        assert!(
            Instant::now() < deadline,
            "the watched run kept going after its watchdog died"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// In proxy mode a cap kill holds the phase open instead of exiting, so
/// cargo-mutants' own timeout — not this process's exit code — ends the run:
/// the outcome is Timeout, never Caught and never a pass.
#[test]
fn a_cap_kill_in_proxy_mode_holds_the_phase_open_for_the_runners_timeout() {
    let root = scratch();
    write_guards(root.path(), r#"{"mutants_memory_cap_bytes": 100663296}"#); // 96 MiB
    let fake = fake_cargo_dir();
    let mut proxy_run = Command::new(watchdog())
        .args(["test", "--workspace", "--bar"])
        .env("CASCADE_SCRATCH_ROOT", root.path())
        // The fake cargo is the `cargo` this run finds first on PATH.
        .env(
            "PATH",
            format!(
                "{}:{}",
                fake.display(),
                std::env::var("PATH").unwrap_or_default()
            ),
        )
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the proxy watchdog");
    let stdout = drain(proxy_run.stdout.take().expect("stdout"));
    let stderr = drain(proxy_run.stderr.take().expect("stderr"));
    let burn_line = line_within(&stdout, "burn-pid ", Duration::from_secs(30));
    let burn_pid = token_after(&burn_line, "burn-pid ").expect("the fake cargo named the burn pid");
    let cap_line = line_within(&stderr, "MEMORY CAP", Duration::from_secs(30));
    // The tree is dead; the phase is not.
    assert!(
        gone_within(burn_pid, Duration::from_secs(10)),
        "the watched tree was killed: {cap_line}"
    );
    std::thread::sleep(Duration::from_millis(1500));
    match proxy_run.try_wait().expect("try_wait refused") {
        None => {} // still running: the hold is the point
        Some(status) => panic!(
            "a cap kill must not end the phase with an exit code (got {status:?}): it would read as caught or as a pass"
        ),
    }
    kill_quietly(proxy_run.id());
    let _ = proxy_run.wait();
}

/// Build and check phases are exec'd straight through: same argv, no
/// watchdog output, no watch.
#[test]
fn non_test_phases_pass_straight_through() {
    let fake = fake_cargo_dir();
    let log = std::env::temp_dir().join(format!(
        "fake-cargo-log-{}-{}",
        std::process::id(),
        NEXT_ID.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_file(&log);
    for phase in [
        vec!["check", "--workspace"],
        vec!["test", "--no-run", "--workspace"],
        vec!["locate-project", "--workspace"],
        vec!["metadata", "--format", "1"],
    ] {
        let mut proxy_run = Command::new(watchdog())
            .args(&phase)
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    fake.display(),
                    std::env::var("PATH").unwrap_or_default()
                ),
            )
            .env("FAKE_CARGO_LOG", &log)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start the proxy watchdog");
        let stderr = drain(proxy_run.stderr.take().expect("stderr"));
        let code = exit_code(&mut proxy_run, Duration::from_secs(30));
        assert_eq!(code, 0, "the phase passed through: {phase:?}");
        let stderr = drain_rest(&stderr);
        assert!(
            !stderr.contains("hylla-mutant-watch:"),
            "an unwatched phase prints no watchdog lines: {stderr}"
        );
    }
    let logged = std::fs::read_to_string(&log).expect("the fake cargo logged its argv");
    assert!(
        logged.contains("check --workspace")
            && logged.contains("test --no-run --workspace")
            && logged.contains("locate-project --workspace")
            && logged.contains("metadata --format 1"),
        "every phase reached the real cargo unchanged: {logged}"
    );
    let _ = std::fs::remove_file(&log);
}

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

/// A fake `cargo` that shadows the real one for the proxy tests: it logs its
/// argv, burns memory on a test phase, and exits cleanly on every other
/// phase (a `--no-run` build included).
fn fake_cargo_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hylla-mutant-watch-fake-{}-{}",
        std::process::id(),
        NEXT_ID.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).expect("create the fake cargo dir");
    let burner_path = burner();
    let script = dir.join("cargo");
    let burn = format!("{burner_path} burn --step-mib 64 --step-ms 50 &");
    let body = format!(
        "#!/bin/sh\necho \"$@\" >> \"${{FAKE_CARGO_LOG:-/dev/null}}\"\ncase \"$1\" in\n  test)\n    for a in \"$@\"; do\n      [ \"$a\" = \"--no-run\" ] && exit 0\n    done\n    {burn}\n    echo \"burn-pid $!\"\n    wait\n    ;;\n  *) exit 0 ;;\nesac\n"
    );
    std::fs::write(&script, body).expect("write the fake cargo");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
        .expect("make the fake cargo executable");
    dir
}
