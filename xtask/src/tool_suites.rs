//! `cargo xtask tool-suites`: every `.claude/tools` suite, under the pinned Python.
//!
//! The tools drive this Mac's lanes, simulators and scratch volume, so their suites run in the
//! local gate only; hosted CI runs the hook suites, which guard every session (DL-533 item 5).
//! The directory is the list: a suite added beside the others runs without anyone naming it.
//! Every suite runs even after one fails, so a red one cannot hide another's verdict.
//!
//! A suite that has a real tier behind a stand-in (DL-435) must RUN it here: this step sets
//! [`REQUIRE_VAR`], and such a suite fails where it would otherwise print SKIP. Every SKIP line any
//! suite still prints is named again at the end, so none reads as a pass.

use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::ci_job::{self, PYTHON};

pub const DIR: &str = ".claude/tools";

/// Tells a suite the gate selected it, so its real tier must run (`lanes_declare_test.py`).
pub const REQUIRE_VAR: &str = "HYLLA_TOOL_SUITES_REQUIRE_REAL";

/// Every `*_test.py` in [`DIR`], sorted. None found is an error: an empty or unreadable
/// directory must not pass as "every suite green".
pub fn suites(root: &Path) -> Result<Vec<PathBuf>> {
    let dir = root.join(DIR);
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&dir).with_context(|| format!("read {}", dir.display()))? {
        let path = entry
            .with_context(|| format!("read {}", dir.display()))?
            .path();
        if path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().ends_with("_test.py"))
        {
            out.push(path);
        }
    }
    if out.is_empty() {
        bail!("no *_test.py suites in {}", dir.display());
    }
    out.sort();
    Ok(out)
}

/// What a run of the suites found: each failed suite with its status, and every SKIP line with
/// the suite that printed it.
#[derive(Debug, Default)]
pub struct Report {
    pub failed: Vec<String>,
    pub skips: Vec<String>,
}

/// Runs each suite with `python3 -B` in `root`, [`REQUIRE_VAR`] set, its output passed through
/// as it comes and every line starting `SKIP` kept.
pub fn run(root: &Path, all: &[PathBuf]) -> Result<Report> {
    let mut report = Report::default();
    for suite in all {
        let rel = suite.strip_prefix(root).unwrap_or(suite);
        println!("\n▶ python3 -B {}", rel.display());
        let mut child = Command::new("python3")
            .arg("-B")
            .arg(suite)
            .current_dir(root)
            .env(REQUIRE_VAR, "1")
            .stdout(Stdio::piped())
            .spawn()
            .with_context(|| format!("failed to spawn python3 for {}", rel.display()))?;
        let out = child.stdout.take().context("the suite's stdout")?;
        for line in BufReader::new(out).lines() {
            let line = line.with_context(|| format!("read the output of {}", rel.display()))?;
            println!("{line}");
            if line.trim_start().starts_with("SKIP") {
                report
                    .skips
                    .push(format!("{}: {}", rel.display(), line.trim()));
            }
        }
        let status = child
            .wait()
            .with_context(|| format!("wait for {}", rel.display()))?;
        if !status.success() {
            report.failed.push(format!("{} ({status})", rel.display()));
        }
    }
    Ok(report)
}

pub fn check(root: &Path) -> Result<()> {
    if !ci_job::probe(root, &PYTHON.probe) {
        bail!("python3 is not the pinned interpreter: {}", PYTHON.hint);
    }
    let all = suites(root)?;
    let report = run(root, &all)?;
    if !report.skips.is_empty() {
        println!(
            "\n{} SKIP line(s) in the tool suites — named; not a pass for these:\n  {}",
            report.skips.len(),
            report.skips.join("\n  ")
        );
    }
    if !report.failed.is_empty() {
        bail!(
            "{} of {} tool suites failed:\n  {}",
            report.failed.len(),
            all.len(),
            report.failed.join("\n  ")
        );
    }
    println!("{} tool suites green", all.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .to_path_buf()
    }

    /// Positive control: the real directory holds the suites this step exists for.
    #[test]
    fn every_tool_suite_on_disk_is_found() {
        let found = suites(&root()).unwrap();
        let names: Vec<String> = found
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        for want in ["reap_test.py", "lanes_test.py", "statusline_test.py"] {
            assert!(names.iter().any(|n| n == want), "{want}: {names:?}");
        }
        assert!(names.iter().all(|n| n.ends_with("_test.py")), "{names:?}");
        assert!(
            !names.iter().any(|n| n == "reap.py"),
            "a tool is not a suite"
        );
    }

    #[test]
    fn a_directory_with_no_suites_is_refused() {
        let dir = std::env::temp_dir().join(format!("tool-suites-empty-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(DIR)).unwrap();
        std::fs::write(dir.join(DIR).join("tool.py"), "").unwrap();
        let err = suites(&dir).unwrap_err().to_string();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(err.contains("no *_test.py suites"), "{err}");
    }

    #[test]
    fn a_missing_directory_is_refused() {
        let dir = std::env::temp_dir().join(format!("tool-suites-none-{}", std::process::id()));
        assert!(suites(&dir).is_err());
    }

    /// Suites written into a fresh root, each its body.
    fn fake_root(bodies: &[(&str, &str)]) -> (tempfile::TempDir, Vec<PathBuf>) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(DIR)).unwrap();
        for (name, body) in bodies {
            std::fs::write(dir.path().join(DIR).join(name), body).unwrap();
        }
        let all = suites(dir.path()).unwrap();
        (dir, all)
    }

    /// A suite with a real tier is told the gate requires it, and fails where it would skip.
    #[test]
    fn every_suite_is_told_its_real_tier_must_run() {
        let (dir, all) = fake_root(&[(
            "real_test.py",
            "import os, sys\n\
             if os.environ.get('HYLLA_TOOL_SUITES_REQUIRE_REAL') != '1':\n\
             \x20   print('SKIP the real tier: not required')\n\
             \x20   sys.exit(0)\n\
             sys.exit(3)\n",
        )]);
        let report = run(dir.path(), &all).unwrap();
        assert_eq!(report.skips, Vec::<String>::new(), "{report:?}");
        assert_eq!(report.failed.len(), 1, "{report:?}");
        assert!(
            report.failed[0].starts_with(".claude/tools/real_test.py"),
            "{report:?}"
        );
    }

    /// Every SKIP line is kept with the suite that printed it, and a skip alone fails nothing.
    #[test]
    fn every_skip_line_is_named_with_its_suite() {
        let (dir, all) = fake_root(&[
            (
                "a_test.py",
                "print('ran')\nprint('SKIP one: no tool here')\n",
            ),
            (
                "b_test.py",
                "print('  SKIP two: indented')\nprint('not a SKIP line')\n",
            ),
        ]);
        let report = run(dir.path(), &all).unwrap();
        assert_eq!(
            report.skips,
            [
                ".claude/tools/a_test.py: SKIP one: no tool here",
                ".claude/tools/b_test.py: SKIP two: indented",
            ],
            "{report:?}"
        );
        assert!(report.failed.is_empty(), "{report:?}");
    }
}
