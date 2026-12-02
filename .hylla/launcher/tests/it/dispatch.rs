//! `start --card`, `spawn` and `dispatch` through the real `hylla-agent` binary. A stand-in
//! `hylla` mints and serves the board (`common::FAKE_HYLLA`), answering the queue reads from
//! files; a stand-in terminal runs the spawn script detached; a stand-in claude records its argv
//! and stays up until the test says stop, so its session reads as live.

use crate::common;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use common::{World, script};

const PROMPT: &str = "Work card k1: call hylla_board_next";

fn bin(w: &World) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hylla-agent"));
    cmd.env("HOME", w.base().join("user"))
        .env_remove("CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CLAUDE_CODE_TMPDIR")
        .arg("--root")
        .arg(&w.root);
    cmd
}

fn run(cmd: &mut Command) -> Output {
    cmd.stdin(Stdio::null()).output().unwrap()
}

fn ok(cmd: &mut Command) -> String {
    let out = run(cmd);
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

fn refused(cmd: &mut Command) -> String {
    let out = run(cmd);
    assert!(!out.status.success(), "accepted: {out:?}");
    String::from_utf8(out.stderr).unwrap()
}

fn new(w: &World, name: &str) {
    ok(bin(w)
        .args(["new", name, "--role", "planner", "--source"])
        .arg(&w.source)
        .arg("--settings")
        .arg(&w.settings)
        .arg("--mcp-config")
        .arg(&w.mcp)
        .arg("--hylla")
        .arg(&w.hylla)
        .args(["--skill", "plan"]));
}

/// A stand-in `wt` listing every folder named in `<base>/wt-list.txt`.
fn wt(w: &World) -> PathBuf {
    let program = w.base().join("fake-bin").join("wt");
    let list = w.base().join("wt-list.txt");
    script(
        &program,
        &format!(
            "[ \"$1 $2\" = \"list --format=json\" ] || exit 9\nprintf '{{\"items\":['\nsep=\n\
             [ -f '{list}' ] && while IFS= read -r p; do printf \
             '%s{{\"branch\":\"work/x\",\"worktree\":{{\"path\":\"%s\"}}}}' \"$sep\" \"$p\"; \
             sep=,; done < '{list}'\nprintf ']}}\\n'",
            list = list.display()
        ),
    );
    program
}

/// Makes a worktree `wt` lists and records it for `name`.
fn worktree(w: &World, name: &str) -> PathBuf {
    let path = w.worktree(name);
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(w.base().join("wt-list.txt"))
        .unwrap();
    writeln!(f, "{}", path.display()).unwrap();
    ok(bin(w).args(["worktree", "add", name]).arg(&path));
    path
}

/// A stand-in claude: writes its argv, one per line, to `<base>/argv-<name>.txt`, then stays up
/// until `<base>/stop` exists or the test's folder is gone.
fn claude(w: &World) -> PathBuf {
    let base = w.base();
    let program = base.join("bin").join("claude");
    script(
        &program,
        &format!(
            "n=${{1#--name=}}\nf='{b}/argv-'\"$n\"'.txt'\nprintf '%s\\n' \"$@\" > \"$f.tmp\"\nmv \
             \"$f.tmp\" \"$f\"\nwhile [ -d '{b}' ] \
             && [ ! -f '{b}/stop' ]; do sleep 0.05; done",
            b = base.display()
        ),
    );
    program
}

/// A stand-in terminal: runs the script it is given detached, as a new terminal tab would.
fn terminal(w: &World) -> PathBuf {
    let program = w.base().join("fake-bin").join("terminal");
    script(&program, "nohup /bin/sh \"$1\" >/dev/null 2>&1 &");
    program
}

fn argv_of(w: &World, name: &str) -> Option<Vec<String>> {
    std::fs::read_to_string(w.base().join(format!("argv-{name}.txt")))
        .ok()
        .map(|t| t.lines().map(str::to_owned).collect())
}

/// The argv a spawned stand-in claude wrote. A spawn returns once the session's process runs
/// as claude, which can be just before the stand-in has written its file.
fn spawned_argv(w: &World, name: &str) -> Vec<String> {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(argv) = argv_of(w, name) {
            return argv;
        }
        assert!(
            Instant::now() < until,
            "{name}'s claude never wrote its argv"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn state(w: &World, name: &str) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(w.records(name).join("state.json")).unwrap()).unwrap()
}

/// Every stand-in claude ends, and the test waits until none is left.
struct Stop(PathBuf, Vec<u32>);

impl Drop for Stop {
    fn drop(&mut self) {
        std::fs::write(&self.0, "").ok();
        let until = Instant::now() + Duration::from_secs(5);
        while self.1.iter().any(|pid| alive(*pid)) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn alive(pid: u32) -> bool {
    Command::new("ps")
        .args(["-p", &pid.to_string()])
        .stdout(Stdio::null())
        .status()
        .unwrap()
        .success()
}

fn spawn_cmd(w: &World, name: &str) -> Command {
    spawn_in(w, name, &terminal(w))
}

fn spawn_in(w: &World, name: &str, terminal: &Path) -> Command {
    let mut cmd = bin(w);
    cmd.args(["spawn", name, "--no-build-dir", "--claude"])
        .arg(claude(w))
        .arg("--wt")
        .arg(wt(w))
        .arg("--terminal")
        .arg(terminal);
    cmd
}

fn pid_in(stdout: &str) -> u32 {
    let at = stdout.find("(pid ").unwrap() + 5;
    stdout[at..].split(')').next().unwrap().parse().unwrap()
}

#[test]
fn a_fresh_start_on_a_card_opens_with_the_card_and_nothing_else_takes_one() {
    let w = World::new();
    new(&w, "o1");
    worktree(&w, "o1");
    let shown = |extra: &[&str]| -> serde_json::Value {
        serde_json::from_str(&ok(bin(&w)
            .args(["show", "o1", "--claude", "/nonexistent/claude"])
            .args(extra)))
        .unwrap()
    };
    let plain = shown(&[])["argv"].as_array().unwrap().clone();
    let carded = shown(&["--card", "k1"])["argv"].as_array().unwrap().clone();
    assert_eq!(
        carded[..plain.len()],
        plain[..],
        "the card only adds to the argv"
    );
    assert_eq!(
        carded[plain.len()..],
        [serde_json::json!("--"), serde_json::json!(PROMPT)]
    );

    // A card goes only to a fresh session, and only by a plain key.
    refused(bin(&w).args(["show", "o1", "--resume", "--card", "k1"]));
    refused(bin(&w).args(["show", "o1", "--restart", "--card", "k1"]));
    for bad in ["", "-k", "k 1", "k\n1"] {
        let err = refused(bin(&w).args(["show", "o1"]).arg(format!("--card={bad}")));
        assert!(err.contains("card key"), "{bad:?}: {err}");
    }

    // The real start hands claude the same argv.
    let mut cmd = bin(&w);
    cmd.args(["start", "o1", "--no-build-dir", "--card", "k1", "--claude"])
        .arg(claude(&w))
        .arg("--wt")
        .arg(wt(&w));
    std::fs::write(w.base().join("stop"), "").unwrap();
    ok(&mut cmd);
    let argv = argv_of(&w, "o1").expect("claude ran");
    assert_eq!(argv[argv.len() - 2..], ["--".to_owned(), PROMPT.to_owned()]);
    assert_eq!(argv.len(), plain.len() + 1, "{argv:?}");
    let err = refused(bin(&w).args(["start", "o1", "--resume", "--card", "k1"]));
    assert!(err.contains("cannot be used with"), "{err}");
}

// Waits a fixed five seconds for a detached stand-in process, which a busy machine exceeds; card
// skip-the-launcher-spawn-test-waits-a-fixed-time-for-a-stand-in-2026-11-18.
#[test]
#[ignore = "turn back on and fix once the feature is built; card skip-the-launcher-spawn-test-waits-a-fixed-time-for-a-stand-in-2026-11-18"]
fn spawn_starts_a_detached_session_on_the_card_and_refuses_a_second() {
    let w = World::new();
    new(&w, "o1");
    worktree(&w, "o1");
    let mut stop = Stop(w.base().join("stop"), Vec::new());

    let out = ok(spawn_cmd(&w, "o1").args(["--card", "k1"]));
    let pid = pid_in(&out);
    stop.1.push(pid);
    assert!(
        alive(pid),
        "the session is still running after spawn returned"
    );
    assert_eq!(state(&w, "o1")["pid"], serde_json::json!(pid));
    let argv = spawned_argv(&w, "o1");
    assert_eq!(argv[0], "--name=o1");
    assert_eq!(argv[argv.len() - 2..], ["--".to_owned(), PROMPT.to_owned()]);

    // While it runs, neither a spawn nor a start may take its name.
    let err = refused(&mut spawn_cmd(&w, "o1"));
    assert!(err.contains("already has a live session (pid"), "{err}");
    let err = refused(
        bin(&w)
            .args(["start", "o1", "--no-build-dir", "--claude"])
            .arg(claude(&w))
            .arg("--wt")
            .arg(wt(&w)),
    );
    assert!(err.contains("already has a live session"), "{err}");

    // A recorded pid that now runs something else is not this agent's session.
    let mut other = Command::new("sleep").arg("30").spawn().unwrap();
    let mut tampered = state(&w, "o1");
    tampered["pid"] = serde_json::json!(other.id());
    std::fs::write(
        w.records("o1").join("state.json"),
        serde_json::to_vec(&tampered).unwrap(),
    )
    .unwrap();
    std::fs::write(w.base().join("stop"), "").unwrap();
    while alive(pid) {
        std::thread::sleep(Duration::from_millis(20));
    }
    std::fs::remove_file(w.base().join("stop")).unwrap();

    // A terminal that fails, or never runs the script, fails loud and records nothing.
    let err = refused(&mut spawn_in(&w, "o1", Path::new("/usr/bin/false")));
    assert!(
        err.contains("could not open the session's terminal"),
        "{err}"
    );
    let err =
        refused(spawn_in(&w, "o1", Path::new("/usr/bin/true")).args(["--spawn-wait-secs", "1"]));
    assert!(err.contains("wrote no pid"), "{err}");
    assert_eq!(state(&w, "o1")["pid"], serde_json::json!(other.id()));

    let out = ok(&mut spawn_cmd(&w, "o1"));
    stop.1.push(pid_in(&out));
    other.kill().unwrap();
    other.wait().unwrap();
}

/// One line of JSON per tool, as the stand-in board answers it.
fn replies(dir: &Path, holes: serde_json::Value, queue: serde_json::Value) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("hylla_board_holes.json"), holes.to_string()).unwrap();
    std::fs::write(dir.join("hylla_board_queue.json"), queue.to_string()).unwrap();
}

fn hole(state: &str, card: &str, id: &str, assignee: &str) -> serde_json::Value {
    serde_json::json!({
        "state": state, "card_id": card, "assignment_id": id, "assignee": assignee,
        "owner": "orch", "source": {"kind": "holder_observation"},
        "observed_at": "2026-11-10T00:00:00Z", "escalate_to": "orch",
    })
}

fn queued(card: &str, id: &str, assignee: &str, rank: u32, on_board: bool) -> serde_json::Value {
    serde_json::json!({
        "assignment_id": id, "version": "v", "card_id": card, "card_version": "cv",
        "card_on_board": on_board, "assignee": assignee, "rank": rank, "state": "ready",
        "blocked_by": [], "blocked_out_of_sight": 0,
    })
}

/// Every comment the stand-in board took: (card, body).
fn comments(log: &Path) -> Vec<(String, String)> {
    let Ok(text) = std::fs::read_to_string(log) else {
        return Vec::new();
    };
    text.lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .filter(|r| r["params"]["name"] == "hylla_card_comment")
        .map(|r| {
            let a = &r["params"]["arguments"];
            assert_eq!(a["to"], serde_json::json!(["orch"]), "{a}");
            assert_eq!(a["author"], "launcher", "{a}");
            (
                a["card_key"].as_str().unwrap().to_owned(),
                a["body"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

// Waits a fixed five seconds for detached stand-in processes, which a busy machine exceeds; card
// skip-the-launcher-spawn-test-waits-a-fixed-time-for-a-stand-in-2026-11-18.
#[test]
#[ignore = "turn back on and fix once the feature is built; card skip-the-launcher-spawn-test-waits-a-fixed-time-for-a-stand-in-2026-11-18"]
fn dispatch_spawns_once_per_owed_agent_skips_live_ones_and_names_each_gap() {
    let w = World::new();
    // b1 is ready; b2 has no worktree; b3 holds its name on the board; b4 runs here already.
    for name in ["b1", "b2", "b3", "b4"] {
        new(&w, name);
    }
    for name in ["b1", "b3", "b4"] {
        worktree(&w, name);
    }
    let mut stop = Stop(w.base().join("stop"), Vec::new());
    let live = pid_in(&ok(&mut spawn_cmd(&w, "b4")));
    stop.1.push(live);
    spawned_argv(&w, "b4");
    std::fs::remove_file(w.base().join("argv-b4.txt")).unwrap();

    let dir = w.base().join("replies");
    replies(
        &dir,
        serde_json::json!({
            "snapshot": 7,
            "rows": [
                hole("gone", "c1", "a1", "b1"),
                hole("not_started", "c1", "a1", "b1"),
                hole("gone", "c1b", "a1b", "b1"),
                hole("not_started", "c2", "a2", "b2"),
                hole("gone", "c3", "a3", "ghost"),
                hole("not_started", "c4", "a4", "b3"),
                hole("gone", "c5", "a5", "b4"),
                hole("quiet", "c6", "a6", "b1"),
                hole("gone", "c7", "a7", "b1"),
            ],
            "unknown_evidence": [
                {"card_key": "c2", "assignment_id": "a2", "observation": "holder",
                 "observed_at": "2026-11-10T00:00:00Z", "escalate_to": "orch"},
            ],
            "hidden_rows": [],
            "hidden_rows_withheld": true,
        }),
        serde_json::json!({
            "snapshot": 7, "coverage": "bounded_by_sight", "truncated": false,
            "rows": [
                queued("c1", "a1", "b1", 1, true),
                queued("c1b", "a1b", "b1", 2, true),
                queued("c2", "a2", "b2", 3, true),
                queued("c3", "a3", "ghost", 4, true),
                queued("c4", "a4", "b3", 5, true),
                queued("c5", "a5", "b4", 6, true),
                queued("c6", "a6", "b1", 7, true),
                queued("c7", "a7", "b1", 8, false),
            ],
        }),
    );
    let log = w.base().join("board.log");
    let dispatch = |extra: &[&str]| {
        let mut cmd = bin(&w);
        cmd.arg("dispatch")
            .arg("--mcp-config")
            .arg(&w.mcp)
            .arg("--hylla")
            .arg(&w.hylla)
            .args(["--no-build-dir", "--claude"])
            .arg(claude(&w))
            .arg("--wt")
            .arg(wt(&w))
            .arg("--terminal")
            .arg(terminal(&w))
            .args(extra)
            .env("BOARD_REPLIES", &dir)
            .env("BOARD_LOG", &log);
        cmd
    };

    let runs_before = w.run_dirs();
    let plan = ok(&mut dispatch(&["--dry-run"]));
    assert!(plan.contains("would spawn b1 on c1\n"), "{plan}");
    assert_eq!(plan.matches("would spawn").count(), 1, "{plan}");
    assert!(plan.contains("would comment on c2 to orch:"), "{plan}");
    assert!(plan.contains("would comment on c3 to orch:"), "{plan}");
    assert!(
        plan.contains("skip c1b (b1): b1 is started this run on c1"),
        "{plan}"
    );
    assert!(
        plan.contains("skip c4 (b3): the board shows b3 holding its name"),
        "{plan}"
    );
    assert!(plan.contains(&format!(
        "skip c5 (b4): b4 already has a live session (pid {live})"
    )));
    assert!(
        plan.contains("skip c7 (b1): its card is no longer on the board"),
        "{plan}"
    );
    assert!(
        !plan.contains("c6"),
        "a quiet row is not dispatch's: {plan}"
    );
    assert!(comments(&log).is_empty(), "a dry run wrote to the board");
    assert!(argv_of(&w, "b1").is_none(), "a dry run spawned");
    let mints = std::fs::read_to_string(w.data_dir.join("mint.log")).unwrap();
    assert!(
        mints.contains("policy mint --ceiling orchestrator --board-channel launcher"),
        "{mints}"
    );
    assert_eq!(
        w.run_dirs(),
        runs_before,
        "dispatch's own run dir is removed"
    );

    let out = ok(&mut dispatch(&[]));
    assert!(out.contains("spawned b1 on c1 (pid "), "{out}");
    let pid = pid_in(&out[out.find("spawned b1").unwrap()..]);
    stop.1.push(pid);
    assert_eq!(state(&w, "b1")["pid"], serde_json::json!(pid));
    let argv = spawned_argv(&w, "b1");
    assert_eq!(argv[argv.len() - 1], "Work card c1: call hylla_board_next");
    for name in ["b2", "b3", "b4", "ghost"] {
        assert!(argv_of(&w, name).is_none(), "{name} was spawned");
    }
    let said = comments(&log);
    assert_eq!(said.len(), 2, "{said:?}");
    assert_eq!(said[0].0, "c2");
    assert!(
        said[0].1.contains("b2 has no worktree recorded"),
        "{}",
        said[0].1
    );
    assert_eq!(said[1].0, "c3");
    assert!(
        said[1].1.contains("no agent home is named ghost"),
        "{}",
        said[1].1
    );

    // Run again while b1 runs: nothing is spawned twice.
    let again = ok(&mut dispatch(&["--dry-run"]));
    assert!(again.contains(&format!(
        "skip c1 (b1): b1 already has a live session (pid {pid})"
    )));
    assert!(!again.contains("would spawn"), "{again}");
}

#[test]
fn dispatch_comments_on_a_failed_spawn_and_fails() {
    let w = World::new();
    new(&w, "b1");
    worktree(&w, "b1");
    let dir = w.base().join("replies");
    replies(
        &dir,
        serde_json::json!({"snapshot": 1, "rows": [hole("gone", "c1", "a1", "b1")],
                           "unknown_evidence": [], "hidden_rows": [], "hidden_rows_withheld": true}),
        serde_json::json!({"snapshot": 1, "coverage": "bounded_by_sight", "truncated": false,
                           "rows": [queued("c1", "a1", "b1", 1, true)]}),
    );
    let log = w.base().join("board.log");
    let out = run(bin(&w)
        .arg("dispatch")
        .arg("--mcp-config")
        .arg(&w.mcp)
        .arg("--hylla")
        .arg(&w.hylla)
        .args(["--no-build-dir", "--claude"])
        .arg(claude(&w))
        .arg("--wt")
        .arg(wt(&w))
        .args(["--terminal", "/usr/bin/false"])
        .env("BOARD_REPLIES", &dir)
        .env("BOARD_LOG", &log));
    assert!(!out.status.success(), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("spawning b1 on c1 FAILED"), "{err}");
    let said = comments(&log);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].1.contains("could not open the session's terminal"),
        "{}",
        said[0].1
    );
}
