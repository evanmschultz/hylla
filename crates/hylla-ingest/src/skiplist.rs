//! The declared ingest skip list (SPEC §6.6.5).
//!
//! Ingest scope is all-minus-skip-list, never an allow-list. What is skipped
//! is the user's declaration (`[ingest.skip]`, seeded by
//! [`hylla_config::SKIP_LIST_DEFAULTS_TOML`]), and every file it drops is
//! named in the ingest report beside the list that dropped it: a skip nobody
//! can see is a silent cap.
//!
//! Literal matching only — an exact file name, a directory name at any depth,
//! an extension ignoring ASCII case — so what a declaration matches is
//! readable off the declaration itself.

use camino::Utf8Path;
use hylla_config::{
    Cascade, ConfigError, Layer, Provenance, Resolved, SKIP_LIST_DEFAULTS_TOML,
    SkipListDeclaration, resolve_skip_list,
};
use serde::{Deserialize, Serialize};

/// Which literal in which list matched a skipped path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "list", content = "literal", rename_all = "snake_case")]
pub enum SkipRule {
    /// An exact file name.
    Filename(String),
    /// A directory name present as a path component.
    Dir(String),
    /// A file extension.
    Extension(String),
}

/// One declared list and the config layer that set it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclaredList {
    /// The literals, as declared.
    pub literals: Vec<String>,
    /// Which layer supplied them, e.g. `built-in default` or `file:<path>`.
    pub provenance: String,
}

impl DeclaredList {
    fn from_resolved(resolved: Resolved<Vec<String>>) -> Self {
        Self {
            literals: resolved.value,
            provenance: resolved.provenance.to_string(),
        }
    }

    fn shipped(literals: &[&str]) -> Self {
        Self {
            literals: literals.iter().map(|l| (*l).to_owned()).collect(),
            provenance: Provenance::Default.to_string(),
        }
    }
}

/// The skip list one ingest applies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkipList {
    /// Exact file names.
    pub filenames: DeclaredList,
    /// Directory names, matched at any depth.
    pub dirs: DeclaredList,
    /// Extensions, matched ignoring ASCII case.
    pub extensions: DeclaredList,
}

impl SkipList {
    /// The list a resolved declaration states.
    #[must_use]
    pub fn from_declaration(declaration: SkipListDeclaration) -> Self {
        Self {
            filenames: DeclaredList::from_resolved(declaration.filenames),
            dirs: DeclaredList::from_resolved(declaration.dirs),
            extensions: DeclaredList::from_resolved(declaration.extensions),
        }
    }

    /// Resolves `[ingest.skip]` from a host's cascade.
    ///
    /// # Errors
    /// As [`resolve_skip_list`]: a list the cascade does not carry is
    /// [`ConfigError::MissingKey`], so the host must layer the shipped seed.
    pub fn resolve(cascade: &Cascade) -> Result<Self, ConfigError> {
        resolve_skip_list(cascade).map(Self::from_declaration)
    }

    /// The shipped seed alone, for a host that layers no config of its own.
    ///
    /// # Panics
    /// Never on a released build: the seed's validity is asserted by test.
    #[must_use]
    pub fn shipped() -> Self {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(SKIP_LIST_DEFAULTS_TOML).expect("shipped seed is valid TOML"));
        Self::resolve(&cascade).expect("shipped seed declares every list")
    }

    /// A list built from literals, reported as a built-in default.
    #[must_use]
    pub fn from_literals(filenames: &[&str], dirs: &[&str], extensions: &[&str]) -> Self {
        Self {
            filenames: DeclaredList::shipped(filenames),
            dirs: DeclaredList::shipped(dirs),
            extensions: DeclaredList::shipped(extensions),
        }
    }

    /// The first literal that skips root-relative `path`, if any.
    #[must_use]
    pub fn matching_rule(&self, path: &Utf8Path) -> Option<SkipRule> {
        if let Some(name) = path.file_name()
            && let Some(hit) = self.filenames.literals.iter().find(|l| *l == name)
        {
            return Some(SkipRule::Filename(hit.clone()));
        }
        // Components above the file: a FILE named like a skipped directory is
        // not inside one.
        if let Some(parent) = path.parent()
            && let Some(hit) = parent
                .components()
                .find_map(|component| self.dirs.literals.iter().find(|l| *l == component.as_str()))
        {
            return Some(SkipRule::Dir(hit.clone()));
        }
        if let Some(ext) = path.extension()
            && let Some(hit) = self
                .extensions
                .literals
                .iter()
                .find(|l| l.eq_ignore_ascii_case(ext))
        {
            return Some(SkipRule::Extension(hit.clone()));
        }
        None
    }
}

/// One file the declared skip list kept out of the walk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkipListed {
    /// Root-relative path.
    pub path: camino::Utf8PathBuf,
    /// The literal that matched it.
    pub rule: SkipRule,
}

/// The skip list an ingest applied and every file it dropped.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkipListReport {
    /// The list as declared; `None` on a report written before it was. Boxed
    /// because every CLI report variant carries this inline.
    #[serde(default)]
    pub declared: Option<Box<SkipList>>,
    /// Every skipped file, in walk order.
    #[serde(default)]
    pub skipped: Vec<SkipListed>,
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use camino::Utf8PathBuf;

    use super::*;

    fn rule(path: &str) -> Option<SkipRule> {
        SkipList::shipped().matching_rule(&Utf8PathBuf::from(path))
    }

    #[test]
    fn shipped_seed_has_no_duplicate_literal() {
        let list = SkipList::shipped();
        let mut seen = HashSet::new();
        for literal in list
            .filenames
            .literals
            .iter()
            .chain(&list.dirs.literals)
            .chain(&list.extensions.literals)
        {
            assert!(seen.insert(literal), "duplicate skip-list entry: {literal}");
        }
    }

    #[test]
    fn seed_skips_vendored_dirs_tool_state_and_binaries_naming_the_rule() {
        assert_eq!(
            rule("frontend/node_modules/lib/index.js"),
            Some(SkipRule::Dir("node_modules".into()))
        );
        assert_eq!(rule("repo/.git/HEAD"), Some(SkipRule::Dir(".git".into())));
        assert_eq!(
            rule("assets/logo.PNG"),
            Some(SkipRule::Extension("png".into()))
        );
        assert_eq!(
            rule("graphify-out/full-graph.json"),
            Some(SkipRule::Dir("graphify-out".into()))
        );
        assert_eq!(
            rule(".hylla/dogfood.db"),
            Some(SkipRule::Dir(".hylla".into()))
        );
    }

    /// Lockfiles are dependency data: nothing in the seed skips them.
    #[test]
    fn seed_skips_no_lockfile_and_no_manifest() {
        for path in [
            "Cargo.lock",
            "yarn.lock",
            "go.sum",
            "poetry.lock",
            "package-lock.json",
            "pnpm-lock.yaml",
            "Cargo.toml",
            "package.json",
            "go.mod",
        ] {
            assert_eq!(rule(path), None, "{path}");
        }
    }

    #[test]
    fn a_file_named_like_a_skipped_dir_is_not_inside_one() {
        assert_eq!(rule("scripts/build"), None);
    }

    #[test]
    fn a_declared_list_replaces_the_seed() {
        let list = SkipList::from_literals(&["notes.txt"], &[], &[]);
        assert_eq!(
            list.matching_rule(Utf8Path::new("a/notes.txt")),
            Some(SkipRule::Filename("notes.txt".into()))
        );
        assert_eq!(list.matching_rule(Utf8Path::new("node_modules/x.js")), None);
    }
}
