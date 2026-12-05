//! Whether origin/main moved, since the head that lands, where that head's own change reaches. A
//! green `gate` judges the head alone, so a change main gained since then that meets the head's
//! never ran with it, and both green alone can make main red. `lane land --hosted` refuses to
//! merge on such a meeting, and `lane land --tooling` on a main that moved under xtask or a tool
//! the change changes too; the other routes never ask.

use std::collections::BTreeSet;

use camino::Utf8Path;

use super::proof_command;
use crate::git::{Git, failure};
use crate::machine::CARGO;
use crate::{Error, Result};

/// The folders whose change on main refuses a hosted landing, whatever the head's change reaches:
/// the gate's own code, its change map (`xtask/src/gate_map.rs`) among it, and hosted CI.
const GATE_FOLDERS: [&str; 2] = ["xtask/", ".github/"];

/// xtask: the lint and the change map that judged a tooling change.
const XTASK: &str = "xtask/";

/// The manifest and lock of the workspace the two tool crates share, and the tool folders each
/// one builds: a change to either reaches both tools.
const TOOLS_WORKSPACE_FILES: [&str; 2] = [".hylla/Cargo.toml", ".hylla/Cargo.lock"];
const TOOLS_WORKSPACE_MEMBERS: [&str; 2] = [".hylla/build-clean/", ".hylla/lane/"];

/// What origin/main and the head each changed since they parted.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Sides {
    /// How many commits origin/main holds that the head lacks.
    pub commits: usize,
    /// The paths those commits changed, from the merge-base to origin/main.
    pub main: Vec<String>,
    /// The paths the head changed, from the merge-base to the head.
    pub branch: Vec<String>,
}

/// The two sides, or `None` when `base` holds no commit `head` lacks. A rename counts as both
/// of its paths.
pub(super) fn sides(git: &Git, head: &str, base: &str) -> Result<Option<Sides>> {
    let range = format!("{head}..{base}");
    let count = git.run(&["rev-list", "--count", &range])?;
    let commits: usize = count.trim().parse().map_err(|_| Error::Parse {
        what: format!("git rev-list --count {range}"),
        detail: format!("{:?} is no count", count.trim()),
    })?;
    if commits == 0 {
        return Ok(None);
    }
    let merge_base = git.run(&["merge-base", head, base])?;
    let merge_base = merge_base.trim();
    let changed =
        |to: &str| git.run_z(&["diff", "--name-only", "--no-renames", "-z", merge_base, to]);
    Ok(Some(Sides {
        commits,
        main: changed(base)?,
        branch: changed(head)?,
    }))
}

/// Where main's side meets the head's on the hosted gate: a gate folder main changed, or what
/// the main checkout's `cargo xtask gate-overlap` names; `None` when they do not meet. Any
/// answer but its one line fails, so nothing merges on a map that could not say.
pub(super) fn hosted(main: &Utf8Path, sides: &Sides) -> Result<Option<String>> {
    let gate: BTreeSet<&str> = sides
        .main
        .iter()
        .filter_map(|p| GATE_FOLDERS.iter().copied().find(|f| p.starts_with(f)))
        .collect();
    if let Some(moved) = list(gate) {
        return Ok(Some(moved));
    }
    if sides.main.is_empty() || sides.branch.is_empty() {
        return Ok(None);
    }
    let shown = [
        "run",
        "--locked",
        "--quiet",
        "--package",
        "xtask",
        "--",
        "gate-overlap",
    ];
    let mut args = shown.to_vec();
    for (flag, paths) in [("--main", &sides.main), ("--branch", &sides.branch)] {
        for p in paths {
            args.push(flag);
            args.push(p);
        }
    }
    let out = proof_command(main, &args)
        .output()
        .map_err(|source| Error::Spawn {
            program: CARGO.into(),
            source,
        })?;
    if !out.status.success() {
        return Err(failure(CARGO, main, &shown, &out));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    read_overlap(&stdout).ok_or_else(|| {
        Error::Failed(format!(
            "xtask gate-overlap gave no one answer of none or overlap: {}",
            stdout.trim()
        ))
    })
}

/// gate-overlap's one line: `Some(None)` for none, `Some(Some(what))` for an overlap, `None`
/// for anything else.
fn read_overlap(stdout: &str) -> Option<Option<String>> {
    let lines: Vec<&str> = stdout.lines().filter(|l| !l.trim().is_empty()).collect();
    let [line] = lines.as_slice() else {
        return None;
    };
    let rest = line.trim().strip_prefix("gate-overlap: ")?;
    if rest == "none" {
        return Some(None);
    }
    let what = rest.strip_prefix("overlap ")?.trim();
    (!what.is_empty()).then(|| Some(what.to_owned()))
}

/// Where main's side meets the head's on the tooling route: xtask, or a tool folder both changed.
pub(super) fn tooling(sides: &Sides) -> Option<String> {
    let mine: BTreeSet<&str> = sides.branch.iter().flat_map(|p| tools_of(p)).collect();
    let moved: BTreeSet<&str> = sides
        .main
        .iter()
        .flat_map(|p| tools_of(p))
        .filter(|t| *t == XTASK || mine.contains(t))
        .collect();
    list(moved)
}

/// The tool folders a path reaches: both tools for the tools workspace's manifest or lock, else
/// the one folder [`tool_of`] names.
fn tools_of(path: &str) -> Vec<&str> {
    if TOOLS_WORKSPACE_FILES.contains(&path) {
        return TOOLS_WORKSPACE_MEMBERS.to_vec();
    }
    tool_of(path).into_iter().collect()
}

/// The tool folder a path is under: `xtask/`, `scripts/`, or two folders deep under a folder
/// whose name starts with a dot (`.hylla/lane/`, `.claude/hooks/`); none for any other path.
fn tool_of(path: &str) -> Option<&str> {
    if let Some(top) = [XTASK, "scripts/"]
        .into_iter()
        .find(|t| path.starts_with(t))
    {
        return Some(top);
    }
    if !path.starts_with('.') {
        return None;
    }
    let mut ends = path.match_indices('/').map(|(at, _)| at);
    ends.next()?;
    let second = ends.next()?;
    Some(&path[..=second])
}

/// The names joined for one refusal sentence; `None` for none.
fn list(names: BTreeSet<&str>) -> Option<String> {
    (!names.is_empty()).then(|| names.into_iter().collect::<Vec<_>>().join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sides(main: &[&str], branch: &[&str]) -> Sides {
        let own = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect();
        Sides {
            commits: 1,
            main: own(main),
            branch: own(branch),
        }
    }

    /// A case: its name, the paths main changed, the paths the branch changed, and the answer.
    type Case<'a> = (&'a str, &'a [&'a str], &'a [&'a str], Option<&'a str>);

    #[test]
    fn a_tooling_landing_meets_main_under_xtask_or_a_tool_both_changed() {
        let lane = ".hylla/lane/src/cmd/land.rs";
        let cases: &[Case<'_>] = &[
            (
                "main changed xtask",
                &["xtask/src/guard.rs"],
                &[lane],
                Some("xtask/"),
            ),
            (
                "main changed the same tool",
                &[".hylla/lane/README.md"],
                &[lane],
                Some(".hylla/lane/"),
            ),
            (
                "main changed another tool",
                &[".hylla/build-clean/src/lib.rs", ".claude/hooks/guard.sh"],
                &[lane],
                None,
            ),
            (
                "main changed scripts the change changes too",
                &["scripts/update-from-github.sh"],
                &["scripts/other.sh"],
                Some("scripts/"),
            ),
            (
                "main changed a crate and docs",
                &["crates/hylla-mcp/src/lib.rs", "docs/notes.md"],
                &[lane, "docs/notes.md"],
                None,
            ),
            (
                "main changed a file at the root of a dot-folder",
                &[".hylla/constitutions.json"],
                &[".hylla/constitutions.json", lane],
                None,
            ),
            (
                "main changed the tools lock, the change one tool",
                &[".hylla/Cargo.lock"],
                &[lane],
                Some(".hylla/lane/"),
            ),
            (
                "main changed a tool, the change the tools manifest",
                &[".hylla/build-clean/src/lib.rs"],
                &[".hylla/Cargo.toml", ".hylla/Cargo.lock"],
                Some(".hylla/build-clean/"),
            ),
            (
                "both changed the tools lock",
                &[".hylla/Cargo.lock"],
                &[".hylla/Cargo.lock"],
                Some(".hylla/build-clean/, .hylla/lane/"),
            ),
            (
                "main changed the tools lock, the change only xtask",
                &[".hylla/Cargo.lock"],
                &["xtask/src/a.rs"],
                None,
            ),
            (
                "both, named once each",
                &["xtask/a.rs", "xtask/b.rs", ".hylla/lane/x.rs"],
                &[lane],
                Some(".hylla/lane/, xtask/"),
            ),
        ];
        for (case, main, branch, want) in cases {
            assert_eq!(tooling(&sides(main, branch)).as_deref(), *want, "{case}");
        }
    }

    #[test]
    fn only_one_none_or_overlap_line_is_an_answer() {
        let cases: &[(&str, Option<Option<&str>>)] = &[
            ("gate-overlap: none\n", Some(None)),
            (
                "gate-overlap: overlap hylla-mcp, hylla-storage-sqlite\n",
                Some(Some("hylla-mcp, hylla-storage-sqlite")),
            ),
            ("\ngate-overlap: none\n\n", Some(None)),
            ("", None),
            ("gate-overlap: overlap \n", None),
            ("gate-overlap: none\ngate-overlap: none\n", None),
            ("gate-overlap: maybe\n", None),
            ("none\n", None),
        ];
        for (stdout, want) in cases {
            let got = read_overlap(stdout);
            assert_eq!(got.as_ref().map(|o| o.as_deref()), *want, "{stdout:?}");
        }
    }
}
