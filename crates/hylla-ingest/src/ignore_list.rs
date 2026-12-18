//! The ignore list ONE ingest call declares, beyond `.gitignore`.
//!
//! Gitignore syntax, because it is the syntax every user already writes. It is
//! per call and never stored: an ingest that needs it must say so every time,
//! so nothing is an invisible default.

use camino::Utf8Path;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

/// A pattern the call declared that is not valid gitignore syntax.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, serde::Serialize)]
#[error("ignore pattern {pattern:?} is not valid gitignore syntax: {reason}")]
pub struct CallIgnoreError {
    /// The pattern exactly as declared.
    pub pattern: String,
    /// The matcher's own reason.
    pub reason: String,
}

/// The call's ignore patterns, matched against root-relative paths.
#[derive(Debug, Clone)]
pub struct CallIgnore {
    patterns: Vec<String>,
    matcher: Gitignore,
}

impl CallIgnore {
    /// No patterns: every walked file is kept.
    #[must_use]
    pub fn none() -> Self {
        Self {
            patterns: Vec::new(),
            matcher: Gitignore::empty(),
        }
    }

    /// Compiles `lines`, one gitignore pattern each. Blank lines are dropped.
    ///
    /// # Errors
    /// [`CallIgnoreError`] naming the first pattern that does not compile.
    pub fn new<S: AsRef<str>>(lines: &[S]) -> Result<Self, CallIgnoreError> {
        let mut builder = GitignoreBuilder::new("");
        let mut patterns = Vec::new();
        for line in lines {
            let line = line.as_ref().trim();
            if line.is_empty() {
                continue;
            }
            builder.add_line(None, line).map_err(|e| CallIgnoreError {
                pattern: line.to_owned(),
                reason: e.to_string(),
            })?;
            patterns.push(line.to_owned());
        }
        let matcher = builder.build().map_err(|e| CallIgnoreError {
            pattern: patterns.join(", "),
            reason: e.to_string(),
        })?;
        Ok(Self { patterns, matcher })
    }

    /// The declared patterns, for the report.
    #[must_use]
    pub fn patterns(&self) -> &[String] {
        &self.patterns
    }

    /// Whether root-relative file `path`, or a directory above it, is ignored.
    #[must_use]
    pub fn ignores(&self, path: &Utf8Path) -> bool {
        self.ignores_entry(path, false)
    }

    /// Whether root-relative `path`, a folder when `is_dir`, or a folder
    /// above it, is ignored.
    #[must_use]
    pub(crate) fn ignores_entry(&self, path: &Utf8Path, is_dir: bool) -> bool {
        if self.patterns.is_empty() || path.is_absolute() {
            return false;
        }
        self.matcher
            .matched_path_or_any_parents(path.as_std_path(), is_dir)
            .is_ignore()
    }
}

impl Default for CallIgnore {
    fn default() -> Self {
        Self::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ignores(lines: &[&str], path: &str) -> bool {
        CallIgnore::new(lines)
            .expect("patterns compile")
            .ignores(Utf8Path::new(path))
    }

    #[test]
    fn pattern_matches_root_relative_path_and_parents() {
        assert!(ignores(&["*.jl"], "solver.jl"));
        assert!(ignores(&["*.jl"], "deep/nested/solver.jl"));
        assert!(ignores(&["vendored/"], "vendored/a/b.rs"));
        assert!(ignores(&["/docs"], "docs/x.md"));
        assert!(!ignores(&["/docs"], "src/docs/x.md"));
        assert!(!ignores(&["*.jl"], "solver.rs"));
        assert!(!ignores(&["*.jl", "!keep.jl"], "keep.jl"));
        assert!(!CallIgnore::none().ignores(Utf8Path::new("solver.jl")));
    }

    #[test]
    fn bad_pattern_is_a_typed_refusal() {
        let err = CallIgnore::new(&["ok.txt", "bad[z-a].jl"]).expect_err("inverted range");
        assert_eq!(err.pattern, "bad[z-a].jl");
    }

    #[test]
    fn blank_lines_are_not_patterns() {
        let ignore = CallIgnore::new(&["", "  ", "*.jl"]).expect("compile");
        assert_eq!(ignore.patterns(), ["*.jl"]);
    }
}
