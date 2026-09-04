//! Gate: no dependency edge outside `[dev-dependencies]` may enable the
//! `test-doubles` feature, and no `[features]` key other than the feature
//! itself may forward it.
//!
//! Cargo features are public on stable, so a test double gated behind one
//! cannot be made unreachable by construction. What IS enforceable is the
//! declaration that no shipped edge turns it on — this fails loud the moment
//! an edit moves such an edge under a production table, or wires it into
//! another feature (`default = ["dep/test-doubles"]` ships the double in
//! every build without touching a dependency table at all).
//!
//! Textual, like [`crate::env_guard`]: no toml parser dependency. The sweep
//! covers every manifest that can carry such an edge — the workspace root,
//! because `[workspace.dependencies]` is the house style members inherit
//! through `{ workspace = true }`; `xtask`; each `crates/*`; and
//! `app/src-tauri`, which is excluded from the cargo workspace yet is a real
//! consumer of the feature.
//!
//! Keyed on the FEATURE NAME, never a crate list, so a crate that starts
//! forwarding it is covered without an edit here.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// The feature name no production dependency edge may enable.
const FEATURE: &str = "test-doubles";

/// The one dependency table where enabling it is legitimate.
const ALLOWED_SECTION: &str = "dev-dependencies";

/// One manifest line enabling [`FEATURE`] outside [`ALLOWED_SECTION`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub file: PathBuf,
    pub line: usize,
    pub section: String,
    pub text: String,
}

/// Runs the gate: sweeps the manifests, prints every violation, and returns
/// `Err` (failing the `ci` step) if any were found. The clean line carries the
/// swept COUNT, so a sweep that found nothing to read is distinguishable from
/// a sweep that found nothing wrong.
pub fn check(workspace_root: &Path) -> Result<()> {
    let manifests = manifests(workspace_root)?;
    let violations = scan(workspace_root, &manifests)?;
    if violations.is_empty() {
        println!(
            "test-doubles-guard: no production dependency edge enables `{FEATURE}` ({} manifests swept)",
            manifests.len()
        );
        return Ok(());
    }
    eprintln!(
        "\x1b[31mtest-doubles-guard: {} edge(s) enable `{FEATURE}` outside [{ALLOWED_SECTION}]:\x1b[0m",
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
        "`{FEATURE}` is enabled outside [{ALLOWED_SECTION}]: move the entry under \
         [{ALLOWED_SECTION}], or drop the feature from it"
    );
}

/// Sweeps a manifest set and returns every violation (empty = clean). Split
/// from [`check`] so the caller owns the list it swept — the reported count
/// and the reported violations come from one enumeration, not two.
fn scan(workspace_root: &Path, manifests: &[PathBuf]) -> Result<Vec<Violation>> {
    let mut out = Vec::new();
    for manifest in manifests {
        out.extend(scan_manifest(workspace_root, manifest)?);
    }
    Ok(out)
}

/// Every manifest that can enable the feature. Member manifests are sorted for
/// a stable report. An absent `crates/` directory is an empty sweep, but any
/// OTHER `read_dir` failure is an error: a swallowed one reports a green sweep
/// of nothing.
fn manifests(workspace_root: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for fixed in [
        workspace_root.join("Cargo.toml"),
        workspace_root.join("xtask").join("Cargo.toml"),
    ] {
        if fixed.is_file() {
            out.push(fixed);
        }
    }

    let crates_dir = workspace_root.join("crates");
    match std::fs::read_dir(&crates_dir) {
        Ok(entries) => {
            let mut members = Vec::new();
            for entry in entries {
                let entry = entry.with_context(|| format!("read_dir {}", crates_dir.display()))?;
                let manifest = entry.path().join("Cargo.toml");
                if manifest.is_file() {
                    members.push(manifest);
                }
            }
            members.sort();
            out.extend(members);
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(e).with_context(|| format!("read_dir {}", crates_dir.display()));
        }
    }

    let tauri = workspace_root
        .join("app")
        .join("src-tauri")
        .join("Cargo.toml");
    if tauri.is_file() {
        out.push(tauri);
    }
    Ok(out)
}

/// A table header split for classification: `raw` is what the report shows,
/// `parts` are unquoted so `["dependencies"]` classifies like `[dependencies]`.
struct Header {
    raw: String,
    parts: Vec<String>,
}

impl Header {
    fn is_features(&self) -> bool {
        self.parts.len() == 1 && self.parts[0] == "features"
    }
}

/// Scans one manifest, carrying the current table header — and, inside
/// `[features]`, the current feature key — across lines, so an array split
/// over several lines is still attributed to the table and key that own it.
fn scan_manifest(workspace_root: &Path, path: &Path) -> Result<Vec<Violation>> {
    let content =
        std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let file = path
        .strip_prefix(workspace_root)
        .unwrap_or(path)
        .to_path_buf();

    let mut out = Vec::new();
    let mut header: Option<Header> = None;
    let mut feature_key: Option<String> = None;
    for (idx, raw) in content.lines().enumerate() {
        let line = strip_comment(raw);
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            header = parse_header(trimmed);
            feature_key = None;
            continue;
        }

        let section = match header.as_ref() {
            Some(h) if h.is_features() => {
                if let Some(key) = dotted_key(line) {
                    feature_key = key.last().cloned();
                }
                // The same-name passthrough IS the declaration; only some
                // OTHER key turning the feature on is an unwanted enable.
                let forwarded =
                    feature_key.as_deref().is_some_and(|k| k != FEATURE) && forwards_feature(line);
                forwarded.then(|| h.raw.clone())
            }
            _ if enables_feature(line) => production_section(header.as_ref(), line),
            _ => None,
        };

        if let Some(section) = section {
            out.push(Violation {
                file: file.clone(),
                line: idx + 1,
                section,
                text: raw.trim().to_string(),
            });
        }
    }
    Ok(out)
}

/// Splits a table header, or `None` for an array-of-tables (`[[bin]]`), which
/// owns no dependency edges but must still clear the previous header.
fn parse_header(trimmed: &str) -> Option<Header> {
    let inner = trimmed.strip_prefix('[')?.strip_suffix(']')?;
    if inner.starts_with('[') {
        return None;
    }
    Some(Header {
        raw: trimmed.to_string(),
        parts: split_dotted(inner).into_iter().map(unquote).collect(),
    })
}

/// The production dependency table a line belongs to, if any. A DOTTED key
/// carries its own table path (`dependencies.x = …` before any header names
/// the table a `[dependencies]` header would), so it is appended before the
/// classification.
fn production_section(header: Option<&Header>, line: &str) -> Option<String> {
    let mut parts: Vec<String> = header.map(|h| h.parts.clone()).unwrap_or_default();
    let named_by_header = kind_of(&parts).is_some();
    if let Some(key) = dotted_key(line)
        && (key.len() > 1 || header.is_none())
    {
        parts.extend(key);
    }
    let kind = kind_of(&parts)?;
    if kind == ALLOWED_SECTION {
        return None;
    }
    Some(match header {
        Some(h) if named_by_header => h.raw.clone(),
        _ => format!("[{kind}]"),
    })
}

/// Which dependency table a dotted path names. The LAST matching component
/// decides, so `target.'cfg(unix)'.dev-dependencies.foo` reads as dev.
fn kind_of(parts: &[String]) -> Option<&str> {
    parts.iter().rev().find_map(|p| match p.as_str() {
        kind @ ("dependencies" | "dev-dependencies" | "build-dependencies") => Some(kind),
        _ => None,
    })
}

/// The dotted key path left of a line's first top-level `=`, unquoted. `None`
/// on a continuation line, which carries no key of its own.
fn dotted_key(line: &str) -> Option<Vec<String>> {
    let eq = top_level_eq(line)?;
    let key = line[..eq].trim();
    if key.is_empty() {
        return None;
    }
    let parts: Vec<String> = split_dotted(key).into_iter().map(unquote).collect();
    parts.iter().all(|p| !p.is_empty()).then_some(parts)
}

/// Byte index of the first `=` outside quotes and outside any `[`/`{`, i.e.
/// the one separating a key from its value rather than one inside an inline
/// table or array.
fn top_level_eq(line: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    let mut depth = 0i32;
    for (i, c) in line.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '[' || c == '{' => depth += 1,
            None if c == ']' || c == '}' => depth -= 1,
            None if c == '=' && depth <= 0 => return Some(i),
            None => {}
        }
    }
    None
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

/// Drops one layer of matching quotes so a quoted key or header component
/// compares against the bare names.
fn unquote(part: &str) -> String {
    let trimmed = part.trim();
    for q in ['"', '\''] {
        if let Some(inner) = trimmed.strip_prefix(q).and_then(|s| s.strip_suffix(q)) {
            return inner.to_string();
        }
    }
    trimmed.to_string()
}

/// Does this line enable [`FEATURE`]? True for the bare name and for the
/// forwarding forms. Compared whole, never as a substring, so
/// `test-doubles-extra` is a different feature.
fn enables_feature(line: &str) -> bool {
    quoted_strings(line).into_iter().any(|s| s == FEATURE) || forwards_feature(line)
}

/// A `<dep>/test-doubles` element, including the weak `<dep>?/` and the
/// explicit `dep:<dep>/` spellings — how a `[features]` key turns the feature
/// on in a dependency.
fn forwards_feature(line: &str) -> bool {
    quoted_strings(line).into_iter().any(|s| {
        s.strip_suffix(FEATURE)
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

        let violations = sweep(dir.path());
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

        assert!(sweep(dir.path()).is_empty());
    }

    /// The root manifest's `[workspace.dependencies]` is a production table:
    /// members inherit it with `{ workspace = true }`, so an edge parked there
    /// reaches every shipped binary.
    #[test]
    fn flags_a_workspace_dependencies_entry_in_the_root_manifest() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            &dir.path().join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/*\"]\n\n[workspace.dependencies]\nhylla-ingest = { path = \"crates/hylla-ingest\", features = [\"test-doubles\"] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 5);
        assert_eq!(violations[0].section, "[workspace.dependencies]");
        assert_eq!(violations[0].file, PathBuf::from("Cargo.toml"));
    }

    /// The gate's own manifest is swept too — a workspace member is a member.
    #[test]
    fn sweeps_the_xtask_manifest() {
        let dir = tempfile::tempdir().unwrap();
        let xtask = dir.path().join("xtask");
        std::fs::create_dir_all(&xtask).unwrap();
        write_file(
            &xtask.join("Cargo.toml"),
            "[dependencies]\nhylla-ingest = { path = \"../crates/hylla-ingest\", features = [\"test-doubles\"] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].file, PathBuf::from("xtask/Cargo.toml"));
    }

    /// The same-name passthrough IS the declaration of the feature, and a
    /// sibling key that forwards something else is unrelated — both silent.
    #[test]
    fn does_not_flag_the_same_name_features_passthrough() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[features]\ndevserver = [\"dep:hylla-storage-libsql\"]\ntest-doubles = [\"hylla-ingest/test-doubles\"]\n",
        );

        assert!(sweep(dir.path()).is_empty());
    }

    /// Any OTHER key forwarding it compiles the double into a shipped
    /// artifact without touching a dependency table.
    #[test]
    fn flags_a_features_key_forwarding_the_feature() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[features]\ndefault = [\"hylla-ingest/test-doubles\"]\ntest-doubles = [\"hylla-ingest/test-doubles\"]\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 2);
        assert_eq!(violations[0].section, "[features]");
    }

    /// The weak `dep?/feature` spelling forwards just the same.
    #[test]
    fn flags_a_weak_forwarding_form_in_features() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[features]\nfull = [\"hylla-ingest?/test-doubles\"]\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 2);
    }

    /// A multi-line array must stay attributed to the key that opened it.
    #[test]
    fn flags_a_features_key_forwarding_across_a_multiline_array() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[features]\ndefault = [\n    \"hylla-ingest/test-doubles\",\n]\ntest-doubles = [\n    \"hylla-llm/test-doubles\",\n]\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 3);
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

        let violations = sweep(dir.path());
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

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].section, "[target.'cfg(unix)'.dependencies]");
    }

    /// A quoted header names the same table as its bare form.
    #[test]
    fn flags_a_quoted_dependencies_header() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[\"dependencies\"]\nfoo = { path = \"../foo\", features = [\"test-doubles\"] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 2);
        assert_eq!(violations[0].section, "[\"dependencies\"]");
    }

    /// …and the quoted dev form stays exempt, so the classification is not a
    /// blanket "quoted header = production".
    #[test]
    fn does_not_flag_a_quoted_dev_dependencies_header() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[\"dev-dependencies\"]\nfoo = { path = \"../foo\", features = [\"test-doubles\"] }\n",
        );

        assert!(sweep(dir.path()).is_empty());
    }

    /// A file-scope dotted key defines the same table a header would.
    #[test]
    fn flags_a_file_scope_dotted_dependency_key() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "dependencies.foo = { path = \"../foo\", features = [\"test-doubles\"] }\n\n[package]\nname = \"hylla-fake\"\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 1);
        assert_eq!(violations[0].section, "[dependencies]");
    }

    /// Its dev counterpart classifies as dev, not as an unheadered unknown.
    #[test]
    fn does_not_flag_a_file_scope_dotted_dev_dependency_key() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "dev-dependencies.foo = { path = \"../foo\", features = [\"test-doubles\"] }\n",
        );

        assert!(sweep(dir.path()).is_empty());
    }

    /// The forwarding spelling is flagged from a dependency table as well, so
    /// the shape is caught wherever it is written.
    #[test]
    fn flags_a_forwarding_form_in_a_dependency_table() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\nfoo = { path = \"../foo\", features = [\"hylla-ingest/test-doubles\"] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].section, "[dependencies]");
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

        let violations = sweep(dir.path());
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

        assert!(sweep(dir.path()).is_empty());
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

        assert!(sweep(dir.path()).is_empty());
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

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(
            violations[0].file,
            PathBuf::from("app/src-tauri/Cargo.toml")
        );
    }

    /// The reported count covers all four manifest sources.
    #[test]
    fn counts_root_xtask_members_and_the_tauri_manifest() {
        let dir = tempfile::tempdir().unwrap();
        write_file(&dir.path().join("Cargo.toml"), "[workspace]\n");
        std::fs::create_dir_all(dir.path().join("xtask")).unwrap();
        write_file(&dir.path().join("xtask").join("Cargo.toml"), "[package]\n");
        write_manifest(dir.path(), "hylla-a", "[package]\n");
        write_manifest(dir.path(), "hylla-b", "[package]\n");
        let tauri = dir.path().join("app").join("src-tauri");
        std::fs::create_dir_all(&tauri).unwrap();
        write_file(&tauri.join("Cargo.toml"), "[package]\n");

        assert_eq!(manifests(dir.path()).unwrap().len(), 5);
    }

    /// `check()` on a tree with no manifests at all is `Ok`, and the count it
    /// would report is zero rather than unknown.
    #[test]
    fn check_is_ok_on_a_tree_with_nothing_to_scan() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(manifests(dir.path()).unwrap().len(), 0);
        check(dir.path()).unwrap();
    }

    /// An unreadable `crates/` is an error, never a silent empty sweep — the
    /// green line would otherwise be indistinguishable from a clean tree.
    #[test]
    fn an_unreadable_crates_dir_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        write_file(&dir.path().join("crates"), "not a directory\n");

        assert!(manifests(dir.path()).is_err());
        assert!(check(dir.path()).is_err());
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

    /// The whole gate over a fixture tree: enumerate, then scan what was
    /// enumerated, exactly as [`check`] does.
    fn sweep(root: &Path) -> Vec<Violation> {
        scan(root, &manifests(root).unwrap()).unwrap()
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
