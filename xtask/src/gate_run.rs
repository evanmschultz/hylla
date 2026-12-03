//! The gate-run payload (schema 3): one immutable record of what a gate run did, per instance and
//! per test, so a later run on a fixed commit re-runs only what broke and inherits the rest by
//! exact reference (developer ruling 10-24; planner brief v1.2).
//!
//! xtask writes a payload once, after the reports it names are on disk, and never edits it: its
//! sha256 is its identity, and a child names its parent by that digest. A hosted run keeps its own
//! envelope beside the payload and references it by digest; nothing here is host-owned.
//!
//! Evidence binds to structured identity, never to counts or display names: a narrowed re-run must
//! report exactly the test ids it asked for, and an instance with no tests passes only on its own
//! command's observed success.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::gate_map::{self, Tier};
use crate::{ci_job, gate_stamp};

pub const SCHEMA: u32 = 3;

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

/// Whether an instance proves itself by its tests or by its command's own success (lint, build,
/// stamp): a command instance's empty test list proves nothing.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Tests,
    Command,
}

/// What direct xtask observed of an instance's command. Only `Passed` is success.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    Passed,
    Failed,
    TimedOut,
    ReportFailed,
    Skipped,
    NotReached,
    Uncertain,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Selection {
    Whole,
    Ids { ids: Vec<TestId> },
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

/// One executed unit of the plan, bound to the plan by its id, its tier and its definition.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Instance {
    pub instance_id: String,
    pub tier: String,
    pub kind: Kind,
    /// sha256 of the step's declaration (its argv and config): a changed definition is new work.
    pub definition: String,
    /// The input parts this instance depends on (`toolchain`, `lock`, `config`, ...).
    pub inputs: Vec<String>,
    pub selection: Selection,
    pub outcome: Outcome,
    pub report: Report,
    pub tests: Vec<TestRecord>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Diff {
    pub base: String,
    pub head: String,
    /// sha256 of `git diff --raw -z <base> <head>`.
    pub digest: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Parent {
    pub payload_digest: String,
    pub tree: String,
    pub head: String,
    pub diff: Diff,
    /// The input parts whose value differs from the parent's.
    pub inputs_changed: Vec<String>,
}

/// Evidence this run takes from an ancestor: the payload the tests actually ran in, and exactly
/// which of them. `tests` is empty only for a command instance.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Inherited {
    pub from: String,
    pub instance_id: String,
    pub tests: Vec<TestId>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Pass,
    Fail,
    Incomplete,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Payload {
    pub schema: u32,
    pub run_id: String,
    pub tree: String,
    pub head: String,
    pub gate: String,
    pub plan_digest: String,
    pub inputs: BTreeMap<String, String>,
    pub instances: Vec<Instance>,
    pub parent: Option<Parent>,
    pub inherited: Vec<Inherited>,
    pub verdict: Verdict,
}

/// An instance the plan for the tree at hand requires.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Required {
    pub instance_id: String,
    pub tier: String,
    pub kind: Kind,
    pub definition: String,
    pub inputs: Vec<String>,
}

/// What a fix run must execute, and what it may take from its parent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FixPlan {
    pub run: BTreeMap<String, Selection>,
    pub inherited: Vec<Inherited>,
}

/// The sha256 of a payload file's bytes: its identity.
pub fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The runners whose own selection reaches one exact test, so a failed test can re-run alone.
/// Any other ecosystem re-runs its whole instance.
const NARROWABLE: [&str; 3] = ["nextest", "playwright", "vitest"];

/// A payload read strictly: unknown fields, a wrong schema, a duplicate instance, or a narrowed
/// selection with no ids all refuse.
pub fn parse(bytes: &[u8]) -> Result<Payload> {
    let p: Payload = serde_json::from_slice(bytes)
        .map_err(|e| anyhow::anyhow!("not a schema-{SCHEMA} gate-run payload: {e}"))?;
    if p.schema != SCHEMA {
        bail!("a gate-run payload of schema {}, not {SCHEMA}", p.schema);
    }
    let mut seen = BTreeSet::new();
    for i in &p.instances {
        if !seen.insert(i.instance_id.as_str()) {
            bail!("instance {} appears twice", i.instance_id);
        }
        if matches!(&i.selection, Selection::Ids { ids } if ids.is_empty()) {
            bail!("instance {} was narrowed to no test", i.instance_id);
        }
    }
    Ok(p)
}

fn failing(r: TestResult) -> bool {
    matches!(r, TestResult::Failed | TestResult::Timeout)
}

/// What `parent` holds of `inst` that a child may take as its own evidence: each origin payload
/// with the exact tests that passed or were skipped there. A test the parent itself inherited
/// keeps its origin, so a chain always names where a test truly ran.
fn kept(parent: &Payload, parent_digest: &str, inst: &Instance) -> Vec<Inherited> {
    let mut out: Vec<Inherited> = parent
        .inherited
        .iter()
        .filter(|i| i.instance_id == inst.instance_id)
        .cloned()
        .collect();
    let here: Vec<TestId> = inst
        .tests
        .iter()
        .filter(|t| !failing(t.result))
        .map(|t| t.id.clone())
        .collect();
    if !here.is_empty() || inst.kind == Kind::Command {
        out.push(Inherited {
            from: parent_digest.to_owned(),
            instance_id: inst.instance_id.clone(),
            tests: here,
        });
    }
    out
}

/// For a parent instance the fix leaves alone: the failed tests to re-run alone, or none, and
/// what it keeps; `None` when only a whole run can prove it again.
fn narrow(
    parent: &Payload,
    parent_digest: &str,
    p: &Instance,
) -> Option<(Vec<TestId>, Vec<Inherited>)> {
    if !p.report.complete {
        return None;
    }
    match p.kind {
        Kind::Command => {
            (p.outcome == Outcome::Passed).then(|| (Vec::new(), kept(parent, parent_digest, p)))
        }
        Kind::Tests => {
            let ids: BTreeSet<&TestId> = p.tests.iter().map(|t| &t.id).collect();
            if p.tests.is_empty() || ids.len() != p.tests.len() {
                return None;
            }
            let failed: Vec<TestId> = p
                .tests
                .iter()
                .filter(|t| failing(t.result))
                .map(|t| t.id.clone())
                .collect();
            match (p.outcome, failed.is_empty()) {
                (Outcome::Passed, true) => Some((Vec::new(), kept(parent, parent_digest, p))),
                (Outcome::Failed, false)
                    if failed
                        .iter()
                        .all(|t| NARROWABLE.contains(&t.ecosystem.as_str())) =>
                {
                    Some((failed, kept(parent, parent_digest, p)))
                }
                _ => None,
            }
        }
    }
}

/// What a fix run on top of `parent` (whose file digest is `parent_digest`) must execute for the
/// `required` plan. `affected` names the instances the verified diff maps; `changed` the input
/// parts whose value moved. A part no required instance declares moves everything: what reads it
/// is unknown.
pub fn fix_plan(
    parent: &Payload,
    parent_digest: &str,
    required: &[Required],
    affected: &BTreeSet<String>,
    changed: &BTreeSet<String>,
) -> FixPlan {
    let declared: BTreeSet<&str> = required
        .iter()
        .flat_map(|r| r.inputs.iter().map(String::as_str))
        .collect();
    let unknown = changed.iter().any(|c| !declared.contains(c.as_str()));
    let mut plan = FixPlan::default();
    for r in required {
        let moved = unknown
            || affected.contains(&r.instance_id)
            || r.inputs.iter().any(|p| changed.contains(p));
        let prior = parent.instances.iter().find(|i| {
            i.instance_id == r.instance_id
                && i.tier == r.tier
                && i.kind == r.kind
                && i.definition == r.definition
                && i.inputs == r.inputs
        });
        // An instance the parent covered only by inheritance carries that evidence on, origins
        // kept; `accept` checks it against the run it came from.
        let carried: Vec<Inherited> = parent
            .inherited
            .iter()
            .filter(|i| i.instance_id == r.instance_id)
            .cloned()
            .collect();
        if !moved && prior.is_none() && !carried.is_empty() {
            plan.inherited.extend(carried);
            continue;
        }
        match prior
            .filter(|_| !moved)
            .and_then(|p| narrow(parent, parent_digest, p))
        {
            Some((rerun, keep)) => {
                if !rerun.is_empty() {
                    plan.run
                        .insert(r.instance_id.clone(), Selection::Ids { ids: rerun });
                }
                plan.inherited.extend(keep);
            }
            None => {
                plan.run.insert(r.instance_id.clone(), Selection::Whole);
            }
        }
    }
    plan
}

/// Whether `inst` proves what `asked` selected: a whole report, the exact requested identity set
/// (no test missing, none extra), every one passed, and its command's own success.
pub fn proves(asked: &Selection, inst: &Instance) -> Result<(), String> {
    let id = &inst.instance_id;
    if !inst.report.complete {
        return Err(format!(
            "{id}: its report is not whole: {}",
            inst.report.why
        ));
    }
    if inst.outcome != Outcome::Passed {
        return Err(format!("{id}: its command ended {:?}", inst.outcome));
    }
    if &inst.selection != asked {
        return Err(format!("{id}: it ran {:?}, not {asked:?}", inst.selection));
    }
    match (inst.kind, asked) {
        (Kind::Command, Selection::Whole) => Ok(()),
        (Kind::Command, Selection::Ids { .. }) => {
            Err(format!("{id}: a command has no tests to select"))
        }
        (Kind::Tests, _) => {
            let ran: BTreeSet<&TestId> = inst.tests.iter().map(|t| &t.id).collect();
            if ran.is_empty() {
                return Err(format!("{id}: it reported no test"));
            }
            if ran.len() != inst.tests.len() {
                return Err(format!("{id}: a test is reported twice"));
            }
            if let Some(t) = inst.tests.iter().find(|t| failing(t.result)) {
                return Err(format!("{id}: {:?} {:?}", t.id, t.result));
            }
            if let Selection::Ids { ids } = asked {
                let want: BTreeSet<&TestId> = ids.iter().collect();
                if want.is_empty() || want.len() != ids.len() || want != ran {
                    return Err(format!(
                        "{id}: asked for {} test(s), ran a different set of {}",
                        want.len(),
                        ran.len()
                    ));
                }
            }
            Ok(())
        }
    }
}

/// The structured identity of a test one of gate-flakes' readers named. A test whose name cannot
/// be selected alone keeps an ecosystem no runner narrows, so it only ever re-runs whole.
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

/// One instance's tests and report verdict, from what gate-flakes' reader found in the runner's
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

/// What moved between an ancestor run and the run being accepted: the instances the verified diff
/// maps, and the input parts whose value differs.
pub struct Moved {
    pub instances: BTreeSet<String>,
    pub parts: BTreeSet<String>,
}

/// Whether the run whose payload has digest `child` covers every instance `required` names for
/// the final tree. `load` returns a payload file's bytes by digest; `moved` says what changed
/// between an ancestor payload and the child. Fails closed on a tampered or missing payload, a
/// cycle, a parent that is not what the child says, inherited evidence that does not resolve to a
/// passed result where it ran, evidence the change since then touches, or any required instance
/// whose inventory is not wholly covered. `diff_of(base, head)` recomputes a link's diff digest.
pub fn accept(
    child: &str,
    load: &dyn Fn(&str) -> Result<Vec<u8>>,
    diff_of: &dyn Fn(&str, &str) -> Result<String>,
    required: &[Required],
    moved: &dyn Fn(&Payload) -> Result<Moved>,
) -> Result<()> {
    let run = read_at(load, child)?;
    if run.verdict != Verdict::Pass {
        bail!("run {child} did not pass ({:?})", run.verdict);
    }
    let chain = ancestors(&run, Some(child), load, diff_of)?;
    covers(&run, &chain, required, moved)
}

/// The payload whose file digest is `d`, refused when its bytes hash to anything else.
fn read_at(load: &dyn Fn(&str) -> Result<Vec<u8>>, d: &str) -> Result<Payload> {
    let bytes = load(d)?;
    let got = digest(&bytes);
    if got != d {
        bail!("payload {d}: its bytes hash to {got}, so it is not the payload named");
    }
    parse(&bytes).map_err(|e| anyhow::anyhow!("payload {d}: {e}"))
}

/// Every ancestor of `run`, its parent first, each link checked; no cap, and a repeat (of `run`'s
/// own digest too, when it has one) is a cycle. Each link's diff runs from the parent's commit to
/// its child's, and its digest is recomputed, so no link can claim a smaller change than git holds.
fn ancestors(
    run: &Payload,
    own: Option<&str>,
    load: &dyn Fn(&str) -> Result<Vec<u8>>,
    diff_of: &dyn Fn(&str, &str) -> Result<String>,
) -> Result<Vec<(String, Payload)>> {
    let mut chain: Vec<(String, Payload)> = Vec::new();
    let mut at = run.parent.clone();
    let mut child_head = run.head.clone();
    while let Some(link) = at {
        if link.diff.base != link.head || link.diff.head != child_head {
            bail!(
                "the link to {} names the diff {}..{}, not {}..{child_head}",
                link.payload_digest,
                link.diff.base,
                link.diff.head,
                link.head
            );
        }
        let got = diff_of(&link.diff.base, &link.diff.head)?;
        if got != link.diff.digest {
            bail!(
                "the diff {}..{} hashes to {got}, not the {} its link records",
                link.diff.base,
                link.diff.head,
                link.diff.digest
            );
        }
        if own == Some(link.payload_digest.as_str())
            || chain.iter().any(|(d, _)| *d == link.payload_digest)
        {
            bail!("the chain returns to {}", link.payload_digest);
        }
        let parent = read_at(load, &link.payload_digest)?;
        if parent.tree != link.tree || parent.head != link.head {
            bail!(
                "payload {} is tree {} at {}, not the tree {} at {} its child names",
                link.payload_digest,
                parent.tree,
                parent.head,
                link.tree,
                link.head
            );
        }
        at = parent.parent.clone();
        child_head = parent.head.clone();
        chain.push((link.payload_digest, parent));
    }
    Ok(chain)
}

/// Whether `run`, with its checked `chain` of ancestors, covers every required instance: what it
/// ran proves its selection, each inherited result resolves to a passed one where it ran and
/// untouched since, and each instance's inventory (its nearest whole run's) is wholly covered.
fn covers(
    run: &Payload,
    chain: &[(String, Payload)],
    required: &[Required],
    moved: &dyn Fn(&Payload) -> Result<Moved>,
) -> Result<()> {
    let declared: BTreeSet<&str> = required
        .iter()
        .flat_map(|r| r.inputs.iter().map(String::as_str))
        .collect();
    let same = |i: &Instance, r: &Required| {
        i.tier == r.tier && i.kind == r.kind && i.definition == r.definition && i.inputs == r.inputs
    };
    for r in required {
        let id = &r.instance_id;
        let mut covered: BTreeSet<TestId> = BTreeSet::new();
        let mut command_ok = false;
        let ran = run.instances.iter().find(|i| &i.instance_id == id);
        if let Some(i) = ran {
            if !same(i, r) {
                bail!("{id}: it ran under another definition than the plan requires");
            }
            proves(&i.selection, i).map_err(|e| anyhow::anyhow!(e))?;
            covered.extend(i.tests.iter().map(|t| t.id.clone()));
            command_ok = i.kind == Kind::Command;
        }
        for e in run.inherited.iter().filter(|e| &e.instance_id == id) {
            let Some((_, origin)) = chain.iter().find(|(d, _)| *d == e.from) else {
                bail!(
                    "{id}: inherited from {}, which is no ancestor of this run",
                    e.from
                );
            };
            let Some(oi) = origin.instances.iter().find(|i| &i.instance_id == id) else {
                bail!("{id}: {} never ran it", e.from);
            };
            if !same(oi, r) || !oi.report.complete {
                bail!(
                    "{id}: in {} it ran under another definition, or its report is not whole",
                    e.from
                );
            }
            let m = moved(origin)?;
            if m.instances.contains(id)
                || r.inputs.iter().any(|p| m.parts.contains(p))
                || m.parts.iter().any(|p| !declared.contains(p.as_str()))
            {
                bail!(
                    "{id}: the change since {} touches it, so its evidence there is stale",
                    e.from
                );
            }
            match r.kind {
                Kind::Command => {
                    if oi.outcome != Outcome::Passed || !e.tests.is_empty() {
                        bail!("{id}: {} holds no passed command to inherit", e.from);
                    }
                    command_ok = true;
                }
                Kind::Tests => {
                    if e.tests.is_empty() {
                        bail!("{id}: an inherited entry from {} names no test", e.from);
                    }
                    for t in &e.tests {
                        let passed = oi.tests.iter().any(|o| {
                            &o.id == t
                                && matches!(o.result, TestResult::Passed | TestResult::Skipped)
                        });
                        if !passed {
                            bail!("{id}: {t:?} did not pass in {}", e.from);
                        }
                        if !covered.insert(t.clone()) {
                            bail!("{id}: {t:?} is covered twice");
                        }
                    }
                }
            }
        }
        match r.kind {
            Kind::Command if !command_ok => bail!("{id}: no passed run of it covers this tree"),
            Kind::Command => {}
            Kind::Tests => {
                // The inventory is the nearest whole run's: the child's own, else an ancestor's.
                let inventory: BTreeSet<TestId> = std::iter::once(run)
                    .chain(chain.iter().map(|(_, p)| p))
                    .find_map(|p| {
                        p.instances
                            .iter()
                            .find(|i| &i.instance_id == id && i.selection == Selection::Whole)
                    })
                    .map(|i| i.tests.iter().map(|t| t.id.clone()).collect())
                    .unwrap_or_default();
                if inventory.is_empty() || covered != inventory {
                    bail!(
                        "{id}: {} of the {} tests its last whole run holds are covered",
                        covered.intersection(&inventory).count(),
                        inventory.len()
                    );
                }
            }
        }
    }
    Ok(())
}

// ------------------------------------------------------------------------- the command line

/// Where payloads live: beside the gate stamps in the git common dir, one file per digest.
pub const RUN_DIR: &str = "hylla-gate-runs";

fn store(root: &Path) -> Result<PathBuf> {
    Ok(gate_stamp::dir(root)?.with_file_name(RUN_DIR))
}

fn is_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn loader(dir: PathBuf) -> impl Fn(&str) -> Result<Vec<u8>> {
    move |d: &str| {
        if !is_digest(d) {
            bail!("`{d}` is not a payload digest");
        }
        let path = dir.join(format!("{d}.json"));
        std::fs::read(&path).with_context(|| format!("reading {}", path.display()))
    }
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

// ------------------------------------------------------------------------- pruning

/// The commits a record may still serve, and their trees: every ref's commit (branches, remote
/// branches, tags) and every worktree's HEAD. A lane's newest run, main's tip and a pull request's
/// `land/` head are all among them.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Roots {
    pub heads: BTreeSet<String>,
    pub trees: BTreeSet<String>,
}

/// What a prune removes, by file name in each store, and what it keeps unread, with why.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PrunePlan {
    pub runs: Vec<String>,
    pub stamps: Vec<String>,
    pub unreadable: Vec<(String, String)>,
}

/// `runs` maps each payload file name to its bytes; `stamps` each stamp file name to the heads its
/// passes name, or why it could not be read. A payload is kept when a root names its commit or
/// tree, or when a kept payload reaches it through its parents, with no cap: `accept` walks the
/// whole chain. One payload that cannot be read hides which chains run through it, so then no
/// payload is removed. A stamp is kept when a root names its tree or one of its passes' commits.
pub fn prune_plan(
    runs: &BTreeMap<String, Vec<u8>>,
    stamps: &BTreeMap<String, Result<Vec<String>, String>>,
    roots: &Roots,
) -> PrunePlan {
    let mut plan = PrunePlan::default();
    let mut read: BTreeMap<String, Payload> = BTreeMap::new();
    for (name, bytes) in runs {
        let d = name.strip_suffix(".json").filter(|d| is_digest(d));
        match d.map(|d| read_at(&|_| Ok(bytes.clone()), d)) {
            Some(Ok(p)) => {
                read.insert(name.clone(), p);
            }
            Some(Err(e)) => plan.unreadable.push((name.clone(), format!("{e:#}"))),
            None => plan
                .unreadable
                .push((name.clone(), "not named <payload digest>.json".to_owned())),
        }
    }
    if read.len() == runs.len() {
        let mut keep: BTreeSet<String> = BTreeSet::new();
        let mut todo: Vec<String> = read
            .iter()
            .filter(|(_, p)| roots.heads.contains(&p.head) || roots.trees.contains(&p.tree))
            .map(|(n, _)| n.clone())
            .collect();
        while let Some(n) = todo.pop() {
            if !keep.insert(n.clone()) {
                continue;
            }
            if let Some(link) = read.get(&n).and_then(|p| p.parent.as_ref()) {
                todo.push(format!("{}.json", link.payload_digest));
            }
        }
        plan.runs = read.into_keys().filter(|n| !keep.contains(n)).collect();
    }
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
/// HEAD or a `work/*` lane reaches that main does not. A lane's gate may fail on a commit the
/// builder then builds on: that run is the parent its fix run needs, though no ref names it.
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

/// `cargo xtask gate-run prune`: removes the payloads and stamps no live commit can reach, printing
/// each path. The stores are listed before the roots are read, so a record written meanwhile is
/// never judged against roots older than its commit.
fn prune(root: &Path, dry_run: bool) -> Result<()> {
    let runs_dir = store(root)?;
    let stamps_dir = gate_stamp::dir(root)?;
    let mut runs = BTreeMap::new();
    for n in names_in(&runs_dir)? {
        if let Some(bytes) = read_present(&runs_dir.join(&n))? {
            runs.insert(n, bytes);
        }
    }
    let mut stamps = BTreeMap::new();
    for n in names_in(&stamps_dir)? {
        if let Some(heads) = stamp_heads(root, &stamps_dir, &n) {
            stamps.insert(n, heads);
        }
    }
    let plan = prune_plan(&runs, &stamps, &roots(root)?);
    let verb = if dry_run { "would remove" } else { "removed" };
    for (dir, names) in [(&runs_dir, &plan.runs), (&stamps_dir, &plan.stamps)] {
        for n in names {
            println!("{}", remove_said(&dir.join(n), dry_run)?);
        }
    }
    for (n, why) in &plan.unreadable {
        println!("gate-run prune: kept {n}, unread: {why}");
    }
    println!(
        "gate-run prune: {verb} {} payload(s) and {} stamp(s); kept {} unread",
        plan.runs.len(),
        plan.stamps.len(),
        plan.unreadable.len()
    );
    Ok(())
}

/// One test step's tests and report verdict. gate-flakes writes it into the run's flake dir
/// before it removes a clean step's reports, so the payload can name every test that ran.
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

/// The inventory a step wrote, `None` when it wrote none; one that does not parse is an error.
fn read_inventory(run: &Path, suite: &str) -> Result<Option<StepInventory>> {
    let path = inventory_path(run, suite);
    match std::fs::read(&path) {
        Ok(b) => serde_json::from_slice(&b)
            .with_context(|| format!("{} is not a step inventory", path.display()))
            .map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// The steps whose inventories make up `tier`'s: the app's real-programs run is a step of its own
/// inside the vitest-app tier.
fn tier_steps(tier: &str) -> Vec<&str> {
    use crate::gate_flakes::Suite;
    if tier == Suite::VitestApp.name() {
        vec![tier, Suite::VitestRealPrograms.name()]
    } else {
        vec![tier]
    }
}

/// `tier`'s inventory, from every step of it that wrote one ([`tier_steps`]): `None` when none
/// did. Several are one inventory, whole only when each is, its digest over each step's digest.
fn read_tier_inventory(run: &Path, tier: &str) -> Result<Option<StepInventory>> {
    let mut found = Vec::new();
    for s in tier_steps(tier) {
        if let Some(inv) = read_inventory(run, s)? {
            found.push(inv);
        }
    }
    if found.len() <= 1 {
        return Ok(found.pop());
    }
    let why: Vec<String> = found
        .iter()
        .filter(|i| !i.report.complete)
        .map(|i| format!("{}: {}", i.suite, i.report.why))
        .collect();
    let digests: String = found
        .iter()
        .map(|i| format!("{} {}\n", i.suite, i.report.digest))
        .collect();
    let evidence: Vec<&str> = found
        .iter()
        .map(|i| i.report.evidence.as_str())
        .filter(|e| !e.is_empty())
        .collect();
    Ok(Some(StepInventory {
        suite: tier.to_owned(),
        tests: found.iter().flat_map(|i| i.tests.iter().cloned()).collect(),
        report: Report {
            complete: why.is_empty(),
            why: why.join("; "),
            digest: digest(digests.as_bytes()),
            evidence: evidence.join(" "),
        },
    }))
}

/// What a gate run observed of one tier it ran: its step's exit, and for a test tier the
/// inventory its step wrote.
pub struct Observed {
    pub tier: String,
    pub passed: bool,
    pub inventory: Option<StepInventory>,
}

/// The run being recorded, as xtask itself read it.
pub struct Here {
    pub run_id: String,
    pub tree: String,
    pub head: String,
    pub gate: String,
    pub inputs: BTreeMap<String, String>,
}

/// The payload for a run that executed `observed`, on top of `parent` (its digest, payload and
/// the diff since it) when it is a fix run. Each instance it ran is recorded whole, as run; the
/// rest of the plan it takes from the parent only as `fix_plan` allows. The verdict is `pass` only
/// when `covers` holds for the plan, `fail` when a step failed, and `incomplete` otherwise, with
/// the reason.
pub fn build(
    here: Here,
    required: &[Required],
    observed: &[Observed],
    parent: Option<(&str, &Payload, Diff)>,
    load: &dyn Fn(&str) -> Result<Vec<u8>>,
    diff_of: &dyn Fn(&str, &str) -> Result<String>,
    moved: &dyn Fn(&Payload) -> Result<Moved>,
) -> Result<(Payload, String)> {
    let mut instances = Vec::new();
    for o in observed {
        let Some(r) = required.iter().find(|r| r.instance_id == o.tier) else {
            bail!(
                "{} ran, but the plan for this tree does not require it",
                o.tier
            );
        };
        if instances.iter().any(|i: &Instance| i.instance_id == o.tier) {
            bail!("{} is named twice", o.tier);
        }
        let (tests, report) = match (r.kind, &o.inventory) {
            (Kind::Tests, Some(inv)) => (inv.tests.clone(), inv.report.clone()),
            (Kind::Tests, None) => (
                Vec::new(),
                Report {
                    complete: false,
                    why: "its step wrote no inventory".to_owned(),
                    digest: String::new(),
                    evidence: String::new(),
                },
            ),
            (Kind::Command, Some(_)) => bail!("{}: a command tier with a test inventory", o.tier),
            (Kind::Command, None) => (
                Vec::new(),
                Report {
                    complete: true,
                    why: String::new(),
                    digest: String::new(),
                    evidence: String::new(),
                },
            ),
        };
        instances.push(Instance {
            instance_id: r.instance_id.clone(),
            tier: r.tier.clone(),
            kind: r.kind,
            definition: r.definition.clone(),
            inputs: r.inputs.clone(),
            selection: Selection::Whole,
            outcome: if o.passed {
                Outcome::Passed
            } else {
                Outcome::Failed
            },
            report,
            tests,
        });
    }
    let (link, inherited) = match parent {
        None => (None, Vec::new()),
        Some((d, p, diff)) => {
            let m = moved(p)?;
            let plan = fix_plan(p, d, required, &m.instances, &m.parts);
            let inherited = plan
                .inherited
                .into_iter()
                .filter(|e| !instances.iter().any(|i| i.instance_id == e.instance_id))
                .collect();
            let link = Parent {
                payload_digest: d.to_owned(),
                tree: p.tree.clone(),
                head: p.head.clone(),
                diff,
                inputs_changed: m.parts.into_iter().collect(),
            };
            (Some(link), inherited)
        }
    };
    let plan_text: String = required
        .iter()
        .map(|r| {
            format!(
                "{} {} {:?} {} {}\n",
                r.instance_id,
                r.tier,
                r.kind,
                r.definition,
                r.inputs.join(",")
            )
        })
        .collect();
    let mut payload = Payload {
        schema: SCHEMA,
        run_id: here.run_id,
        tree: here.tree,
        head: here.head,
        gate: here.gate,
        plan_digest: digest(plan_text.as_bytes()),
        inputs: here.inputs,
        instances,
        parent: link,
        inherited,
        verdict: Verdict::Incomplete,
    };
    let (verdict, why) = if let Some(i) = payload
        .instances
        .iter()
        .find(|i| i.outcome != Outcome::Passed)
    {
        (Verdict::Fail, format!("{} failed", i.instance_id))
    } else {
        match ancestors(&payload, None, load, diff_of)
            .and_then(|chain| covers(&payload, &chain, required, moved))
        {
            Ok(()) => (Verdict::Pass, String::new()),
            Err(e) => (Verdict::Incomplete, format!("{e:#}")),
        }
    };
    payload.verdict = verdict;
    Ok((payload, why))
}

/// The input parts every tier reads. Each tier names the parts it reads; any part no tier
/// declares invalidates everything (`fix_plan`, `covers`).
const RUST: &[&str] = &["rust", "cargo-lock", "config", "env"];
const FRONT: &[&str] = &["node", "pnpm-lock", "config", "env"];
const ALL_PARTS: &[&str] = &[
    "rust",
    "node",
    "python",
    "cargo-lock",
    "pnpm-lock",
    "config",
    "env",
];

fn parts_of(t: Tier) -> Vec<String> {
    let parts: &[&str] = match t {
        Tier::FrontendStatic | Tier::VitestApp | Tier::VitestMobile => FRONT,
        Tier::OwnedPins
        | Tier::Clippy
        | Tier::Discovery
        | Tier::Tests
        | Tier::GateTests
        | Tier::Doctests
        | Tier::Coverage
        | Tier::FeatureChecks
        | Tier::Foundation
        | Tier::TauriClippy
        | Tier::TauriTest
        | Tier::MobileClippy
        | Tier::MobileTest => RUST,
        // Lint also runs Python guard suites; these tiers read Rust and front-end inputs.
        Tier::Lint | Tier::RealApp | Tier::E2e | Tier::TreeLeaks => ALL_PARTS,
    };
    parts.iter().map(|p| (*p).to_owned()).collect()
}

/// The tiers whose evidence is the runner's per-test report in the run's flake dir; every other
/// tier proves itself by its step's own success.
fn kind_of(t: Tier) -> Kind {
    match t {
        Tier::VitestApp | Tier::VitestMobile | Tier::E2e | Tier::RealApp => Kind::Tests,
        _ => Kind::Command,
    }
}

/// A tool's version as it runs in the checkout at `root`.
fn tool(root: &Path, program: &str, args: &[&str]) -> String {
    match std::process::Command::new(program)
        .args(args)
        .current_dir(root)
        .output()
    {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_owned(),
        Ok(o) => format!("{program} exited {}", o.status),
        Err(e) => format!("{program} missing: {e}"),
    }
}

/// The version of the CPython the lint steps run: the same interpreter
/// ([`crate::pinned_python`]), so the digest names what ran. With none found it is one fixed
/// marker, so the digest never holds the refusal's list of places.
fn python_version(root: &Path) -> String {
    match crate::pinned_python::pinned(root) {
        Ok(found) => tool(root, &found.program.to_string_lossy(), &["-V"]),
        Err(_) => "no pinned CPython".to_owned(),
    }
}

fn file_digest(root: &Path, rel: &str) -> String {
    std::fs::read(root.join(rel)).map_or_else(|e| format!("missing: {e}"), |b| digest(&b))
}

/// What this machine and tree feed every tier, part by part, as digests of what was read.
fn inputs(root: &Path) -> BTreeMap<String, String> {
    let rust = format!(
        "{}\n{}",
        tool(root, "rustc", &["-vV"]),
        tool(root, "cargo", &["-V"])
    );
    // pnpm's version is the `packageManager` pin, read from the file: running a pinned pnpm in
    // the checkout writes a root lockfile into the tree being described.
    let node = format!(
        "{}\npackage.json {}",
        tool(root, "node", &["-v"]),
        file_digest(root, "package.json")
    );
    let config = [
        ".config/nextest.toml",
        "app/playwright.config.ts",
        "app/vitest.config.ts",
        "docs/constitution/gate.md",
    ]
    .iter()
    .map(|f| format!("{f} {}", file_digest(root, f)))
    .collect::<Vec<_>>()
    .join("\n");
    let env: Vec<String> = [
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_BUILD_TARGET",
        "CARGO_PROFILE_TEST_DEBUG",
        "CARGO_INCREMENTAL",
        "NEXTEST_PROFILE",
        "CI",
        "XTASK_CI_E2E_SHARD",
    ]
    .iter()
    .map(|k| format!("{k}={:?}", std::env::var(k).ok()))
    .collect();
    BTreeMap::from([
        ("rust".to_owned(), digest(rust.as_bytes())),
        ("node".to_owned(), digest(node.as_bytes())),
        ("python".to_owned(), digest(python_version(root).as_bytes())),
        ("cargo-lock".to_owned(), file_digest(root, "Cargo.lock")),
        (
            "pnpm-lock".to_owned(),
            file_digest(root, "app/pnpm-lock.yaml"),
        ),
        ("config".to_owned(), digest(config.as_bytes())),
        ("env".to_owned(), digest(env.join("\n").as_bytes())),
    ])
}

/// The commit the plan compares against: HEAD's merge-base with `base`, the rev the gate itself
/// planned against (`GATE_BASE`), else with the upstream or `origin/main`, as `gate-plan` does.
fn merge_base(root: &Path, base: Option<&str>) -> Result<String> {
    match base {
        Some(rev) => ci_job::git(root, &["merge-base", "HEAD", rev])?
            .with_context(|| format!("gate-run: no merge-base between HEAD and {rev}")),
        None => ci_job::local_base(root)?.map(|(_, mb)| mb).context(
            "gate-run: no --base, and neither an upstream nor origin/main to plan against",
        ),
    }
}

/// Every instance the plan for this tree requires of the local gate: each tier it runs here,
/// defined by its name, its scope (environment aside: that is the `env` part) and the recipe.
fn required(
    root: &Path,
    pkgs: &gate_map::Packages,
    heavy: &BTreeSet<Tier>,
    base: Option<&str>,
) -> Result<Vec<Required>> {
    let mb = merge_base(root, base)?;
    let (_, _, plan) = gate_map::plan_since(root, pkgs, Some(&mb), gate_map::Target::Local)?;
    let mut scope = gate_map::stamp_scope(pkgs, &plan, &mb);
    if let Some(o) = scope.as_object_mut() {
        o.remove("environment");
    }
    let recipe = file_digest(root, "docs/constitution/gate.md");
    Ok(gate_map::local_decisions(&plan, heavy, None)
        .into_iter()
        .filter(|(_, r)| r.is_ok())
        .map(|(t, _)| Required {
            instance_id: t.name().to_owned(),
            tier: t.name().to_owned(),
            kind: kind_of(t),
            definition: digest(
                serde_json::json!({"tier": t.name(), "scope": scope, "recipe": recipe})
                    .to_string()
                    .as_bytes(),
            ),
            inputs: parts_of(t),
        })
        .collect())
}

/// What moved between `origin` and the run being judged (at commit `head`, with `inputs`): every
/// instance the map selects for the diff between the two commits, and each input part whose
/// recorded value differs.
fn moved_between(
    root: &Path,
    pkgs: &gate_map::Packages,
    origin: &Payload,
    head: &str,
    inputs: &BTreeMap<String, String>,
) -> Result<Moved> {
    let changed = ci_job::changed_files(root, &[&origin.head, head])?;
    let delta = gate_map::delta_for(root, &origin.head, pkgs, &changed);
    let plan = gate_map::plan_with(
        pkgs,
        &changed,
        gate_map::READS,
        &delta,
        None,
        gate_map::Target::Local,
    );
    let instances = if plan.everything.is_some() {
        Tier::ALL.iter().map(|t| t.name().to_owned()).collect()
    } else {
        plan.decisions
            .iter()
            .filter(|(_, r)| r.is_ok())
            .map(|(t, _)| t.name().to_owned())
            .collect()
    };
    Ok(Moved {
        instances,
        parts: parts_moved(&origin.inputs, inputs),
    })
}

/// Each input part whose value differs, a part only one side records included.
fn parts_moved(a: &BTreeMap<String, String>, b: &BTreeMap<String, String>) -> BTreeSet<String> {
    a.keys()
        .chain(b.keys())
        .filter(|k| a.get(*k) != b.get(*k))
        .cloned()
        .collect()
}

/// sha256 of `git diff --raw -z <base> <head>`: the change a link claims, as git holds it.
fn diff_digest(root: &Path, base: &str, head: &str) -> Result<String> {
    let raw = ci_job::git(root, &["diff", "--raw", "-z", "--no-renames", base, head])?
        .with_context(|| format!("`git diff {base} {head}` failed"))?;
    Ok(digest(raw.as_bytes()))
}

const USAGE: &str = "usage: cargo xtask gate-run record --run <flake dir> --gate <GATE_NAME> \
     --tree <tree id> --passed <tier,...> --failed <tier,...> [--after <payload digest>] \
     [--heavy <tier,...|all>] [--base <rev>] | fix-plan --after <payload digest> \
     [--heavy <tier,...|all>] [--base <rev>] | accept --run <payload digest> [--base <rev>] \
     [--heavy <tier,...|all>] [--head <commit>] | prune [--dry-run]; \
     --base names the rev the gate planned against (GATE_BASE), as `gate-plan --base` does";

/// The checkout as every verb reads it: its clean tree, HEAD, the packages, and the plan.
struct Checkout {
    tree: String,
    head: String,
    pkgs: gate_map::Packages,
    required: Vec<Required>,
    inputs: BTreeMap<String, String>,
}

/// Everything is read first and the tree checked clean last, so a read that writes into the
/// checkout is refused rather than recorded as this tree.
fn checkout(root: &Path, heavy: &BTreeSet<Tier>, base: Option<&str>) -> Result<Checkout> {
    let inputs = inputs(root);
    let pkgs = gate_map::Packages::load(root)?;
    let required = required(root, &pkgs, heavy, base)?;
    let head = ci_job::git(root, &["rev-parse", "HEAD"])?.context("`git rev-parse HEAD` failed")?;
    let tree = match gate_stamp::clean_tree(root)? {
        Ok(t) => t,
        Err(why) => bail!("gate-run: {why}; no payload describes a tree with changes"),
    };
    Ok(Checkout {
        tree,
        head,
        pkgs,
        required,
        inputs,
    })
}

/// `accept --head`: the run must be of the commit being landed, not only of a commit with its
/// tree, as the stamp's own check holds a PASS to its exact head.
fn same_head(d: &str, run_head: &str, want: Option<&str>) -> Result<()> {
    match want {
        Some(h) if h != run_head => {
            bail!("gate-run accept: run {d} ran on {run_head}, not on the head {h} it must cover")
        }
        _ => Ok(()),
    }
}

fn tiers(list: &str) -> Vec<String> {
    list.split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect()
}

/// `cargo xtask gate-run`.
pub fn run(root: &Path, args: &[String]) -> Result<()> {
    let (verb, rest) = args.split_first().context(USAGE)?;
    if verb == "prune" {
        return match rest {
            [] => prune(root, false),
            [d] if d == "--dry-run" => prune(root, true),
            _ => bail!("gate-run prune: takes only --dry-run\n{USAGE}"),
        };
    }
    let mut flags: BTreeMap<&str, &str> = BTreeMap::new();
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        let allowed: &[&str] = match verb.as_str() {
            "record" => &[
                "--run", "--gate", "--tree", "--passed", "--failed", "--after", "--heavy", "--base",
            ],
            "fix-plan" => &["--after", "--heavy", "--base"],
            "accept" => &["--run", "--base", "--heavy", "--head"],
            other => bail!("gate-run: no verb '{other}'\n{USAGE}"),
        };
        if !allowed.contains(&a.as_str()) {
            bail!("gate-run {verb}: unexpected argument '{a}'\n{USAGE}");
        }
        let v = it
            .next()
            .with_context(|| format!("gate-run {verb}: {a} needs a value\n{USAGE}"))?;
        if flags.insert(a.as_str(), v.as_str()).is_some() {
            bail!("gate-run {verb}: {a} is given twice");
        }
    }
    let need = |k: &str| {
        flags
            .get(k)
            .copied()
            .with_context(|| format!("gate-run {verb}: {k} is required\n{USAGE}"))
    };
    let heavy = match flags.get("--heavy") {
        Some(h) => gate_map::parse_heavy(h)?,
        None => BTreeSet::new(),
    };
    let base = flags.get("--base").copied();
    let dir = store(root)?;
    let load = loader(dir.clone());
    let diff_of = |b: &str, h: &str| diff_digest(root, b, h);
    match verb.as_str() {
        "record" => {
            let flake_dir = PathBuf::from(need("--run")?);
            let gate = need("--gate")?;
            if gate.is_empty() {
                bail!("gate-run record: --gate names no gate (GATE_NAME)");
            }
            let started = need("--tree")?;
            let passed = tiers(need("--passed")?);
            let failed = tiers(need("--failed")?);
            let c = checkout(root, &heavy, base)?;
            if started != c.tree {
                bail!(
                    "gate-run record: the tree moved while the gate ran ({started} at the start, \
                     {} now); its tests read bytes no single tree id names",
                    c.tree
                );
            }
            let mut observed = Vec::new();
            for (list, ok) in [(&passed, true), (&failed, false)] {
                for t in list {
                    let kind = c
                        .required
                        .iter()
                        .find(|r| &r.instance_id == t)
                        .map(|r| r.kind);
                    observed.push(Observed {
                        tier: t.clone(),
                        passed: ok,
                        inventory: match kind {
                            Some(Kind::Tests) => read_tier_inventory(&flake_dir, t)?,
                            _ => None,
                        },
                    });
                }
            }
            let parent = match flags.get("--after") {
                Some(d) => {
                    let p = read_at(&load, d)?;
                    let diff = Diff {
                        base: p.head.clone(),
                        head: c.head.clone(),
                        digest: diff_digest(root, &p.head, &c.head)?,
                    };
                    Some((*d, p, diff))
                }
                None => None,
            };
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let here = Here {
                run_id: format!("{now}-{}", std::process::id()),
                tree: c.tree.clone(),
                head: c.head.clone(),
                gate: gate.to_owned(),
                inputs: c.inputs.clone(),
            };
            let moved = |o: &Payload| moved_between(root, &c.pkgs, o, &c.head, &c.inputs);
            let (payload, why) = build(
                here,
                &c.required,
                &observed,
                parent.as_ref().map(|(d, p, diff)| (*d, p, diff.clone())),
                &load,
                &diff_of,
                &moved,
            )?;
            let mut bytes = serde_json::to_vec_pretty(&payload)?;
            bytes.push(b'\n');
            let d = digest(&bytes);
            write_atomic(&dir.join(format!("{d}.json")), &bytes)?;
            let verdict = match payload.verdict {
                Verdict::Pass => "pass",
                Verdict::Fail => "fail",
                Verdict::Incomplete => "incomplete",
            };
            println!(
                "gate-run: recorded {} instance(s) and {} inherited, verdict {verdict}{}",
                payload.instances.len(),
                payload.inherited.len(),
                if why.is_empty() {
                    String::new()
                } else {
                    format!(": {why}")
                }
            );
            println!("GATE_RUN={d}");
            println!("GATE_RUN_VERDICT={verdict}");
            Ok(())
        }
        "fix-plan" => {
            let d = need("--after")?;
            let c = checkout(root, &heavy, base)?;
            let p = read_at(&load, d)?;
            let m = moved_between(root, &c.pkgs, &p, &c.head, &c.inputs)?;
            let plan = fix_plan(&p, d, &c.required, &m.instances, &m.parts);
            for (id, sel) in &plan.run {
                match sel {
                    Selection::Whole => println!("gate-run: {id}: run whole"),
                    Selection::Ids { ids } => {
                        println!("gate-run: {id}: re-run {} test(s) alone", ids.len());
                        for t in ids {
                            println!(
                                "gate-run:   {} {} {} {}",
                                t.ecosystem, t.project, t.unit, t.name
                            );
                        }
                    }
                }
            }
            for e in &plan.inherited {
                println!(
                    "gate-run: {}: {} kept from {}",
                    e.instance_id,
                    if e.tests.is_empty() {
                        "its passed command".to_owned()
                    } else {
                        format!("{} passed test(s)", e.tests.len())
                    },
                    e.from
                );
            }
            let names: Vec<&str> = plan.run.keys().map(String::as_str).collect();
            println!("GATE_RUN_TIERS={}", names.join(","));
            Ok(())
        }
        "accept" => {
            let d = need("--run")?;
            let c = checkout(root, &heavy, base)?;
            let run = read_at(&load, d)?;
            if run.tree != c.tree {
                bail!(
                    "gate-run accept: run {d} is of tree {}, not this checkout's {}",
                    run.tree,
                    c.tree
                );
            }
            same_head(d, &run.head, flags.get("--head").copied())?;
            let moved = |o: &Payload| moved_between(root, &c.pkgs, o, &run.head, &run.inputs);
            accept(d, &load, &diff_of, &c.required, &moved)?;
            println!(
                "gate-run: run {d} and its {} ancestor(s) cover the plan for tree {}",
                ancestors(&run, Some(d), &load, &diff_of)?.len(),
                c.tree
            );
            println!("GATE_RUN_ACCEPT: PASS");
            Ok(())
        }
        other => bail!("gate-run: no verb '{other}'\n{USAGE}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tid(name: &str) -> TestId {
        TestId {
            ecosystem: "nextest".into(),
            project: "xtask".into(),
            unit: "xtask::bin".into(),
            name: name.into(),
            param: String::new(),
        }
    }

    fn rec(name: &str, result: TestResult) -> TestRecord {
        TestRecord {
            id: tid(name),
            result,
        }
    }

    fn report(complete: bool) -> Report {
        Report {
            complete,
            why: String::new(),
            digest: "d".into(),
            evidence: "e".into(),
        }
    }

    fn tests_instance(id: &str, tests: Vec<TestRecord>, outcome: Outcome) -> Instance {
        Instance {
            instance_id: id.into(),
            tier: id.into(),
            kind: Kind::Tests,
            definition: format!("def-{id}"),
            inputs: vec!["toolchain".into(), "lock".into()],
            selection: Selection::Whole,
            outcome,
            report: report(true),
            tests,
        }
    }

    fn command_instance(id: &str, outcome: Outcome) -> Instance {
        Instance {
            instance_id: id.into(),
            tier: id.into(),
            kind: Kind::Command,
            definition: format!("def-{id}"),
            inputs: vec!["toolchain".into()],
            selection: Selection::Whole,
            outcome,
            report: report(true),
            tests: Vec::new(),
        }
    }

    fn required_of(i: &Instance) -> Required {
        Required {
            instance_id: i.instance_id.clone(),
            tier: i.tier.clone(),
            kind: i.kind,
            definition: i.definition.clone(),
            inputs: i.inputs.clone(),
        }
    }

    fn payload(instances: Vec<Instance>) -> Payload {
        Payload {
            schema: SCHEMA,
            run_id: "r1".into(),
            tree: "t1".into(),
            head: "h1".into(),
            gate: "g".into(),
            plan_digest: "p".into(),
            inputs: BTreeMap::from([
                ("toolchain".into(), "a".into()),
                ("lock".into(), "b".into()),
            ]),
            instances,
            parent: None,
            inherited: Vec::new(),
            verdict: Verdict::Fail,
        }
    }

    /// 99 passes and one failure in a tier the fix does not touch.
    fn ninety_nine_and_one() -> Payload {
        let mut tests: Vec<TestRecord> = (0..99)
            .map(|n| rec(&format!("p{n:02}"), TestResult::Passed))
            .collect();
        tests.push(rec("broken", TestResult::Failed));
        payload(vec![
            tests_instance("tests", tests, Outcome::Failed),
            command_instance("lint", Outcome::Passed),
        ])
    }

    fn none() -> BTreeSet<String> {
        BTreeSet::new()
    }

    #[test]
    fn an_untouched_failed_tier_reruns_only_its_failure_and_keeps_its_99_passes() {
        let parent = ninety_nine_and_one();
        let required: Vec<Required> = parent.instances.iter().map(required_of).collect();
        let plan = fix_plan(&parent, "D1", &required, &none(), &none());
        assert_eq!(
            plan.run,
            BTreeMap::from([(
                "tests".to_owned(),
                Selection::Ids {
                    ids: vec![tid("broken")]
                }
            )])
        );
        let tests = plan
            .inherited
            .iter()
            .find(|i| i.instance_id == "tests")
            .expect("the 99 passes are inherited");
        assert_eq!(tests.from, "D1");
        assert_eq!(tests.tests.len(), 99);
        assert!(!tests.tests.contains(&tid("broken")));
        let lint = plan
            .inherited
            .iter()
            .find(|i| i.instance_id == "lint")
            .expect("the passed command is inherited");
        assert!(lint.tests.is_empty());
    }

    #[test]
    fn a_tier_the_diff_maps_reruns_whole() {
        let parent = ninety_nine_and_one();
        let required: Vec<Required> = parent.instances.iter().map(required_of).collect();
        let plan = fix_plan(
            &parent,
            "D1",
            &required,
            &BTreeSet::from(["tests".to_owned()]),
            &none(),
        );
        assert_eq!(plan.run.get("tests"), Some(&Selection::Whole));
        assert!(plan.inherited.iter().all(|i| i.instance_id != "tests"));
    }

    #[test]
    fn missing_or_partial_positive_evidence_is_never_inherited() {
        let mut parent = ninety_nine_and_one();
        parent.instances[0].report.complete = false;
        let required: Vec<Required> = parent.instances.iter().map(required_of).collect();
        let plan = fix_plan(&parent, "D1", &required, &none(), &none());
        assert_eq!(
            plan.run.get("tests"),
            Some(&Selection::Whole),
            "incomplete report"
        );
        // An instance the parent never ran, or ran under another definition, runs whole.
        let mut more = required.clone();
        more.push(Required {
            instance_id: "e2e".into(),
            tier: "e2e".into(),
            kind: Kind::Tests,
            definition: "def-e2e".into(),
            inputs: vec![],
        });
        more[1].definition = "a-new-lint".into();
        let plan = fix_plan(&ninety_nine_and_one(), "D1", &more, &none(), &none());
        assert_eq!(plan.run.get("e2e"), Some(&Selection::Whole), "never ran");
        assert_eq!(
            plan.run.get("lint"),
            Some(&Selection::Whole),
            "another definition"
        );
    }

    #[test]
    fn skipped_unreached_and_uncertain_work_is_never_inherited() {
        for outcome in [
            Outcome::Skipped,
            Outcome::NotReached,
            Outcome::Uncertain,
            Outcome::ReportFailed,
            Outcome::TimedOut,
        ] {
            let parent = payload(vec![
                command_instance("lint", outcome),
                tests_instance("tests", vec![rec("a", TestResult::Passed)], outcome),
            ]);
            let required: Vec<Required> = parent.instances.iter().map(required_of).collect();
            let plan = fix_plan(&parent, "D1", &required, &none(), &none());
            assert_eq!(plan.run.get("lint"), Some(&Selection::Whole), "{outcome:?}");
            assert_eq!(
                plan.run.get("tests"),
                Some(&Selection::Whole),
                "{outcome:?}"
            );
            assert!(plan.inherited.is_empty(), "{outcome:?}");
        }
    }

    #[test]
    fn a_changed_input_part_reruns_what_depends_on_it_and_an_unknown_part_reruns_all() {
        let parent = ninety_nine_and_one();
        let required: Vec<Required> = parent.instances.iter().map(required_of).collect();
        let plan = fix_plan(
            &parent,
            "D1",
            &required,
            &none(),
            &BTreeSet::from(["lock".to_owned()]),
        );
        assert_eq!(
            plan.run.get("tests"),
            Some(&Selection::Whole),
            "tests read the lock"
        );
        assert!(!plan.run.contains_key("lint"), "lint does not");
        let plan = fix_plan(
            &parent,
            "D1",
            &required,
            &none(),
            &BTreeSet::from(["a-part-no-instance-declares".to_owned()]),
        );
        assert_eq!(
            plan.run.len(),
            2,
            "an unknown part invalidates everything: {plan:?}"
        );
        assert!(plan.inherited.is_empty());
    }

    #[test]
    fn a_duplicate_identity_makes_an_instance_not_narrowable() {
        let mut parent = ninety_nine_and_one();
        parent.instances[0]
            .tests
            .push(rec("p00", TestResult::Passed));
        let required: Vec<Required> = parent.instances.iter().map(required_of).collect();
        let plan = fix_plan(&parent, "D1", &required, &none(), &none());
        assert_eq!(plan.run.get("tests"), Some(&Selection::Whole));
    }

    #[test]
    fn a_rerun_proves_only_the_exact_identity_set_it_asked_for() {
        let asked = Selection::Ids {
            ids: vec![tid("broken")],
        };
        let mut ran = tests_instance(
            "tests",
            vec![rec("broken", TestResult::Passed)],
            Outcome::Passed,
        );
        ran.selection = asked.clone();
        assert_eq!(proves(&asked, &ran), Ok(()));
        // Equal counts, wrong test.
        let mut wrong = ran.clone();
        wrong.tests = vec![rec("other", TestResult::Passed)];
        assert!(proves(&asked, &wrong).is_err(), "wrong id");
        // The same name in another binary is another test.
        let mut elsewhere = ran.clone();
        elsewhere.tests[0].id.unit = "xtask::other".into();
        assert!(proves(&asked, &elsewhere).is_err(), "other unit");
        let mut extra = ran.clone();
        extra.tests.push(rec("p00", TestResult::Passed));
        assert!(proves(&asked, &extra).is_err(), "extra test");
        let mut failed = ran.clone();
        failed.tests[0].result = TestResult::Failed;
        assert!(proves(&asked, &failed).is_err(), "still failing");
        let mut partial = ran.clone();
        partial.report.complete = false;
        assert!(proves(&asked, &partial).is_err(), "partial report");
        let empty = Selection::Ids { ids: vec![] };
        let mut none_ran = ran.clone();
        none_ran.tests.clear();
        assert!(proves(&empty, &none_ran).is_err(), "empty selection");
        let mut bad_outcome = ran.clone();
        bad_outcome.outcome = Outcome::Failed;
        assert!(proves(&asked, &bad_outcome).is_err(), "the command failed");
    }

    #[test]
    fn a_whole_run_proves_itself_only_on_a_nonempty_complete_inventory_or_a_passed_command() {
        let whole = Selection::Whole;
        let ran = tests_instance("tests", vec![rec("a", TestResult::Passed)], Outcome::Passed);
        assert_eq!(proves(&whole, &ran), Ok(()));
        let mut empty = ran.clone();
        empty.tests.clear();
        assert!(proves(&whole, &empty).is_err(), "no tests is no proof");
        assert_eq!(
            proves(&whole, &command_instance("lint", Outcome::Passed)),
            Ok(())
        );
        assert!(proves(&whole, &command_instance("lint", Outcome::Failed)).is_err());
    }

    type Store = BTreeMap<String, Vec<u8>>;

    fn put(store: &mut Store, p: &Payload) -> String {
        let bytes = serde_json::to_vec(p).unwrap();
        let d = digest(&bytes);
        store.insert(d.clone(), bytes);
        d
    }

    /// A child run of `parent` that ran what `fix_plan` asked, each selection passing.
    fn child_of(parent: &Payload, d: &str, run_id: &str) -> Payload {
        let required: Vec<Required> = ninety_nine_and_one()
            .instances
            .iter()
            .map(required_of)
            .collect();
        let plan = fix_plan(parent, d, &required, &none(), &none());
        let instances = plan
            .run
            .iter()
            .map(|(id, sel)| {
                let base = ninety_nine_and_one()
                    .instances
                    .into_iter()
                    .find(|i| &i.instance_id == id)
                    .unwrap();
                let tests = match sel {
                    Selection::Whole => base
                        .tests
                        .iter()
                        .map(|t| rec(&t.id.name, TestResult::Passed))
                        .collect(),
                    Selection::Ids { ids } => ids
                        .iter()
                        .map(|i| rec(&i.name, TestResult::Passed))
                        .collect(),
                };
                Instance {
                    selection: sel.clone(),
                    outcome: Outcome::Passed,
                    tests,
                    ..base
                }
            })
            .collect();
        Payload {
            run_id: run_id.into(),
            tree: format!("tree-{run_id}"),
            head: format!("head-{run_id}"),
            instances,
            parent: Some(Parent {
                payload_digest: d.into(),
                tree: parent.tree.clone(),
                head: parent.head.clone(),
                diff: Diff {
                    base: parent.head.clone(),
                    head: format!("head-{run_id}"),
                    digest: "diff".into(),
                },
                inputs_changed: Vec::new(),
            }),
            inherited: plan.inherited,
            verdict: Verdict::Pass,
            ..ninety_nine_and_one()
        }
    }

    fn still() -> Moved {
        Moved {
            instances: BTreeSet::new(),
            parts: BTreeSet::new(),
        }
    }

    fn check(store: &Store, d: &str, moved: &dyn Fn(&Payload) -> Result<Moved>) -> Result<()> {
        let required: Vec<Required> = ninety_nine_and_one()
            .instances
            .iter()
            .map(required_of)
            .collect();
        accept(
            d,
            &|k: &str| {
                store
                    .get(k)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("no payload {k}"))
            },
            &|_: &str, _: &str| Ok("diff".to_owned()),
            &required,
            moved,
        )
    }

    #[test]
    fn a_fix_run_that_reran_the_failure_and_inherited_the_99_is_accepted() {
        let mut store = Store::new();
        let parent = ninety_nine_and_one();
        let dp = put(&mut store, &parent);
        let child = child_of(&parent, &dp, "c");
        let dc = put(&mut store, &child);
        check(&store, &dc, &|_| Ok(still())).unwrap();
        // A second fix on top of it keeps every origin and is accepted too.
        let grandchild = child_of(&child, &dc, "g");
        assert!(
            grandchild.inherited.iter().any(|i| i.from == dp),
            "{:?}",
            grandchild.inherited
        );
        assert!(
            grandchild.inherited.iter().any(|i| i.from == dc),
            "{:?}",
            grandchild.inherited
        );
        let dg = put(&mut store, &grandchild);
        check(&store, &dg, &|_| Ok(still())).unwrap();
        // The change since the first run touched the tier: its 99 no longer count.
        let touched = |p: &Payload| {
            Ok(Moved {
                instances: if p.run_id == "r1" {
                    BTreeSet::from(["tests".to_owned()])
                } else {
                    BTreeSet::new()
                },
                parts: BTreeSet::new(),
            })
        };
        assert!(check(&store, &dg, &touched).is_err());
    }

    #[test]
    fn a_broken_chain_is_refused() {
        let mut store = Store::new();
        let parent = ninety_nine_and_one();
        let dp = put(&mut store, &parent);
        let child = child_of(&parent, &dp, "c");
        let dc = put(&mut store, &child);
        let mut tampered = store.clone();
        tampered.get_mut(&dp).unwrap().push(b' ');
        assert!(
            check(&tampered, &dc, &|_| Ok(still())).is_err(),
            "tampered parent"
        );
        let mut missing = store.clone();
        missing.remove(&dp);
        assert!(
            check(&missing, &dc, &|_| Ok(still())).is_err(),
            "missing parent"
        );
        let mut lying = child.clone();
        lying.parent.as_mut().unwrap().tree = "another-tree".into();
        let dl = put(&mut store, &lying);
        assert!(
            check(&store, &dl, &|_| Ok(still())).is_err(),
            "parent tree mismatch"
        );
        // A link whose diff is not what git holds, or not between the two commits.
        let mut small = child.clone();
        small.parent.as_mut().unwrap().diff.digest = "a-smaller-diff".into();
        let ds = put(&mut store, &small);
        assert!(check(&store, &ds, &|_| Ok(still())).is_err(), "diff digest");
        let mut skewed = child.clone();
        skewed.parent.as_mut().unwrap().diff.base = "another-commit".into();
        let dk = put(&mut store, &skewed);
        assert!(check(&store, &dk, &|_| Ok(still())).is_err(), "diff base");
        let mut ahead = child.clone();
        ahead.parent.as_mut().unwrap().diff.head = "another-head".into();
        let da = put(&mut store, &ahead);
        assert!(check(&store, &da, &|_| Ok(still())).is_err(), "diff head");
        assert!(check(&store, &dc, &|_| Ok(still())).is_ok(), "control");
        assert!(
            check(&store, "no-such-digest", &|_| Ok(still())).is_err(),
            "no child"
        );
    }

    #[test]
    fn evidence_that_does_not_resolve_to_a_passed_result_is_refused() {
        let mut store = Store::new();
        let parent = ninety_nine_and_one();
        let dp = put(&mut store, &parent);
        let child = child_of(&parent, &dp, "c");
        // Claiming the parent's failed test as inherited.
        let mut claims_failure = child.clone();
        claims_failure.inherited[0].tests.push(tid("broken"));
        let d = put(&mut store, &claims_failure);
        assert!(
            check(&store, &d, &|_| Ok(still())).is_err(),
            "inherited a failure"
        );
        // Inheriting from a payload outside the chain.
        let stranger = put(&mut store, &payload(vec![]));
        let mut foreign = child.clone();
        foreign.inherited[0].from = stranger;
        let d = put(&mut store, &foreign);
        assert!(
            check(&store, &d, &|_| Ok(still())).is_err(),
            "not an ancestor"
        );
        // Equal counts, wrong test re-run.
        let mut wrong = child.clone();
        wrong.instances[0].tests = vec![rec("other", TestResult::Passed)];
        let d = put(&mut store, &wrong);
        assert!(check(&store, &d, &|_| Ok(still())).is_err(), "wrong re-run");
        // The failure never re-ran: the inventory is not covered.
        let mut skipped_rerun = child.clone();
        skipped_rerun.instances.clear();
        let d = put(&mut store, &skipped_rerun);
        assert!(
            check(&store, &d, &|_| Ok(still())).is_err(),
            "failure not re-run"
        );
        // A required command with no evidence at all.
        let mut no_lint = child.clone();
        no_lint.inherited.retain(|i| i.instance_id != "lint");
        let d = put(&mut store, &no_lint);
        assert!(
            check(&store, &d, &|_| Ok(still())).is_err(),
            "lint uncovered"
        );
        // A changed part the inherited tier reads, and one nobody declares.
        let dc = put(&mut store, &child);
        for part in ["lock", "a-part-no-instance-declares"] {
            let moved = |_: &Payload| {
                Ok(Moved {
                    instances: BTreeSet::new(),
                    parts: BTreeSet::from([part.to_owned()]),
                })
            };
            assert!(check(&store, &dc, &moved).is_err(), "{part}");
        }
        assert!(check(&store, &dc, &|_| Ok(still())).is_ok(), "control");
    }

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
        // The same name in two binaries stays two tests; an unnameable one never narrows.
        let other = F::Nextest {
            binary: "xtask::other".into(),
            test: "a".into(),
        };
        assert_ne!(test_id(&a), test_id(&other));
        let odd = F::Nextest {
            binary: "xtask::bin/xtask".into(),
            test: "a b".into(),
        };
        assert!(!NARROWABLE.contains(&test_id(&odd).ecosystem.as_str()));
    }

    #[test]
    fn a_payload_reads_strictly() {
        let good = serde_json::to_vec(&ninety_nine_and_one()).unwrap();
        assert_eq!(parse(&good).unwrap(), ninety_nine_and_one());
        let mut v: serde_json::Value = serde_json::from_slice(&good).unwrap();
        v["schema"] = 2.into();
        assert!(parse(&serde_json::to_vec(&v).unwrap()).is_err(), "schema 2");
        let mut v: serde_json::Value = serde_json::from_slice(&good).unwrap();
        v["extra"] = 1.into();
        assert!(
            parse(&serde_json::to_vec(&v).unwrap()).is_err(),
            "unknown field"
        );
        let mut dup = ninety_nine_and_one();
        dup.instances
            .push(command_instance("lint", Outcome::Passed));
        assert!(
            parse(&serde_json::to_vec(&dup).unwrap()).is_err(),
            "duplicate instance"
        );
        let mut narrowed = ninety_nine_and_one();
        narrowed.instances[0].selection = Selection::Ids { ids: vec![] };
        assert!(
            parse(&serde_json::to_vec(&narrowed).unwrap()).is_err(),
            "empty ids"
        );
        assert_eq!(digest(b"abc").len(), 64);
    }

    fn here(run_id: &str, head: &str) -> Here {
        Here {
            run_id: run_id.into(),
            tree: format!("tree-{run_id}"),
            head: head.into(),
            gate: "g".into(),
            inputs: ninety_nine_and_one().inputs,
        }
    }

    fn all_passed() -> StepInventory {
        StepInventory {
            suite: "tests".into(),
            tests: ninety_nine_and_one().instances[0]
                .tests
                .iter()
                .map(|t| rec(&t.id.name, TestResult::Passed))
                .collect(),
            report: report(true),
        }
    }

    fn observed(tier: &str, passed: bool, inventory: Option<StepInventory>) -> Observed {
        Observed {
            tier: tier.into(),
            passed,
            inventory,
        }
    }

    fn built(
        store: &Store,
        observed: &[Observed],
        parent: Option<(&str, &Payload, Diff)>,
    ) -> Result<(Payload, String)> {
        let required: Vec<Required> = ninety_nine_and_one()
            .instances
            .iter()
            .map(required_of)
            .collect();
        build(
            here("c", "h2"),
            &required,
            observed,
            parent,
            &|k: &str| {
                store
                    .get(k)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("no payload {k}"))
            },
            &|_: &str, _: &str| Ok("diff".to_owned()),
            &|_| Ok(still()),
        )
    }

    #[test]
    fn a_first_run_passes_only_on_every_required_tier_its_own_steps_proved() {
        let store = Store::new();
        let whole = [
            observed("tests", true, Some(all_passed())),
            observed("lint", true, None),
        ];
        let (p, why) = built(&store, &whole, None).unwrap();
        assert_eq!(p.verdict, Verdict::Pass, "{why}");
        assert_eq!(p.instances.len(), 2);
        assert_eq!(p.instances[0].tests.len(), 100);
        assert!(p.instances.iter().all(|i| i.selection == Selection::Whole));
        assert!(p.parent.is_none() && p.inherited.is_empty());
        // A step that failed.
        let (p, _) = built(
            &store,
            &[
                observed("tests", true, Some(all_passed())),
                observed("lint", false, None),
            ],
            None,
        )
        .unwrap();
        assert_eq!(p.verdict, Verdict::Fail);
        // A test tier whose step wrote no inventory, and a required tier never run.
        for partial in [
            vec![observed("tests", true, None), observed("lint", true, None)],
            vec![observed("tests", true, Some(all_passed()))],
        ] {
            let (p, why) = built(&store, &partial, None).unwrap();
            assert_eq!(p.verdict, Verdict::Incomplete);
            assert!(!why.is_empty());
        }
        // A step passed while its own report holds a failure.
        let mut lying = all_passed();
        lying.tests[0].result = TestResult::Failed;
        let (p, _) = built(
            &store,
            &[
                observed("tests", true, Some(lying)),
                observed("lint", true, None),
            ],
            None,
        )
        .unwrap();
        assert_ne!(p.verdict, Verdict::Pass);
        // A tier outside the plan, one named twice, and a command with tests are refused.
        assert!(built(&store, &[observed("e2e", true, None)], None).is_err());
        assert!(
            built(
                &store,
                &[observed("lint", true, None), observed("lint", true, None)],
                None
            )
            .is_err()
        );
        assert!(built(&store, &[observed("lint", true, Some(all_passed()))], None).is_err());
    }

    #[test]
    fn a_fix_run_records_what_it_ran_and_inherits_the_rest_from_its_parent() {
        let mut store = Store::new();
        let parent = ninety_nine_and_one();
        let dp = put(&mut store, &parent);
        let diff = || Diff {
            base: parent.head.clone(),
            head: "h2".into(),
            digest: "diff".into(),
        };
        // It re-ran the failed tier whole: the lint pass is inherited, the tier's own run counts.
        let (child, why) = built(
            &store,
            &[observed("tests", true, Some(all_passed()))],
            Some((&dp, &parent, diff())),
        )
        .unwrap();
        assert_eq!(child.verdict, Verdict::Pass, "{why}");
        assert_eq!(child.parent.as_ref().unwrap().payload_digest, dp);
        assert_eq!(child.parent.as_ref().unwrap().head, parent.head);
        assert_eq!(child.inherited.len(), 1);
        assert_eq!(child.inherited[0].instance_id, "lint");
        assert_eq!(child.inherited[0].from, dp);
        let dc = put(&mut store, &child);
        check(&store, &dc, &|_| Ok(still())).unwrap();
        // It ran nothing: the failure was never re-run, so it is not a pass.
        let (idle, _) = built(&store, &[], Some((&dp, &parent, diff()))).unwrap();
        assert_eq!(idle.verdict, Verdict::Incomplete);
        assert!(idle.inherited.iter().any(|i| i.instance_id == "tests"));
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
        // It round-trips through its file, strictly.
        write_inventory(dir.path(), &both).unwrap();
        assert_eq!(read_inventory(dir.path(), "e2e").unwrap(), Some(both));
        assert_eq!(read_inventory(dir.path(), "vitest-app").unwrap(), None);
        std::fs::write(inventory_path(dir.path(), "bad"), "{\"suite\": 1}").unwrap();
        assert!(read_inventory(dir.path(), "bad").is_err());
        // A read that fails for any reason but absence is an error, never "no inventory".
        std::fs::create_dir(inventory_path(dir.path(), "dir")).unwrap();
        assert!(read_inventory(dir.path(), "dir").is_err());
    }

    /// The vitest-app tier's inventory holds its unit run's tests and its real-programs run's,
    /// each from its own step's file; either alone is the tier's inventory as written; another
    /// tier reads only its own.
    #[test]
    fn the_vitest_app_tier_reads_its_unit_and_real_programs_inventories() {
        let inv = |suite: &str, test: &str, complete: bool| StepInventory {
            suite: suite.into(),
            tests: vec![rec(test, TestResult::Passed)],
            report: Report {
                why: if complete {
                    String::new()
                } else {
                    "cut".into()
                },
                digest: format!("d-{suite}"),
                ..report(complete)
            },
        };
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path();
        assert_eq!(read_tier_inventory(run, "vitest-app").unwrap(), None);
        let unit = inv("vitest-app", "unit", true);
        write_inventory(run, &unit).unwrap();
        assert_eq!(
            read_tier_inventory(run, "vitest-app").unwrap(),
            Some(unit.clone())
        );
        write_inventory(run, &inv("vitest-real-programs", "real", true)).unwrap();
        let both = read_tier_inventory(run, "vitest-app").unwrap().unwrap();
        assert_eq!(both.suite, "vitest-app");
        assert_eq!(
            both.tests,
            vec![
                rec("unit", TestResult::Passed),
                rec("real", TestResult::Passed)
            ]
        );
        assert!(both.report.complete, "{}", both.report.why);
        assert_ne!(both.report.digest, unit.report.digest);
        assert_eq!(both.report.evidence, "e e");
        write_inventory(run, &inv("vitest-real-programs", "real", false)).unwrap();
        let cut = read_tier_inventory(run, "vitest-app").unwrap().unwrap();
        assert!(!cut.report.complete);
        assert_eq!(cut.report.why, "vitest-real-programs: cut");
        std::fs::remove_file(inventory_path(run, "vitest-app")).unwrap();
        assert_eq!(
            read_tier_inventory(run, "vitest-app")
                .unwrap()
                .unwrap()
                .suite,
            "vitest-real-programs"
        );
        assert_eq!(read_tier_inventory(run, "e2e").unwrap(), None);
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

    #[test]
    fn an_unnameable_failure_or_an_instance_kept_only_by_inheritance_reruns_whole_once_touched() {
        // A failure no runner can select alone.
        let mut parent = ninety_nine_and_one();
        parent.instances[0].tests[99].id.ecosystem = "nextest-unnamed".into();
        let required: Vec<Required> = parent.instances.iter().map(required_of).collect();
        let plan = fix_plan(&parent, "D1", &required, &none(), &none());
        assert_eq!(plan.run.get("tests"), Some(&Selection::Whole));
        // An instance the parent holds only by inheritance: carried while untouched, run whole
        // once the diff maps it.
        let mut carrier = payload(vec![command_instance("lint", Outcome::Passed)]);
        carrier.inherited = vec![Inherited {
            from: "D0".into(),
            instance_id: "tests".into(),
            tests: vec![tid("a")],
        }];
        let required = vec![
            required_of(&tests_instance("tests", vec![], Outcome::Passed)),
            required_of(&command_instance("lint", Outcome::Passed)),
        ];
        let plan = fix_plan(&carrier, "D1", &required, &none(), &none());
        assert!(!plan.run.contains_key("tests"));
        assert!(plan.inherited.iter().any(|i| i.from == "D0"));
        let plan = fix_plan(
            &carrier,
            "D1",
            &required,
            &BTreeSet::from(["tests".to_owned()]),
            &none(),
        );
        assert_eq!(plan.run.get("tests"), Some(&Selection::Whole));
        assert!(plan.inherited.iter().all(|i| i.from != "D0"));
    }

    #[test]
    fn a_selection_naming_a_test_twice_proves_nothing() {
        let asked = Selection::Ids {
            ids: vec![tid("broken"), tid("broken")],
        };
        let mut ran = tests_instance(
            "tests",
            vec![rec("broken", TestResult::Passed)],
            Outcome::Passed,
        );
        ran.selection = asked.clone();
        assert!(proves(&asked, &ran).is_err());
    }

    #[test]
    fn evidence_under_another_definition_a_partial_report_or_a_failed_command_is_refused() {
        let mut store = Store::new();
        let parent = ninety_nine_and_one();
        let dp = put(&mut store, &parent);
        let child = child_of(&parent, &dp, "c");
        let dc = put(&mut store, &child);
        assert!(check(&store, &dc, &|_| Ok(still())).is_ok(), "control");
        // What the child ran differs from the plan in one field.
        let fields: [fn(&mut Instance); 4] = [
            |i| i.tier = "other".into(),
            |i| i.kind = Kind::Command,
            |i| i.definition = "other".into(),
            |i| i.inputs = vec!["toolchain".into()],
        ];
        for f in fields {
            let mut c = child.clone();
            f(&mut c.instances[0]);
            let d = put(&mut store, &c);
            assert!(check(&store, &d, &|_| Ok(still())).is_err());
        }
        // The origin of the inherited evidence differs, or its report was not whole.
        let origin_fields: [fn(&mut Instance); 5] = [
            |i| i.tier = "other".into(),
            |i| i.kind = Kind::Command,
            |i| i.definition = "other".into(),
            |i| i.inputs = vec!["toolchain".into()],
            |i| i.report.complete = false,
        ];
        for f in origin_fields {
            let mut p = ninety_nine_and_one();
            f(&mut p.instances[0]);
            let mut s = Store::new();
            let d = put(&mut s, &p);
            let mut c = child.clone();
            c.parent.as_mut().unwrap().payload_digest = d.clone();
            for e in &mut c.inherited {
                e.from = d.clone();
            }
            let dc = put(&mut s, &c);
            assert!(check(&s, &dc, &|_| Ok(still())).is_err());
        }
        // An inherited command that failed where it ran, or one that names tests.
        let mut p = ninety_nine_and_one();
        p.instances[1].outcome = Outcome::Failed;
        let mut s = Store::new();
        let d = put(&mut s, &p);
        let mut c = child.clone();
        c.parent.as_mut().unwrap().payload_digest = d.clone();
        for e in &mut c.inherited {
            e.from = d.clone();
        }
        let dc = put(&mut s, &c);
        assert!(check(&s, &dc, &|_| Ok(still())).is_err(), "failed command");
        let mut naming = child.clone();
        let lint = naming
            .inherited
            .iter_mut()
            .find(|e| e.instance_id == "lint")
            .unwrap();
        lint.tests.push(tid("p00"));
        let d = put(&mut store, &naming);
        assert!(
            check(&store, &d, &|_| Ok(still())).is_err(),
            "a command naming tests"
        );
        // The failure claimed as inherited instead of re-run, with the inventory otherwise whole.
        let mut claimed = child.clone();
        claimed.instances.clear();
        let tests = claimed
            .inherited
            .iter_mut()
            .find(|e| e.instance_id == "tests")
            .unwrap();
        tests.tests.push(tid("broken"));
        let d = put(&mut store, &claimed);
        assert!(
            check(&store, &d, &|_| Ok(still())).is_err(),
            "a failure inherited"
        );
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

    #[test]
    fn the_command_line_reads_digests_tiers_and_flags_strictly() {
        assert!(is_digest(&"a".repeat(64)));
        assert!(!is_digest(&"a".repeat(63)));
        assert!(!is_digest(&"g".repeat(64)));
        assert!(!is_digest(""));
        let dir = tempfile::tempdir().unwrap();
        let d = digest(b"x");
        std::fs::write(dir.path().join(format!("{d}.json")), "x").unwrap();
        let load = loader(dir.path().to_path_buf());
        assert_eq!(load(&d).unwrap(), b"x");
        assert!(load("../escape").is_err(), "not a digest");
        assert!(load(&digest(b"y")).is_err(), "absent");
        assert_eq!(tiers(" lint, ,tests,"), vec!["lint", "tests"]);
        assert!(tiers("").is_empty());
        let root = dir.path();
        for bad in [
            vec![],
            vec!["nope"],
            vec!["accept", "--bogus", "x"],
            vec!["accept", "--run"],
            vec!["accept", "--after", "x"],
            vec!["record", "--gate", "a", "--gate", "b"],
            vec!["fix-plan"],
        ] {
            let args: Vec<String> = bad.iter().map(|s| (*s).to_owned()).collect();
            assert!(run(root, &args).is_err(), "{bad:?}");
        }
        let args: Vec<String> = ["accept", "--bogus", "x"].map(str::to_owned).to_vec();
        let e = format!("{:#}", run(root, &args).unwrap_err());
        assert!(e.contains("unexpected argument '--bogus'"), "{e}");
        // Every verb takes the base the gate planned against; accept also the heavy tiers and
        // the head the pull request's proof holds it to.
        for verb in [
            vec!["accept", "--run", "x", "--base", "main"],
            vec![
                "accept", "--run", "x", "--base", "main", "--heavy", "e2e", "--head", "h",
            ],
            vec!["fix-plan", "--after", "x", "--base", "main"],
            vec!["record", "--base", "main"],
        ] {
            let args: Vec<String> = verb.iter().map(|s| (*s).to_owned()).collect();
            let e = format!("{:#}", run(root, &args).unwrap_err());
            assert!(!e.contains("unexpected argument"), "{verb:?}: {e}");
        }
    }

    #[test]
    fn the_plan_compares_against_the_base_the_gate_named() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        git(root, &["init", "-q", "-b", "main"]);
        std::fs::write(root.join("a.txt"), "a\n").unwrap();
        git(root, &["add", "-A"]);
        git(root, &["commit", "-q", "-m", "one"]);
        let fork = git(root, &["rev-parse", "HEAD"]);
        git(root, &["checkout", "-q", "-b", "work/x"]);
        std::fs::write(root.join("a.txt"), "b\n").unwrap();
        git(root, &["commit", "-q", "-am", "lane"]);
        git(root, &["checkout", "-q", "main"]);
        std::fs::write(root.join("m.txt"), "m\n").unwrap();
        git(root, &["add", "-A"]);
        git(root, &["commit", "-q", "-m", "main moved"]);
        git(root, &["checkout", "-q", "work/x"]);
        assert_eq!(merge_base(root, Some("main")).unwrap(), fork);
        assert!(merge_base(root, Some("no-such-rev")).is_err());
        // No base named, and neither an upstream nor origin/main: no plan, said loudly.
        assert!(merge_base(root, None).is_err());
    }

    #[test]
    fn payloads_live_beside_the_stamps_and_a_diff_digest_is_what_git_holds() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        git(root, &["init", "-q", "-b", "main"]);
        std::fs::write(root.join("a.txt"), "a\n").unwrap();
        git(root, &["add", "-A"]);
        git(root, &["commit", "-q", "-m", "one"]);
        let one = git(root, &["rev-parse", "HEAD"]);
        std::fs::write(root.join("a.txt"), "b\n").unwrap();
        git(root, &["commit", "-q", "-am", "two"]);
        let two = git(root, &["rev-parse", "HEAD"]);
        let common = git(
            root,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        );
        assert_eq!(store(root).unwrap(), PathBuf::from(common).join(RUN_DIR));
        let raw = git(root, &["diff", "--raw", "-z", "--no-renames", &one, &two]);
        assert_eq!(
            diff_digest(root, &one, &two).unwrap(),
            digest(raw.as_bytes())
        );
        assert_ne!(
            diff_digest(root, &one, &two).unwrap(),
            diff_digest(root, &one, &one).unwrap()
        );
        assert!(diff_digest(root, &one, "no-such-commit").is_err());
    }

    #[test]
    fn every_tier_declares_known_input_parts_and_the_test_tiers_read_reports() {
        let all: BTreeSet<&str> = ALL_PARTS.iter().copied().collect();
        for t in Tier::ALL {
            let parts = parts_of(t);
            assert!(!parts.is_empty(), "{}", t.name());
            assert!(
                parts.iter().all(|p| all.contains(p.as_str())),
                "{}",
                t.name()
            );
        }
        assert!(!parts_of(Tier::Clippy).contains(&"node".to_owned()));
        assert!(!parts_of(Tier::VitestApp).contains(&"rust".to_owned()));
        assert!(parts_of(Tier::Lint).contains(&"rust".to_owned()));
        assert!(parts_of(Tier::Lint).contains(&"node".to_owned()));
        assert!(parts_of(Tier::Lint).contains(&"python".to_owned()));
        for t in [
            Tier::VitestApp,
            Tier::VitestMobile,
            Tier::E2e,
            Tier::RealApp,
        ] {
            assert_eq!(kind_of(t), Kind::Tests, "{}", t.name());
        }
        assert_eq!(kind_of(Tier::Lint), Kind::Command);
        assert_eq!(kind_of(Tier::TreeLeaks), Kind::Command);
    }

    /// Reading the inputs writes nothing into the checkout: a pnpm pinned by `packageManager`
    /// writes a root lockfile when it runs there, which made a clean tree dirty after its check.
    #[test]
    fn reading_the_inputs_leaves_the_checkout_as_it_was() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let pin =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../package.json"))
                .unwrap();
        std::fs::write(root.join("package.json"), &pin).unwrap();
        let listing = || {
            let mut names: Vec<String> = std::fs::read_dir(root)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        let before = listing();
        let first = inputs(root);
        assert_eq!(listing(), before);
        // The pin itself is an input: a new pnpm version moves the node part.
        std::fs::write(root.join("package.json"), pin.replace("pnpm@", "pnpm@9")).unwrap();
        assert_ne!(inputs(root)["node"], first["node"]);
    }

    #[test]
    fn inputs_name_every_part_and_move_with_what_they_read() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let before = inputs(root);
        let keys: BTreeSet<&str> = before.keys().map(String::as_str).collect();
        assert_eq!(keys, ALL_PARTS.iter().copied().collect::<BTreeSet<&str>>());
        assert!(file_digest(root, "Cargo.lock").starts_with("missing"));
        std::fs::write(root.join("Cargo.lock"), "lock").unwrap();
        assert_eq!(file_digest(root, "Cargo.lock"), digest(b"lock"));
        std::fs::create_dir_all(root.join("docs/constitution")).unwrap();
        std::fs::write(root.join("docs/constitution/gate.md"), "recipe").unwrap();
        let after = inputs(root);
        assert_eq!(after["cargo-lock"], digest(b"lock"));
        assert_ne!(before["config"], after["config"]);
        assert_eq!(before["rust"], after["rust"]);
        assert_eq!(
            parts_moved(&before, &after),
            BTreeSet::from(["cargo-lock".to_owned(), "config".to_owned()])
        );
        let mut fewer = after.clone();
        fewer.remove("env");
        assert_eq!(
            parts_moved(&after, &fewer),
            BTreeSet::from(["env".to_owned()])
        );
        assert!(parts_moved(&after, &after).is_empty());
        assert!(tool(root, "git", &["--version"]).starts_with("git version"));
        assert!(tool(root, "git", &["no-such-subcommand"]).contains("exited"));
        assert!(tool(root, "/no/such/xtask-probe", &[]).contains("missing"));
    }

    /// A payload at `head` and `tree`, whose parent is the payload with digest `parent`.
    fn run_at(head: &str, tree: &str, parent: Option<(&str, &Payload)>) -> Payload {
        Payload {
            head: head.into(),
            tree: tree.into(),
            parent: parent.map(|(d, p)| Parent {
                payload_digest: d.into(),
                tree: p.tree.clone(),
                head: p.head.clone(),
                diff: Diff {
                    base: p.head.clone(),
                    head: head.into(),
                    digest: "diff".into(),
                },
                inputs_changed: Vec::new(),
            }),
            ..payload(Vec::new())
        }
    }

    fn named(store: &Store) -> BTreeMap<String, Vec<u8>> {
        store
            .iter()
            .map(|(d, b)| (format!("{d}.json"), b.clone()))
            .collect()
    }

    fn roots_of(heads: &[&str], trees: &[&str]) -> Roots {
        Roots {
            heads: heads.iter().map(|h| (*h).to_owned()).collect(),
            trees: trees.iter().map(|t| (*t).to_owned()).collect(),
        }
    }

    #[test]
    fn a_prune_keeps_every_payload_a_live_commit_reaches_and_removes_the_rest() {
        let mut store = Store::new();
        let oldest = run_at("h-old", "t-old", None);
        let d_old = put(&mut store, &oldest);
        let mid = run_at("h-mid", "t-mid", Some((&d_old, &oldest)));
        let d_mid = put(&mut store, &mid);
        let tip = run_at("h-tip", "t-tip", Some((&d_mid, &mid)));
        let d_tip = put(&mut store, &tip);
        let superseded = run_at("h-gone", "t-gone", None);
        let d_gone = put(&mut store, &superseded);
        let by_tree = run_at("h-rebased", "t-live", None);
        let d_tree = put(&mut store, &by_tree);
        let none = BTreeMap::new();

        let plan = prune_plan(&named(&store), &none, &roots_of(&["h-tip"], &["t-live"]));
        assert_eq!(plan.runs, vec![format!("{d_gone}.json")]);
        assert!(plan.unreadable.is_empty());
        // The whole chain under the live tip stays, however long; so does a run of a live tree.
        for kept in [&d_old, &d_mid, &d_tip, &d_tree] {
            assert!(!plan.runs.contains(&format!("{kept}.json")), "{kept}");
        }
        // With nothing live, every payload goes.
        let all = prune_plan(&named(&store), &none, &Roots::default());
        assert_eq!(all.runs.len(), store.len());
        // A chain whose parent is already gone keeps what is left of it.
        let mut cut = store.clone();
        cut.remove(&d_mid);
        let plan = prune_plan(&named(&cut), &none, &roots_of(&["h-tip"], &[]));
        assert_eq!(plan.runs, {
            let mut v = vec![
                format!("{d_gone}.json"),
                format!("{d_old}.json"),
                format!("{d_tree}.json"),
            ];
            v.sort();
            v
        });
    }

    #[test]
    fn a_prune_removes_no_payload_while_one_cannot_be_read() {
        let mut store = Store::new();
        let gone = run_at("h-gone", "t-gone", None);
        put(&mut store, &gone);
        let mut runs = named(&store);
        let bad = digest(b"not this");
        runs.insert(format!("{bad}.json"), b"{}".to_vec());
        runs.insert(".x.json.1.tmp".to_owned(), b"half".to_vec());
        let plan = prune_plan(&runs, &BTreeMap::new(), &Roots::default());
        assert!(plan.runs.is_empty(), "{plan:?}");
        let unread: Vec<&str> = plan.unreadable.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            unread,
            vec![".x.json.1.tmp", format!("{bad}.json").as_str()]
        );
        assert!(plan.unreadable[1].1.contains("hash"), "{plan:?}");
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
        let plan = prune_plan(
            &BTreeMap::new(),
            &stamps,
            &roots_of(&["h-tip"], &["t-live"]),
        );
        assert_eq!(plan.stamps, vec!["t-dead.json", "t-legacy.json"]);
        assert_eq!(
            plan.unreadable,
            vec![("t-bad.json".to_owned(), "parsing it failed".to_owned())]
        );
        assert!(plan.runs.is_empty());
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
        let write = |p: &Payload| {
            let bytes = serde_json::to_vec(p).unwrap();
            let d = digest(&bytes);
            std::fs::write(runs_dir.join(format!("{d}.json")), bytes).unwrap();
            d
        };
        let parent = run_at("gone-parent", "t-x", None);
        let d_parent = write(&parent);
        let d_lane = write(&run_at(&one, "t-y", Some((&d_parent, &parent))));
        let d_dead = write(&run_at("no-such-commit", "t-z", None));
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
        assert!(run(&root, &args(&["prune", "--bogus"])).is_err());
        assert!(run(&root, &args(&["prune", "--dry-run", "--dry-run"])).is_err());
        run(&root, &args(&["prune"])).unwrap();
        let mut want = vec![format!("{d_lane}.json"), format!("{d_parent}.json")];
        want.sort();
        assert_eq!(listed(&runs_dir), want, "{d_dead} goes");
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
        // A lane: the gate failed on `gated`, the builder committed the fix on top.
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
        assert!(live.heads.contains(&gated), "the fix run's parent commit");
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
        let plan = prune_plan(&BTreeMap::new(), &names, &Roots::default());
        assert!(plan.stamps.is_empty(), "{plan:?}");
        assert_eq!(plan.unreadable.len(), 1, "{plan:?}");
        assert_eq!(plan.unreadable[0].0, tree);
    }

    #[test]
    fn accept_holds_a_run_to_the_head_it_was_asked_for() {
        let (a, b) = ("a".repeat(40), "b".repeat(40));
        assert!(
            same_head("d", &a, None).is_ok(),
            "no --head: the tree alone decides"
        );
        assert!(same_head("d", &a, Some(&a)).is_ok());
        let e = format!("{:#}", same_head("d", &a, Some(&b)).unwrap_err());
        assert!(e.contains(&a) && e.contains(&b), "{e}");
    }
}
