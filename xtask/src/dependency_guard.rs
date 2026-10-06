//! The dependency guard: a pull request that changes dependency state needs the maintainer's yes.
//!
//! One rule, two runners. The hosted job is an inline script, because it must never run code from
//! the branch it judges: building xtask there takes a checkout and a toolchain, and hands the job
//! to the pull request's own code. So the script cannot call [`decide`]. Instead `workflow_drift`
//! holds the script's path pattern to [`shell_pattern`], and the tests here run the script itself
//! against [`decide`] over one table of paths and one table of decisions.
//!
//! The hosted script also refuses a file listing the API may have cut short. A local diff is never
//! cut, so that arm has no counterpart here.

use std::fmt;
use std::path::Path;

use anyhow::{Context, Result};

use crate::ci_job;

/// The `ci-job` name, which is also the hosted job's id.
pub const JOB: &str = "dependency-guard";
/// The label that is the maintainer's yes to one pull request's dependency change.
pub const APPROVAL_LABEL: &str = "dependency-approved";
/// What a local change set is measured against: a pull request targets `main`, so an upstream
/// branch would show only the commits not yet pushed.
const BASE: &str = "origin/main";

/// File names that are dependency state in whatever directory they sit: a manifest, a lockfile, a
/// toolchain pin, or a file deciding which advisories, licences and registries are accepted.
pub const ANYWHERE: [&str; 9] = [
    "Cargo.toml",
    "Cargo.lock",
    "package.json",
    "pnpm-lock.yaml",
    "pnpm-workspace.yaml",
    "rust-toolchain.toml",
    "deny.toml",
    "osv-scanner.toml",
    ".npmrc",
];
/// Files that are dependency state only at this root-relative path.
pub const AT_PATH: [&str; 1] = [".github/dependabot.yml"];

/// Whether a change to `path` (root-relative, `/`-separated) is a dependency change.
pub fn is_dependency_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    ANYWHERE.contains(&name) || AT_PATH.contains(&path)
}

/// `literal` as an extended regular expression matching only itself.
fn ere_literal(literal: &str) -> String {
    let mut out = String::new();
    for c in literal.chars() {
        if r".[]()*+?{}|^$\".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The extended regular expression the hosted script hands `grep -E`, built from the same two
/// lists [`is_dependency_file`] reads, so the script's pattern has nothing of its own to drift.
pub fn shell_pattern() -> String {
    let names: Vec<String> = ANYWHERE.iter().map(|n| ere_literal(n)).collect();
    let mut out = format!("(^|/)({})$", names.join("|"));
    for p in AT_PATH {
        out.push_str(&format!("|^{}$", ere_literal(p)));
    }
    out
}

/// What `workflow_drift` holds the hosted job's script to: its one `pattern=` is
/// [`shell_pattern`], byte for byte. A second assignment is refused because the last one is the
/// one `grep` reads.
pub fn script_problems(script: &str) -> Vec<String> {
    let want = format!("pattern='{}'", shell_pattern());
    let set: Vec<&str> = script
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("pattern="))
        .collect();
    if set == [want.as_str()] {
        return Vec::new();
    }
    vec![format!(
        "must set its path pattern once, as `{want}` (built from the lists in \
         xtask/src/dependency_guard.rs, which `ci-job {JOB}` reads too); found {set:?}"
    )]
}

/// One pull request, as the guard sees it.
pub struct PullRequest<'a> {
    /// Every changed path, root-relative.
    pub files: &'a [String],
    pub author: &'a str,
    pub owner: &'a str,
    /// Whether [`APPROVAL_LABEL`] is on it.
    pub approved: bool,
}

/// Why a pull request passes. Each carries the dependency files it changed.
#[derive(Debug, PartialEq, Eq)]
pub enum Cleared {
    NoDependencyFile,
    Maintainer(Vec<String>),
    Approved(Vec<String>),
}

impl Cleared {
    /// The line the hosted script prints for the same outcome.
    pub fn reason(&self) -> &'static str {
        match self {
            Cleared::NoDependencyFile => "No dependency file changed.",
            Cleared::Maintainer(_) => "Opened by the maintainer.",
            Cleared::Approved(_) => "The maintainer added the dependency-approved label.",
        }
    }

    pub fn files(&self) -> &[String] {
        match self {
            Cleared::NoDependencyFile => &[],
            Cleared::Maintainer(f) | Cleared::Approved(f) => f,
        }
    }
}

/// A dependency change nobody with the right to make it has said yes to.
#[derive(Debug, PartialEq, Eq)]
pub struct Refused {
    pub files: Vec<String>,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "this pull request changes dependencies ({}), and only the maintainer does that: it \
             fails until the maintainer adds the `{APPROVAL_LABEL}` label",
            self.files.join(", ")
        )
    }
}

impl std::error::Error for Refused {}

/// The guard's whole decision.
pub fn decide(pr: &PullRequest<'_>) -> std::result::Result<Cleared, Refused> {
    let files: Vec<String> = pr
        .files
        .iter()
        .filter(|f| is_dependency_file(f))
        .cloned()
        .collect();
    if files.is_empty() {
        Ok(Cleared::NoDependencyFile)
    } else if pr.author == pr.owner {
        Ok(Cleared::Maintainer(files))
    } else if pr.approved {
        Ok(Cleared::Approved(files))
    } else {
        Err(Refused { files })
    }
}

/// What a local run reports for `cleared`, which it reached standing as the maintainer: the
/// dependency files, and what the same change meets from anyone else — asked of [`decide`], so
/// the report cannot promise something the hosted job does not do.
fn local_report(cleared: &Cleared, files: &[String]) -> String {
    let mut out = String::new();
    if !cleared.files().is_empty() {
        out.push_str("Dependency files changed:\n");
        for f in cleared.files() {
            out.push_str(&format!("  {f}\n"));
        }
    }
    out.push_str(cleared.reason());
    let stranger = decide(&PullRequest {
        files,
        author: "someone else",
        owner: "the maintainer",
        approved: false,
    });
    if let Err(refused) = stranger {
        out.push_str(&format!(
            "\nA local run stands as the maintainer, so this passes here.\nFrom anyone else, a \
             pull request with these {} file(s) fails until the maintainer adds the \
             `{APPROVAL_LABEL}` label.",
            refused.files.len()
        ));
    }
    out
}

/// `ci-job dependency-guard`: the hosted decision over the change set a pull request from this
/// tree would carry. The working tree is compared, as `ci-job changed` does, so an uncommitted
/// manifest edit is named before it is committed.
pub fn check(root: &Path) -> Result<()> {
    let base = ci_job::git(root, &["merge-base", "HEAD", BASE])?.with_context(|| {
        format!(
            "dependency guard: no merge base with {BASE}, so the change set a pull request would \
             carry cannot be computed; fetch it with `git fetch origin main`"
        )
    })?;
    let files = ci_job::changed_files(root, &[&base])?;
    println!(
        "dependency guard: {} file(s) differ from {} (the merge base with {BASE})",
        files.len(),
        &base[..base.len().min(12)]
    );
    // Whoever runs this locally is the one who would open the pull request; the guard exists for
    // everyone else, so the report says what they would meet.
    let local = "local run";
    let cleared = decide(&PullRequest {
        files: &files,
        author: local,
        owner: local,
        approved: false,
    })?;
    println!("{}", local_report(&cleared, &files));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ci_job::DEPENDENCY_GUARD_WORKFLOW;
    use crate::workflow_drift;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    const COUNT: [&str; 13] = [
        "Cargo.toml",
        "crates/a/Cargo.toml",
        "Cargo.lock",
        "app/src-tauri/Cargo.lock",
        "app/package.json",
        "mobile/pnpm-lock.yaml",
        "app/pnpm-workspace.yaml",
        "rust-toolchain.toml",
        "deny.toml",
        "osv-scanner.toml",
        "app/.npmrc",
        ".npmrc",
        ".github/dependabot.yml",
    ];
    const DO_NOT_COUNT: [&str; 9] = [
        "docs/package.json.md",
        "src/notCargo.toml",
        "notCargo.toml",
        "README.md",
        "Cargo.toml.bak",
        "CargoXtoml",
        "app/npmrc",
        // Rooted: the same name elsewhere configures nothing.
        "docs/.github/dependabot.yml",
        ".github/dependabot.yml.md",
    ];

    fn owned(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn the_path_rule_counts_dependency_files_and_nothing_else() {
        for p in COUNT {
            assert!(is_dependency_file(p), "{p} must count");
        }
        for p in DO_NOT_COUNT {
            assert!(!is_dependency_file(p), "{p} must not count");
        }
    }

    #[test]
    fn the_decision_table() {
        let dep = owned(&["src/lib.rs", "Cargo.lock", "app/package.json"]);
        let named = owned(&["Cargo.lock", "app/package.json"]);
        let plain = owned(&["src/lib.rs", "README.md"]);
        let ask = |files: &[String], author: &str, approved: bool| {
            decide(&PullRequest {
                files,
                author,
                owner: "owner",
                approved,
            })
        };
        // No dependency file passes for anyone, labelled or not.
        for (author, approved) in [("owner", false), ("other", false), ("other", true)] {
            assert_eq!(ask(&plain, author, approved), Ok(Cleared::NoDependencyFile));
        }
        assert_eq!(
            ask(&dep, "owner", false),
            Ok(Cleared::Maintainer(named.clone()))
        );
        assert_eq!(
            ask(&dep, "other", true),
            Ok(Cleared::Approved(named.clone()))
        );
        let refused = ask(&dep, "other", false).unwrap_err();
        assert_eq!(refused.files, named);
        let said = refused.to_string();
        for f in &named {
            assert!(said.contains(f.as_str()), "{said}");
        }
        assert!(said.contains(APPROVAL_LABEL), "{said}");
        assert!(!said.contains("src/lib.rs"), "{said}");
    }

    #[test]
    fn a_local_run_names_the_files_and_says_what_anyone_else_would_meet() {
        let files = owned(&["src/lib.rs", "Cargo.lock"]);
        let said = local_report(&Cleared::Maintainer(owned(&["Cargo.lock"])), &files);
        assert!(said.contains("  Cargo.lock"), "{said}");
        assert!(!said.contains("src/lib.rs\n"), "{said}");
        assert!(said.contains(APPROVAL_LABEL), "{said}");
        let none = local_report(&Cleared::NoDependencyFile, &owned(&["src/lib.rs"]));
        assert!(none.contains("No dependency file changed."), "{none}");
        assert!(!none.contains(APPROVAL_LABEL), "{none}");
    }

    /// The hosted job's script, read out of the workflow file.
    fn script() -> String {
        let root = crate::workspace_root().unwrap();
        let src = std::fs::read_to_string(root.join(DEPENDENCY_GUARD_WORKFLOW)).unwrap();
        let wf = workflow_drift::parse(&src).unwrap();
        let job = wf
            .jobs
            .iter()
            .find(|j| j.id == JOB)
            .unwrap_or_else(|| panic!("{DEPENDENCY_GUARD_WORKFLOW} has no job `{JOB}`"));
        let runs: Vec<&str> = job.steps.iter().filter_map(|s| s.run.as_deref()).collect();
        assert_eq!(runs.len(), 1, "the job is not one script");
        runs[0].to_owned()
    }

    struct Hosted {
        passed: bool,
        output: String,
        gh_args: String,
    }

    /// A runner for the hosted script: `gh` answers a file listing in place of the GitHub API,
    /// the one thing outside this repository the script reaches. One `gh` serves every run,
    /// because macOS inspects each newly written executable before its first exec.
    struct Rig {
        dir: tempfile::TempDir,
    }

    impl Rig {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let bin = dir.path().join("bin");
            std::fs::create_dir(&bin).unwrap();
            let gh = bin.join("gh");
            std::fs::write(
                &gh,
                "#!/bin/sh\nprintf '%s\\n' \"$*\" > \"$GH_ARGS\"\ncat \"$GH_FILES\"\n",
            )
            .unwrap();
            std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
            Rig { dir }
        }

        /// Runs `script` the way the runner runs a `run:` step, `bash -e <file>`, in a directory
        /// of its own.
        fn run(&self, script: &str, pr: &PullRequest<'_>) -> Hosted {
            let d = self.dir.path();
            let work = tempfile::tempdir_in(d).unwrap();
            let listing = work.path().join("listing");
            let lines: String = pr.files.iter().map(|f| format!("{f}\n")).collect();
            std::fs::write(&listing, lines).unwrap();
            let file = work.path().join("guard.sh");
            std::fs::write(&file, script).unwrap();
            let args = work.path().join("gh-args");
            let cwd = work.path().join("cwd");
            std::fs::create_dir(&cwd).unwrap();
            let out = Command::new("bash")
                .arg("-e")
                .arg(&file)
                .current_dir(&cwd)
                .env_clear()
                .env("PATH", format!("{}:/usr/bin:/bin", d.join("bin").display()))
                .env("GH_TOKEN", "unused")
                .env("GH_FILES", &listing)
                .env("GH_ARGS", &args)
                .env("REPO", "owner/repo")
                .env("PR", "7")
                .env("AUTHOR", pr.author)
                .env("OWNER", pr.owner)
                .env("APPROVED", if pr.approved { "true" } else { "false" })
                .output()
                .expect("bash runs the hosted script");
            Hosted {
                passed: out.status.success(),
                output: format!(
                    "{}{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                ),
                gh_args: std::fs::read_to_string(&args).unwrap_or_default(),
            }
        }
    }

    /// Every case where `script` and [`decide`] answer differently: each table path alone from a
    /// stranger with no label, where the verdict IS the path rule, then the decision table.
    fn disagreements(rig: &Rig, script: &str) -> Vec<String> {
        let mut cases: Vec<(Vec<String>, &str, bool)> = COUNT
            .iter()
            .chain(DO_NOT_COUNT.iter())
            .map(|p| (owned(&[p]), "other", false))
            .collect();
        let dep = owned(&["src/lib.rs", "crates/a/Cargo.toml", "mobile/pnpm-lock.yaml"]);
        let plain = owned(&["src/lib.rs", "docs/package.json.md"]);
        for files in [dep, plain, Vec::new()] {
            for (author, approved) in [
                ("owner", false),
                ("owner", true),
                ("other", true),
                ("other", false),
            ] {
                cases.push((files.clone(), author, approved));
            }
        }
        let mut out = Vec::new();
        for (files, author, approved) in cases {
            let pr = PullRequest {
                files: &files,
                author,
                owner: "owner",
                approved,
            };
            let h = rig.run(script, &pr);
            let case = format!("{files:?} from {author}, label {approved}");
            match decide(&pr) {
                Ok(c) => {
                    if !h.passed {
                        out.push(format!("{case}: the script refuses, the rule passes"));
                    } else if !h.output.contains(c.reason()) {
                        out.push(format!("{case}: no `{}` in {:?}", c.reason(), h.output));
                    }
                    for f in c.files() {
                        if !h.output.contains(&format!("  {f}\n")) {
                            out.push(format!("{case}: the script does not name {f}"));
                        }
                    }
                }
                Err(r) => {
                    if h.passed {
                        out.push(format!("{case}: the script passes, the rule refuses"));
                    } else if !h.output.contains("::error::") {
                        out.push(format!("{case}: red without an error line: {:?}", h.output));
                    }
                    for f in &r.files {
                        if !h.output.contains(&format!("  {f}\n")) {
                            out.push(format!("{case}: the script does not name {f}"));
                        }
                    }
                }
            }
        }
        out
    }

    #[test]
    fn the_hosted_script_and_the_rule_decide_alike() {
        let d = disagreements(&Rig::new(), &script());
        assert!(d.is_empty(), "{d:#?}");
    }

    /// The control on the check above: a script that decides differently is caught, whichever
    /// half of the decision moved.
    #[test]
    fn the_agreement_check_catches_a_script_that_decides_differently() {
        let real = script();
        let rig = Rig::new();
        // The mutations mean nothing unless the unmutated script agrees.
        assert_eq!(disagreements(&rig, &real), Vec::<String>::new());
        for (from, to) in [
            // A file the script stops counting.
            ("Cargo\\.lock|", ""),
            ("|\\.npmrc)", ")"),
            // Only the root's files.
            ("(^|/)(", "^("),
            // A name matched anywhere in a path.
            (")$|^", ")|^"),
            ("\"$APPROVED\" = \"true\"", "\"$APPROVED\" = \"false\""),
            ("\"$AUTHOR\" = \"$OWNER\"", "\"$AUTHOR\" != \"$OWNER\""),
            ("::error::This pull request changes dependencies", "note"),
        ] {
            assert!(real.contains(from), "mutation anchor `{from}` is absent");
            let d = disagreements(&rig, &real.replacen(from, to, 1));
            assert!(!d.is_empty(), "`{from}` -> `{to}` went unnoticed");
        }
        // The final refusal turned into a pass.
        let at = real.rfind("exit 1").expect("the script refuses somewhere");
        let open = format!("{}exit 0{}", &real[..at], &real[at + 6..]);
        assert!(!disagreements(&rig, &open).is_empty());
    }

    #[test]
    fn the_hosted_script_asks_the_api_for_this_pull_request_and_refuses_a_cut_listing() {
        let real = script();
        let rig = Rig::new();
        let ask = |n: usize| {
            let files: Vec<String> = (0..n).map(|i| format!("src/f{i}.rs")).collect();
            rig.run(
                &real,
                &PullRequest {
                    files: &files,
                    author: "owner",
                    owner: "owner",
                    approved: true,
                },
            )
        };
        let under = ask(2999);
        assert!(under.passed, "{}", under.output);
        assert_eq!(
            under.gh_args.trim(),
            "api --paginate repos/owner/repo/pulls/7/files --jq .[].filename"
        );
        // Nobody's yes clears a listing that may be missing the dependency file.
        let cut = ask(3000);
        assert!(!cut.passed, "{}", cut.output);
        assert!(cut.output.contains("too many files"), "{}", cut.output);
    }

    #[test]
    fn the_script_pattern_is_built_from_the_one_list() {
        let real = script();
        assert_eq!(script_problems(&real), Vec::<String>::new());
        let other = real.replacen("deny\\.toml|", "", 1);
        assert_ne!(other, real);
        let p = script_problems(&other);
        assert!(p.iter().any(|m| m.contains("pattern=")), "{p:?}");
        // A second assignment below the first is the one the script would use.
        let twice = format!("{real}\npattern='^$'\n");
        assert!(!script_problems(&twice).is_empty());
        assert!(!script_problems("echo no pattern here").is_empty());
    }
}
