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

#[test]
fn a_missing_agent_is_named() {
    let w = World::new();
    let out = run(bin(&w).args(["show", "ghost"]));
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("no agent home at"), "{said}");
    assert!(said.contains(&Path::new("hylla").join("ghost").display().to_string()));
}
