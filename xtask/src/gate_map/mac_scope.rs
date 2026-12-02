//! Which tests the hosted gate's macOS job (`mac-crates` in `.github/workflows/hosted-gate.yml`)
//! leaves out for a change. The session hand-over's tests lose a client connection at random on
//! GitHub's Mac runner, so that job runs them only for a change that touches the hand-over, or when
//! the plan runs every job. The nightly's `mac-crates` job runs them every night, and the Linux
//! test partitions keep the ones that build there.

use std::path::Path;

use super::{MacRule, Plan};

/// The hand-over's own files: its module, the client side of the hand-over call and its wire
/// types (`client.rs` and `proto.rs`, which the hand-over's tests drive), and its integration tests
/// both as their own test program ([`OLD_HANDOVER_PROGRAM`]) and as a module of the crate's one
/// test program (`tests/it/handover.rs`). A path that ends in `/` stands for everything under it.
/// The test files share no support file of their own with the crate's other tests.
pub const HANDOVER_PATHS: &[&str] = &[
    "crates/hylla-sessions/src/handover.rs",
    "crates/hylla-sessions/src/handover/",
    "crates/hylla-sessions/src/client.rs",
    "crates/hylla-sessions/src/proto.rs",
    "crates/hylla-sessions/tests/handover.rs",
    "crates/hylla-sessions/tests/it/handover.rs",
    "crates/hylla-sessions/tests/it/handover/",
];

/// The hand-over's tests as their own test program, whose tests nextest names with no module.
pub const OLD_HANDOVER_PROGRAM: &str = "crates/hylla-sessions/tests/handover.rs";

/// Whether `root`'s tree holds [`OLD_HANDOVER_PROGRAM`].
pub fn has_old_handover_program(root: &Path) -> bool {
    root.join(OLD_HANDOVER_PROGRAM).is_file()
}

/// The nextest filterset that leaves the hand-over's tests out of a run. `test(/^handover::/)`
/// matches the unit tests of `src/handover.rs` (`handover::tests::…` in the library) and the
/// module `handover` of the test program `it`. `binary(=handover)` matches the tests of
/// [`OLD_HANDOVER_PROGRAM`], and is there only when `old_program` says that file exists: nextest
/// refuses a `binary()` name that matches no test program, and stops the whole run.
pub fn leave_out_handover(old_program: bool) -> String {
    const CRATE: &str = "package(=hylla-sessions)";
    const TESTS: &str = "test(/^handover::/)";
    if old_program {
        format!("not ({CRATE} & ({TESTS} | binary(=handover)))")
    } else {
        format!("not ({CRATE} & {TESTS})")
    }
}

/// Whether `path` is one of [`HANDOVER_PATHS`].
pub fn touches_handover(path: &str) -> bool {
    HANDOVER_PATHS.iter().any(|h| match h.strip_suffix('/') {
        Some(dir) => path
            .strip_prefix(dir)
            .is_some_and(|rest| rest.starts_with('/')),
        None => path == *h,
    })
}

/// Whether the macOS job runs the hand-over's tests: when the plan runs every job (an event that
/// runs every job, a path the map cannot place, a forced plan), or a changed path is the
/// hand-over's.
pub fn runs_handover(p: &Plan, rule: &MacRule) -> bool {
    matches!(rule, MacRule::Every)
        || p.everything.is_some()
        || p.routes.iter().any(|(path, _)| touches_handover(path))
}

/// The `--github-output` lines of the macOS job's scope in checkout `root`: see [`scope_lines`].
pub fn github_output(root: &Path, p: &Plan, rule: &MacRule) -> [String; 2] {
    scope_lines(p, rule, has_old_handover_program(root))
}

/// `mac_handover=true|false`, and the filterset the job adds to its run when it is false, for a
/// tree that holds [`OLD_HANDOVER_PROGRAM`] when `old_program` says so.
fn scope_lines(p: &Plan, rule: &MacRule, old_program: bool) -> [String; 2] {
    [
        format!("mac_handover={}", runs_handover(p, rule)),
        format!("mac_handover_filter={}", leave_out_handover(old_program)),
    ]
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::super::{HOSTED_GATE_WORKFLOW, Packages, every_job_plan, plan};
    use super::*;

    fn root() -> PathBuf {
        crate::workspace_root().expect("the test binary runs inside the workspace")
    }

    fn changed(paths: &[&str]) -> MacRule {
        MacRule::Changed {
            reached: "hylla-sessions".to_owned(),
            why: paths.first().map(|p| (*p).to_owned()),
        }
    }

    /// The hand-over's tests run for a change to the hand-over's own files, in either test layout,
    /// and for a plan that runs every job; never for another file of the crate or another crate.
    #[test]
    fn the_mac_job_runs_the_handover_tests_only_for_a_handover_change() {
        let pkgs = Packages::load(&root()).expect("cargo metadata over the three graphs");
        let cases: &[(&str, &[&str], bool)] = &[
            (
                "the hand-over's module",
                &["crates/hylla-sessions/src/handover.rs"],
                true,
            ),
            (
                "a file under a hand-over folder",
                &["crates/hylla-sessions/src/handover/carry.rs"],
                true,
            ),
            (
                "the tests as their own program",
                &["crates/hylla-sessions/tests/handover.rs"],
                true,
            ),
            (
                "the tests inside the one test program",
                &["crates/hylla-sessions/tests/it/handover.rs"],
                true,
            ),
            (
                "the client side of the hand-over call",
                &["crates/hylla-sessions/src/client.rs"],
                true,
            ),
            (
                "the wire types of the hand-over call",
                &["crates/hylla-sessions/src/proto.rs"],
                true,
            ),
            (
                "a hand-over file among others",
                &[
                    "crates/hylla-sessions/src/daemon.rs",
                    "crates/hylla-sessions/src/handover.rs",
                ],
                true,
            ),
            (
                "another hylla-sessions file",
                &["crates/hylla-sessions/src/lib.rs"],
                false,
            ),
            (
                "the daemon",
                &["crates/hylla-sessions/src/daemon.rs"],
                false,
            ),
            (
                "the daemon's serve loop",
                &["crates/hylla-sessions/src/serve.rs"],
                false,
            ),
            (
                "another hylla-sessions test",
                &["crates/hylla-sessions/tests/daemon.rs"],
                false,
            ),
            (
                "a name that only starts like it",
                &["crates/hylla-sessions/src/handover_old.rs"],
                false,
            ),
            (
                "a hylla-work change",
                &["crates/hylla-work/src/lib.rs"],
                false,
            ),
        ];
        for (case, paths, want) in cases {
            let owned: Vec<String> = paths.iter().map(|p| (*p).to_owned()).collect();
            let p = plan(&pkgs, &owned);
            assert_eq!(runs_handover(&p, &changed(paths)), *want, "{case}");
            assert_eq!(
                github_output(&root(), &p, &changed(paths))[0],
                format!("mac_handover={want}"),
                "{case}"
            );
        }
        for event in ["workflow_dispatch", "schedule", "push"] {
            let every = every_job_plan(&pkgs, event);
            assert!(runs_handover(&every, &MacRule::Every), "{event}");
            assert!(
                runs_handover(&every, &changed(&[])),
                "{event}: the plan runs every job"
            );
        }
        let unknown = plan(&pkgs, &["some/new/file".to_owned()]);
        assert!(
            runs_handover(&unknown, &changed(&[])),
            "a path the map cannot place"
        );
    }

    /// The filterset names the hand-over's own test program only for a tree that holds it, so
    /// nextest never meets a `binary()` name that matches no program; the unit tests and the
    /// module of the one test program are left out in either layout.
    #[test]
    fn the_filter_names_the_old_test_program_only_when_the_tree_holds_it() {
        let pkgs = Packages::load(&root()).expect("cargo metadata over the three graphs");
        let p = plan(&pkgs, &["crates/hylla-sessions/src/lib.rs".to_owned()]);
        let cases: &[(&str, bool, &str)] = &[
            (
                "tests/handover.rs is its own program",
                true,
                "not (package(=hylla-sessions) & (test(/^handover::/) | binary(=handover)))",
            ),
            (
                "the tests are a module of tests/it",
                false,
                "not (package(=hylla-sessions) & test(/^handover::/))",
            ),
        ];
        for (case, old_program, want) in cases {
            assert_eq!(leave_out_handover(*old_program), *want, "{case}");
            assert_eq!(
                scope_lines(&p, &changed(&[]), *old_program),
                [
                    "mac_handover=false".to_owned(),
                    format!("mac_handover_filter={want}")
                ],
                "{case}"
            );
        }
    }

    /// The real checkout's answer agrees with cargo: `hylla-sessions` has a test program named
    /// `handover` exactly when [`has_old_handover_program`] says so, and the printed filterset
    /// names that program exactly then.
    #[test]
    fn the_real_checkout_names_the_old_test_program_as_cargo_sees_it() {
        let root = root();
        let o = std::process::Command::new("cargo")
            .args([
                "metadata",
                "--no-deps",
                "--format-version",
                "1",
                "--manifest-path",
                "crates/hylla-sessions/Cargo.toml",
            ])
            .current_dir(&root)
            .output()
            .expect("cargo metadata runs");
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let doc: serde_json::Value = serde_json::from_slice(&o.stdout).expect("its JSON");
        let sessions = doc["packages"]
            .as_array()
            .expect("a package list")
            .iter()
            .find(|p| p["name"] == "hylla-sessions")
            .expect("hylla-sessions is a package");
        let cargo_has_it = sessions["targets"]
            .as_array()
            .expect("a target list")
            .iter()
            .any(|t| {
                t["name"] == "handover"
                    && t["kind"]
                        .as_array()
                        .is_some_and(|k| k.iter().any(|k| k == "test"))
            });
        assert_eq!(has_old_handover_program(&root), cargo_has_it);
        let pkgs = Packages::load(&root).expect("cargo metadata over the three graphs");
        let p = plan(&pkgs, &["crates/hylla-sessions/src/lib.rs".to_owned()]);
        let [_, filter] = github_output(&root, &p, &changed(&[]));
        assert_eq!(
            filter.contains("binary(=handover)"),
            cargo_has_it,
            "{filter}"
        );
    }

    /// The text of the job `name` of a workflow: the lines under its header, up to the next line at
    /// the jobs' own indent.
    fn job<'a>(yml: &'a str, name: &str) -> &'a str {
        let head = format!("\n    {name}:\n");
        let start = yml.find(&head).unwrap_or_else(|| panic!("no job {name}")) + head.len();
        let body = &yml[start..];
        let end = body
            .match_indices('\n')
            .map(|(i, _)| i + 1)
            .find(|&i| body[i..].starts_with("    ") && !body[i + 4..].starts_with(' '))
            .unwrap_or(body.len());
        &body[..end]
    }

    /// The lines of the `run: |` script of the step `name` in a job's text, each trimmed.
    fn step_script(job: &str, name: &str) -> Vec<String> {
        let head = format!("- name: {name}\n");
        let start = job.find(&head).unwrap_or_else(|| panic!("no step {name}")) + head.len();
        let step = &job[start..];
        let step = &step[..step.find("- name: ").unwrap_or(step.len())];
        let (_, script) = step
            .split_once("run: |\n")
            .unwrap_or_else(|| panic!("step {name} has no run block"));
        script
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// The macOS job takes `mac_handover` and the filterset from the plan, so the filterset has
    /// one home, [`leave_out_handover`]. Its Tests step passes nextest one `-E "$filter"`; the
    /// plan's filterset joins it, and the summary says the tests are left out, only inside the
    /// branch where `mac_handover` is `false`; an empty or missing value runs every test. The
    /// nightly's job reads neither and runs them all.
    #[test]
    fn the_mac_job_takes_the_handover_scope_from_the_plan() {
        let gate = std::fs::read_to_string(root().join(HOSTED_GATE_WORKFLOW))
            .expect("the hosted gate's workflow");
        let changes = job(&gate, "changes");
        for key in ["mac_handover", "mac_handover_filter"] {
            assert!(
                changes.contains(&format!("{key}: ${{{{ steps.plan.outputs.{key} }}}}")),
                "the changes job passes {key} on"
            );
        }
        let mac = job(&gate, "mac-crates");
        for (var, key) in [
            ("HANDOVER", "mac_handover"),
            ("HANDOVER_FILTER", "mac_handover_filter"),
        ] {
            assert!(
                mac.contains(&format!("{var}: ${{{{ needs.changes.outputs.{key} }}}}")),
                "the mac-crates job reads {key} into {var}"
            );
        }
        let script = step_script(mac, "Tests");
        let has = |needle: &str| script.iter().filter(|l| l.contains(needle)).count();
        assert_eq!(has("-E "), 1, "one filterset reaches nextest: {script:#?}");
        assert_eq!(
            has("-E \"$filter\""),
            1,
            "nextest gets $filter: {script:#?}"
        );
        let at = |line: &str| {
            let found: Vec<usize> = (0..script.len()).filter(|&i| script[i] == line).collect();
            assert_eq!(found.len(), 1, "{line} once in {script:#?}");
            found[0]
        };
        let open = at("if [ \"$HANDOVER\" = false ]; then");
        let close = open
            + script[open..]
                .iter()
                .position(|l| l == "fi")
                .expect("the branch ends");
        let inside = |i: usize| open < i && i < close;
        let joins = at("filter=\"$filter & $HANDOVER_FILTER\"");
        assert!(
            inside(joins),
            "the filterset joins only when mac_handover is false"
        );
        assert_eq!(
            has("HANDOVER_FILTER"),
            1,
            "the plan's filterset is read only there"
        );
        let summary: Vec<usize> = (0..script.len())
            .filter(|&i| script[i].contains("GITHUB_STEP_SUMMARY"))
            .collect();
        assert!(
            summary.len() == 1
                && inside(summary[0])
                && script[summary[0]]
                    .contains("hand-over tests left out: this change does not touch the hand-over"),
            "the summary says the tests are left out, inside the branch: {script:#?}"
        );
        let base = at("filter='not group(=timing)'");
        assert!(base < open, "the filterset starts before the branch");
        let filter_sets: Vec<usize> = (0..script.len())
            .filter(|&i| script[i].starts_with("filter="))
            .collect();
        assert_eq!(
            filter_sets,
            [base, joins],
            "no other line sets the filterset, so an empty or missing mac_handover, which is not \
             `false`, runs every test"
        );
        let nextest = script
            .iter()
            .position(|l| l.starts_with("cargo nextest run"))
            .expect("the step runs nextest");
        assert!(close < nextest, "nextest runs after the branch");
        for term in ["test(/^handover::/)", "binary(=handover)"] {
            assert!(
                !gate.contains(term),
                "{term} is written only in mac_scope.rs"
            );
        }
        let nightly = std::fs::read_to_string(root().join(".github/workflows/nightly.yml"))
            .expect("the nightly workflow");
        assert!(
            !job(&nightly, "mac-crates").contains("mac_handover"),
            "the nightly runs the hand-over's tests every night"
        );
    }
}
