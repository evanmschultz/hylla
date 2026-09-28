//! Fails when a test run left coverage output or a Hylla data dir inside the source tree.
//!
//! Both are gitignored, so `git status` never shows them and they grow unseen. The walk therefore
//! reads the filesystem, ignored files included, and runs after the suites that could have
//! written them.
//!
//! What counts as a leak:
//! - any `*.profraw` file. An instrumented binary writes one into its working dir when it runs
//!   without `LLVM_PROFILE_FILE`, so a file here means some process lost that variable.
//! - any `.hylla` dir below the root. A Hylla host that fell back to a path under its working dir
//!   writes its data there. The root `.hylla/` is the checkout's own local state, so it is skipped.
//!
//! Build output and installed packages are not source and are never walked.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

/// Directory names never walked: build output, installed packages, git's own store.
const SKIPPED_DIRS: [&str; 3] = ["target", "node_modules", ".git"];

/// The data dir name a Hylla host writes under its working dir when it falls back to one.
const DATA_DIR: &str = ".hylla";

/// What an instrumented binary writes when it runs.
const PROFILE_EXT: &str = "profraw";

/// Walk `root` and fail naming every leaked file and data dir.
pub fn check(root: &Path) -> Result<()> {
    let leaks = find(root)?;
    if leaks.is_empty() {
        println!("tree-leaks: no .profraw file and no nested .hylla dir under the source tree");
        return Ok(());
    }
    let mut list = String::new();
    for leak in &leaks {
        let shown = leak.strip_prefix(root).unwrap_or(leak);
        list.push_str(&format!("\n  {}", shown.display()));
    }
    bail!(
        "tree-leaks: a run wrote into the source tree ({} found):{list}\n\
         A .profraw means a process ran without LLVM_PROFILE_FILE.\n\
         A .hylla dir means a Hylla host used its working dir as its data dir.\n\
         Find the writer and point it at the scratch root, then delete these.",
        leaks.len()
    )
}

/// Every leak under `root`, sorted so the report is stable.
fn find(root: &Path) -> Result<Vec<PathBuf>> {
    let mut leaks = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries =
            std::fs::read_dir(&dir).with_context(|| format!("read dir {}", dir.display()))?;
        for entry in entries {
            let entry = entry.with_context(|| format!("read an entry of {}", dir.display()))?;
            // Not followed: a symlink can point outside the tree, or back into it.
            let kind = entry
                .file_type()
                .with_context(|| format!("stat {}", entry.path().display()))?;
            let name = entry.file_name();
            let path = entry.path();
            if kind.is_dir() {
                if SKIPPED_DIRS.iter().any(|s| name == *s) {
                    continue;
                }
                if name == DATA_DIR {
                    if dir != root {
                        leaks.push(path);
                    }
                    continue;
                }
                stack.push(path);
            } else if kind.is_file() && path.extension().is_some_and(|e| e == PROFILE_EXT) {
                leaks.push(path);
            }
        }
    }
    leaks.sort();
    Ok(leaks)
}

/// Whether `check` behaves as this module's check: red on a tree holding a leak and naming it,
/// green on a clean one. A gate that wires this check in proves it by behaviour, so replacing the
/// step with another function fails the same as deleting it.
#[cfg(test)]
pub(crate) fn behaves_as_the_leak_check(check: fn(&Path) -> Result<()>) -> bool {
    let clean = tempfile::tempdir().expect("tempdir");
    let leaky = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(leaky.path().join("crates/a")).expect("mkdir");
    std::fs::write(leaky.path().join("crates/a/default_1.profraw"), "x").expect("write");
    let names_the_leak = check(leaky.path())
        .err()
        .is_some_and(|e| e.to_string().contains("crates/a/default_1.profraw"));
    names_the_leak && check(clean.path()).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The control on [`behaves_as_the_leak_check`]: it accepts this check and refuses others.
    #[test]
    fn the_behaviour_probe_tells_the_leak_check_from_another() {
        fn always_green(_: &Path) -> Result<()> {
            Ok(())
        }
        fn always_red(_: &Path) -> Result<()> {
            bail!("red")
        }
        assert!(behaves_as_the_leak_check(check));
        assert!(!behaves_as_the_leak_check(always_green));
        assert!(!behaves_as_the_leak_check(always_red));
    }

    fn tree() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("crates/a/src")).expect("mkdir");
        std::fs::write(dir.path().join("crates/a/src/lib.rs"), "").expect("write");
        dir
    }

    #[test]
    fn a_clean_tree_passes() {
        let dir = tree();
        check(dir.path()).expect("nothing leaked");
    }

    #[test]
    fn a_profraw_in_a_crate_dir_fails_and_is_named() {
        let dir = tree();
        std::fs::write(dir.path().join("crates/a/default_1_2.profraw"), "x").expect("write");
        let err = check(dir.path()).expect_err("a profraw leaked");
        assert!(
            err.to_string().contains("crates/a/default_1_2.profraw"),
            "{err}"
        );
    }

    #[test]
    fn a_nested_hylla_data_dir_fails_and_is_named() {
        let dir = tree();
        std::fs::create_dir_all(dir.path().join("crates/a/.hylla/blobs/blobs")).expect("mkdir");
        let err = check(dir.path()).expect_err("a data dir leaked");
        assert!(err.to_string().contains("crates/a/.hylla"), "{err}");
    }

    /// The root `.hylla/` is local state the checkout keeps on purpose; only a nested one leaks.
    #[test]
    fn the_root_hylla_dir_is_not_a_leak() {
        let dir = tree();
        std::fs::create_dir_all(dir.path().join(".hylla/blobs")).expect("mkdir");
        check(dir.path()).expect("the root .hylla is the checkout's own");
    }

    /// Build output is where profraw belongs; walking it would fail every coverage run.
    #[test]
    fn build_output_and_packages_are_not_walked() {
        let dir = tree();
        for skipped in ["target/llvm-cov-target", "app/node_modules/x"] {
            let d = dir.path().join(skipped);
            std::fs::create_dir_all(&d).expect("mkdir");
            std::fs::write(d.join("a.profraw"), "x").expect("write");
        }
        check(dir.path()).expect("build output and packages are skipped");
    }

    /// A symlink is not followed, so a dir outside the tree is never reported as a leak in it.
    #[cfg(unix)]
    #[test]
    fn a_symlinked_dir_is_not_followed() {
        let dir = tree();
        let outside = tempfile::tempdir().expect("tempdir");
        std::fs::write(outside.path().join("b.profraw"), "x").expect("write");
        std::os::unix::fs::symlink(outside.path(), dir.path().join("crates/a/link"))
            .expect("symlink");
        check(dir.path()).expect("a link out of the tree is not walked");
    }
}
