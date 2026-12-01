//! The declared ingest skip list.
//!
//! Ingest scope is all-minus-skip-list, never an allow-list. What is skipped
//! is the user's declaration — the shipped definition
//! ([`hylla_config::SKIP_LIST_SHIPPED_JSON`]) under the `settings.db` row
//! [`hylla_config::SKIP_LIST_ROW`]. The report carries the list as applied
//! ([`SkipListReport`]) and names every file it dropped once, under "On the
//! skip list" in `crate::not_read`: a skip nobody can see is a silent cap.
//!
//! Literal matching only — an exact file name, a directory name at any depth,
//! an extension ignoring ASCII case — so what a declaration matches is
//! readable off the declaration itself. Dependency manifests are on no shipped
//! list: one Hylla parses is ingested, one it cannot (`go.mod`) is split as
//! plain text like any other text file with no parser.

use camino::Utf8Path;
use hylla_config::{
    ConfigError, PLAIN_TEXT_MAX_BYTES_SHIPPED, Provenance, Resolved, SkipListDeclaration,
    resolve_skip_list,
};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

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

/// One declared size in bytes and the config layer that set it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclaredBytes {
    /// The size, in bytes.
    pub bytes: u64,
    /// Which layer supplied it, e.g. `built-in default` or `settings:ingest.skip`.
    pub provenance: String,
}

impl DeclaredBytes {
    /// The shipped plain-text size limit; also what a report written before
    /// the limit existed reads as.
    #[must_use]
    pub fn shipped_plain_text_max() -> Self {
        Self {
            bytes: PLAIN_TEXT_MAX_BYTES_SHIPPED,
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
    /// Bytes above which a file bound for the plain-text route is left out
    /// unread, under "Over the plain-text size limit" in `crate::not_read`.
    #[serde(default = "DeclaredBytes::shipped_plain_text_max")]
    pub plain_text_max_bytes: DeclaredBytes,
}

impl SkipList {
    /// The list a resolved declaration states.
    #[must_use]
    pub fn from_declaration(declaration: SkipListDeclaration) -> Self {
        Self {
            filenames: DeclaredList::from_resolved(declaration.filenames),
            dirs: DeclaredList::from_resolved(declaration.dirs),
            extensions: DeclaredList::from_resolved(declaration.extensions),
            plain_text_max_bytes: DeclaredBytes {
                bytes: declaration.plain_text_max_bytes.value,
                provenance: declaration.plain_text_max_bytes.provenance.to_string(),
            },
        }
    }

    /// The list `row` declares over the shipped definition; `None` is a host
    /// holding no row.
    ///
    /// # Errors
    /// As [`resolve_skip_list`]: a malformed row, or a literal that can never
    /// match.
    pub fn from_row(row: Option<&Json>) -> Result<Self, ConfigError> {
        resolve_skip_list(row).map(Self::from_declaration)
    }

    /// The shipped definition alone, for a host that holds no `settings.db`.
    ///
    /// # Panics
    /// Never on a released build: the definition's validity is asserted by test.
    #[must_use]
    pub fn shipped() -> Self {
        Self::from_row(None).expect("shipped skip list is valid")
    }

    /// A list built from literals, with the shipped plain-text size limit,
    /// reported as a built-in default.
    #[must_use]
    pub fn from_literals(filenames: &[&str], dirs: &[&str], extensions: &[&str]) -> Self {
        Self {
            filenames: DeclaredList::shipped(filenames),
            dirs: DeclaredList::shipped(dirs),
            extensions: DeclaredList::shipped(extensions),
            plain_text_max_bytes: DeclaredBytes::shipped_plain_text_max(),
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

/// The skip list an ingest applied. The files it dropped are named once, in
/// the report's `not_read` under "On the skip list"; which literal matched a
/// file is [`SkipList::matching_rule`] of this list and that path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkipListReport {
    /// The list as declared; `None` on a report written before it was. Boxed
    /// because every CLI report variant carries this inline.
    #[serde(default)]
    pub declared: Option<Box<SkipList>>,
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

    /// A report written before the plain-text size limit existed reads as
    /// the shipped limit, and a declared limit round-trips.
    #[test]
    fn the_plain_text_size_limit_reads_from_old_and_new_reports() {
        let mut declared = serde_json::to_value(SkipList::shipped()).expect("serializes");
        assert_eq!(declared["plain_text_max_bytes"]["bytes"], 8 * 1024 * 1024);
        declared
            .as_object_mut()
            .expect("object")
            .remove("plain_text_max_bytes");
        let old: SkipList = serde_json::from_value(declared).expect("an old report reads");
        assert_eq!(
            old.plain_text_max_bytes,
            DeclaredBytes::shipped_plain_text_max()
        );
        let row = SkipList::from_row(Some(&serde_json::json!({"plain_text_max_bytes": 4096})))
            .expect("row resolves");
        assert_eq!(row.plain_text_max_bytes.bytes, 4096);
        assert_eq!(row.plain_text_max_bytes.provenance, "settings:ingest.skip");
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
