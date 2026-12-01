//! `cargo xtask gate-proof [--docs-only | --install-script | --tooling] <commit>`: whether one
//! commit may land on main.
//!
//! The lane tool's `lane land` runs this from the main checkout, so a branch never judges its
//! own proof with its own xtask. The stamps folder and `origin/main` live in git's common folder,
//! so the commit id is all it needs.
//!
//! It prints one line on stdout and nothing else there:
//! - `gate-proof: landable <H> receipt <path> base <B>`, exit 0;
//! - `gate-proof: missing <H>: <reason>`, exit 1;
//! - with `--docs-only`: `gate-proof: docs-only <H> <n> path(s)`, exit 0, or
//!   `gate-proof: not-docs-only <H>: <reason>`, exit 1;
//! - with `--install-script`: `gate-proof: install-script <H> <n> path(s)`, exit 0, or
//!   `gate-proof: not-install-script <H>: <reason>`, exit 1;
//! - with `--tooling`: `gate-proof: tooling <H> <n> path(s)`, exit 0, or
//!   `gate-proof: not-tooling <H>: <reason>`, exit 1.
//!
//! The three path modes ask no receipt: each takes a commit whose every path that differs from
//! origin/main is in its own set, which AGENTS.md lands with no gate round.
//!
//! The receipt path refuses while the gate's e2e job holds its mark beside the gate's build
//! folder, and while a gate checkout names no build folder, since its mark cannot be found then.
//! That mark spans the e2e job only, not a whole round: a landing during a round's other
//! jobs moves main, and the round's own receipt then fails the base check here unless that
//! landing changed docs or rules alone and, for rules, the batch changed no rules and not their
//! checker (`gate_stamp::tested_base_holds`).
//!
//! A git failure is an error with no `gate-proof:` line, so a caller reads it as a failure, never as
//! a verdict. No reason holds ". ", so a caller can put it in one sentence.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};
use xtask::heavy_queue::config::DEFAULT_GATE_MARKER_LIMIT_SECS;

use crate::{ci_job, gate_checkout, gate_stamp};

const DOCS_ONLY: &str = "--docs-only";
const INSTALL_SCRIPT: &str = "--install-script";
const TOOLING: &str = "--tooling";

/// The install script and its own test file: the only paths `--install-script` takes.
const INSTALL_SCRIPT_PATHS: [&str; 2] = [
    "scripts/stable-install.sh",
    "scripts/stable-install.test.sh",
];

/// The folders `--tooling` takes paths under: xtask, the Claude Code hooks, the three tool crates
/// under `.hylla/` by name, and `scripts/` (less [`INSTALL_SCRIPT_PATHS`]). Nothing else under
/// `.hylla/` is tooling: its other files feed the app build, the gate or the rules.
const TOOLING_PREFIXES: [&str; 6] = [
    "xtask/",
    ".claude/hooks/",
    ".hylla/lane/",
    ".hylla/build-clean/",
    ".hylla/launcher/",
    "scripts/",
];

/// Which proof the commit must carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// A changed-job receipt for the exact commit.
    Gate,
    /// Only docs or rules paths differ from origin/main: AGENTS.md says such a change lands
    /// with no gate round.
    DocsOnly,
    /// Only the install script and its test file differ from origin/main: AGENTS.md lands it
    /// with no gate round once its own tests ran and a verifier read it.
    InstallScript,
    /// Only tooling paths differ from origin/main: AGENTS.md lands such a change with no gate
    /// round once lint and the tool's own tests pass on the exact commit.
    Tooling,
}

/// The one line printed, and whether it lets the commit land.
#[derive(Debug)]
pub struct Verdict {
    pub landable: bool,
    pub line: String,
}

/// Runs the command; the value is the exit code.
pub fn run(root: &Path, args: &[String]) -> Result<i32> {
    let (mode, head) = parse_args(args)?;
    let v = judge(root, mode, &head)?;
    println!("{}", v.line);
    Ok(if v.landable { 0 } else { 1 })
}

fn parse_args(args: &[String]) -> Result<(Mode, String)> {
    let usage = "usage: cargo xtask gate-proof [--docs-only | --install-script | --tooling] <full commit id>";
    let (mode, head) = match args {
        [flag, head] if flag == DOCS_ONLY => (Mode::DocsOnly, head),
        [flag, head] if flag == INSTALL_SCRIPT => (Mode::InstallScript, head),
        [flag, head] if flag == TOOLING => (Mode::Tooling, head),
        [head] => (Mode::Gate, head),
        _ => bail!("gate-proof takes {args:?}\n{usage}"),
    };
    if !is_object_id(head) {
        bail!("gate-proof: '{head}' is not a full lowercase commit id\n{usage}");
    }
    Ok((mode, head.clone()))
}

fn is_object_id(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The verdict on `head` in the repository at `root`.
pub(crate) fn judge(root: &Path, mode: Mode, head: &str) -> Result<Verdict> {
    let (yes, no) = match mode {
        Mode::Gate => ("landable", "missing"),
        Mode::DocsOnly => ("docs-only", "not-docs-only"),
        Mode::InstallScript => ("install-script", "not-install-script"),
        Mode::Tooling => ("tooling", "not-tooling"),
    };
    let refuse = |why: String| Verdict {
        landable: false,
        line: format!("gate-proof: {no} {head}: {why}"),
    };
    if ci_job::git(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{head}^{{commit}}"),
        ],
    )?
    .is_none()
    {
        return Ok(refuse(
            "no such commit in this repository; fetch it first".into(),
        ));
    }
    let origin = ci_job::git(root, &["rev-parse", "--verify", "origin/main^{commit}"])?
        .context("gate-proof: origin/main does not resolve")?;
    let outcome = match mode {
        Mode::Gate => gate(root, head, &origin)?,
        Mode::DocsOnly => only(
            root,
            head,
            &origin,
            gate_stamp::receipt_docs_path,
            "a docs or rules path",
        )?,
        Mode::InstallScript => only(
            root,
            head,
            &origin,
            is_install_script_path,
            "the install script or its test file",
        )?,
        Mode::Tooling => only(root, head, &origin, is_tooling_path, "a tooling path")?,
    };
    Ok(match outcome {
        Ok(rest) => Verdict {
            landable: true,
            line: format!("gate-proof: {yes} {head} {rest}"),
        },
        Err(why) => refuse(why),
    })
}

/// `Ok` holds the rest of a landable line, `Err` the reason it is not.
type Outcome = std::result::Result<String, String>;

fn gate(root: &Path, head: &str, origin: &str) -> Result<Outcome> {
    if let Some(why) = e2e_hold(root)? {
        return Ok(Err(why));
    }
    let path = gate_stamp::dir(root)?.join(format!("{head}.changed.json"));
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Err(format!(
                "no changed-job receipt at {}; run cargo xtask ci-job changed on this exact commit",
                path.display()
            )));
        }
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let doc: serde_json::Value = match serde_json::from_str(&text) {
        Ok(doc) => doc,
        Err(e) => {
            return Ok(Err(format!(
                "the receipt at {} does not parse ({e})",
                path.display()
            )));
        }
    };
    let tree = ci_job::git(root, &["rev-parse", &format!("{head}^{{tree}}")])?
        .context("gate-proof: the commit has no tree")?;
    let fault = gate_stamp::changed_receipt_fault(&doc, head).or_else(|| {
        (doc["tree"] != tree.as_str())
            .then(|| format!("names tree {}, not the commit's {tree}", doc["tree"]))
    });
    if let Some(why) = fault {
        return Ok(Err(format!("the receipt at {} {why}", path.display())));
    }
    let base = doc["base"].as_str().unwrap_or_default();
    if ci_job::git(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{base}^{{commit}}"),
        ],
    )?
    .is_none()
    {
        return Ok(Err(format!(
            "the tested base {base} is not in this repository"
        )));
    }
    // The merge on GitHub joins origin/main and the head, so its tree is the tested one only
    // when the head already holds the tested base.
    if !is_ancestor(root, base, head)? {
        return Ok(Err(format!(
            "the commit does not hold the tested base {base}; merge origin/main and run the gate again"
        )));
    }
    if !gate_stamp::tested_base_holds(root, base, origin, head)? {
        return Ok(Err(format!(
            "origin/main moved from the tested base {base} to {origin} by more than docs or rules, or by rules beside a change to rules or their checker; merge origin/main and run the gate again"
        )));
    }
    Ok(Ok(format!("receipt {} base {base}", path.display())))
}

/// `Ok` when at least one path differs between `origin` and `head` and `takes` holds for each;
/// else the reason, naming the first path outside the set as not `what`.
fn only(
    root: &Path,
    head: &str,
    origin: &str,
    takes: fn(&str) -> bool,
    what: &str,
) -> Result<Outcome> {
    let range = format!("{origin}...{head}");
    let out = Command::new("git")
        .args(["diff", "--name-only", "-z", "--no-renames", &range, "--"])
        .current_dir(root)
        .output()
        .context("spawning git diff")?;
    if !out.status.success() {
        bail!(
            "gate-proof: git diff {range} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let text = String::from_utf8(out.stdout).context("gate-proof: a changed path is not UTF-8")?;
    let paths: Vec<&str> = text.split('\0').filter(|p| !p.is_empty()).collect();
    if paths.is_empty() {
        return Ok(Err("no path differs from origin/main".into()));
    }
    if let Some(bad) = paths.iter().find(|p| !takes(p)) {
        return Ok(Err(format!("{bad}: not {what}")));
    }
    Ok(Ok(format!("{} path(s)", paths.len())))
}

fn is_install_script_path(path: &str) -> bool {
    INSTALL_SCRIPT_PATHS.contains(&path)
}

/// A path under a tooling folder that is not the install script. A prose file there, like a tool's
/// README, is tooling too, so a tool and its own docs land together.
fn is_tooling_path(path: &str) -> bool {
    TOOLING_PREFIXES.iter().any(|p| path.starts_with(p)) && !is_install_script_path(path)
}

fn is_ancestor(root: &Path, ancestor: &str, descendant: &str) -> Result<bool> {
    let status = Command::new("git")
        .args(["merge-base", "--is-ancestor", ancestor, descendant])
        .current_dir(root)
        .status()
        .context("spawning git merge-base")?;
    match status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => bail!("gate-proof: git merge-base --is-ancestor {ancestor} {descendant} failed"),
    }
}

/// Why the receipt path waits on the gate's e2e job, if it does: the mark
/// `gate_checkout::e2e_running` writes beside the build folder of a worktree that carries the
/// gate's marker. A mark past the run service's limit (`DEFAULT_GATE_MARKER_LIMIT_SECS`) holds
/// nothing; one whose age cannot be read holds. A gate checkout whose build folder cannot be read
/// holds too, since its mark cannot be found.
fn e2e_hold(root: &Path) -> Result<Option<String>> {
    let listed = ci_job::git(root, &["worktree", "list", "--porcelain", "-z"])?
        .context("gate-proof: git worktree list failed")?;
    for path in listed
        .split('\0')
        .filter_map(|f| f.strip_prefix("worktree "))
    {
        let path = Path::new(path);
        if !gate_checkout::is_gate(path) {
            continue;
        }
        let Some(mark) = gate_checkout::gate_target(path).and_then(|folder| {
            folder
                .parent()
                .map(|p| p.join(gate_checkout::E2E_RUNNING_FILE))
        }) else {
            return Ok(Some(format!(
                "the gate checkout {} names no build folder in .hylla/cargo-build.toml, so its e2e mark cannot be checked; give it one",
                path.display()
            )));
        };
        if mark_holds(&mark) {
            return Ok(Some(format!(
                "the gate's e2e job holds its mark ({}); land after it ends",
                mark.display()
            )));
        }
    }
    Ok(None)
}

fn mark_holds(mark: &Path) -> bool {
    let meta = match std::fs::symlink_metadata(mark) {
        Ok(meta) => meta,
        Err(e) => return e.kind() != std::io::ErrorKind::NotFound,
    };
    let Ok(modified) = meta.modified() else {
        return true;
    };
    SystemTime::now()
        .duration_since(modified)
        .map_or(true, |age| {
            age < Duration::from_secs(DEFAULT_GATE_MARKER_LIMIT_SECS)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) -> String {
        let o = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap().trim().to_owned()
    }

    fn commit(root: &Path, file: &str, text: &str) -> String {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        git(root, &["add", file]);
        git(root, &["commit", "-qm", file]);
        git(root, &["rev-parse", "HEAD"])
    }

    /// A repository whose origin/main is its first commit.
    fn repo() -> (tempfile::TempDir, String) {
        let d = tempfile::tempdir().unwrap();
        git(d.path(), &["init", "-q", "-b", "main"]);
        let base = commit(d.path(), "src/lib.rs", "pub fn a() {}\n");
        git(d.path(), &["update-ref", "refs/remotes/origin/main", &base]);
        (d, base)
    }

    fn receipt(root: &Path, head: &str, base: &str) -> serde_json::Value {
        let tree = git(root, &["rev-parse", &format!("{head}^{{tree}}")]);
        serde_json::json!({
            "schema": 1, "command": "ci-job changed", "head": head, "tree": tree,
            "base": base, "scope": {}, "jobs": ["lint", "test"],
            "quiet_before": true, "quiet_after": true,
            "reused": [], "passed_by": [], "reruns": [],
        })
    }

    fn write_receipt(root: &Path, head: &str, doc: &serde_json::Value) -> PathBuf {
        let dir = gate_stamp::dir(root).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{head}.changed.json"));
        std::fs::write(&path, serde_json::to_string(doc).unwrap()).unwrap();
        path
    }

    fn gate(root: &Path, head: &str) -> Verdict {
        judge(root, Mode::Gate, head).unwrap()
    }

    fn docs(root: &Path, head: &str) -> Verdict {
        judge(root, Mode::DocsOnly, head).unwrap()
    }

    /// A branch commit on top of base that changes code.
    fn code_change(root: &Path) -> String {
        git(root, &["switch", "-q", "-c", "feat"]);
        commit(root, "src/lib.rs", "pub fn b() {}\n")
    }

    #[test]
    fn a_receipt_for_the_exact_commit_on_the_current_base_is_landable() {
        let (d, base) = repo();
        let root = d.path();
        let head = code_change(root);
        let path = write_receipt(root, &head, &receipt(root, &head, &base));
        let v = gate(root, &head);
        assert!(v.landable, "{}", v.line);
        assert_eq!(
            v.line,
            format!(
                "gate-proof: landable {head} receipt {} base {base}",
                path.display()
            )
        );
    }

    #[test]
    fn no_receipt_is_missing() {
        let (d, _) = repo();
        let root = d.path();
        let head = code_change(root);
        let v = gate(root, &head);
        assert!(!v.landable);
        assert!(
            v.line.starts_with(&format!("gate-proof: missing {head}: ")),
            "{}",
            v.line
        );
        assert!(v.line.contains("no changed-job receipt"), "{}", v.line);
    }

    #[test]
    fn a_receipt_that_names_another_head_or_tree_is_missing() {
        let (d, base) = repo();
        let root = d.path();
        let head = code_change(root);
        let mut doc = receipt(root, &head, &base);
        doc["tree"] = serde_json::json!("0".repeat(40));
        write_receipt(root, &head, &doc);
        let v = gate(root, &head);
        assert!(!v.landable);
        assert!(v.line.contains("tree"), "{}", v.line);

        let mut doc = receipt(root, &head, &base);
        doc["head"] = serde_json::json!(base);
        write_receipt(root, &head, &doc);
        let v = gate(root, &head);
        assert!(!v.landable);
        assert!(v.line.contains("names head"), "{}", v.line);
    }

    #[test]
    fn a_malformed_receipt_is_missing() {
        let (d, base) = repo();
        let root = d.path();
        let head = code_change(root);
        let dir = gate_stamp::dir(root).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{head}.changed.json")), "{not json").unwrap();
        let v = gate(root, &head);
        assert!(!v.landable);
        assert!(v.line.contains("does not parse"), "{}", v.line);
        for (key, value) in [
            ("schema", serde_json::json!(2)),
            ("command", serde_json::json!("ci-job all")),
            ("jobs", serde_json::json!("lint")),
            ("base", serde_json::json!(null)),
            ("scope", serde_json::json!(null)),
            ("quiet_before", serde_json::json!(false)),
            ("quiet_after", serde_json::json!(false)),
        ] {
            let mut doc = receipt(root, &head, &base);
            doc[key] = value;
            write_receipt(root, &head, &doc);
            let v = gate(root, &head);
            assert!(!v.landable, "{key}: {}", v.line);
            assert!(v.line.contains(key), "{key}: {}", v.line);
        }
    }

    #[test]
    fn a_tested_base_this_repository_lacks_is_missing() {
        let (d, base) = repo();
        let root = d.path();
        let head = code_change(root);
        let absent = "c".repeat(40);
        write_receipt(root, &head, &receipt(root, &head, &absent));
        let v = gate(root, &head);
        assert!(!v.landable);
        assert!(
            v.line.contains(&format!(
                "the tested base {absent} is not in this repository"
            )),
            "{}",
            v.line
        );
        write_receipt(root, &head, &receipt(root, &head, &base));
        assert!(gate(root, &head).landable);
    }

    #[test]
    fn a_head_that_does_not_hold_the_tested_base_is_missing() {
        let (d, base) = repo();
        let root = d.path();
        // The receipt's base moved ahead of the branch: main got code the branch never merged.
        let ahead = commit(root, "src/other.rs", "pub fn c() {}\n");
        git(root, &["update-ref", "refs/remotes/origin/main", &ahead]);
        git(root, &["switch", "-q", "-c", "feat", &base]);
        let head = commit(root, "src/lib.rs", "pub fn b() {}\n");
        write_receipt(root, &head, &receipt(root, &head, &ahead));
        let v = gate(root, &head);
        assert!(!v.landable);
        assert!(
            v.line.contains("does not hold the tested base"),
            "{}",
            v.line
        );
    }

    #[test]
    fn a_base_that_moved_by_code_is_missing_and_by_docs_alone_is_landable() {
        let (d, base) = repo();
        let root = d.path();
        let head = code_change(root);
        write_receipt(root, &head, &receipt(root, &head, &base));
        git(root, &["switch", "-q", "-c", "upstream", &base]);
        let rules = commit(root, "AGENTS.md", "rules\n");
        git(root, &["update-ref", "refs/remotes/origin/main", &rules]);
        let v = gate(root, &head);
        assert!(v.landable, "{}", v.line);
        assert!(v.line.ends_with(&format!("base {base}")), "{}", v.line);

        let code = commit(root, "src/more.rs", "pub fn d() {}\n");
        git(root, &["update-ref", "refs/remotes/origin/main", &code]);
        let v = gate(root, &head);
        assert!(!v.landable);
        assert!(v.line.contains("more than docs or rules"), "{}", v.line);
    }

    #[test]
    fn the_gates_e2e_mark_refuses_the_gate_path_and_an_old_mark_does_not() {
        let (d, base) = repo();
        let root = d.path();
        let head = code_change(root);
        write_receipt(root, &head, &receipt(root, &head, &base));
        let lanes = tempfile::tempdir().unwrap();
        let gate_lane = lanes.path().join("wt-gate");
        git(
            root,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                gate_lane.to_str().unwrap(),
                &base,
            ],
        );
        let volume = lanes.path().join("volume");
        std::fs::create_dir_all(volume.join("hylla-build-gate")).unwrap();
        std::fs::create_dir_all(gate_lane.join(".hylla")).unwrap();
        std::fs::write(gate_lane.join(gate_checkout::MARKER), "").unwrap();
        std::fs::write(
            gate_lane.join(".hylla/cargo-build.toml"),
            format!(
                "[build]\ntarget-dir = \"{}\"\n",
                volume.join("hylla-build-gate").display()
            ),
        )
        .unwrap();
        assert!(gate(root, &head).landable, "no mark yet");
        let mark = volume.join(gate_checkout::E2E_RUNNING_FILE);
        std::fs::write(&mark, "gate\n").unwrap();
        let v = gate(root, &head);
        assert!(!v.landable);
        assert!(v.line.contains("e2e job holds its mark"), "{}", v.line);
        git(root, &["switch", "-q", "-c", "rules", &base]);
        let rules = commit(
            root,
            "AGENTS.md",
            "rules
",
        );
        assert!(
            docs(root, &rules).landable,
            "AGENTS.md lands also while the gate runs"
        );

        let old = std::time::SystemTime::now()
            - std::time::Duration::from_secs(DEFAULT_GATE_MARKER_LIMIT_SECS + 60);
        std::fs::File::options()
            .write(true)
            .open(&mark)
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert!(
            gate(root, &head).landable,
            "a mark past its limit holds nothing"
        );
    }

    #[test]
    fn a_gate_checkout_whose_build_folder_cannot_be_read_refuses_the_gate_path() {
        let (d, base) = repo();
        let root = d.path();
        let head = code_change(root);
        write_receipt(root, &head, &receipt(root, &head, &base));
        let lanes = tempfile::tempdir().unwrap();
        let gate_lane = lanes.path().join("wt-gate");
        git(
            root,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                gate_lane.to_str().unwrap(),
                &base,
            ],
        );
        std::fs::create_dir_all(gate_lane.join(".hylla")).unwrap();
        std::fs::write(gate_lane.join(gate_checkout::MARKER), "").unwrap();
        let v = gate(root, &head);
        assert!(!v.landable);
        assert!(v.line.contains("names no build folder"), "{}", v.line);
        assert!(!v.line.contains(". "), "{}", v.line);
        git(root, &["switch", "-q", "-c", "rules", &base]);
        let rules = commit(root, "AGENTS.md", "rules\n");
        assert!(
            docs(root, &rules).landable,
            "the docs path does not read it"
        );
    }

    #[test]
    fn docs_only_takes_the_rules_and_prose_paths_and_nothing_else() {
        let (d, _) = repo();
        let root = d.path();
        git(root, &["switch", "-q", "-c", "rules"]);
        commit(root, "AGENTS.md", "rules\n");
        let head = commit(root, ".claude/skills/build/SKILL.md", "skill\n");
        let v = docs(root, &head);
        assert!(v.landable, "{}", v.line);
        assert_eq!(v.line, format!("gate-proof: docs-only {head} 2 path(s)"));

        let mixed = commit(root, "src/lib.rs", "pub fn e() {}\n");
        let v = docs(root, &mixed);
        assert!(!v.landable);
        assert_eq!(
            v.line,
            format!("gate-proof: not-docs-only {mixed}: src/lib.rs: not a docs or rules path")
        );
    }

    #[test]
    fn zero_changed_paths_is_not_docs_only() {
        let (d, base) = repo();
        let v = docs(d.path(), &base);
        assert!(!v.landable);
        assert!(v.line.contains("no path differs"), "{}", v.line);
    }

    #[test]
    fn the_install_script_is_not_docs_only() {
        let (d, _) = repo();
        let root = d.path();
        git(root, &["switch", "-q", "-c", "install"]);
        let head = commit(root, "scripts/stable-install.sh", "#!/bin/sh\n");
        assert!(!docs(root, &head).landable);
    }

    #[test]
    fn the_install_script_mode_takes_the_script_and_its_test_file_and_nothing_else() {
        let (d, _) = repo();
        let root = d.path();
        git(root, &["switch", "-q", "-c", "install"]);
        commit(root, "scripts/stable-install.sh", "#!/bin/sh\n");
        let head = commit(root, "scripts/stable-install.test.sh", "#!/bin/sh\n");
        let v = judge(root, Mode::InstallScript, &head).unwrap();
        assert!(v.landable, "{}", v.line);
        assert_eq!(
            v.line,
            format!("gate-proof: install-script {head} 2 path(s)")
        );

        let mixed = commit(root, "scripts/sign-stable.sh", "#!/bin/sh\n");
        let v = judge(root, Mode::InstallScript, &mixed).unwrap();
        assert!(!v.landable);
        assert_eq!(
            v.line,
            format!(
                "gate-proof: not-install-script {mixed}: scripts/sign-stable.sh: not the install script or its test file"
            )
        );
    }

    #[test]
    fn the_tooling_mode_takes_tool_paths_and_refuses_app_code_the_install_script_and_the_rules() {
        let (d, _) = repo();
        let root = d.path();
        git(root, &["switch", "-q", "-c", "tooling"]);
        commit(root, "xtask/src/a.rs", "pub fn a() {}\n");
        commit(root, ".claude/hooks/guard.sh", "#!/bin/sh\n");
        commit(root, ".hylla/lane/src/main.rs", "fn main() {}\n");
        commit(root, ".hylla/lane/README.md", "lane\n");
        commit(root, ".hylla/build-clean/src/main.rs", "fn main() {}\n");
        commit(root, ".hylla/launcher/src/main.rs", "fn main() {}\n");
        let head = commit(root, "scripts/sign-stable.sh", "#!/bin/sh\n");
        let v = judge(root, Mode::Tooling, &head).unwrap();
        assert!(v.landable, "{}", v.line);
        assert_eq!(v.line, format!("gate-proof: tooling {head} 7 path(s)"));

        for (file, text) in [
            ("src/lib.rs", "pub fn e() {}\n"),
            ("scripts/stable-install.sh", "#!/bin/sh\n"),
            ("scripts/stable-install.test.sh", "#!/bin/sh\n"),
            (".hylla/constitutions.json", "{}\n"),
            (".claude/skills/build/SKILL.md", "skill\n"),
            (".hylla/cargo-build.toml", "[build]\n"),
            (".hylla/cargo-tauri.toml", "[build]\n"),
            (".hylla/gate-checkout", ""),
            (".hylla/heavy-run.toml", "lock_root = \"/x\"\n"),
            (".hylla/lanex/src/main.rs", "fn main() {}\n"),
        ] {
            git(root, &["switch", "-q", "-C", "mixed", &head]);
            let mixed = commit(root, file, text);
            let v = judge(root, Mode::Tooling, &mixed).unwrap();
            assert!(!v.landable, "{file}: {}", v.line);
            assert_eq!(
                v.line,
                format!("gate-proof: not-tooling {mixed}: {file}: not a tooling path")
            );
        }
    }

    #[test]
    fn zero_changed_paths_is_neither_install_script_nor_tooling() {
        let (d, base) = repo();
        for mode in [Mode::InstallScript, Mode::Tooling] {
            let v = judge(d.path(), mode, &base).unwrap();
            assert!(!v.landable, "{mode:?}");
            assert!(v.line.contains("no path differs"), "{}", v.line);
        }
    }

    #[test]
    fn a_tooling_change_is_not_docs_only_and_docs_are_not_the_install_script() {
        let (d, _) = repo();
        let root = d.path();
        git(root, &["switch", "-q", "-c", "tool"]);
        let tool = commit(root, "xtask/src/a.rs", "pub fn a() {}\n");
        assert!(!docs(root, &tool).landable);
        assert!(!judge(root, Mode::InstallScript, &tool).unwrap().landable);
        git(root, &["switch", "-q", "-c", "rules", "origin/main"]);
        let rules = commit(root, "AGENTS.md", "rules\n");
        assert!(!judge(root, Mode::InstallScript, &rules).unwrap().landable);
        assert!(!judge(root, Mode::Tooling, &rules).unwrap().landable);
    }

    #[test]
    fn arguments_take_one_full_commit_id_and_an_optional_flag() {
        let h = "a".repeat(40);
        assert_eq!(
            parse_args(std::slice::from_ref(&h)).unwrap(),
            (Mode::Gate, h.clone())
        );
        assert_eq!(
            parse_args(&["--docs-only".into(), h.clone()]).unwrap(),
            (Mode::DocsOnly, h.clone())
        );
        assert_eq!(
            parse_args(&["--install-script".into(), h.clone()]).unwrap(),
            (Mode::InstallScript, h.clone())
        );
        assert_eq!(
            parse_args(&["--tooling".into(), h.clone()]).unwrap(),
            (Mode::Tooling, h.clone())
        );
        for bad in [
            vec![],
            vec!["HEAD".to_owned()],
            vec!["abc".to_owned()],
            vec!["A".repeat(40)],
            vec![h.clone(), h.clone()],
            vec!["--docs".to_owned(), h.clone()],
            vec!["--tooling".to_owned(), "--docs-only".to_owned(), h.clone()],
        ] {
            assert!(parse_args(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn an_unknown_commit_is_missing() {
        let (d, _) = repo();
        let h = "b".repeat(40);
        let v = gate(d.path(), &h);
        assert!(!v.landable);
        assert!(v.line.contains("no such commit"), "{}", v.line);
    }
}
