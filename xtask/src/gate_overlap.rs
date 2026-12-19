//! `cargo xtask gate-overlap --main <path>... --branch <path>...`: whether what main gained since
//! a pull request's head and the pull request's own change meet where the hosted gate judges
//! them. `lane land --hosted` asks it right before a merge: a green `gate` on a head that lacks
//! such a change of main never ran the two together.
//!
//! Each side is planned as the hosted gate plans a pull request ([`gate_map::plan_with`] with
//! [`Target::Hosted`]). The two meet when:
//! - main's side runs every tier: a change under `xtask/` (the gate and its map) or `.github/`,
//!   a path no rule names, or a root manifest or lock, which this check does not compare;
//! - a package one side changes is one the other side reaches: the same crate, or a crate that
//!   depends on the other's, in either direction;
//! - both sides run the app's vitest project;
//! - one side changes an e2e input itself (a spec, or a path every spec shares) and the other
//!   side's e2e run runs.
//!
//! Two crates that only share a dependent do not meet: nearly every crate reaches `hylla-cli` and
//! the desktop app, so counting a shared dependent would hold almost every landing. For the same
//! reason two sides whose e2e run runs only because each reaches `hylla-fe-api` do not meet. The phone's
//! vitest project is not compared, since every change that is not prose runs it.
//!
//! It prints one line and exits 0: `gate-overlap: none`, or `gate-overlap: overlap <what>` naming
//! the crates or parts where the two meet. An error prints no such line.

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Result, bail};

use crate::gate_map::{self, E2eSpecs, Packages, Plan, RootDelta, Target, Vitest};

const USAGE: &str = "usage: cargo xtask gate-overlap --main <path>... --branch <path>...";

/// Runs `cargo xtask gate-overlap` in the workspace at `root`.
pub fn run(root: &Path, args: &[String]) -> Result<()> {
    let (main, branch) = parse_args(args)?;
    let pkgs = Packages::load(root)?;
    println!("{}", line(overlap(&pkgs, &main, &branch).as_deref()));
    Ok(())
}

/// The paths main changed and the paths the branch changed, each side named at least once.
fn parse_args(args: &[String]) -> Result<(Vec<String>, Vec<String>)> {
    let (mut main, mut branch) = (Vec::new(), Vec::new());
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let side = match flag.as_str() {
            "--main" => &mut main,
            "--branch" => &mut branch,
            _ => bail!("gate-overlap takes no {flag:?}\n{USAGE}"),
        };
        match it.next() {
            Some(path) if !path.is_empty() => side.push(path.clone()),
            _ => bail!("gate-overlap: {flag} needs a path\n{USAGE}"),
        }
    }
    if main.is_empty() || branch.is_empty() {
        bail!("gate-overlap needs at least one --main and one --branch path\n{USAGE}");
    }
    Ok((main, branch))
}

/// The one line `gate-overlap` prints.
fn line(overlap: Option<&str>) -> String {
    match overlap {
        None => "gate-overlap: none".to_owned(),
        Some(what) => format!("gate-overlap: overlap {what}"),
    }
}

/// One side's plan, as the hosted gate makes it for a pull request.
fn plan(pkgs: &Packages, changed: &[String]) -> Plan {
    gate_map::plan_with(
        pkgs,
        changed,
        gate_map::reads(),
        &RootDelta::unknown("gate-overlap compares paths only"),
        None,
        Target::Hosted,
    )
}

/// Where main's change and the branch's change meet, as the module says; `None` when they do not.
pub fn overlap(pkgs: &Packages, main: &[String], branch: &[String]) -> Option<String> {
    let (m, b) = (plan(pkgs, main), plan(pkgs, branch));
    if let Some(why) = &m.everything {
        let path = why.split(": ").next().unwrap_or(why);
        return Some(format!("every tier ({path})"));
    }
    let names: BTreeSet<&str> = m
        .touched
        .intersection(&b.reached)
        .chain(b.touched.intersection(&m.reached))
        .map(|i| pkgs.0[*i].name.as_str())
        .collect();
    let mut what: Vec<String> = names.into_iter().map(str::to_owned).collect();
    if m.app != Vitest::None && b.app != Vitest::None {
        what.push("the app's vitest project".to_owned());
    }
    if (m.e2e_touched && b.e2e != E2eSpecs::None) || (b.e2e_touched && m.e2e != E2eSpecs::None) {
        what.push("the e2e specs".to_owned());
    }
    (!what.is_empty()).then(|| what.join(", "))
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;
    use crate::gate_map::{Graph, Package};

    /// Five crates: hylla-mcp depends on hylla-storage-sqlite, hylla-cli on both hylla-mcp and
    /// hylla-glossary, and hylla-fe-api, whose reach runs the e2e specs, on hylla-glossary and
    /// hylla-storage-sqlite. So hylla-glossary and hylla-mcp share only a dependent, and
    /// hylla-glossary and hylla-storage-sqlite share only hylla-fe-api and hylla-cli.
    fn pkgs() -> Packages {
        let package = |name: &str, deps: &[&str]| Package {
            name: name.to_owned(),
            dir: format!("crates/{name}/"),
            graph: Graph::Workspace,
            lib: true,
            deps: deps.iter().map(|d| format!("crates/{d}/")).collect(),
        };
        Packages(
            vec![
                package("hylla-storage-sqlite", &[]),
                package("hylla-mcp", &["hylla-storage-sqlite"]),
                package("hylla-glossary", &[]),
                package("hylla-cli", &["hylla-mcp", "hylla-glossary"]),
                package("hylla-fe-api", &["hylla-glossary", "hylla-storage-sqlite"]),
            ],
            BTreeMap::new(),
            BTreeSet::new(),
        )
    }

    const SQLITE: &str = "crates/hylla-storage-sqlite/src/schema.rs";
    const MCP: &str = "crates/hylla-mcp/src/tools.rs";
    const GLOSSARY: &str = "crates/hylla-glossary/src/lib.rs";
    const APP: &str = "app/src/board/Card.tsx";
    const SPEC: &str = "app/tests/e2e/graph.spec.ts";

    /// A case's name, main's paths, the branch's paths and the overlap it should print.
    type Case<'a> = (&'a str, &'a [&'a str], &'a [&'a str], Option<&'a str>);

    #[test]
    fn two_changes_meet_where_one_reaches_what_the_other_changes() {
        let cases: &[Case] = &[
            (
                "crates with no dependency between them",
                &[GLOSSARY],
                &[MCP],
                None,
            ),
            (
                "pull requests 641 and 644: the same crate",
                &["crates/hylla-storage-sqlite/src/probe.rs"],
                &[SQLITE],
                Some("hylla-storage-sqlite"),
            ),
            (
                "pull requests 632 and 635: main changed a crate the branch's crate depends on",
                &[SQLITE],
                &[MCP],
                Some("hylla-mcp"),
            ),
            (
                "the branch changed a crate main's crate depends on",
                &[MCP],
                &[SQLITE],
                Some("hylla-mcp"),
            ),
            (
                "pull request 603: main changed the gate's own code",
                &["xtask/src/guard.rs"],
                &[SQLITE],
                Some("every tier (xtask/src/guard.rs)"),
            ),
            (
                "main changed the gate map itself",
                &["xtask/src/gate_map.rs"],
                &["docs/notes.md"],
                Some("every tier (xtask/src/gate_map.rs)"),
            ),
            (
                "main changed hosted CI",
                &[".github/workflows/hosted-gate.yml"],
                &[GLOSSARY],
                Some("every tier (.github/workflows/hosted-gate.yml)"),
            ),
            (
                "main changed a path no rule names",
                &["nowhere/file"],
                &[GLOSSARY],
                Some("every tier (nowhere/file)"),
            ),
            (
                "the branch runs every tier and main changed a crate",
                &[GLOSSARY],
                &[".github/workflows/hosted-gate.yml"],
                Some("hylla-cli, hylla-fe-api, hylla-glossary, the e2e specs"),
            ),
            (
                "main changed prose only",
                &["docs/notes.md"],
                &[SQLITE],
                None,
            ),
            (
                "the branch runs every tier and main changed prose only",
                &["docs/notes.md"],
                &[".github/workflows/hosted-gate.yml"],
                None,
            ),
            (
                "both changed the app's front end",
                &["app/src/board/Column.tsx"],
                &[APP],
                Some("the app's vitest project, the e2e specs"),
            ),
            (
                "crates that both reach hylla-fe-api, so both run the e2e specs, and share only it",
                &[GLOSSARY],
                &[SQLITE],
                None,
            ),
            (
                "main changed the front end, the branch a crate no e2e run serves",
                &[APP],
                &[MCP],
                None,
            ),
            (
                "main changed the front end, the branch a crate that reaches hylla-fe-api",
                &[APP],
                &[SQLITE],
                Some("the e2e specs"),
            ),
            (
                "main changed an e2e spec, the branch a crate that reaches hylla-fe-api",
                &[SPEC],
                &[SQLITE],
                Some("the e2e specs"),
            ),
            (
                "the branch changed an e2e spec, main a crate no e2e run serves",
                &[MCP],
                &[SPEC],
                None,
            ),
        ];
        let pkgs = pkgs();
        let own = |v: &[&str]| -> Vec<String> { v.iter().map(|s| (*s).to_owned()).collect() };
        for (case, main, branch, want) in cases {
            let got = overlap(&pkgs, &own(main), &own(branch));
            assert_eq!(got.as_deref(), *want, "{case}");
        }
    }

    #[test]
    fn it_prints_one_line_and_takes_each_side_at_least_once() {
        assert_eq!(line(None), "gate-overlap: none");
        assert_eq!(line(Some("hylla-mcp")), "gate-overlap: overlap hylla-mcp");
        let args = |v: &[&str]| -> Vec<String> { v.iter().map(|s| (*s).to_owned()).collect() };
        let ok = parse_args(&args(&["--main", "a", "--branch", "b", "--main", "c"])).unwrap();
        assert_eq!(ok, (args(&["a", "c"]), args(&["b"])));
        for bad in [
            &["--main", "a"][..],
            &["--branch", "b"][..],
            &["--main", "a", "--branch"][..],
            &["--main", "", "--branch", "b"][..],
            &["--main", "a", "--branch", "b", "--other", "c"][..],
            &[][..],
        ] {
            assert!(parse_args(&args(bad)).is_err(), "{bad:?}");
        }
    }
}
