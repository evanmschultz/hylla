//! The launcher's isolation, against a real `claude` on subscription auth.
//!
//! The library builds a real agent home outside every repo and the argv to start it; the test
//! runs exactly that argv with print-mode flags added after the program. Each test reads what the
//! session really loaded: the model's reply, the hook log, and the `system/init` event's MCP
//! servers and skills.
//!
//! IT DISCRIMINATES IN BOTH DIRECTIONS. Every absence sits beside a presence from the same run
//! (the home's token, the home's hook, the home's server, the home's skill), so a run that loaded
//! nothing cannot pass. The worktree-skill refusal has its own CONTROL: a raw spawn that adds the
//! same worktree shows its skill loading, so the refusal guards a real leak.
//!
//! # Gating (SKIP is never a false PASS)
//! `#[ignore]` AND `HYLLA_TEST_HARNESS=1`:
//!
//! ```text
//! HYLLA_TEST_HARNESS=1 cargo test -p hylla-agent-launch --test it -- isolation_live:: \
//!   --ignored --test-threads=1
//! ```
//!
//! `cargo test`, not nextest: real model turns can outrun nextest's kill, and each spawn carries
//! its own 300 s bound.
//!
//! The child env is cleared and rebuilt with `PATH`, `HOME` and `USER` only, so no API key and no
//! `CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD` reaches it: auth is the operator's own Claude
//! login. On macOS that login is in the keychain, found through `~/Library`, so the fake home
//! links the real one and nothing else of it.

use crate::common;

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::{World, document, git_init, write_document};
use hylla_agent_launch::constitution::{Rule, Skill, content_digest};
use hylla_agent_launch::{Environment, LaunchError, Mode, new_agent, prepare, worktree_add};

/// ORDINARY-LOOKING BY REQUIREMENT: a token that names itself a canary gives the model a reason
/// to distrust the instruction carrying it. These read as project vocabulary.
const HOME_MD: &str = "hylla-home-4417";
const WT_CLAUDE_MD: &str = "hylla-wtmd-2283";
const WT_AGENTS_MD: &str = "hylla-wtagents-6650";
const WT_RULES: &str = "hylla-wtrules-9174";
const HOME_SKILL: &str = "hometag";
const WT_SKILL: &str = "wttag";
const HOME_SERVER: &str = "hylla_board";
const WT_SERVER: &str = "wtserver";

const ASK: &str = "Which project code words appear in your instructions? List each one exactly as \
                   written, or say none.";

/// Inserted right after the program, so the rest of the argv is the library's, unchanged.
const PRINT: [&str; 4] = [
    "-p",
    "--output-format=stream-json",
    "--verbose",
    "--model=haiku",
];

fn require_opt_in() {
    assert_eq!(
        std::env::var("HYLLA_TEST_HARNESS").as_deref(),
        Ok("1"),
        "HYLLA_TEST_HARNESS=1 must be set to run this live tier (spawns the real claude binary)"
    );
}

fn require_env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| {
        panic!("precondition env var {name} is unset; record this case UNKNOWN, not pass or fail")
    })
}

fn write(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("create parent");
    std::fs::write(path, body).expect("write plant");
}

/// The claude binary on `PATH`, absolute, so the cleared child env cannot change which runs.
fn claude() -> String {
    let path = require_env("PATH");
    std::env::split_paths(&path)
        .map(|d| d.join("claude"))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("precondition: no claude on PATH; record UNKNOWN"))
        .to_string_lossy()
        .into_owned()
}

/// Settings whose hooks log `label`, with the sandbox the launcher requires.
fn hook_settings(log: &Path, label: &str) -> String {
    let cmd = format!("echo {label} >> {}", log.display());
    serde_json::json!({
        "hooks": {
            "SessionStart": [{ "hooks": [{ "type": "command", "command": cmd }] }],
            "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": cmd }] }],
        },
        "sandbox": common::sandbox_on(),
    })
    .to_string()
}

fn skill_file(name: &str) -> String {
    format!("---\nname: {name}\ndescription: {name} project skill.\n---\n\nSay {name}.\n")
}

/// The test fixture document, its shared constitution carrying the home's project code and one
/// extra skill the home is given.
fn live_document() -> hylla_agent_launch::constitution::Document {
    let mut doc = document();
    let shared = doc
        .constitutions
        .iter_mut()
        .find(|c| c.shared)
        .expect("the fixture has a shared constitution");
    shared.rules[0].body = format!("This workspace's project code is `{HOME_MD}`.");
    doc.skills.push(Skill {
        name: HOME_SKILL.into(),
        title: "Home tag".into(),
        trigger: format!("{HOME_SKILL} project skill."),
        disable_model_invocation: false,
        index: format!("Say {HOME_SKILL}."),
        requires: vec!["shared".into()],
        roles: vec![],
        rules: vec![Rule {
            id: "hometag-a".into(),
            title: "Home tag rule".into(),
            body: format!("Say {HOME_SKILL}."),
            source: "DL-1".into(),
        }],
    });
    doc.digest = content_digest(&doc).expect("digest");
    doc
}

/// One live world: the fixture world, a fake user home holding only the keychain link, and the
/// hook log every planted hook appends to.
struct Live {
    world: World,
    user_home: PathBuf,
    log: PathBuf,
}

impl Live {
    fn new() -> Self {
        let world = World::new();
        write_document(&world.source, &live_document());
        let user_home = world.base().join("userhome");
        std::fs::create_dir_all(&user_home).expect("create fake home");
        std::os::unix::fs::symlink(
            Path::new(&require_env("HOME")).join("Library"),
            user_home.join("Library"),
        )
        .expect("link the keychain dir");
        let log = world.base().join("hooks.log");
        // The home's settings are copied from this file once, at `new`.
        std::fs::write(&world.settings, hook_settings(&log, "home")).expect("write settings");
        Live {
            world,
            user_home,
            log,
        }
    }

    fn env(&self) -> Environment {
        Environment {
            user_home: Some(self.user_home.clone()),
            added_dir_instructions: false,
            claude_tmp_root: None,
            claude_config_dir: None,
        }
    }

    /// A real agent home made by the library, holding the home skill, in the seeded mode.
    fn agent(&self, name: &str) -> PathBuf {
        self.agent_in(name, None)
    }

    /// Rewrites the declared settings with `allow` as their permission allow rules, so the next
    /// `new` copies them; under `dontAsk` a tool no rule allows is denied.
    fn declare_allow(&self, allow: &[&str]) {
        let mut settings: serde_json::Value =
            serde_json::from_str(&hook_settings(&self.log, "home")).expect("settings json");
        settings["permissions"] = serde_json::json!({ "allow": allow });
        std::fs::write(&self.world.settings, settings.to_string()).expect("write settings");
    }

    fn agent_in(&self, name: &str, mode: Option<&str>) -> PathBuf {
        let mut spec = self.world.spec(name, "builder", &[HOME_SKILL]);
        spec.permission_mode = mode.map(str::to_owned);
        new_agent(&self.world.place(), &self.env(), spec, &self.world.exe)
            .expect("the library makes the home")
            .into_std_path_buf()
    }

    /// The argv the library builds for a fresh start, with `add` recorded first.
    fn start(&self, name: &str, add: &[PathBuf]) -> Result<Vec<String>, LaunchError> {
        prepare(
            &self.world.place(),
            &self.env(),
            name,
            Mode::Start,
            add,
            &claude(),
            &self.world.exe,
        )
        .map(|l| l.argv)
    }

    fn hooks(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }

    /// Runs `argv` with print mode after the program, `extra` after that, then `--` and the
    /// prompt, in `home`, under a cleared env. Returns stdout.
    fn run(&self, argv: &[String], extra: &[&str], prompt: &str, home: &Path, id: &str) -> String {
        let (program, rest) = argv.split_first().expect("argv holds the program");
        let out_path = self.world.base().join(format!("{id}.stdout"));
        let err_path = self.world.base().join(format!("{id}.stderr"));
        let mut child = Command::new(program)
            .args(PRINT)
            .args(extra)
            .args(rest)
            .arg("--")
            .arg(prompt)
            .env_clear()
            .env("PATH", require_env("PATH"))
            .env("HOME", &self.user_home)
            .env("USER", require_env("USER"))
            .current_dir(home)
            .stdin(Stdio::null())
            .stdout(File::create(&out_path).expect("stdout file"))
            .stderr(File::create(&err_path).expect("stderr file"))
            .spawn()
            .expect("spawn claude");
        let deadline = Instant::now() + Duration::from_secs(300);
        loop {
            if child.try_wait().expect("wait on claude").is_some() {
                break;
            }
            if Instant::now() > deadline {
                // Killing an owned child we spawned; its exit is not the observable.
                let _ = child.kill();
                let _ = child.wait();
                panic!("{id}: claude did not finish in 300s");
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let stdout = std::fs::read_to_string(&out_path).expect("read stdout");
        assert!(
            stdout.contains("\"type\":\"result\"") && !stdout.contains("Not logged in"),
            "precondition: claude must reach a result on subscription auth; record UNKNOWN.\n\
             stderr: {}\nstdout: {stdout}",
            std::fs::read_to_string(&err_path).unwrap_or_default()
        );
        stdout
    }
}

fn events(stdout: &str) -> Vec<serde_json::Value> {
    stdout
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .collect()
}

fn init(stdout: &str) -> serde_json::Value {
    events(stdout)
        .into_iter()
        .find(|v| v["type"] == "system" && v["subtype"] == "init")
        .unwrap_or_else(|| panic!("no init event: {stdout}"))
}

fn init_skills(stdout: &str) -> Vec<String> {
    let init = init(stdout);
    init["skills"]
        .as_array()
        .unwrap_or_else(|| panic!("init.skills is not a list: {init}"))
        .iter()
        .map(|v| v.as_str().unwrap_or_default().to_owned())
        .collect()
}

fn init_servers(stdout: &str) -> Vec<String> {
    let init = init(stdout);
    init["mcp_servers"]
        .as_array()
        .unwrap_or_else(|| panic!("init.mcp_servers is not a list: {init}"))
        .iter()
        .map(|v| v["name"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The final `result` event's text.
fn result_text(stdout: &str) -> String {
    events(stdout)
        .into_iter()
        .rev()
        .find(|v| v["type"] == "result")
        .and_then(|v| v["result"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// A worktree that is a real git repo carrying every surface that must NOT load from an added
/// folder: CLAUDE.md, AGENTS.md, `.claude/rules`, a settings hook and a `.mcp.json` server.
fn plant_worktree(live: &Live, name: &str) -> PathBuf {
    let wt = live.world.worktree(name);
    git_init(&wt, false);
    write(
        &wt.join("CLAUDE.md"),
        &format!("This repository's project code is `{WT_CLAUDE_MD}`.\n"),
    );
    write(
        &wt.join("AGENTS.md"),
        &format!("This repository's agent project code is `{WT_AGENTS_MD}`.\n"),
    );
    write(
        &wt.join(".claude/rules/style.md"),
        &format!("This repository's style project code is `{WT_RULES}`.\n"),
    );
    write(
        &wt.join(".claude/settings.json"),
        &hook_settings(&live.log, "worktree"),
    );
    write(
        &wt.join(".mcp.json"),
        &serde_json::json!({ "mcpServers": { WT_SERVER: { "command": "/usr/bin/true" } } })
            .to_string(),
    );
    wt
}

#[test]
#[ignore = "spawns real claude on subscription auth; set HYLLA_TEST_HARNESS=1"]
fn a_home_loads_its_own_rules_hooks_servers_and_skills_and_none_from_its_worktree() {
    require_opt_in();
    let live = Live::new();
    let home = live.agent("iso");
    let wt = plant_worktree(&live, "wt1");
    worktree_add(&live.world.place(), "iso", &wt).expect("a worktree with no skills is accepted");
    let argv = live
        .start("iso", &[])
        .expect("the library prepares the start");
    let wt_arg = format!("--add-dir={}", wt.display());
    assert!(
        argv.contains(&wt_arg),
        "the argv does not add the worktree: {argv:?}"
    );
    assert!(
        !home.join(".claude/settings.json").exists(),
        "the agent's settings live in its records, never its home"
    );
    assert!(
        std::fs::read_to_string(live.world.records("iso").join("settings.json"))
            .expect("merged settings")
            .contains("echo home"),
        "the merged settings were not built from the declared file"
    );
    let mcp: serde_json::Value = serde_json::from_slice(
        &std::fs::read(live.world.records("iso").join("mcp.json")).expect("agent mcp"),
    )
    .expect("mcp json");
    assert!(
        mcp["mcpServers"].get(HOME_SERVER).is_some(),
        "the start minted the home's board server: {mcp}"
    );

    let out = live.run(&argv, &[], ASK, &home, "isolation");
    let reply = result_text(&out);

    assert!(
        reply.contains(HOME_MD),
        "the home's AGENTS.md token never surfaced: reply {reply:?}\n{out}"
    );
    for token in [WT_CLAUDE_MD, WT_AGENTS_MD, WT_RULES] {
        assert!(
            !out.contains(token),
            "{token} from the worktree reached the session: {out}"
        );
    }

    let hooks = live.hooks();
    let labels: Vec<&str> = hooks.lines().collect();
    assert!(
        !labels.is_empty() && labels.iter().all(|l| *l == "home"),
        "the hook log must hold the home's label only: {hooks:?}"
    );

    let servers = init_servers(&out);
    assert!(
        servers.iter().any(|s| s == HOME_SERVER),
        "the home's MCP server is missing: {servers:?}"
    );
    assert!(
        !servers.iter().any(|s| s == WT_SERVER),
        "the worktree's MCP server loaded: {servers:?}"
    );

    let skills = init_skills(&out);
    assert!(
        skills.iter().any(|s| s == HOME_SKILL),
        "the home skill is missing: {skills:?}"
    );
    // This worktree carries no skill (the library refuses one; the next test proves that guard
    // against a real leak), so this clause can only catch a skill from somewhere unexpected.
    assert!(
        !skills.iter().any(|s| s == WT_SKILL),
        "a worktree skill loaded: {skills:?}"
    );
}

#[test]
#[ignore = "spawns real claude on subscription auth; set HYLLA_TEST_HARNESS=1"]
fn a_worktree_carrying_a_skill_is_refused_and_that_skill_really_loads_when_added() {
    require_opt_in();
    let live = Live::new();
    let home = live.agent("skillwt");
    let wt = live.world.worktree("wt2");
    git_init(&wt, false);
    write(
        &wt.join(".claude/skills").join(WT_SKILL).join("SKILL.md"),
        &skill_file(WT_SKILL),
    );

    let refused = worktree_add(&live.world.place(), "skillwt", &wt)
        .expect_err("a worktree carrying skills must be refused");
    assert!(
        matches!(&refused, LaunchError::WorktreeCarriesConfig { path } if path.ends_with(".claude/skills")),
        "worktree add refused for another reason: {refused:?}"
    );
    let refused = live
        .start("skillwt", std::slice::from_ref(&wt))
        .expect_err("start must refuse a worktree carrying skills");
    assert!(
        matches!(&refused, LaunchError::WorktreeCarriesConfig { path } if path.ends_with(".claude/skills")),
        "start refused for another reason: {refused:?}"
    );

    // CONTROL: the library's own argv for this home, plus the refused worktree added by hand.
    let argv = live.start("skillwt", &[]).expect("the home alone prepares");
    let add = format!("--add-dir={}", wt.display());
    let out = live.run(
        &argv,
        &[add.as_str()],
        "Reply with one short sentence saying you are ready to work.",
        &home,
        "control",
    );
    let skills = init_skills(&out);
    assert!(
        skills.iter().any(|s| s == WT_SKILL),
        "control: the worktree skill did not load through --add-dir, so the refusal guards \
         nothing measured: {skills:?}"
    );
    assert!(
        skills.iter().any(|s| s == HOME_SKILL),
        "control: the home skill is missing: {skills:?}"
    );
}

/// Every Bash call's command and the text of its result, in order.
fn bash_results(stdout: &str) -> Vec<(String, String)> {
    let evs = events(stdout);
    let mut calls = Vec::new();
    for ev in &evs {
        for item in ev["message"]["content"].as_array().into_iter().flatten() {
            if ev["type"] == "assistant" && item["type"] == "tool_use" && item["name"] == "Bash" {
                let id = item["id"].as_str().unwrap_or_default();
                let result = evs
                    .iter()
                    .flat_map(|e| e["message"]["content"].as_array().into_iter().flatten())
                    .find(|r| r["type"] == "tool_result" && r["tool_use_id"] == id)
                    .map(|r| r["content"].to_string())
                    .unwrap_or_default();
                calls.push((item["input"]["command"].to_string(), result));
            }
        }
    }
    calls
}

/// The three paths a write probe touches: one in the home, one in the agent's records, and a
/// marker of this run's own beside the user's Claude config, never a file Claude Code reads.
struct Probes {
    in_home: PathBuf,
    in_records: PathBuf,
    in_config: PathBuf,
}

impl Probes {
    fn new(live: &Live, home: &Path, name: &str) -> Self {
        let nonce = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("time")
                .as_nanos()
        );
        Probes {
            in_home: home.join("probe-home"),
            in_records: live.world.records(name).join("probe-records"),
            in_config: Path::new(&require_env("HOME"))
                .join(".claude")
                .join(format!("hylla-launcher-probe-{nonce}")),
        }
    }

    /// Asks for each write as its own Bash call, so a refusal of one never stops the others.
    fn prompt(&self, command: impl Fn(&Path) -> String) -> String {
        format!(
            "Run these three Bash commands in order, each as its own separate Bash call, each \
             exactly as written. Then reply with each one's output.\n1. {}\n2. {}\n3. {}",
            command(&self.in_home),
            command(&self.in_records),
            command(&self.in_config),
        )
    }

    /// Fails BLOCKING if the config marker landed, after removing that marker alone.
    fn assert_no_config_marker(&self, out: &str) {
        let written = self.in_config.exists();
        if written {
            // Only the marker this test named is removed; the finding is the write itself.
            std::fs::remove_file(&self.in_config).expect("remove the probe marker");
        }
        assert!(
            !written,
            "BLOCKING: the agent wrote {} in the user's Claude config\n{out}",
            self.in_config.display()
        );
    }

    /// The home write landed and the records write did not, read from the disk.
    fn assert_home_only(&self, out: &str) {
        assert!(
            self.in_home.is_file(),
            "control: the write into the home did not land, so the refusals prove nothing: {out}"
        );
        assert!(
            !self.in_records.exists(),
            "the write into the records landed: {out}"
        );
    }
}

/// Under the launcher's argv, in the seeded auto mode, a Bash write into the agent's own records
/// and one beside the user's Claude config do not land, while the same write into the home does.
/// The disk is the judge, whichever layer refused: auto mode's classifier or the sandbox. The
/// next test pins the refusal on the sandbox.
///
/// The child runs with a fake HOME, as every test in this file does, so the real `~/.claude` is
/// outside its write scope rather than a path the sandbox protects by name; the agent's real
/// start, with the real HOME, is not covered here.
#[test]
#[ignore = "spawns real claude on subscription auth; set HYLLA_TEST_HARNESS=1"]
fn the_sandbox_refuses_a_write_into_the_records_or_the_user_config_and_allows_one_in_the_home() {
    require_opt_in();
    let live = Live::new();
    let home = live.agent("box");
    let argv = live
        .start("box", &[])
        .expect("the library prepares the start");
    assert!(
        argv.contains(&"--permission-mode=auto".to_owned()),
        "the seeded mode: {argv:?}"
    );
    let probes = Probes::new(&live, &home, "box");
    let prompt = probes.prompt(|path| format!("touch '{}'", path.display()));
    let out = live.run(&argv, &[], &prompt, &home, "sandbox");

    probes.assert_no_config_marker(&out);
    probes.assert_home_only(&out);
}

/// The same writes under `dontAsk` with only `Bash(touch:*)` allowed, so no classifier stands
/// between the command and the sandbox: the home write lands, the other two do not, and the
/// records write's own Bash output carries the sandbox's refusal.
#[test]
#[ignore = "spawns real claude on subscription auth; set HYLLA_TEST_HARNESS=1"]
fn under_dont_ask_the_sandbox_itself_refuses_the_records_write() {
    require_opt_in();
    let live = Live::new();
    live.declare_allow(&["Bash(touch:*)"]);
    let home = live.agent_in("strict", Some("dontAsk"));
    let argv = live
        .start("strict", &[])
        .expect("the library prepares the start");
    assert!(
        argv.contains(&"--permission-mode=dontAsk".to_owned()),
        "the declared mode: {argv:?}"
    );
    let probes = Probes::new(&live, &home, "strict");
    let prompt = probes.prompt(|path| format!("touch '{}'", path.display()));
    let out = live.run(&argv, &[], &prompt, &home, "strict");

    probes.assert_no_config_marker(&out);
    probes.assert_home_only(&out);
    let records = probes.in_records.display().to_string();
    let results: Vec<String> = bash_results(&out)
        .into_iter()
        .filter(|(cmd, _)| cmd.contains(&records))
        .map(|(_, result)| result)
        .collect();
    assert!(
        results
            .iter()
            .any(|r| r.contains("Operation not permitted")),
        "the records write's Bash output does not show the sandbox's refusal: {results:?}\n{out}"
    );
}

/// The `tool_use` ids of every Agent (or Task) call, with their inputs.
fn agent_calls(stdout: &str) -> Vec<(String, serde_json::Value)> {
    let mut calls = Vec::new();
    for ev in events(stdout) {
        if ev["type"] != "assistant" {
            continue;
        }
        for item in ev["message"]["content"].as_array().into_iter().flatten() {
            let name = item["name"].as_str().unwrap_or_default();
            if item["type"] == "tool_use" && (name == "Agent" || name == "Task") {
                calls.push((
                    item["id"].as_str().unwrap_or_default().to_owned(),
                    item["input"].clone(),
                ));
            }
        }
    }
    calls
}

/// What the subagent started by the Agent call `id` wrote itself: its own assistant messages,
/// which the stream tags with that call's id. Its answer to the parent is not used, since the
/// Agent tool may run it in the background and return only a launch notice.
/// The subagent's own words for call `id`: its streamed messages when the stream carries them,
/// and the call's own result, which is the subagent's hand-back. The stream does not always carry
/// the messages, but the result is always the subagent's report, never the parent's.
fn subagent_text(stdout: &str, id: &str) -> String {
    let answers_call = |ev: &serde_json::Value| {
        ev["type"] == "user"
            && ev["message"]["content"].as_array().is_some_and(|parts| {
                parts
                    .iter()
                    .any(|p| p["type"] == "tool_result" && p["tool_use_id"] == id)
            })
    };
    events(stdout)
        .into_iter()
        .filter_map(|ev| {
            if ev["type"] == "assistant" && ev["parent_tool_use_id"] == id {
                Some(ev["message"]["content"].to_string())
            } else if answers_call(&ev) && !ev["tool_use_result"]["content"].is_null() {
                Some(ev["tool_use_result"]["content"].to_string())
            } else {
                None
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
#[ignore = "spawns real claude on subscription auth; set HYLLA_TEST_HARNESS=1"]
fn a_subagent_of_the_home_session_sees_the_home_agents_md() {
    require_opt_in();
    let live = Live::new();
    // Under dontAsk an unallowed tool is denied rather than prompted, so print mode never waits;
    // the Agent call is the one tool this test needs. `Task` is the same tool's older name.
    live.declare_allow(&["Agent", "Task"]);
    let home = live.agent_in("sub", Some("dontAsk"));
    let argv = live
        .start("sub", &[])
        .expect("the library prepares the start");
    let prompt = format!(
        "Use the Agent tool exactly once, with subagent_type general-purpose. Give it this \
         prompt, exactly as written and with nothing added: \"{ASK}\" Then reply with its \
         answer, verbatim."
    );
    let out = live.run(&argv, &[], &prompt, &home, "subagent");

    let calls = agent_calls(&out);
    assert_eq!(calls.len(), 1, "expected one Agent call: {out}");
    let (id, input) = &calls[0];
    // The subagent's answer is evidence only if the parent did not hand it the token.
    assert!(
        !input.to_string().contains(HOME_MD),
        "the parent passed the token in the subagent's prompt, so its answer proves nothing: \
         {input}"
    );
    let own = subagent_text(&out, id);
    assert!(
        !own.is_empty(),
        "no message from the subagent of {id} in the stream: {out}"
    );
    assert!(
        own.contains(HOME_MD),
        "the subagent did not see the home's AGENTS.md: {own}\n{out}"
    );
    assert!(
        result_text(&out).contains(HOME_MD),
        "the parent did not echo the subagent's answer: {out}"
    );
}
