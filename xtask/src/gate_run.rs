//! One test step's inventory: every test a `gate-flakes` step ran, by its structured identity, and
//! whether the runner's own report was whole. `gate-flakes` writes it into the run's flake dir
//! before it removes a clean step's reports.
//!
//! Evidence binds to structured identity, never to counts or display names: two tests that share
//! a name in different projects, binaries or specs are different tests.
//!
//! `cargo xtask gate-run prune` holds the limit of the gate stamp store: it removes each stamp no
//! live commit reaches, and the payload store no reader is left for.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::gate_stamp;

/// One test, as its runner names it. Every field is part of the identity: two tests that share a
/// name in different projects, binaries, specs or parameters are different tests.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(deny_unknown_fields)]
pub struct TestId {
    pub ecosystem: String,
    pub project: String,
    pub unit: String,
    pub name: String,
    pub param: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum TestResult {
    Passed,
    Failed,
    Timeout,
    Skipped,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TestRecord {
    pub id: TestId,
    pub result: TestResult,
}

/// What xtask's own reader of the runner's report found; never set by a caller.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub complete: bool,
    pub why: String,
    pub digest: String,
    pub evidence: String,
}

/// The sha256 of some bytes, in hex.
fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn failing(r: TestResult) -> bool {
    matches!(r, TestResult::Failed | TestResult::Timeout)
}

/// The structured identity of a test one of gate-flakes' readers named. A test whose name cannot
/// be selected alone gets an ecosystem ending `-unnamed`.
pub fn test_id(id: &crate::gate_flakes::TestId) -> TestId {
    use crate::gate_flakes::TestId as F;
    let mut out = match id {
        F::Vitest { file, full_name } => TestId {
            ecosystem: "vitest".into(),
            project: String::new(),
            unit: file.clone(),
            name: full_name.clone(),
            param: String::new(),
        },
        F::Playwright {
            config,
            project,
            file,
            titles,
        } => TestId {
            ecosystem: "playwright".into(),
            project: project.clone(),
            unit: format!("{config}::{file}"),
            name: titles.join(" › "),
            param: String::new(),
        },
        F::Nextest { binary, test } => TestId {
            ecosystem: "nextest".into(),
            project: String::new(),
            unit: binary.clone(),
            name: test.clone(),
            param: String::new(),
        },
    };
    if id.unnameable().is_some() {
        out.ecosystem.push_str("-unnamed");
    }
    out
}

/// One step's tests and report verdict, from what gate-flakes' reader found in the runner's
/// own report: whole only when nothing failed outside a test, every test that should have run
/// did, and at least one test ran.
pub fn inventory(r: &crate::gate_flakes::Report) -> (Vec<TestRecord>, bool, String) {
    use crate::gate_flakes::Cause;
    let tests: Vec<TestRecord> = r
        .ran
        .iter()
        .map(|(id, ok)| {
            let result = match (ok, r.failures.iter().find(|f| &f.id == id)) {
                (true, _) => TestResult::Passed,
                (false, Some(f)) if matches!(f.cause, Cause::Timeout(_)) => TestResult::Timeout,
                (false, _) => TestResult::Failed,
            };
            TestRecord {
                id: test_id(id),
                result,
            }
        })
        .collect();
    let unrun = r
        .failures
        .iter()
        .find(|f| !r.ran.iter().any(|(id, ok)| id == &f.id && !ok));
    let why = if let Some(p) = r.problems.first() {
        format!("a failure outside any test: {p}")
    } else if let Some(t) = r.not_run.first() {
        format!("{t} did not run")
    } else if let Some(f) = unrun {
        format!("{} failed with no result of its own", f.id)
    } else if tests.is_empty() {
        "no test ran".to_owned()
    } else {
        String::new()
    };
    (tests, why.is_empty(), why)
}

/// Renamed into place, so a reader never sees half a file.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("a path with no directory")?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let name = path.file_name().context("a path with no file name")?;
    let tmp = dir.join(format!(
        ".{}.{}.tmp",
        name.to_string_lossy(),
        std::process::id()
    ));
    std::fs::write(&tmp, bytes).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("renaming {} into place", tmp.display()))
}

/// One test step's tests and report verdict. gate-flakes writes it into the run's flake dir
/// before it removes a clean step's reports, so the inventory names every test that ran.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StepInventory {
    pub suite: String,
    pub tests: Vec<TestRecord>,
    pub report: Report,
}

pub fn inventory_path(run: &Path, suite: &str) -> PathBuf {
    run.join(format!("{suite}.inventory.json"))
}

/// A step's inventory from its first run: each report as its reader read it, the report files it
/// was read from, and the tests that timed out and then passed alone every time. Those count as
/// passed: the flake ledger names them, and their first failure is kept in `evidence`.
pub fn step_inventory(
    suite: &str,
    reports: &[Result<crate::gate_flakes::Report, String>],
    files: &[PathBuf],
    flaked: &[crate::gate_flakes::TestId],
    evidence: &str,
) -> StepInventory {
    let mut merged = crate::gate_flakes::Report::default();
    let mut unread: Option<String> = None;
    for r in reports {
        match r {
            Ok(r) => {
                merged.ran.extend(r.ran.iter().cloned());
                merged.failures.extend(r.failures.iter().cloned());
                merged.problems.extend(r.problems.iter().cloned());
                merged.not_run.extend(r.not_run.iter().cloned());
            }
            Err(e) => {
                unread.get_or_insert_with(|| format!("a report cannot be read: {e}"));
            }
        }
    }
    let (mut tests, _, why) = inventory(&merged);
    let flaked: BTreeSet<TestId> = flaked.iter().map(test_id).collect();
    for t in &mut tests {
        if failing(t.result) && flaked.contains(&t.id) {
            t.result = TestResult::Passed;
        }
    }
    let mut hashed = String::new();
    for f in files {
        match std::fs::read(f) {
            Ok(b) => hashed.push_str(&format!("{} {}\n", f.display(), digest(&b))),
            Err(e) => {
                unread.get_or_insert_with(|| format!("{} cannot be read: {e}", f.display()));
            }
        }
    }
    let why = unread.unwrap_or(why);
    StepInventory {
        suite: suite.to_owned(),
        tests,
        report: Report {
            complete: why.is_empty(),
            why,
            digest: digest(hashed.as_bytes()),
            evidence: evidence.to_owned(),
        },
    }
}

pub fn write_inventory(run: &Path, inv: &StepInventory) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(inv)?;
    bytes.push(b'\n');
    write_atomic(&inventory_path(run, &inv.suite), &bytes)
}

// ------------------------------------------------------------------------- pruning

/// The old gate-run payload store, beside the gate stamps in the git common dir. Nothing reads or
/// writes a payload any more, so a prune removes every file in it, and the folder.
const RUN_DIR: &str = "hylla-gate-runs";

fn store(root: &Path) -> Result<PathBuf> {
    Ok(gate_stamp::dir(root)?.with_file_name(RUN_DIR))
}

/// The commits a stamp may still serve, and their trees: every ref's commit (branches, remote
/// branches, tags) and every worktree's HEAD, and every commit a worktree's HEAD or a `work/*`
/// lane reaches that main does not.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Roots {
    pub heads: BTreeSet<String>,
    pub trees: BTreeSet<String>,
}

/// The stamps a prune removes, by file name, and what it keeps unread, with why.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PrunePlan {
    pub stamps: Vec<String>,
    pub unreadable: Vec<(String, String)>,
}

/// `stamps` maps each stamp file name to the heads its passes name, or why it could not be read.
/// A stamp is kept when a root names its tree or one of its passes' commits, and when it cannot
/// be read.
pub fn prune_plan(
    stamps: &BTreeMap<String, Result<Vec<String>, String>>,
    roots: &Roots,
) -> PrunePlan {
    let mut plan = PrunePlan::default();
    for (name, heads) in stamps {
        let Some(tree) = name.strip_suffix(".json") else {
            plan.unreadable
                .push((name.clone(), "not named <tree id>.json".to_owned()));
            continue;
        };
        match heads {
            Err(why) => plan.unreadable.push((name.clone(), why.clone())),
            Ok(heads) => {
                if !roots.trees.contains(tree) && !heads.iter().any(|h| roots.heads.contains(h)) {
                    plan.stamps.push(name.clone());
                }
            }
        }
    }
    plan
}

/// `git <args>`'s stdout, or an error carrying git's own stderr: a prune that cannot read the
/// live commits must say why.
fn git_text(root: &Path, args: &[&str]) -> Result<String> {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .with_context(|| format!("failed to spawn `git {}`", args.join(" ")))?;
    if !out.status.success() {
        bail!(
            "`git {}` failed, so no live record can be told from a dead one: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Every commit a ref or a worktree's HEAD names, and its tree; and every commit a worktree's
/// HEAD or a `work/*` lane reaches that main does not, so a lane's own history stays live though
/// no ref names it.
fn roots(root: &Path) -> Result<Roots> {
    let refs = git_text(
        root,
        &[
            "for-each-ref",
            "--format=%(refname) %(objecttype) %(objectname) %(*objecttype) %(*objectname)",
        ],
    )?;
    let mut commits: BTreeSet<String> = BTreeSet::new();
    let mut lanes: BTreeSet<String> = BTreeSet::new();
    let mut has_main = false;
    for line in refs.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let commit = match fields[..] {
            [_, "commit", c, ..] | [_, _, _, "commit", c] => c,
            _ => continue,
        };
        commits.insert(commit.to_owned());
        if fields[0].starts_with("refs/heads/work/") {
            lanes.insert(commit.to_owned());
        }
        has_main |= fields[0] == "refs/heads/main";
    }
    let worktrees = git_text(root, &["worktree", "list", "--porcelain"])?;
    for head in worktrees.lines().filter_map(|l| l.strip_prefix("HEAD ")) {
        commits.insert(head.to_owned());
        lanes.insert(head.to_owned());
    }
    if commits.is_empty() {
        bail!("gate-run prune: no ref and no worktree names a commit, so nothing is known live");
    }
    let mut args = vec!["log", "--no-walk=unsorted", "--format=%H %T"];
    args.extend(commits.iter().map(String::as_str));
    let mut log = git_text(root, &args)?;
    if has_main {
        let mut walk = vec!["log", "--format=%H %T"];
        walk.extend(lanes.iter().map(String::as_str));
        walk.extend(["--not", "refs/heads/main", "--"]);
        log.push_str(&git_text(root, &walk)?);
    }
    let mut out = Roots::default();
    for line in log.lines() {
        if let Some((h, t)) = line.split_once(' ') {
            out.heads.insert(h.to_owned());
            out.trees.insert(t.to_owned());
        }
    }
    Ok(out)
}

/// The bytes of `path`, `None` when another prune or a reap removed it after the listing.
fn read_present(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// Removes `path`; whether it was still there to remove.
fn remove_gone(path: &Path) -> Result<bool> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| format!("removing {}", path.display())),
    }
}

/// Removes `path` unless `dry_run`, and says what happened to it.
fn remove_said(path: &Path, dry_run: bool) -> Result<String> {
    Ok(if dry_run {
        format!("gate-run prune: would remove {}", path.display())
    } else if remove_gone(path)? {
        format!("gate-run prune: removed {}", path.display())
    } else {
        format!("gate-run prune: {} was already gone", path.display())
    })
}

/// The heads the stamp file `name` in `dir` names, or why it cannot be read; `None` when it is
/// gone since the listing, so it never reads as a stamp with no passes.
fn stamp_heads(root: &Path, dir: &Path, name: &str) -> Option<Result<Vec<String>, String>> {
    if !dir.join(name).exists() {
        return None;
    }
    if name.ends_with(gate_stamp::JOBS_SUFFIX) {
        return match gate_stamp::job_pass_heads(&dir.join(name)) {
            Ok(heads) => heads.map(Ok),
            Err(e) => Some(Err(format!("{e:#}"))),
        };
    }
    if let Some(head) = name.strip_suffix(".changed.json") {
        let receipt = || -> Result<Option<Vec<String>>> {
            let Some(bytes) = read_present(&dir.join(name))? else {
                return Ok(None);
            };
            let doc: serde_json::Value = serde_json::from_slice(&bytes)?;
            let object_id = |s: &str| {
                (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
            };
            if !object_id(head) || gate_stamp::changed_receipt_fault(&doc, head).is_some() {
                bail!("{name}: invalid schema 1 changed-job receipt");
            }
            Ok(Some(vec![head.to_owned()]))
        };
        return match receipt() {
            Ok(heads) => heads.map(Ok),
            Err(e) => Some(Err(format!("{e:#}"))),
        };
    }
    let tree = name.strip_suffix(".json").unwrap_or(name);
    Some(match gate_stamp::load(root, tree) {
        Ok(Some(s)) => Ok(s.passes.into_iter().map(|p| p.head).collect()),
        Ok(None) => Ok(Vec::new()),
        Err(e) => Err(format!("{e:#}")),
    })
}

/// The file names in `dir`, none when it does not exist yet.
fn names_in(dir: &Path) -> Result<Vec<String>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("listing {}", dir.display())),
    };
    let mut names = Vec::new();
    for e in entries {
        let e = e.with_context(|| format!("listing {}", dir.display()))?;
        names.push(e.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    Ok(names)
}

/// `cargo xtask gate-run prune`: removes the stamps no live commit can reach and the old payload
/// store, printing each path. The store is listed before the roots are read, so a stamp written
/// meanwhile is never judged against roots older than its commit.
fn prune(root: &Path, dry_run: bool) -> Result<()> {
    let runs_dir = store(root)?;
    let stamps_dir = gate_stamp::dir(root)?;
    let runs = names_in(&runs_dir)?;
    let mut stamps = BTreeMap::new();
    for n in names_in(&stamps_dir)? {
        if let Some(heads) = stamp_heads(root, &stamps_dir, &n) {
            stamps.insert(n, heads);
        }
    }
    let plan = prune_plan(&stamps, &roots(root)?);
    for n in &runs {
        println!("{}", remove_said(&runs_dir.join(n), dry_run)?);
    }
    if !dry_run && runs_dir.is_dir() {
        std::fs::remove_dir(&runs_dir)
            .with_context(|| format!("removing {}", runs_dir.display()))?;
    }
    for n in &plan.stamps {
        println!("{}", remove_said(&stamps_dir.join(n), dry_run)?);
    }
    for (n, why) in &plan.unreadable {
        println!("gate-run prune: kept {n}, unread: {why}");
    }
    let verb = if dry_run { "would remove" } else { "removed" };
    println!(
        "gate-run prune: {verb} {} payload(s) and {} stamp(s); kept {} unread",
        runs.len(),
        plan.stamps.len(),
        plan.unreadable.len()
    );
    Ok(())
}

/// `cargo xtask gate-run prune [--dry-run]`.
pub fn run(root: &Path, args: &[String]) -> Result<()> {
    match args {
        [v] if v == "prune" => prune(root, false),
        [v, d] if v == "prune" && d == "--dry-run" => prune(root, true),
        _ => bail!("usage: cargo xtask gate-run prune [--dry-run]"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_inventory_holds_every_test_the_runner_reported_and_is_whole_only_when_nothing_else_failed()
     {
        use crate::gate_flakes::{Cause, Failure, Report as R, Signal, TestId as F};
        let a = F::Nextest {
            binary: "xtask::bin/xtask".into(),
            test: "a".into(),
        };
        let b = F::Nextest {
            binary: "xtask::bin/xtask".into(),
            test: "b".into(),
        };
        let c = F::Nextest {
            binary: "xtask::bin/xtask".into(),
            test: "c".into(),
        };
        let r = R {
            ran: vec![(a.clone(), true), (b.clone(), false), (c.clone(), false)],
            failures: vec![
                Failure {
                    id: b.clone(),
                    cause: Cause::Real("wrong".into()),
                    detail: String::new(),
                    at: None,
                },
                Failure {
                    id: c.clone(),
                    cause: Cause::Timeout(Signal::NextestTimeout),
                    detail: String::new(),
                    at: None,
                },
            ],
            ..R::default()
        };
        // One failure, its result its own, beside a pass: whole.
        let lone = R {
            ran: vec![(a.clone(), true), (b.clone(), false)],
            failures: vec![r.failures[0].clone()],
            ..R::default()
        };
        let (_, whole, why) = inventory(&lone);
        assert!(whole, "{why}");
        let (tests, complete, why) = inventory(&r);
        assert!(complete, "{why}");
        assert_eq!(
            tests,
            vec![
                TestRecord {
                    id: test_id(&a),
                    result: TestResult::Passed
                },
                TestRecord {
                    id: test_id(&b),
                    result: TestResult::Failed
                },
                TestRecord {
                    id: test_id(&c),
                    result: TestResult::Timeout
                },
            ]
        );
        for (what, broken) in [
            (
                "a problem outside any test",
                R {
                    problems: vec!["a file did not load".into()],
                    ..r.clone()
                },
            ),
            (
                "a test that never ran",
                R {
                    not_run: vec![a.clone()],
                    ..r.clone()
                },
            ),
            ("no test at all", R::default()),
            (
                "a failure with no result",
                R {
                    ran: vec![(a.clone(), true)],
                    ..r.clone()
                },
            ),
        ] {
            assert!(!inventory(&broken).1, "{what}");
        }
        // The same name in two binaries stays two tests; an unnameable one is marked so.
        let other = F::Nextest {
            binary: "xtask::other".into(),
            test: "a".into(),
        };
        assert_ne!(test_id(&a), test_id(&other));
        let odd = F::Nextest {
            binary: "xtask::bin/xtask".into(),
            test: "a b".into(),
        };
        assert_eq!(test_id(&odd).ecosystem, "nextest-unnamed");
    }

    #[test]
    fn a_step_inventory_counts_a_confirmed_flake_as_passed_and_is_whole_only_when_every_report_read()
     {
        use crate::gate_flakes::{Cause, Failure, Report as R, Signal, TestId as F};
        let id = |t: &str| F::Nextest {
            binary: "xtask::bin/xtask".into(),
            test: t.into(),
        };
        let timed_out = |t: &str| Failure {
            id: id(t),
            cause: Cause::Timeout(Signal::NextestTimeout),
            detail: String::new(),
            at: None,
        };
        let r = R {
            ran: vec![(id("a"), true), (id("slow"), false), (id("stuck"), false)],
            failures: vec![timed_out("slow"), timed_out("stuck")],
            ..R::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("first.xml");
        std::fs::write(&file, "one").unwrap();
        let inv = step_inventory(
            "real-app",
            &[Ok(r.clone())],
            std::slice::from_ref(&file),
            &[id("slow")],
            "kept",
        );
        assert!(inv.report.complete, "{}", inv.report.why);
        assert_eq!(inv.report.evidence, "kept");
        let result = |t: &str| {
            inv.tests
                .iter()
                .find(|x| x.id == test_id(&id(t)))
                .unwrap()
                .result
        };
        assert_eq!(result("a"), TestResult::Passed);
        assert_eq!(result("slow"), TestResult::Passed, "passed alone twice");
        assert_eq!(result("stuck"), TestResult::Timeout, "never confirmed");
        // The digest is of the report bytes.
        let again = step_inventory(
            "real-app",
            &[Ok(r.clone())],
            std::slice::from_ref(&file),
            &[],
            "",
        );
        std::fs::write(&file, "two").unwrap();
        let changed = step_inventory(
            "real-app",
            &[Ok(r.clone())],
            std::slice::from_ref(&file),
            &[],
            "",
        );
        assert_ne!(again.report.digest, changed.report.digest);
        // A report that could not be read, and a report file gone, are not whole.
        let unread = step_inventory(
            "e2e",
            &[Ok(r.clone()), Err("bad json".into())],
            &[],
            &[],
            "",
        );
        assert!(!unread.report.complete);
        let gone = step_inventory(
            "e2e",
            &[Ok(r.clone())],
            &[dir.path().join("none.json")],
            &[],
            "",
        );
        assert!(!gone.report.complete);
        // Reports of several configs merge into one inventory.
        let other = R {
            ran: vec![(id("b"), true)],
            ..R::default()
        };
        let both = step_inventory("e2e", &[Ok(r), Ok(other)], &[], &[], "");
        assert_eq!(both.tests.len(), 4);
        // It round-trips through its file.
        write_inventory(dir.path(), &both).unwrap();
        let back: StepInventory =
            serde_json::from_slice(&std::fs::read(inventory_path(dir.path(), "e2e")).unwrap())
                .unwrap();
        assert_eq!(back, both);
    }

    #[test]
    fn a_failure_recorded_against_a_test_that_passed_is_not_a_whole_report() {
        use crate::gate_flakes::{Cause, Failure, Report as R, TestId as F};
        let id = |t: &str| F::Nextest {
            binary: "xtask::bin/xtask".into(),
            test: t.into(),
        };
        let fail = |t: &str| Failure {
            id: id(t),
            cause: Cause::Real("wrong".into()),
            detail: String::new(),
            at: None,
        };
        let r = R {
            ran: vec![(id("a"), true), (id("b"), false)],
            failures: vec![fail("b"), fail("a")],
            ..R::default()
        };
        let (_, complete, why) = inventory(&r);
        assert!(!complete);
        assert!(why.contains("no result of its own"), "{why}");
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let o = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap().trim().to_owned()
    }

    fn roots_of(heads: &[&str], trees: &[&str]) -> Roots {
        Roots {
            heads: heads.iter().map(|h| (*h).to_owned()).collect(),
            trees: trees.iter().map(|t| (*t).to_owned()).collect(),
        }
    }

    #[test]
    fn a_prune_keeps_a_stamp_a_live_tree_or_commit_names_and_one_it_cannot_read() {
        let stamps: BTreeMap<String, Result<Vec<String>, String>> = BTreeMap::from([
            ("t-live.json".to_owned(), Ok(vec!["h-old".to_owned()])),
            (
                "t-moved.json".to_owned(),
                Ok(vec!["h-old".to_owned(), "h-tip".to_owned()]),
            ),
            ("t-dead.json".to_owned(), Ok(vec!["h-old".to_owned()])),
            ("t-legacy.json".to_owned(), Ok(Vec::new())),
            ("t-bad.json".to_owned(), Err("parsing it failed".to_owned())),
        ]);
        let plan = prune_plan(&stamps, &roots_of(&["h-tip"], &["t-live"]));
        assert_eq!(plan.stamps, vec!["t-dead.json", "t-legacy.json"]);
        assert_eq!(
            plan.unreadable,
            vec![("t-bad.json".to_owned(), "parsing it failed".to_owned())]
        );
    }

    #[test]
    fn prune_on_a_real_checkout_lists_then_removes_only_what_no_ref_or_worktree_reaches() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("repo");
        std::fs::create_dir(&root).unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        std::fs::write(root.join("a.txt"), "a\n").unwrap();
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-q", "-m", "one"]);
        let one = git(&root, &["rev-parse", "HEAD"]);
        let one_tree = git(&root, &["rev-parse", "HEAD^{tree}"]);
        std::fs::write(root.join("a.txt"), "b\n").unwrap();
        git(&root, &["commit", "-q", "-am", "two"]);
        let two = git(&root, &["rev-parse", "HEAD"]);
        // A lane on its own worktree, detached, so only the worktree's HEAD names it.
        let lane = d.path().join("lane");
        git(
            &root,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                lane.to_str().unwrap(),
                &one,
            ],
        );
        // And a tag on a commit nothing else names.
        std::fs::write(root.join("a.txt"), "c\n").unwrap();
        git(&root, &["commit", "-q", "-am", "three"]);
        let three = git(&root, &["rev-parse", "HEAD"]);
        git(&root, &["tag", "-a", "-m", "kept", "kept", &three]);
        git(&root, &["reset", "-q", "--hard", &two]);

        let live = roots(&root).unwrap();
        for c in [&one, &two, &three] {
            assert!(live.heads.contains(c.as_str()), "{c}");
        }
        assert!(live.trees.contains(&one_tree));

        let runs_dir = store(&root).unwrap();
        let stamps_dir = gate_stamp::dir(&root).unwrap();
        std::fs::create_dir_all(&runs_dir).unwrap();
        std::fs::create_dir_all(&stamps_dir).unwrap();
        // An old payload: no reader is left, so it goes whatever it names.
        std::fs::write(runs_dir.join(format!("{}.json", "f".repeat(64))), "{}").unwrap();
        let stamp = |tree: &str, head: &str| {
            let doc = serde_json::json!({"schema": 2, "tree": tree, "passes": [
                {"head": head, "gate": "g", "tiers": ["lint"], "scope": null}]});
            std::fs::write(stamps_dir.join(format!("{tree}.json")), doc.to_string()).unwrap();
        };
        let dead_tree = "d".repeat(40);
        let live_tree = "e".repeat(40);
        stamp(&dead_tree, "no-such-commit");
        stamp(&live_tree, &three);
        let listed = |dir: &Path| names_in(dir).unwrap();
        let before = (listed(&runs_dir), listed(&stamps_dir));

        let args = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        run(&root, &args(&["prune", "--dry-run"])).unwrap();
        assert_eq!(
            (listed(&runs_dir), listed(&stamps_dir)),
            before,
            "a dry run removes nothing"
        );
        for bad in [
            &["prune", "--bogus"][..],
            &["prune", "--dry-run", "--dry-run"],
            &["record"],
            &[],
        ] {
            assert!(run(&root, &args(bad)).is_err(), "{bad:?}");
        }
        run(&root, &args(&["prune"])).unwrap();
        assert!(!runs_dir.exists(), "the payload store goes whole");
        assert_eq!(listed(&stamps_dir), vec![format!("{live_tree}.json")]);
        // A second prune finds no payload store and removes nothing more.
        run(&root, &args(&["prune"])).unwrap();
        assert_eq!(listed(&stamps_dir), vec![format!("{live_tree}.json")]);
        // A missing store is an empty one.
        assert!(names_in(&root.join("no-such-dir")).unwrap().is_empty());
        // A store that cannot be listed is an error, never an empty store.
        assert!(names_in(&root.join("a.txt")).is_err());
    }

    #[test]
    fn prune_on_a_real_checkout_keeps_live_and_malformed_changed_receipts() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("repo");
        std::fs::create_dir(&root).unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        git(&root, &["commit", "-q", "--allow-empty", "-m", "main"]);
        let main = git(&root, &["rev-parse", "HEAD"]);
        git(&root, &["commit", "-q", "--allow-empty", "-m", "dead"]);
        let dead = git(&root, &["rev-parse", "HEAD"]);
        git(&root, &["commit", "-q", "--allow-empty", "-m", "tagged"]);
        let tagged = git(&root, &["rev-parse", "HEAD"]);
        git(&root, &["tag", "-a", "-m", "kept", "kept"]);
        git(&root, &["reset", "-q", "--hard", &main]);
        let lane = d.path().join("lane");
        git(
            &root,
            &["worktree", "add", "-q", "--detach", lane.to_str().unwrap()],
        );
        git(&lane, &["commit", "-q", "--allow-empty", "-m", "gated"]);
        let ancestor = git(&lane, &["rev-parse", "HEAD"]);
        git(&lane, &["commit", "-q", "--allow-empty", "-m", "fix"]);
        let tip = git(&lane, &["rev-parse", "HEAD"]);
        let tree = git(&root, &["rev-parse", "HEAD^{tree}"]);
        let stamps = gate_stamp::dir(&root).unwrap();
        std::fs::create_dir_all(&stamps).unwrap();
        let receipt = |head: &str| {
            serde_json::json!({
                "schema": 1, "command": "ci-job changed", "head": head,
                "tree": tree, "base": main, "scope": {}, "jobs": ["test"],
                "quiet_before": true, "quiet_after": true,
            })
        };
        let path = |head: &str| stamps.join(format!("{head}.changed.json"));
        for head in [&main, &tagged, &ancestor, &tip, &dead] {
            std::fs::write(path(head), receipt(head).to_string()).unwrap();
        }
        let malformed = "a".repeat(40);
        std::fs::write(path(&malformed), "{").unwrap();
        let mismatch = "b".repeat(40);
        std::fs::write(path(&mismatch), receipt(&dead).to_string()).unwrap();
        let mut invalid = Vec::new();
        for (i, (key, value)) in [
            ("schema", serde_json::json!(2)),
            ("command", serde_json::json!("gate")),
            ("tree", serde_json::json!("bad")),
            ("base", serde_json::Value::Null),
            ("scope", serde_json::Value::Null),
            ("jobs", serde_json::json!([1])),
            ("quiet_before", serde_json::json!(false)),
            ("quiet_after", serde_json::json!(false)),
        ]
        .into_iter()
        .enumerate()
        {
            let head = format!("{i:040x}");
            let mut doc = receipt(&head);
            doc[key] = value;
            std::fs::write(path(&head), doc.to_string()).unwrap();
            invalid.push(head);
        }
        let before = names_in(&stamps).unwrap();
        prune(&root, true).unwrap();
        assert_eq!(names_in(&stamps).unwrap(), before);
        prune(&root, false).unwrap();
        assert!(
            !path(&dead).exists(),
            "an unreachable receipt must be pruned"
        );
        for head in [&main, &tagged, &ancestor, &tip, &malformed, &mismatch] {
            assert!(path(head).exists(), "must keep {head}");
        }
        for head in invalid {
            assert!(path(&head).exists(), "must keep malformed receipt {head}");
        }
    }

    /// A per-job pass record lives while a live commit is one of its heads; one no live commit
    /// names is removed, and one that cannot be read is kept.
    #[test]
    fn prune_keeps_a_job_pass_record_a_live_commit_names() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("repo");
        std::fs::create_dir(&root).unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        git(&root, &["commit", "-q", "--allow-empty", "-m", "main"]);
        let main = git(&root, &["rev-parse", "HEAD"]);
        git(&root, &["commit", "-q", "--allow-empty", "-m", "dead"]);
        let dead = git(&root, &["rev-parse", "HEAD"]);
        git(&root, &["reset", "-q", "--hard", &main]);
        let stamps = gate_stamp::dir(&root).unwrap();
        std::fs::create_dir_all(&stamps).unwrap();
        let path = |tree: char| {
            stamps.join(format!(
                "{}-{}{}",
                tree.to_string().repeat(40),
                "c".repeat(40),
                gate_stamp::JOBS_SUFFIX
            ))
        };
        let record = |head: &str| serde_json::json!({"schema": 1, "passes": [{"head": head}]});
        std::fs::write(path('a'), record(&main).to_string()).unwrap();
        std::fs::write(path('b'), record(&dead).to_string()).unwrap();
        std::fs::write(path('d'), "{").unwrap();
        prune(&root, false).unwrap();
        assert!(path('a').exists(), "a live head's record was pruned");
        assert!(!path('b').exists(), "a dead head's record was kept");
        assert!(path('d').exists(), "an unreadable record was pruned");
    }

    #[test]
    fn a_lane_commit_main_does_not_hold_is_live_even_when_no_ref_names_it() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("repo");
        std::fs::create_dir(&root).unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        std::fs::write(root.join("a.txt"), "a\n").unwrap();
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-q", "-m", "old main"]);
        let old_main = git(&root, &["rev-parse", "HEAD"]);
        std::fs::write(root.join("a.txt"), "b\n").unwrap();
        git(&root, &["commit", "-q", "-am", "main"]);
        // A lane: a stamp names `gated`, the builder committed on top.
        let lane = d.path().join("lane");
        git(
            &root,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "work/x",
                lane.to_str().unwrap(),
            ],
        );
        std::fs::write(lane.join("l.txt"), "1\n").unwrap();
        git(&lane, &["add", "-A"]);
        git(&lane, &["commit", "-q", "-m", "gated"]);
        let gated = git(&lane, &["rev-parse", "HEAD"]);
        let gated_tree = git(&lane, &["rev-parse", "HEAD^{tree}"]);
        std::fs::write(lane.join("l.txt"), "2\n").unwrap();
        git(&lane, &["commit", "-q", "-am", "fix"]);
        // A branch that is not a lane, and a lane branch with no worktree, each one past main.
        git(&root, &["branch", "feature", "main"]);
        git(&root, &["checkout", "-q", "feature"]);
        std::fs::write(root.join("f.txt"), "f\n").unwrap();
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-q", "-m", "f1"]);
        let f1 = git(&root, &["rev-parse", "HEAD"]);
        git(&root, &["commit", "-q", "--allow-empty", "-m", "f2"]);
        git(&root, &["checkout", "-q", "main"]);
        git(&root, &["branch", "work/y", &f1]);
        git(&root, &["branch", "-f", "feature", "work/y"]);

        let live = roots(&root).unwrap();
        assert!(live.heads.contains(&gated), "a lane commit under its tip");
        assert!(live.trees.contains(&gated_tree));
        assert!(live.heads.contains(&f1), "a work/* tip");
        assert!(
            !live.heads.contains(&old_main),
            "main's own history is never walked"
        );
        // Not a repository: git's own words say why.
        let e = format!("{:#}", roots(d.path()).unwrap_err());
        assert!(e.contains("not a git repository"), "{e}");
        // A repository with no `main` walks nothing past its refs, and still reads them.
        let trunk = d.path().join("trunk");
        std::fs::create_dir(&trunk).unwrap();
        git(&trunk, &["init", "-q", "-b", "trunk"]);
        git(&trunk, &["commit", "-q", "--allow-empty", "-m", "t"]);
        let t = git(&trunk, &["rev-parse", "HEAD"]);
        assert!(roots(&trunk).unwrap().heads.contains(&t));
    }

    #[test]
    fn a_record_gone_mid_prune_is_skipped_and_a_stamp_store_name_is_strict() {
        let d = tempfile::tempdir().unwrap();
        let gone = d.path().join("gone.json");
        assert_eq!(read_present(&gone).unwrap(), None);
        assert!(!remove_gone(&gone).unwrap(), "already gone is no error");
        std::fs::write(&gone, "x").unwrap();
        assert_eq!(read_present(&gone).unwrap(), Some(b"x".to_vec()));
        assert!(remove_gone(&gone).unwrap());
        assert!(!gone.exists());
        std::fs::write(&gone, "x").unwrap();
        let shown = gone.display().to_string();
        assert_eq!(
            remove_said(&gone, true).unwrap(),
            format!("gate-run prune: would remove {shown}")
        );
        assert!(gone.exists(), "a dry run removes nothing");
        assert_eq!(
            remove_said(&gone, false).unwrap(),
            format!("gate-run prune: removed {shown}")
        );
        assert_eq!(
            remove_said(&gone, false).unwrap(),
            format!("gate-run prune: {shown} was already gone")
        );
        // A directory where a file was is still an error.
        assert!(read_present(d.path()).is_err());
        assert!(remove_gone(d.path()).is_err());

        let repo = d.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        let stamps = gate_stamp::dir(&repo).unwrap();
        assert!(
            stamp_heads(&repo, &stamps, &format!("{}.json", "a".repeat(40))).is_none(),
            "a stamp that vanished stays out of the plan"
        );

        let tree = "b".repeat(40);
        let names: BTreeMap<String, Result<Vec<String>, String>> =
            BTreeMap::from([(tree.clone(), Ok(Vec::new()))]);
        let plan = prune_plan(&names, &Roots::default());
        assert!(plan.stamps.is_empty(), "{plan:?}");
        assert_eq!(plan.unreadable.len(), 1, "{plan:?}");
        assert_eq!(plan.unreadable[0].0, tree);
    }
}
