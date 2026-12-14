//! `cargo xtask constitution` through the built binary: the check refuses a bad document or a
//! stale AGENTS.md, the install writes nothing until it is accepted and then exactly its files and
//! AGENTS.md's marked lines, replacing only bytes an install wrote or a change it named before
//! the question, and the SessionStart hook gives each role only its own rules or says loudly why
//! it cannot.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

#[path = "support/constitution_board.rs"]
mod board_install;

/// The launch-line variable naming the session's role.
const ROLE_VAR: &str = "HYLLA_AGENT_TYPE";
const LEGACY_ROLE_VAR: &str = "XTASK_ROLE";
const ORCH_RULE: &str = "orch-git";
const SHARED_RULE: &str = "shared-board";
const BUILD_RULE: &str = "build-lane";
/// The marker lines, written out here so the test does not trust the binary's own constants.
const BEGIN: &str = "<!-- constitution:shared:begin. Written by cargo xtask constitution install from .hylla/constitutions.json. Edit the JSON, never these lines. -->";
const END: &str = "<!-- constitution:shared:end -->";
/// Hand-written text around the markers: a CRLF line and no final newline, kept byte for byte.
const AGENTS_BEFORE: &str = "# Agents\r\n\r\nHand-written rules before the shared ones.\n\n";
const AGENTS_AFTER: &str = "\n\nHand-written rules after them, with no final newline.";
/// The light rendering of `document()`'s shared constitution: no rule id, no source.
const SHARED_SECTION: &str = "\n\n# Shared contributor rules\n\nEvery agent reads these.\n\n## Rule shared-board\n\nBody of shared-board.\n\n## Rule shared-files\n\nBody of shared-files.\n\n";
const LEGACY_SHARED: &str = ".claude/constitution/shared.md";
const STAMP: &str = ".claude/constitution/stamp.json";
/// The record an install in progress keeps of what it owns.
const PENDING: &str = ".claude/constitution/install-pending.json";
/// Where the install writes AGENTS.md's new text before it moves it into place.
const AGENTS_TMP: &str = ".claude/constitution/AGENTS.tmp-install";
/// The record's own temporary copy.
const PENDING_TMP: &str = ".claude/constitution/install-pending.tmp-install";
const ORCH: &str = ".claude/constitution/roles/orch.md";
const ORCH_TMP: &str = ".claude/constitution/roles/orch.tmp-install";
const BUILD_SKILL: &str = ".claude/skills/build/SKILL.md";
const BUILD_TMP: &str = ".claude/skills/build/SKILL.tmp-install";
const STAMP_TMP: &str = ".claude/constitution/stamp.tmp-install";
const HOOK_TMP: &str = ".claude/constitution/bin/constitution-hook.tmp-install";
/// The line every refusal of a temporary copy ends with.
const REMOVE_BY_HAND: &str = "A person may remove it and run the install again.";

/// AGENTS.md as the checkout holds it, with `between` between its two marker lines.
fn agents_text(between: &str) -> String {
    format!("{AGENTS_BEFORE}{BEGIN}{between}{END}{AGENTS_AFTER}")
}

fn agents(root: &Path) -> String {
    fs::read_to_string(root.join("AGENTS.md")).expect("AGENTS.md")
}

/// A tempdir standing for a contributor's checkout: a git repository whose `.gitignore` ignores
/// what the install generates, as this repository's does, and whose AGENTS.md holds the two
/// marker lines with nothing between them yet.
fn checkout() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().expect("canonical tempdir");
    let git = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&root)
        .status()
        .expect("git init");
    assert!(git.success());
    fs::write(
        root.join(".gitignore"),
        ".claude/constitution/\n.claude/skills/build/\n.claude/skills/test/\n",
    )
    .expect("gitignore");
    fs::create_dir_all(root.join(".hylla")).expect(".hylla dir");
    fs::write(root.join("AGENTS.md"), agents_text("\n\n")).expect("AGENTS.md");
    (dir, root)
}

fn rule(id: &str) -> Value {
    json!({"id": id, "title": format!("Rule {id}"), "body": format!("Body of {id}."), "source": "fixture"})
}

/// A small valid document: the shared constitution, one orch constitution, and two skills.
fn document() -> Value {
    json!({
        "format": 1,
        "digest": "",
        "budget": {"max_tokens": 70000, "max_window_share": 0.15, "compact_window": 200000,
                   "hook_char_cap": 10000, "skill_description_cap": 1536},
        "roles": ["orch", "builder"],
        "constitutions": [
            {"id": "shared", "title": "Shared contributor rules", "shared": true,
             "index": "Every agent reads these.", "rules": [rule(SHARED_RULE), rule("shared-files")]},
            {"id": "orch", "title": "Orch authority and duties", "shared": false, "roles": ["orch"],
             "index": "The orchestrator's duties.", "rules": [rule(ORCH_RULE)]}
        ],
        "skills": [
            {"name": "build", "title": "Build", "trigger": "Use for implementation work.",
             "index": "How to build.", "requires": ["shared", "test"], "rules": [rule(BUILD_RULE)]},
            {"name": "test", "title": "Test", "trigger": "Use for test work.",
             "index": "How to test.", "requires": ["shared"], "rules": [rule("test-oracles")]}
        ]
    })
}

fn write_doc(root: &Path, doc: &Value) {
    fs::write(
        root.join(".hylla/constitutions.json"),
        serde_json::to_string_pretty(doc).unwrap(),
    )
    .expect("write document");
}

fn xtask(root: &Path, args: &[&str], stdin: &str, env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_xtask"));
    cmd.arg("constitution")
        .args(args)
        .arg("--root")
        .arg(root)
        .current_dir(root);
    run(cmd, stdin, env)
}

fn run(cmd: Command, stdin: &str, env: &[(&str, &str)]) -> Output {
    run_os(cmd, stdin, env.iter().map(|&(k, v)| (k, v.as_ref())))
}

fn run_os<'a>(
    mut cmd: Command,
    stdin: &str,
    env: impl IntoIterator<Item = (&'a str, &'a std::ffi::OsStr)>,
) -> Output {
    cmd.env_remove(ROLE_VAR)
        .env_remove(LEGACY_ROLE_VAR)
        .env_remove("CLAUDE_PROJECT_DIR");
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn xtask");
    let mut pipe = child.stdin.take().expect("stdin");
    let write_result = pipe.write_all(stdin.as_bytes());
    drop(pipe);
    let out = child.wait_with_output().expect("wait xtask");
    // A broken pipe only means the child ended or closed stdin unread; its exit and output are
    // the answer, and the caller asserts on them.
    if let Err(error) = write_result.or_else(|e| match e.kind() {
        std::io::ErrorKind::BrokenPipe => Ok(()),
        _ => Err(e),
    }) {
        panic!(
            "write stdin: {error}; exit {:?}: {}",
            out.status.code(),
            text(&out)
        );
    }
    out
}

#[test]
fn run_returns_the_exit_and_output_of_a_child_that_never_reads_stdin() {
    // Exceed pipe capacity so the write always meets the closed pipe.
    let input = "x".repeat(1024 * 1024);
    let mut cmd = Command::new("sh");
    cmd.args([
        "-c",
        "exec 0<&-; printf 'rejection stdout\\n'; printf 'immediate rejection diagnostic\\n' >&2; exit 23",
    ]);
    let out = run(cmd, &input, &[]);
    assert_eq!(out.status.code(), Some(23), "{}", text(&out));
    let said = text(&out);
    for expected in ["rejection stdout", "immediate rejection diagnostic"] {
        assert!(said.contains(expected), "missing {expected:?}: {said}");
    }
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// Seals `doc` into the checkout and returns the sealed document as written.
fn sealed(root: &Path, doc: &Value) -> Value {
    write_doc(root, doc);
    let out = xtask(root, &["seal"], "", &[]);
    assert!(out.status.success(), "seal: {}", text(&out));
    serde_json::from_str(&fs::read_to_string(root.join(".hylla/constitutions.json")).unwrap())
        .unwrap()
}

fn installed(root: &Path) {
    sealed(root, &document());
    let out = xtask(root, &["install"], "yes\n", &[]);
    assert!(out.status.success(), "install: {}", text(&out));
}

/// Runs the installed hook binary as Claude Code would: stdin JSON, project dir and role in env.
fn hook(root: &Path, role: Option<&str>) -> (Value, String) {
    hook_event(root, role, "startup")
}

fn hook_event(root: &Path, role: Option<&str>, source: &str) -> (Value, String) {
    let env = role.map(|r| (ROLE_VAR, r.as_ref()));
    hook_selectors(root, source, env.as_slice())
}

fn hook_selectors(
    root: &Path,
    source: &str,
    selectors: &[(&str, &std::ffi::OsStr)],
) -> (Value, String) {
    let bin = root.join(".claude/constitution/bin/constitution-hook");
    let mut cmd = Command::new(&bin);
    cmd.args(["constitution", "hook"]).current_dir(root);
    let env = [("CLAUDE_PROJECT_DIR", root.as_os_str())];
    let out = run_os(
        cmd,
        &json!({"hook_event_name":"SessionStart","source":source}).to_string(),
        env.into_iter().chain(selectors.iter().copied()),
    );
    assert!(
        out.status.success(),
        "the hook always answers in JSON: {}",
        text(&out)
    );
    let v: Value = serde_json::from_slice(&out.stdout).expect("hook stdout is JSON");
    let ctx = v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    (v, ctx)
}

fn refused(out: &Output, needle: &str) {
    assert!(
        !out.status.success(),
        "expected a refusal naming {needle:?}, got success: {}",
        text(out)
    );
    assert!(
        text(out).contains(needle),
        "refusal must name {needle:?}: {}",
        text(out)
    );
}

#[test]
fn check_passes_an_installed_document_and_reports_each_role() {
    let (_d, root) = checkout();
    installed(&root);
    let out = xtask(&root, &["check"], "", &[]);
    assert!(out.status.success(), "{}", text(&out));
    let said = text(&out);
    assert!(said.contains("orch") && said.contains("builder"), "{said}");
}

#[test]
fn hook_prefers_verifier_agent_type_over_legacy_orch_role() {
    let (_dir, root) = checkout();
    let mut doc = document();
    doc["roles"].as_array_mut().unwrap().push(json!("verifier"));
    doc["constitutions"].as_array_mut().unwrap().push(json!({
        "id": "verifier", "title": "Verifier duties", "shared": false, "roles": ["verifier"],
        "index": "Rules for verification.", "rules": [rule("verify-evidence")]
    }));
    sealed(&root, &doc);
    let install = xtask(&root, &["install"], "yes\n", &[]);
    assert!(install.status.success(), "{}", text(&install));

    let mut cmd = Command::new(root.join(".claude/constitution/bin/constitution-hook"));
    cmd.args(["constitution", "hook"]).current_dir(&root);
    let out = run(
        cmd,
        r#"{"hook_event_name":"SessionStart","source":"startup"}"#,
        &[
            ("CLAUDE_PROJECT_DIR", root.to_str().unwrap()),
            (ROLE_VAR, "verifier"),
            (LEGACY_ROLE_VAR, "orch"),
        ],
    );
    assert!(out.status.success(), "{}", text(&out));
    let answer: Value = serde_json::from_slice(&out.stdout).expect("hook JSON");
    assert!(answer.get("systemMessage").is_none(), "{answer}");
    let ctx = answer["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .expect("role context");
    assert!(ctx.contains("Body of verify-evidence."), "{ctx}");
    assert!(!ctx.contains(ORCH_RULE), "{ctx}");
}

/// What check measures against the hook cap is exactly what the installed hook sends, header
/// included, for a role with its own file and for one with only the shared constitution.
#[test]
fn check_measures_the_context_the_hook_sends() {
    let (_d, root) = checkout();
    installed(&root);
    let out = xtask(&root, &["check"], "", &[]);
    assert!(out.status.success(), "{}", text(&out));
    let said = text(&out);
    for role in ["orch", "builder"] {
        let (answer, ctx) = hook(&root, Some(role));
        assert!(answer.get("systemMessage").is_none(), "{answer}");
        let want = format!("{role}: ~");
        let line = said
            .lines()
            .find(|l| l.trim_start().starts_with(&want))
            .unwrap_or_else(|| panic!("no line for {role}: {said}"));
        assert!(
            line.contains(&format!("hook context {} chars", ctx.chars().count())),
            "{line}"
        );
    }
}

/// Check reads AGENTS.md, not only the document: stale marked lines fail it.
#[test]
fn check_fails_when_the_marked_lines_differ_from_the_document() {
    let (_d, root) = checkout();
    installed(&root);
    fs::write(
        root.join("AGENTS.md"),
        agents_text("\n\nedited by hand\n\n"),
    )
    .unwrap();
    let out = xtask(&root, &["check"], "", &[]);
    refused(
        &out,
        "AGENTS.md: its marked lines differ from .hylla/constitutions.json",
    );
    refused(&out, "cargo xtask constitution install");
    let (_d, root) = checkout();
    sealed(&root, &document());
    refused(
        &xtask(&root, &["check"], "", &[]),
        "AGENTS.md: its marked lines differ",
    );
}

#[test]
fn check_passes_after_an_install_and_text_outside_the_markers_is_free() {
    let (_d, root) = checkout();
    installed(&root);
    let out = xtask(&root, &["check"], "", &[]);
    assert!(out.status.success(), "{}", text(&out));
    fs::write(
        root.join("AGENTS.md"),
        format!(
            "{}\nOne more hand-written line.\n",
            agents_text(SHARED_SECTION)
        ),
    )
    .unwrap();
    let out = xtask(&root, &["check"], "", &[]);
    assert!(out.status.success(), "{}", text(&out));
}

#[test]
fn check_fails_without_agents_md_or_with_refused_markers() {
    for (content, needle) in [
        (None, "AGENTS.md is missing"),
        (
            Some(format!("{AGENTS_BEFORE}{BEGIN}{SHARED_SECTION}")),
            "the end marker line is missing",
        ),
        (
            Some(format!("{BEGIN}\n{}", agents_text(SHARED_SECTION))),
            "the begin marker line appears more than once",
        ),
    ] {
        let (_d, root) = checkout();
        installed(&root);
        match content {
            Some(text) => fs::write(root.join("AGENTS.md"), text).unwrap(),
            None => fs::remove_file(root.join("AGENTS.md")).unwrap(),
        }
        let out = xtask(&root, &["check"], "", &[]);
        refused(&out, "AGENTS.md");
        refused(&out, needle);
    }
}

/// The SessionStart command exactly as this repository's tracked settings declare it.
fn tracked_hook_command() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.claude/settings.json");
    let settings: Value =
        serde_json::from_str(&fs::read_to_string(&path).expect("tracked settings")).unwrap();
    let found: Vec<String> = settings["hooks"]["SessionStart"]
        .as_array()
        .expect("a SessionStart list")
        .iter()
        .flat_map(|entry| entry["hooks"].as_array().cloned().unwrap_or_default())
        .filter_map(|h| h["command"].as_str().map(str::to_owned))
        .filter(|c| c.contains("constitution-hook"))
        .collect();
    assert_eq!(found.len(), 1, "one constitution hook command: {found:?}");
    found[0].clone()
}

/// Runs the tracked command as Claude Code would, by `sh -c` with the project dir in env.
fn run_tracked_command(root: &Path, role: Option<&str>) -> Value {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", &tracked_hook_command()]).current_dir(root);
    let mut env = vec![("CLAUDE_PROJECT_DIR", root.to_str().unwrap())];
    if let Some(r) = role {
        env.push((ROLE_VAR, r));
    }
    let out = run(
        cmd,
        r#"{"hook_event_name":"SessionStart","source":"startup"}"#,
        &env,
    );
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "the tracked command printed no JSON ({e}); exit {:?}: {}",
            out.status.code(),
            text(&out)
        )
    })
}

/// A checkout with no install has no hook binary: the tracked command still warns loudly, on
/// screen and in context, as every other failure does; once installed it gives the role's rules.
#[test]
fn the_tracked_hook_command_warns_in_a_checkout_with_no_install() {
    let (_d, root) = checkout();
    let v = run_tracked_command(&root, Some("orch"));
    for field in [
        v["systemMessage"].as_str(),
        v["hookSpecificOutput"]["additionalContext"].as_str(),
    ] {
        assert!(
            field
                .unwrap_or_default()
                .starts_with("CONSTITUTION NOT LOADED"),
            "{v}"
        );
    }
    assert_failure_audience(
        Some("orch"),
        v["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap(),
    );
    installed(&root);
    let v = run_tracked_command(&root, Some("orch"));
    let ctx = v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap_or_default();
    assert!(ctx.starts_with("Role orch:"), "{v}");
}

/// The skill listing shares one budget with every skill a session sees, so check reports our
/// part of it, and refuses nothing for it: names "build" and "test" (9) plus their triggers (46).
#[test]
fn check_reports_the_skills_share_of_the_listing_budget() {
    let (_d, root) = checkout();
    installed(&root);
    let out = xtask(&root, &["check"], "", &[]);
    assert!(out.status.success(), "{}", text(&out));
    let said = text(&out);
    assert!(
        said.contains("skill listing: 2 skills, 55 chars of names and descriptions, of about 8000"),
        "{said}"
    );
}

/// Only the hook reads the role: every other verb answers the same with it set as without.
#[test]
fn the_role_variable_changes_no_verb_but_the_hook() {
    let (_d, root) = checkout();
    sealed(&root, &document());
    for args in [&["check"][..], &["install"][..]] {
        let plain = xtask(&root, args, "no\n", &[]);
        let roled = xtask(
            &root,
            args,
            "no\n",
            &[(ROLE_VAR, "builder"), (LEGACY_ROLE_VAR, "orch")],
        );
        assert_eq!(plain.status.code(), roled.status.code(), "{args:?}");
        assert_eq!(text(&plain), text(&roled), "{args:?}");
    }
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut readers = Vec::new();
    for entry in fs::read_dir(&src).unwrap() {
        let path = entry.unwrap().path();
        if fs::read_to_string(&path)
            .unwrap_or_default()
            .contains(&format!("\"{ROLE_VAR}\""))
        {
            readers.push(path.file_name().unwrap().to_string_lossy().into_owned());
        }
    }
    assert_eq!(
        readers,
        ["constitution.rs"],
        "only the constitution module names the role variable"
    );
}

#[test]
fn check_refuses_an_unknown_field() {
    let (_d, root) = checkout();
    let mut doc = document();
    doc["constitutions"][0]["shraed"] = json!(true);
    write_doc(&root, &doc);
    refused(&xtask(&root, &["check"], "", &[]), "shraed");
}

#[test]
fn check_refuses_a_digest_that_does_not_match_the_content() {
    let (_d, root) = checkout();
    let mut doc = sealed(&root, &document());
    doc["constitutions"][0]["rules"][0]["body"] = json!("Changed after sealing.");
    write_doc(&root, &doc);
    refused(&xtask(&root, &["check"], "", &[]), "digest");
}

#[test]
fn check_refuses_a_requirement_that_names_nothing() {
    let (_d, root) = checkout();
    let mut doc = document();
    doc["skills"][0]["requires"] = json!(["shared", "nowhere"]);
    sealed(&root, &doc);
    refused(&xtask(&root, &["check"], "", &[]), "nowhere");
}

#[test]
fn check_refuses_a_name_that_is_not_a_plain_slug() {
    let (_d, root) = checkout();
    let mut doc = document();
    doc["skills"][1]["name"] = json!("../escape");
    doc["skills"][0]["requires"] = json!(["shared"]);
    sealed(&root, &doc);
    refused(&xtask(&root, &["check"], "", &[]), "../escape");
}

#[test]
fn check_refuses_a_role_over_the_token_budget() {
    let (_d, root) = checkout();
    let mut doc = document();
    doc["budget"]["max_tokens"] = json!(10);
    sealed(&root, &doc);
    refused(&xtask(&root, &["check"], "", &[]), "budget");
}

#[test]
fn check_refuses_a_role_file_over_the_hook_cap() {
    let (_d, root) = checkout();
    let mut doc = document();
    doc["constitutions"][1]["rules"][0]["body"] = json!("x".repeat(12_000));
    sealed(&root, &doc);
    refused(
        &xtask(&root, &["check"], "", &[]),
        "over the hook cap of 10000",
    );
}

#[test]
fn install_writes_nothing_unless_accepted() {
    let (_d, root) = checkout();
    sealed(&root, &document());
    for answer in ["", "no\n", "y\n", "YES please\n"] {
        let out = xtask(&root, &["install"], answer, &[]);
        assert!(
            !out.status.success(),
            "answer {answer:?} must not install: {}",
            text(&out)
        );
        assert!(
            text(&out).contains("write AGENTS.md between its marker lines"),
            "the plan is shown first: {}",
            text(&out)
        );
        assert!(
            !root.join(".claude").exists(),
            "answer {answer:?} wrote something"
        );
        assert_eq!(
            agents(&root),
            agents_text("\n\n"),
            "answer {answer:?} changed AGENTS.md"
        );
    }
}

#[test]
fn install_writes_exactly_its_files_once_accepted() {
    let (_d, root) = checkout();
    installed(&root);
    assert_eq!(agents(&root), agents_text(SHARED_SECTION));
    assert!(
        !root.join(LEGACY_SHARED).exists(),
        "the shared rules live in AGENTS.md alone"
    );
    let orch = fs::read_to_string(root.join(".claude/constitution/roles/orch.md")).unwrap();
    assert!(
        orch.contains(ORCH_RULE) && !orch.contains(SHARED_RULE),
        "{orch}"
    );
    let build = fs::read_to_string(root.join(".claude/skills/build/SKILL.md")).unwrap();
    assert!(
        build.starts_with("---\nname: build\ndescription: Use for implementation work.\n---\n"),
        "{build}"
    );
    assert!(build.contains(BUILD_RULE), "{build}");
    assert!(root.join(".claude/skills/test/SKILL.md").is_file());
    assert!(root.join(".claude/constitution/stamp.json").is_file());
    assert!(
        root.join(".claude/constitution/bin/constitution-hook")
            .is_file()
    );
    assert!(
        !root.join(".claude/constitution/roles/builder.md").exists(),
        "builder has no role file"
    );
    let stamp: Value = serde_json::from_str(
        &fs::read_to_string(root.join(".claude/constitution/stamp.json")).unwrap(),
    )
    .unwrap();
    let named: Vec<&str> = stamp["files"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        named,
        [
            ".claude/constitution/roles/orch.md",
            ".claude/skills/build/SKILL.md",
            ".claude/skills/test/SKILL.md"
        ],
        "the stamp names only what a later install may remove"
    );
}

/// Every byte outside the markers stays: the CRLF line, the blank lines, the missing final newline.
#[test]
fn install_writes_the_section_and_keeps_every_byte_outside_the_markers() {
    let (_d, root) = checkout();
    let before = "Before.\r\nA CRLF line, then the markers.\r\n";
    let after = "\r\nAfter, no final newline";
    fs::write(
        root.join("AGENTS.md"),
        format!("{before}{BEGIN}\nstale text\n{END}{after}"),
    )
    .unwrap();
    installed(&root);
    assert_eq!(
        agents(&root),
        format!("{before}{BEGIN}{SHARED_SECTION}{END}{after}")
    );
    let section = agents(&root);
    assert!(
        !section.contains("(rule ") && !section.contains("Source:"),
        "{section}"
    );
}

#[test]
fn install_refuses_a_missing_agents_md_or_refused_markers_before_asking() {
    for (name, content) in [
        ("missing", None),
        ("no end marker", Some(format!("{AGENTS_BEFORE}{BEGIN}\n\n"))),
        (
            "two begin markers",
            Some(format!("{BEGIN}\n{}", agents_text("\n\n"))),
        ),
        (
            "a marker inside a line",
            Some(format!("See {BEGIN}\n\n{END}\n")),
        ),
    ] {
        let (_d, root) = checkout();
        sealed(&root, &document());
        match &content {
            Some(text) => fs::write(root.join("AGENTS.md"), text).unwrap(),
            None => fs::remove_file(root.join("AGENTS.md")).unwrap(),
        }
        let out = xtask(&root, &["install"], "yes\n", &[]);
        refused(&out, "AGENTS.md");
        assert!(
            !text(&out).contains("Type yes"),
            "{name}: asked before refusing: {}",
            text(&out)
        );
        assert!(!root.join(".claude").exists(), "{name}: wrote something");
        assert_eq!(
            fs::read_to_string(root.join("AGENTS.md")).ok(),
            content,
            "{name}: AGENTS.md changed"
        );
    }
}

#[test]
fn install_refuses_a_rule_that_holds_a_marker_line() {
    let (_d, root) = checkout();
    let mut doc = document();
    doc["constitutions"][0]["rules"][0]["body"] = json!(format!("A rule.\n{END}\nMore."));
    sealed(&root, &doc);
    refused(&xtask(&root, &["install"], "yes\n", &[]), "marker");
    assert!(
        !root.join(".claude").exists(),
        "a refused install writes nothing"
    );
    assert_eq!(agents(&root), agents_text("\n\n"));
}

/// A stamp from an install that still wrote the shared file is trusted, so its copy goes.
#[test]
fn an_install_over_an_older_install_removes_its_shared_file() {
    let (_d, root) = checkout();
    installed(&root);
    let legacy = "# The shared rules, as an older install wrote them\n";
    fs::write(root.join(LEGACY_SHARED), legacy).unwrap();
    let path = root.join(".claude/constitution/stamp.json");
    let mut stamp: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let digest: String = {
        use sha2::{Digest, Sha256};
        Sha256::digest(legacy.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    stamp["files"][LEGACY_SHARED] = json!(digest);
    fs::write(&path, serde_json::to_string(&stamp).unwrap()).unwrap();
    let out = xtask(&root, &["install"], "yes\n", &[]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains(&format!("remove {LEGACY_SHARED}")),
        "{}",
        text(&out)
    );
    assert!(!root.join(LEGACY_SHARED).exists());
    assert_eq!(agents(&root), agents_text(SHARED_SECTION));
    let (v, ctx) = hook(&root, Some("orch"));
    assert!(v.get("systemMessage").is_none(), "{v}");
    assert!(ctx.contains(ORCH_RULE), "{v}");
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

/// The SHA-256 of `bytes`, as the install writes digests.
fn sha(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The digests the stamp names, one per path, as a pending record holds them.
fn stamped_digests(root: &Path) -> BTreeMap<String, BTreeSet<String>> {
    let stamp = read_json(&root.join(STAMP));
    let mut digests: BTreeMap<_, _> = stamp["files"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(path, digest)| {
            let digest = digest.as_str().unwrap().to_owned();
            (path.clone(), BTreeSet::from([digest]))
        })
        .collect();
    digests.insert(
        ".claude/constitution/bin/constitution-hook".into(),
        BTreeSet::from([stamp["hook_digest"].as_str().unwrap().to_owned()]),
    );
    digests
}

/// The temporary copies an install of the stamped files writes through: one beside each file,
/// beside the stamp, the record and the hook binary, and AGENTS.md's.
fn written_copies(root: &Path) -> BTreeSet<String> {
    let mut copies: BTreeSet<String> = stamped_digests(root)
        .keys()
        .map(|rel| {
            Path::new(rel)
                .with_extension("tmp-install")
                .to_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    copies.extend([STAMP_TMP, PENDING_TMP, HOOK_TMP, AGENTS_TMP].map(str::to_owned));
    copies
}

/// A pending record, byte for byte as the install writes it: its fields in this order.
fn record_text(files: &BTreeMap<String, BTreeSet<String>>, copies: &BTreeSet<String>) -> String {
    #[derive(serde::Serialize)]
    struct Record<'a> {
        files: &'a BTreeMap<String, BTreeSet<String>>,
        copies: &'a BTreeSet<String>,
    }
    serde_json::to_string_pretty(&Record { files, copies }).unwrap() + "\n"
}

/// The record at PENDING: its files and its copies.
fn read_record(root: &Path) -> (BTreeMap<String, BTreeSet<String>>, BTreeSet<String>) {
    let record = read_json(&root.join(PENDING));
    let files = serde_json::from_value(record["files"].clone()).unwrap();
    let copies = serde_json::from_value(record["copies"].clone()).unwrap();
    (files, copies)
}

/// Changes the copies the record names.
fn edit_record_copies(root: &Path, change: impl FnOnce(&mut BTreeSet<String>)) {
    let (files, mut copies) = read_record(root);
    change(&mut copies);
    fs::write(root.join(PENDING), record_text(&files, &copies)).unwrap();
}

/// What an install cut off after it removed the old stamp leaves: no stamp, its files on disk,
/// and the pending record it wrote. The stamp before it also named the legacy shared file.
fn cut_off(root: &Path) {
    installed(root);
    let legacy = "# The shared rules, as an older install wrote them\n";
    fs::write(root.join(LEGACY_SHARED), legacy).unwrap();
    let copies = written_copies(root);
    let mut owned = stamped_digests(root);
    owned.insert(
        LEGACY_SHARED.into(),
        BTreeSet::from([sha(legacy.as_bytes())]),
    );
    fs::write(root.join(PENDING), record_text(&owned, &copies)).unwrap();
    fs::remove_file(root.join(STAMP)).unwrap();
}

#[test]
fn an_existing_hook_requires_ownership_of_the_final_path() {
    let (_d, root) = checkout();
    sealed(&root, &document());
    let hook = root.join(".claude/constitution/bin/constitution-hook");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, b"unowned hook").unwrap();
    let out = xtask(&root, &["install"], "yes\n", &[]);
    refused(&out, "constitution-hook");
    assert_eq!(fs::read(&hook).unwrap(), b"unowned hook");
    assert!(!root.join(PENDING).exists());
    assert!(!root.join(STAMP).exists());
    assert!(!root.join(ORCH).exists());
}

/// A stamp can name a file that is already gone; removing it again is done, not an error.
#[test]
fn an_install_over_a_stamp_that_names_a_file_already_gone_succeeds() {
    let (_d, root) = checkout();
    installed(&root);
    let path = root.join(STAMP);
    let mut stamp = read_json(&path);
    stamp["files"][LEGACY_SHARED] = json!("0".repeat(64));
    fs::write(&path, stamp.to_string()).unwrap();
    assert!(!root.join(LEGACY_SHARED).exists());
    let out = xtask(&root, &["install"], "yes\n", &[]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains(&format!(
            "remove {LEGACY_SHARED} (an earlier install wrote it; this install does not)"
        )),
        "{}",
        text(&out)
    );
    let stamp = read_json(&path);
    assert!(stamp["files"].get(LEGACY_SHARED).is_none(), "{stamp}");
    assert!(!root.join(PENDING).exists());
    let (v, ctx) = hook(&root, Some("orch"));
    assert!(v.get("systemMessage").is_none(), "{v}");
    assert!(ctx.contains(ORCH_RULE), "{v}");
}

#[test]
fn the_next_install_finishes_an_install_that_was_cut_off() {
    let (_d, root) = checkout();
    cut_off(&root);
    let (v, ctx) = hook(&root, Some("orch"));
    warned(&v, &ctx, "no install");
    let out = xtask(&root, &["install"], "yes\n", &[]);
    assert!(out.status.success(), "{}", text(&out));
    let remove = format!("  remove {LEGACY_SHARED}");
    for line in [
        "  finish the install that was cut off (5 files it owned)",
        remove.as_str(),
    ] {
        assert!(text(&out).contains(line), "{line:?}: {}", text(&out));
    }
    assert!(!root.join(LEGACY_SHARED).exists());
    assert!(!root.join(PENDING).exists());
    assert!(root.join(STAMP).is_file());
    assert_eq!(agents(&root), agents_text(SHARED_SECTION));
    let (v, ctx) = hook(&root, Some("orch"));
    assert!(v.get("systemMessage").is_none(), "{v}");
    assert!(ctx.contains(ORCH_RULE), "{v}");
}

#[test]
fn a_cut_off_install_stays_as_it_is_unless_the_next_one_is_accepted() {
    let (_d, root) = checkout();
    cut_off(&root);
    let paths = [
        PENDING,
        LEGACY_SHARED,
        ".claude/constitution/roles/orch.md",
        ".claude/skills/build/SKILL.md",
        ".claude/skills/test/SKILL.md",
        ".claude/constitution/bin/constitution-hook",
        "AGENTS.md",
    ];
    let before: Vec<_> = paths.iter().map(|p| fs::read(root.join(p)).ok()).collect();
    let out = xtask(&root, &["install"], "no\n", &[]);
    refused(&out, "not accepted; nothing written");
    refused(
        &out,
        "finish the install that was cut off (5 files it owned)",
    );
    let after: Vec<_> = paths.iter().map(|p| fs::read(root.join(p)).ok()).collect();
    assert_eq!(before, after);
    assert!(before.iter().all(Option::is_some));
    assert!(!root.join(STAMP).exists());
}

#[test]
fn install_refuses_a_pending_record_it_cannot_trust_and_writes_nothing() {
    for (record, needle) in [
        (
            r#"{"files":{"../outside.md":[]},"copies":[]}"#,
            "which no install writes",
        ),
        (
            r#"{"files":{},"copies":["../outside.tmp-install"]}"#,
            "which no install writes",
        ),
        ("not json", "parsing"),
        (
            r#"{"files":[".claude/skills/build/SKILL.md"],"copies":[]}"#,
            "parsing",
        ),
        // The older shape names no copies, so it cannot say which copies it wrote.
        (
            r#"{"files":{".claude/skills/build/SKILL.md":[]}}"#,
            "missing field `copies`",
        ),
    ] {
        let (_d, root) = checkout();
        sealed(&root, &document());
        fs::create_dir_all(root.join(".claude/constitution")).unwrap();
        fs::write(root.join(PENDING), record).unwrap();
        let out = xtask(&root, &["install"], "yes\n", &[]);
        refused(&out, PENDING);
        refused(&out, needle);
        assert!(!text(&out).contains("Type yes"), "{}", text(&out));
        assert_eq!(fs::read_to_string(root.join(PENDING)).unwrap(), record);
        let left: Vec<_> = fs::read_dir(root.join(".claude/constitution"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(left, ["install-pending.json"], "{record}: wrote something");
        assert!(!root.join(".claude/skills").exists(), "{record}");
        assert_eq!(agents(&root), agents_text("\n\n"));
    }
}

/// Asserts the install refused `rel` before its question and left it as it is.
fn refused_before_asking(out: &Output, rel: &str) {
    refused(out, rel);
    refused(out, "it is left as it is");
    assert!(!text(out).contains("Type yes"), "{}", text(out));
}

/// Every temporary copy left under `.claude`.
fn copies_left(root: &Path) -> Vec<PathBuf> {
    let mut left = Vec::new();
    let mut dirs = vec![root.join(".claude")];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.to_string_lossy().ends_with(".tmp-install") {
                left.push(path);
            }
        }
    }
    left
}

/// What the install writes at `rel` for `doc`, read from a checkout of its own.
fn installed_bytes(doc: &Value, rel: &str) -> Vec<u8> {
    let (_d, root) = checkout();
    sealed(&root, doc);
    let out = xtask(&root, &["install"], "yes\n", &[]);
    assert!(out.status.success(), "install: {}", text(&out));
    fs::read(root.join(rel)).unwrap()
}

/// Asserts the install refused the temporary copy `rel` before its question, left it as it is,
/// and said that a person may remove it.
fn copy_refused(out: &Output, rel: &str) {
    refused_before_asking(out, rel);
    refused(out, REMOVE_BY_HAND);
}

/// With no record, nothing names a file at a temporary path: even an empty one, which is the
/// start of anything, is kept.
#[test]
fn with_no_record_any_temporary_copy_is_refused_and_kept() {
    for leftover in [AGENTS_TMP, ORCH_TMP] {
        for content in ["", "bytes no install wrote"] {
            let (_d, root) = checkout();
            sealed(&root, &document());
            fs::create_dir_all(root.join(leftover).parent().unwrap()).unwrap();
            fs::write(root.join(leftover), content).unwrap();
            let out = xtask(&root, &["install"], "yes\n", &[]);
            copy_refused(&out, leftover);
            refused(&out, "no install record names it");
            assert_eq!(
                fs::read_to_string(root.join(leftover)).unwrap(),
                content,
                "{leftover}"
            );
            for path in [
                STAMP,
                PENDING,
                ORCH,
                ".claude/constitution/bin",
                ".claude/skills",
            ] {
                assert!(!root.join(path).exists(), "{leftover}: wrote {path}");
            }
            assert_eq!(agents(&root), agents_text("\n\n"));
        }
    }
}

#[cfg(unix)]
#[test]
fn install_refuses_a_link_at_a_temporary_path_and_follows_none() {
    for leftover in [AGENTS_TMP, ORCH_TMP] {
        for with_record in [false, true] {
            let (_d, root) = checkout();
            if with_record {
                cut_off(&root);
            } else {
                sealed(&root, &document());
                fs::create_dir_all(root.join(leftover).parent().unwrap()).unwrap();
            }
            let outside = root.join("outside.txt");
            fs::write(&outside, "kept").unwrap();
            std::os::unix::fs::symlink(&outside, root.join(leftover)).unwrap();
            let agents_before = agents(&root);
            let record = fs::read(root.join(PENDING)).ok();
            let out = xtask(&root, &["install"], "yes\n", &[]);
            copy_refused(&out, leftover);
            refused(&out, "is a link");
            assert!(
                fs::symlink_metadata(root.join(leftover))
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
            assert_eq!(fs::read_to_string(&outside).unwrap(), "kept");
            assert_eq!(agents(&root), agents_before);
            assert_eq!(fs::read(root.join(PENDING)).ok(), record);
            assert!(!root.join(STAMP).exists());
        }
    }
}

/// A copy cut off while it was written holds the start of what the install writes there. The
/// record names it, so the next install replaces it and leaves none: beside a file, AGENTS.md's,
/// the record's own, the stamp's and the hook binary's.
#[test]
fn with_a_record_a_named_copy_holding_a_prefix_is_replaced() {
    let orch = installed_bytes(&document(), ORCH);
    let skill = installed_bytes(&document(), BUILD_SKILL);
    let stamp = installed_bytes(&document(), STAMP);
    let hook = fs::read(env!("CARGO_BIN_EXE_xtask")).unwrap();
    let (_d, root) = checkout();
    cut_off(&root);
    let record = fs::read(root.join(PENDING)).unwrap();
    fs::create_dir_all(root.join(HOOK_TMP).parent().unwrap()).unwrap();
    for (copy, bytes) in [
        (ORCH_TMP, &orch[..orch.len() / 2]),
        (BUILD_TMP, &skill[..]),
        (AGENTS_TMP, &[][..]),
        (PENDING_TMP, &record[..record.len() / 2]),
        (STAMP_TMP, &stamp[..stamp.len() / 2]),
        (HOOK_TMP, &hook[..64]),
    ] {
        fs::write(root.join(copy), bytes).unwrap();
    }
    let out = xtask(&root, &["install"], "yes\n", &[]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(copies_left(&root), Vec::<PathBuf>::new());
    assert_eq!(fs::read(root.join(ORCH)).unwrap(), orch);
    assert_eq!(fs::read(root.join(BUILD_SKILL)).unwrap(), skill);
    assert_eq!(fs::read(root.join(STAMP)).unwrap(), stamp);
    assert!(!root.join(PENDING).exists());
    assert_eq!(agents(&root), agents_text(SHARED_SECTION));
    let (v, ctx) = hook_event(&root, Some("orch"), "startup");
    assert!(v.get("systemMessage").is_none(), "{v}");
    assert!(ctx.contains(ORCH_RULE), "{v}");
}

/// The record is the ownership; a prefix only shows that nothing unknown is lost. A copy the
/// record does not name is kept even when it is a prefix, and a named one that is no prefix too.
#[test]
fn with_a_record_an_unnamed_copy_or_one_that_is_no_prefix_is_refused_and_kept() {
    let orch = installed_bytes(&document(), ORCH);
    for (drop_name, content, needle) in [
        (
            true,
            &orch[..orch.len() / 2],
            "the cut-off install's record does not name",
        ),
        (true, &[][..], "the cut-off install's record does not name"),
        (
            false,
            &b"not the start of orch.md"[..],
            "holds bytes this install would not write there",
        ),
    ] {
        let (_d, root) = checkout();
        cut_off(&root);
        if drop_name {
            edit_record_copies(&root, |copies| {
                assert!(copies.remove(ORCH_TMP));
            });
        }
        fs::write(root.join(ORCH_TMP), content).unwrap();
        let record = fs::read(root.join(PENDING)).unwrap();
        let before = fs::read(root.join(ORCH)).unwrap();
        let out = xtask(&root, &["install"], "yes\n", &[]);
        copy_refused(&out, ORCH_TMP);
        refused(&out, needle);
        assert_eq!(fs::read(root.join(ORCH_TMP)).unwrap(), content);
        assert_eq!(fs::read(root.join(PENDING)).unwrap(), record);
        assert_eq!(fs::read(root.join(ORCH)).unwrap(), before);
        assert!(root.join(LEGACY_SHARED).exists());
        assert!(!root.join(STAMP).exists());
    }
}

/// An install of a newer document cut off between its writes: the record names the old bytes and
/// the new, the build skill already holds the new, orch.md still the old, and its copy is half
/// written.
#[test]
fn the_next_install_finishes_a_cut_off_install_whose_files_hold_old_and_new_bytes() {
    let (_d, root) = checkout();
    installed(&root);
    let mut newer = document();
    newer["constitutions"][1]["rules"][0]["body"] = json!("A newer orch rule.");
    newer["skills"][0]["rules"][0]["body"] = json!("A newer build rule.");
    let new_orch = installed_bytes(&newer, ORCH);
    let new_skill = installed_bytes(&newer, BUILD_SKILL);
    let old_orch = fs::read(root.join(ORCH)).unwrap();
    let copies = written_copies(&root);
    let mut owned = stamped_digests(&root);
    owned.get_mut(ORCH).unwrap().insert(sha(&new_orch));
    owned.get_mut(BUILD_SKILL).unwrap().insert(sha(&new_skill));
    sealed(&root, &newer);
    fs::write(root.join(PENDING), record_text(&owned, &copies)).unwrap();
    fs::remove_file(root.join(STAMP)).unwrap();
    fs::write(root.join(BUILD_SKILL), &new_skill).unwrap();
    fs::write(root.join(ORCH_TMP), &new_orch[..new_orch.len() / 2]).unwrap();
    assert_eq!(fs::read(root.join(ORCH)).unwrap(), old_orch);
    let out = xtask(&root, &["install"], "yes\n", &[]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(fs::read(root.join(ORCH)).unwrap(), new_orch);
    assert_eq!(fs::read(root.join(BUILD_SKILL)).unwrap(), new_skill);
    assert!(!root.join(PENDING).exists());
    assert_eq!(copies_left(&root), Vec::<PathBuf>::new());
    let (v, ctx) = hook(&root, Some("orch"));
    assert!(v.get("systemMessage").is_none(), "{v}");
    assert!(ctx.contains("A newer orch rule."), "{v}");
}

/// The stamp is gone, so no finished install vouches for orch.md: bytes the record does not
/// name there are kept.
#[test]
fn install_refuses_a_recorded_file_a_person_replaced_and_keeps_the_record() {
    let (_d, root) = checkout();
    cut_off(&root);
    fs::write(root.join(ORCH), "a person's own orch file").unwrap();
    let record = fs::read(root.join(PENDING)).unwrap();
    let others = [LEGACY_SHARED, BUILD_SKILL, "AGENTS.md"];
    let before: Vec<_> = others.iter().map(|p| fs::read(root.join(p)).ok()).collect();
    let out = xtask(&root, &["install"], "yes\n", &[]);
    refused_before_asking(&out, ORCH);
    refused(&out, "holds bytes no install wrote");
    assert_eq!(
        fs::read_to_string(root.join(ORCH)).unwrap(),
        "a person's own orch file"
    );
    assert_eq!(fs::read(root.join(PENDING)).unwrap(), record);
    assert!(!root.join(STAMP).exists());
    let after: Vec<_> = others.iter().map(|p| fs::read(root.join(p)).ok()).collect();
    assert_eq!(before, after);
    assert!(before.iter().all(Option::is_some));
}

/// A removal writes nothing through its copy, so only an empty leftover the record names goes.
#[test]
fn a_leftover_copy_beside_a_removed_file_goes_only_when_named_and_empty() {
    let copy = ".claude/constitution/shared.tmp-install";
    // The record does not name it: kept, even empty.
    let (_d, root) = checkout();
    cut_off(&root);
    fs::write(root.join(copy), "").unwrap();
    let out = xtask(&root, &["install"], "yes\n", &[]);
    copy_refused(&out, copy);
    refused(&out, "the cut-off install's record does not name");
    assert_eq!(fs::read(root.join(copy)).unwrap(), b"");
    assert!(root.join(LEGACY_SHARED).exists());
    // The record names it: kept with bytes, replaced when empty.
    edit_record_copies(&root, |copies| {
        copies.insert(copy.to_owned());
    });
    fs::write(root.join(copy), "x").unwrap();
    let out = xtask(&root, &["install"], "yes\n", &[]);
    copy_refused(&out, copy);
    refused(&out, "holds bytes this install would not write there");
    assert_eq!(fs::read_to_string(root.join(copy)).unwrap(), "x");
    assert!(root.join(LEGACY_SHARED).exists());
    fs::write(root.join(copy), "").unwrap();
    let out = xtask(&root, &["install"], "yes\n", &[]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(!root.join(LEGACY_SHARED).exists());
    assert_eq!(copies_left(&root), Vec::<PathBuf>::new());
}

/// With no record, a copy beside a removal is kept, even empty.
#[test]
fn with_no_record_a_copy_beside_a_removed_file_is_refused() {
    let (_d, root) = checkout();
    installed(&root);
    let mut doc = document();
    doc["skills"].as_array_mut().unwrap().pop();
    doc["skills"][0]["requires"] = json!(["shared"]);
    sealed(&root, &doc);
    let copy = ".claude/skills/test/SKILL.tmp-install";
    fs::write(root.join(copy), "").unwrap();
    let out = xtask(&root, &["install"], "yes\n", &[]);
    copy_refused(&out, copy);
    refused(&out, "no install record names it");
    assert_eq!(fs::read(root.join(copy)).unwrap(), b"");
    assert!(root.join(".claude/skills/test/SKILL.md").exists());
}

/// AGENTS.md already holds its new text, so nothing is written through its copy: a named copy
/// holding the start of AGENTS.md is kept, as at a removal.
#[test]
fn with_a_record_agents_copy_is_kept_unless_empty_when_agents_md_is_kept() {
    let (_d, root) = checkout();
    cut_off(&root);
    let current = agents(&root);
    let content = &current.as_bytes()[..current.len() / 2];
    fs::write(root.join(AGENTS_TMP), content).unwrap();
    let record = fs::read(root.join(PENDING)).unwrap();
    let out = xtask(&root, &["install"], "yes\n", &[]);
    copy_refused(&out, AGENTS_TMP);
    refused(&out, "holds bytes this install would not write there");
    assert_eq!(fs::read(root.join(AGENTS_TMP)).unwrap(), content);
    assert_eq!(fs::read(root.join(PENDING)).unwrap(), record);
    assert_eq!(agents(&root), current);
}

/// Every refused path is named in one refusal, AGENTS.md's copy too.
#[test]
fn one_refusal_names_an_unknown_file_and_a_foreign_agents_copy() {
    let (_d, root) = checkout();
    cut_off(&root);
    fs::write(root.join(ORCH), "edited by hand").unwrap();
    fs::write(root.join(AGENTS_TMP), "not the start of AGENTS.md").unwrap();
    let out = xtask(&root, &["install"], "yes\n", &[]);
    refused_before_asking(&out, ORCH);
    copy_refused(&out, AGENTS_TMP);
    assert_eq!(
        fs::read_to_string(root.join(AGENTS_TMP)).unwrap(),
        "not the start of AGENTS.md"
    );
    assert_eq!(
        fs::read_to_string(root.join(ORCH)).unwrap(),
        "edited by hand"
    );
}

/// The last finished install wrote these paths, so a person's change there is named before the
/// question and the yes covers it. Without the yes nothing changes.
#[test]
fn a_stamped_file_changed_by_hand_is_named_before_the_question_and_replaced_after_yes() {
    let (_d, root) = checkout();
    installed(&root);
    let test_skill = ".claude/skills/test/SKILL.md";
    fs::write(root.join(ORCH), "edited by hand").unwrap();
    fs::write(root.join(test_skill), "edited by hand too").unwrap();
    // The next document no longer has the test skill, so its changed file is removed.
    let mut doc = document();
    doc["skills"].as_array_mut().unwrap().pop();
    doc["skills"][0]["requires"] = json!(["shared"]);
    sealed(&root, &doc);
    let orch = installed_bytes(&doc, ORCH);
    let stamp = fs::read(root.join(STAMP)).unwrap();
    let replaced = format!("  changed since the last install: will be replaced: {ORCH}");
    let removed = format!("  changed since the last install: will be removed: {test_skill}");
    let out = xtask(&root, &["install"], "no\n", &[]);
    refused(&out, "not accepted; nothing written");
    let said = text(&out);
    let question = said.find("Type yes to write them:").expect(&said);
    for line in [&replaced, &removed] {
        let at = said
            .find(line.as_str())
            .unwrap_or_else(|| panic!("{line:?}: {said}"));
        assert!(at < question, "{said}");
    }
    assert_eq!(
        fs::read_to_string(root.join(ORCH)).unwrap(),
        "edited by hand"
    );
    assert_eq!(
        fs::read_to_string(root.join(test_skill)).unwrap(),
        "edited by hand too"
    );
    assert_eq!(fs::read(root.join(STAMP)).unwrap(), stamp);
    assert!(!root.join(PENDING).exists());
    let out = xtask(&root, &["install"], "yes\n", &[]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains(&replaced), "{}", text(&out));
    assert_eq!(fs::read(root.join(ORCH)).unwrap(), orch);
    assert!(!root.join(test_skill).exists());
    assert!(!root.join(PENDING).exists());
    let (v, ctx) = hook(&root, Some("orch"));
    assert!(v.get("systemMessage").is_none(), "{v}");
    assert!(ctx.contains(ORCH_RULE), "{v}");
}

/// With no record, the record's own copy is no install's: kept, empty or holding the start of the
/// very record this install would write.
#[test]
fn with_no_record_the_records_own_copy_is_refused_and_kept() {
    let (_d, root) = checkout();
    installed(&root);
    let record = record_text(&stamped_digests(&root), &written_copies(&root));
    for content in ["", &record[..record.len() / 2]] {
        fs::write(root.join(PENDING_TMP), content).unwrap();
        let stamp = fs::read(root.join(STAMP)).unwrap();
        let orch = fs::read(root.join(ORCH)).unwrap();
        let out = xtask(&root, &["install"], "yes\n", &[]);
        copy_refused(&out, PENDING_TMP);
        refused(&out, "no install record names it");
        assert_eq!(fs::read_to_string(root.join(PENDING_TMP)).unwrap(), content);
        assert_eq!(fs::read(root.join(STAMP)).unwrap(), stamp);
        assert_eq!(fs::read(root.join(ORCH)).unwrap(), orch);
        assert!(!root.join(PENDING).exists());
    }
}

#[test]
fn the_printed_list_says_once_to_install_in_every_checkout() {
    let (_d, root) = checkout();
    sealed(&root, &document());
    let out = xtask(&root, &["install"], "no\n", &[]);
    let said = text(&out);
    let line = "Run this install once in every checkout: a hook from an older install does not read AGENTS.md.";
    assert_eq!(said.matches(line).count(), 1, "{said}");
    assert!(
        said.find(line).unwrap() < said.find("Type yes to write them:").unwrap(),
        "{said}"
    );
}

#[test]
fn install_refuses_to_overwrite_a_file_it_did_not_write() {
    let (_d, root) = checkout();
    sealed(&root, &document());
    fs::create_dir_all(root.join(".claude/skills/build")).unwrap();
    fs::write(
        root.join(".claude/skills/build/SKILL.md"),
        "someone else's skill",
    )
    .unwrap();
    refused(
        &xtask(&root, &["install"], "yes\n", &[]),
        ".claude/skills/build/SKILL.md",
    );
    assert_eq!(
        fs::read_to_string(root.join(".claude/skills/build/SKILL.md")).unwrap(),
        "someone else's skill"
    );
    assert!(
        !root.join(".claude/constitution").exists(),
        "a refused install writes nothing"
    );
}

#[test]
fn install_refuses_a_target_git_does_not_ignore() {
    let (_d, root) = checkout();
    fs::write(
        root.join(".gitignore"),
        ".claude/constitution/\n.claude/skills/build/\n",
    )
    .unwrap();
    sealed(&root, &document());
    refused(
        &xtask(&root, &["install"], "yes\n", &[]),
        ".claude/skills/test/SKILL.md is not ignored by git",
    );
    assert!(
        !root.join(".claude").exists(),
        "a refused install writes nothing"
    );
}

#[test]
fn install_refuses_a_role_over_its_budget() {
    let (_d, root) = checkout();
    let mut doc = document();
    doc["constitutions"][1]["rules"][0]["body"] = json!("x".repeat(12_000));
    sealed(&root, &doc);
    refused(
        &xtask(&root, &["install"], "yes\n", &[]),
        "over the hook cap",
    );
    assert!(
        !root.join(".claude").exists(),
        "a refused install writes nothing"
    );
}

#[test]
fn a_reinstall_removes_what_the_last_install_wrote_and_no_longer_ships() {
    let (_d, root) = checkout();
    installed(&root);
    let mut doc = document();
    doc["skills"].as_array_mut().unwrap().pop();
    doc["skills"][0]["requires"] = json!(["shared"]);
    sealed(&root, &doc);
    let out = xtask(&root, &["install"], "yes\n", &[]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("remove .claude/skills/test/SKILL.md"),
        "{}",
        text(&out)
    );
    assert!(
        text(&out).contains("keep  AGENTS.md (its marked lines already match)"),
        "{}",
        text(&out)
    );
    assert!(!root.join(".claude/skills/test/SKILL.md").exists());
    assert!(root.join(".claude/skills/build/SKILL.md").exists());
}

#[test]
fn the_hook_gives_a_role_its_own_rules_and_no_other_roles() {
    let (_d, root) = checkout();
    installed(&root);
    let (v, ctx) = hook(&root, Some("orch"));
    assert!(ctx.contains(ORCH_RULE), "{v}");
    assert!(ctx.contains("the shared rules are in AGENTS.md"), "{v}");
    assert!(!ctx.contains("shared.md"), "{v}");
    assert!(
        v.get("systemMessage").is_none(),
        "no warning when loaded: {v}"
    );
    let (v, ctx) = hook(&root, Some("builder"));
    assert!(
        !ctx.contains(ORCH_RULE),
        "builder must not get orch's rules: {v}"
    );
    assert!(ctx.contains("builder"), "{v}");
    assert_eq!(
        ctx,
        "Role builder: the shared rules in AGENTS.md are this role's whole constitution."
    );
    assert!(v.get("systemMessage").is_none(), "{v}");
}

fn assert_report_instructions(ctx: &str) {
    for instruction in [
        "Do no role duty until the constitution loads.",
        "look up your ticket",
        "one comment to your managing orch",
        "hylla_board_next",
        "card_id",
        "owner",
        "launch message",
        "terminal",
    ] {
        assert!(ctx.contains(instruction), "missing {instruction:?}: {ctx}");
    }
}

fn assert_failure_audience(role: Option<&str>, ctx: &str) {
    assert!(
        ctx.contains("Do no role duty until the constitution loads."),
        "{ctx}"
    );
    if role.is_some_and(|name| !name.is_empty()) {
        assert!(ctx.contains("Read the card first. If you already reported this failure there, do not report it again."), "{ctx}");
    }
    match role {
        Some("orch") => {
            for s in [
                "reuse your open Q card for this failure",
                "Call hylla_board_next. Use the card of your own standing duty row.",
                "If you have no standing duty row, use the newest card you wrote on.",
                "other orchs on the board",
                "new Q card",
                "one line that ends your turn",
            ] {
                assert!(ctx.contains(s), "{ctx}");
            }
            assert!(
                !ctx.contains("managing orch") && !ctx.contains("owner for the recipient"),
                "{ctx}"
            );
        }
        Some(role) if !role.is_empty() => assert_report_instructions(ctx),
        _ => {
            assert!(ctx.contains("terminal only"), "{ctx}");
            for s in ["board", "orch", "Q card"] {
                assert!(
                    !ctx.rsplit("Do no role duty").next().unwrap().contains(s),
                    "{ctx}"
                );
            }
        }
    }
}

#[test]
fn both_hook_failures_report_only_to_the_roles_audience() {
    let (_d, root) = checkout();
    for installed_but_stale in [false, true] {
        if installed_but_stale {
            installed(&root);
            fs::write(
                root.join("AGENTS.md"),
                agents_text("\n\nedited by hand\n\n"),
            )
            .unwrap();
        }
        for role in [
            Some("builder"),
            Some("verifier"),
            Some("orch"),
            Some("new-role"),
            Some(""),
            None,
        ] {
            let v = run_tracked_command(&root, role);
            let ctx = v["hookSpecificOutput"]["additionalContext"]
                .as_str()
                .unwrap();
            assert_failure_audience(role, ctx);
        }
    }
}

fn warned(v: &Value, ctx: &str, needle: &str) {
    assert!(ctx.contains(needle), "{ctx}");
    let msg = v["systemMessage"].as_str().unwrap_or_default();
    assert!(
        msg.contains("CONSTITUTION NOT LOADED") && msg.contains(needle),
        "{v}"
    );
    assert!(
        ctx.contains("CONSTITUTION NOT LOADED") && !ctx.contains(ORCH_RULE),
        "{v}"
    );
}

#[test]
fn the_hook_warns_with_no_role_and_never_picks_one() {
    let (_d, root) = checkout();
    installed(&root);
    let (v, ctx) = hook(&root, None);
    warned(&v, &ctx, ROLE_VAR);
    warned(&v, &ctx, LEGACY_ROLE_VAR);
}

#[test]
fn legacy_role_warns_without_changing_the_loaded_context() {
    let (_d, root) = checkout();
    installed(&root);
    let (_, expected) = hook(&root, Some("orch"));
    let (v, ctx) = hook_selectors(&root, "startup", &[(LEGACY_ROLE_VAR, "orch".as_ref())]);
    assert!(ctx.contains(ORCH_RULE), "{ctx}");
    assert_eq!(ctx, expected);
    let message = v["systemMessage"].as_str().expect("legacy warning");
    assert!(
        message.contains(LEGACY_ROLE_VAR) && message.contains(ROLE_VAR),
        "{v}"
    );
}

#[test]
fn invalid_agent_type_never_uses_the_legacy_role() {
    use std::ffi::OsStr;
    let (_d, root) = checkout();
    installed(&root);
    for value in [
        OsStr::new("intruder"),
        OsStr::new(""),
        #[cfg(unix)]
        <OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"\xff"),
    ] {
        let (v, ctx) = hook_selectors(
            &root,
            "startup",
            &[(ROLE_VAR, value), (LEGACY_ROLE_VAR, "orch".as_ref())],
        );
        warned(&v, &ctx, ROLE_VAR);
    }
}

#[test]
fn the_hook_warns_on_an_unknown_role() {
    let (_d, root) = checkout();
    installed(&root);
    let (v, ctx) = hook(&root, Some("intruder"));
    warned(&v, &ctx, "intruder");
}

#[test]
fn the_hook_warns_when_the_install_is_older_than_the_document() {
    let (_d, root) = checkout();
    installed(&root);
    let mut doc = document();
    doc["constitutions"][1]["rules"][0]["body"] = json!("A newer orch rule.");
    sealed(&root, &doc);
    let (v, ctx) = hook(&root, Some("orch"));
    warned(&v, &ctx, "install");
}

#[test]
fn the_hook_warns_when_an_installed_file_was_changed() {
    let (_d, root) = checkout();
    installed(&root);
    fs::write(
        root.join(".claude/constitution/roles/orch.md"),
        "edited by hand",
    )
    .unwrap();
    let (v, ctx) = hook(&root, Some("orch"));
    warned(&v, &ctx, "orch.md");
}

#[test]
fn the_hook_warns_when_the_marked_lines_were_changed_after_the_install() {
    let (_d, root) = checkout();
    installed(&root);
    fs::write(
        root.join("AGENTS.md"),
        agents_text("\n\nedited by hand\n\n"),
    )
    .unwrap();
    for role in ["orch", "builder"] {
        let (v, ctx) = hook(&root, Some(role));
        warned(&v, &ctx, "AGENTS.md");
        warned(&v, &ctx, "cargo xtask constitution install");
    }
    fs::remove_file(root.join("AGENTS.md")).unwrap();
    let (v, ctx) = hook(&root, Some("orch"));
    warned(&v, &ctx, "AGENTS.md is missing");
}

/// Text outside the markers is the people's: changing it changes nothing the hook proves.
#[test]
fn the_hook_loads_when_only_text_outside_the_markers_changed() {
    let (_d, root) = checkout();
    installed(&root);
    fs::write(
        root.join("AGENTS.md"),
        format!(
            "A new first line.\n{}\nA new last line.\n",
            agents_text(SHARED_SECTION)
        ),
    )
    .unwrap();
    let (v, ctx) = hook(&root, Some("orch"));
    assert!(v.get("systemMessage").is_none(), "{v}");
    assert!(ctx.contains(ORCH_RULE), "{v}");
}

#[test]
fn the_hook_refuses_a_binary_whose_digest_is_not_the_stamped_one() {
    let (_d, root) = checkout();
    installed(&root);
    let path = root.join(".claude/constitution/stamp.json");
    let mut stamp: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    stamp["hook_digest"] = json!("0".repeat(64));
    fs::write(&path, serde_json::to_string(&stamp).unwrap()).unwrap();
    let (v, ctx) = hook(&root, Some("orch"));
    warned(&v, &ctx, "hook binary");
}

#[test]
fn the_hook_warns_without_a_project_dir() {
    let (_d, root) = checkout();
    installed(&root);
    let bin = root.join(".claude/constitution/bin/constitution-hook");
    let mut cmd = Command::new(&bin);
    cmd.args(["constitution", "hook"]).current_dir(&root);
    let out = run(cmd, "{}", &[(ROLE_VAR, "orch")]);
    assert!(out.status.success(), "{}", text(&out));
    let v: Value = serde_json::from_slice(&out.stdout).expect("JSON");
    let ctx = v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap_or_default();
    warned(&v, ctx, "CLAUDE_PROJECT_DIR");
    assert_failure_audience(None, ctx);
}
