//! Case-collision guard: no two tracked paths may differ only by letter case.
//!
//! macOS and Windows checkouts are case-insensitive by default, so two such paths check out as
//! ONE file there — whichever git writes last wins, silently, and the tree a Mac contributor
//! tests is not the tree Linux CI tests. Directory prefixes count too: `Docs/a` and `docs/b` land
//! in one directory.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

/// Groups of spellings that fold to the same path, each sorted, groups sorted.
pub fn collisions<S: AsRef<str>>(paths: &[S]) -> Vec<Vec<String>> {
    let mut folded: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for p in paths {
        let p = p.as_ref();
        let ends = p
            .match_indices('/')
            .map(|(i, _)| i)
            .chain(std::iter::once(p.len()));
        for end in ends {
            let spelled = &p[..end];
            if spelled.is_empty() {
                continue;
            }
            let seen = folded.entry(spelled.to_lowercase()).or_default();
            if !seen.iter().any(|s| s == spelled) {
                seen.push(spelled.to_owned());
            }
        }
    }
    folded
        .into_values()
        .filter(|v| v.len() > 1)
        .map(|mut v| {
            v.sort();
            v
        })
        .collect()
}

pub fn check(root: &Path) -> Result<()> {
    let out = Command::new("git")
        .args(["ls-files", "-z"])
        .current_dir(root)
        .output()
        .context("failed to spawn `git ls-files`")?;
    if !out.status.success() {
        bail!(
            "`git ls-files` exited with {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let text = String::from_utf8(out.stdout).context("`git ls-files` printed non-UTF-8")?;
    let paths: Vec<&str> = text.split('\0').filter(|p| !p.is_empty()).collect();
    if paths.is_empty() {
        bail!("`git ls-files` listed no tracked paths; refusing to report a clean tree");
    }
    let groups = collisions(&paths);
    if groups.is_empty() {
        println!("case collisions: none among {} tracked paths", paths.len());
        return Ok(());
    }
    eprintln!(
        "\x1b[31mcase collisions: {} group(s) of tracked paths differ only by case; a \
         case-insensitive checkout keeps one of each:\x1b[0m",
        groups.len()
    );
    for g in &groups {
        eprintln!("  {}", g.join("  |  "));
    }
    bail!("{} case collision(s), listed above", groups.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinct_paths_do_not_collide() {
        assert!(collisions(&["a/b.rs", "a/c.rs", "B/d.rs", "readme.md"]).is_empty());
    }

    #[test]
    fn two_files_differing_only_by_case_collide() {
        assert_eq!(
            collisions(&["docs/Readme.md", "docs/README.md", "x"]),
            [vec![
                "docs/README.md".to_owned(),
                "docs/Readme.md".to_owned()
            ]]
        );
    }

    #[test]
    fn directories_differing_only_by_case_collide() {
        assert_eq!(
            collisions(&["Docs/a.md", "docs/b.md"]),
            [vec!["Docs".to_owned(), "docs".to_owned()]]
        );
    }

    #[test]
    fn non_ascii_letters_fold_too() {
        assert_eq!(collisions(&["Ärger.md", "ärger.md"]).len(), 1);
    }

    #[test]
    fn the_real_tree_has_no_collisions() {
        check(&crate::workspace_root().unwrap()).unwrap();
    }

    #[test]
    fn check_fails_on_a_repo_that_tracks_a_collision() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        let git = |args: &[&str]| {
            let s = Command::new("git")
                .args(["-c", "core.ignorecase=false"])
                .args(args)
                .current_dir(repo)
                .status()
                .unwrap();
            assert!(s.success(), "git {args:?}");
        };
        git(&["init", "-q"]);
        std::fs::write(repo.join("a.txt"), "x").unwrap();
        git(&["add", "a.txt"]);
        // A second index entry for the same blob under another case, without touching the FS:
        // the state a case-sensitive checkout pushes and a Mac then checks out.
        let blob = Command::new("git")
            .args(["hash-object", "a.txt"])
            .current_dir(repo)
            .output()
            .unwrap();
        let blob = String::from_utf8(blob.stdout).unwrap();
        git(&[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("100644,{},A.txt", blob.trim()),
        ]);
        let err = check(repo).unwrap_err();
        assert!(format!("{err:#}").contains("1 case collision"), "{err:#}");
    }
}
