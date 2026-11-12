//! The launcher library against real folders, a real constitution document and real git.

mod common;

use std::path::{Path, PathBuf};

use common::{SETTINGS, World, clean_env, document, git_init, rule, touch, write_document};
use hylla_agent_launch::constitution::{content_digest, sha256, shared_md, skill_md};
use hylla_agent_launch::render::worktrees_md;
use hylla_agent_launch::{
    AgentRecord, Environment, LaunchError, Level, Mode, Notice, Stamp, State, agents_md, compacted,
    new_agent, prepare, show, skill_md_light, worktree_add, worktree_drop,
};

const NO_WORKTREE: [&str; 0] = [];

/// The agent's own Claude Code config folder.
fn config_dir(w: &World, name: &str) -> PathBuf {
    w.root.join("hylla/.claude-config").join(name)
}

/// The `Edit` denies the launcher adds on what Claude Code loads from the agent's config folder.
fn config_denies(w: &World, name: &str) -> Vec<String> {
    let config = config_dir(w, name);
    [
        "settings.json",
        "settings.local.json",
        "CLAUDE.md",
        "skills/**",
        "agents/**",
        "commands/**",
        "hooks/**",
        "plugins/**",
    ]
    .iter()
    .map(|tail| format!("Edit(/{}/{tail})", config.display()))
    .collect()
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> T {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn record(records: &Path) -> AgentRecord {
    read_json(&records.join("agent.json"))
}

fn state(records: &Path) -> State {
    read_json(&records.join("state.json"))
}

fn start(w: &World, name: &str, mode: Mode, add: &[PathBuf]) -> Result<Vec<String>, LaunchError> {
    prepare(&w.place(), &clean_env(), name, mode, add, "claude", &w.exe).map(|l| l.argv)
}

#[test]
fn new_writes_exactly_the_home_files() {
    let w = World::new();
    let doc = document();
    let home = new_agent(
        &w.place(),
        &clean_env(),
        w.spec("o1", "planner", &["test", "plan"]),
        &w.exe,
    )
    .unwrap();
    let home = home.into_std_path_buf();
    assert_eq!(home, w.home("o1"));

    let agents = std::fs::read_to_string(home.join("AGENTS.md")).unwrap();
    assert_eq!(
        agents,
        "# Shared\n\nShared index.\n\n## Title shared-a\n\nBody shared-a\n\
         \n# Orch\n\nOrch index.\n\n## Title orch-a\n\nBody orch-a\n\
         \n# Your worktree\n\nNone is set. Ask the developer which worktree to work in.\n",
        "AGENTS.md is the shared constitution, then the role's, then where it works"
    );
    assert_eq!(
        agents,
        agents_md(&doc, "planner") + &worktrees_md(&NO_WORKTREE)
    );
    let mut skills: Vec<String> = std::fs::read_dir(home.join(".claude/skills"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    skills.sort();
    assert_eq!(skills, ["plan", "test"], "only chosen skills are written");
    for s in doc.skills.iter().filter(|s| s.name != "build") {
        assert_eq!(
            std::fs::read_to_string(home.join(format!(".claude/skills/{}/SKILL.md", s.name)))
                .unwrap(),
            skill_md_light(s)
        );
    }
    assert_eq!(
        std::fs::read_to_string(home.join(".claude/skills/plan/SKILL.md")).unwrap(),
        "---\nname: plan\ndescription: Use plan.\n---\n\n# Skill plan\n\nIndex plan\n\
         \nRequires: shared.\n\n## Title plan-a\n\nBody plan-a\n"
    );
    assert!(
        !home.join(".claude/settings.json").exists(),
        "the agent's settings never live where it can edit them"
    );
    let records = w.records("o1");
    assert_eq!(
        std::fs::read_to_string(records.join("declared-settings.json")).unwrap(),
        SETTINGS,
        "the owner's declared settings are kept as declared"
    );
    assert!(
        !records.join("mcp.json").exists(),
        "the MCP config is minted at start, never copied"
    );
    let mut in_home: Vec<String> = std::fs::read_dir(&home)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    in_home.sort();
    assert_eq!(
        in_home,
        [".claude", "AGENTS.md"],
        "the home holds nothing the launcher runs or reads as authority"
    );

    let r = record(&records);
    assert_eq!(
        r,
        AgentRecord {
            name: "o1".into(),
            role: "planner".into(),
            project: "hylla".into(),
            source: w.source.clone().try_into().unwrap(),
            skills: vec!["test".into(), "plan".into()],
            skill_dirs: vec![],
            plugin_dirs: vec![],
            profile: None,
            model: None,
            args: vec![],
            worktrees: vec![],
            compaction_warn: 2,
            compaction_alarm: 5,
            restart_prompt: "You are o1. Read your own open HANDOFF card on the board, check it \
                             against git and the board, then carry on from it."
                .into(),
            board_server: "hylla_board".into(),
            board_timeout_secs: 20,
            hylla_program: w.hylla.clone().try_into().unwrap(),
            hylla_data_dir: Some(w.data_dir.clone().try_into().unwrap()),
            permission_mode: "auto".into(),
        }
    );
    assert_eq!(state(&records), State::default());

    let stamp: Stamp = read_json(&records.join("stamp.json"));
    let mut want = std::collections::BTreeMap::new();
    for rel in [
        "AGENTS.md",
        ".claude/skills/plan/SKILL.md",
        ".claude/skills/test/SKILL.md",
    ] {
        want.insert(
            rel.to_owned(),
            sha256(&std::fs::read(home.join(rel)).unwrap()),
        );
    }
    assert_eq!(stamp.files, want);

    assert!(!records.join("hooks.json").exists(), "one settings file");
    let settings: serde_json::Value = read_json(&records.join("settings.json"));
    let command = format!(
        "'{}' compacted --root '{}' --project 'hylla' 'o1'",
        w.exe.display(),
        w.root.display()
    );
    let all = w.root.join("hylla/.records");
    let mut deny = vec![
        format!("Edit(/{}/**)", all.display()),
        format!("Edit(/{}/.claude/**)", home.display()),
    ];
    deny.extend(config_denies(&w, "o1"));
    assert_eq!(
        settings,
        serde_json::json!({
            "permissions": {
                "allow": ["Read"],
                "deny": deny,
            },
            "sandbox": {
                "enabled": true,
                "failIfUnavailable": true,
                "allowUnsandboxedCommands": false,
                "filesystem": {"denyWrite": [all]},
            },
            "hooks": {"PostCompact": [{"hooks": [
                {"type": "command", "command": command, "timeout": 30}
            ]}]},
        }),
        "the owner's settings merged with the launcher's layer; the hook outlasts the board \
         post's 20 s bound, so the post always ends first"
    );
}

/// The owner's own hooks and denies are kept, and the launcher's are added beside them.
#[test]
fn the_launchers_layer_merges_into_the_owners_hooks_and_denies() {
    let w = World::new();
    let declared = serde_json::json!({
        "permissions": {"deny": ["Bash(rm:*)"]},
        "hooks": {"PostCompact": [{"hooks": [{"type": "command", "command": "mine"}]}],
                  "Stop": [{"hooks": [{"type": "command", "command": "stop"}]}]},
        "sandbox": {"enabled": true, "failIfUnavailable": true,
                    "allowUnsandboxedCommands": false,
                    "filesystem": {"denyWrite": ["/etc"]}},
    });
    std::fs::write(&w.settings, declared.to_string()).unwrap();
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    start(&w, "b1", Mode::Start, &[]).unwrap();
    let merged: serde_json::Value = read_json(&w.records("b1").join("settings.json"));
    let all = w.root.join("hylla/.records");
    let mut deny = vec![
        "Bash(rm:*)".to_owned(),
        format!("Edit(/{}/**)", all.display()),
        format!("Edit(/{}/.claude/**)", w.home("b1").display()),
    ];
    deny.extend(config_denies(&w, "b1"));
    assert_eq!(merged["permissions"]["deny"], serde_json::json!(deny));
    let post = merged["hooks"]["PostCompact"].as_array().unwrap();
    assert_eq!(post.len(), 2, "{merged}");
    assert_eq!(post[0]["hooks"][0]["command"], "mine");
    assert!(
        post[1]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains("compacted"),
        "{merged}"
    );
    assert_eq!(merged["hooks"]["Stop"], declared["hooks"]["Stop"]);
    assert_eq!(
        merged["sandbox"]["filesystem"]["denyWrite"],
        serde_json::json!(["/etc", all])
    );
}

/// The agent can write its home between starts, and Claude Code loads a home's project and
/// local settings, so a start refuses a home holding either.
#[test]
fn prepare_refuses_a_home_holding_project_or_local_settings() {
    let w = World::new();
    let home = new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap()
    .into_std_path_buf();
    for rel in [".claude/settings.json", ".claude/settings.local.json"] {
        let planted = home.join(rel);
        touch(&planted);
        for mode in [Mode::Start, Mode::Resume, Mode::Restart] {
            match start(&w, "b1", mode, &[]) {
                Err(LaunchError::HomeHoldsSettings { path }) => assert_eq!(path, planted),
                other => panic!("{rel} {mode:?}: {other:?}"),
            }
        }
        assert!(w.run_dirs().is_empty(), "a refusal mints nothing");
        std::fs::remove_file(&planted).unwrap();
    }
    start(&w, "b1", Mode::Start, &[]).expect("a home with no settings starts");
}

/// Writes `settings` as the agent's declared copy in its records, as the owner edits it.
fn declare(w: &World, name: &str, settings: &serde_json::Value) {
    std::fs::write(
        w.records(name).join("declared-settings.json"),
        settings.to_string(),
    )
    .unwrap();
}

/// The settings the launcher requires, with `edit` applied to them.
fn settings_with(edit: impl FnOnce(&mut serde_json::Value)) -> serde_json::Value {
    let mut s = serde_json::json!({"sandbox": common::sandbox_on()});
    edit(&mut s);
    s
}

#[test]
fn settings_without_the_sandbox_on_are_refused_at_new_and_at_start() {
    let w = World::new();
    std::fs::write(&w.settings, "{\"permissions\": {}}").unwrap();
    assert!(matches!(
        new_agent(&w.place(), &clean_env(), w.spec("x1", "builder", &[]), &w.exe),
        Err(LaunchError::SandboxOff { key, .. }) if key == "sandbox.enabled"
    ));
    assert!(!w.home("x1").exists(), "a refusal makes no home");

    std::fs::write(&w.settings, SETTINGS).unwrap();
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    type Edit = fn(&mut serde_json::Value);
    let cases: [(&str, Edit); 7] = [
        ("sandbox.enabled", |s| {
            s["sandbox"]["enabled"] = false.into()
        }),
        ("sandbox.enabled", |s| {
            s["sandbox"].as_object_mut().unwrap().remove("enabled");
        }),
        ("sandbox.enabled", |s| {
            s["sandbox"]["enabled"] = "true".into()
        }),
        ("sandbox.failIfUnavailable", |s| {
            s["sandbox"]
                .as_object_mut()
                .unwrap()
                .remove("failIfUnavailable");
        }),
        ("sandbox.allowUnsandboxedCommands", |s| {
            s["sandbox"]["allowUnsandboxedCommands"] = true.into();
        }),
        ("sandbox.allowUnsandboxedCommands", |s| {
            s["sandbox"]
                .as_object_mut()
                .unwrap()
                .remove("allowUnsandboxedCommands");
        }),
        ("sandbox.excludedCommands", |s| {
            s["sandbox"]["excludedCommands"] = serde_json::json!(["docker *"]);
        }),
    ];
    for (want, edit) in cases {
        let s = settings_with(edit);
        declare(&w, "b1", &s);
        match start(&w, "b1", Mode::Start, &[]) {
            Err(LaunchError::SandboxOff { key, .. }) => assert_eq!(key, want, "{s}"),
            other => panic!("{s}: {other:?}"),
        }
    }
    assert!(w.run_dirs().is_empty(), "a refusal mints nothing");
    declare(&w, "b1", &settings_with(|_| {}));
    start(&w, "b1", Mode::Start, &[]).expect("the sandbox on starts");
}

#[test]
fn a_write_path_covering_the_records_is_refused() {
    let w = World::new();
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    let all = w.root.join("hylla/.records");
    let project = w.root.join("hylla");
    let s = |p: &Path| p.to_str().unwrap().to_owned();
    let allow = |paths: Vec<String>| {
        settings_with(|v| v["sandbox"]["filesystem"] = serde_json::json!({"allowWrite": paths}))
    };
    let dirs = |paths: Vec<String>| {
        settings_with(|v| v["permissions"] = serde_json::json!({"additionalDirectories": paths}))
    };
    let cases = [
        allow(vec![s(&all)]),
        allow(vec![s(&w.records("b1"))]),
        allow(vec![s(&w.records("b1").join("inner"))]),
        allow(vec![s(&project)]),
        allow(vec!["/".into()]),
        allow(vec![format!("/{}", s(&all))]),
        allow(vec![format!("{}/**", s(&project))]),
        allow(vec![format!("{}/b1/../.records", s(&project))]),
        // Relative entries resolve against the home, whose parent holds the records.
        allow(vec!["../.records".into()]),
        dirs(vec![s(&all)]),
        dirs(vec![s(&project)]),
    ];
    for settings in cases {
        declare(&w, "b1", &settings);
        assert!(
            matches!(
                start(&w, "b1", Mode::Start, &[]),
                Err(LaunchError::WriteScopeCoversRecords { .. })
            ),
            "{settings}"
        );
    }

    // `~/` is the user's home, and the user's own settings widen the scope too.
    let user_home = w.base().join("user");
    std::fs::create_dir_all(&user_home).unwrap();
    let user = Environment {
        user_home: Some(user_home.clone()),
        ..clean_env()
    };
    let link = user_home.join("agents-link");
    std::os::unix::fs::symlink(&project, &link).unwrap();
    declare(&w, "b1", &allow(vec!["~/agents-link".into()]));
    assert!(
        matches!(
            prepare(&w.place(), &user, "b1", Mode::Start, &[], "claude", &w.exe),
            Err(LaunchError::WriteScopeCoversRecords { .. })
        ),
        "a link to the project, named from the user's home"
    );
    declare(&w, "b1", &settings_with(|_| {}));
    let user_settings = w.root.join("hylla/.claude-config/b1/settings.json");
    std::fs::write(
        &user_settings,
        serde_json::json!({"sandbox": {"filesystem": {"allowWrite": [s(&all)]}}}).to_string(),
    )
    .unwrap();
    assert!(
        matches!(
            prepare(&w.place(), &user, "b1", Mode::Start, &[], "claude", &w.exe),
            Err(LaunchError::WriteScopeCoversRecords { .. })
        ),
        "the agent's own user settings"
    );
    std::fs::remove_file(&user_settings).unwrap();

    // The per-user temp folder Claude Code makes writable holds the records.
    let tmp_root = w.base().join("claude-tmp");
    let uid = String::from_utf8(
        std::process::Command::new("/usr/bin/id")
            .arg("-u")
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let under_tmp = tmp_root
        .join(format!("claude-{}", uid.trim()))
        .join("agents");
    let place = w.place_at(&under_tmp);
    let tmp_env = Environment {
        claude_tmp_root: Some(tmp_root.clone()),
        ..clean_env()
    };
    assert!(matches!(
        new_agent(&place, &tmp_env, w.spec("t1", "builder", &[]), &w.exe),
        Err(LaunchError::WriteScopeCoversRecords { .. })
    ));
    new_agent(&place, &clean_env(), w.spec("t1", "builder", &[]), &w.exe)
        .expect("with the temp folder elsewhere it is made");
    assert!(matches!(
        prepare(&place, &tmp_env, "t1", Mode::Start, &[], "claude", &w.exe),
        Err(LaunchError::WriteScopeCoversRecords { .. })
    ));

    // The controls: a build folder beside the project, and a sibling of the records.
    let build = w.base().join("build");
    declare(
        &w,
        "b1",
        &allow(vec![s(&build), format!("{}/.records-not", s(&project))]),
    );
    start(&w, "b1", Mode::Start, &[]).expect("paths beside the records are accepted");
}

/// Claude Code grants the sandbox write on every `Edit` allow rule's path, so one reaching the
/// records is refused like an `allowWrite` entry, from the agent's settings or the user's.
#[test]
fn an_edit_allow_rule_covering_the_records_is_refused() {
    let w = World::new();
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    let all = w.root.join("hylla/.records");
    let project = w.root.join("hylla");
    let user_home = w.base().join("user");
    std::fs::create_dir_all(&user_home).unwrap();
    let user_settings = config_dir(&w, "b1").join("settings.json");
    touch(&user_settings);
    std::fs::write(&user_settings, "{}").unwrap();
    std::os::unix::fs::symlink(&project, user_home.join("agents-link")).unwrap();
    let env = Environment {
        user_home: Some(user_home.clone()),
        ..clean_env()
    };
    let allow = |rules: Vec<String>| {
        settings_with(|v| v["permissions"] = serde_json::json!({"allow": rules}))
    };
    let go = || prepare(&w.place(), &env, "b1", Mode::Start, &[], "claude", &w.exe);
    for rules in [
        vec![format!("Edit(/{}/**)", all.display())],
        vec![format!("Edit(/{}/b1/../.records/x)", project.display())],
        vec!["Edit".into()],
        vec!["Edit(//)".into()],
        vec!["Edit(~/agents-link/**)".into()],
        // A `/path` rule in a `--settings` file has no documented anchor, and that file sits in
        // the records.
        vec!["Edit(/notes/**)".into()],
    ] {
        declare(&w, "b1", &allow(rules.clone()));
        assert!(
            matches!(go(), Err(LaunchError::WriteScopeCoversRecords { .. })),
            "{rules:?}"
        );
    }
    declare(&w, "b1", &settings_with(|_| {}));
    std::fs::write(
        &user_settings,
        serde_json::json!({"permissions": {"allow": ["Edit(~/agents-link/b1/../.records/**)"]}})
            .to_string(),
    )
    .unwrap();
    assert!(
        matches!(go(), Err(LaunchError::WriteScopeCoversRecords { .. })),
        "the user's own rule"
    );

    // The controls: rules beside the records, and one on another tool.
    std::fs::write(
        &user_settings,
        serde_json::json!({"permissions": {"allow": [
            "Edit(~/.claude/projects/**/workflows/scripts/**)", "Edit(/notes/**)"
        ]}})
        .to_string(),
    )
    .unwrap();
    declare(
        &w,
        "b1",
        &allow(vec![
            "Read(//**)".into(),
            "Edit(./src/**)".into(),
            "Edit(**/*.rs)".into(),
            format!("Edit(/{}/**)", w.base().join("build").display()),
        ]),
    );
    go().expect("rules beside the records are accepted");
}

/// The sandbox's filesystem layer, the hooks and the checked variables can each be switched in
/// the agent's settings or fall through from the user's, and each is refused either way.
#[test]
fn settings_that_switch_off_a_check_are_refused_from_either_layer() {
    let w = World::new();
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    let declared_path = w.records("b1").join("declared-settings.json");
    let user_home = w.base().join("user");
    let user_settings = config_dir(&w, "b1").join("settings.json");
    touch(&user_settings);
    let env = Environment {
        user_home: Some(user_home.clone()),
        ..clean_env()
    };
    let go = |declared: serde_json::Value, user: serde_json::Value| {
        declare(&w, "b1", &declared);
        std::fs::write(&user_settings, user.to_string()).unwrap();
        prepare(&w.place(), &env, "b1", Mode::Start, &[], "claude", &w.exe)
    };
    let json = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
    let fs_off = |v: &mut serde_json::Value| {
        v["sandbox"]["filesystem"] = serde_json::json!({"disabled": true})
    };

    match go(settings_with(fs_off), json("{}")) {
        Err(LaunchError::SandboxOff { key, path, .. }) => {
            assert_eq!(key, "sandbox.filesystem.disabled");
            assert_eq!(path, declared_path);
        }
        other => panic!("{other:?}"),
    }
    let user_fs_off = json(r#"{"sandbox": {"filesystem": {"disabled": true}}}"#);
    match go(settings_with(|_| {}), user_fs_off.clone()) {
        Err(LaunchError::SandboxOff { key, path, .. }) => {
            assert_eq!(key, "sandbox.filesystem.disabled");
            assert_eq!(path, user_settings);
        }
        other => panic!("{other:?}"),
    }
    match go(
        settings_with(|_| {}),
        json(r#"{"sandbox": {"excludedCommands": ["docker *"]}}"#),
    ) {
        Err(LaunchError::SandboxOff { key, path, .. }) => {
            assert_eq!(key, "sandbox.excludedCommands");
            assert_eq!(path, user_settings);
        }
        other => panic!("{other:?}"),
    }
    match go(
        settings_with(|v| v["disableAllHooks"] = true.into()),
        json("{}"),
    ) {
        Err(LaunchError::HooksDisabled { path }) => assert_eq!(path, declared_path),
        other => panic!("{other:?}"),
    }
    match go(settings_with(|_| {}), json(r#"{"disableAllHooks": true}"#)) {
        Err(LaunchError::HooksDisabled { path }) => assert_eq!(path, user_settings),
        other => panic!("{other:?}"),
    }
    for (declared, user, want) in [
        (
            settings_with(|v| v["env"] = serde_json::json!({"CLAUDE_CODE_TMPDIR": "/x"})),
            json("{}"),
            "CLAUDE_CODE_TMPDIR",
        ),
        (
            settings_with(|_| {}),
            json(r#"{"env": {"CLAUDE_CONFIG_DIR": "/x"}}"#),
            "CLAUDE_CONFIG_DIR",
        ),
        (
            settings_with(|_| {}),
            json(r#"{"env": {"CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD": "1"}}"#),
            "CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD",
        ),
    ] {
        match go(declared, user) {
            Err(LaunchError::SettingsEnvRefused { var, .. }) => assert_eq!(var, want),
            other => panic!("{want}: {other:?}"),
        }
    }
    assert!(w.run_dirs().is_empty(), "a refusal mints nothing");

    // The controls: the agent's own false outranks the user's switch, and other env is kept.
    go(
        settings_with(|v| {
            v["disableAllHooks"] = false.into();
            v["sandbox"]["filesystem"] = serde_json::json!({"disabled": false});
            v["env"] = serde_json::json!({"RUST_LOG": "info"});
        }),
        json(r#"{"disableAllHooks": true, "sandbox": {"filesystem": {"disabled": true}}}"#),
    )
    .expect("the agent's settings outrank the user's");
}

/// Each agent runs with its own config folder, named to Claude Code with `CLAUDE_CONFIG_DIR`, so
/// the caller's personal config never reaches it: that folder's settings are the ones checked,
/// its loaded files are denied to the agent's file tools, and the caller's folder is ignored.
#[test]
fn the_user_config_folder_is_the_agents_own() {
    let w = World::new();
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    let all = w.root.join("hylla/.records");
    let user_home = w.base().join("user");
    std::fs::create_dir_all(&user_home).unwrap();
    let callers = w.base().join("callers-config");
    touch(&callers.join("settings.json"));
    std::fs::write(
        callers.join("settings.json"),
        serde_json::json!({"sandbox": {"filesystem": {"allowWrite": [&all]}}}).to_string(),
    )
    .unwrap();
    let env = Environment {
        user_home: Some(user_home.clone()),
        claude_config_dir: Some(callers.clone()),
        ..clean_env()
    };
    let go = || prepare(&w.place(), &env, "b1", Mode::Start, &[], "claude", &w.exe);
    let launch = go().expect("the caller's config folder is not the agent's");
    let config = config_dir(&w, "b1");
    assert_eq!(
        launch.env,
        [("CLAUDE_CONFIG_DIR".to_owned(), config.display().to_string())]
    );
    std::fs::write(
        config.join("settings.json"),
        serde_json::json!({"sandbox": {"filesystem": {"allowWrite": [&all]}}}).to_string(),
    )
    .unwrap();
    assert!(
        matches!(go(), Err(LaunchError::WriteScopeCoversRecords { .. })),
        "the agent's own user settings are read"
    );
    std::fs::write(config.join("settings.json"), "{}").unwrap();
    go().expect("with its settings clean it starts");
    let merged: serde_json::Value = read_json(&w.records("b1").join("settings.json"));
    let deny = merged["permissions"]["deny"].as_array().unwrap();
    for tail in [
        "settings.json",
        "skills/**",
        "agents/**",
        "hooks/**",
        "plugins/**",
    ] {
        let rule = serde_json::json!(format!("Edit(/{}/{tail})", config.display()));
        assert!(deny.contains(&rule), "{rule} in {deny:?}");
    }
    assert!(
        !deny.iter().any(|r| {
            let r = r.as_str().unwrap();
            r.contains(&format!("{}/.claude/", user_home.display()))
                || r.contains(&callers.display().to_string())
        }),
        "neither of the caller's folders is named: {deny:?}"
    );
}

/// Skills, subagents and commands load from the home and can carry hooks that run outside the
/// sandbox, so a start refuses one the launcher did not write.
#[test]
fn prepare_refuses_a_skill_subagent_or_command_the_launcher_did_not_write() {
    let w = World::new();
    let home = new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap()
    .into_std_path_buf();
    for rel in [
        ".claude/skills/x/SKILL.md",
        ".claude/agents/x.md",
        ".claude/commands/c.md",
    ] {
        let planted = home.join(rel);
        touch(&planted);
        match start(&w, "b1", Mode::Start, &[]) {
            Err(LaunchError::HomeHoldsConfig { path }) => assert_eq!(path, planted),
            other => panic!("{rel}: {other:?}"),
        }
        assert!(w.run_dirs().is_empty(), "a refusal mints nothing");
        std::fs::remove_file(&planted).unwrap();
    }
    let link = home.join(".claude/agents/y.md");
    std::os::unix::fs::symlink(w.base(), &link).unwrap();
    match start(&w, "b1", Mode::Start, &[]) {
        Err(LaunchError::HomeHoldsConfig { path }) => assert_eq!(path, link),
        other => panic!("{other:?}"),
    }
    std::fs::remove_file(&link).unwrap();
    start(&w, "b1", Mode::Start, &[]).expect("empty folders load nothing and pass");
}

#[test]
fn the_permission_mode_is_recorded_checked_and_passed() {
    let w = World::new();
    let mut spec = w.spec("x1", "builder", &[]);
    spec.permission_mode = Some("yolo".into());
    assert!(matches!(
        new_agent(&w.place(), &clean_env(), spec, &w.exe),
        Err(LaunchError::BadPermissionMode { mode, .. }) if mode == "yolo"
    ));
    assert!(!w.home("x1").exists());
    let mut spec = w.spec("x1", "builder", &[]);
    spec.permission_mode = Some("bypassPermissions".into());
    assert!(matches!(
        new_agent(&w.place(), &clean_env(), spec, &w.exe),
        Err(LaunchError::PermissionModeRefused { mode }) if mode == "bypassPermissions"
    ));
    assert!(!w.home("x1").exists());

    let mut spec = w.spec("p1", "builder", &[]);
    spec.permission_mode = Some("plan".into());
    new_agent(&w.place(), &clean_env(), spec, &w.exe).unwrap();
    assert_eq!(record(&w.records("p1")).permission_mode, "plan");
    let argv = start(&w, "p1", Mode::Start, &[]).unwrap();
    assert!(
        argv.contains(&"--permission-mode=plan".to_owned()),
        "{argv:?}"
    );

    // A record edited to a mode Claude Code does not know is refused at start.
    let path = w.records("p1").join("agent.json");
    let mut r: serde_json::Value = read_json(&path);
    r["permission_mode"] = "yolo".into();
    std::fs::write(&path, r.to_string()).unwrap();
    assert!(matches!(
        start(&w, "p1", Mode::Start, &[]),
        Err(LaunchError::BadPermissionMode { .. })
    ));
    // A record edited to the mode that skips the permission checks is refused at every start.
    r["permission_mode"] = "bypassPermissions".into();
    std::fs::write(&path, r.to_string()).unwrap();
    for mode in [Mode::Start, Mode::Resume, Mode::Restart] {
        assert!(
            matches!(
                start(&w, "p1", mode, &[]),
                Err(LaunchError::PermissionModeRefused { .. })
            ),
            "{mode:?}"
        );
    }
}

#[test]
fn a_role_with_no_role_constitution_gets_the_shared_one_alone() {
    let w = World::new();
    let home = new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(home.join("AGENTS.md")).unwrap(),
        agents_md(&document(), "builder") + &worktrees_md(&NO_WORKTREE)
    );
    assert!(!home.join(".claude/skills").exists());
}

/// The files in `dir` and below, each read, by path.
fn files_under(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(files_under(&path));
        } else {
            out.push((path.clone(), std::fs::read_to_string(&path).unwrap()));
        }
    }
    out
}

#[test]
fn generated_files_carry_no_source_or_rule_id_while_the_document_does() {
    let w = World::new();
    let doc = document();
    let home = new_agent(
        &w.place(),
        &clean_env(),
        w.spec("o1", "planner", &["build", "test", "plan"]),
        &w.exe,
    )
    .unwrap()
    .into_std_path_buf();
    // The oracle can tell: every rule carries a source, and the full renderers print it.
    let rules = doc
        .constitutions
        .iter()
        .flat_map(|c| &c.rules)
        .chain(doc.skills.iter().flat_map(|s| &s.rules));
    for r in rules {
        assert!(!r.source.trim().is_empty(), "{}", r.id);
    }
    assert!(shared_md(&doc).contains("Source:"));
    assert!(shared_md(&doc).contains("(rule shared-a)"));
    assert!(skill_md(&doc.skills[2]).contains("Source:"));

    let mut generated = files_under(&home.join(".claude/skills"));
    generated.push((
        home.join("AGENTS.md"),
        std::fs::read_to_string(home.join("AGENTS.md")).unwrap(),
    ));
    assert_eq!(generated.len(), 4, "AGENTS.md and three skills");
    for (path, text) in generated {
        assert!(!text.contains("Source:"), "{}", path.display());
        assert!(!text.contains("(rule "), "{}", path.display());
    }
}

#[test]
fn new_refuses_each_bad_declaration_by_its_variant_beside_an_accepted_control() {
    let w = World::new();
    let place = w.place();
    let env = clean_env();
    let refuse = |spec| new_agent(&place, &env, spec, &w.exe).unwrap_err();

    assert!(matches!(
        refuse(w.spec("x1", "ghost", &[])),
        LaunchError::UnknownRole { role, .. } if role == "ghost"
    ));
    assert!(matches!(
        refuse(w.spec("x1", "planner", &["ghost"])),
        LaunchError::UnknownSkill { skill } if skill == "ghost"
    ));
    match refuse(w.spec("x1", "planner", &["build"])) {
        LaunchError::MissingRequiredSkills { missing } => {
            assert_eq!(missing, [("build".to_owned(), "test".to_owned())]);
        }
        other => panic!("{other}"),
    }
    match refuse(w.spec("x1", "planner", &["build", "test"])) {
        LaunchError::MissingRequiredSkills { missing } => {
            assert_eq!(missing, [("test".to_owned(), "plan".to_owned())]);
        }
        other => panic!("{other}"),
    }
    assert!(matches!(
        refuse(w.spec("X1", "planner", &[])),
        LaunchError::BadName { .. }
    ));
    let mut zero = w.spec("x1", "planner", &[]);
    zero.compaction_warn = 0;
    assert!(matches!(refuse(zero), LaunchError::BadCompactionWarn));
    let mut zero = w.spec("x1", "planner", &[]);
    zero.compaction_alarm = 0;
    assert!(matches!(refuse(zero), LaunchError::BadCompactionAlarm));
    for (warn, alarm) in [(3, 3), (4, 3)] {
        let mut s = w.spec("x1", "planner", &[]);
        (s.compaction_warn, s.compaction_alarm) = (warn, alarm);
        assert!(matches!(
            refuse(s),
            LaunchError::CompactionAlarmNotAboveWarn { warn: w2, alarm: a2 }
                if (w2, a2) == (warn, alarm)
        ));
    }
    let mut flag = w.spec("x1", "planner", &[]);
    flag.restart_prompt = Some("--continue".into());
    assert!(matches!(refuse(flag), LaunchError::BadRestartPrompt));

    let not_json = w.base().join("bad.json");
    std::fs::write(&not_json, "{not json").unwrap();
    let array = w.base().join("array.json");
    std::fs::write(&array, "[]").unwrap();
    let mut s = w.spec("x1", "planner", &[]);
    s.settings = not_json.clone();
    assert!(matches!(refuse(s), LaunchError::SettingsNotJson { .. }));
    let mut s = w.spec("x1", "planner", &[]);
    s.settings = array.clone();
    assert!(matches!(refuse(s), LaunchError::SettingsNotObject { .. }));
    let mut s = w.spec("x1", "planner", &[]);
    s.mcp_config = not_json;
    assert!(matches!(refuse(s), LaunchError::McpConfigNotJson { .. }));
    let mut s = w.spec("x1", "planner", &[]);
    s.mcp_config = w.settings.clone();
    assert!(matches!(refuse(s), LaunchError::McpConfigShape { .. }));
    let two = w.base().join("two-servers.json");
    std::fs::write(
        &two,
        r#"{"mcpServers": {"hylla_board": {"command": "x"}, "github": {"command": "x"}}}"#,
    )
    .unwrap();
    let mut s = w.spec("x1", "planner", &[]);
    s.mcp_config = two;
    assert!(matches!(
        refuse(s),
        LaunchError::McpServerNotGated { server, .. } if server == "github"
    ));
    assert!(matches!(
        refuse(w.spec("x1", "orch", &[])),
        LaunchError::NoCeiling { role } if role == "orch"
    ));
    let mut s = w.spec("x1", "planner", &[]);
    s.hylla_program = w.base().join("absent");
    assert!(matches!(
        refuse(s),
        LaunchError::Mint(hylla_agent_launch::MintError::BadProgram { .. })
    ));

    let mut bad_doc = document();
    bad_doc.skills[0].rules[0].body.push('!');
    let tampered = w.base().join("tampered");
    write_document(&tampered, &bad_doc);
    let mut s = w.spec("x1", "planner", &[]);
    s.source = tampered;
    assert!(matches!(refuse(s), LaunchError::Document(_)));

    assert!(!w.home("x1").exists(), "a refusal makes no home");
    new_agent(
        &place,
        &env,
        w.spec("x1", "planner", &["build", "test", "plan"]),
        &w.exe,
    )
    .expect("the control is accepted");
    let mut close = w.spec("x2", "planner", &[]);
    (close.compaction_warn, close.compaction_alarm) = (3, 4);
    new_agent(&place, &env, close, &w.exe).expect("an alarm one above the warn is accepted");
    assert!(matches!(
        refuse(w.spec("x1", "builder", &[])),
        LaunchError::HomeExists { .. }
    ));
}

#[test]
fn a_home_inside_a_git_repo_is_refused_and_one_outside_is_accepted() {
    let w = World::new();
    let repo = w.base().join("repo");
    git_init(&repo, false);
    let inside = w.place_at(&repo.join(".hylla").join("agents"));
    let err = new_agent(&inside, &clean_env(), w.spec("b1", "builder", &[]), &w.exe).unwrap_err();
    match err {
        LaunchError::HomeInsideRepo { git_dir, .. } => assert_eq!(git_dir, repo.join(".git")),
        other => panic!("{other}"),
    }
    assert!(!repo.join(".hylla/agents/hylla/b1").exists());

    let bare = w.base().join("bare.git");
    git_init(&bare, true);
    let in_bare = w.place_at(&bare.join("agents"));
    assert!(matches!(
        new_agent(&in_bare, &clean_env(), w.spec("b1", "builder", &[]), &w.exe),
        Err(LaunchError::HomeInsideRepo { .. })
    ));

    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .expect("outside every repo is accepted");
    start(&w, "b1", Mode::Start, &[]).expect("and starts");

    // A repo made around an existing home is caught at start.
    git_init(&w.root, false);
    assert!(matches!(
        start(&w, "b1", Mode::Start, &[]),
        Err(LaunchError::HomeInsideRepo { .. })
    ));
}

#[test]
fn rules_above_the_home_are_refused_except_the_user_config_folder() {
    let w = World::new();
    let base = w.base();
    let place = w.place();
    for (i, rel) in ["CLAUDE.md", "AGENTS.md", ".claude/skills/x/SKILL.md"]
        .iter()
        .enumerate()
    {
        let planted = base.join(rel);
        touch(&planted);
        let name = format!("a{i}");
        match new_agent(&place, &clean_env(), w.spec(&name, "builder", &[]), &w.exe) {
            Err(LaunchError::RulesAboveHome { path }) => {
                let want = if rel.starts_with(".claude/") {
                    base.join(".claude/skills")
                } else {
                    planted.clone()
                };
                assert_eq!(path, want);
            }
            other => panic!("{rel}: {other:?}"),
        }
        std::fs::remove_file(&planted).unwrap();
        if rel.starts_with(".claude/") {
            std::fs::remove_dir_all(base.join(".claude")).unwrap();
        }
    }

    // The user config folder may carry rules and skills; the user home itself may not.
    touch(&base.join(".claude/CLAUDE.md"));
    touch(&base.join(".claude/skills/x/SKILL.md"));
    let user = Environment {
        user_home: Some(base.clone()),
        ..clean_env()
    };
    assert!(matches!(
        new_agent(&place, &clean_env(), w.spec("u1", "builder", &[]), &w.exe),
        Err(LaunchError::RulesAboveHome { .. })
    ));
    new_agent(&place, &user, w.spec("u1", "builder", &[]), &w.exe)
        .expect("the user config folder is exempt");
    prepare(&place, &user, "u1", Mode::Start, &[], "claude", &w.exe).expect("at start too");
    touch(&base.join("CLAUDE.md"));
    assert!(matches!(
        prepare(&place, &user, "u1", Mode::Start, &[], "claude", &w.exe),
        Err(LaunchError::RulesAboveHome { path }) if path == base.join("CLAUDE.md")
    ));
}

#[test]
fn a_worktree_carrying_what_loads_from_an_added_folder_is_refused() {
    let w = World::new();
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    for rel in [".claude/skills", ".claude/commands", ".claude/agents"] {
        let wt = w.worktree(&rel.replace(['.', '/'], "-"));
        std::fs::create_dir_all(wt.join(rel)).unwrap();
        match worktree_add(&w.place(), "b1", &wt) {
            Err(LaunchError::WorktreeCarriesConfig { path }) => assert_eq!(path, wt.join(rel)),
            other => panic!("{rel}: {other:?}"),
        }
        assert!(matches!(
            start(&w, "b1", Mode::Start, std::slice::from_ref(&wt)),
            Err(LaunchError::WorktreeCarriesConfig { .. })
        ));
    }
    assert!(record(&w.records("b1")).worktrees.is_empty());

    // What is proven not to load from an added folder is accepted.
    let wt = w.worktree("plain");
    git_init(&wt, false);
    for rel in [
        "CLAUDE.md",
        "AGENTS.md",
        ".claude/settings.json",
        ".mcp.json",
        ".claude/rules/style.md",
    ] {
        touch(&wt.join(rel));
    }
    worktree_add(&w.place(), "b1", &wt).expect("rules files that do not load are accepted");
    start(&w, "b1", Mode::Start, &[]).expect("and start accepts it");
}

#[test]
fn a_worktree_overlapping_the_home_is_refused() {
    let w = World::new();
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    let home = w.home("b1");
    let inner = home.join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    for wt in [home.clone(), inner, w.root.clone()] {
        assert!(
            matches!(
                worktree_add(&w.place(), "b1", &wt),
                Err(LaunchError::WorktreeOverlapsHome { .. })
            ),
            "{}",
            wt.display()
        );
    }
    let file = w.base().join("file");
    touch(&file);
    assert!(matches!(
        worktree_add(&w.place(), "b1", &file),
        Err(LaunchError::WorktreeNotDir { .. })
    ));
    assert!(matches!(
        worktree_add(&w.place(), "b1", &w.base().join("absent")),
        Err(LaunchError::WorktreeMissing { .. })
    ));
}

#[test]
fn a_worktree_overlapping_the_records_is_refused() {
    let w = World::new();
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b2", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    let records_root = w.records("b1").parent().unwrap().to_owned();
    let link = w.base().join("records-link");
    std::os::unix::fs::symlink(&records_root, &link).unwrap();
    for wt in [records_root.clone(), w.records("b1"), w.records("b2"), link] {
        assert!(
            matches!(
                worktree_add(&w.place(), "b1", &wt),
                Err(LaunchError::WorktreeOverlapsRecords { .. })
            ),
            "worktree add {}",
            wt.display()
        );
        assert!(
            matches!(
                start(&w, "b1", Mode::Start, std::slice::from_ref(&wt)),
                Err(LaunchError::WorktreeOverlapsRecords { .. })
            ),
            "start --worktree {}",
            wt.display()
        );
    }
    assert!(record(&w.records("b1")).worktrees.is_empty());
}

#[test]
fn the_added_dir_instructions_setting_is_refused() {
    let w = World::new();
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    let on = Environment {
        added_dir_instructions: true,
        ..clean_env()
    };
    assert!(matches!(
        prepare(&w.place(), &on, "b1", Mode::Start, &[], "claude", &w.exe),
        Err(LaunchError::AddedDirInstructionsOn { var })
            if var == "CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD"
    ));
    start(&w, "b1", Mode::Start, &[]).expect("unset is accepted");
}

#[test]
fn worktrees_are_added_dropped_and_reattached_in_order() {
    let w = World::new();
    let mut spec = w.spec("b1", "builder", &[]);
    spec.model = Some("opus".into());
    spec.args = vec!["--channels=plugin:hylla".into()];
    new_agent(&w.place(), &clean_env(), spec, &w.exe).unwrap();
    let (a, b, c) = (w.worktree("a"), w.worktree("b"), w.worktree("c"));
    worktree_add(&w.place(), "b1", &a).unwrap();
    assert!(matches!(
        worktree_add(&w.place(), "b1", &a),
        Err(LaunchError::WorktreeAlreadyRecorded { .. })
    ));
    worktree_add(&w.place(), "b1", &b).unwrap();
    assert!(matches!(
        worktree_drop(&w.place(), "b1", &c),
        Err(LaunchError::WorktreeNotRecorded { .. })
    ));
    let argv = start(&w, "b1", Mode::Start, &[c.clone(), a.clone()]).unwrap();
    let records = w.records("b1");
    let r = records.display();
    let start_argv = vec![
        "claude".to_owned(),
        "--name=b1".into(),
        "--model=opus".into(),
        format!("--add-dir={}", a.display()),
        format!("--add-dir={}", b.display()),
        format!("--add-dir={}", c.display()),
        format!("--settings={r}/settings.json"),
        "--permission-mode=auto".into(),
        format!("--mcp-config={r}/mcp.json"),
        "--strict-mcp-config".into(),
        "--channels=plugin:hylla".into(),
    ];
    assert_eq!(argv, start_argv);
    let mut resume = start_argv.clone();
    resume.push("--continue".into());
    assert_eq!(start(&w, "b1", Mode::Resume, &[]).unwrap(), resume);

    std::fs::write(records.join("state.json"), "{\"compactions\": 3}\n").unwrap();
    touch(&records.join("notice.json"));
    let mut restart = start_argv.clone();
    restart.push("--".into());
    restart.push(record(&records).restart_prompt);
    assert_eq!(start(&w, "b1", Mode::Restart, &[]).unwrap(), restart);
    assert_eq!(state(&records).compactions, 0);
    assert!(!records.join("notice.json").exists());

    let (shown, shown_argv) = show(&w.place(), "b1", Mode::Restart, "claude").unwrap();
    assert_eq!(shown_argv, restart);
    assert_eq!(shown.worktrees.len(), 3);

    worktree_drop(&w.place(), "b1", &b).unwrap();
    std::fs::remove_dir(&c).unwrap();
    worktree_drop(&w.place(), "b1", &c).expect("a gone worktree drops by its recorded path");
    let left: Vec<PathBuf> = record(&records)
        .worktrees
        .into_iter()
        .map(Into::into)
        .collect();
    assert_eq!(left, [a]);
}

#[test]
fn start_rewrites_generated_files_from_the_current_document() {
    let w = World::new();
    let home = new_agent(
        &w.place(),
        &clean_env(),
        w.spec("o1", "planner", &["plan"]),
        &w.exe,
    )
    .unwrap();
    let mut doc = document();
    doc.constitutions[0].rules.push(rule("shared-b"));
    doc.skills[2].index = "A new plan index.".into();
    doc.digest = content_digest(&doc).unwrap();
    write_document(&w.source, &doc);
    start(&w, "o1", Mode::Start, &[]).unwrap();
    let agents = std::fs::read_to_string(home.join("AGENTS.md")).unwrap();
    assert_eq!(
        agents,
        agents_md(&doc, "planner") + &worktrees_md(&NO_WORKTREE)
    );
    assert!(agents.contains("## Title shared-b"), "{agents}");
    let plan = std::fs::read_to_string(home.join(".claude/skills/plan/SKILL.md")).unwrap();
    assert_eq!(plan, skill_md_light(&doc.skills[2]));
    assert!(plan.contains("A new plan index."), "{plan}");
    // The owner's declared settings are never rewritten, and their edit reaches the next start.
    let declared = w.records("o1").join("declared-settings.json");
    let mine = settings_with(|s| s["mine"] = true.into()).to_string();
    std::fs::write(&declared, &mine).unwrap();
    start(&w, "o1", Mode::Start, &[]).unwrap();
    assert_eq!(std::fs::read_to_string(&declared).unwrap(), mine);
    let merged: serde_json::Value = read_json(&w.records("o1").join("settings.json"));
    assert_eq!(merged["mine"], true);
}

#[test]
fn a_hand_edited_generated_file_is_refused_and_left_as_it_is() {
    let w = World::new();
    let home = new_agent(
        &w.place(),
        &clean_env(),
        w.spec("o1", "planner", &["plan"]),
        &w.exe,
    )
    .unwrap();
    for rel in ["AGENTS.md", ".claude/skills/plan/SKILL.md"] {
        let path = home.join(rel);
        let original = std::fs::read(&path).unwrap();
        std::fs::write(&path, "my own edit\n").unwrap();
        match start(&w, "o1", Mode::Start, &[]) {
            Err(LaunchError::GeneratedFileChanged { path: named }) => {
                assert_eq!(named, path.as_std_path());
            }
            other => panic!("{rel}: {other:?}"),
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "my own edit\n");
        std::fs::write(&path, original).unwrap();
        start(&w, "o1", Mode::Start, &[]).expect("restored bytes match the stamp");
    }
    // A deleted generated file is written again: nothing is lost by it.
    std::fs::remove_file(home.join("AGENTS.md")).unwrap();
    start(&w, "o1", Mode::Start, &[]).unwrap();
    assert!(home.join("AGENTS.md").exists());
}

#[test]
fn compacted_warns_once_at_the_warn_count_and_alarms_once_at_the_alarm_count() {
    let w = World::new();
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    let notice_path = w.records("b1").join("notice.json");
    // The board post is proven through the binary in cli.rs; here only the count and level.
    let notice = || {
        let n = read_json::<Notice>(&notice_path);
        (n.name, n.compactions, n.level)
    };
    let once = || compacted(&w.place(), "b1", &b"{\"trigger\":\"auto\"}"[..]).unwrap();

    let done = once();
    assert_eq!((done.compactions, done.level), (1, Level::None));
    assert!(!notice_path.exists(), "no notice before the warn count");

    let done = once();
    assert_eq!(
        (done.compactions, done.warn, done.alarm, done.level),
        (2, 2, 5, Level::Warn)
    );
    let warned = ("b1".to_owned(), 2, Level::Warn);
    assert_eq!(notice(), warned);
    let text = std::fs::read_to_string(&notice_path).unwrap();
    assert!(text.contains("\"level\": \"warn\""), "{text}");

    for n in 3..=4 {
        let done = once();
        assert_eq!((done.compactions, done.level), (n, Level::None));
        assert_eq!(notice(), warned, "a count between fires nothing new");
    }

    let done = once();
    assert_eq!((done.compactions, done.level), (5, Level::Alarm));
    let alarmed = ("b1".to_owned(), 5, Level::Alarm);
    assert_eq!(notice(), alarmed);

    let done = once();
    assert_eq!((done.compactions, done.level), (6, Level::None));
    assert_eq!(
        notice(),
        alarmed,
        "a count after the alarm fires nothing new"
    );

    start(&w, "b1", Mode::Restart, &[]).unwrap();
    let after = state(&w.records("b1"));
    assert_eq!((after.compactions, after.card_key), (0, None));
    assert!(after.run_dir.is_some(), "the restart's own run is kept");
    assert!(!notice_path.exists(), "restart clears the notice");
    assert_eq!(once().level, Level::None, "and the count starts again");

    assert!(matches!(
        compacted(&w.place(), "ghost", &b""[..]),
        Err(LaunchError::NoSuchAgent { .. })
    ));
}

/// A skill folder under the world: a SKILL.md and a nested file.
fn skill_dir(w: &World, name: &str) -> PathBuf {
    let dir = w.base().join("skill-src").join(name);
    std::fs::create_dir_all(dir.join("refs")).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: Use {name}.\n---\n\n# {name}\n"),
    )
    .unwrap();
    std::fs::write(dir.join("refs/notes.md"), format!("Notes for {name}.\n")).unwrap();
    dir
}

#[test]
fn a_skill_folder_is_copied_whole_and_follows_its_source() {
    let w = World::new();
    let src = skill_dir(&w, "drain");
    let mut spec = w.spec("o1", "planner", &["plan"]);
    spec.skill_dirs = vec![src.clone()];
    let home = new_agent(&w.place(), &clean_env(), spec, &w.exe)
        .unwrap()
        .into_std_path_buf();
    let recorded: Vec<PathBuf> = record(&w.records("o1"))
        .skill_dirs
        .into_iter()
        .map(Into::into)
        .collect();
    assert_eq!(recorded, std::slice::from_ref(&src));
    for rel in ["SKILL.md", "refs/notes.md"] {
        assert_eq!(
            std::fs::read(home.join(".claude/skills/drain").join(rel)).unwrap(),
            std::fs::read(src.join(rel)).unwrap(),
            "{rel}"
        );
    }
    let stamp: Stamp = read_json(&w.records("o1").join("stamp.json"));
    assert!(
        stamp
            .files
            .contains_key(".claude/skills/drain/refs/notes.md")
    );

    // An edit at the source reaches the home on the next start.
    std::fs::write(src.join("refs/notes.md"), "New notes.\n").unwrap();
    start(&w, "o1", Mode::Start, &[]).unwrap();
    assert_eq!(
        std::fs::read_to_string(home.join(".claude/skills/drain/refs/notes.md")).unwrap(),
        "New notes.\n"
    );

    // A hand edit in the home is refused and kept.
    let copy = home.join(".claude/skills/drain/SKILL.md");
    std::fs::write(&copy, "my own edit\n").unwrap();
    match start(&w, "o1", Mode::Start, &[]) {
        Err(LaunchError::GeneratedFileChanged { path }) => assert_eq!(path, copy),
        other => panic!("{other:?}"),
    }
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), "my own edit\n");
    std::fs::write(&copy, std::fs::read(src.join("SKILL.md")).unwrap()).unwrap();
    start(&w, "o1", Mode::Start, &[]).expect("restored bytes match the stamp");

    // A link inside the folder is refused; removing it is accepted.
    let link = src.join("refs/outside.md");
    std::os::unix::fs::symlink(w.base().join("settings.json"), &link).unwrap();
    match start(&w, "o1", Mode::Start, &[]) {
        Err(LaunchError::SkillDirEntryNotRegular { path }) => assert_eq!(path, link),
        other => panic!("{other:?}"),
    }
    std::fs::remove_file(&link).unwrap();
    start(&w, "o1", Mode::Start, &[]).expect("without the link it starts");

    // A folder gone at start is refused.
    std::fs::remove_dir_all(&src).unwrap();
    assert!(matches!(
        start(&w, "o1", Mode::Start, &[]),
        Err(LaunchError::SkillDirMissing { .. })
    ));
}

#[test]
fn skill_folders_are_refused_on_a_taken_name_or_no_skill_md_beside_accepted_controls() {
    let w = World::new();
    let place = w.place();
    let env = clean_env();
    let with = |name: &str, skills: &[&str], dirs: Vec<PathBuf>| {
        let mut spec = w.spec(name, "planner", skills);
        spec.skill_dirs = dirs;
        new_agent(&place, &env, spec, &w.exe)
    };

    // A folder named as a chosen skill is refused; the same folder beside unchosen skills is not.
    let plan = skill_dir(&w, "plan");
    assert!(matches!(
        with("x1", &["plan"], vec![plan.clone()]),
        Err(LaunchError::SkillNameTaken { name }) if name == "plan"
    ));
    with("c1", &[], vec![plan]).expect("plan is not chosen, so the folder may take its name");

    // Two folders with one name are refused; two names are accepted.
    let first = skill_dir(&w, "drain");
    let second = w.base().join("other").join("drain");
    std::fs::create_dir_all(second.parent().unwrap()).unwrap();
    std::fs::rename(skill_dir(&w, "spare"), &second).unwrap();
    assert!(matches!(
        with("x1", &[], vec![first.clone(), second]),
        Err(LaunchError::SkillNameTaken { name }) if name == "drain"
    ));
    with("c2", &[], vec![first.clone(), skill_dir(&w, "spare")]).expect("two names are accepted");

    // A folder with no SKILL.md is refused; with one it is accepted.
    let bare = skill_dir(&w, "bare");
    std::fs::remove_file(bare.join("SKILL.md")).unwrap();
    assert!(matches!(
        with("x1", &[], vec![bare.clone()]),
        Err(LaunchError::SkillDirNoSkillMd { path }) if path == bare
    ));

    // A SKILL.md that is a link is refused; a regular one is accepted.
    let linked = skill_dir(&w, "linked");
    std::fs::remove_file(linked.join("SKILL.md")).unwrap();
    std::os::unix::fs::symlink(w.base().join("settings.json"), linked.join("SKILL.md")).unwrap();
    assert!(matches!(
        with("x1", &[], vec![linked.clone()]),
        Err(LaunchError::SkillDirEntryNotRegular { path }) if path == linked.join("SKILL.md")
    ));
    std::fs::remove_file(linked.join("SKILL.md")).unwrap();
    std::fs::write(linked.join("SKILL.md"), "# linked\n").unwrap();
    with("c3", &[], vec![linked]).expect("a regular SKILL.md is accepted");

    // A name that is not a slug is refused.
    let upper = skill_dir(&w, "Upper");
    assert!(matches!(
        with("x1", &[], vec![upper]),
        Err(LaunchError::BadSkillDirName { .. })
    ));

    // A folder that is gone is refused; made, it is accepted.
    let late = w.base().join("skill-src").join("late");
    assert!(matches!(
        with("x1", &[], vec![late.clone()]),
        Err(LaunchError::SkillDirMissing { path }) if path == late
    ));
    assert_eq!(skill_dir(&w, "late"), late);
    with("c4", &[], vec![late]).expect("once made, the folder is accepted");

    // A folder holding the home would copy the home into itself.
    std::fs::create_dir_all(&w.root).unwrap();
    std::fs::write(w.root.join("SKILL.md"), "# agents\n").unwrap();
    assert!(matches!(
        with("x1", &[], vec![w.root.clone()]),
        Err(LaunchError::SkillDirOverlapsHome { path, .. }) if path == w.root
    ));
    assert!(!w.home("x1").exists(), "a refusal makes no home");

    std::fs::write(bare.join("SKILL.md"), "# bare\n").unwrap();
    with("x1", &[], vec![bare]).expect("with a SKILL.md it is accepted");
}

/// An agent `o1` with the skill folder `drain`, and the home's path.
fn agent_with_drain(w: &World) -> (PathBuf, PathBuf) {
    let src = skill_dir(w, "drain");
    let mut spec = w.spec("o1", "planner", &[]);
    spec.skill_dirs = vec![src.clone()];
    let home = new_agent(&w.place(), &clean_env(), spec, &w.exe)
        .unwrap()
        .into_std_path_buf();
    (src, home)
}

#[test]
fn a_file_deleted_at_the_source_leaves_the_home_unless_it_was_hand_edited() {
    let w = World::new();
    let (src, home) = agent_with_drain(&w);
    let copy = home.join(".claude/skills/drain/refs/notes.md");
    let records = w.records("o1");
    let stamped = |records: &Path| {
        read_json::<Stamp>(&records.join("stamp.json"))
            .files
            .contains_key(".claude/skills/drain/refs/notes.md")
    };
    assert!(copy.exists() && stamped(&records));

    std::fs::remove_file(src.join("refs/notes.md")).unwrap();
    start(&w, "o1", Mode::Start, &[]).unwrap();
    assert!(
        !copy.exists(),
        "the launcher's own copy goes with its source"
    );
    assert!(!stamped(&records));

    // Back at the source, it is written again, not refused as a hand edit.
    std::fs::write(src.join("refs/notes.md"), "Back.\n").unwrap();
    start(&w, "o1", Mode::Start, &[]).expect("a returning file is not a hand edit");
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), "Back.\n");

    // A hand-edited copy is left where it is when its source goes.
    std::fs::write(&copy, "my own edit\n").unwrap();
    std::fs::remove_file(src.join("refs/notes.md")).unwrap();
    start(&w, "o1", Mode::Start, &[]).unwrap();
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), "my own edit\n");
}

#[test]
fn a_link_in_the_home_is_refused_and_nothing_is_written_through_it() {
    let w = World::new();
    let (_src, home) = agent_with_drain(&w);
    let outside = w.base().join("outside");
    std::fs::create_dir_all(&outside).unwrap();

    // A folder swapped for a link would carry the copy out of the home.
    let refs = home.join(".claude/skills/drain/refs");
    std::fs::remove_dir_all(&refs).unwrap();
    std::os::unix::fs::symlink(&outside, &refs).unwrap();
    match start(&w, "o1", Mode::Start, &[]) {
        Err(LaunchError::HomeEntryIsLink { path }) => assert_eq!(path, refs),
        other => panic!("{other:?}"),
    }
    assert!(!outside.join("notes.md").exists(), "nothing went outside");
    std::fs::remove_file(&refs).unwrap();
    start(&w, "o1", Mode::Start, &[]).expect("without the link it starts");
    assert!(refs.join("notes.md").exists());

    // A link under the temporary name is replaced, never written through.
    let target = outside.join("target.md");
    std::fs::write(&target, "kept\n").unwrap();
    let records = w.records("o1");
    let tmp = records.join("state.json.tmp-launcher");
    std::os::unix::fs::symlink(&target, &tmp).unwrap();
    compacted(&w.place(), "o1", &b"{}"[..]).unwrap();
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "kept\n");
    assert_eq!(state(&records).compactions, 1);

    // A stamp entry that climbs out of the home is refused, so nothing outside is removed.
    let stamp_path = records.join("stamp.json");
    let mut stamp: Stamp = read_json(&stamp_path);
    let original = stamp.clone();
    stamp
        .files
        .insert("../../../outside/target.md".into(), sha256(b"kept\n"));
    std::fs::write(&stamp_path, serde_json::to_string(&stamp).unwrap()).unwrap();
    assert!(matches!(
        start(&w, "o1", Mode::Start, &[]),
        Err(LaunchError::HomePathNotPlain { rel }) if rel == "../../../outside/target.md"
    ));
    assert!(target.exists());
    std::fs::write(&stamp_path, serde_json::to_string(&original).unwrap()).unwrap();
    start(&w, "o1", Mode::Start, &[]).expect("the true stamp is accepted");
}

#[test]
fn a_skill_folder_that_now_resolves_elsewhere_is_refused() {
    let w = World::new();
    let (src, _home) = agent_with_drain(&w);
    let moved = w.base().join("moved");
    std::fs::rename(&src, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &src).unwrap();
    match start(&w, "o1", Mode::Start, &[]) {
        Err(LaunchError::SkillDirMoved { path, now }) => {
            assert_eq!((path, now), (src.clone(), moved.clone()));
        }
        other => panic!("{other:?}"),
    }
    std::fs::remove_file(&src).unwrap();
    std::fs::rename(&moved, &src).unwrap();
    start(&w, "o1", Mode::Start, &[]).expect("back in place it starts");
}

fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::symlink_metadata(path)
        .unwrap()
        .permissions()
        .mode()
        & 0o777
}

/// The agent can edit its home, and the launcher runs the record's program outside the agent's
/// sandbox, so every launcher file lives outside the home, readable by the owner alone.
#[test]
fn the_launchers_files_live_in_owner_only_records_outside_the_home() {
    let w = World::new();
    let home = new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap()
    .into_std_path_buf();
    start(&w, "b1", Mode::Start, &[]).unwrap();
    let records = w.records("b1");
    assert!(!home.join(".launcher").exists());
    assert!(!home.join("mcp.json").exists());
    assert_eq!(mode(&w.root.join("hylla/.records")), 0o700);
    assert_eq!(mode(&records), 0o700);
    for file in [
        "agent.json",
        "stamp.json",
        "state.json",
        "declared-settings.json",
        "settings.json",
        "mcp.json",
    ] {
        assert_eq!(mode(&records.join(file)), 0o600, "{file}");
    }
    compacted(&w.place(), "b1", &b"{}"[..]).unwrap();
    compacted(&w.place(), "b1", &b"{}"[..]).unwrap();
    assert_eq!(mode(&records.join("notice.json")), 0o600);
}

#[test]
fn records_open_to_others_or_reached_through_a_link_are_refused() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new();
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    let all = w.root.join("hylla/.records");
    let records = w.records("b1");
    for dir in [&all, &records] {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o750)).unwrap();
        assert!(
            matches!(
                start(&w, "b1", Mode::Start, &[]),
                Err(LaunchError::RecordsUnsafe { path, .. }) if path == *dir
            ),
            "{}",
            dir.display()
        );
        assert!(matches!(
            compacted(&w.place(), "b1", &b"{}"[..]),
            Err(LaunchError::RecordsUnsafe { .. })
        ));
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    start(&w, "b1", Mode::Start, &[]).expect("owner-only records are accepted");

    // An agent's records swapped for a link are refused, and nothing is read through it.
    let moved = w.base().join("moved-records");
    std::fs::rename(&records, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &records).unwrap();
    assert!(matches!(
        start(&w, "b1", Mode::Start, &[]),
        Err(LaunchError::RecordsUnsafe { path, .. }) if path == records
    ));
    assert!(matches!(
        show(&w.place(), "b1", Mode::Start, "claude"),
        Err(LaunchError::RecordsUnsafe { .. })
    ));

    // A `.records` that is a link is refused at new, before any home is made.
    let w = World::new();
    let elsewhere = w.base().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::create_dir_all(w.root.join("hylla")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, w.root.join("hylla/.records")).unwrap();
    assert!(matches!(
        new_agent(&w.place(), &clean_env(), w.spec("b1", "builder", &[]), &w.exe),
        Err(LaunchError::RecordsUnsafe { path, .. }) if path == w.root.join("hylla/.records")
    ));
    assert!(!w.home("b1").exists(), "a refusal makes no home");
}

#[test]
fn a_home_in_the_old_layout_is_refused_by_name() {
    let w = World::new();
    let home = w.home("b1");
    touch(&home.join(".launcher/agent.json"));
    assert!(matches!(
        new_agent(&w.place(), &clean_env(), w.spec("b1", "builder", &[]), &w.exe),
        Err(LaunchError::OldLayout { path }) if path == home.join(".launcher")
    ));
    assert!(matches!(
        start(&w, "b1", Mode::Start, &[]),
        Err(LaunchError::OldLayout { path }) if path == home.join(".launcher")
    ));
    assert!(matches!(
        compacted(&w.place(), "b1", &b"{}"[..]),
        Err(LaunchError::OldLayout { .. })
    ));
    assert!(!w.records("b1").exists());

    // A home with no records at all is named, never read as an agent.
    let bare = w.home("c1");
    std::fs::create_dir_all(&bare).unwrap();
    assert!(matches!(
        show(&w.place(), "c1", Mode::Start, "claude"),
        Err(LaunchError::NoRecords { path }) if path == w.records("c1")
    ));
}

#[test]
fn the_records_folder_is_never_an_agent_and_a_home_never_overlaps_it() {
    let w = World::new();
    assert!(matches!(
        new_agent(
            &w.place(),
            &clean_env(),
            w.spec(".records", "builder", &[]),
            &w.exe
        ),
        Err(LaunchError::BadName { .. })
    ));
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    // Records left behind with no home are refused at new, never taken over.
    std::fs::remove_dir_all(w.home("b1")).unwrap();
    assert!(matches!(
        new_agent(&w.place(), &clean_env(), w.spec("b1", "builder", &[]), &w.exe),
        Err(LaunchError::RecordsExist { path }) if path == w.records("b1")
    ));
    // A home that resolves into the records would let the agent edit them.
    std::os::unix::fs::symlink(w.records("b1"), w.home("z1")).unwrap();
    assert!(matches!(
        start(&w, "z1", Mode::Start, &[]),
        Err(LaunchError::HomeOverlapsRecords { .. })
    ));
}

/// Each role starts from a ceiling the product seeds; the researcher has its own.
#[test]
fn each_role_maps_to_a_seeded_ceiling_and_the_researcher_to_its_own() {
    use hylla_agent_launch::ceiling_for_role;
    assert_eq!(ceiling_for_role("researcher"), Some("researcher"));
    let seed = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/hylla-settings/seed/lagom_policies.json");
    let all: Vec<serde_json::Value> = read_json(&seed);
    let seeded: Vec<&str> = all.iter().filter_map(|c| c["name"].as_str()).collect();
    for role in ["builder", "planner", "researcher"] {
        let ceiling = ceiling_for_role(role).unwrap();
        assert!(seeded.contains(&ceiling), "{role} -> {ceiling}");
    }
    assert!(seeded.contains(&hylla_agent_launch::gate::HOOK_CEILING));
    assert_eq!(ceiling_for_role("orch"), None);
}

#[test]
fn a_user_only_skill_keeps_its_flag_in_the_home() {
    let w = World::new();
    let mut doc = document();
    doc.skills[2].disable_model_invocation = true;
    doc.digest = content_digest(&doc).unwrap();
    write_document(&w.source, &doc);
    let home = new_agent(
        &w.place(),
        &clean_env(),
        w.spec("o1", "planner", &["plan"]),
        &w.exe,
    )
    .unwrap();
    let plan = std::fs::read_to_string(home.join(".claude/skills/plan/SKILL.md")).unwrap();
    assert_eq!(
        plan,
        "---\nname: plan\ndescription: Use plan.\ndisable-model-invocation: true\n---\n\n\
         # Skill plan\n\nIndex plan\n\nRequires: shared.\n\n## Title plan-a\n\nBody plan-a\n"
    );
    assert_eq!(plan, skill_md_light(&doc.skills[2]));
}
