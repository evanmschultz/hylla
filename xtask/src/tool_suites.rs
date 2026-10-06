//! `cargo xtask tool-suites`: every `.claude/tools` suite, under the pinned Python.
//!
//! The tools drive this Mac's lanes, simulators and scratch volume, so their suites run in the
//! local gate only; hosted CI runs the hook suites, which guard every session (DL-533 item 5).
//! The directory is the list: a suite added beside the others runs without anyone naming it.
//! Every suite runs even after one fails, so a red one cannot hide another's verdict.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::ci_job::{self, PYTHON};

pub const DIR: &str = ".claude/tools";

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

pub fn check(root: &Path) -> Result<()> {
    if !ci_job::probe(root, &PYTHON.probe) {
        bail!("python3 is not the pinned interpreter: {}", PYTHON.hint);
    }
    let mut failed = Vec::new();
    let all = suites(root)?;
    for suite in &all {
        let rel = suite.strip_prefix(root).unwrap_or(suite);
        println!("\n▶ python3 -B {}", rel.display());
        let status = Command::new("python3")
            .arg("-B")
            .arg(suite)
            .current_dir(root)
            .status()
            .with_context(|| format!("failed to spawn python3 for {}", rel.display()))?;
        if !status.success() {
            failed.push(format!("{} ({status})", rel.display()));
        }
    }
    if !failed.is_empty() {
        bail!(
            "{} of {} tool suites failed:\n  {}",
            failed.len(),
            all.len(),
            failed.join("\n  ")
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
}
