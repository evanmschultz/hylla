//! Gate: no dependency edge outside `[dev-dependencies]` may enable the
//! `test-doubles` feature.
//!
//! Cargo features are public on stable, so a test double gated behind one
//! cannot be made unreachable by construction. What IS enforceable is the
//! declaration that no shipped dependency edge turns it on — this fails loud
//! the moment an edit moves such an edge under a production table.
//!
//! Textual, like [`crate::env_guard`]: no toml parser dependency. Sweeps every
//! `crates/*/Cargo.toml` plus `app/src-tauri/Cargo.toml`, which is excluded
//! from the cargo workspace yet is a real consumer of the feature.
//!
//! Keyed on the FEATURE NAME, never a crate list, so a crate that starts
//! forwarding it is covered without an edit here.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// The feature name no production dependency edge may enable.
const FEATURE: &str = "test-doubles";

/// The one dependency table where enabling it is legitimate.
const ALLOWED_SECTION: &str = "dev-dependencies";

/// One dependency entry enabling [`FEATURE`] from a non-dev table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub file: PathBuf,
    pub line: usize,
    pub section: String,
    pub text: String,
}

/// Runs the gate: sweeps the manifests, prints every violation, and returns
/// `Err` (failing the `ci` step) if any were found.
pub fn check(workspace_root: &Path) -> Result<()> {
    let violations = scan(workspace_root)?;
    if violations.is_empty() {
        println!("test-doubles-guard: no production dependency edge enables `{FEATURE}`");
        return Ok(());
    }
    eprintln!(
        "\x1b[31mtest-doubles-guard: {} dependency edge(s) enable `{FEATURE}` outside [{ALLOWED_SECTION}]:\x1b[0m",
        violations.len()
    );
    for v in &violations {
        eprintln!(
            "  {}:{}: in {}: {}",
            v.file.display(),
            v.line,
            v.section,
            v.text
        );
    }
    anyhow::bail!(
        "`{FEATURE}` is enabled from a production dependency table: move the entry under \
         [{ALLOWED_SECTION}], or drop the feature from it"
    );
}

/// Sweeps the manifest set and returns every violation (empty = clean).
/// Exposed separately from [`check`] so tests assert on the list rather than
/// on stderr.
pub fn scan(workspace_root: &Path) -> Result<Vec<Violation>> {
    let mut violations = Vec::new();
    for manifest in manifests(workspace_root) {
        violations.extend(scan_manifest(workspace_root, &manifest)?);
    }
    Ok(violations)
}

/// Every `crates/*/Cargo.toml`, sorted for a stable report, plus the
/// workspace-excluded Tauri manifest.
fn manifests(workspace_root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(workspace_root.join("crates")) {
        let mut crate_manifests: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path().join("Cargo.toml"))
            .filter(|path| path.is_file())
            .collect();
        crate_manifests.sort();
        out.extend(crate_manifests);
    }
    let tauri = workspace_root
        .join("app")
        .join("src-tauri")
        .join("Cargo.toml");
    if tauri.is_file() {
        out.push(tauri);
    }
    out
}

/// Scans one manifest, carrying the current table header across lines so a
/// `features = [...]` array split over several lines is still attributed to
/// the table that owns it.
fn scan_manifest(workspace_root: &Path, path: &Path) -> Result<Vec<Violation>> {
    let content =
        std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let file = path
        .strip_prefix(workspace_root)
        .unwrap_or(path)
        .to_path_buf();

    let mut out = Vec::new();
    let mut guarded_section: Option<String> = None;
    for (idx, raw) in content.lines().enumerate() {
        let line = strip_comment(raw);
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            guarded_section = match dependency_table(trimmed) {
                Some(kind) if kind != ALLOWED_SECTION => Some(trimmed.to_string()),
                _ => None,
            };
            continue;
        }
        if let Some(section) = &guarded_section
            && enables_feature(line)
        {
            out.push(Violation {
                file: file.clone(),
                line: idx + 1,
                section: section.clone(),
                text: raw.trim().to_string(),
            });
        }
    }
    Ok(out)
}

/// Which dependency table a header names, if any. The LAST matching dotted
/// component decides, so `[target.'cfg(unix)'.dev-dependencies.foo]` reads as
/// dev and `[dependencies.foo]` as production.
fn dependency_table(header: &str) -> Option<&'static str> {
    let inner = header.strip_prefix('[')?.strip_suffix(']')?;
    if inner.starts_with('[') {
        return None; // array-of-tables, e.g. [[bin]]
    }
    let mut kind = None;
    for part in split_dotted(inner) {
        kind = match part.trim() {
            "dependencies" => Some("dependencies"),
            "dev-dependencies" => Some("dev-dependencies"),
            "build-dependencies" => Some("build-dependencies"),
            _ => kind,
        };
    }
    kind
}

/// Splits a dotted TOML key on separators OUTSIDE quotes — `cfg(...)` targets
/// carry dots inside a quoted component.
fn split_dotted(inner: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut quote: Option<char> = None;
    for (i, c) in inner.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '.' => {
                parts.push(&inner[start..i]);
                start = i + c.len_utf8();
            }
            None => {}
        }
    }
    parts.push(&inner[start..]);
    parts
}

/// Does this line enable [`FEATURE`]? True for the bare name and for any
/// `<dep>/`-prefixed form (including the weak `<dep>?/` spelling). Compared
/// whole, never as a substring, so `test-doubles-extra` is a different
/// feature.
fn enables_feature(line: &str) -> bool {
    quoted_strings(line).into_iter().any(|s| {
        s == FEATURE
            || s.strip_suffix(FEATURE)
                .is_some_and(|prefix| prefix.ends_with('/'))
    })
}

/// Every quoted string on the line, basic and literal.
fn quoted_strings(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut quote: Option<(char, usize)> = None;
    for (i, c) in line.char_indices() {
        match quote {
            Some((q, start)) if c == q => {
                out.push(&line[start..i]);
                quote = None;
            }
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some((c, i + c.len_utf8())),
            None => {}
        }
    }
    out
}

/// Drops a `#` comment tail that starts outside a string.
fn strip_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    for (i, c) in line.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '#' => return &line[..i],
            None => {}
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    /// The oracle: a production `[dependencies]` edge enabling the feature is
    /// flagged, naming the manifest and the offending section.
    #[test]
    fn flags_a_production_dependency_enabling_the_feature() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\nhylla-ingest = { path = \"../hylla-ingest\", features = [\"test-doubles\"] }\n",
        );

        let violations = scan(dir.path()).unwrap();
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 2);
        assert_eq!(violations[0].section, "[dependencies]");
        assert_eq!(
            violations[0].file,
            PathBuf::from("crates/hylla-fake/Cargo.toml")
        );
    }

    /// The legitimate edge stays silent.
    #[test]
    fn does_not_flag_a_dev_dependency() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\nhylla-ingest = { path = \"../hylla-ingest\" }\n\n[dev-dependencies]\nhylla-ingest = { path = \"../hylla-ingest\", features = [\"test-doubles\"] }\n",
        );

        assert!(scan(dir.path()).unwrap().is_empty());
    }

    /// A `[features]` declaration forwarding the name is not a dependency
    /// edge — the crates that declare and forward it must stay silent.
    #[test]
    fn does_not_flag_a_features_declaration() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[features]\ntest-doubles = [\"hylla-ingest/test-doubles\"]\n",
        );

        assert!(scan(dir.path()).unwrap().is_empty());
    }

    /// `[build-dependencies]` is a production table too.
    #[test]
    fn flags_a_build_dependency() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[build-dependencies]\nhylla-llm = { path = \"../hylla-llm\", features = [\"test-doubles\"] }\n",
        );

        let violations = scan(dir.path()).unwrap();
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].section, "[build-dependencies]");
    }

    /// Platform-gated tables split the same way: the `cfg` target's dots must
    /// not be read as key separators.
    #[test]
    fn flags_a_target_dependency_but_not_its_dev_sibling() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[target.'cfg(unix)'.dependencies]\nfoo = { path = \"../foo\", features = [\"test-doubles\"] }\n\n[target.'cfg(unix)'.dev-dependencies]\nbar = { path = \"../bar\", features = [\"test-doubles\"] }\n",
        );

        let violations = scan(dir.path()).unwrap();
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].section, "[target.'cfg(unix)'.dependencies]");
    }

    /// A sub-table puts `features` on its own line, so the header must carry
    /// across lines.
    #[test]
    fn flags_a_dependency_subtable_with_features_on_its_own_line() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies.hylla-ingest]\npath = \"../hylla-ingest\"\nfeatures = [\n    \"test-doubles\",\n]\n",
        );

        let violations = scan(dir.path()).unwrap();
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 4);
        assert_eq!(violations[0].section, "[dependencies.hylla-ingest]");
    }

    /// A comment naming the feature is prose, not an edge.
    #[test]
    fn does_not_flag_a_comment_naming_the_feature() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\n# pulls the \"test-doubles\" re-export only under dev\nfoo = { path = \"../foo\" }\n",
        );

        assert!(scan(dir.path()).unwrap().is_empty());
    }

    /// A longer feature whose name merely CONTAINS the guarded one is a
    /// different feature.
    #[test]
    fn does_not_flag_a_different_feature_containing_the_name() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\nfoo = { path = \"../foo\", features = [\"test-doubles-extra\", \"no-test-doubles\"] }\n",
        );

        assert!(scan(dir.path()).unwrap().is_empty());
    }

    /// The workspace-excluded Tauri manifest is swept, or a whole consumer of
    /// the feature is invisible to the gate.
    #[test]
    fn sweeps_the_workspace_excluded_tauri_manifest() {
        let dir = tempfile::tempdir().unwrap();
        let tauri = dir.path().join("app").join("src-tauri");
        std::fs::create_dir_all(&tauri).unwrap();
        write_file(
            &tauri.join("Cargo.toml"),
            "[dependencies]\nhylla-fe-api = { path = \"../../crates/hylla-fe-api\", features = [\"test-doubles\"] }\n",
        );

        let violations = scan(dir.path()).unwrap();
        assert_eq!(violations.len(), 1);
        assert_eq!(
            violations[0].file,
            PathBuf::from("app/src-tauri/Cargo.toml")
        );
    }

    /// `check()` on a tree with no manifests at all is `Ok`.
    #[test]
    fn check_is_ok_on_a_tree_with_nothing_to_scan() {
        let dir = tempfile::tempdir().unwrap();
        check(dir.path()).unwrap();
    }

    /// `check()` errs when a violation is present — the "gate bites" proof.
    #[test]
    fn check_errs_when_a_violation_is_present() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\nfoo = { path = \"../foo\", features = [\"test-doubles\"] }\n",
        );

        assert!(check(dir.path()).is_err());
    }

    fn write_manifest(root: &Path, crate_name: &str, content: &str) {
        let dir = root.join("crates").join(crate_name);
        std::fs::create_dir_all(&dir).unwrap();
        write_file(&dir.join("Cargo.toml"), content);
    }

    fn write_file(path: &Path, content: &str) {
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(content.as_bytes()).unwrap();
    }
}
