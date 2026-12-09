//! The artifact's own ingest ignore, `.hylla/ingest-ignore` at its root.
//!
//! It is Hylla's own file: `.ignore` and every other general-purpose ignore
//! file leave nothing out of an ingest, beside what `.gitignore` leaves out of
//! a directory walk. A branch is read from its committed blob, never the disk:
//! the ingest records one branch, and an uncommitted edit is not part of it. A
//! directory walk reads the file on disk. Both apply it by one rule: a file is
//! out when a directory above it is ignored, or when the file's own last
//! matching pattern ignores it. Patterns are relative to the root, as in a
//! root `.gitignore`. A branch and its checkout then yield one file set under
//! one declaration.

use std::collections::BTreeMap;

use camino::{Utf8Path, Utf8PathBuf};
use ignore::gitignore::{Gitignore, GitignoreBuilder};

/// The root-relative path of the ingest ignore.
pub(crate) const IGNORE_FILE: &str = ".hylla/ingest-ignore";

/// Why the ingest ignore cannot be applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IgnoreFileError {
    /// The root-relative path of the file.
    pub path: Utf8PathBuf,
    /// What is wrong with it.
    pub detail: String,
}

/// The patterns of one artifact's ingest ignore; none when it has no file.
#[derive(Debug, Default)]
pub(crate) struct CommittedIgnore {
    matcher: Option<Gitignore>,
}

impl CommittedIgnore {
    /// The ingest ignore among the blobs `files` of one tree.
    ///
    /// # Errors
    /// As [`Self::parse`].
    pub(crate) fn from_tree(
        files: &BTreeMap<Utf8PathBuf, Vec<u8>>,
    ) -> Result<Self, IgnoreFileError> {
        Self::parse(files.get(Utf8Path::new(IGNORE_FILE)).map(Vec::as_slice))
    }

    /// The ingest ignore on disk under directory `root`; none when no file
    /// is there.
    ///
    /// # Errors
    /// A file that exists but cannot be read, else as [`Self::parse`].
    pub(crate) fn from_dir(root: &Utf8Path) -> Result<Self, IgnoreFileError> {
        match std::fs::read(root.join(IGNORE_FILE)) {
            Ok(blob) => Self::parse(Some(&blob)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(IgnoreFileError {
                path: IGNORE_FILE.into(),
                detail: e.to_string(),
            }),
        }
    }

    /// Compiles the file's bytes `blob`; `None` ignores nothing.
    ///
    /// A file that is not UTF-8 or holds a pattern that does not compile is
    /// refused: a declaration that silently stops excluding changes what the
    /// ingest reads.
    fn parse(blob: Option<&[u8]>) -> Result<Self, IgnoreFileError> {
        let Some(blob) = blob else {
            return Ok(Self::default());
        };
        let failed = |detail: String| IgnoreFileError {
            path: IGNORE_FILE.into(),
            detail,
        };
        let text = std::str::from_utf8(blob).map_err(|e| failed(e.to_string()))?;
        // Matched against root-relative paths, so the matcher strips nothing
        // itself.
        let mut builder = GitignoreBuilder::new(".");
        for line in text.lines() {
            builder
                .add_line(Some(IGNORE_FILE.into()), line)
                .map_err(|e| failed(e.to_string()))?;
        }
        let matcher = builder.build().map_err(|e| failed(e.to_string()))?;
        Ok(Self {
            matcher: Some(matcher),
        })
    }

    /// Whether root-relative file `path` is left out.
    pub(crate) fn ignores(&self, path: &Utf8Path) -> bool {
        self.ignores_path(path, false)
    }

    /// Whether root-relative `path`, a folder when `is_dir`, is left out,
    /// by a directory above it or by its own last matching pattern.
    pub(crate) fn ignores_path(&self, path: &Utf8Path, is_dir: bool) -> bool {
        if self.matcher.is_none() {
            return false;
        }
        // A walk never descends an ignored directory, so nothing below one
        // can be brought back.
        let mut dir = Utf8PathBuf::new();
        let parent = path.parent().unwrap_or(Utf8Path::new(""));
        for component in parent.components() {
            dir.push(component);
            if self.ignores_entry(&dir, true) {
                return true;
            }
        }
        self.ignores_entry(path, is_dir)
    }

    /// Whether root-relative `path` is left out by its own last matching
    /// pattern, whatever its directories say: a walk that does not descend an
    /// ignored directory asks this of each entry.
    pub(crate) fn ignores_entry(&self, path: &Utf8Path, is_dir: bool) -> bool {
        self.matcher
            .as_ref()
            .is_some_and(|m| m.matched(path.as_std_path(), is_dir).is_ignore())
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

    /// Only the root `.hylla/ingest-ignore` declares what an ingest leaves
    /// out: `.ignore`, a general-purpose file other tools read, declares
    /// nothing, and neither does a `.hylla/` folder below the root.
    #[test]
    fn only_the_root_hylla_ingest_ignore_leaves_files_out() {
        for (case, file, ignored) in [
            ("the root ingest ignore", ".hylla/ingest-ignore", true),
            ("a root .ignore", ".ignore", false),
            ("a nested .ignore", "app/.ignore", false),
            ("a nested ingest ignore", "app/.hylla/ingest-ignore", false),
        ] {
            let rules = CommittedIgnore::from_tree(&tree(&[(file, "x.rs\n")])).unwrap();
            for path in ["x.rs", "app/x.rs"] {
                assert_eq!(
                    rules.ignores(Utf8Path::new(path)),
                    ignored,
                    "{case}: {path}"
                );
            }
        }
    }

    #[test]
    fn a_directory_pattern_excludes_everything_below_it() {
        let rules =
            CommittedIgnore::from_tree(&tree(&[(".hylla/ingest-ignore", "docs/evidence/\n")]))
                .unwrap();
        assert!(rules.ignores(Utf8Path::new("docs/evidence/a.json")));
        assert!(rules.ignores(Utf8Path::new("docs/evidence/raw/deep/b.md")));
        assert!(!rules.ignores(Utf8Path::new("docs/evidence.md")));
        assert!(!rules.ignores(Utf8Path::new("docs/other/a.json")));
    }

    /// Patterns are relative to the root, not to the `.hylla` folder that
    /// holds the file, and a later negation brings a file back.
    #[test]
    fn patterns_rule_from_the_root_and_a_negation_brings_a_file_back() {
        let rules = CommittedIgnore::from_tree(&tree(&[(
            ".hylla/ingest-ignore",
            "*.json\n!app/keep.json\napp/local.rs\n",
        )]))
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
            CommittedIgnore::from_tree(&tree(&[(".hylla/ingest-ignore", "gen/\n!gen/keep.rs\n")]))
                .unwrap();
        assert!(rules.ignores(Utf8Path::new("gen/keep.rs")));
    }

    #[test]
    fn a_pattern_that_does_not_compile_is_refused_by_file() {
        let err =
            CommittedIgnore::from_tree(&tree(&[(".hylla/ingest-ignore", "[z-a]\n")])).unwrap_err();
        assert_eq!(err.path, ".hylla/ingest-ignore");
    }

    #[test]
    fn a_file_that_is_not_utf8_is_refused() {
        let mut files = BTreeMap::new();
        files.insert(Utf8PathBuf::from(".hylla/ingest-ignore"), vec![0xff, b'\n']);
        let err = CommittedIgnore::from_tree(&files).unwrap_err();
        assert_eq!(err.path, ".hylla/ingest-ignore");
    }
}
