//! `lane prepare` gives a worktree worktrunk did not make the build settings of a new lane, by
//! the repository's own pre-start hook run through real worktrunk, and refuses everything else.

use std::fs;

use camino::Utf8PathBuf;

use crate::common;

use common::{Fixture, REFUSED, code, stderr, stdout};

/// Stands in for the real hook: it names a build folder in the test's build volume, as
/// `hylla-build claim` names one on the real volume. The copy key must not run.
const HOOKS: &str = r#"[pre-start]
hylla-build = '''dir="$LANE_BUILD_VOLUME/hylla-build-$(basename {{ worktree_path }})" && mkdir -p "$dir" {{ worktree_path }}/.hylla && printf '[build]\ntarget-dir = "%s"\njobs = 6\n' "$dir" > {{ worktree_path }}/.hylla/cargo-build.toml'''
copy = "touch {{ worktree_path }}/copy-ran"
"#;

const HOOK_CALL: &str = "hook pre-start project:hylla-build --yes";

/// A repository whose main checkout holds the hooks, and a detached worktree beside the lanes,
/// made by plain git as the stable checkout was.
fn setup() -> (Fixture, Utf8PathBuf) {
    let fx = Fixture::new();
    fx.advance_origin(".config/wt.toml", HOOKS);
    fx.git(&fx.root, &["fetch", "-q", "origin"]);
    fx.git(&fx.main, &["merge", "-q", "--ff-only", "origin/main"]);
    let stable = fx.lanes_dir("wt-stable");
    fx.git(
        &fx.main,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            stable.as_str(),
            "origin/main",
        ],
    );
    fx.approvals("approved");
    (fx, stable)
}

fn target_dir(file: &Utf8PathBuf) -> Option<String> {
    let text = fs::read_to_string(file).ok()?;
    text.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == "target-dir").then(|| v.trim().trim_matches('"').to_owned())
    })
}

fn hook_calls(fx: &Fixture) -> usize {
    fx.wt_calls()
        .iter()
        .filter(|c| c.ends_with(HOOK_CALL))
        .count()
}

#[test]
fn a_detached_worktree_gets_the_lane_settings_once() {
    let (fx, stable) = setup();
    let out = fx.lane(&fx.main, &["prepare", "--as", "orch2", stable.as_str()]);
    assert_eq!(code(&out), 0, "{}{}", stdout(&out), stderr(&out));
    let folder = fx.builds.join("hylla-build-wt-stable");
    assert_eq!(
        target_dir(&stable.join(".hylla/cargo-build.toml")).as_deref(),
        Some(folder.as_str())
    );
    assert_eq!(
        target_dir(&stable.join(".hylla/cargo-tauri.toml")),
        Some(format!("{folder}-tauri"))
    );
    assert!(
        !stable.join("copy-ran").exists(),
        "only the build hook runs"
    );
    assert!(
        fx.wt_calls().contains(&format!("-C {stable} {HOOK_CALL}")),
        "{:?}",
        fx.wt_calls()
    );

    let again = fx.lane(&fx.main, &["prepare", "--as", "orch2", stable.as_str()]);
    assert_eq!(code(&again), 0, "{}", stderr(&again));
    assert!(
        stdout(&again).contains("already names"),
        "{}",
        stdout(&again)
    );
    assert_eq!(hook_calls(&fx), 1, "a prepared worktree runs no hook again");
}

#[test]
fn a_stale_tauri_file_is_replaced_and_named() {
    let (fx, stable) = setup();
    fx.write(
        &stable,
        ".hylla/cargo-tauri.toml",
        "[build]\ntarget-dir = \"/Volumes/HyllaBuild/hylla-gate-tauri\"\n",
    );
    let out = fx.lane(&fx.main, &["prepare", "--as", "orch", stable.as_str()]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(
        stdout(&out).contains("in place of /Volumes/HyllaBuild/hylla-gate-tauri"),
        "{}",
        stdout(&out)
    );
    assert_eq!(
        target_dir(&stable.join(".hylla/cargo-tauri.toml")),
        Some(format!("{}-tauri", fx.builds.join("hylla-build-wt-stable")))
    );
}

#[test]
fn every_refusal_writes_nothing_and_runs_no_hook() {
    let (fx, stable) = setup();
    let loose = fx.base.join("loose");
    fs::create_dir_all(&loose).expect("loose");
    let cases: [(&str, &str, &Utf8PathBuf, &str); 4] = [
        (
            "a builder",
            "astra5c",
            &stable,
            "Only a session whose declared agent type is orch may run lane",
        ),
        (
            "the main checkout",
            "orch",
            &fx.main,
            "never writes the main",
        ),
        (
            "a folder git does not list",
            "orch",
            &loose,
            "not a worktree git lists",
        ),
        (
            "a relative path",
            "orch",
            &Utf8PathBuf::from("lanes/wt-stable"),
            "not a worktree",
        ),
    ];
    for (name, who, path, says) in cases {
        let out = fx.lane(&fx.main, &["prepare", "--as", who, path.as_str()]);
        assert_eq!(code(&out), REFUSED, "{name}: {}", stderr(&out));
        assert!(stderr(&out).contains(says), "{name}: {}", stderr(&out));
    }
    assert!(!stable.join(".hylla/cargo-build.toml").exists());
    assert!(!fx.main.join(".hylla/cargo-build.toml").exists());
    assert!(!loose.join(".hylla").exists());
    assert_eq!(hook_calls(&fx), 0);
}

#[test]
fn unapproved_hooks_refuse() {
    let (fx, stable) = setup();
    fx.approvals("approval_required");
    let out = fx.lane(&fx.main, &["prepare", "--as", "orch", stable.as_str()]);
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    assert!(stderr(&out).contains("approve"), "{}", stderr(&out));
    assert!(!stable.join(".hylla/cargo-build.toml").exists());
    assert_eq!(hook_calls(&fx), 0);
}

#[test]
fn hooks_that_differ_from_main_refuse() {
    let (fx, stable) = setup();
    fx.write(
        &stable,
        ".config/wt.toml",
        "[pre-start]\nhylla-build = \"true\"\n",
    );
    let out = fx.lane(&fx.main, &["prepare", "--as", "orch", stable.as_str()]);
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    assert!(
        stderr(&out).contains("differs from the main"),
        "{}",
        stderr(&out)
    );
    assert!(!stable.join(".hylla/cargo-build.toml").exists());
    assert_eq!(hook_calls(&fx), 0);
}
