//! Gate evidence binds a clean tree and the tested scope. Tier names alone cannot prove
//! that a wider package or file selection ran. Shared records let worktrees reuse only equal
//! scopes; PR preflight also requires full local e2e evidence on the exact commit.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::ci_job;

/// The directory under the git common dir. `.claude/tools/land.py` names it too.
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
    /// The tests that timed out and then passed alone twice (DL-600), which `land.py pr` names.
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
                if doc["schema"] == 2 {
                    if let Some(object) = scope.as_object_mut() {
                        object.remove("recipe_producer");
                    }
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
    if let Some(producer) = scope.get("recipe_producer") {
        if *producer != recipe_producer(root)? {
            bail!("gate-stamp: recipe identity or actual toolchain moved during the run");
        }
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
        let output = std::process::Command::new(program)
            .args(args)
            .current_dir(root)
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

#[cfg(test)]
pub fn record_changed(
    root: &Path,
    before: &serde_json::Value,
    scope: &serde_json::Value,
    jobs: &[&str],
) -> Result<PathBuf> {
    record_changed_reusing(root, before, scope, jobs, &[])
}

pub(crate) fn record_changed_reusing(
    root: &Path,
    before: &serde_json::Value,
    scope: &serde_json::Value,
    jobs: &[&str],
    reused: &[serde_json::Value],
) -> Result<PathBuf> {
    if completion_identity(root)? != *before {
        bail!("changed-job receipt: HEAD, tree or origin/main moved during the run");
    }
    if let Some(producer) = scope.get("recipe_producer") {
        if producer["identity"] != *before || *producer != recipe_producer(root)? {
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
        "reused": reused,
    });
    std::fs::write(&tmp, serde_json::to_string_pretty(&doc)? + "\n")?;
    std::fs::rename(&tmp, &path)?;
    Ok(path)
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
        std::fs::write(d.path().join("a.txt"), "a\n").unwrap();
        std::fs::write(d.path().join(".gitignore"), "target/\n").unwrap();
        git(d.path(), &["add", "-A"]);
        git(d.path(), &["commit", "-q", "-m", "one"]);
        d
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

    /// `land.py pr` reads these records and waits for the roll-up by name; a rename on one side
    /// would make it refuse every landing, or wait for a check no workflow reports.
    #[test]
    fn land_py_reads_the_same_records_and_waits_for_the_same_roll_up() {
        let root = crate::workspace_root().unwrap();
        let land = std::fs::read_to_string(root.join(".claude/tools/land.py")).unwrap();
        assert!(
            land.contains(&format!("GATE_STAMP_DIR = \"{STAMP_DIR}\"")),
            "land.py names another stamp directory"
        );
        assert!(
            land.contains(&format!("ROLLUP_CHECK = \"{}\"", ci_job::ROLLUP_JOB)),
            "land.py waits for another roll-up check"
        );
        for field in ["\"tree\"", "\"passes\"", "\"head\"", "\"flakes\""] {
            assert!(land.contains(field), "land.py no longer reads {field}");
        }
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
