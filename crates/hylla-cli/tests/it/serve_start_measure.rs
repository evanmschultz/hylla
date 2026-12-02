//! Measures how long the real `hylla serve` takes to answer an MCP client's
//! `initialize` and then `tools/list`. A workflow run probes its upstream under
//! a fixed ceiling per reply, and on a busy machine a start outran it.
//!
//! Each start prints one `SERVESTART` line, then every stderr line it wrote as
//! a `SERVESTART_STDERR` line with the time it arrived. `built_ms` is when the
//! serve logged that its server was built, so it splits the start from the
//! handshake. Opt-in: it measures and bounds nothing.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Barrier, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

use serde_json::{Value, json};

use crate::settings_rows;

/// The line `hylla serve` logs once `build_server` is done, just before it reads its first
/// request.
const BUILT: &str = "hylla: serving MCP over stdio";

/// Each stderr line with the moment the drain read it.
type Stderr = Arc<Mutex<Vec<(Instant, String)>>>;

/// One start, as read from outside the process.
struct Start {
    case: &'static str,
    spawned: Instant,
    initialized: Instant,
    asked: Instant,
    listed: Instant,
    exit: Option<i32>,
    stderr: Vec<(Instant, String)>,
}

impl Start {
    fn since_spawn(&self, at: Instant) -> u128 {
        at.duration_since(self.spawned).as_millis()
    }

    fn print(&self) {
        let built = self
            .stderr
            .iter()
            .find(|(_, line)| line.contains(BUILT))
            .map_or_else(
                || "none".to_owned(),
                |(at, _)| self.since_spawn(*at).to_string(),
            );
        println!(
            "SERVESTART case={} initialize_ms={} tools_list_ms={} total_ms={} built_ms={built} exit={:?}",
            self.case,
            self.since_spawn(self.initialized),
            self.listed.duration_since(self.asked).as_millis(),
            self.since_spawn(self.listed),
            self.exit,
        );
        for (at, line) in &self.stderr {
            println!(
                "SERVESTART_STDERR case={} +{}ms {line}",
                self.case,
                self.since_spawn(*at)
            );
        }
    }
}

/// `line` without terminal colour codes, so a log line reads the same with or without them.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Calls `each` with every line `reader` gives, undecodable bytes rendered lossily, until EOF.
fn each_line(reader: impl Read, mut each: impl FnMut(String)) {
    let mut reader = BufReader::new(reader);
    let mut raw = Vec::new();
    loop {
        raw.clear();
        match reader.read_until(b'\n', &mut raw) {
            Ok(0) | Err(_) => return,
            Ok(_) => each(plain(String::from_utf8_lossy(&raw).trim_end())),
        }
    }
}

/// Both pipes drained, each line stamped as it arrives: an undrained pipe fills and stalls the
/// child, which would be measured as a slow start.
fn drain(child: &mut Child) -> (Receiver<(Instant, String)>, Stderr, [JoinHandle<()>; 2]) {
    let stdout = child.stdout.take().expect("child stdout");
    let stderr = child.stderr.take().expect("child stderr");
    let (tx, rx) = mpsc::channel();
    let stdout_reader = std::thread::spawn(move || {
        each_line(stdout, |line| {
            if !line.is_empty() {
                // A receiver that is gone has its answer already.
                let _ = tx.send((Instant::now(), line));
            }
        });
    });
    let sink: Stderr = Arc::default();
    let into = Arc::clone(&sink);
    let stderr_reader = std::thread::spawn(move || {
        each_line(stderr, |line| {
            let at = Instant::now();
            into.lock().expect("stderr sink").push((at, line));
        });
    });
    (rx, sink, [stdout_reader, stderr_reader])
}

fn stderr_text(stderr: &Stderr) -> String {
    let lines = stderr.lock().expect("stderr sink");
    lines
        .iter()
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn send(stdin: &mut ChildStdin, message: &Value, case: &str, stderr: &Stderr) {
    if let Err(e) = writeln!(stdin, "{message}").and_then(|()| stdin.flush()) {
        panic!(
            "{case}: hylla serve stopped reading stdin ({e})\n--- stderr ---\n{}",
            stderr_text(stderr)
        );
    }
}

/// When the reply to request `id` arrived. Bounded by the child's liveness alone: its stdout
/// closes when it exits, which ends the wait.
fn reply(replies: &Receiver<(Instant, String)>, id: u64, case: &str, stderr: &Stderr) -> Instant {
    loop {
        let Ok((at, line)) = replies.recv() else {
            panic!(
                "{case}: hylla serve closed stdout before answering request {id}\n--- stderr ---\n{}",
                stderr_text(stderr)
            );
        };
        let message: Value = serde_json::from_str(&line)
            .unwrap_or_else(|e| panic!("{case}: stdout line is not JSON-RPC ({e}): {line:?}"));
        if message.get("id") == Some(&json!(id)) {
            assert!(
                message.get("result").is_some(),
                "{case}: request {id} was not answered with a result: {message}\n--- stderr ---\n{}",
                stderr_text(stderr)
            );
            return at;
        }
    }
}

/// One `hylla serve` on `data_dir`, started as an MCP client starts it: `initialize` is written
/// the moment the process exists, and `tools/list` once it is answered. `together` holds the
/// spawn until every start sharing it is ready.
fn start(data_dir: &Path, cwd: &Path, case: &'static str, together: Option<&Barrier>) -> Start {
    // `info` prints the built line; a caller's own RUST_LOG adds more.
    let log = std::env::var("RUST_LOG").unwrap_or_else(|_| "info".to_owned());
    let mut command = settings_rows::hylla(data_dir);
    command
        .arg("serve")
        .current_dir(cwd)
        .env("RUST_LOG", log)
        .env("NO_COLOR", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(barrier) = together {
        barrier.wait();
    }
    let spawned = Instant::now();
    let mut child = command.spawn().expect("spawn hylla serve");
    let mut stdin = child.stdin.take().expect("child stdin");
    let (replies, stderr, readers) = drain(&mut child);

    let initialize = json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": format!("serve-start-{case}"), "version": "0.1.0"},
        },
    });
    send(&mut stdin, &initialize, case, &stderr);
    let initialized = reply(&replies, 1, case, &stderr);
    send(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        case,
        &stderr,
    );
    let asked = Instant::now();
    send(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
        case,
        &stderr,
    );
    let listed = reply(&replies, 2, case, &stderr);

    // EOF ends the session, as a client closing it does.
    drop(stdin);
    let status = child.wait().expect("reap hylla serve");
    for reader in readers {
        reader.join().expect("pipe drain");
    }
    let stderr = std::mem::take(&mut *stderr.lock().expect("stderr sink"));
    Start {
        case,
        spawned,
        initialized,
        asked,
        listed,
        exit: status.code(),
        stderr,
    }
}

/// A data folder with nothing in it yet: the first serve runs every migration and seed.
fn fresh(root: &Path, name: &str) -> std::path::PathBuf {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).expect("create the data folder");
    dir
}

#[test]
#[ignore = "measurement: run on demand; card slow-three-tests-time-out-under-allowed-load-2026-11-14"]
fn serve_start_times_to_initialize_and_tools_list() {
    // The first run of a newly built program file costs the OS seconds before any of its code
    // runs; paid here, so no start below carries it.
    hylla_test_support::warm_up(Path::new(env!("CARGO_BIN_EXE_hylla")), None);
    let root = tempfile::tempdir().expect("tempdir");

    let one = fresh(root.path(), "one");
    for case in ["a-first", "b-second", "c-third"] {
        start(&one, root.path(), case, None).print();
    }

    // Several agent sessions start at once on one data folder.
    let shared = fresh(root.path(), "shared");
    let together = Arc::new(Barrier::new(2));
    let starts: Vec<_> = ["d-together-1", "d-together-2"]
        .into_iter()
        .map(|case| {
            let (data_dir, cwd) = (shared.clone(), root.path().to_path_buf());
            let together = Arc::clone(&together);
            std::thread::spawn(move || start(&data_dir, &cwd, case, Some(together.as_ref())))
        })
        .collect();
    for handle in starts {
        handle.join().expect("a together start answered").print();
    }
}
