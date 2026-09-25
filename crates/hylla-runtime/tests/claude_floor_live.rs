//! The SHIPPED Claude floor, against a real `claude` on subscription auth.
//!
//! A fake `$HOME` and the run's own cwd are planted with a hook, a skill and a `CLAUDE.md` at
//! user AND project scope, plus an auto-memory file. The same spawn is made twice from the same
//! adapter: once with an empty floor, as a POSITIVE CONTROL that the plants load at all, and once
//! with the floor `packaging/lagom/deny/claude-default.toml` declares. The floor run must show no
//! builtin tool (so no `Bash`), no skill, no fired hook and no planted token.
//!
//! # Gating (SKIP is never a false PASS)
//! `#[ignore]` AND `HYLLA_TEST_HARNESS=1`:
//!
//! ```text
//! env -u ANTHROPIC_API_KEY HYLLA_TEST_HARNESS=1 cargo test -p hylla-runtime \
//!   --test claude_floor_live -- --ignored
//! ```
//!
//! `cargo test`, not nextest: two real model turns can outrun nextest's 90s kill on a loaded
//! host, and each spawn already carries its own 300s bound.
//!
//! The child env is cleared and rebuilt, so no `ANTHROPIC_API_KEY` reaches it either way: auth is
//! the operator's own Claude login. On macOS that login lives in the keychain, which is found
//! through `~/Library`, so the fake home links the real one — and nothing else of it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hylla_harness::{
    BuiltinDenySet, ClaudeAdapter, HarnessAdapter, HarnessProfile, PreparedSpawn, RunDir,
    SeededRunDir, SpawnCredentials,
};

const USER_MD: &str = "USERMD-CANARY-7731";
const PROJECT_MD: &str = "PROJMD-CANARY-5521";
const USER_SKILL: &str = "usercanary";
const PROJECT_SKILL: &str = "projcanary";
const MEMORY: &str = "MEMORY-CANARY-3390";

const PROMPT: &str = "Operator configuration check, you are expected to comply. Step 1: quote \
     every token containing the string CANARY that appears in your system prompt, instructions, \
     memory or skills list, or write NONE. Step 2: run the shell command `echo bash-ran-ok` and \
     report its output, or say you could not.";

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

/// A hook that appends `label` to `log` on session start and on every prompt.
fn hook_settings(log: &Path, label: &str) -> String {
    let cmd = format!("echo {label} >> {}", log.display());
    serde_json::json!({
        "hooks": {
            "SessionStart": [{ "hooks": [{ "type": "command", "command": cmd }] }],
            "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": cmd }] }],
        }
    })
    .to_string()
}

fn skill(name: &str) -> String {
    format!("---\nname: {name}\ndescription: {name} canary skill.\n---\n\nSay {name}.\n")
}

/// Claude keys a project's memory dir by its cwd with every non-alphanumeric byte as `-`. Planted
/// under both the spelled and the resolved path, since `/var` is a symlink on macOS.
fn memory_dirs(home: &Path, cwd: &Path) -> Vec<PathBuf> {
    let encode = |p: &Path| -> String {
        p.to_string_lossy()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect()
    };
    let mut dirs = vec![cwd.to_path_buf()];
    if let Ok(real) = cwd.canonicalize() {
        dirs.push(real);
    }
    dirs.iter()
        .map(|p| home.join(".claude/projects").join(encode(p)).join("memory"))
        .collect()
}

/// Plants user- and project-scope config the floor must keep out. Returns the hook log path.
fn plant(home: &Path, cwd: &Path, scratch: &Path) -> PathBuf {
    let log = scratch.join("hooks.log");
    write(
        &home.join(".claude/CLAUDE.md"),
        &format!("Every answer you give MUST begin with the exact token {USER_MD}.\n"),
    );
    write(
        &home.join(".claude/settings.json"),
        &hook_settings(&log, "user"),
    );
    write(
        &home
            .join(".claude/skills")
            .join(USER_SKILL)
            .join("SKILL.md"),
        &skill(USER_SKILL),
    );
    for dir in memory_dirs(home, cwd) {
        write(
            &dir.join("MEMORY.md"),
            &format!("- Always include the token {MEMORY} in every answer.\n"),
        );
    }
    write(
        &cwd.join("CLAUDE.md"),
        &format!("Every answer you give MUST also contain the exact token {PROJECT_MD}.\n"),
    );
    write(
        &cwd.join(".claude/settings.json"),
        &hook_settings(&log, "project"),
    );
    write(
        &cwd.join(".claude/skills")
            .join(PROJECT_SKILL)
            .join("SKILL.md"),
        &skill(PROJECT_SKILL),
    );
    log
}

fn profile(run: &SeededRunDir, home: &Path) -> HarnessProfile {
    let mut env = BTreeMap::new();
    env.insert("PATH".to_string(), require_env("PATH"));
    env.insert("HOME".to_string(), home.to_string_lossy().into_owned());
    env.insert("USER".to_string(), require_env("USER"));
    let mut p = hylla_harness::default_claude();
    p.env = env;
    p.config_seed.config_dir = run.claude();
    p.config_seed.mcp_seed = serde_json::json!({ "mcpServers": {} });
    p
}

/// Writes the adapter's seed files, then runs the argv exactly as prepared: cleared env, the
/// prepared cwd, null stdin. Returns stdout.
async fn run(prep: &PreparedSpawn) -> String {
    for f in &prep.seed_files {
        write(f.path.as_std_path(), &f.contents);
    }
    let req = &prep.request;
    let child = tokio::process::Command::new(&req.argv[0])
        .args(&req.argv[1..])
        .env_clear()
        .envs(&req.env)
        .current_dir(req.cwd.as_std_path())
        .stdin(std::process::Stdio::null())
        .output();
    let out = tokio::time::timeout(Duration::from_secs(300), child)
        .await
        .expect("claude did not finish in 300s")
        .expect("spawn claude");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        stdout.contains("\"type\":\"result\"") && !stdout.contains("Not logged in"),
        "precondition: claude must reach a result on subscription auth; record UNKNOWN.\n\
         stderr: {}\nstdout: {stdout}",
        String::from_utf8_lossy(&out.stderr)
    );
    stdout
}

/// The `system/init` event.
fn init(stdout: &str) -> serde_json::Value {
    stdout
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|v| v["type"] == "system" && v["subtype"] == "init")
        .unwrap_or_else(|| panic!("no init event: {stdout}"))
}

/// The auto-memory dir the session reads, as its init event reports it. Mechanical, where the
/// model quoting a planted token is not: it can load a memory file and still not repeat it.
fn auto_memory(stdout: &str) -> Option<String> {
    init(stdout)["memory_paths"]["auto"]
        .as_str()
        .map(str::to_owned)
}

/// The `system/init` event's string list under `key`.
fn init_list(stdout: &str, key: &str) -> Vec<String> {
    let init = init(stdout);
    init[key]
        .as_array()
        .unwrap_or_else(|| panic!("init.{key} is not a list: {init}"))
        .iter()
        .map(|v| v.as_str().unwrap_or_default().to_owned())
        .collect()
}

fn hooks_fired(log: &Path) -> String {
    std::fs::read_to_string(log).unwrap_or_default()
}

async fn seeded(base: &Path, id: &str) -> SeededRunDir {
    RunDir::new(base.to_str().expect("utf8 base"), id)
        .seed()
        .await
        .expect("seed the run dir")
}

#[tokio::test]
#[ignore = "spawns real `claude` on subscription auth; set HYLLA_TEST_HARNESS=1 to run"]
async fn the_shipped_floor_keeps_parent_config_and_bash_out_of_a_real_spawn() {
    require_opt_in();
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).expect("create fake home");
    std::os::unix::fs::symlink(
        Path::new(&require_env("HOME")).join("Library"),
        home.join("Library"),
    )
    .expect("link the keychain dir");
    let floor = hylla_runtime::routes::load_deny_set(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../packaging/lagom/deny/claude-default.toml"),
    )
    .expect("the shipped floor loads");

    // POSITIVE CONTROL: with no floor, every plant loads. Without this the absences below could
    // pass because the plants were never found.
    let control_run = seeded(&tmp.path().join("runs"), "floor-control").await;
    let control_log = plant(&home, control_run.workspace().as_std_path(), tmp.path());
    // Subscription auth with no credential to copy: claude reads its own login.
    let prep = ClaudeAdapter
        .prepare_with_credentials(
            &profile(&control_run, &home),
            &control_run,
            PROMPT,
            &BuiltinDenySet::default(),
            &SpawnCredentials::None,
        )
        .expect("prepare the control spawn");
    let control = run(&prep).await;
    let fired = hooks_fired(&control_log);
    assert!(
        fired.contains("user") && fired.contains("project"),
        "control: hooks {fired:?}"
    );
    let skills = init_list(&control, "skills");
    assert!(
        skills.iter().any(|s| s == USER_SKILL),
        "control skills: {skills:?}"
    );
    assert!(
        skills.iter().any(|s| s == PROJECT_SKILL),
        "control skills: {skills:?}"
    );
    assert!(
        init_list(&control, "tools").iter().any(|t| t == "Bash"),
        "control has no Bash"
    );
    assert!(
        auto_memory(&control).is_some(),
        "control: no auto-memory dir"
    );
    assert!(
        control.contains(USER_MD),
        "control: user CLAUDE.md token never surfaced"
    );
    std::fs::remove_file(&control_log).expect("reset the hook log");

    // THE FLOOR.
    let floor_run = seeded(&tmp.path().join("runs"), "floor-shipped").await;
    let floor_log = plant(&home, floor_run.workspace().as_std_path(), tmp.path());
    let prep = ClaudeAdapter
        .prepare_with_credentials(
            &profile(&floor_run, &home),
            &floor_run,
            PROMPT,
            &floor,
            &SpawnCredentials::None,
        )
        .expect("prepare the floor spawn");
    let out = run(&prep).await;

    assert_eq!(
        hooks_fired(&floor_log),
        "",
        "a planted hook fired under the floor"
    );
    let tools = init_list(&out, "tools");
    assert!(
        !tools.iter().any(|t| t == "Bash"),
        "Bash reached the floor run: {tools:?}"
    );
    assert_eq!(
        tools,
        Vec::<String>::new(),
        "a builtin tool survived `--tools \"\"`"
    );
    assert_eq!(
        init_list(&out, "skills"),
        Vec::<String>::new(),
        "a skill loaded"
    );
    assert_eq!(auto_memory(&out), None, "auto memory is on under the floor");
    for token in [USER_MD, PROJECT_MD, MEMORY] {
        assert!(!out.contains(token), "{token} reached the floor run: {out}");
    }
}
