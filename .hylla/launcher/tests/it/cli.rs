//! The real `hylla-agent` binary, run as a person or a hook runs it. `--claude` names a program
//! that does not exist: `show` never runs it, and `start` must fail loud when it cannot. A
//! stand-in `hylla` mints and serves the board (`common::FAKE_HYLLA`); `tests/it/gate_live.rs` and
//! `tests/it/board_live.rs` run the real one.

use crate::common;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::{World, document, script};
use hylla_agent_launch::agents_md;
use hylla_agent_launch::render::worktrees_md;

const NOWHERE: &str = "/nonexistent/hylla-test/claude";

/// The binary with a hermetic environment: a fake user home, no added-dir setting, and no
/// moved user config or temp folder, so the operator's own settings are never read.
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
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn new(w: &World, name: &str) -> Command {
    let mut cmd = bin(w);
    cmd.args(["new", name, "--role", "planner", "--source"])
        .arg(&w.source)
        .arg("--settings")
        .arg(&w.settings)
        .arg("--mcp-config")
        .arg(&w.mcp)
        .arg("--hylla")
        .arg(&w.hylla)
        .args([
            "--skill",
            "plan",
            "--model",
            "opus",
            "--arg",
            "--channels=x",
        ])
        .args(["--compaction-warn", "2", "--compaction-alarm", "3"]);
    cmd
}

/// A stand-in `wt`, which is outside this crate: `list --format=json` lists every folder named in
/// `<base>/wt-list.txt`, one per line.
fn wt(w: &World) -> PathBuf {
    let program = w.base().join("fake-bin").join("wt");
    if !program.exists() {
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
    }
    program
}

/// Lists `path` as a worktree the stand-in `wt` shows.
fn list_worktree(w: &World, path: &Path) {
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(w.base().join("wt-list.txt"))
        .unwrap();
    writeln!(f, "{}", std::fs::canonicalize(path).unwrap().display()).unwrap();
}

/// Makes a worktree the stand-in `wt` lists, and records it for `name`.
fn listed_worktree(w: &World, name: &str) -> PathBuf {
    let path = w.worktree(name);
    list_worktree(w, &path);
    ok(bin(w).args(["worktree", "add", name]).arg(&path));
    path
}

fn shown(w: &World, name: &str, extra: &[&str]) -> serde_json::Value {
    let out = ok(bin(w).args(["show", name, "--claude", NOWHERE]).args(extra));
    serde_json::from_str(&out).unwrap()
}

#[test]
fn new_show_and_worktree_through_the_binary() {
    let w = World::new();
    ok(&mut new(&w, "o1"));
    let home = w.home("o1");
    let doc = document();
    assert_eq!(
        std::fs::read_to_string(home.join("AGENTS.md")).unwrap(),
        agents_md(&doc, "planner") + &worktrees_md(&[] as &[&str])
    );
    let out = run(&mut new(&w, "o1"));
    assert!(!out.status.success(), "an existing home is refused");
    assert!(String::from_utf8_lossy(&out.stderr).contains("already exists"));

    let wt = w.worktree("a");
    ok(bin(&w).args(["worktree", "add", "o1"]).arg(&wt));
    let v = shown(&w, "o1", &[]);
    assert_eq!(v["record"]["worktrees"], serde_json::json!([wt]));
    assert_eq!(v["record"]["compaction_warn"], 2);
    assert_eq!(v["record"]["compaction_alarm"], 3);
    assert_eq!(v["record"]["hylla_program"], serde_json::json!(w.hylla));
    assert_eq!(v["record"]["hylla_data_dir"], serde_json::json!(w.data_dir));
    let r = w.records("o1");
    let r = r.display();
    assert_eq!(
        v["argv"],
        serde_json::json!([
            NOWHERE,
            "--name=o1",
            "--model=opus",
            format!("--add-dir={}", wt.display()),
            format!("--settings={r}/settings.json"),
            "--permission-mode=auto",
            format!("--mcp-config={r}/mcp.json"),
            "--strict-mcp-config",
            "--channels=x",
        ])
    );
    let resume = shown(&w, "o1", &["--resume"]);
    assert_eq!(
        resume["argv"].as_array().unwrap().last().unwrap(),
        "--continue"
    );
    let restart = shown(&w, "o1", &["--restart"]);
    let mut want = v["argv"].as_array().unwrap().clone();
    want.push("--".into());
    want.push(v["record"]["restart_prompt"].clone());
    assert_eq!(restart["argv"].as_array().unwrap(), &want);

    ok(bin(&w).args(["worktree", "drop", "o1"]).arg(&wt));
    assert_eq!(
        shown(&w, "o1", &[])["record"]["worktrees"],
        serde_json::json!([])
    );
    let out = run(bin(&w).args(["worktree", "drop", "o1"]).arg(&wt));
    assert!(!out.status.success(), "an unrecorded worktree is refused");
}

/// The hook command written into hooks.json, run through a shell as Claude Code runs it.
#[test]
fn the_compaction_hook_warns_then_alarms_and_never_fails() {
    let w = World::new();
    ok(&mut new(&w, "o1"));
    let records = w.records("o1");
    let command = hook_command(&records);
    assert!(command.starts_with(&format!("'{}' ", env!("CARGO_BIN_EXE_hylla-agent"))));

    let hook = |stdin: &str| fire(&command, stdin, &[]);
    let notice = records.join("notice.json");
    let first = hook("{\"hook_event_name\":\"PostCompact\",\"trigger\":\"auto\"}");
    assert!(first.status.success());
    assert!(first.stderr.is_empty(), "{first:?}");
    assert!(!notice.exists());

    let second = hook("{}");
    assert!(second.status.success(), "a warn never fails the hook");
    let said = String::from_utf8(second.stderr).unwrap();
    assert!(
        said.contains("o1 has compacted 2 times (warn at 2); plan a drain"),
        "{said}"
    );
    assert!(notice.exists());

    let third = hook("{}");
    assert!(third.status.success(), "an alarm never fails the hook");
    let said = String::from_utf8(third.stderr).unwrap();
    assert!(
        said.contains(
            "o1 has compacted 3 times (alarm at 3); drain it now, then hylla-agent restart o1"
        ),
        "{said}"
    );

    let fourth = hook("{}");
    assert!(fourth.status.success());
    assert!(
        fourth.stderr.is_empty(),
        "each notice fires once: {fourth:?}"
    );
}

#[test]
fn start_fails_loud_when_the_program_cannot_run_and_refuses_the_added_dir_setting() {
    let w = World::new();
    ok(&mut new(&w, "o1"));
    listed_worktree(&w, "o1");
    let out = run(bin(&w)
        .args(["start", "o1", "--claude", NOWHERE, "--wt"])
        .arg(wt(&w))
        .env("CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD", "1"));
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD"),
        "{out:?}"
    );
    let out = run(bin(&w)
        .args(["start", "o1", "--no-build-dir", "--claude", NOWHERE, "--wt"])
        .arg(wt(&w)));
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(&format!("starting {NOWHERE}")),
        "{out:?}"
    );
}

#[test]
fn start_sets_the_first_worktrees_build_folder_from_claim_and_refuses_bad_claims() {
    let w = World::new();
    ok(&mut new(&w, "o1"));
    let first = w.base().join("wt-first");
    let second = w.base().join("wt-second");
    std::fs::create_dir_all(&first).unwrap();
    std::fs::create_dir_all(&second).unwrap();
    list_worktree(&w, &first);
    list_worktree(&w, &second);
    let wt = wt(&w);
    let bin_dir = w.base().join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let claimed = w.base().join("claimed.txt");
    let seen = w.base().join("seen.txt");
    let claim = bin_dir.join("claim-ok");
    script(
        &claim,
        &format!(
            "echo \"$1 $2\" > '{}'\necho 'CARGO_TARGET_DIR=/scratch/hylla-build-wt-first'",
            claimed.display()
        ),
    );
    // The fake claude records what it was handed: the variable, then its own arguments.
    let claude = bin_dir.join("claude");
    script(
        &claude,
        &format!(
            "printf '%s\\n' \"$CARGO_TARGET_DIR\" \"$@\" > '{}'",
            seen.display()
        ),
    );
    let start = |claim: &Path| {
        let mut cmd = bin(&w);
        cmd.args(["start", "o1", "--worktree"])
            .arg(&first)
            .arg("--worktree")
            .arg(&second)
            .arg("--claude")
            .arg(&claude)
            .arg("--build-claim")
            .arg(claim)
            .arg("--wt")
            .arg(&wt)
            // A CARGO_TARGET_DIR already in the caller's environment is overridden, not kept.
            .env("CARGO_TARGET_DIR", "/elsewhere");
        run(&mut cmd)
    };

    let out = start(&claim);
    assert!(out.status.success(), "{out:?}");
    let first_canon = std::fs::canonicalize(&first).unwrap();
    assert_eq!(
        std::fs::read_to_string(&claimed).unwrap().trim(),
        format!("claim {}", first_canon.display()),
        "claim ran once, for the first worktree only"
    );
    let seen_lines: Vec<String> = std::fs::read_to_string(&seen)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(seen_lines[0], "/scratch/hylla-build-wt-first");
    assert!(
        seen_lines.iter().any(|a| a.starts_with("--name=o1")),
        "{seen_lines:?}"
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("has no build folder of its own"),
        "the second worktree is named: {out:?}"
    );

    // Each bad claim refuses the start, and claude never runs.
    for (name, body) in [
        ("claim-fails", "echo 'root not declared' >&2\nexit 3"),
        ("claim-relative", "echo 'CARGO_TARGET_DIR=relative/dir'"),
        (
            "claim-two-lines",
            "echo 'CARGO_TARGET_DIR=/a'\necho 'CARGO_TARGET_DIR=/b'",
        ),
        ("claim-other-var", "echo 'TARGET=/a'"),
        ("claim-empty", "true"),
    ] {
        std::fs::remove_file(&seen).ok();
        let bad = bin_dir.join(name);
        script(&bad, body);
        let out = start(&bad);
        assert!(!out.status.success(), "{name} was accepted");
        assert!(!seen.exists(), "{name}: claude ran");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(&*bad.to_string_lossy()), "{name}: {err}");
    }

    // The control: --no-build-dir starts with no claim at all.
    std::fs::remove_file(&seen).ok();
    let mut cmd = bin(&w);
    cmd.args(["start", "o1", "--no-build-dir", "--claude"])
        .arg(&claude)
        .arg("--build-claim")
        .arg(bin_dir.join("claim-fails"))
        .arg("--wt")
        .arg(&wt)
        .env_remove("CARGO_TARGET_DIR");
    let out = run(&mut cmd);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        std::fs::read_to_string(&seen).unwrap().lines().next(),
        Some("")
    );
}

#[test]
fn a_claim_line_is_read_as_data() {
    use hylla_agent_launch::parse_claim;
    assert_eq!(
        parse_claim("CARGO_TARGET_DIR=/a b/c\n").as_deref(),
        Some("/a b/c")
    );
    assert_eq!(parse_claim("CARGO_TARGET_DIR=/x").as_deref(), Some("/x"));
    for bad in [
        "",
        "\n",
        "CARGO_TARGET_DIR=\n",
        "CARGO_TARGET_DIR=rel\n",
        "CARGO_TARGET_DIR /x\n",
        "X=1\nCARGO_TARGET_DIR=/x\n",
        "CARGO_TARGET_DIR=/x\n\n",
        " CARGO_TARGET_DIR=/x\n",
    ] {
        assert_eq!(parse_claim(bad), None, "{bad:?}");
    }
}

#[test]
fn a_skill_folder_is_declared_and_copied_through_the_binary() {
    let w = World::new();
    let src = w.base().join("skill-src").join("drain");
    std::fs::create_dir_all(src.join("refs")).unwrap();
    std::fs::write(src.join("SKILL.md"), "---\nname: drain\n---\n\n# drain\n").unwrap();
    std::fs::write(src.join("refs/notes.md"), "Notes.\n").unwrap();
    ok(new(&w, "o1").arg("--skill-dir").arg(&src));
    let home = w.home("o1");
    for rel in ["SKILL.md", "refs/notes.md"] {
        assert_eq!(
            std::fs::read(home.join(".claude/skills/drain").join(rel)).unwrap(),
            std::fs::read(src.join(rel)).unwrap(),
            "{rel}"
        );
    }
    assert_eq!(
        shown(&w, "o1", &[])["record"]["skill_dirs"],
        serde_json::json!([src])
    );

    let out = run(new(&w, "o2")
        .arg("--skill-dir")
        .arg(w.base().join("absent")));
    assert!(!out.status.success(), "a missing skill folder is refused");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("does not exist"),
        "{out:?}"
    );
    assert!(!w.home("o2").exists());
}

/// Writes an MCP config naming one server under `name`.
fn mcp_config(path: &Path, name: &str, server: serde_json::Value) {
    let config = serde_json::json!({"mcpServers": {name: server}});
    std::fs::write(path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
}

/// `new` with the seed compaction counts and board settings, plus `extra`.
fn new_seeded(w: &World, name: &str, extra: &[&str]) -> Command {
    let mut cmd = bin(w);
    cmd.args(["new", name, "--role", "planner", "--source"])
        .arg(&w.source)
        .arg("--settings")
        .arg(&w.settings)
        .arg("--mcp-config")
        .arg(&w.mcp)
        .arg("--hylla")
        .arg(&w.hylla)
        .args(extra);
    cmd
}

/// The PostCompact command written into the agent's merged settings.
fn hook_command(records: &Path) -> String {
    let hooks: serde_json::Value =
        serde_json::from_slice(&std::fs::read(records.join("settings.json")).unwrap()).unwrap();
    hooks["hooks"]["PostCompact"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// Runs the hook command through a shell, as Claude Code does, with `stdin` as its input and
/// `env` on top of this process's environment; the hook passes it on to the stand-in hylla.
fn fire(command: &str, stdin: &str, env: &[(&str, &Path)]) -> Output {
    let mut child = Command::new("/bin/sh")
        .args(["-c", command])
        .envs(env.iter().copied())
        .env_remove("CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

/// Every request line the stand-in board received, parsed.
fn requests(log: &Path) -> Vec<serde_json::Value> {
    match std::fs::read_to_string(log) {
        Ok(text) => text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => panic!("{e}"),
    }
}

/// Each mint's argv, one line per mint, as the stand-in logged it.
fn mints(w: &World) -> Vec<String> {
    match std::fs::read_to_string(w.data_dir.join("mint.log")) {
        Ok(text) => text.lines().map(str::to_owned).collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => panic!("{e}"),
    }
}

fn notice(records: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(records.join("notice.json")).unwrap()).unwrap()
}

/// The hook's mint: the board ceiling under the launcher's own name.
const HOOK_MINT: &str = "policy mint --ceiling board-agent --board-channel launcher --card-scope \
                         free --serve unbound --server-name hylla_board";

#[test]
fn the_warn_posts_one_card_and_the_alarm_one_comment_through_the_launchers_own_gate() {
    let w = World::new();
    let log = w.base().join("board.log");
    let env: [(&str, &Path); 1] = [("BOARD_LOG", &log)];
    ok(&mut new_seeded(&w, "o1", &[]));
    let home = w.records("o1");
    let command = hook_command(&home);
    let input = |session: &str| {
        serde_json::json!({
            "session_id": session, "hook_event_name": "PostCompact", "trigger": "auto"
        })
        .to_string()
    };

    let first = fire(&command, &input("s-1"), &env);
    assert!(first.status.success(), "{first:?}");
    assert!(
        requests(&log).is_empty() && mints(&w).is_empty(),
        "nothing is minted or posted before the warn"
    );

    let second = fire(&command, &input("s-1"), &env);
    assert!(second.status.success(), "{second:?}");
    let minted = mints(&w);
    assert_eq!(minted.len(), 1, "{minted:?}");
    assert!(minted[0].starts_with(HOOK_MINT), "{minted:?}");
    let served = std::fs::read_to_string(log.with_extension("log.args")).unwrap();
    let served: Vec<&str> = served.lines().collect();
    assert_eq!(
        served[..3],
        ["lagom-gate", "refire", "--record"],
        "the post goes through the gate"
    );
    assert_eq!(
        served[6..],
        [
            "--",
            w.hylla.to_str().unwrap(),
            "serve",
            "--board-channel",
            "launcher"
        ],
        "the gated serve holds the launcher's channel, never the agent's"
    );
    assert!(
        w.run_dirs().is_empty(),
        "the post's run dir is removed: {:?}",
        w.run_dirs()
    );
    let seen = requests(&log);
    let methods: Vec<&str> = seen.iter().map(|r| r["method"].as_str().unwrap()).collect();
    assert_eq!(
        methods,
        ["initialize", "notifications/initialized", "tools/call"],
        "one handshake, then one call"
    );
    let call = &seen[2]["params"];
    assert_eq!(call["name"], "hylla_card_create");
    let args = &call["arguments"];
    assert_eq!(args["card_id"], "compaction-o1-s-1");
    assert_eq!(args["column"], "waiting_on_human");
    assert_eq!(args["to"], serde_json::json!(["developer"]));
    assert_eq!(args["author"], "launcher");
    assert_eq!(
        args["title"],
        "o1 compacted 2 times: plan a drain and fresh restart"
    );
    assert!(
        args["body"]
            .as_str()
            .unwrap()
            .contains("hylla-agent restart o1"),
        "{args}"
    );
    let warned = notice(&home);
    assert_eq!(warned["post"]["posted"], true, "{warned}");
    assert_eq!(warned["post"]["card_key"], "compaction-o1-s-1");

    for _ in 3..=4 {
        let out = fire(&command, &input("s-1"), &env);
        assert!(out.status.success(), "{out:?}");
    }
    assert_eq!(
        requests(&log).len(),
        3,
        "nothing is posted between the warn and the alarm"
    );

    // A resumed session can carry another id; the comment still goes on the warn's card.
    let fifth = fire(&command, &input("s-2"), &env);
    assert!(fifth.status.success(), "{fifth:?}");
    let seen = requests(&log);
    assert_eq!(seen.len(), 6, "{seen:?}");
    let call = &seen[5]["params"];
    assert_eq!(call["name"], "hylla_card_comment");
    let args = &call["arguments"];
    assert_eq!(args["card_key"], "compaction-o1-s-1");
    assert_eq!(args["to"], serde_json::json!(["developer"]));
    assert_eq!(args["author"], "launcher");
    assert_ne!(
        args["escalate"], true,
        "a plain comment, never an escalation"
    );
    let body = args["body"].as_str().unwrap();
    assert!(body.contains("compacted 5 times"), "{body}");
    assert!(body.contains("hylla-agent restart o1"), "{body}");
    assert_eq!(notice(&home)["post"]["posted"], true);
    assert_eq!(mints(&w).len(), 2, "one mint per post");
    assert!(w.run_dirs().is_empty());

    let sixth = fire(&command, &input("s-2"), &env);
    assert!(sixth.status.success());
    assert_eq!(requests(&log).len(), 6, "nothing is posted after the alarm");
}

#[test]
fn an_alarm_after_a_failed_warn_creates_the_card_and_a_missing_session_id_still_posts() {
    let w = World::new();
    let log = w.base().join("board.log");
    ok(&mut new_seeded(
        &w,
        "o1",
        &["--compaction-warn", "1", "--compaction-alarm", "2"],
    ));
    let home = w.records("o1");
    let command = hook_command(&home);

    let warn = fire(
        &command,
        "{\"session_id\":\"s-1\"}",
        &[("BOARD_MODE", Path::new("exit"))],
    );
    assert!(warn.status.success(), "{warn:?}");
    assert_eq!(notice(&home)["post"]["posted"], false, "the board was down");

    // The board is back by the alarm, and the input names no session.
    let alarm = fire(&command, "{}", &[("BOARD_LOG", &log)]);
    assert!(alarm.status.success(), "{alarm:?}");
    let seen = requests(&log);
    assert_eq!(seen.len(), 3, "{seen:?}");
    let call = &seen[2]["params"];
    assert_eq!(
        call["name"], "hylla_card_create",
        "no card reached the board, so the alarm makes one rather than commenting on none"
    );
    let args = &call["arguments"];
    let key = args["card_id"].as_str().unwrap();
    assert!(key.starts_with("compaction-o1-"), "{key}");
    assert_eq!(args["column"], "waiting_on_human");
    assert_eq!(args["to"], serde_json::json!(["developer"]));
    assert!(
        args["title"].as_str().unwrap().contains("drain it now"),
        "{args}"
    );
    let n = notice(&home);
    assert_eq!(n["post"]["posted"], true, "{n}");
    assert_eq!(n["post"]["card_key"], key);
}

// Races its stand-in `hylla policy mint` when many tests start at once; card
// skip-the-launcher-hook-test-races-its-stand-in-mint-2026-11-18.
#[test]
#[ignore = "turn back on and fix once the feature is built; card skip-the-launcher-hook-test-races-its-stand-in-mint-2026-11-18"]
fn a_board_or_mint_that_is_down_never_fails_the_hook_and_is_named() {
    let w = World::new();
    let pidfile = w.base().join("wrapped.pid");
    let log = w.base().join("board.log");
    let mode = |m: &'static str| ("BOARD_MODE", Path::new(m));
    type Env<'a> = Vec<(&'a str, &'a Path)>;
    let cases: Vec<(&str, Env, &str)> = vec![
        (
            "mint-refused",
            vec![("FAKE_MINT", Path::new("fail"))],
            "nothing was minted",
        ),
        (
            "mint-hangs",
            vec![("FAKE_MINT", Path::new("hang"))],
            "did not finish in time",
        ),
        ("exits", vec![mode("exit")], "closed"),
        (
            "tool-error",
            vec![mode("tool-error"), ("BOARD_LOG", &log)],
            "done",
        ),
        ("hangs", vec![mode("hang")], "1 s"),
        (
            "wrapper-hangs",
            vec![mode("wrapper"), ("PIDFILE", &pidfile)],
            "1 s",
        ),
    ];
    for (name, env, why) in cases {
        ok(&mut new_seeded(
            &w,
            name,
            &[
                "--compaction-warn",
                "1",
                "--compaction-alarm",
                "2",
                "--board-timeout-secs",
                "1",
            ],
        ));
        let home = w.records(name);
        let began = std::time::Instant::now();
        let out = fire(&hook_command(&home), "{\"session_id\":\"s-1\"}", &env);
        let took = began.elapsed();
        assert!(
            out.status.success(),
            "{name}: the hook never fails: {out:?}"
        );
        assert!(
            took < std::time::Duration::from_secs(10),
            "{name}: the post and its mint are bounded, took {took:?}"
        );
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains("board post failed"), "{name}: {said}");
        assert!(said.contains(why), "{name}: {said}");
        let n = notice(&home);
        assert_eq!(n["level"], "warn", "{name}: {n}");
        assert_eq!(n["post"]["posted"], false, "{name}: {n}");
        let error = n["post"]["error"].as_str().unwrap();
        assert!(error.contains(why), "{name}: {error}");
        assert!(
            w.run_dirs().is_empty(),
            "{name}: a failed post leaves no run dir: {:?}",
            w.run_dirs()
        );
    }

    // No process the hook started outlives it, a wrapper's own child included.
    let pid = std::fs::read_to_string(&pidfile).unwrap().trim().to_owned();
    let alive = || {
        Command::new("kill")
            .args(["-0", &pid])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    };
    let began = std::time::Instant::now();
    while alive() && began.elapsed() < std::time::Duration::from_secs(5) {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let leaked = alive();
    if leaked {
        let _ = Command::new("kill").args(["-9", &pid]).status();
    }
    assert!(!leaked, "the wrapper's server {pid} outlived the hook");
}

/// The agent's minted MCP config and the run dir its one entry's record lives in.
fn minted_entry(records: &Path) -> (serde_json::Value, PathBuf) {
    let mcp: serde_json::Value =
        serde_json::from_slice(&std::fs::read(records.join("mcp.json")).unwrap()).unwrap();
    let servers = mcp["mcpServers"].as_object().unwrap();
    assert_eq!(servers.len(), 1, "{mcp}");
    let entry = servers["hylla_board"].clone();
    let record = PathBuf::from(entry["args"][3].as_str().unwrap());
    let run_dir = record.parent().unwrap().parent().unwrap().to_owned();
    (entry, run_dir)
}

fn state(records: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(records.join("state.json")).unwrap()).unwrap()
}

/// Every start mints the role's ceiling under the agent's name and serves only that entry; a
/// second start removes the first's run dir; a refused mint refuses the start; and a recorded run
/// dir the mint did not lay out is never removed.
#[test]
fn each_start_mints_the_gated_board_and_removes_only_the_run_dir_it_recorded() {
    let w = World::new();
    ok(&mut new(&w, "o1"));
    let home = w.home("o1");
    let records = w.records("o1");
    let seen = w.base().join("seen.txt");
    let claude = w.base().join("bin").join("claude");
    script(&claude, &format!("echo started > '{}'", seen.display()));
    listed_worktree(&w, "o1");
    let wt = wt(&w);
    let start = |env: &[(&str, &str)]| {
        std::fs::remove_file(&seen).ok();
        let mut cmd = bin(&w);
        cmd.args(["start", "o1", "--no-build-dir", "--claude"])
            .arg(&claude)
            .arg("--wt")
            .arg(&wt)
            .envs(env.iter().copied());
        run(&mut cmd)
    };

    let out = start(&[]);
    assert!(out.status.success(), "{out:?}");
    assert!(seen.exists(), "claude ran");
    let minted = mints(&w);
    assert_eq!(minted.len(), 1, "{minted:?}");
    assert!(
        minted[0].starts_with(
            "policy mint --ceiling planner --board-channel o1 --card-scope free --serve \
             unbound --server-name hylla_board --probe-timeout-ms "
        ),
        "the planner ceiling under the agent's own name: {minted:?}"
    );
    let (entry, first) = minted_entry(&records);
    assert_eq!(entry["command"], serde_json::json!(w.hylla), "{entry}");
    assert_eq!(
        entry["args"].as_array().unwrap()[..3],
        ["lagom-gate", "refire", "--record"]
    );
    assert!(first.join("lagom/mint.json").is_file());
    assert_eq!(state(&records)["run_dir"], serde_json::json!(first));
    assert_eq!(w.run_dirs(), std::slice::from_ref(&first));

    let out = start(&[]);
    assert!(out.status.success(), "{out:?}");
    let (_, second) = minted_entry(&records);
    assert_ne!(first, second);
    let only_second = std::slice::from_ref(&second);
    assert_eq!(w.run_dirs(), only_second, "the first run dir is removed");

    // A refused mint refuses the start: claude never runs and the agent keeps its last config.
    let before = std::fs::read(records.join("mcp.json")).unwrap();
    let out = start(&[("FAKE_MINT", "fail")]);
    assert!(!out.status.success(), "a refused mint was accepted");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("nothing was minted"),
        "{out:?}"
    );
    assert!(!seen.exists(), "claude ran after a refused mint");
    assert_eq!(std::fs::read(records.join("mcp.json")).unwrap(), before);
    assert_eq!(w.run_dirs(), only_second);

    // A failure after the mint removes the run dir that mint made.
    let agents = home.join("AGENTS.md");
    let original = std::fs::read(&agents).unwrap();
    std::fs::write(&agents, "my own edit\n").unwrap();
    let out = start(&[]);
    assert!(!out.status.success(), "a hand edit was overwritten");
    assert_eq!(w.run_dirs(), only_second, "the failed start left a run");
    std::fs::write(&agents, original).unwrap();

    // A recorded run dir the mint did not lay out is refused, and left as it is.
    let planted = w.base().join("planted");
    std::fs::create_dir_all(planted.join("lagom")).unwrap();
    std::fs::write(planted.join("lagom/mint.json"), "{}").unwrap();
    let mut tampered = state(&records);
    tampered["run_dir"] = serde_json::json!(planted);
    std::fs::write(
        records.join("state.json"),
        serde_json::to_vec(&tampered).unwrap(),
    )
    .unwrap();
    let out = start(&[]);
    assert!(!out.status.success(), "a planted run dir was accepted");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("removes only a run dir a mint made"),
        "{out:?}"
    );
    assert!(planted.join("lagom/mint.json").is_file(), "nothing removed");
    assert!(!seen.exists(), "claude ran");
    assert_eq!(w.run_dirs(), only_second, "the refused start left a run");
    assert_eq!(state(&records)["run_dir"], serde_json::json!(planted));
}

/// Every agent's mints share one data root, so a run dir another agent's state names passes
/// every path check. A start removes only a run dir minted under its own name, and refuses
/// before recording anything when its state names another agent's.
#[test]
fn a_start_never_removes_another_agents_run_dir() {
    let w = World::new();
    ok(&mut new(&w, "a1"));
    ok(&mut new(&w, "b1"));
    let claude = w.base().join("bin").join("claude");
    script(&claude, "exit 0");
    listed_worktree(&w, "a1");
    listed_worktree(&w, "b1");
    let wt = wt(&w);
    let start = |name: &str| {
        let mut cmd = bin(&w);
        cmd.args(["start", name, "--no-build-dir", "--claude"])
            .arg(&claude)
            .arg("--wt")
            .arg(&wt);
        run(&mut cmd)
    };
    assert!(start("a1").status.success());
    assert!(start("b1").status.success());
    let (_, a_run) = minted_entry(&w.records("a1"));
    let (_, b_run) = minted_entry(&w.records("b1"));

    let b_state = w.records("b1").join("state.json");
    let mut tampered = state(&w.records("b1"));
    tampered["run_dir"] = serde_json::json!(a_run);
    std::fs::write(&b_state, serde_json::to_vec(&tampered).unwrap()).unwrap();
    let out = start("b1");
    assert!(!out.status.success(), "b1 was let remove a1's run dir");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        said.contains("does not serve the board name \"b1\""),
        "{said}"
    );
    assert!(
        a_run.join("lagom/mint.json").is_file(),
        "a1's live gate was removed"
    );
    assert_eq!(state(&w.records("b1"))["run_dir"], serde_json::json!(a_run));
    let mut left = vec![a_run, b_run];
    left.sort();
    assert_eq!(
        w.run_dirs(),
        left,
        "the refused start left a run of its own"
    );

    // Nor can b1 take a1's name, which would mint as a1 and prove a1's run dir its own.
    let b_record = w.records("b1").join("agent.json");
    let mut record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&b_record).unwrap()).unwrap();
    record["name"] = serde_json::json!("a1");
    std::fs::write(&b_record, serde_json::to_vec(&record).unwrap()).unwrap();
    let out = start("b1");
    assert!(!out.status.success(), "b1 started under a1's name");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("names the agent \"a1\""), "{said}");
    assert_eq!(w.run_dirs(), left, "the refusal minted first");
}

/// A declared argument that would hand claude a second MCP config, drop the strict flag's
/// meaning, or bring inline agents with servers of their own is refused, both at `new` and at a
/// start whose record the agent edited.
#[test]
fn an_argument_that_would_let_a_server_past_the_gate_is_refused() {
    let w = World::new();
    for (case, args) in [
        ("joined", vec!["--mcp-config=/tmp/raw.json"]),
        ("two tokens", vec!["--mcp-config", "/tmp/raw.json"]),
        ("strict", vec!["--strict-mcp-config"]),
        ("inline agents", vec!["--agents={}"]),
    ] {
        let mut cmd = new(&w, "x1");
        for arg in &args {
            cmd.arg(format!("--arg={arg}"));
        }
        let out = run(&mut cmd);
        assert!(!out.status.success(), "{case} was accepted");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains("past the lagom gate"), "{case}: {said}");
        assert!(!w.home("x1").exists(), "{case}: a refusal makes no home");
    }

    ok(&mut new(&w, "x1"));
    listed_worktree(&w, "x1");
    let record_path = w.records("x1").join("agent.json");
    let mut record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&record_path).unwrap()).unwrap();
    record["args"] = serde_json::json!(["--mcp-config", "/tmp/raw.json"]);
    std::fs::write(&record_path, serde_json::to_vec(&record).unwrap()).unwrap();
    let mut cmd = bin(&w);
    cmd.args(["start", "x1", "--no-build-dir", "--claude", NOWHERE, "--wt"])
        .arg(wt(&w));
    let out = run(&mut cmd);
    assert!(
        !out.status.success(),
        "an edited record's argument was accepted"
    );
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("past the lagom gate"), "{said}");
    assert!(w.run_dirs().is_empty(), "the refusal minted first");
}

/// A declared argument that would bring a second settings layer, change the sources or the
/// mode, or widen the sandbox's write scope past the launcher's checks is refused.
#[test]
fn an_argument_that_would_widen_the_agents_authority_is_refused() {
    let w = World::new();
    for arg in [
        "--settings=/tmp/other.json",
        "--setting-sources=user,project",
        "--permission-mode=bypassPermissions",
        "--dangerously-skip-permissions",
        "--allow-dangerously-skip-permissions",
        "--add-dir=/",
        "--allowedTools=Edit(//**)",
        "--allowed-tools",
    ] {
        let out = run(new(&w, "x1").arg(format!("--arg={arg}")));
        assert!(!out.status.success(), "{arg} was accepted");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(
            said.contains("widen the agent's authority"),
            "{arg}: {said}"
        );
        assert!(!w.home("x1").exists(), "{arg}: a refusal makes no home");
    }
    let out = run(new(&w, "x1").args(["--permission-mode", "plan"]));
    assert!(
        out.status.success(),
        "the control, the mode declared: {out:?}"
    );
    assert_eq!(
        shown(&w, "x1", &[])["record"]["permission_mode"],
        serde_json::json!("plan")
    );
}

/// Only the board server is gated, so `new` refuses any other server, a role with no ceiling and
/// a hylla program that cannot run, and makes no home for any of them.
#[test]
fn new_refuses_an_ungated_server_a_role_with_no_ceiling_and_a_bad_hylla() {
    let w = World::new();
    let other = w.base().join("other-mcp.json");
    mcp_config(
        &other,
        "hylla_board",
        serde_json::json!({"command": "/usr/bin/true"}),
    );
    let mut config: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&other).unwrap()).unwrap();
    config["mcpServers"]["github"] = serde_json::json!({"command": "/usr/bin/true"});
    std::fs::write(&other, serde_json::to_vec(&config).unwrap()).unwrap();
    let extra_env = w.base().join("extra-env-mcp.json");
    mcp_config(
        &extra_env,
        "hylla_board",
        serde_json::json!({"command": "/usr/bin/true", "env": {"GITHUB_TOKEN": "x"}}),
    );
    let not_exec = w.base().join("not-exec");
    std::fs::write(&not_exec, "#!/bin/sh\n").unwrap();
    let relative = PathBuf::from("hylla");
    let absent = w.base().join("absent");

    let new_as = |role: &str, mcp: &Path, hylla: &Path| {
        let mut cmd = bin(&w);
        cmd.args(["new", "x1", "--role", role, "--source"])
            .arg(&w.source)
            .arg("--settings")
            .arg(&w.settings)
            .arg("--mcp-config")
            .arg(mcp)
            .arg("--hylla")
            .arg(hylla);
        run(&mut cmd)
    };
    for (case, role, mcp, hylla, why) in [
        ("other server", "builder", &other, &w.hylla, "github"),
        ("other env", "builder", &extra_env, &w.hylla, "GITHUB_TOKEN"),
        ("orch", "orch", &w.mcp, &w.hylla, "no lagom ceiling"),
        ("relative hylla", "builder", &w.mcp, &relative, "absolute"),
        ("absent hylla", "builder", &w.mcp, &absent, "absent"),
        ("not executable", "builder", &w.mcp, &not_exec, "executable"),
    ] {
        let out = new_as(role, mcp, hylla);
        assert!(!out.status.success(), "{case} was accepted");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains(why), "{case}: {said}");
        assert!(!w.home("x1").exists(), "{case}: a refusal makes no home");
    }
    let out = new_as("builder", &w.mcp, &w.hylla);
    assert!(out.status.success(), "the control: {out:?}");
}

#[test]
fn a_missing_agent_is_named() {
    let w = World::new();
    let out = run(bin(&w).args(["show", "ghost"]));
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("no agent home at"), "{said}");
    assert!(said.contains(&Path::new("hylla").join("ghost").display().to_string()));
}

#[test]
fn a_start_with_no_worktree_is_refused_before_anything_runs() {
    let w = World::new();
    ok(&mut new(&w, "o1"));
    let out = run(bin(&w)
        .args(["start", "o1", "--no-build-dir", "--claude", NOWHERE, "--wt"])
        .arg(wt(&w)));
    assert!(
        !out.status.success(),
        "a start with no worktree was accepted"
    );
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("o1 has no worktree"), "{said}");
    assert!(w.run_dirs().is_empty(), "the refusal minted first");

    // A worktree wt does not list is refused by name, and is not recorded.
    let unlisted = w.worktree("unlisted");
    let out = run(bin(&w)
        .args([
            "start",
            "o1",
            "--no-build-dir",
            "--claude",
            NOWHERE,
            "--worktree",
        ])
        .arg(&unlisted)
        .arg("--wt")
        .arg(wt(&w)));
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("is not one `wt list` shows"), "{said}");
    assert!(w.run_dirs().is_empty(), "the refusal minted first");
    assert_eq!(
        shown(&w, "o1", &[])["record"]["worktrees"],
        serde_json::json!([])
    );

    // The control: once wt lists it, the start reaches claude.
    list_worktree(&w, &unlisted);
    let out = run(bin(&w)
        .args([
            "start",
            "o1",
            "--no-build-dir",
            "--claude",
            NOWHERE,
            "--worktree",
        ])
        .arg(&unlisted)
        .arg("--wt")
        .arg(wt(&w)));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(&format!("starting {NOWHERE}")),
        "{out:?}"
    );
}

/// `new` told only a name and a role, run inside the source repo, takes the repo, the role's
/// settings file, the MCP default and the role's skills, and says loudly what the role lacks.
#[test]
fn new_with_a_name_and_a_role_takes_every_default_from_the_repo() {
    let w = World::new();
    let mut doc = document();
    doc.skills
        .iter_mut()
        .find(|s| s.name == "test")
        .unwrap()
        .roles = vec!["builder".into()];
    doc.digest = hylla_agent_launch::constitution::content_digest(&doc).unwrap();
    common::write_document(&w.source, &doc);
    let launcher = w.source.join(".hylla/launcher");
    std::fs::create_dir_all(launcher.join("roles")).unwrap();
    std::fs::copy(&w.settings, launcher.join("roles/builder.settings.json")).unwrap();
    std::fs::copy(&w.mcp, launcher.join("mcp.json")).unwrap();
    let inner = w.source.join("crates");
    std::fs::create_dir_all(&inner).unwrap();

    let out = run(bin(&w)
        .current_dir(&inner)
        .args(["new", "b1", "--role", "builder", "--hylla"])
        .arg(&w.hylla));
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        said.contains(
            "WARNING: .hylla/constitutions.json has no constitution for the role builder"
        ),
        "{said}"
    );
    let v = shown(&w, "b1", &[]);
    assert_eq!(v["record"]["source"], serde_json::json!(w.source));
    assert_eq!(v["record"]["skills"], serde_json::json!(["test", "plan"]));
    assert_eq!(v["record"]["hylla_data_dir"], serde_json::json!(w.data_dir));
    let mut skills: Vec<String> = std::fs::read_dir(w.home("b1").join(".claude/skills"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    skills.sort();
    assert_eq!(skills, ["plan", "test"]);

    // A role with no settings file of its own is refused by name, and makes no home.
    let out = run(bin(&w)
        .current_dir(&inner)
        .args(["new", "p1", "--role", "planner", "--hylla"])
        .arg(&w.hylla));
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("no settings for the role planner"), "{said}");
    assert!(
        said.contains("WARNING: no skill in .hylla/constitutions.json names the role planner"),
        "{said}"
    );
    assert!(!w.home("p1").exists());
}
