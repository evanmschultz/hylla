//! TWO `hylla serve` PROCESSES ON ONE DATA DIR MUST NOT BREAK EACH OTHER'S GDD EDITS.
//!
//! With no `gdd.wal_dir` declared, every serve on a data dir resolves the one `<data_dir>/gdd-wal`
//! root, and startup recovery reads every intent it replays as a crash. A server that starts while
//! another is mid-edit must leave that live edit alone: an agent session's server, a policy probe
//! and the desktop app all start servers on one data dir.
//!
//! The oracle: one serve makes many create_file edits while other serves start and stop on the
//! same data dir. Every edit must land, and every other serve must start cleanly.

use std::io::Write;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

const ARTIFACT: &str = "github.com/hylla-io/gdd-wal-shared";
const EDITS: usize = 200;
const STARTERS: usize = 4;

use crate::settings_rows;

/// A data root with NO `gdd` row, so every serve shares the default log; returns the root.
fn write_config(dir: &Path) -> String {
    let data_dir = dir.join("state");
    settings_rows::declare_serve(
        &data_dir,
        ":memory:",
        settings_rows::UNREACHABLE_EMBED_BASE_URL,
    );
    data_dir.to_str().expect("utf8 data root").to_string()
}

fn run_cli(config: &str, cwd: &Path, args: &[&str]) {
    let out = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"))
        .env("HYLLA_DATA_DIR", config)
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("spawn hylla");
    assert!(
        out.status.success(),
        "hylla {args:?} failed: stderr={:?}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The `artifact_roots` row an ingest would write.
fn record_artifact_root(settings: &Path, repo: &Path) {
    let settings = camino::Utf8Path::new(settings.to_str().expect("utf8 settings"));
    let root = camino::Utf8PathBuf::from_path_buf(std::fs::canonicalize(repo).expect("repo"))
        .expect("utf8 repo");
    tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(async {
            hylla_settings::SettingsDb::open(settings)
                .await
                .expect("open settings.db")
                .artifact_root_set(ARTIFACT, "main", &root)
                .await
                .expect("record artifact root");
        });
}

fn initialize() -> Value {
    json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-11-25",
        "capabilities": {},
        "clientInfo": {"name": "gdd-wal-shared", "version": "0.1.0"},
    }})
}

/// One serve session: handshake, then `EDITS` create_file legs; stdin closes only once every edit
/// has answered, so none is cut off by EOF. Returns every response to an edit.
fn many_edits(config: &str, cwd: &Path) -> (Vec<Value>, String) {
    use std::io::BufRead;

    let mut child = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"))
        .env("HYLLA_DATA_DIR", config)
        .arg("serve")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the editing serve");
    // Read as it comes: a serve that fills an unread stderr pipe stops at its
    // next log line, and its edits never answer.
    let stderr = {
        use std::io::Read;
        let mut pipe = child.stderr.take().expect("child stderr");
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            pipe.read_to_end(&mut bytes).expect("read serve stderr");
            String::from_utf8_lossy(&bytes).into_owned()
        })
    };
    let mut stdin = child.stdin.take().expect("child stdin");
    {
        writeln!(stdin, "{}", initialize()).expect("write");
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
        )
        .expect("write");
        for i in 0..EDITS {
            let call = json!({"jsonrpc": "2.0", "id": 100 + i, "method": "tools/call", "params": {
                "name": "hylla_graph_edit",
                "arguments": {
                    "artifact_id": ARTIFACT,
                    "branch": "main",
                    "leg": "create_file",
                    "path": format!("notes-{i}.md"),
                    "content": format!("# Note {i}\n\nbody {i}\n"),
                },
            }});
            writeln!(stdin, "{call}").expect("write");
        }
        stdin.flush().expect("flush");
    }
    let mut edits = Vec::new();
    let stdout = std::io::BufReader::new(child.stdout.take().expect("child stdout"));
    for line in stdout.lines() {
        let line = line.expect("read serve stdout");
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if value
            .get("id")
            .and_then(Value::as_u64)
            .is_some_and(|id| id >= 100)
        {
            edits.push(value);
            if edits.len() == EDITS {
                break;
            }
        }
    }
    drop(stdin);
    child.wait().expect("wait for the editing serve");
    (edits, stderr.join().expect("the stderr reader"))
}

/// Which edit a response answers.
fn edit_index(response: &Value) -> usize {
    usize::try_from(response["id"].as_u64().expect("numeric id") - 100).expect("index")
}

fn failed(response: &Value) -> bool {
    response.get("error").is_some() || response["result"]["isError"] == json!(true)
}

/// Sets up a trusted repo and its artifact root; returns (tempdir, config, repo, cwd).
fn setup() -> (
    tempfile::TempDir,
    String,
    std::path::PathBuf,
    tempfile::TempDir,
) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let config = write_config(tmp.path());
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).expect("create repo dir");
    let cwd = tempfile::tempdir().expect("cwd tempdir");
    run_cli(
        &config,
        cwd.path(),
        &["trust", "add", repo.to_str().expect("utf8"), "--dir"],
    );
    record_artifact_root(&tmp.path().join("state/settings.db"), &repo);
    (tmp, config, repo, cwd)
}

/// Control: one serve alone lands every edit, so a failure below is caused by the other starts.
#[test]
fn one_serve_alone_lands_every_edit() {
    let (_tmp, config, repo, cwd) = setup();
    let (edits, stderr) = many_edits(&config, cwd.path());
    assert_eq!(edits.len(), EDITS, "every edit answered; stderr={stderr}");
    let bad: Vec<&Value> = edits.iter().filter(|r| failed(r)).collect();
    assert!(
        bad.is_empty(),
        "{} edits failed: {:?}",
        bad.len(),
        bad.first()
    );
    for i in 0..EDITS {
        assert!(repo.join(format!("notes-{i}.md")).is_file(), "notes-{i}.md");
    }
}

/// A serve that only starts (and so replays the shared log) and stops on EOF. Returns the stderr
/// of a start that failed.
fn start_and_stop(config: &str, cwd: &Path) -> Option<String> {
    let mut child = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"))
        .env("HYLLA_DATA_DIR", config)
        .arg("serve")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn a starting serve");
    {
        let mut stdin = child.stdin.take().expect("child stdin");
        writeln!(stdin, "{}", initialize()).expect("write");
        stdin.flush().expect("flush");
    }
    let output = child.wait_with_output().expect("wait for a starting serve");
    (!output.status.success()).then(|| String::from_utf8_lossy(&output.stderr).into_owned())
}

/// Each serve's own log directory under the shared root.
fn session_dirs(config_dir: &Path) -> Vec<std::path::PathBuf> {
    let root = config_dir.join("state/gdd-wal");
    let mut dirs: Vec<_> = match std::fs::read_dir(&root) {
        Ok(entries) => entries
            .map(|e| e.expect("read gdd-wal entry").path())
            .filter(|p| p.is_dir())
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => panic!("read {root:?}: {e}"),
    };
    dirs.sort();
    dirs
}

/// A serve killed outright leaves its log behind; the next serve to start replays and removes it,
/// and leaves a live serve's log where it is.
#[test]
fn a_killed_serves_log_is_taken_by_the_next_start_and_a_live_ones_is_not() {
    use std::io::BufRead;

    let (tmp, config, _repo, cwd) = setup();
    let spawn = || {
        let mut child = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"))
            .env("HYLLA_DATA_DIR", &config)
            .arg("serve")
            .current_dir(cwd.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn serve");
        let mut stdin = child.stdin.take().expect("child stdin");
        writeln!(stdin, "{}", initialize()).expect("write");
        stdin.flush().expect("flush");
        // The handshake answers only once startup, and so the claim, is done.
        let mut stdout = std::io::BufReader::new(child.stdout.take().expect("child stdout"));
        let mut line = String::new();
        stdout.read_line(&mut line).expect("read handshake");
        assert!(line.contains("\"id\":1"), "handshake answered: {line}");
        (child, stdin, stdout)
    };

    let (mut killed, _killed_in, _killed_out) = spawn();
    let killed_dirs = session_dirs(tmp.path());
    assert_eq!(
        killed_dirs.len(),
        1,
        "precondition: one log: {killed_dirs:?}"
    );
    let (mut live, live_in, _live_out) = spawn();
    let both = session_dirs(tmp.path());
    assert_eq!(both.len(), 2, "precondition: one log per serve: {both:?}");
    let live_dir = both
        .iter()
        .find(|d| **d != killed_dirs[0])
        .expect("the live serve's log")
        .clone();
    killed.kill().expect("SIGKILL the first serve");
    killed.wait().expect("reap the killed serve");

    assert_eq!(
        start_and_stop(&config, cwd.path()),
        None,
        "the next serve starts cleanly"
    );
    let after = session_dirs(tmp.path());
    assert!(
        !killed_dirs[0].exists(),
        "the killed serve's log is replayed and removed: {after:?}"
    );
    assert!(live_dir.is_dir(), "the live serve's log stays: {after:?}");

    drop(live_in);
    assert!(live.wait().expect("the live serve exits on EOF").success());
}

/// Servers starting on the same data dir never undo or strand a live server's edits, and never
/// fail to start because of them.
#[test]
fn a_serve_starting_on_a_shared_data_dir_leaves_a_live_serves_edits_alone() {
    let (_tmp, config, repo, cwd) = setup();

    let done = Arc::new(AtomicBool::new(false));
    let starters: Vec<_> = (0..STARTERS)
        .map(|_| {
            let (config, cwd, done) = (config.clone(), cwd.path().to_path_buf(), done.clone());
            std::thread::spawn(move || {
                let mut failures = Vec::new();
                let mut starts = 0usize;
                while !done.load(Ordering::SeqCst) {
                    starts += 1;
                    failures.extend(start_and_stop(&config, &cwd));
                }
                (starts, failures)
            })
        })
        .collect();

    let (edits, editor_stderr) = many_edits(&config, cwd.path());
    done.store(true, Ordering::SeqCst);
    let mut starts = 0usize;
    let mut start_failures = Vec::new();
    for starter in starters {
        let (n, failures) = starter.join().expect("starter thread");
        starts += n;
        start_failures.extend(failures);
    }

    assert!(starts > 0, "precondition: no other serve started meanwhile");
    assert_eq!(
        edits.len(),
        EDITS,
        "precondition: every edit answered; stderr={editor_stderr}"
    );
    let on_disk = |r: &Value| repo.join(format!("notes-{}.md", edit_index(r))).is_file();
    let failed_edits: Vec<&Value> = edits.iter().filter(|r| failed(r)).collect();
    // An edit reported as landed whose file is gone: another serve undid it.
    let lost = edits.iter().filter(|r| !failed(r) && !on_disk(r)).count();
    // An edit reported as failed whose file is there: the caller is told nothing changed.
    let landed_anyway = failed_edits.iter().filter(|r| on_disk(r)).count();
    assert!(
        failed_edits.is_empty() && lost == 0 && start_failures.is_empty(),
        "{} of {EDITS} edits failed ({landed_anyway} of those still wrote their file), \
         {lost} reported landed but are gone, {} of {starts} other serves failed to start.\n\
         first failed edit: {:?}\nfirst failed start: {:?}",
        failed_edits.len(),
        start_failures.len(),
        failed_edits.first(),
        start_failures.first(),
    );
}
