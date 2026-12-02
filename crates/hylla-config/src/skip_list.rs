//! The ingest skip list: what the structural walk never reads, as a shipped
//! definition a sparse `settings.db` row overrides field by field.
//!
//! Three literal lists, never globs: an exact file name, a directory name
//! matched at any depth, an extension matched case-insensitively. Beside them,
//! the size above which a file with no parser is not read as plain text. Each
//! field resolves on its own, so a row that redeclares one keeps the shipped
//! value of the others, and each carries the layer that set it. Nothing is copied
//! into a row on read, so a later release's definition reaches every install
//! that never changed that list.

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::ConfigError;
use crate::layered::resolve_layered;
use crate::provenance::Resolved;

/// The `settings.db` row key holding an operator's skip-list changes.
pub const SKIP_LIST_ROW: &str = "ingest.skip";

/// The shipped definition: tool state, vendored and generated trees, and binary
/// formats nothing in Hylla parses. Lockfiles are absent because they are
/// dependency data, read by the lockfile surface. An empty list in a row is a
/// valid declaration that skips nothing of that shape.
pub const SKIP_LIST_SHIPPED_JSON: &str = r#"{
  "filenames": [".DS_Store", "Thumbs.db"],
  "dirs": ["node_modules", "vendor", "target", "dist", "build", ".git", ".cache", "__pycache__", "graphify-out", ".hylla"],
  "plain_text_max_bytes": 8388608,
  "extensions": ["exe", "dll", "so", "dylib", "a", "o", "class", "jar", "war", "pyc", "wasm", "mo", "db", "sqlite", "sqlite3", "zip", "tar", "gz", "tgz", "bz2", "xz", "zst", "7z", "rar", "dmg", "iso", "png", "jpg", "jpeg", "gif", "ico", "icns", "bmp", "webp", "tif", "tiff", "psd", "heic", "mp3", "wav", "flac", "ogg", "m4a", "aac", "mp4", "m4v", "mov", "avi", "mkv", "webm", "woff", "woff2", "ttf", "otf", "safetensors", "onnx", "pt", "pth", "ckpt", "npy", "npz", "pkl", "parquet", "arrow", "feather"]
}"#;

/// Field name of the exact-file-name list.
pub const SKIP_FILENAMES_FIELD: &str = "filenames";
/// Field name of the directory-name list.
pub const SKIP_DIRS_FIELD: &str = "dirs";
/// Field name of the extension list.
pub const SKIP_EXTENSIONS_FIELD: &str = "extensions";
/// Field name of the plain-text size limit.
pub const SKIP_PLAIN_TEXT_MAX_BYTES_FIELD: &str = "plain_text_max_bytes";
/// The shipped plain-text size limit, 8 MiB: a larger file with no parser is
/// a log or a data dump more often than prose, and reading and embedding it
/// whole costs more than it gives.
pub const PLAIN_TEXT_MAX_BYTES_SHIPPED: u64 = 8 * 1024 * 1024;

/// A skip-list row, sparse: an absent field falls through to the shipped list.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkipListRow {
    /// Exact file names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filenames: Option<Vec<String>>,
    /// Directory names, matched as any path component.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dirs: Option<Vec<String>>,
    /// Extensions without the dot, matched case-insensitively.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extensions: Option<Vec<String>>,
    /// Bytes above which a file with no parser is not read as plain text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plain_text_max_bytes: Option<u64>,
}

/// The resolved skip list, each list with its provenance.
#[derive(Debug, Clone, PartialEq)]
pub struct SkipListDeclaration {
    /// Exact file names.
    pub filenames: Resolved<Vec<String>>,
    /// Directory names, matched as any path component.
    pub dirs: Resolved<Vec<String>>,
    /// Extensions without the dot, matched case-insensitively.
    pub extensions: Resolved<Vec<String>>,
    /// Bytes above which a file with no parser is not read as plain text;
    /// never zero.
    pub plain_text_max_bytes: Resolved<u64>,
}

/// Resolve the skip list: each list from `row` when it declares one, else the
/// shipped definition.
///
/// # Errors
/// [`ConfigError::InvalidSkipListRow`] for an unknown field or a wrong type;
/// [`ConfigError::BlankListEntry`] and [`ConfigError::UnmatchableListEntry`]
/// for a literal that could never match a path, since a typo that skips
/// nothing and says nothing is a silent change of scope;
/// [`ConfigError::InvalidCap`] for a plain-text size limit of zero, which
/// would leave out every such file.
pub fn resolve_skip_list(row: Option<&Json>) -> Result<SkipListDeclaration, ConfigError> {
    let shipped = shipped_row()?;
    let row = match row {
        Some(value) => parse_row(value)?,
        None => SkipListRow::default(),
    };
    Ok(SkipListDeclaration {
        filenames: resolve_list(SKIP_FILENAMES_FIELD, shipped.filenames, row.filenames)?,
        dirs: resolve_list(SKIP_DIRS_FIELD, shipped.dirs, row.dirs)?,
        extensions: resolve_list(SKIP_EXTENSIONS_FIELD, shipped.extensions, row.extensions)?,
        plain_text_max_bytes: resolve_max_bytes(
            shipped.plain_text_max_bytes,
            row.plain_text_max_bytes,
        )?,
    })
}

fn resolve_max_bytes(shipped: Option<u64>, row: Option<u64>) -> Result<Resolved<u64>, ConfigError> {
    let resolved = resolve_layered(SKIP_LIST_ROW, shipped, None, row)?;
    if resolved.value == 0 {
        return Err(ConfigError::InvalidCap {
            key: format!("{SKIP_LIST_ROW}.{SKIP_PLAIN_TEXT_MAX_BYTES_FIELD}"),
            value: 0,
        });
    }
    Ok(resolved)
}

fn parse_row(value: &Json) -> Result<SkipListRow, ConfigError> {
    serde_json::from_value(value.clone()).map_err(|err| ConfigError::InvalidSkipListRow {
        key: SKIP_LIST_ROW.to_owned(),
        detail: err.to_string(),
    })
}

fn shipped_row() -> Result<SkipListRow, ConfigError> {
    let json: Json = serde_json::from_str(SKIP_LIST_SHIPPED_JSON).map_err(|err| {
        ConfigError::InvalidSkipListRow {
            key: SKIP_LIST_ROW.to_owned(),
            detail: format!("shipped definition: {err}"),
        }
    })?;
    parse_row(&json)
}

fn resolve_list(
    field: &str,
    shipped: Option<Vec<String>>,
    row: Option<Vec<String>>,
) -> Result<Resolved<Vec<String>>, ConfigError> {
    let resolved = resolve_layered(SKIP_LIST_ROW, shipped, None, row)?;
    let key = format!("{SKIP_LIST_ROW}.{field}");
    for entry in &resolved.value {
        if entry.trim().is_empty() {
            return Err(ConfigError::BlankListEntry { key });
        }
        if let Some(reason) = unmatchable(field, entry) {
            return Err(ConfigError::UnmatchableListEntry {
                key,
                entry: entry.clone(),
                reason,
            });
        }
    }
    Ok(resolved)
}

/// Why `entry` can never equal what the walk compares it to: a single path
/// component for names, the text after the last dot for extensions.
fn unmatchable(field: &str, entry: &str) -> Option<&'static str> {
    if entry.contains(['/', '\\']) {
        return Some("a literal matches one path component, so it cannot hold a separator");
    }
    if field == SKIP_EXTENSIONS_FIELD && entry.contains('.') {
        return Some("an extension is compared without its dot, e.g. `png`, not `.png`");
    }
    None
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::provenance::Provenance;

    #[test]
    fn shipped_definition_resolves_with_default_provenance_and_holds_no_lockfile() {
        let list = resolve_skip_list(None).expect("shipped definition resolves");
        assert_eq!(list.filenames.provenance, Provenance::Default);
        assert_eq!(list.dirs.provenance, Provenance::Default);
        assert_eq!(list.extensions.provenance, Provenance::Default);
        for lockfile in [
            "Cargo.lock",
            "package-lock.json",
            "pnpm-lock.yaml",
            "yarn.lock",
            "go.sum",
            "poetry.lock",
        ] {
            assert!(
                !list.filenames.value.iter().any(|f| f == lockfile),
                "{lockfile} is dependency data, not a skip"
            );
        }
        assert!(list.dirs.value.iter().any(|d| d == "node_modules"));
    }

    /// Common binary kinds are skipped by name, so none is ever read as text.
    #[test]
    fn shipped_definition_skips_the_common_binary_kinds() {
        let list = resolve_skip_list(None).expect("shipped definition resolves");
        for ext in [
            "mo",
            "tgz",
            "gz",
            "zip",
            "woff",
            "woff2",
            "ttf",
            "otf",
            "wasm",
            "icns",
            "db",
            "mp4",
            "mov",
            "mp3",
            "jar",
            "sqlite",
            "safetensors",
            "parquet",
            "onnx",
            "webp",
            "sqlite3",
        ] {
            assert!(
                list.extensions.value.iter().any(|e| e == ext),
                "{ext} is not on the shipped skip list"
            );
        }
    }

    #[test]
    fn a_row_overrides_one_list_and_keeps_the_others_shipped() {
        let list = resolve_skip_list(Some(&json!({"dirs": ["out"]}))).unwrap();
        assert_eq!(list.dirs.value, vec!["out"]);
        assert_eq!(
            list.dirs.provenance,
            Provenance::Settings(SKIP_LIST_ROW.to_owned())
        );
        assert_eq!(list.filenames.provenance, Provenance::Default);
        assert_eq!(list.extensions, resolve_skip_list(None).unwrap().extensions);
    }

    #[test]
    fn an_empty_list_is_a_declaration_that_skips_nothing() {
        let list = resolve_skip_list(Some(&json!({"extensions": []}))).unwrap();
        assert!(list.extensions.value.is_empty());
    }

    #[test]
    fn unknown_fields_and_wrong_types_are_refused_naming_the_row() {
        for bad in [
            json!({"dir": ["out"]}),
            json!({"dirs": "out"}),
            json!({"dirs": [1]}),
            json!(["out"]),
        ] {
            let err = resolve_skip_list(Some(&bad)).unwrap_err();
            assert!(
                matches!(&err, ConfigError::InvalidSkipListRow { key, .. } if key == SKIP_LIST_ROW),
                "{bad}: {err:?}"
            );
        }
    }

    #[test]
    fn a_blank_or_whitespace_literal_is_refused() {
        for blank in ["", "  ", "\t"] {
            let err = resolve_skip_list(Some(&json!({"dirs": [blank]}))).unwrap_err();
            assert!(
                matches!(&err, ConfigError::BlankListEntry { key } if key == "ingest.skip.dirs"),
                "{blank:?}: {err:?}"
            );
        }
    }

    #[test]
    fn a_literal_that_could_never_match_is_refused() {
        for (row, field, entry) in [
            (json!({"extensions": [".png"]}), "extensions", ".png"),
            (json!({"extensions": ["tar.gz"]}), "extensions", "tar.gz"),
            (json!({"dirs": ["a/b"]}), "dirs", "a/b"),
            (json!({"filenames": ["x\\y.txt"]}), "filenames", "x\\y.txt"),
        ] {
            let err = resolve_skip_list(Some(&row)).unwrap_err();
            let want = format!("{SKIP_LIST_ROW}.{field}");
            assert!(
                matches!(&err, ConfigError::UnmatchableListEntry { key, entry: e, .. }
                    if *key == want && e == entry),
                "{row}: {err:?}"
            );
        }
    }

    /// The plain-text size limit ships at 8 MiB, a row overrides it alone,
    /// and zero, which would leave out every such file, is refused.
    #[test]
    fn the_plain_text_size_limit_ships_and_a_row_overrides_it() {
        let shipped = resolve_skip_list(None).expect("shipped definition resolves");
        assert_eq!(
            shipped.plain_text_max_bytes.value,
            PLAIN_TEXT_MAX_BYTES_SHIPPED
        );
        assert_eq!(shipped.plain_text_max_bytes.provenance, Provenance::Default);
        let row = resolve_skip_list(Some(&json!({"plain_text_max_bytes": 1024}))).unwrap();
        assert_eq!(row.plain_text_max_bytes.value, 1024);
        assert_eq!(
            row.plain_text_max_bytes.provenance,
            Provenance::Settings(SKIP_LIST_ROW.to_owned())
        );
        assert_eq!(row.dirs, shipped.dirs, "the lists stay shipped");
        let zero = resolve_skip_list(Some(&json!({"plain_text_max_bytes": 0}))).unwrap_err();
        assert!(
            matches!(
                &zero,
                ConfigError::InvalidCap { key, value: 0 } if key == "ingest.skip.plain_text_max_bytes"
            ),
            "{zero:?}"
        );
        for (case, bad) in [
            ("negative", json!({"plain_text_max_bytes": -1})),
            ("text", json!({"plain_text_max_bytes": "8MiB"})),
        ] {
            let err = resolve_skip_list(Some(&bad)).unwrap_err();
            assert!(
                matches!(&err, ConfigError::InvalidSkipListRow { key, .. } if key == SKIP_LIST_ROW),
                "{case}: {err:?}"
            );
        }
    }

    #[test]
    fn a_dotted_name_stays_valid_where_a_name_can_hold_a_dot() {
        let list =
            resolve_skip_list(Some(&json!({"dirs": [".venv"], "filenames": [".env"]}))).unwrap();
        assert_eq!(list.dirs.value, vec![".venv"]);
        assert_eq!(list.filenames.value, vec![".env"]);
    }
}
