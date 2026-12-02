//! Which tests the hosted gate's macOS job (`mac-crates` in `.github/workflows/hosted-gate.yml`)
//! leaves out for a change. The session hand-over's tests lose a client connection at random on
//! GitHub's Mac runner, so that job runs them only for a change that touches the hand-over, or when
//! the plan runs every job. The nightly's `mac-crates` job runs them every night, and the Linux
//! test partitions keep the ones that build there.

use super::{MacRule, Plan};

/// The hand-over's own files: its module, and its integration tests both as their own test
/// program (`tests/handover.rs`) and as a module of the crate's one test program
/// (`tests/it/handover.rs`). A path that ends in `/` stands for everything under it. The test
/// files share no support file of their own with the crate's other tests.
pub const HANDOVER_PATHS: &[&str] = &[
    "crates/hylla-sessions/src/handover.rs",
    "crates/hylla-sessions/src/handover/",
    "crates/hylla-sessions/tests/handover.rs",
    "crates/hylla-sessions/tests/it/handover.rs",
    "crates/hylla-sessions/tests/it/handover/",
];

/// The nextest filterset that leaves the hand-over's tests out of a run. `test(/^handover::/)`
/// matches the unit tests of `src/handover.rs` (`handover::tests::…` in the library) and the
/// module `handover` of the test program `it`; `binary(=handover)` matches the tests in their own
/// program `tests/handover.rs`, whose names carry no module.
pub const LEAVE_OUT_HANDOVER: &str =
    "not (package(=hylla-sessions) & (test(/^handover::/) | binary(=handover)))";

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

/// The `--github-output` lines of the macOS job's scope: `mac_handover=true|false`, and the
/// filterset the job adds to its run when it is false.
pub fn github_output(p: &Plan, rule: &MacRule) -> [String; 2] {
    [
        format!("mac_handover={}", runs_handover(p, rule)),
        format!("mac_handover_filter={LEAVE_OUT_HANDOVER}"),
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
                github_output(&p, &changed(paths))[0],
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

    /// The macOS job takes `mac_handover` and the filterset from the plan, so the filterset has
    /// one home, [`LEAVE_OUT_HANDOVER`], and says in its summary when it leaves the tests out. The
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
        for key in ["mac_handover", "mac_handover_filter"] {
            assert!(
                mac.contains(&format!("${{{{ needs.changes.outputs.{key} }}}}")),
                "the mac-crates job reads {key}"
            );
        }
        assert!(
            mac.contains("hand-over tests left out: this change does not touch the hand-over")
                && mac.contains("GITHUB_STEP_SUMMARY"),
            "the mac-crates job says in its summary when it leaves the tests out"
        );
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
