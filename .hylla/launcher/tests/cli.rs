//! The real `hylla-agent` binary, run as a person or a hook runs it. `--claude` names a program
//! that does not exist: `show` never runs it, and `start` must fail loud when it cannot.

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{World, document};
use hylla_agent_launch::agents_md;

const NOWHERE: &str = "/nonexistent/hylla-test/claude";

/// The binary with a hermetic environment: a fake user home, and no added-dir setting.
fn bin(w: &World) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hylla-agent"));
    cmd.env("HOME", w.base().join("user"))
        .env_remove("CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD")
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
    cmd.args(["new", name, "--role", "orch", "--source"])
        .arg(&w.source)
        .arg("--settings")
        .arg(&w.settings)
        .arg("--mcp-config")
        .arg(&w.mcp)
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
        agents_md(&doc, "orch")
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
    let h = home.display();
    assert_eq!(
        v["argv"],
        serde_json::json!([
            NOWHERE,
            "--name=o1",
            "--model=opus",
            format!("--add-dir={}", wt.display()),
            format!("--settings={h}/.launcher/hooks.json"),
            format!("--mcp-config={h}/mcp.json"),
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
    let home = w.home("o1");
    let hooks: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.join(".launcher/hooks.json")).unwrap()).unwrap();
    let command = hooks["hooks"]["PostCompact"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(command.starts_with(&format!("'{}' ", env!("CARGO_BIN_EXE_hylla-agent"))));

    let hook = |stdin: &[u8]| {
        let mut child = Command::new("/bin/sh")
            .args(["-c", &command])
            .env_remove("CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(stdin).unwrap();
        child.wait_with_output().unwrap()
    };
    let notice = home.join(".launcher/notice.json");
    let first = hook(b"{\"hook_event_name\":\"PostCompact\",\"trigger\":\"auto\"}");
    assert!(first.status.success());
    assert!(first.stderr.is_empty(), "{first:?}");
    assert!(!notice.exists());

    let second = hook(b"{}");
    assert!(second.status.success(), "a warn never fails the hook");
    let said = String::from_utf8(second.stderr).unwrap();
    assert!(
        said.contains("o1 has compacted 2 times (warn at 2); plan a drain"),
        "{said}"
    );
    assert!(notice.exists());

    let third = hook(b"{}");
    assert!(third.status.success(), "an alarm never fails the hook");
    let said = String::from_utf8(third.stderr).unwrap();
    assert!(
        said.contains(
            "o1 has compacted 3 times (alarm at 3); drain it now, then hylla-agent restart o1"
        ),
        "{said}"
    );

    let fourth = hook(b"{}");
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
    let out = run(bin(&w)
        .args(["start", "o1", "--claude", NOWHERE])
        .env("CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD", "1"));
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD"),
        "{out:?}"
    );
    let out = run(bin(&w).args(["start", "o1", "--claude", NOWHERE]));
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(&format!("starting {NOWHERE}")),
        "{out:?}"
    );
}

/// An executable shell script at `path` with `body`; stands in for `hylla-build` and `claude`,
/// which are outside this crate.
fn script(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn start_sets_the_first_worktrees_build_folder_from_claim_and_refuses_bad_claims() {
    let w = World::new();
    ok(&mut new(&w, "o1"));
    let first = w.base().join("wt-first");
    let second = w.base().join("wt-second");
    std::fs::create_dir_all(&first).unwrap();
    std::fs::create_dir_all(&second).unwrap();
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

/// A stand-in for the board's MCP server, which is outside this crate: it records its argv and
/// every request line it receives, and answers `initialize` and `tools/call` by the request's id.
/// `BOARD_TOOL_ERROR` makes its tool result an error.
const STAND_IN_BOARD: &str = r#"printf '%s\n' "$@" > "$BOARD_LOG.args"
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$BOARD_LOG"
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{}},"serverInfo":{"name":"stand-in","version":"0"}}}\n' "$id" ;;
    *'"method":"tools/call"'*)
      if [ -n "$BOARD_TOOL_ERROR" ]; then err=true; else err=false; fi
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"done"}],"isError":%s}}\n' "$id" "$err" ;;
  esac
done"#;

/// Writes an MCP config naming one server under `name`.
fn mcp_config(path: &Path, name: &str, server: serde_json::Value) {
    let config = serde_json::json!({"mcpServers": {name: server}});
    std::fs::write(path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
}

/// `new` with the seed compaction counts and board settings, plus `extra`.
fn new_seeded(w: &World, name: &str, extra: &[&str]) -> Command {
    let mut cmd = bin(w);
    cmd.args(["new", name, "--role", "orch", "--source"])
        .arg(&w.source)
        .arg("--settings")
        .arg(&w.settings)
        .arg("--mcp-config")
        .arg(&w.mcp)
        .args(extra);
    cmd
}

/// The PostCompact command written into the home's hooks.json.
fn hook_command(home: &Path) -> String {
    let hooks: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.join(".launcher/hooks.json")).unwrap()).unwrap();
    hooks["hooks"]["PostCompact"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// Runs the hook command through a shell, as Claude Code does, with `stdin` as its input.
fn fire(command: &str, stdin: &str) -> Output {
    let mut child = Command::new("/bin/sh")
        .args(["-c", command])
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

fn notice(home: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(home.join(".launcher/notice.json")).unwrap()).unwrap()
}

#[test]
fn the_warn_posts_one_card_and_the_alarm_one_comment_to_the_developer_only() {
    let w = World::new();
    let server = w.base().join("board");
    script(&server, STAND_IN_BOARD);
    let log = w.base().join("board.log");
    mcp_config(
        &w.mcp,
        "hylla_board",
        serde_json::json!({
            "command": server,
            "args": ["serve", "--board-channel", "o1", "--keep", "--board-channel=o1"],
            "env": {"BOARD_LOG": log},
        }),
    );
    ok(&mut new_seeded(&w, "o1", &[]));
    let home = w.home("o1");
    let command = hook_command(&home);
    let input = |session: &str| {
        serde_json::json!({
            "session_id": session, "hook_event_name": "PostCompact", "trigger": "auto"
        })
        .to_string()
    };

    let first = fire(&command, &input("s-1"));
    assert!(first.status.success(), "{first:?}");
    assert!(
        requests(&log).is_empty(),
        "nothing is posted before the warn"
    );

    let second = fire(&command, &input("s-1"));
    assert!(second.status.success(), "{second:?}");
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
    assert_eq!(
        std::fs::read_to_string(log.with_extension("log.args")).unwrap(),
        "serve\n--keep\n",
        "the hook's server holds no board channel"
    );
    let warned = notice(&home);
    assert_eq!(warned["post"]["posted"], true, "{warned}");
    assert_eq!(warned["post"]["card_key"], "compaction-o1-s-1");

    for _ in 3..=4 {
        let out = fire(&command, &input("s-1"));
        assert!(out.status.success(), "{out:?}");
    }
    assert_eq!(
        requests(&log).len(),
        3,
        "nothing is posted between the warn and the alarm"
    );

    // A resumed session can carry another id; the comment still goes on the warn's card.
    let fifth = fire(&command, &input("s-2"));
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

    let sixth = fire(&command, &input("s-2"));
    assert!(sixth.status.success());
    assert_eq!(requests(&log).len(), 6, "nothing is posted after the alarm");
}

#[test]
fn an_alarm_after_a_failed_warn_creates_the_card_and_a_missing_session_id_still_posts() {
    let w = World::new();
    let server = w.base().join("board");
    script(&server, STAND_IN_BOARD);
    let log = w.base().join("board.log");
    mcp_config(
        &w.mcp,
        "hylla_board",
        serde_json::json!({"command": w.base().join("absent")}),
    );
    ok(&mut new_seeded(
        &w,
        "o1",
        &["--compaction-warn", "1", "--compaction-alarm", "2"],
    ));
    let home = w.home("o1");
    let command = hook_command(&home);

    let warn = fire(&command, "{\"session_id\":\"s-1\"}");
    assert!(warn.status.success(), "{warn:?}");
    assert_eq!(notice(&home)["post"]["posted"], false, "the board was down");

    // The board is back by the alarm, and the input names no session.
    mcp_config(
        &home.join("mcp.json"),
        "hylla_board",
        serde_json::json!({"command": server, "env": {"BOARD_LOG": log}}),
    );
    let alarm = fire(&command, "{}");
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

#[test]
fn a_board_that_is_down_never_fails_the_hook_and_is_named() {
    let w = World::new();
    let server = w.base().join("board");
    script(&server, STAND_IN_BOARD);
    let hang = w.base().join("hang");
    script(&hang, "exec sleep 30");
    // A wrapper whose server is its own child: stopping the wrapper alone would leave it running.
    let wrapper = w.base().join("wrapper");
    script(&wrapper, "sleep 30 &\necho $! > \"$PIDFILE\"\nwait");
    let pidfile = w.base().join("wrapped.pid");
    let log = w.base().join("board.log");
    let cases: Vec<(&str, &str, serde_json::Value, &str)> = vec![
        (
            "missing",
            "hylla_board",
            serde_json::json!({"command": w.base().join("absent")}),
            "starting",
        ),
        (
            "exits",
            "hylla_board",
            serde_json::json!({"command": "/usr/bin/true"}),
            "closed",
        ),
        (
            "undeclared",
            "other_board",
            serde_json::json!({"command": server}),
            "hylla_board",
        ),
        (
            "tool-error",
            "hylla_board",
            serde_json::json!({"command": server, "env": {"BOARD_LOG": log, "BOARD_TOOL_ERROR": "1"}}),
            "done",
        ),
        (
            "hangs",
            "hylla_board",
            serde_json::json!({"command": hang}),
            "1 s",
        ),
        (
            "wrapper-hangs",
            "hylla_board",
            serde_json::json!({"command": wrapper, "env": {"PIDFILE": pidfile}}),
            "1 s",
        ),
    ];
    for (name, server_name, server, why) in cases {
        mcp_config(&w.mcp, server_name, server);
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
        let home = w.home(name);
        let began = std::time::Instant::now();
        let out = fire(&hook_command(&home), "{\"session_id\":\"s-1\"}");
        let took = began.elapsed();
        assert!(
            out.status.success(),
            "{name}: the hook never fails: {out:?}"
        );
        assert!(
            took < std::time::Duration::from_secs(10),
            "{name}: the post is bounded, took {took:?}"
        );
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains("board post failed"), "{name}: {said}");
        assert!(said.contains(why), "{name}: {said}");
        let n = notice(&home);
        assert_eq!(n["level"], "warn", "{name}: {n}");
        assert_eq!(n["post"]["posted"], false, "{name}: {n}");
        let error = n["post"]["error"].as_str().unwrap();
        assert!(error.contains(why), "{name}: {error}");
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

    // With no MCP config at all the post fails the same way.
    ok(&mut new_seeded(
        &w,
        "no-config",
        &["--compaction-warn", "1", "--compaction-alarm", "2"],
    ));
    let home = w.home("no-config");
    std::fs::remove_file(home.join("mcp.json")).unwrap();
    let out = fire(&hook_command(&home), "{\"session_id\":\"s-1\"}");
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("board post failed"));
    assert_eq!(notice(&home)["post"]["posted"], false);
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
