//! The artifact's own `.ignore` files, read from the checked-out branch.
//!
//! A directory walk honours `.ignore` through the `ignore` crate. A branch has
//! no walk, only a tree listing, so the same files are read from the tree and
//! applied with the walk's rules: a file is out when any directory above it is
//! ignored, or when the nearest file whose patterns match it says so. A branch
//! and its checkout then yield one file set under one declaration.
//!
//! The rules come from the committed blobs, never the disk: the ingest records
//! one branch, and an uncommitted edit to `.ignore` is not part of it.

use std::collections::BTreeMap;

use camino::{Utf8Path, Utf8PathBuf};
use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

/// The file name the directory walk honours beside `.gitignore`.
pub(crate) const IGNORE_FILE: &str = ".ignore";

/// Why a committed `.ignore` cannot be applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IgnoreFileError {
    /// The root-relative path of the `.ignore` file.
    pub path: Utf8PathBuf,
    /// What is wrong with it.
    pub detail: String,
}

/// Every committed `.ignore` file of one tree, keyed by the directory it rules.
#[derive(Debug, Default)]
pub(crate) struct CommittedIgnore {
    rules: BTreeMap<Utf8PathBuf, Gitignore>,
}

impl CommittedIgnore {
    /// Parses each `.ignore` blob among `files`.
    ///
    /// A file that is not UTF-8 or holds a pattern that does not compile is
    /// refused: a declaration that silently stops excluding changes what the
    /// ingest reads.
    pub(crate) fn from_tree(
        files: &BTreeMap<Utf8PathBuf, Vec<u8>>,
    ) -> Result<Self, IgnoreFileError> {
        let mut rules = BTreeMap::new();
        for (path, blob) in files {
            if path.file_name() != Some(IGNORE_FILE) {
                continue;
            }
            let failed = |detail: String| IgnoreFileError {
                path: path.clone(),
                detail,
            };
            let text = std::str::from_utf8(blob).map_err(|e| failed(e.to_string()))?;
            // Matched against paths already made relative to `dir`, so the
            // matcher strips nothing itself.
            let mut builder = GitignoreBuilder::new(".");
            for line in text.lines() {
                builder
                    .add_line(Some(path.clone().into_std_path_buf()), line)
                    .map_err(|e| failed(e.to_string()))?;
            }
            let matcher = builder.build().map_err(|e| failed(e.to_string()))?;
            let dir = path.parent().unwrap_or(Utf8Path::new("")).to_owned();
            rules.insert(dir, matcher);
        }
        Ok(Self { rules })
    }

    /// Whether root-relative file `path` is left out.
    pub(crate) fn ignores(&self, path: &Utf8Path) -> bool {
        self.ignores_entry(path, false)
    }

    /// Whether root-relative `path`, a folder when `is_dir`, is left out.
    pub(crate) fn ignores_entry(&self, path: &Utf8Path, is_dir: bool) -> bool {
        if self.rules.is_empty() {
            return false;
        }
        // A walk never descends an ignored directory, so nothing below one
        // can be brought back.
        let mut dir = Utf8PathBuf::new();
        let parent = path.parent().unwrap_or(Utf8Path::new(""));
        for component in parent.components() {
            dir.push(component);
            if self.decide(&dir, true) {
                return true;
            }
        }
        self.decide(path, is_dir)
    }

    /// The nearest rule file with a matching pattern decides; none ignores
    /// nothing.
    fn decide(&self, path: &Utf8Path, is_dir: bool) -> bool {
        let mut ruler = path.parent();
        while let Some(dir) = ruler {
            if let Some(matcher) = self.rules.get(dir) {
                let relative = path.strip_prefix(dir).unwrap_or(path);
                match matcher.matched(relative.as_std_path(), is_dir) {
                    Match::Ignore(_) => return true,
                    Match::Whitelist(_) => return false,
                    Match::None => {}
                }
            }
            ruler = dir.parent();
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(entries: &[(&str, &str)]) -> BTreeMap<Utf8PathBuf, Vec<u8>> {
        entries
            .iter()
            .map(|(p, b)| (Utf8PathBuf::from(*p), b.as_bytes().to_vec()))
            .collect()
    }

    #[test]
    fn a_directory_pattern_excludes_everything_below_it() {
        let rules = CommittedIgnore::from_tree(&tree(&[(".ignore", "docs/evidence/\n")])).unwrap();
        assert!(rules.ignores(Utf8Path::new("docs/evidence/a.json")));
        assert!(rules.ignores(Utf8Path::new("docs/evidence/raw/deep/b.md")));
        assert!(!rules.ignores(Utf8Path::new("docs/evidence.md")));
        assert!(!rules.ignores(Utf8Path::new("docs/other/a.json")));
    }

    #[test]
    fn a_nested_file_rules_only_below_its_directory_and_wins_there() {
        let rules = CommittedIgnore::from_tree(&tree(&[
            (".ignore", "*.json\n"),
            ("app/.ignore", "!keep.json\nlocal.rs\n"),
        ]))
        .unwrap();
        assert!(rules.ignores(Utf8Path::new("x.json")));
        assert!(!rules.ignores(Utf8Path::new("app/keep.json")));
        assert!(rules.ignores(Utf8Path::new("app/drop.json")));
        assert!(rules.ignores(Utf8Path::new("app/local.rs")));
        assert!(!rules.ignores(Utf8Path::new("local.rs")));
    }

    #[test]
    fn nothing_below_an_ignored_directory_is_brought_back() {
        let rules =
            CommittedIgnore::from_tree(&tree(&[(".ignore", "gen/\n!gen/keep.rs\n")])).unwrap();
        assert!(rules.ignores(Utf8Path::new("gen/keep.rs")));
    }

    #[test]
    fn a_pattern_that_does_not_compile_is_refused_by_file() {
        let err = CommittedIgnore::from_tree(&tree(&[("sub/.ignore", "[z-a]\n")])).unwrap_err();
        assert_eq!(err.path, "sub/.ignore");
    }

    #[test]
    fn a_file_that_is_not_utf8_is_refused() {
        let mut files = BTreeMap::new();
        files.insert(Utf8PathBuf::from(".ignore"), vec![0xff, b'\n']);
        let err = CommittedIgnore::from_tree(&files).unwrap_err();
        assert_eq!(err.path, ".ignore");
    }
}
