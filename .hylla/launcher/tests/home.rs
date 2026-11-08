//! The launcher library against real folders, a real constitution document and real git.

mod common;

use std::path::{Path, PathBuf};

use common::{SETTINGS, World, clean_env, document, git_init, rule, touch, write_document};
use hylla_agent_launch::constitution::{content_digest, sha256, shared_md, skill_md};
use hylla_agent_launch::{
    AgentRecord, Environment, LaunchError, Level, Mode, Notice, Stamp, State, agents_md, compacted,
    new_agent, prepare, show, skill_md_light, worktree_add, worktree_drop,
};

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
         \n# Orch\n\nOrch index.\n\n## Title orch-a\n\nBody orch-a\n",
        "AGENTS.md is the shared constitution, then the role's"
    );
    assert_eq!(agents, agents_md(&doc, "planner"));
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
    assert_eq!(
        std::fs::read_to_string(home.join(".claude/settings.json")).unwrap(),
        SETTINGS
    );
    let records = w.records("o1");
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

    let hooks: serde_json::Value = read_json(&records.join("hooks.json"));
    let command = format!(
        "'{}' compacted --root '{}' --project 'hylla' 'o1'",
        w.exe.display(),
        w.root.display()
    );
    assert_eq!(
        hooks,
        serde_json::json!({"hooks": {"PostCompact": [{"hooks": [
            {"type": "command", "command": command, "timeout": 30}
        ]}]}}),
        "the hook outlasts the board post's 20 s bound, so the post always ends first"
    );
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
        agents_md(&document(), "builder")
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
        added_dir_instructions: false,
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
        user_home: None,
        added_dir_instructions: true,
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
        format!("--settings={r}/hooks.json"),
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
    assert_eq!(agents, agents_md(&doc, "planner"));
    assert!(agents.contains("## Title shared-b"), "{agents}");
    let plan = std::fs::read_to_string(home.join(".claude/skills/plan/SKILL.md")).unwrap();
    assert_eq!(plan, skill_md_light(&doc.skills[2]));
    assert!(plan.contains("A new plan index."), "{plan}");
    // The owner's settings are never rewritten.
    std::fs::write(home.join(".claude/settings.json"), "{\"mine\": true}").unwrap();
    start(&w, "o1", Mode::Start, &[]).unwrap();
    assert_eq!(
        std::fs::read_to_string(home.join(".claude/settings.json")).unwrap(),
        "{\"mine\": true}"
    );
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
        "hooks.json",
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
