//! An agent made from its role: the skills the document gives the role, the defaults read from the
//! repo, the worktree it must start in, and what one start may change.

mod common;

use std::path::{Path, PathBuf};

use common::{World, clean_env, document, script, write_document};
use hylla_agent_launch::constitution::{
    content_digest, document_defects, has_role_part, role_skills,
};
use hylla_agent_launch::render::worktrees_md;
use hylla_agent_launch::{
    Launch, LaunchError, Mode, defaults, new_agent, override_start, prepare, start_worktrees,
    worktrunk,
};

/// The fixture document with `build` given to builders.
fn builder_document() -> hylla_agent_launch::constitution::Document {
    let mut doc = document();
    doc.skills
        .iter_mut()
        .find(|s| s.name == "build")
        .unwrap()
        .roles = vec!["builder".into()];
    doc.digest = content_digest(&doc).unwrap();
    doc
}

/// A stand-in `wt` that lists `paths` as worktrees, plus one branch with no worktree.
fn fake_wt(w: &World, paths: &[&Path]) -> String {
    let items: Vec<serde_json::Value> = paths
        .iter()
        .map(|p| serde_json::json!({"branch": "work/x", "worktree": {"path": p}}))
        .chain([serde_json::json!({"branch": "work/none", "worktree": null})])
        .collect();
    let out = serde_json::json!({"schema": 2, "items": items}).to_string();
    let program = w.base().join("fake-bin").join("wt");
    script(
        &program,
        &format!("[ \"$1 $2\" = \"list --format=json\" ] || exit 9\ncat <<'EOF'\n{out}\nEOF"),
    );
    program.to_string_lossy().into_owned()
}

#[test]
fn a_role_gets_its_skills_and_every_skill_they_require() {
    let doc = builder_document();
    assert_eq!(role_skills(&doc, "builder"), ["build", "test", "plan"]);
    assert!(role_skills(&doc, "planner").is_empty());
}

#[test]
fn a_skill_naming_an_undeclared_role_is_refused() {
    let mut doc = document();
    doc.skills[0].roles = vec!["ghost".into()];
    doc.digest = content_digest(&doc).unwrap();
    let defects = document_defects(&doc, false).unwrap();
    assert!(
        defects
            .iter()
            .any(|d| d.contains("undeclared role \"ghost\"")),
        "{defects:?}"
    );
}

#[test]
fn a_role_with_no_part_of_its_own_is_known() {
    let doc = document();
    assert!(has_role_part(&doc, "planner"));
    assert!(!has_role_part(&doc, "builder"));
}

#[test]
fn the_worktree_section_names_each_worktree() {
    let none: [&str; 0] = [];
    assert!(worktrees_md(&none).contains("None is set"));
    let one = worktrees_md(&["/w/a"]);
    assert!(one.starts_with("\n# Your worktree\n"));
    assert!(one.contains("You work in `/w/a`."));
    let many = worktrees_md(&["/w/a", "/w/b"]);
    assert!(many.contains("- `/w/a`\n- `/w/b`\n"), "{many}");
}

#[test]
fn agents_md_ends_with_the_worktree_the_start_names() {
    let w = World::new();
    write_document(&w.source, &builder_document());
    let home = new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    let made = std::fs::read_to_string(home.join("AGENTS.md")).unwrap();
    assert!(made.ends_with("None is set. Ask the developer which worktree to work in.\n"));
    let wt = w.worktree("lane");
    prepare(
        &w.place(),
        &clean_env(),
        "b1",
        Mode::Start,
        std::slice::from_ref(&wt),
        "claude",
        &w.exe,
    )
    .unwrap();
    let started = std::fs::read_to_string(home.join("AGENTS.md")).unwrap();
    assert!(started.starts_with("# Shared\n"), "{started}");
    assert!(
        started.ends_with(&format!(
            "You work in `{}`. Run every command there, and read and edit files there.\n",
            wt.display()
        )),
        "{started}"
    );
}

fn launch(argv: &[&str]) -> Launch {
    Launch {
        home: "/h".into(),
        argv: argv.iter().map(|a| (*a).to_owned()).collect(),
        worktrees: vec![],
        env: vec![],
    }
}

#[test]
fn one_start_changes_the_model_and_adds_arguments_before_the_mode() {
    let mut l = launch(&["claude", "--name=b1", "--model=opus", "--continue"]);
    override_start(&mut l, Some("sonnet"), &["--verbose".into()]).unwrap();
    assert_eq!(
        l.argv,
        [
            "claude",
            "--name=b1",
            "--model=sonnet",
            "--verbose",
            "--continue"
        ]
    );
    let mut l = launch(&["claude", "--name=b1", "--", "go on"]);
    override_start(&mut l, Some("opus"), &[]).unwrap();
    assert_eq!(
        l.argv,
        ["claude", "--name=b1", "--model=opus", "--", "go on"]
    );
    let mut l = launch(&["claude", "--name=b1"]);
    override_start(&mut l, None, &["--debug".into()]).unwrap();
    assert_eq!(l.argv, ["claude", "--name=b1", "--debug"]);
}

#[test]
fn one_start_cannot_widen_what_the_agent_may_do() {
    let mut l = launch(&["claude", "--name=b1"]);
    let before = l.argv.clone();
    let err = override_start(&mut l, None, &["--settings=/tmp/x.json".into()]).unwrap_err();
    assert!(
        matches!(err, LaunchError::ArgWidensAuthority { .. }),
        "{err}"
    );
    assert_eq!(l.argv, before);
}

#[test]
fn worktrunk_output_gives_existing_worktrees_only() {
    let dir = tempfile::tempdir().unwrap();
    let real = std::fs::canonicalize(dir.path()).unwrap();
    let out = serde_json::json!({"items": [
        {"branch": "main", "worktree": {"path": real}},
        {"branch": "gone", "worktree": {"path": real.join("missing")}},
        {"branch": "bare", "worktree": null},
    ]})
    .to_string();
    let found = worktrunk::parse(out.as_bytes()).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path.as_std_path(), real);
    assert_eq!(found[0].branch.as_deref(), Some("main"));
    assert!(worktrunk::parse(b"not json").is_err());
}

#[test]
fn a_start_with_no_worktree_is_refused() {
    let w = World::new();
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    let wt = fake_wt(&w, &[]);
    let err = start_worktrees(&w.place(), "b1", &[], &wt).unwrap_err();
    assert!(
        matches!(err, LaunchError::NoWorktree { ref name } if name == "b1"),
        "{err}"
    );
}

#[test]
fn a_start_only_runs_in_a_worktree_worktrunk_lists() {
    let w = World::new();
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    let listed = w.worktree("listed");
    let other = w.worktree("other");
    let wt = fake_wt(&w, &[&listed]);
    let err = start_worktrees(&w.place(), "b1", std::slice::from_ref(&other), &wt).unwrap_err();
    assert!(
        matches!(err, LaunchError::WorktreeNotListed { ref path, .. } if *path == other),
        "{err}"
    );
    let ok = start_worktrees(&w.place(), "b1", std::slice::from_ref(&listed), &wt).unwrap();
    assert_eq!(ok, [camino::Utf8PathBuf::try_from(listed).unwrap()]);
}

#[test]
fn a_failing_worktrunk_refuses_the_start() {
    let w = World::new();
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    let program = w.base().join("fake-bin").join("wt-broken");
    script(&program, "echo broken >&2; exit 3");
    let lane = w.worktree("lane");
    let err = start_worktrees(&w.place(), "b1", &[lane], program.to_str().unwrap()).unwrap_err();
    assert!(
        matches!(err, LaunchError::WorktrunkFailed { code: Some(3), ref stderr, .. } if stderr == "broken"),
        "{err}"
    );
}

#[test]
fn the_source_is_found_from_a_folder_inside_the_repo() {
    let w = World::new();
    let inner = w.source.join("crates").join("x");
    std::fs::create_dir_all(&inner).unwrap();
    assert_eq!(defaults::find_source(&inner).unwrap(), w.source);
    let outside = w.worktree("plain");
    assert!(matches!(
        defaults::find_source(&outside),
        Err(LaunchError::NoSource { .. })
    ));
}

#[test]
fn a_role_with_no_settings_file_is_refused_by_name() {
    let w = World::new();
    let err = defaults::role_settings(&w.source, "builder").unwrap_err();
    let want: PathBuf = w.source.join(".hylla/launcher/roles/builder.settings.json");
    assert!(
        matches!(err, LaunchError::NoRoleSettings { ref role, ref path } if role == "builder" && *path == want),
        "{err}"
    );
    std::fs::create_dir_all(want.parent().unwrap()).unwrap();
    std::fs::write(&want, common::SETTINGS).unwrap();
    assert_eq!(defaults::role_settings(&w.source, "builder").unwrap(), want);
}

#[test]
fn the_shipped_role_files_turn_the_sandbox_on() {
    let roles = Path::new(env!("CARGO_MANIFEST_DIR")).join("roles");
    for role in ["builder", "planner", "researcher"] {
        let path = roles.join(format!("{role}.settings.json"));
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(value["sandbox"], common::sandbox_on(), "{}", path.display());
    }
    let mcp: serde_json::Value = serde_json::from_slice(
        &std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("mcp.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        mcp["mcpServers"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["hylla_board"]
    );
}

/// A plugin folder with a manifest and one hook file, outside the agents root.
fn plugin(w: &World, name: &str) -> PathBuf {
    let dir = w.base().join("plugins-src").join(name);
    std::fs::create_dir_all(dir.join(".claude-plugin")).unwrap();
    std::fs::create_dir_all(dir.join("hooks")).unwrap();
    std::fs::write(
        dir.join(".claude-plugin/plugin.json"),
        format!("{{\"name\":\"{name}\"}}"),
    )
    .unwrap();
    std::fs::write(dir.join("hooks/hooks.json"), "{}").unwrap();
    dir
}

#[test]
fn each_agent_gets_its_own_config_folder_holding_only_the_plugins_copied_in() {
    let w = World::new();
    let src = plugin(&w, "handoff-guard");
    let mut spec = w.spec("b1", "builder", &[]);
    spec.plugin_dirs = vec![src.clone()];
    new_agent(&w.place(), &clean_env(), spec, &w.exe).unwrap();
    let config = w.root.join("hylla/.claude-config/b1");
    let copied = config.join("plugins/handoff-guard");
    let mut files: Vec<String> = walk(&config);
    files.sort();
    assert_eq!(
        files,
        [
            "plugins/handoff-guard/.claude-plugin/plugin.json",
            "plugins/handoff-guard/hooks/hooks.json"
        ],
        "real files, nothing else"
    );
    assert!(
        !std::fs::symlink_metadata(&copied)
            .unwrap()
            .file_type()
            .is_symlink()
    );

    // An edit at the source reaches the agent on its next start; the start names the copy.
    std::fs::write(src.join("hooks/hooks.json"), "{\"new\":1}").unwrap();
    let wt = w.worktree("lane");
    let launch = prepare(
        &w.place(),
        &clean_env(),
        "b1",
        Mode::Start,
        std::slice::from_ref(&wt),
        "claude",
        &w.exe,
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(copied.join("hooks/hooks.json")).unwrap(),
        "{\"new\":1}"
    );
    assert!(
        launch
            .argv
            .contains(&format!("--plugin-dir={}", copied.display())),
        "{:?}",
        launch.argv
    );
    assert_eq!(
        launch.env,
        [("CLAUDE_CONFIG_DIR".to_owned(), config.display().to_string())]
    );

    // A hand edit of the copy is refused, never overwritten.
    std::fs::write(copied.join("hooks/hooks.json"), "{\"planted\":1}").unwrap();
    assert!(matches!(
        prepare(
            &w.place(),
            &clean_env(),
            "b1",
            Mode::Start,
            &[],
            "claude",
            &w.exe
        ),
        Err(LaunchError::GeneratedFileChanged { .. })
    ));
}

fn walk(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_owned()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p.strip_prefix(dir).unwrap().display().to_string());
            }
        }
    }
    out
}

#[test]
fn a_plugin_folder_without_a_manifest_or_a_plain_name_is_refused() {
    let w = World::new();
    let bare = w.base().join("plugins-src").join("bare");
    std::fs::create_dir_all(&bare).unwrap();
    let mut spec = w.spec("b1", "builder", &[]);
    spec.plugin_dirs = vec![bare];
    assert!(matches!(
        new_agent(&w.place(), &clean_env(), spec, &w.exe),
        Err(LaunchError::PluginDirNoManifest { .. })
    ));
    let odd = plugin(&w, "Odd_Name");
    let mut spec = w.spec("b1", "builder", &[]);
    spec.plugin_dirs = vec![odd];
    assert!(matches!(
        new_agent(&w.place(), &clean_env(), spec, &w.exe),
        Err(LaunchError::BadPluginDirName { .. })
    ));
    assert!(!w.home("b1").exists(), "a refusal makes no home");
}

#[test]
fn a_declared_argument_cannot_load_a_plugin_past_the_copy() {
    for arg in [
        "--plugin-dir=/tmp/p",
        "--plugin-dir",
        "--plugin-url=https://x",
    ] {
        let mut l = launch(&["claude", "--name=b1"]);
        assert!(
            matches!(
                override_start(&mut l, None, &[arg.to_owned()]),
                Err(LaunchError::ArgWidensAuthority { .. })
            ),
            "{arg}"
        );
    }
}

#[test]
fn the_plugins_default_lists_absolute_or_home_folders_only() {
    let w = World::new();
    assert!(
        defaults::plugins(&w.source, None).unwrap().is_empty(),
        "no file, no plugin"
    );
    let file = w.source.join(".hylla/launcher/plugins.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, r#"["~/p/a", "/abs/b"]"#).unwrap();
    let home = Path::new("/home/me");
    assert_eq!(
        defaults::plugins(&w.source, Some(home)).unwrap(),
        [PathBuf::from("/home/me/p/a"), PathBuf::from("/abs/b")]
    );
    for bad in [r#"["rel/c"]"#, r#"{"a":1}"#] {
        std::fs::write(&file, bad).unwrap();
        assert!(matches!(
            defaults::plugins(&w.source, Some(home)),
            Err(LaunchError::PluginsDefault { .. })
        ));
    }
    std::fs::write(&file, r#"["~/p/a"]"#).unwrap();
    assert!(defaults::plugins(&w.source, None).is_err());
}

#[test]
fn the_shipped_plugins_default_names_the_handoff_mod() {
    let list: Vec<String> = serde_json::from_slice(
        &std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("plugins.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(list, ["~/.claude/local-plugins/handoff-guard"]);
}

#[test]
fn the_profiles_default_maps_names_to_folders_and_reserves_own() {
    let w = World::new();
    assert!(defaults::profiles(&w.source, None).unwrap().is_empty());
    let file = w.source.join(".hylla/launcher/profiles.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, r#"{"hylla": "~/.claude-hylla", "abs": "/x/y"}"#).unwrap();
    let got = defaults::profiles(&w.source, Some(Path::new("/home/me"))).unwrap();
    assert_eq!(got["hylla"], Path::new("/home/me/.claude-hylla"));
    assert_eq!(got["abs"], Path::new("/x/y"));
    for bad in [
        r#"{"own": "/x"}"#,
        r#"{"Bad_Name": "/x"}"#,
        r#"{"a": "rel"}"#,
        "[]",
    ] {
        std::fs::write(&file, bad).unwrap();
        assert!(
            matches!(
                defaults::profiles(&w.source, Some(Path::new("/home/me"))),
                Err(LaunchError::ProfilesDefault { .. })
            ),
            "{bad}"
        );
    }
}

/// A World whose source declares one profile, `personal`, at a folder of its own.
fn with_profile(w: &World) -> PathBuf {
    let folder = w.base().join("personal-config");
    std::fs::create_dir_all(&folder).unwrap();
    let file = w.source.join(".hylla/launcher/profiles.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, serde_json::json!({"personal": folder}).to_string()).unwrap();
    folder
}

#[test]
fn a_profile_switches_the_config_folder_and_the_copied_plugins_step_aside() {
    let w = World::new();
    let personal = with_profile(&w);
    let src = plugin(&w, "handoff-guard");
    let mut spec = w.spec("b1", "builder", &[]);
    spec.plugin_dirs = vec![src];
    spec.profile = Some("personal".into());
    new_agent(&w.place(), &clean_env(), spec, &w.exe).unwrap();
    let wt = w.worktree("lane");
    let start = |add: &[PathBuf]| {
        prepare(
            &w.place(),
            &clean_env(),
            "b1",
            Mode::Start,
            add,
            "claude",
            &w.exe,
        )
    };
    let launch = start(std::slice::from_ref(&wt)).unwrap();
    assert_eq!(
        launch.env,
        [(
            "CLAUDE_CONFIG_DIR".to_owned(),
            personal.display().to_string()
        )]
    );
    assert!(
        !launch.argv.iter().any(|a| a.starts_with("--plugin-dir")),
        "the profile brings its own plugins: {:?}",
        launch.argv
    );

    // The profile's own settings are the user settings every check judges.
    let all = w.root.join("hylla/.records");
    std::fs::write(
        personal.join("settings.json"),
        serde_json::json!({"sandbox": {"filesystem": {"allowWrite": [all]}}}).to_string(),
    )
    .unwrap();
    assert!(matches!(
        start(&[]),
        Err(LaunchError::WriteScopeCoversRecords { .. })
    ));
    std::fs::remove_file(personal.join("settings.json")).unwrap();

    // Back to its own folder: the copy loads again and the profile's folder is out of it.
    hylla_agent_launch::set_profile(&w.place(), &clean_env(), "b1", Some("own")).unwrap();
    let launch = start(&[]).unwrap();
    let own = w.root.join("hylla/.claude-config/b1");
    assert_eq!(launch.env[0].1, own.display().to_string());
    assert!(launch.argv.contains(&format!(
        "--plugin-dir={}",
        own.join("plugins/handoff-guard").display()
    )));
}

#[test]
fn an_unknown_profile_or_a_missing_folder_is_refused_and_nothing_changes() {
    let w = World::new();
    let personal = with_profile(&w);
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    let record = || std::fs::read(w.records("b1").join("agent.json")).unwrap();
    let before = record();
    assert!(matches!(
        hylla_agent_launch::set_profile(&w.place(), &clean_env(), "b1", Some("ghost")),
        Err(LaunchError::UnknownProfile { ref known, .. }) if known == &["personal".to_owned()]
    ));
    std::fs::remove_dir(&personal).unwrap();
    assert!(matches!(
        hylla_agent_launch::set_profile(&w.place(), &clean_env(), "b1", Some("personal")),
        Err(LaunchError::ProfileFolderMissing { .. })
    ));
    assert_eq!(record(), before, "a refusal writes nothing");

    let mut spec = w.spec("b2", "builder", &[]);
    spec.profile = Some("ghost".into());
    assert!(matches!(
        new_agent(&w.place(), &clean_env(), spec, &w.exe),
        Err(LaunchError::UnknownProfile { .. })
    ));
    assert!(!w.home("b2").exists(), "a refusal makes no home");
}

#[test]
fn the_shipped_profiles_name_his_two_config_folders() {
    let map: std::collections::BTreeMap<String, String> = serde_json::from_slice(
        &std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("profiles.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(map["default"], "~/.claude");
    assert_eq!(map["hylla"], "~/.claude-hylla");
}
