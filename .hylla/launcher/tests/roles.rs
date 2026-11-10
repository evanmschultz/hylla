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
