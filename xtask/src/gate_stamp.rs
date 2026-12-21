//! Gate evidence binds a clean tree and the tested scope. Tier names alone cannot prove
//! that a wider package or file selection ran. Shared records let worktrees reuse only equal
//! scopes. A landing asks the `ci-job changed` receipt of the exact commit (`gate_proof.rs`),
//! which holds no e2e evidence: no round runs the e2e job.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::ci_job;

/// The directory under the git common dir.
pub const STAMP_DIR: &str = "hylla-gate-stamps";

/// One passing gate run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pass {
    /// The commit the run was on.
    pub head: String,
    /// `GATE_NAME`: the build dirs it ran in, which names the lane.
    pub gate: String,
    pub tiers: BTreeSet<String>,
    pub scope: serde_json::Value,
    /// The tests that timed out and then passed alone twice, which the pull request names.
    pub flakes: Vec<String>,
}

/// Every passing run recorded against one tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub tree: String,
    pub path: PathBuf,
    pub passes: Vec<Pass>,
}

impl Stamp {
    /// The pass that ran `tier` on this tree, the latest first.
    pub fn passed(&self, tier: &str) -> Option<&Pass> {
        self.passes.iter().rev().find(|p| p.tiers.contains(tier))
    }
}

/// HEAD's tree id when the checkout holds nothing HEAD does not; otherwise why it is not
/// stampable. Ignored files are build output and do not count; untracked ones do, since a gate
/// reads them.
pub fn clean_tree(root: &Path) -> Result<Result<String, String>> {
    let status = ci_job::git(
        root,
        &["status", "--porcelain=v1", "--untracked-files=normal"],
    )?
    .context("`git status` failed, so the tree cannot be told clean")?;
    let dirty: Vec<&str> = status.lines().filter(|l| !l.is_empty()).collect();
    if let Some(first) = dirty.first() {
        return Ok(Err(format!(
            "the checkout differs from HEAD in {} path(s), first `{}`",
            dirty.len(),
            first.trim()
        )));
    }
    let tree = ci_job::git(root, &["rev-parse", "HEAD^{tree}"])?
        .context("`git rev-parse HEAD^{tree}` failed")?;
    Ok(Ok(tree))
}

pub fn dir(root: &Path) -> Result<PathBuf> {
    let common = ci_job::git(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?
    .context("`git rev-parse --git-common-dir` failed")?;
    Ok(PathBuf::from(common).join(STAMP_DIR))
}

/// The main checkout of the repository `root` is in: the folder that holds git's common `.git`
/// folder, the one [`dir`] also reads, so a lane that holds `main` never takes its place. Only
/// when the common folder is not a `.git` folder (a bare repository) is it the worktree on
/// `main` that `git worktree list` names. The lane tool (`tools/lane/src/lanes.rs`,
/// `main_checkout`, in the local tools' own repository) holds the same rule; a change updates
/// both. This copy does not canonicalize
/// the path: callers only join folders onto it.
pub fn main_checkout(root: &Path) -> Result<PathBuf> {
    let common = ci_job::git(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?
    .context("`git rev-parse --git-common-dir` failed")?;
    let common = PathBuf::from(common);
    if let Some(parent) = common.parent()
        && common.file_name().is_some_and(|n| n == ".git")
    {
        return Ok(parent.to_owned());
    }
    let listed = ci_job::git(root, &["worktree", "list", "--porcelain", "-z"])?
        .context("`git worktree list` failed")?;
    worktree_on_main(&listed).with_context(|| {
        format!(
            "{} is not a .git folder and no worktree is on main",
            common.display()
        )
    })
}

/// The path of the worktree on branch `main` in a `git worktree list --porcelain -z` listing.
/// A `prunable` record is left out: its folder is gone, and writing there would make it again.
fn worktree_on_main(listed: &str) -> Option<PathBuf> {
    let mut path: Option<&str> = None;
    let mut on_main = false;
    let mut prunable = false;
    let mut found = None;
    for field in listed.split('\0').chain(std::iter::once("")) {
        if field.is_empty() {
            if on_main && !prunable && found.is_none() {
                found = path.map(PathBuf::from);
            }
            path = None;
            on_main = false;
            prunable = false;
        } else if let Some(p) = field.strip_prefix("worktree ") {
            path = Some(p);
        } else if field == "branch refs/heads/main" {
            on_main = true;
        } else if field == "prunable" || field.starts_with("prunable ") {
            prunable = true;
        }
    }
    found
}

fn is_tree_id(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The stamp for `tree`, `None` when no passing run recorded one. A file that does not parse is
/// an error, never "no stamp": it may be the one that would have skipped nothing.
pub fn load(root: &Path, tree: &str) -> Result<Option<Stamp>> {
    if !is_tree_id(tree) {
        bail!("`{tree}` is not a tree id");
    }
    let path = dir(root)?.join(format!("{tree}.json"));
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let doc: serde_json::Value =
        serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    if doc["tree"].as_str() != Some(tree) {
        bail!("{} names tree {}, not {tree}", path.display(), doc["tree"]);
    }
    // Old tier-only records cannot prove the tested scope.
    if doc["schema"] != 2 && doc["schema"] != 3 {
        return Ok(None);
    }
    let mut passes = Vec::new();
    for p in doc["passes"]
        .as_array()
        .with_context(|| format!("{} has no passes array", path.display()))?
    {
        let field = |k: &str| {
            p[k].as_str()
                .map(str::to_owned)
                .with_context(|| format!("{}: a pass without `{k}`", path.display()))
        };
        let tiers = p["tiers"]
            .as_array()
            .with_context(|| format!("{}: a pass without `tiers`", path.display()))?
            .iter()
            .map(|t| t.as_str().map(str::to_owned))
            .collect::<Option<BTreeSet<String>>>()
            .with_context(|| format!("{}: a tier that is not a string", path.display()))?;
        // A pass without the field names no flake; one that cannot be read is an error, so a
        // pull request never says "no flakes" over a list nobody could read.
        let flakes = match p.get("flakes") {
            None => Vec::new(),
            Some(f) => f
                .as_array()
                .with_context(|| format!("{}: `flakes` is not a list", path.display()))?
                .iter()
                .map(|t| t.as_str().map(str::to_owned))
                .collect::<Option<Vec<String>>>()
                .with_context(|| format!("{}: a flake that is not a string", path.display()))?,
        };
        passes.push(Pass {
            head: field("head")?,
            gate: field("gate")?,
            tiers,
            scope: {
                let mut scope = p.get("scope").context("gate-stamp: missing scope")?.clone();
                if doc["schema"] == 2
                    && let Some(object) = scope.as_object_mut()
                {
                    object.remove("recipe_producer");
                }
                scope
            },
            flakes,
        });
    }
    Ok(Some(Stamp {
        tree: tree.to_owned(),
        path,
        passes,
    }))
}

/// The stamp a gate starting now may skip by: the clean tree's, if one is recorded. `Err` says
/// why no stamp applies, for the report.
pub fn current(root: &Path) -> Result<(Result<String, String>, Option<Stamp>)> {
    let tree = clean_tree(root)?;
    let stamp = match &tree {
        Ok(t) => load(root, t)?,
        Err(_) => None,
    };
    Ok((tree, stamp))
}

/// Records a passing run of `tiers` against `tree`, the tree the run started on. Refuses when the
/// checkout is no longer exactly that tree: the tests then read bytes no id names. An empty `tree`
/// is a run that started on a checkout with changes, which no stamp can describe, so nothing is
/// recorded and the line says so.
#[cfg(test)]
pub fn record(root: &Path, tree: &str, gate: &str, tiers: &[String]) -> Result<Option<PathBuf>> {
    record_scoped(root, tree, gate, tiers, &serde_json::Value::Null, &[])
}

/// `record` with the plan's scope, and the load flakes the run re-ran and passed.
pub fn record_scoped(
    root: &Path,
    tree: &str,
    gate: &str,
    tiers: &[String],
    scope: &serde_json::Value,
    flakes: &[String],
) -> Result<Option<PathBuf>> {
    if tree.is_empty() {
        println!(
            "gate-stamp: none recorded: the gate started on a checkout with changes, which no \
             tree id names"
        );
        return Ok(None);
    }
    if gate.is_empty() {
        bail!("gate-stamp: --gate names no gate (GATE_NAME)");
    }
    match clean_tree(root)? {
        Ok(now) if now == tree => {}
        Ok(now) => bail!(
            "gate-stamp: the tree moved while the gate ran ({tree} at the start, {now} now); its \
             tests read bytes no single tree id names"
        ),
        Err(why) => bail!(
            "gate-stamp: the checkout changed while the gate ran: {why}; its tests read bytes no \
             tree id names"
        ),
    }
    if let Some(producer) = scope.get("recipe_producer")
        && *producer != recipe_producer(root)?
    {
        bail!("gate-stamp: recipe identity or actual toolchain moved during the run");
    }
    let head = ci_job::git(root, &["rev-parse", "HEAD"])?.context("`git rev-parse HEAD` failed")?;
    let tiers: BTreeSet<String> = tiers
        .iter()
        .flat_map(|t| t.split(','))
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect();
    let mut stamp = load(root, tree)?.unwrap_or(Stamp {
        tree: tree.to_owned(),
        path: dir(root)?.join(format!("{tree}.json")),
        passes: Vec::new(),
    });
    stamp.passes.push(Pass {
        head,
        gate: gate.to_owned(),
        tiers,
        scope: scope.clone(),
        flakes: flakes.to_vec(),
    });
    let doc = serde_json::json!({
        "schema": 3,
        "tree": stamp.tree,
        "passes": stamp.passes.iter().map(|p| serde_json::json!({
            "head": p.head,
            "gate": p.gate,
            "tiers": p.tiers,
            "scope": p.scope,
            "flakes": p.flakes,
        })).collect::<Vec<_>>(),
    });
    let parent = stamp.path.parent().expect("a stamp path has a directory");
    std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    // Renamed into place, so a reader never sees half a file.
    let tmp = parent.join(format!(".{tree}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_string_pretty(&doc)? + "\n")
        .with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, &stamp.path)
        .with_context(|| format!("renaming {} into place", tmp.display()))?;
    println!(
        "gate-stamp: recorded {} tier(s) against tree {} in {}{}",
        stamp.passes.last().map_or(0, |p| p.tiers.len()),
        &tree[..12],
        stamp.path.display(),
        if flakes.is_empty() {
            String::new()
        } else {
            format!(", {} flakes re-run: {}", flakes.len(), flakes.join(", "))
        }
    );
    Ok(Some(stamp.path))
}

fn version_probe(root: &Path, program: &str, args: &[&str]) -> Result<std::process::Command> {
    // The lint steps run the pinned CPython, found where they find it, never the first python3.
    let mut command = if program == "python3" {
        let found = crate::pinned_python::pinned(root)
            .map_err(|why| anyhow::anyhow!("gate-stamp: {why}"))?;
        std::process::Command::new(&found.program)
    } else {
        std::process::Command::new(program)
    };
    command.args(args);
    // pnpm resolves its self-managed version where the frontend commands run.
    // Probing at the repo root can create a new package-manager lockfile.
    if program == "pnpm" {
        command.current_dir(root.join("app"));
    } else {
        command.current_dir(root);
    }
    Ok(command)
}

/// Actual executables matter: tracked pins alone do not identify what ran.
pub(crate) fn recipe_producer(root: &Path) -> Result<serde_json::Value> {
    let identity = completion_identity(root)?;
    let mut tools = serde_json::Map::new();
    for (program, args) in [
        ("rustc", vec!["-Vv"]),
        ("cargo", vec!["-V"]),
        ("node", vec!["--version"]),
        ("pnpm", vec!["--version"]),
        ("python3", vec!["--version"]),
    ] {
        let output = version_probe(root, program, &args)?
            .output()
            .with_context(|| format!("gate-stamp: probing actual {program}"))?;
        let version = String::from_utf8(output.stdout)?;
        if !output.status.success() || version.trim().is_empty() {
            bail!("gate-stamp: actual {program} did not report its version");
        }
        tools.insert(program.to_owned(), serde_json::json!(version.trim()));
    }
    Ok(serde_json::json!({"identity": identity, "toolchain": tools}))
}

/// Changed-job reuse requires producer-qualified evidence, not a tier-only cache hit.
pub(crate) fn qualified_pass<'a>(
    stamp: &'a Stamp,
    tier: &str,
    scope: &serde_json::Value,
    producer: &serde_json::Value,
) -> Option<&'a Pass> {
    stamp.passes.iter().rev().find(|pass| {
        pass.tiers.contains(tier)
            && pass.scope == *scope
            && pass.scope.get("recipe_producer") == Some(producer)
            && producer["identity"]["tree"].as_str() == Some(stamp.tree.as_str())
            && producer["identity"]["head"].as_str() == Some(pass.head.as_str())
    })
}

/// Cooperative completion evidence is separate from reusable tier-cache stamps.
pub fn completion_identity(root: &Path) -> Result<serde_json::Value> {
    let tree = clean_tree(root)?.map_err(anyhow::Error::msg)?;
    let head = ci_job::git(root, &["rev-parse", "HEAD"])?.context("no HEAD")?;
    let base = ci_job::git(root, &["rev-parse", "--verify", "origin/main^{commit}"])?
        .context("changed-job receipt needs origin/main")?;
    Ok(serde_json::json!({"head": head, "tree": tree, "base": base}))
}

/// Why a run that started at `before` cannot count its passes at `now`, both
/// [`completion_identity`] values; `None` when it can. HEAD and the tree must be the same.
/// origin/main may differ only as [`tested_base_holds`] allows: such a change may land while a
/// round runs, and the round's result stays on the batch's own commit. The pass ledger, the
/// receipt, the start of a run and `gate-proof` all ask this one question.
pub(crate) fn moved_since(
    root: &Path,
    before: &serde_json::Value,
    now: &serde_json::Value,
) -> Result<Option<&'static str>> {
    if now["head"] != before["head"] || now["tree"] != before["tree"] {
        return Ok(Some(MOVED));
    }
    let (Some(old), Some(new), Some(head)) = (
        before["base"].as_str(),
        now["base"].as_str(),
        before["head"].as_str(),
    ) else {
        return Ok(Some(MOVED));
    };
    Ok((!tested_base_holds(root, old, new, head)?).then_some(MOVED))
}

/// Why a run's passes do not count: [`moved_since`].
pub(crate) const MOVED: &str =
    "HEAD or the tree moved, or origin/main moved by more than docs or rules, during the run";

/// `identity`, a [`completion_identity`], with its base pinned to HEAD's merge-base with
/// origin/main when origin/main has moved past that merge-base only as [`tested_base_holds`]
/// allows. A rerun after a rules change landed mid-round then keys its passes as
/// the first run did, reuses them, and writes a receipt on a base the commit holds, which
/// `gate-proof` accepts by the same rule. Any other move of main leaves the base as origin/main.
pub(crate) fn pin_tested_base(
    root: &Path,
    mut identity: serde_json::Value,
) -> Result<serde_json::Value> {
    let origin = identity["base"]
        .as_str()
        .context("changed-job receipt needs origin/main")?
        .to_owned();
    let head = identity["head"]
        .as_str()
        .context("changed-job receipt needs HEAD")?
        .to_owned();
    let Some(fork) = ci_job::git(root, &["merge-base", &head, &origin])? else {
        return Ok(identity);
    };
    if fork != origin && tested_base_holds(root, &fork, &origin, &head)? {
        println!(
            "ci-job changed: origin/main {origin} is past HEAD's merge-base {fork} by docs or rules \
             only; the run tests that merge-base"
        );
        identity["base"] = serde_json::json!(fork);
    }
    Ok(identity)
}

/// Why `doc` is not a schema 1 changed-job receipt for `head`, naming the field; `None` when it
/// is one. Prune and gate-proof both read receipts through this, so they agree on what counts.
pub(crate) fn changed_receipt_fault(doc: &serde_json::Value, head: &str) -> Option<String> {
    let object_id =
        |s: &str| (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| b.is_ascii_hexdigit());
    if doc["schema"] != 1 {
        return Some(format!("has schema {}, not 1", doc["schema"]));
    }
    if doc["command"] != "ci-job changed" {
        return Some(format!(
            "has command {}, not ci-job changed",
            doc["command"]
        ));
    }
    if doc["head"].as_str() != Some(head) {
        return Some(format!("names head {}", doc["head"]));
    }
    for key in ["tree", "base"] {
        if !doc[key].as_str().is_some_and(object_id) {
            return Some(format!("has {key} {}, not a commit id", doc[key]));
        }
    }
    if !doc["scope"].is_object() {
        return Some(format!("has scope {}, not an object", doc["scope"]));
    }
    if !doc["jobs"].as_array().is_some_and(|jobs| {
        jobs.iter()
            .all(|job| job.as_str().is_some_and(|s| !s.is_empty()))
    }) {
        return Some(format!("has jobs {}, not a list of job names", doc["jobs"]));
    }
    for key in ["quiet_before", "quiet_after"] {
        if doc[key] != true {
            return Some(format!("has {key} {}, not true", doc[key]));
        }
    }
    None
}

/// Only changes to contributor rules or inert documentation may advance the base mid-round.
pub(crate) fn receipt_docs_path(path: &str) -> bool {
    if !crate::gate_map::map_valid() {
        return false;
    }
    matches!(path, "AGENTS.md" | ".hylla/constitutions.json")
        || (path.starts_with(".claude/skills/") && path.ends_with("/SKILL.md"))
        || ((path.ends_with(".md") || path.starts_with(".hylla/explain/"))
            && !crate::gate_map::reads()
                .iter()
                .any(|(_, input)| *input == path)
            && crate::gate_map::rule_for(path).is_some_and(crate::gate_map::is_prose))
}

/// Whether a receipt tested on `base` still proves `head` once origin/main is at `origin`.
/// Yes when they are the same. Else main must have moved by docs or rules alone
/// ([`docs_base_advance`]). When that move touched a path the gate map does not call prose (the
/// rules files, which lint's constitution check reads), the batch's own change since `base` must
/// touch no rules file and nothing under `.claude/` or `xtask/`: the merge then holds main's rules
/// beside an unchanged checker, as main does. A batch that also changes rules or their checker is
/// tested again on main.
pub(crate) fn tested_base_holds(root: &Path, base: &str, origin: &str, head: &str) -> Result<bool> {
    if base == origin {
        return Ok(true);
    }
    if !docs_base_advance(root, base, origin)? {
        return Ok(false);
    }
    let prose = |p: &str| crate::gate_map::rule_for(p).is_some_and(crate::gate_map::is_prose);
    let mains = ci_job::changed_files(root, &[base, origin])?;
    if mains.iter().all(|p| prose(p)) {
        return Ok(true);
    }
    let batch = ci_job::changed_files(root, &[&format!("{base}...{head}")])?;
    Ok(!batch.iter().any(|p| rules_input(p)))
}

/// A path whose change can make main's new rules fail lint's constitution check: the rules
/// files themselves, the contributor configuration, xtask, which runs the check, and the
/// launcher, which holds most of its code.
fn rules_input(path: &str) -> bool {
    matches!(path, "AGENTS.md" | ".hylla/constitutions.json")
        || path.starts_with(".claude/")
        || path.starts_with("xtask/")
        || path.starts_with(".hylla/launcher/")
}

/// Inspect each landing on main, not just the net diff: a later revert cannot hide a code move.
/// The walk follows first parents from `new` and is bounded by that chain: a base that reached
/// main only through a merge's second parent is no docs advance.
pub(crate) fn docs_base_advance(root: &Path, old: &str, new: &str) -> Result<bool> {
    if !std::process::Command::new("git")
        .args(["merge-base", "--is-ancestor", old, new])
        .current_dir(root)
        .status()?
        .success()
    {
        return Ok(false);
    }
    let chain = ci_job::git(
        root,
        &["rev-list", "--first-parent", new, &format!("^{old}")],
    )?
    .context("listing the first-parent chain of origin/main")?;
    let mut tip = new.to_owned();
    let mut changed = false;
    for _ in chain.lines() {
        let Some(parent) = ci_job::git(root, &["rev-parse", "--verify", &format!("{tip}^1")])?
        else {
            return Ok(false);
        };
        let diff = std::process::Command::new("git")
            .args([
                "diff",
                "--no-renames",
                "--name-only",
                "-z",
                &parent,
                &tip,
                "--",
            ])
            .current_dir(root)
            .output()?;
        if !diff.status.success() {
            return Ok(false);
        }
        if diff.stdout.is_empty() {
            tip = parent;
            continue;
        }
        let names = diff
            .stdout
            .strip_suffix(&[0])
            .context("incomplete base diff")?;
        for name in names.split(|byte| *byte == 0) {
            if !receipt_docs_path(std::str::from_utf8(name)?) {
                return Ok(false);
            }
            changed = true;
        }
        tip = parent;
    }
    Ok(changed && tip == old)
}

#[cfg(test)]
pub fn record_changed(
    root: &Path,
    before: &serde_json::Value,
    scope: &serde_json::Value,
    jobs: &[&str],
) -> Result<PathBuf> {
    record_changed_reusing(root, before, scope, jobs, &[], &[], &[])
}

/// `passed_by` names, for each job, the run that passed it on this tree ([`JobLedger::passed_by`]).
/// `reruns` names each test that timed out and then passed alone twice, so a pass that leaned on
/// a rerun never reads as one that did not.
pub(crate) fn record_changed_reusing(
    root: &Path,
    before: &serde_json::Value,
    scope: &serde_json::Value,
    jobs: &[&str],
    reused: &[serde_json::Value],
    passed_by: &[serde_json::Value],
    reruns: &[serde_json::Value],
) -> Result<PathBuf> {
    let after = completion_identity(root)?;
    let old_base = before["base"]
        .as_str()
        .context("receipt has no starting base")?;
    let new_base = after["base"]
        .as_str()
        .context("receipt has no observed base")?;
    if let Some(why) = moved_since(root, before, &after)? {
        bail!("changed-job receipt: {why}");
    }
    if let Some(producer) = scope.get("recipe_producer") {
        let mut expected = producer.clone();
        expected["identity"] = after.clone();
        if moved_since(root, before, &producer["identity"])?.is_some()
            || expected != recipe_producer(root)?
        {
            bail!("changed-job receipt: recipe identity or actual toolchain moved during the run");
        }
    }
    let head = before["head"].as_str().context("receipt has no HEAD")?;
    let parent = dir(root)?;
    std::fs::create_dir_all(&parent)?;
    let path = parent.join(format!("{head}.changed.json"));
    let tmp = parent.join(format!(".{head}.changed.{}.tmp", std::process::id()));
    let doc = serde_json::json!({
        "schema": 1, "command": "ci-job changed", "head": head,
        "tree": before["tree"], "base": before["base"], "scope": scope,
        "jobs": jobs, "quiet_before": true, "quiet_after": true,
        "reused": reused, "passed_by": passed_by, "reruns": reruns,
    });
    std::fs::write(&tmp, serde_json::to_string_pretty(&doc)? + "\n")?;
    std::fs::rename(&tmp, &path)?;
    if old_base != new_base {
        println!(
            "receipt pinned to tested base {old_base}; origin/main advanced to {new_base} by docs or rules only"
        );
    }
    Ok(path)
}

/// The file-name ending of a per-job pass record, beside the tree stamps.
pub const JOBS_SUFFIX: &str = ".jobs.json";

/// Jobs a recorded pass never stands in for: `deps-security` reads an advisory database that
/// moves on its own, while the tree stays the same.
pub const NEVER_REUSED: &[&str] = &["deps-security"];

/// Jobs whose verdict also depends on the UTC date, so their passes are keyed by the day the run
/// started too: `lint` fails an advisory ignore whose `ignoreUntil` has come.
pub const DATED: &[&str] = &["lint"];

const DAY_SECS: u64 = 86_400;

/// One job's PASS in one `ci-job changed` run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobPass {
    pub job: String,
    /// The run that passed it: its start in Unix seconds, its process id and a counter.
    pub run: String,
    /// The run's start, in Unix seconds.
    pub at: u64,
    pub head: String,
    /// The tests that timed out in this pass and then passed alone twice.
    pub reruns: Vec<Rerun>,
}

/// A test that timed out in a step, then passed alone twice, so its step passed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rerun {
    /// The tool that ran it: `nextest` or `vitest`, or `gate-plan` for a test the gate-plan
    /// recipe reran in the run whose tier stamp this run reused.
    pub suite: String,
    /// The test, as its tool names it alone.
    pub test: String,
}

/// The tests a tier stamp's pass reran and then passed alone twice, from its `flakes`. That run
/// names its flakes for the whole run, not by tier, so each one is named under every job the
/// stamp covers. A `flakes` that is not a list of names is an error, never "no reruns".
pub fn stamp_reruns(source_pass: &serde_json::Value) -> Result<Vec<Rerun>> {
    let field = &source_pass["flakes"];
    if field.is_null() {
        return Ok(Vec::new());
    }
    field
        .as_array()
        .context("a tier stamp's pass whose `flakes` is not a list")?
        .iter()
        .map(|f| {
            Ok(Rerun {
                suite: "gate-plan".to_owned(),
                test: f
                    .as_str()
                    .context("a tier stamp's flake that is not a name")?
                    .to_owned(),
            })
        })
        .collect()
}

impl Rerun {
    /// How a receipt names it: its tool, its name, and how many reruns passed.
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "suite": self.suite, "test": self.test, "passes": crate::gate_flakes::RERUNS,
        })
    }
}

/// What a per-job pass is keyed by. HEAD's tree binds every tracked byte, the gate's own source
/// under `xtask/` included. The fingerprint holds what the tree cannot: the tested selection and
/// tier environment, and the actual toolchain versions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobKey {
    pub tree: String,
    pub base: String,
    pub fingerprint: serde_json::Value,
}

/// Says why the checkout is no longer the one the run started on, so nothing is recorded.
pub type Still = Box<dyn Fn() -> std::result::Result<(), String>>;

/// Each `ci-job changed` job's PASS on one key, in `<stamp dir>/<tree>-<base>.jobs.json`. A later
/// run on the same key credits those jobs instead of running them.
pub struct JobLedger {
    path: PathBuf,
    key: JobKey,
    head: String,
    reuse: bool,
    run: String,
    at: u64,
    recorded: Vec<(JobPass, serde_json::Value)>,
    /// Every job this run counts as passed, and whether a recorded pass supplied it.
    credited: Vec<(JobPass, bool)>,
    still: Still,
}

impl JobLedger {
    /// Opens the ledger for `key` in `dir`. `reuse` false runs every job but still records.
    pub fn open(dir: &Path, key: JobKey, head: &str, reuse: bool, still: Still) -> Result<Self> {
        if !is_tree_id(&key.tree) || !is_tree_id(&key.base) {
            bail!(
                "job-pass: `{}` or `{}` is not an object id",
                key.tree,
                key.base
            );
        }
        let path = dir.join(format!("{}-{}{JOBS_SUFFIX}", key.tree, key.base));
        let recorded = read_job_passes(&path, &key)?;
        // Each ledger is one run, so two in one process in one second still differ.
        static OPENED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .context("the system clock is before the epoch")?
            .as_secs();
        let n = OPENED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(Self {
            path,
            key,
            head: head.to_owned(),
            reuse,
            run: format!("{at}-{}-{n}", std::process::id()),
            at,
            recorded,
            credited: Vec::new(),
            still,
        })
    }

    /// The latest recorded pass of `job` on this exact key, if reuse is on and the job may be
    /// reused; it is credited to this run.
    pub fn reuse(&mut self, job: &str) -> Option<JobPass> {
        if !self.reuse || NEVER_REUSED.contains(&job) {
            return None;
        }
        let fingerprint = self.fingerprint(job);
        let pass = self
            .recorded
            .iter()
            .rev()
            .find(|(p, f)| p.job == job && *f == fingerprint)
            .map(|(p, _)| p.clone())?;
        self.credited.push((pass.clone(), true));
        Some(pass)
    }

    /// The fingerprint `job`'s pass is keyed by: the key's, plus the run's start day for a
    /// [`DATED`] job. A check that crosses midnight is only stricter than its start day's.
    fn fingerprint(&self, job: &str) -> serde_json::Value {
        if DATED.contains(&job) {
            serde_json::json!({"key": self.key.fingerprint, "utc_day": self.at / DAY_SECS})
        } else {
            self.key.fingerprint.clone()
        }
    }

    /// Moves this run's start by `secs`, as a run on a later day.
    #[cfg(test)]
    pub fn started_later(&mut self, secs: u64) {
        self.at += secs;
    }

    /// Records this run's real PASS of `job`, with the tests it passed only by `reruns`. Only the
    /// job loop holds a [`ci_job::RealPass`], so nothing else can write one. A checkout that moved
    /// records nothing and says why.
    pub(crate) fn record(
        &mut self,
        job: &str,
        _proof: ci_job::RealPass,
        reruns: &[Rerun],
    ) -> Result<Option<PathBuf>> {
        let pass = JobPass {
            job: job.to_owned(),
            run: self.run.clone(),
            at: self.at,
            head: self.head.clone(),
            reruns: reruns.to_vec(),
        };
        self.credited.push((pass.clone(), false));
        if let Err(why) = (self.still)() {
            println!("job-pass: {job} passed but is not recorded: {why}");
            return Ok(None);
        }
        let fingerprint = self.fingerprint(job);
        self.recorded.push((pass, fingerprint));
        // Two runs on one key at once keep the last writer's list; the other's passes run again.
        let doc = serde_json::json!({
            "schema": 1, "tree": self.key.tree, "base": self.key.base,
            "passes": self.recorded.iter().map(|(p, f)| serde_json::json!({
                "job": p.job, "run": p.run, "at": p.at, "head": p.head, "fingerprint": f,
                "reruns": p.reruns.iter().map(Rerun::json).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        });
        let parent = self.path.parent().expect("a ledger path has a directory");
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
        let tmp = parent.join(format!(
            ".{}-{}.jobs.{}.tmp",
            self.key.tree,
            self.key.base,
            std::process::id()
        ));
        std::fs::write(&tmp, serde_json::to_string_pretty(&doc)? + "\n")
            .with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, &self.path)
            .with_context(|| format!("renaming {} into place", tmp.display()))?;
        Ok(Some(self.path.clone()))
    }

    /// Every job this run counts as passed, and whether a recorded pass supplied it.
    #[cfg(test)]
    pub fn credited(&self) -> &[(JobPass, bool)] {
        &self.credited
    }

    /// For each of `jobs`, the run that passed it on this key. `stamped` lists the steps a tier
    /// stamp covered; a job this ledger never credited, whose steps a tier stamp covered, names
    /// that stamp's run. An error names a job no run passed.
    pub fn passed_by(
        &self,
        jobs: &[&str],
        stamped: &[serde_json::Value],
    ) -> Result<Vec<serde_json::Value>> {
        jobs.iter()
            .map(|job| {
                let credit = self.credited.iter().rev().find(|(p, _)| p.job == *job);
                if credit.is_none()
                    && let Some(step) = stamped.iter().rev().find(|s| s["job"] == *job)
                {
                    let source = &step["source_pass"];
                    let reruns =
                        stamp_reruns(source).with_context(|| format!("{job}: its tier stamp"))?;
                    return Ok(serde_json::json!({
                        "job": job, "tier_stamp": step["stamp"], "gate": source["gate"],
                        "head": source["head"], "reused": true,
                        "reruns": reruns.iter().map(Rerun::json).collect::<Vec<_>>(),
                    }));
                }
                let (pass, reused) = credit.with_context(|| {
                    format!(
                        "ci-job changed: no run passed {job} on this tree; no completion receipt"
                    )
                })?;
                Ok(serde_json::json!({
                    "job": job, "run": pass.run, "at": pass.at, "head": pass.head,
                    "reused": reused,
                    "reruns": pass.reruns.iter().map(Rerun::json).collect::<Vec<_>>(),
                }))
            })
            .collect()
    }
}

/// The recorded passes for `key`; none when the file is absent or of another schema. A file that
/// cannot be read or does not parse holds no passes, so every job runs, and the next pass written
/// replaces it; this is said on stderr. A file that names another tree or base is an error.
fn read_job_passes(path: &Path, key: &JobKey) -> Result<Vec<(JobPass, serde_json::Value)>> {
    let unusable = |why: String| {
        eprintln!(
            "\x1b[31mjob-pass: {} is unusable: {why}\x1b[0m\n  It holds no passes, so every job \
             runs; the next pass recorded replaces it.",
            path.display()
        );
        Vec::new()
    };
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Ok(unusable(format!("reading it: {e}"))),
    };
    let doc: serde_json::Value = match serde_json::from_str(&text) {
        Ok(doc) => doc,
        Err(e) => return Ok(unusable(format!("parsing it: {e}"))),
    };
    match (doc["tree"].as_str(), doc["base"].as_str()) {
        (Some(tree), Some(base)) if tree == key.tree && base == key.base => {}
        (Some(_), Some(_)) => bail!("{} names another tree or base", path.display()),
        _ => return Ok(unusable("it names no tree and base".to_owned())),
    }
    if doc["schema"] != 1 {
        return Ok(Vec::new());
    }
    Ok(job_passes(path, &doc).unwrap_or_else(|e| unusable(format!("{e:#}"))))
}

/// Each pass in a parsed record; an error names the first malformed one.
fn job_passes(path: &Path, doc: &serde_json::Value) -> Result<Vec<(JobPass, serde_json::Value)>> {
    let mut out = Vec::new();
    for p in doc["passes"]
        .as_array()
        .with_context(|| format!("{} has no passes array", path.display()))?
    {
        let field = |k: &str| {
            p[k].as_str()
                .map(str::to_owned)
                .with_context(|| format!("{}: a job pass without `{k}`", path.display()))
        };
        let pass = JobPass {
            job: field("job")?,
            run: field("run")?,
            at: p["at"]
                .as_u64()
                .with_context(|| format!("{}: a job pass without `at`", path.display()))?,
            head: field("head")?,
            reruns: job_reruns(path, p.get("reruns"))?,
        };
        let fingerprint = p
            .get("fingerprint")
            .cloned()
            .with_context(|| format!("{}: a job pass without `fingerprint`", path.display()))?;
        out.push((pass, fingerprint));
    }
    Ok(out)
}

/// The reruns one recorded pass names: none when a pass written before reruns existed has no
/// field. A field that is present must be a list, so an explicit null is an error. Each entry
/// must name its suite (`nextest` or `vitest`) and its test, and record
/// [`RERUNS`](crate::gate_flakes::RERUNS) passes; anything else is an error, never "no reruns",
/// so the job runs again.
fn job_reruns(path: &Path, field: Option<&serde_json::Value>) -> Result<Vec<Rerun>> {
    let Some(field) = field else {
        return Ok(Vec::new());
    };
    let list = field.as_array().with_context(|| {
        format!(
            "{}: a job pass whose `reruns` is not a list",
            path.display()
        )
    })?;
    list.iter()
        .map(|r| {
            let text = |k: &str| {
                r[k].as_str()
                    .map(str::to_owned)
                    .with_context(|| format!("{}: a job pass rerun without `{k}`", path.display()))
            };
            let suite = text("suite")?;
            let test = text("test")?;
            if suite != "nextest" && suite != "vitest" {
                bail!("{}: a job pass rerun of suite `{suite}`", path.display());
            }
            if test.is_empty() {
                bail!("{}: a job pass rerun that names no test", path.display());
            }
            let want = u64::from(crate::gate_flakes::RERUNS);
            match r["passes"].as_u64() {
                Some(n) if n == want => {}
                _ => bail!(
                    "{}: a job pass rerun of {test} records {} passes, not {want}",
                    path.display(),
                    r["passes"]
                ),
            }
            Ok(Rerun { suite, test })
        })
        .collect()
}

/// The heads a per-job record names, for `gate-run prune`; `None` when it is gone.
pub fn job_pass_heads(path: &Path) -> Result<Option<Vec<String>>> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let doc: serde_json::Value =
        serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    let Some(passes) = doc["passes"].as_array() else {
        bail!("{} has no passes array", path.display());
    };
    Ok(Some(
        passes
            .iter()
            .filter_map(|p| p["head"].as_str().map(str::to_owned))
            .collect(),
    ))
}

/// The fingerprint of a `ci-job changed` scope: the scope without its producer's identity, which
/// names HEAD, plus the actual toolchain. A merge commit on the same tree keeps it.
pub(crate) fn job_fingerprint(scope: &serde_json::Value) -> Result<serde_json::Value> {
    let mut selection = scope.clone();
    let producer = selection
        .as_object_mut()
        .and_then(|o| o.remove("recipe_producer"))
        .context("job-pass: the scope names no recipe producer")?;
    Ok(serde_json::json!({"scope": selection, "toolchain": producer["toolchain"]}))
}

/// The ledger for a `ci-job changed` run that starts on `before` with `scope`. It records only
/// while the checkout is still `before` ([`moved_since`]): clean, the same HEAD and tree, and
/// origin/main the same or moved by docs or rules alone.
pub(crate) fn job_ledger(
    root: &Path,
    before: &serde_json::Value,
    scope: &serde_json::Value,
    reuse: bool,
) -> Result<JobLedger> {
    let field = |k: &str| {
        before[k]
            .as_str()
            .map(str::to_owned)
            .with_context(|| format!("job-pass: the run's identity has no {k}"))
    };
    let key = JobKey {
        tree: field("tree")?,
        base: field("base")?,
        fingerprint: job_fingerprint(scope)?,
    };
    let (owned_root, owned_before) = (root.to_path_buf(), before.clone());
    let still: Still = Box::new(move || {
        let now = completion_identity(&owned_root).map_err(|e| format!("{e:#}"))?;
        match moved_since(&owned_root, &owned_before, &now) {
            Ok(None) => Ok(()),
            Ok(Some(why)) => Err(why.to_owned()),
            Err(e) => Err(format!("{e:#}")),
        }
    });
    JobLedger::open(&dir(root)?, key, &field("head")?, reuse, still)
}

/// `secs` since the Unix epoch as `YYYY-MM-DD HH:MM UTC`.
pub fn utc(secs: u64) -> String {
    let (y, m, d) = civil(secs);
    let rem = secs % 86_400;
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02} UTC",
        rem / 3600,
        rem % 3600 / 60
    )
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's algorithm): the inverse
/// of [`civil`]'s date part. The lane tool (`tools/lane/src/log.rs`, `days_from_civil`, in the
/// local tools' own repository) holds the same rule, since it cannot depend on xtask; a change
/// updates both.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The UTC calendar date of `secs` since the Unix epoch, as year, month and day. The lane tool
/// (`tools/lane/src/log.rs`, `civil`, in the local tools' own repository) holds the same rule,
/// since it cannot depend on xtask; a change updates both.
pub fn civil(secs: u64) -> (i64, i64, i64) {
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) -> String {
        let o = Command::new("git")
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

    fn repo() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        git(d.path(), &["init", "-q", "-b", "main"]);
        std::fs::create_dir(d.path().join("app")).unwrap();
        std::fs::write(d.path().join("a.txt"), "a\n").unwrap();
        std::fs::write(d.path().join(".gitignore"), "target/\n").unwrap();
        git(d.path(), &["add", "-A"]);
        git(d.path(), &["commit", "-q", "-m", "one"]);
        d
    }

    #[test]
    fn main_checkout_from_a_lane() {
        let d = repo();
        let lanes = tempfile::tempdir().unwrap();
        let lane = lanes.path().join("wt-feat");
        git(
            d.path(),
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "feat",
                lane.to_str().unwrap(),
            ],
        );
        let want = std::fs::canonicalize(d.path()).unwrap();
        let got = |p: &Path| std::fs::canonicalize(main_checkout(p).unwrap()).unwrap();
        assert_eq!(got(&lane), want);
        assert_eq!(got(d.path()), want);
        git(d.path(), &["worktree", "remove", lane.to_str().unwrap()]);

        let clone = tempfile::tempdir().unwrap();
        git(clone.path(), &["init", "-q", "-b", "other"]);
        let want = std::fs::canonicalize(clone.path()).unwrap();
        assert_eq!(got(clone.path()), want);
    }

    #[test]
    fn main_checkout_stays_put_when_a_lane_holds_main() {
        let d = repo();
        git(d.path(), &["switch", "-q", "-c", "elsewhere"]);
        let lanes = tempfile::tempdir().unwrap();
        let lane = lanes.path().join("wt-main");
        git(
            d.path(),
            &["worktree", "add", "-q", lane.to_str().unwrap(), "main"],
        );
        let want = std::fs::canonicalize(d.path()).unwrap();
        let got = |p: &Path| std::fs::canonicalize(main_checkout(p).unwrap()).unwrap();
        assert_eq!(got(&lane), want);
        assert_eq!(got(d.path()), want);
        git(d.path(), &["worktree", "remove", lane.to_str().unwrap()]);
    }

    #[test]
    fn worktree_on_main_skips_a_prunable_record() {
        let listed = "worktree /gone\0HEAD abc\0branch refs/heads/main\0prunable gitdir file points to non-existent location\0\0worktree /here\0HEAD abc\0branch refs/heads/main\0\0";
        assert_eq!(worktree_on_main(listed), Some(PathBuf::from("/here")));
        assert_eq!(
            worktree_on_main("worktree /gone\0branch refs/heads/main\0prunable\0\0"),
            None
        );
    }

    #[test]
    fn civil_dates_keep_utc_output() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(1_709_164_800), (2024, 2, 29));
        assert_eq!(civil(1_709_251_200), (2024, 3, 1));
    }

    fn tiers(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn completion_receipt_binds_clean_head_tree_and_base_without_changing_tier_cache() {
        let d = repo();
        let root = d.path();
        git(root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        let before = completion_identity(root).unwrap();
        let tree = before["tree"].as_str().unwrap();
        record(root, tree, "g", &tiers(&["tests"])).unwrap();
        let cache = dir(root).unwrap().join(format!("{tree}.json"));
        let original = std::fs::read(&cache).unwrap();
        let scope = serde_json::json!({"merge_base": before["base"]});
        let path = record_changed(root, &before, &scope, &["test"]).unwrap();
        let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(doc["head"], before["head"]);
        assert_eq!(doc["jobs"], serde_json::json!(["test"]));
        assert_eq!(std::fs::read(cache).unwrap(), original);
        std::fs::write(root.join("a.txt"), "dirty\n").unwrap();
        assert!(record_changed(root, &before, &scope, &["test"]).is_err());
        git(root, &["commit", "-qam", "moved"]);
        assert!(record_changed(root, &before, &scope, &["test"]).is_err());
        assert!(
            record_changed(root, &completion_identity(root).unwrap(), &scope, &["test"]).is_ok()
        );
        let now = completion_identity(root).unwrap();
        git(root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        assert!(record_changed(root, &now, &scope, &["test"]).is_err());
    }

    #[test]
    fn base_advance_accepts_rules_but_refuses_reverted_code_and_rewinds() {
        let d = repo();
        let root = d.path();
        let start = git(root, &["rev-parse", "HEAD"]);
        std::fs::create_dir(root.join(".hylla")).unwrap();
        std::fs::write(root.join(".hylla/constitutions.json"), "{}\n").unwrap();
        std::fs::write(root.join("AGENTS.md"), "rules\n").unwrap();
        git(root, &["add", "AGENTS.md", ".hylla/constitutions.json"]);
        git(root, &["commit", "-qm", "rules"]);
        let rules = git(root, &["rev-parse", "HEAD"]);
        assert!(docs_base_advance(root, &start, &rules).unwrap());
        assert!(!docs_base_advance(root, &rules, &start).unwrap());
        std::fs::write(root.join("tool.rs"), "fn main() {}\n").unwrap();
        std::fs::write(root.join("AGENTS.md"), "more rules\n").unwrap();
        git(root, &["add", "AGENTS.md", "tool.rs"]);
        git(root, &["commit", "-qm", "mixed"]);
        let mixed = git(root, &["rev-parse", "HEAD"]);
        assert!(!docs_base_advance(root, &start, &mixed).unwrap());
        git(root, &["revert", "--no-edit", &mixed]);
        let reverted = git(root, &["rev-parse", "HEAD"]);
        assert!(!docs_base_advance(root, &start, &reverted).unwrap());
    }

    /// A base that reached main only through a merge's second parent is no docs advance: the walk
    /// ends with the first-parent chain and never reaches it.
    #[test]
    fn a_base_off_mains_first_parent_chain_is_no_docs_advance() {
        let d = repo();
        let root = d.path();
        let start = git(root, &["rev-parse", "HEAD"]);
        git(root, &["switch", "-q", "-c", "side"]);
        std::fs::create_dir(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/notes.md"), "notes\n").unwrap();
        git(root, &["add", "docs/notes.md"]);
        git(root, &["commit", "-qm", "notes"]);
        let side = git(root, &["rev-parse", "HEAD"]);
        git(root, &["switch", "-q", "main"]);
        git(root, &["merge", "-q", "--no-ff", "--no-edit", "side"]);
        let merged = git(root, &["rev-parse", "HEAD"]);
        assert!(docs_base_advance(root, &start, &merged).unwrap());
        assert!(!docs_base_advance(root, &side, &merged).unwrap());
    }

    #[test]
    fn mapped_answer_key_advances_the_base_but_test_input_markdown_does_not() {
        let d = repo();
        let root = d.path();
        let base = git(root, &["rev-parse", "HEAD"]);
        let key = "fixtures/keys/hylla-fixture-rust.md";
        std::fs::create_dir_all(root.join("fixtures/keys")).unwrap();
        std::fs::write(root.join(key), "answer key\n").unwrap();
        git(root, &["add", key]);
        git(root, &["commit", "-qm", "answer key"]);
        let prose = git(root, &["rev-parse", "HEAD"]);
        assert!(docs_base_advance(root, &base, &prose).unwrap());
        std::fs::write(root.join("README.md"), "test input\n").unwrap();
        git(root, &["add", "README.md"]);
        git(root, &["commit", "-qm", "readme"]);
        let readme = git(root, &["rev-parse", "HEAD"]);
        assert!(!docs_base_advance(root, &prose, &readme).unwrap());
    }

    #[test]
    fn docs_only_base_advance_keeps_receipt_pinned_to_tested_inputs() {
        let d = repo();
        let root = d.path();
        let base = git(root, &["rev-parse", "HEAD"]);
        git(root, &["update-ref", "refs/remotes/origin/main", &base]);
        std::fs::create_dir(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/guide.md"), "# Guide\n").unwrap();
        git(root, &["add", "docs/guide.md"]);
        git(root, &["commit", "-qm", "docs"]);
        let docs = git(root, &["rev-parse", "HEAD"]);
        git(root, &["checkout", "-qb", "batch", &base]);
        std::fs::write(root.join("a.txt"), "batch\n").unwrap();
        git(root, &["commit", "-qam", "batch"]);

        let before = completion_identity(root).unwrap();
        let scope = serde_json::json!({
            "merge_base": base, "backend_base": base, "recipe_producer": recipe_producer(root).unwrap(),
        });
        git(
            root,
            &["update-ref", "refs/remotes/origin/main", &docs, &base],
        );
        let path = record_changed(root, &before, &scope, &["test"]).unwrap();
        let receipt: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(receipt["head"], before["head"]);
        assert_eq!(receipt["tree"], before["tree"]);
        assert_eq!(receipt["base"], base);
        assert_eq!(receipt["scope"], scope);
    }

    /// The receipt names each test a job passed only by its reruns; a run with none writes an
    /// empty list, never no field.
    #[test]
    fn a_receipt_names_each_rerun_and_a_run_with_none_names_none() {
        let d = repo();
        let root = d.path();
        git(root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        let before = completion_identity(root).unwrap();
        let scope = serde_json::json!({"merge_base": before["base"]});
        let read = |p: PathBuf| -> serde_json::Value {
            serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
        };
        let plain = read(record_changed(root, &before, &scope, &["test"]).unwrap());
        assert_eq!(plain["reruns"], serde_json::json!([]));
        let rerun = serde_json::json!({
            "job": "test", "suite": "nextest", "test": "b::x slow", "passes": 2,
        });
        let path = record_changed_reusing(
            root,
            &before,
            &scope,
            &["test"],
            &[],
            &[],
            std::slice::from_ref(&rerun),
        )
        .unwrap();
        assert_eq!(read(path)["reruns"], serde_json::json!([rerun]));
    }

    /// A recorded pass reads back the reruns it names; one written before reruns existed names
    /// none; a `reruns` that is not a list of named tests makes the record unusable, never "no
    /// reruns".
    #[test]
    fn a_job_pass_reads_back_its_reruns_and_refuses_a_malformed_list() {
        let d = tempfile::tempdir().unwrap();
        let key = JobKey {
            tree: "a".repeat(40),
            base: "b".repeat(40),
            fingerprint: serde_json::json!({}),
        };
        let path = d
            .path()
            .join(format!("{}-{}{JOBS_SUFFIX}", key.tree, key.base));
        let reused = |reruns: Option<serde_json::Value>| {
            let mut pass = serde_json::json!({
                "job": "test", "run": "r", "at": 1, "head": "c".repeat(40), "fingerprint": {},
            });
            if let Some(r) = reruns {
                pass["reruns"] = r;
            }
            let doc = serde_json::json!({
                "schema": 1, "tree": key.tree, "base": key.base, "passes": [pass],
            });
            std::fs::write(&path, doc.to_string()).unwrap();
            let still: Still = Box::new(|| -> std::result::Result<(), String> { Ok(()) });
            JobLedger::open(d.path(), key.clone(), &"c".repeat(40), true, still)
                .unwrap()
                .reuse("test")
        };
        let slow = Rerun {
            suite: "nextest".to_owned(),
            test: "b::x slow".to_owned(),
        };
        assert_eq!(
            reused(Some(
                serde_json::json!([{"suite": "nextest", "test": "b::x slow", "passes": 2}])
            ))
            .unwrap()
            .reruns,
            [slow]
        );
        assert!(reused(None).unwrap().reruns.is_empty());
        for bad in [
            serde_json::json!("b::x slow"),
            serde_json::json!([{"test": "b::x slow", "passes": 2}]),
        ] {
            assert!(reused(Some(bad.clone())).is_none(), "{bad}");
        }
        assert!(
            reused(None).is_some(),
            "a pass with no `reruns` is still usable"
        );
    }

    /// Every rerun entry of a recorded pass must record both passing reruns. An entry with
    /// another count, no count, an unknown suite or no test name makes the record unusable, so
    /// the job runs again; a pass with no rerun list at all, or an empty one, is still reused, and
    /// one whose rerun list is an explicit null is not.
    #[test]
    fn a_job_pass_rerun_that_records_another_count_is_never_reused() {
        let d = tempfile::tempdir().unwrap();
        let key = JobKey {
            tree: "a".repeat(40),
            base: "b".repeat(40),
            fingerprint: serde_json::json!({}),
        };
        let path = d
            .path()
            .join(format!("{}-{}{JOBS_SUFFIX}", key.tree, key.base));
        let reused = |reruns: Option<serde_json::Value>| {
            let mut pass = serde_json::json!({
                "job": "test", "run": "r", "at": 1, "head": "c".repeat(40), "fingerprint": {},
            });
            if let Some(r) = reruns {
                pass["reruns"] = r;
            }
            let doc = serde_json::json!({
                "schema": 1, "tree": key.tree, "base": key.base, "passes": [pass],
            });
            std::fs::write(&path, doc.to_string()).unwrap();
            let still: Still = Box::new(|| -> std::result::Result<(), String> { Ok(()) });
            JobLedger::open(d.path(), key.clone(), &"c".repeat(40), true, still)
                .unwrap()
                .reuse("test")
        };
        let entry = |suite: &str, test: &str, passes: serde_json::Value| {
            let mut e = serde_json::json!({"suite": suite, "test": test, "passes": passes});
            if passes.is_null() {
                e.as_object_mut().unwrap().remove("passes");
            }
            serde_json::json!([e])
        };
        for suite in ["nextest", "vitest"] {
            assert!(
                reused(Some(entry(suite, "b::x slow", serde_json::json!(2)))).is_some(),
                "{suite}"
            );
        }
        for bad in [
            entry("nextest", "b::x slow", serde_json::json!(1)),
            entry("nextest", "b::x slow", serde_json::json!(3)),
            entry("nextest", "b::x slow", serde_json::json!(0)),
            entry("nextest", "b::x slow", serde_json::json!("2")),
            entry("nextest", "b::x slow", serde_json::Value::Null),
            entry("gate-plan", "b::x slow", serde_json::json!(2)),
            entry("nextest", "", serde_json::json!(2)),
        ] {
            assert!(reused(Some(bad.clone())).is_none(), "{bad}");
        }
        assert!(
            reused(None).is_some(),
            "a pass with no `reruns` is still usable"
        );
        assert!(
            reused(Some(serde_json::json!([]))).is_some(),
            "a pass with an empty `reruns` is still usable"
        );
        assert!(
            reused(Some(serde_json::Value::Null)).is_none(),
            "a pass whose `reruns` is null is never reused"
        );
    }

    /// A job the receipt credits only through a tier stamp names that stamp's flakes as its
    /// reruns, never "none"; a stamp whose `flakes` is not a list of names fails the receipt.
    #[test]
    fn a_job_reused_from_a_tier_stamp_names_its_flakes_as_reruns() {
        let d = tempfile::tempdir().unwrap();
        let key = JobKey {
            tree: "a".repeat(40),
            base: "b".repeat(40),
            fingerprint: serde_json::json!({}),
        };
        let still: Still = Box::new(|| -> std::result::Result<(), String> { Ok(()) });
        let ledger = JobLedger::open(d.path(), key, &"c".repeat(40), true, still).unwrap();
        let stamped = |flakes: serde_json::Value| {
            [serde_json::json!({
                "job": "frontend-static", "stamp": "/s.json",
                "source_pass": {"gate": "recipe", "head": "h", "flakes": flakes},
            })]
        };
        let by = ledger
            .passed_by(
                &["frontend-static"],
                &stamped(serde_json::json!(["vitest a > b"])),
            )
            .unwrap();
        assert_eq!(
            by[0]["reruns"],
            serde_json::json!([{"suite": "gate-plan", "test": "vitest a > b", "passes": 2}])
        );
        let none = ledger
            .passed_by(&["frontend-static"], &stamped(serde_json::json!([])))
            .unwrap();
        assert_eq!(none[0]["reruns"], serde_json::json!([]));
        assert!(
            ledger
                .passed_by(&["frontend-static"], &stamped(serde_json::json!([1])))
                .is_err()
        );
    }

    /// A clean tree records and reads back; a second commit with the same tree reads the same
    /// stamp; ignored build output does not count as a change.
    #[test]
    fn a_pass_on_a_clean_tree_is_read_back_by_the_same_tree() {
        let d = repo();
        let root = d.path();
        let tree = clean_tree(root).unwrap().unwrap();
        record(root, &tree, "hylla-gate-lane-x", &tiers(&["lint,tests"])).unwrap();
        let s = load(root, &tree).unwrap().expect("the stamp just recorded");
        assert!(s.passed("tests").is_some() && s.passed("e2e").is_none());
        let head = git(root, &["rev-parse", "HEAD"]);
        assert_eq!(s.passes[0].head, head);
        // A merge commit carrying the same tree: the stamp still applies.
        git(root, &["commit", "-q", "--allow-empty", "-m", "merge-like"]);
        std::fs::create_dir(root.join("target")).unwrap();
        std::fs::write(root.join("target/out"), "x").unwrap();
        let (now, stamp) = current(root).unwrap();
        assert_eq!(now, Ok(tree.clone()));
        assert!(stamp.is_some_and(|s| s.passed("lint").is_some()));
        // A second pass on the same tree adds to it.
        record(root, &tree, "hylla-gate", &tiers(&["e2e"])).unwrap();
        let s = load(root, &tree).unwrap().unwrap();
        assert_eq!(s.passes.len(), 2);
        assert!(s.passed("e2e").is_some() && s.passed("lint").is_some());
    }

    /// Any difference from the stamped tree runs the tiers again: an edit, an untracked file, or
    /// a commit that changes a byte.
    #[test]
    fn any_difference_in_the_tree_finds_no_stamp() {
        let d = repo();
        let root = d.path();
        let tree = clean_tree(root).unwrap().unwrap();
        record(root, &tree, "g", &tiers(&["tests"])).unwrap();
        std::fs::write(root.join("a.txt"), "changed\n").unwrap();
        let (now, stamp) = current(root).unwrap();
        assert!(now.is_err() && stamp.is_none(), "{now:?}");
        std::fs::write(root.join("a.txt"), "a\n").unwrap();
        std::fs::write(root.join("new.txt"), "n\n").unwrap();
        let (now, stamp) = current(root).unwrap();
        assert!(now.is_err() && stamp.is_none(), "untracked: {now:?}");
        git(root, &["add", "-A"]);
        git(root, &["commit", "-q", "-m", "two"]);
        let (now, stamp) = current(root).unwrap();
        assert!(now.as_ref().is_ok_and(|t| *t != tree), "{now:?}");
        assert!(
            stamp.is_none(),
            "a different tree read another tree's stamp"
        );
    }

    /// A tree that moved during the run is never stamped, and a run that began dirty records
    /// nothing.
    #[test]
    fn a_tree_that_moved_during_the_run_is_refused() {
        let d = repo();
        let root = d.path();
        let tree = clean_tree(root).unwrap().unwrap();
        std::fs::write(root.join("a.txt"), "edited mid-run\n").unwrap();
        let e = record(root, &tree, "g", &tiers(&["tests"])).unwrap_err();
        assert!(
            format!("{e:#}").contains("changed while the gate ran"),
            "{e:#}"
        );
        git(root, &["commit", "-q", "-am", "moved"]);
        let e = record(root, &tree, "g", &tiers(&["tests"])).unwrap_err();
        assert!(format!("{e:#}").contains("tree moved"), "{e:#}");
        assert_eq!(record(root, "", "g", &tiers(&["tests"])).unwrap(), None);
        assert!(load(root, &tree).unwrap().is_none());
    }

    /// The load flakes a pass re-ran are recorded with it and read back; a pass without the
    /// field names none; a list that is not strings is an error, never "no flakes".
    #[test]
    fn a_pass_records_the_flakes_it_re_ran() {
        let d = repo();
        let root = d.path();
        let tree = clean_tree(root).unwrap().unwrap();
        let flake = "e2e [desktop-1280x800] › a.spec.ts › t".to_owned();
        record_scoped(
            root,
            &tree,
            "g",
            &tiers(&["e2e,e2e-full"]),
            &serde_json::json!({"merge_base": "m"}),
            std::slice::from_ref(&flake),
        )
        .unwrap();
        record(root, &tree, "g", &tiers(&["lint"])).unwrap();
        let s = load(root, &tree).unwrap().unwrap();
        assert_eq!(s.passes[0].flakes, vec![flake]);
        assert!(s.passes[1].flakes.is_empty());
        let text = std::fs::read_to_string(&s.path).unwrap();
        let mut doc: serde_json::Value = serde_json::from_str(&text).unwrap();
        doc["passes"][1].as_object_mut().unwrap().remove("flakes");
        std::fs::write(&s.path, doc.to_string()).unwrap();
        assert!(
            load(root, &tree).unwrap().unwrap().passes[1]
                .flakes
                .is_empty()
        );
        doc["passes"][0]["flakes"] = serde_json::json!([1]);
        std::fs::write(&s.path, doc.to_string()).unwrap();
        assert!(load(root, &tree).is_err());
    }

    #[test]
    fn pnpm_version_probe_uses_the_frontends_package_directory() {
        let root = Path::new("/checkout");
        let pnpm = version_probe(root, "pnpm", &["--version"]).unwrap();
        assert_eq!(pnpm.get_current_dir(), Some(root.join("app").as_path()));
        let cargo = version_probe(root, "cargo", &["-V"]).unwrap();
        assert_eq!(cargo.get_current_dir(), Some(root));
    }

    #[test]
    fn qualified_producer_refuses_changed_toolchain_or_head() {
        let d = repo();
        let root = d.path();
        git(root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        let producer = recipe_producer(root).unwrap();
        let tree = producer["identity"]["tree"].as_str().unwrap();
        let scope = serde_json::json!({"recipe_producer": producer});
        record_scoped(
            root,
            tree,
            "recipe",
            &tiers(&["frontend-static"]),
            &scope,
            &[],
        )
        .unwrap()
        .unwrap();
        let mut wrong_tools = scope.clone();
        wrong_tools["recipe_producer"]["toolchain"]["node"] = serde_json::json!("wrong");
        assert!(
            record_scoped(
                root,
                tree,
                "recipe",
                &tiers(&["frontend-static"]),
                &wrong_tools,
                &[]
            )
            .is_err()
        );
        git(root, &["commit", "-q", "--allow-empty", "-m", "new head"]);
        assert!(
            record_scoped(
                root,
                tree,
                "recipe",
                &tiers(&["frontend-static"]),
                &scope,
                &[]
            )
            .is_err()
        );
    }

    #[test]
    fn legacy_tier_only_evidence_cannot_skip_a_tier() {
        let d = repo();
        let root = d.path();
        let tree = clean_tree(root).unwrap().unwrap();
        let path = dir(root).unwrap().join(format!("{tree}.json"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            serde_json::json!({
                "tree": tree, "passes": [{"head": "a".repeat(40), "gate": "g", "tiers": ["tests"]}]
            })
            .to_string(),
        )
        .unwrap();
        assert!(load(root, &tree).unwrap().is_none());
    }

    /// The job fingerprint keeps the selection and the actual toolchain and drops the HEAD the
    /// producer names, so a merge commit on the same tree keeps its passes.
    #[test]
    fn the_job_fingerprint_keeps_the_toolchain_and_drops_the_head() {
        let scope = serde_json::json!({
            "merge_base": "m",
            "recipe_producer": {"identity": {"head": "h1"}, "toolchain": {"node": "v1"}},
        });
        let f = job_fingerprint(&scope).unwrap();
        assert_eq!(
            f,
            serde_json::json!({"scope": {"merge_base": "m"}, "toolchain": {"node": "v1"}})
        );
        let mut other = scope.clone();
        other["recipe_producer"]["identity"]["head"] = serde_json::json!("h2");
        assert_eq!(job_fingerprint(&other).unwrap(), f);
        other["recipe_producer"]["toolchain"]["node"] = serde_json::json!("v2");
        assert_ne!(job_fingerprint(&other).unwrap(), f);
        other["merge_base"] = serde_json::json!("m2");
        assert_ne!(
            job_fingerprint(&scope).unwrap(),
            job_fingerprint(&other).unwrap()
        );
        assert!(job_fingerprint(&serde_json::json!({"merge_base": "m"})).is_err());
    }

    /// A job record that does not parse holds no passes and never stops the run, `--no-reuse`
    /// too; one that names another tree or base is an error.
    #[test]
    fn a_job_record_that_does_not_parse_holds_no_passes_and_one_for_another_key_is_an_error() {
        let d = tempfile::tempdir().unwrap();
        let key = JobKey {
            tree: "a".repeat(40),
            base: "b".repeat(40),
            fingerprint: serde_json::json!({}),
        };
        let open_with = |key: &JobKey, reuse: bool| {
            let still: Still = Box::new(|| -> std::result::Result<(), String> { Ok(()) });
            JobLedger::open(d.path(), key.clone(), &"c".repeat(40), reuse, still)
        };
        let open = |key: &JobKey| open_with(key, true);
        assert!(open(&key).is_ok(), "no file is no pass");
        let path = d
            .path()
            .join(format!("{}-{}{JOBS_SUFFIX}", key.tree, key.base));
        let pass = serde_json::json!({
            "job": "test", "run": "r", "at": 1, "head": "c".repeat(40), "fingerprint": {},
        });
        let record = |passes: serde_json::Value| {
            serde_json::json!({"schema": 1, "tree": key.tree, "base": key.base, "passes": passes})
                .to_string()
        };
        std::fs::write(&path, record(serde_json::json!([pass]))).unwrap();
        assert!(
            open(&key).unwrap().reuse("test").is_some(),
            "the control record"
        );
        let mut broken = pass.clone();
        broken.as_object_mut().unwrap().remove("run");
        for text in [
            "{not json".to_owned(),
            "[]".to_owned(),
            record(serde_json::json!("not a list")),
            record(serde_json::json!([pass, broken])),
        ] {
            std::fs::write(&path, &text).unwrap();
            let mut ledger = open(&key).unwrap_or_else(|e| panic!("{text}: {e:#}"));
            assert!(ledger.reuse("test").is_none(), "{text}: a pass was read");
            assert!(open_with(&key, false).is_ok(), "{text}: --no-reuse stopped");
        }
        std::fs::write(
            &path,
            serde_json::json!({"schema": 1, "tree": "d".repeat(40), "base": key.base, "passes": []})
                .to_string(),
        )
        .unwrap();
        assert!(open(&key).is_err());
        assert!(job_pass_heads(&path).unwrap().unwrap().is_empty());
        assert_eq!(
            job_pass_heads(&d.path().join("gone.jobs.json")).unwrap(),
            None
        );
        let bad = JobKey {
            tree: "../x".to_owned(),
            ..key
        };
        assert!(open(&bad).is_err());
    }

    #[test]
    fn utc_names_the_calendar_minute() {
        assert_eq!(utc(0), "1970-01-01 00:00 UTC");
        assert_eq!(utc(1_709_164_800), "2024-02-29 00:00 UTC");
        assert_eq!(utc(1_762_905_600 + 3_661), "2025-11-12 01:01 UTC");
    }

    #[test]
    fn a_stamp_that_does_not_parse_is_an_error() {
        let d = repo();
        let root = d.path();
        let tree = clean_tree(root).unwrap().unwrap();
        let path = dir(root).unwrap().join(format!("{tree}.json"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{not json").unwrap();
        assert!(load(root, &tree).is_err());
        assert!(load(root, "../etc").is_err());
    }
}
