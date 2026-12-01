//! Gate: no dependency edge outside `[dev-dependencies]` may enable the
//! `test-doubles` feature, the desktop's `wdio` feature or the `start-fault`
//! feature, and no `[features]` key other than the feature itself may enable
//! any of them.
//!
//! Cargo features are public on stable, so a test double gated behind one
//! cannot be made unreachable by construction. What IS enforceable is the
//! declaration that no shipped edge turns it on — this fails loud the moment
//! an edit moves such an edge under a production table, or wires it into
//! another feature (`default = ["test-doubles"]` ships the double in every
//! build without touching a dependency table at all).
//!
//! The GRAMMAR is Cargo's, never this file's: every manifest is read with
//! [`DeTable::parse`] from `toml` 1.1.2 — the version cargo 1.99 resolves and
//! parses manifests with — so a spelling Cargo BUILDS is a spelling this reads,
//! by construction rather than by chasing one escape at a time. A manifest that
//! fails to parse is REPORTED, never skipped: a gate silent over bytes it could
//! not read has proved nothing about them
//! (`reports_a_parse_failure_rather_than_skipping_the_manifest`).
//!
//! What is DECLARED is therefore the POLICY over the parsed document and the
//! bounds of the manifest set — not a reading of TOML. Each is locked by a test
//! naming it:
//!
//! - The OUTERMOST kind-named component of a value's key path decides.
//!   A `[patch]` or `[replace]` ROOT is production by POSITION, decided ahead of
//!   that rule (`flags_a_patch_table_entry`, `flags_a_replace_table_entry`) and
//!   only at the root, so a dev dependency NAMED `patch` stays silent —
//!   `does_not_flag_a_dev_dependency_named_patch`.
//!   A component BELOW a kind position is a dependency NAME, not a table:
//!   Cargo lets a dependency be called `dev-dependencies`, with `package`
//!   supplying the real crate. So `dev-dependencies = { package = "x", path =
//!   "../x", features = ["test-doubles"] }` under `[dependencies]` is a
//!   PRODUCTION edge and is FLAGGED —
//!   `flags_a_kind_named_dependency_key_under_the_production_table` and
//!   `flags_a_dependency_named_for_the_dev_table`. The mirror is silent for the
//!   same reason: under `[dev-dependencies]` a `dependencies` key names a dev
//!   edge — `does_not_flag_a_dependency_named_for_the_production_table`,
//!   `does_not_flag_a_bare_dependency_named_for_the_production_table` and
//!   `does_not_flag_a_dependencies_component_nested_under_a_dev_header`. The
//!   rule reaches the value path unchanged: under a header naming no kind, a
//!   `dependencies` component inside a dev edge's VALUE is a dev dependency
//!   named `dependencies`, so the silence is the rule's verdict —
//!   `does_not_flag_a_dependencies_table_nested_in_a_dev_value_under_a_target_header`
//!   is its value-path regression lock.
//!
//! - `[workspace.dependencies]` in the root manifest is refused conservatively,
//!   because that table cannot say which members inherit the edge under which
//!   kind — `flags_a_workspace_dependencies_entry_in_the_root_manifest`. Where
//!   every member inherits it only under `[dev-dependencies]` the refusal is a
//!   false NO: ACCEPTED, locked as a verdict by
//!   `flags_a_workspace_dependency_inherited_only_under_dev`.
//!
//! - `[package.metadata]` and `[workspace.metadata]` are NOT walked. Cargo
//!   defines both as free-form and reads no dependency data from either, so a
//!   `dependencies` component below one is a tool's own key and a `features`
//!   there stands where no list belongs — reading them as tables failed
//!   manifests Cargo builds
//!   (`does_not_read_a_package_metadata_subtree_as_a_dependency_table`,
//!   `does_not_read_a_workspace_metadata_subtree_as_a_dependency_table`). The
//!   exclusion is the SUBTREE, never the manifest —
//!   `a_metadata_subtree_does_not_silence_the_real_dependency_table`.
//!
//! - A value standing where a feature LIST belongs but shaped as a scalar, a
//!   table, or a list holding a non-string is REPORTED as unreadable, not
//!   ignored: at a position Cargo requires a list of feature names, Cargo
//!   refuses those shapes, so its edges are unknown to this gate too —
//!   `reports_a_scalar_features_value`, `reports_a_non_string_features_element`,
//!   `reports_a_features_key_below_the_features_table`. Bounded to positions a
//!   well-formed list could have made a violation, so a dependency NAMED
//!   `features` (`does_not_report_a_dependency_named_features`) and a malformed
//!   list under `[dev-dependencies]`
//!   (`does_not_report_a_malformed_features_value_under_the_dev_table`) stay
//!   silent.
//!
//! - A violation is labelled by the component that DECIDED: the source header's
//!   OWN spelling where a header supplied that component —
//!   `labels_a_target_header_violation_with_the_headers_own_spelling`,
//!   `labels_a_target_header_whose_cfg_carries_an_equals_sign`,
//!   `flags_a_quoted_dependencies_header` — else the bare `[kind]`, which is
//!   also what a path written wholly inside a value gets
//!   (`flags_a_nested_inline_dependencies_table`). The label names the deciding
//!   kind: `file:line` is what locates the violation, and that line is the
//!   ELEMENT's, not the array's — an array split over lines points at the
//!   element that names the feature
//!   (`flags_a_features_key_forwarding_across_a_multiline_array`).
//!
//! - At most ONE violation per LINE: the report quotes the line, so a second
//!   enabling element on it would only repeat the same text. A line enabling
//!   under `dependencies` AND `build-dependencies` reports one row, labelled by
//!   the first arm in the SOURCE —
//!   `reports_one_row_for_a_line_enabling_two_production_kinds`. What is lost is
//!   the second COORDINATE, never the verdict: the manifest still fails.
//!
//! The manifest set is WALKED, never listed: every `Cargo.toml` in the
//! workspace-root TREE outside [`SKIPPED_DIRS`], so an in-tree nested manifest
//! and a workspace exclusion are covered by the same rule as a member —
//! `sweeps_a_manifest_nested_below_a_member`,
//! `sweeps_the_workspace_excluded_tauri_manifest`. Three bounds on that
//! "every", each locked: the [`SKIPPED_DIRS`] subtrees are never entered at any
//! depth (`skips_build_output_vendored_js_and_the_git_dir`), a symlinked
//! directory is not descended (`does_not_descend_a_symlinked_directory`, whose
//! lock is `cfg(unix)` — the behaviour is the walk's on every platform, the
//! PROOF is unix-only), and a member declared outside the root is not reached
//! (`does_not_reach_an_out_of_tree_member`) — [`manifests`] states all three.
//! Keyed on the FEATURE NAME, never a crate list, for the same reason.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use toml::de::{DeTable, DeValue};

/// The feature names no production dependency edge may enable: the test
/// doubles; the desktop's `wdio`, which serves WebDriver and arms test
/// faults (`app/src-tauri/src/wdio_fault.rs`); and `start-fault`, which makes
/// the core's start panic on demand (`crates/hylla-core/src/entry.rs`).
const FEATURES: [&str; 3] = ["test-doubles", "wdio", "start-fault"];

/// [`FEATURES`] as a report names them.
fn feature_names() -> String {
    FEATURES.map(|f| format!("`{f}`")).join(" or ")
}

/// The one dependency table where enabling it is legitimate.
const ALLOWED_SECTION: &str = "dev-dependencies";

/// The label bytes this gate could not read as edges carry — a manifest
/// [`DeTable::parse`] refused, or a feature list Cargo itself would reject — so
/// they read as a gate failure rather than as a table name.
const UNPARSED_SECTION: &str = "unparsed manifest";

/// One manifest line enabling one of [`FEATURES`] outside [`ALLOWED_SECTION`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub file: PathBuf,
    pub line: usize,
    pub section: String,
    pub text: String,
}

/// Runs the gate: sweeps the manifests, prints every violation, and returns
/// `Err` (failing the `ci` step) if any were found. The clean line carries the
/// swept COUNT, and a sweep that read NOTHING is refused rather than reported
/// green — a gate that scanned no manifests has proved nothing about them.
///
/// That floor is NON-EMPTY only. That every manifest git TRACKS is swept is
/// asserted in the TEST tier, which both gates run — production here takes no
/// dependency on a git index that a working tree may lag. That assertion is a
/// SUBSET one: a swept manifest git does not track is reported, never asserted,
/// per `every_tracked_manifest_is_swept`.
pub fn check(workspace_root: &Path) -> Result<()> {
    let manifests = manifests(workspace_root)?;
    anyhow::ensure!(
        !manifests.is_empty(),
        "test-doubles-guard found no manifest under {}",
        workspace_root.display()
    );
    let violations = scan(workspace_root, &manifests)?;
    if violations.is_empty() {
        println!(
            "test-doubles-guard: no production dependency edge enables {} ({} manifests swept)",
            feature_names(),
            manifests.len()
        );
        return Ok(());
    }
    eprintln!(
        "\x1b[31mtest-doubles-guard: {} edge(s) enable {} outside [{ALLOWED_SECTION}]:\x1b[0m",
        violations.len(),
        feature_names()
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
        "{} is enabled outside [{ALLOWED_SECTION}]: move the entry under \
         [{ALLOWED_SECTION}], or drop the feature from it",
        feature_names()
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

/// Directories that hold manifests nobody here wrote: build output, vendored
/// JS, and git's own object store.
const SKIPPED_DIRS: [&str; 3] = ["target", "node_modules", ".git"];

/// Every `Cargo.toml` the walk below reaches, sorted for a stable report:
/// "every" is bounded by [`SKIPPED_DIRS`], whose subtrees are never entered
/// (`skips_build_output_vendored_js_and_the_git_dir`); by the `is_dir` arm
/// below testing the entry's OWN `file_type`, so a symlinked directory is not
/// descended and a link back up cannot loop the walk
/// (`does_not_descend_a_symlinked_directory`, a `cfg(unix)` lock — the arm runs
/// everywhere, the proof only where a symlink can be minted); and by the TREE
/// itself — this
/// descends, it never resolves `members`, so a member declared outside the root
/// is not reached (`does_not_reach_an_out_of_tree_member`). Walked rather than
/// listed, so a workspace exclusion (`app/src-tauri`) and a nested manifest
/// (`crates/*/fuzz`) are covered by the same rule as a member. Any `read_dir`
/// failure is an error, never a shorter list.
pub(crate) fn manifests(workspace_root: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut pending = vec![workspace_root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let entries =
            std::fs::read_dir(&dir).with_context(|| format!("read_dir {}", dir.display()))?;
        for entry in entries {
            let entry = entry.with_context(|| format!("read_dir {}", dir.display()))?;
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_str();
            let kind = entry
                .file_type()
                .with_context(|| format!("file_type {}", path.display()))?;
            if kind.is_dir() {
                if !name.is_some_and(|n| SKIPPED_DIRS.contains(&n)) {
                    pending.push(path);
                }
            } else if is_manifest(&path) {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// The one predicate deciding what is a manifest, so the walk above and the
/// tracked-side filter in `every_tracked_manifest_is_swept` compare under the
/// same rule rather than two spellings of it.
fn is_manifest(path: &Path) -> bool {
    path.file_name() == Some(std::ffi::OsStr::new("Cargo.toml"))
}

/// One component of a value's key path, with the byte span of the key that
/// named it. The span is what recovers the SOURCE spelling of a table header:
/// the parsed document keeps none, because `[a.b]` and `a.b = { … }` are the
/// same table to Cargo and the report must still name the one written.
struct Key {
    name: String,
    span: std::ops::Range<usize>,
}

/// Scans one manifest: parses it with Cargo's reader, then walks the document.
/// Violations come back sorted by SOURCE offset — the parsed map is key-ordered,
/// so a report in map order would name whichever arm sorts first rather than the
/// one a reader meets first, and the per-line limit below would keep the wrong
/// coordinate.
fn scan_manifest(workspace_root: &Path, path: &Path) -> Result<Vec<Violation>> {
    let content =
        std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let file = path
        .strip_prefix(workspace_root)
        .unwrap_or(path)
        .to_path_buf();

    let doc = match DeTable::parse(&content) {
        Ok(doc) => doc,
        // Fail loud: a manifest this cannot read is one whose edges are
        // unknown, and an unknown edge is not a clean one.
        Err(err) => {
            return Ok(vec![Violation {
                file,
                line: line_at(&content, err.span().map_or(0, |s| s.start)),
                section: UNPARSED_SECTION.to_string(),
                text: err.message().to_string(),
            }]);
        }
    };

    let mut hits: Vec<(usize, String)> = Vec::new();
    visit(doc.get_ref(), &content, &mut Vec::new(), &mut hits);
    hits.sort_by_key(|(at, _)| *at);

    let mut out: Vec<Violation> = Vec::new();
    for (at, section) in hits {
        let line = line_at(&content, at);
        // At most one violation per LINE: the report quotes the line, so a
        // second enabling element on it would repeat the same text.
        if out.last().is_some_and(|v| v.line == line) {
            continue;
        }
        out.push(Violation {
            file: file.clone(),
            line,
            section,
            text: line_text(&content, at),
        });
    }
    Ok(out)
}

/// Walks every table Cargo reads — the whole document except the
/// `[package.metadata]` and `[workspace.metadata]` subtrees [`is_opaque_metadata`]
/// refuses — carrying the key path down to each value.
/// Not a listed set of tables: the outermost-kind rule is what decides, and a
/// `dependencies` table written inside a VALUE is as real to Cargo as one a
/// header named — `flags_a_nested_inline_dependencies_table`.
fn visit(table: &DeTable<'_>, src: &str, stack: &mut Vec<Key>, out: &mut Vec<(usize, String)>) {
    for (key, value) in table.iter() {
        stack.push(Key {
            name: key.get_ref().to_string(),
            span: key.span(),
        });
        if is_opaque_metadata(stack) {
            stack.pop();
            continue;
        }
        match value.get_ref() {
            DeValue::Table(nested) => {
                report_shape(src, stack, value.span().start, out);
                visit(nested, src, stack, out);
            }
            DeValue::Array(array) => {
                for element in array.iter() {
                    match element.get_ref() {
                        DeValue::String(s) => {
                            if let Some(feature) = named_feature(s)
                                && let Some(section) = classify(src, stack, feature)
                            {
                                out.push((element.span().start, section));
                            }
                        }
                        DeValue::Table(nested) => {
                            report_shape(src, stack, element.span().start, out);
                            visit(nested, src, stack, out);
                        }
                        _ => report_shape(src, stack, element.span().start, out),
                    }
                }
            }
            _ => report_shape(src, stack, value.span().start, out),
        }
        stack.pop();
    }
}

/// Is this path AT OR BELOW `[package.metadata]` or `[workspace.metadata]`? Cargo
/// defines both subtrees as free-form and reads no dependency data from either,
/// so no key below them is an edge and no `features` there stands where a list
/// belongs — whatever the components below spell.
fn is_opaque_metadata(stack: &[Key]) -> bool {
    stack.len() >= 2
        && matches!(stack[0].name.as_str(), "package" | "workspace")
        && stack[1].name == "metadata"
}

/// The section to report for an element naming `feature`, one of
/// [`FEATURES`], or `None` where it enables nothing this gate forbids. Only two
/// lists turn a feature on: a `[features]` key, and a dependency's `features`.
/// Anywhere else the name is identity, not an enable — `path`, `git`,
/// `package` and `registry` may all spell it.
fn classify(src: &str, stack: &[Key], feature: &str) -> Option<String> {
    if stack.len() == 2 && stack[0].name == "features" {
        // The same-name passthrough IS the declaration of the feature; only
        // some OTHER key turning it on is an unwanted enable.
        return (stack[1].name != feature).then(|| features_section(src, stack));
    }
    if stack.last()?.name != "features" {
        return None;
    }
    production_section(src, stack)
}

/// Is this key path a position where Cargo requires a LIST of feature names —
/// a `[features]` key, or a dependency entry's own `features`? A `features`
/// component sitting AT a kind position is a dependency NAME, not a list:
/// `[dependencies] features = "1"` is a crate called `features`, which is why
/// the dependency arm demands two components below the kind.
fn is_feature_list(names: &[&str]) -> bool {
    if names.len() == 2 && names[0] == "features" {
        return true;
    }
    names.last() == Some(&"features") && kind_at(names).is_some_and(|(at, _)| at + 2 < names.len())
}
/// Reports a value standing where a feature list belongs but shaped as
/// something else — a scalar, a table, or a list element that is not a string.
/// At a position Cargo requires a list of feature names, Cargo REFUSES those
/// shapes, so this gate cannot read the manifest's edges either, and it carries
/// [`UNPARSED_SECTION`] for the same reason a manifest
/// [`DeTable::parse`] rejected does: staying silent would be a green line over
/// bytes whose edges are unknown. Gated on [`classify`] so the report fires
/// only where a well-formed list COULD have named a forbidden edge — a
/// malformed one under [`ALLOWED_SECTION`] hides nothing this gate rules on
/// (`does_not_report_a_malformed_features_value_under_the_dev_table`).
fn report_shape(src: &str, stack: &[Key], at: usize, out: &mut Vec<(usize, String)>) {
    let names: Vec<&str> = stack.iter().map(|k| k.name.as_str()).collect();
    // A forbidden feature's own declaration enables nothing, however shaped.
    if is_feature_list(&names) && FEATURES.iter().all(|f| classify(src, stack, f).is_some()) {
        out.push((at, UNPARSED_SECTION.to_string()));
    }
}

/// The production dependency table a `features` element sits under, if any,
/// labelled by the component that DECIDED. `at < header` is exactly where a
/// source header supplied that component, so the section never names a table
/// the manifest does not spell — see
/// `labels_a_target_header_violation_with_the_headers_own_spelling`, whose
/// header raw and bare kind DIFFER so the two arms are distinguishable, against
/// the walked one in `flags_a_nested_inline_dependencies_table`.
fn production_section(src: &str, stack: &[Key]) -> Option<String> {
    let names: Vec<&str> = stack.iter().map(|k| k.name.as_str()).collect();
    let (at, kind) = kind_at(&names)?;
    if kind == ALLOWED_SECTION {
        return None;
    }
    Some(match header_span(src, stack) {
        Some((len, raw)) if at < len => raw,
        _ => format!("[{kind}]"),
    })
}

/// How a `[features]` violation is reported: the header's own spelling where one
/// owns the key, else the bare table a dotted key named.
fn features_section(src: &str, stack: &[Key]) -> String {
    match header_span(src, stack) {
        Some((1, raw)) => raw,
        _ => "[features]".to_string(),
    }
}

/// How many LEADING path components a source table header supplied, and that
/// header's own text — `None` where none did. Taken from the DEEPEST
/// header-borne component, because a table may be reached through headers
/// written at different depths (`[workspace]` then `[workspace.dependencies]`)
/// and it is the innermost that names the table the report should quote.
fn header_span(src: &str, stack: &[Key]) -> Option<(usize, String)> {
    stack
        .iter()
        .enumerate()
        .rev()
        .find_map(|(i, k)| header_line(src, &k.span).map(|raw| (i + 1, raw)))
}

/// The header line a key span sits on, or `None` where the key was written as a
/// dotted key or inside a value. A header is ONE line, so the line IS the
/// spelling, and the LINE is what decides: it is a header only when the whole
/// of it is one bracketed group. A cfg predicate quotes an `=`, so the key's
/// same-line prefix cannot separate a header from a value —
/// `labels_a_target_header_whose_cfg_carries_an_equals_sign`.
/// A key written inside a value cannot reach that shape: its line carries the
/// key and its `=` outside any bracket pair. One further bound: an
/// array-of-tables (`[[bin]]`) names no dependency table and is refused rather
/// than labelled.
fn header_line(src: &str, span: &std::ops::Range<usize>) -> Option<String> {
    let start = src[..span.start].rfind('\n').map_or(0, |i| i + 1);
    let end = src[span.end..]
        .find('\n')
        .map_or(src.len(), |i| span.end + i);
    let line = strip_comment(&src[start..end]).trim();
    let inner = line.strip_prefix('[')?.strip_suffix(']')?;
    (!inner.starts_with('[')).then(|| line.to_string())
}

/// The 1-based line a byte offset falls on.
fn line_at(src: &str, at: usize) -> usize {
    src[..at.min(src.len())]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
        + 1
}

/// The trimmed source line a byte offset falls on — what the report quotes.
fn line_text(src: &str, at: usize) -> String {
    let at = at.min(src.len());
    let start = src[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = src[at..].find('\n').map_or(src.len(), |i| at + i);
    src[start..end].trim().to_string()
}

/// Which dependency table a dotted path names, and WHERE that component sits so
/// the caller can label the decision by its own source. `[patch.*]` and
/// `[replace]` are top-level only and are matched at the ROOT of the path, so a
/// dependency NAMED `patch` under the dev table does not read as one; otherwise
/// the OUTERMOST matching component decides, because everything below a kind
/// position is a dependency NAME. `target.'cfg(unix)'.dev-dependencies.foo`
/// reads as dev, and so does `…dev-dependencies.dependencies`, a dev edge on a
/// crate that renamed itself with `package`.
fn kind_at<'a>(parts: &[&'a str]) -> Option<(usize, &'a str)> {
    if let Some(root @ ("patch" | "replace")) = parts.first().copied() {
        return Some((0, root));
    }
    parts.iter().enumerate().find_map(|(i, p)| match *p {
        kind @ ("dependencies" | "dev-dependencies" | "build-dependencies") => Some((i, kind)),
        _ => None,
    })
}

/// Which of [`FEATURES`] this feature-list ELEMENT names, if any: the bare
/// name, or a `<dep>/test-doubles` forwarding form including the weak
/// `<dep>?/` and explicit `dep:<dep>/` spellings. Compared whole, never as a
/// substring, so `test-doubles-extra` is a different feature.
fn named_feature(s: &str) -> Option<&'static str> {
    FEATURES.into_iter().find(|&feature| {
        s == feature
            || s.strip_suffix(feature)
                .is_some_and(|prefix| prefix.ends_with('/'))
    })
}

/// Drops a `#` comment tail that starts outside a string. Used only to recover
/// a table header's own spelling for the report — never to decide a verdict,
/// which is [`DeTable::parse`]'s alone.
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

    /// The desktop's `wdio` feature serves WebDriver and arms test faults: a
    /// default that enables it would ship both in every build.
    #[test]
    fn flags_a_default_enabling_wdio() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[features]\ndefault = [\"wdio\"]\nwdio = [\"dep:tauri-plugin-wdio-webdriver\"]\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(
            violations
                .iter()
                .map(|v| (v.line, v.section.as_str()))
                .collect::<Vec<_>>(),
            [(2, "[features]")]
        );
    }

    /// `start-fault` makes the core's start panic when a variable is set: a
    /// default or a production edge that enables it would ship that switch.
    #[test]
    fn flags_a_default_and_a_production_dependency_enabling_start_fault() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[features]\ndefault = [\"start-fault\"]\nstart-fault = [\"hylla-core/start-fault\"]\n\n[dependencies]\nhylla-core = { path = \"../hylla-core\", features = [\"start-fault\"] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(
            violations
                .iter()
                .map(|v| (v.line, v.section.as_str()))
                .collect::<Vec<_>>(),
            [(2, "[features]"), (6, "[dependencies]")]
        );
    }

    #[test]
    fn flags_a_production_dependency_enabling_wdio() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\nhylla-app = { path = \"../hylla-app\", features = [\"hylla-app/wdio\"] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(
            violations
                .iter()
                .map(|v| (v.line, v.section.as_str()))
                .collect::<Vec<_>>(),
            [(2, "[dependencies]")]
        );
    }

    /// Declaring `wdio` itself enables nothing, and a feature named after it is
    /// another feature.
    #[test]
    fn does_not_flag_the_wdio_declaration_or_a_longer_name() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[features]\nwdio = [\"dep:tauri-plugin-wdio-webdriver\"]\ndefault = [\"wdio-extra\"]\nwdio-extra = []\n",
        );

        assert!(sweep(dir.path()).is_empty());
    }

    /// The root manifest's `[workspace.dependencies]` is refused conservatively:
    /// a member inheriting it with `{ workspace = true }` under `[dependencies]`
    /// ships the feature, and the table itself cannot say which members do. A
    /// DECLARED LIMIT rides on that: where every member inherits the edge only
    /// under `[dev-dependencies]`, the refusal is a false NO, accepted rather
    /// than resolved — [`manifests`] already reads every member in the tree
    /// outside [`SKIPPED_DIRS`]; resolving it needs each member's inheritance
    /// KIND correlated back to this table, which the per-manifest scan does not
    /// do.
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

    /// The ACCEPTED false NO, locked as a verdict: the root table plus
    /// `{ workspace = true }` under the member's `[dev-dependencies]` still
    /// reports the root table, count one. The name states the SCENARIO the
    /// fixture builds, not a distinction the scan draws — the members are a
    /// TRIPWIRE, carrying no features array of their own and so unable to
    /// produce a violation. A scan that ever correlated the member's kind back
    /// would drop this to zero and turn the assertion red.
    #[test]
    fn flags_a_workspace_dependency_inherited_only_under_dev() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            &dir.path().join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/y\"]\n\n[workspace.dependencies]\nx = { path = \"crates/x\", features = [\"test-doubles\"] }\n",
        );
        write_manifest(dir.path(), "x", "[package]\nname = \"x\"\n");
        write_manifest(
            dir.path(),
            "y",
            "[package]\nname = \"y\"\n\n[dev-dependencies]\nx = { workspace = true }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].file, PathBuf::from("Cargo.toml"));
        assert_eq!(violations[0].line, 5);
        assert_eq!(violations[0].section, "[workspace.dependencies]");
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
            "[features]\ndevserver = [\"dep:hylla-storage-sqlite\"]\ntest-doubles = [\"hylla-ingest/test-doubles\"]\n",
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

    /// A BARE self-enable needs no slash: the crate declaring the feature
    /// turns its own double on for every build that takes the default.
    #[test]
    fn flags_a_bare_self_enable_under_features() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[features]\ndefault = [\"test-doubles\"]\ntest-doubles = []\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 2);
        assert_eq!(violations[0].section, "[features]");
    }

    /// A file-scope dotted key defines the features table a header would.
    #[test]
    fn flags_a_file_scope_dotted_features_key() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "features.default = [\"hylla-ingest/test-doubles\"]\n\n[package]\nname = \"hylla-fake\"\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 1);
        assert_eq!(violations[0].section, "[features]");
    }

    /// …and its same-name form is still the declaration, not an enable.
    #[test]
    fn does_not_flag_a_file_scope_dotted_same_name_features_key() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "features.test-doubles = [\"hylla-ingest/test-doubles\"]\n",
        );

        assert!(sweep(dir.path()).is_empty());
    }

    /// A key named `features` under another table is that table's field, not
    /// the features table.
    #[test]
    fn does_not_read_a_dependency_features_field_as_the_features_table() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dev-dependencies.foo]\npath = \"../foo\"\nfeatures = [\"test-doubles\"]\n",
        );

        assert!(sweep(dir.path()).is_empty());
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

    /// The double-quoted `cfg` spelling splits the same as the literal one.
    #[test]
    fn flags_a_double_quoted_cfg_target_dependency() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[target.\"cfg(unix)\".dependencies]\nfoo = { path = \"../foo\", features = [\"test-doubles\"] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].section, "[target.\"cfg(unix)\".dependencies]");
    }

    /// `[patch.*]` rewrites what every production edge in the graph resolves
    /// to, so it enables the feature as effectively as a dependency table.
    #[test]
    fn flags_a_patch_table_entry() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            &dir.path().join("Cargo.toml"),
            "[workspace]\n\n[patch.crates-io]\nhylla-ingest = { path = \"crates/hylla-ingest\", features = [\"test-doubles\"] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 4);
        assert_eq!(violations[0].section, "[patch.crates-io]");
    }

    /// `[replace]` is the older spelling of the same substitution.
    #[test]
    fn flags_a_replace_table_entry() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            &dir.path().join("Cargo.toml"),
            "[replace]\n\"foo:0.1.0\" = { path = \"crates/foo\", features = [\"test-doubles\"] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].section, "[replace]");
    }

    /// A dependency NAMED `patch` under the dev table is a dev dependency —
    /// the patch rule matches the ROOT of the table path, not any component.
    #[test]
    fn does_not_flag_a_dev_dependency_named_patch() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dev-dependencies.patch]\npath = \"../patch\"\nfeatures = [\"test-doubles\"]\n",
        );

        assert!(sweep(dir.path()).is_empty());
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

    /// A dependency ENTRY may open its array and end the line, so the reported
    /// coordinate is the ELEMENT's line, not the key's — a reader sent to line 2
    /// finds no feature name there.
    #[test]
    fn flags_a_dependency_entry_whose_features_array_spans_lines() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\nfoo = { path = \"../foo\", features = [\n    \"test-doubles\",\n] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 3);
        assert_eq!(violations[0].section, "[dependencies]");
    }

    /// A HEADERLESS dotted entry names its own table, and the enable lands on a
    /// line holding no key at all — so the section can only come from the key
    /// PATH, and the coordinate only from the element's own span.
    #[test]
    fn flags_a_headerless_dotted_dependency_across_a_multiline_array() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "dependencies.foo = { path = \"../foo\", features = [\n    \"test-doubles\",\n] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 2);
        assert_eq!(violations[0].section, "[dependencies]");
    }

    /// …and the split shape is no blanket flag: its dev spelling stays exempt,
    /// so the coordinate rule buys no lenience on the kind rule.
    #[test]
    fn does_not_flag_a_headerless_dotted_dev_dependency_across_a_multiline_array() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "dev-dependencies.foo = { path = \"../foo\", features = [\n    \"test-doubles\",\n] }\n",
        );

        assert!(sweep(dir.path()).is_empty());
    }

    /// The element, its CLOSING bracket and a further field may share a line, so
    /// the line carries a `=` belonging to a sibling of the array. The table is
    /// the element's own key PATH, never anything that line spells.
    #[test]
    fn flags_a_headerless_dotted_dependency_closing_with_a_trailing_field() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "dependencies.foo = { features = [\n    \"test-doubles\" ], package = \"bar\" }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 2);
        assert_eq!(violations[0].section, "[dependencies]");
    }

    /// The headered spelling of that same shape: here the header alone names
    /// the table, so this one stands whichever key wins — it is the control
    /// telling a key-selection defect apart from a bracket-depth one.
    #[test]
    fn flags_a_headered_dependency_closing_with_a_trailing_field() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\nfoo = { features = [\n    \"test-doubles\" ], package = \"bar\" }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 3);
        assert_eq!(violations[0].section, "[dependencies]");
    }

    /// A fully-inline nested table names its dependency component INSIDE the
    /// value, so nothing left of the first `=` says `dependencies` and the
    /// section can only come from walking the inline keys down to the array.
    /// Reported as `[dependencies]`, the spelling every headerless key gets —
    /// see `flags_a_file_scope_dotted_dependency_key`.
    #[test]
    fn flags_a_nested_inline_dependencies_table() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "target.'cfg(unix)' = { dependencies = { b = { path = \"../b\", features = [\"test-doubles\"] } } }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 1);
        assert_eq!(violations[0].section, "[dependencies]");
    }

    /// The same shape with the array split over lines: the table comes from the
    /// key PATH and the coordinate from the element, and the element's line
    /// spells neither.
    #[test]
    fn flags_a_nested_inline_dependencies_table_across_lines() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "target.'cfg(unix)' = { dependencies = { b = { features = [\n    \"test-doubles\",\n] } } }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 2);
        assert_eq!(violations[0].section, "[dependencies]");
    }

    /// The nested TABLE itself split over lines, not just its array — a shape
    /// TOML 1.0 refuses and Cargo accepts, so the reader must be Cargo's.
    /// Asserted under a header and at file scope, because the header supplies a
    /// path prefix and could hide a value path that resolves to nothing.
    #[test]
    fn flags_a_nested_inline_dependencies_table_split_across_lines() {
        for prefix in ["[target.'cfg(unix)']\n", ""] {
            let dir = tempfile::tempdir().unwrap();
            let content = format!(
                "{prefix}x = {{ dependencies = {{\nb = {{ features = [\"test-doubles\"] }} }} }}\n"
            );
            write_manifest(dir.path(), "hylla-fake", &content);

            let violations = sweep(dir.path());
            assert_eq!(violations.len(), 1, "prefix {prefix:?}: {violations:?}");
            assert_eq!(violations[0].section, "[dependencies]");
            assert_eq!(
                violations[0].line,
                if prefix.is_empty() { 2 } else { 3 },
                "prefix {prefix:?}"
            );
        }
    }

    /// The mirror of the split shape, and the lock on the carried path being
    /// used INSTEAD of the continuation line's own key rather than after it: the
    /// dev table is opened on line 1 and the dependency on line 2 is NAMED
    /// `dependencies`. Prepending the line's key would put that name outermost
    /// and flag a dev edge.
    #[test]
    fn does_not_flag_a_dependency_named_for_the_production_table_split_across_lines() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "x = { dev-dependencies = {\ndependencies = { features = [\"test-doubles\"] } } }\n",
        );

        assert_eq!(sweep(dir.path()), vec![]);
    }

    /// A triple-quoted string is ONE value that may span lines, so the
    /// `features` array after its closer is a live production edge — a reader
    /// that ends the string at the line break sees the array as string content.
    /// Both spellings, because a literal `'''` takes no escapes and a basic
    /// `"""` does.
    #[test]
    fn flags_a_multi_line_basic_string_inside_an_inline_dependency_table() {
        for q in ["\"\"\"", "'''"] {
            let dir = tempfile::tempdir().unwrap();
            let content = format!(
                "[dependencies]\na = {{ path = {q}\n../a{q}, features = [\"test-doubles\"] }}\n"
            );
            write_manifest(dir.path(), "hylla-fake", &content);

            let violations = sweep(dir.path());
            assert_eq!(violations.len(), 1, "quote {q}: {violations:?}");
            assert_eq!(violations[0].line, 3, "quote {q}");
            assert_eq!(violations[0].section, "[dependencies]", "quote {q}");
        }
    }

    /// A line-ending backslash inside a multi-line basic string trims the break
    /// and the whitespace after it, so `"""test-\` + `doubles"""` IS the feature
    /// name Cargo enables. A reader that rebuilds the string from the closing
    /// line alone sees `doubles` and the production edge goes silent.
    #[test]
    fn flags_a_line_ending_backslash_splitting_the_feature_name() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\na = { path = \"../a\", features = [\"\"\"test-\\\ndoubles\"\"\"] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert_eq!(violations[0].line, 2);
        assert_eq!(violations[0].section, "[dependencies]");
    }

    /// A `#` inside string CONTENT is content, not a comment. A reader that
    /// strips comments per line ahead of the value deletes the string's closer
    /// with the tail, and every later edge in the manifest goes silent.
    #[test]
    fn flags_a_hash_inside_multi_line_string_content() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\na = { path = \"\"\"\n../a #1\"\"\", features = [\"test-doubles\"] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert_eq!(violations[0].line, 3);
        assert_eq!(violations[0].section, "[dependencies]");
    }

    /// Up to two quotes may sit against a multi-line delimiter, so `"""x""""`
    /// closes at the LAST three and its content is `x"`. Closing at the FIRST
    /// three leaves a stray quote that swallows `, features = [` as a string.
    #[test]
    fn flags_a_four_quote_closer_before_the_features_array() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\na = { path = \"\"\"x\"\"\"\", features = [\"test-doubles\"] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert_eq!(violations[0].line, 2);
        assert_eq!(violations[0].section, "[dependencies]");
    }

    /// A manifest the parser refuses is REPORTED, not skipped: its edges are
    /// unknown, and a gate that reads an unknown as clean can be silenced by
    /// writing something it cannot parse. The message is the parser's own.
    #[test]
    fn reports_a_parse_failure_rather_than_skipping_the_manifest() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(dir.path(), "hylla-fake", "[dependencies\nfoo = \"1\"\n");

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert_eq!(violations[0].section, UNPARSED_SECTION);
        assert!(!violations[0].text.is_empty());
        assert!(check(dir.path()).is_err());
    }

    /// Locks the EXEMPTION the walk reaches: the dev spelling of that nested
    /// shape is silent, so the walk is not a blanket flag of any nested
    /// `features` array. It cannot show the walk RUNS — deleting the walk
    /// leaves this line silent too, and
    /// `flags_a_nested_inline_dependencies_table` is what dies then.
    #[test]
    fn does_not_flag_a_nested_inline_dev_dependencies_table() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "target.'cfg(unix)' = { dev-dependencies = { b = { features = [\"test-doubles\"] } } }\n",
        );

        assert!(sweep(dir.path()).is_empty());
    }

    /// Two `features` arrays on ONE line under DIFFERENT dependency kinds: the
    /// production one carries the feature and is reported under its own kind.
    /// Pooling the line's elements and resolving them against whichever array
    /// the walk saw LAST loses this enable entirely.
    #[test]
    fn flags_only_the_production_array_of_two_kinds_on_one_line() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "target.'cfg(unix)' = { dependencies = { b = { features = [\"test-doubles\"] } }, dev-dependencies = { a = { features = [\"serde\"] } } }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 1);
        assert_eq!(violations[0].section, "[dependencies]");
    }

    /// The same line with the arms swapped — dev carries the feature, the
    /// production entry carries something else — is a legitimate dev enable and
    /// must stay silent. A guard may only say NO: resolving the line against
    /// its LAST array reports this one as `[dependencies]`.
    #[test]
    fn does_not_flag_a_dev_array_beside_a_production_array_on_one_line() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "target.'cfg(unix)' = { dev-dependencies = { a = { features = [\"test-doubles\"] } }, dependencies = { b = { features = [\"serde\"] } } }\n",
        );

        assert!(sweep(dir.path()).is_empty());
    }

    /// The enabling array LAST, under a kind different from the line's FIRST
    /// array: resolution is per array in both directions, so the trailing
    /// production arm is flagged under its own kind. Resolving every array
    /// against the line's first one reads this enable as dev and loses it.
    #[test]
    fn flags_the_trailing_production_array_after_a_dev_array_on_one_line() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "target.'cfg(unix)' = { dev-dependencies = { a = { features = [\"serde\"] } }, dependencies = { b = { features = [\"test-doubles\"] } } }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 1);
        assert_eq!(violations[0].section, "[dependencies]");
    }

    /// The declared per-LINE limit, asserted rather than assumed: two enabling
    /// arrays under DIFFERENT production kinds on one line report ONE row,
    /// labelled by the arm that decided first. The second kind's coordinate is
    /// what is lost — the manifest still fails.
    #[test]
    fn reports_one_row_for_a_line_enabling_two_production_kinds() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "target.'cfg(unix)' = { dependencies = { b = { features = [\"test-doubles\"] } }, build-dependencies = { c = { features = [\"test-doubles\"] } } }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 1);
        assert_eq!(violations[0].section, "[dependencies]");
        assert!(check(dir.path()).is_err());
    }

    /// A `dependencies` component nested in the VALUE under a
    /// `[dev-dependencies]` header names a FIELD of a dev edge's spec, not a
    /// table: the header's kind is outermost and wins, so this is silent.
    #[test]
    fn does_not_flag_a_dependencies_component_nested_under_a_dev_header() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dev-dependencies]\nx = { dependencies = { b = { features = [\"test-doubles\"] } } }\n",
        );

        assert!(sweep(dir.path()).is_empty());
    }

    /// THE ESCAPE the outermost rule closes: a dependency literally NAMED
    /// `dev-dependencies` under `[dependencies]`, with `package` supplying the
    /// real crate, is a valid production edge Cargo resolves — and is flagged
    /// under the header's kind, not read as the dev table.
    #[test]
    fn flags_a_kind_named_dependency_key_under_the_production_table() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\ndev-dependencies = { package = \"x\", path = \"../x\", features = [\"test-doubles\"] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 2);
        assert_eq!(violations[0].section, "[dependencies]");
        assert!(check(dir.path()).is_err());
    }

    /// The same escape without a resolvable spec: the name buys nothing either
    /// way, so the bare shape is flagged under `[dependencies]` too.
    #[test]
    fn flags_a_dependency_named_for_the_dev_table() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\ndev-dependencies = { features = [\"test-doubles\"] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 2);
        assert_eq!(violations[0].section, "[dependencies]");
    }

    /// The mirror, and the reason the rule is symmetric rather than a lenience:
    /// a dev edge on a crate named `dependencies` is a DEV edge, so a guard that
    /// may only say NO stays silent on it.
    #[test]
    fn does_not_flag_a_dependency_named_for_the_production_table() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dev-dependencies]\ndependencies = { package = \"x\", path = \"../x\", features = [\"test-doubles\"] }\n",
        );

        assert!(sweep(dir.path()).is_empty());
    }

    /// The same mirror without a resolvable spec: the bare shape under
    /// `[dev-dependencies]` is a dev edge on a crate named `dependencies`, so it
    /// is silent for the same reason the specced one is.
    #[test]
    fn does_not_flag_a_bare_dependency_named_for_the_production_table() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dev-dependencies]\ndependencies = { features = [\"test-doubles\"] }\n",
        );

        assert!(sweep(dir.path()).is_empty());
    }

    /// The label is the header's OWN spelling, not the bare kind it matched:
    /// here the two differ, so a report naming `[dependencies]` would send a
    /// reader to a table this manifest does not have.
    #[test]
    fn labels_a_target_header_violation_with_the_headers_own_spelling() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[target.'cfg(unix)'.dependencies]\ndev-dependencies = { package = \"x\", path = \"../x\", features = [\"test-doubles\"] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 2);
        assert_eq!(violations[0].section, "[target.'cfg(unix)'.dependencies]");
    }

    /// The cfg predicate real manifests write carries an `=` INSIDE its quotes.
    /// The deciding `dependencies` component still sits in that header, so the
    /// label is the header — naming `[dependencies]` would send a reader to a
    /// table this manifest does not have.
    #[test]
    fn labels_a_target_header_whose_cfg_carries_an_equals_sign() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[target.'cfg(target_os = \"linux\")'.dependencies]\nx = { path = \"../x\", features = [\"test-doubles\"] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 2);
        assert_eq!(
            violations[0].section,
            "[target.'cfg(target_os = \"linux\")'.dependencies]"
        );
    }

    /// A scalar where a feature list belongs: Cargo refuses the manifest, so
    /// the edge is unknown and the gate says so rather than reading green.
    #[test]
    fn reports_a_scalar_features_value() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\nx = { path = \"../x\", features = \"test-doubles\" }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 2);
        assert_eq!(violations[0].section, UNPARSED_SECTION);
    }

    /// Same rule one level in: a list element that is not a string.
    #[test]
    fn reports_a_non_string_features_element() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\nx = { path = \"../x\", features = [1] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].section, UNPARSED_SECTION);
    }

    /// `[features]` holds arrays, so a table below it makes every key under it
    /// a path Cargo cannot read as a feature — reported at the table.
    #[test]
    fn reports_a_features_key_below_the_features_table() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[features.extra]\nnested = [\"test-doubles\"]\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].section, UNPARSED_SECTION);
    }

    /// The bound on that report: `features` AT a kind position is a dependency
    /// NAME, and a version string under it is a manifest Cargo builds.
    #[test]
    fn does_not_report_a_dependency_named_features() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\nfeatures = \"1.0\"\n",
        );

        assert!(sweep(dir.path()).is_empty());
    }

    /// The other bound: no shape under the allowed table can name a forbidden
    /// edge, so an unreadable list there hides nothing this gate rules on.
    #[test]
    fn does_not_report_a_malformed_features_value_under_the_dev_table() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dev-dependencies]\nx = { path = \"../x\", features = \"test-doubles\" }\n",
        );

        assert!(sweep(dir.path()).is_empty());
    }

    /// The NAME rule on the value path: a `dependencies` component inside the
    /// VALUE of a dev edge, under a header naming no kind, so the value path
    /// alone decides. The outermost kind is the dev one and the component below
    /// it names a dev dependency called `dependencies`, so the silence is the
    /// verdict — locked here so a value-path rewrite cannot turn it into a flag.
    #[test]
    fn does_not_flag_a_dependencies_table_nested_in_a_dev_value_under_a_target_header() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[target.'cfg(unix)']\ndev-dependencies = { dependencies = { b = { features = [\"test-doubles\"] } } }\n",
        );

        assert!(sweep(dir.path()).is_empty());
    }

    /// One line may close entry `a`'s array and open sibling `b`'s: the element
    /// on it belongs to `b`, and the per-line limit must not attribute it to the
    /// entry whose array the line began inside.
    #[test]
    fn flags_a_second_array_opened_on_the_line_that_closed_the_first() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "dependencies = { a = { features = [\n    \"x\" ] }, b = { features = [\"test-doubles\"] } }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 2);
        assert_eq!(violations[0].section, "[dependencies]");
    }

    /// `features` must be the WHOLE key: `x-features` is a DIFFERENT key and
    /// enables nothing. Drop the `-` there and this line flags.
    #[test]
    fn does_not_read_a_key_ending_in_features_as_the_features_key() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\nfoo = { path = \"../foo\", x-features = [\"test-doubles\"] }\n",
        );

        assert!(sweep(dir.path()).is_empty());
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

    /// A dependency LIVING at a path that ends in the feature name enables
    /// nothing: only a `features` list turns a feature on.
    #[test]
    fn does_not_flag_a_dependency_path_ending_in_the_feature_name() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\nfoo = { path = \"../test-doubles\" }\n",
        );

        assert!(sweep(dir.path()).is_empty());
    }

    /// Nor does a git URL whose last segment spells it.
    #[test]
    fn does_not_flag_a_dependency_git_url_ending_in_the_feature_name() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\nfoo = { git = \"https://example.invalid/test-doubles\", tag = \"v1\" }\n",
        );

        assert!(sweep(dir.path()).is_empty());
    }

    /// Nor a renamed dependency whose real package — or registry — is named
    /// for it; those are identity, not a feature list.
    #[test]
    fn does_not_flag_a_package_or_registry_value_spelling_the_feature() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\nfoo = { package = \"test-doubles\", version = \"1\" }\nbar = { version = \"1\", registry = \"test-doubles\" }\n",
        );

        assert!(sweep(dir.path()).is_empty());
    }

    /// …and the restriction is not blanket silence: the real enable beside
    /// such a path is still caught, on its own line.
    #[test]
    fn flags_the_features_list_beside_a_path_spelling_the_feature() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\nfoo = { path = \"../test-doubles\" }\nbar = { path = \"../test-doubles\", features = [\"test-doubles\"] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 3);
        assert_eq!(violations[0].section, "[dependencies]");
    }

    /// `default-features` is one key, not a `features` one — and the value it
    /// takes is no list.
    #[test]
    fn does_not_read_default_features_as_a_feature_list() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[dependencies]\nfoo = { path = \"../foo\", default-features = false, package = \"test-doubles\" }\n",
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

    /// The walk reaches a manifest nested below a member, which no member-list
    /// sweep sees.
    #[test]
    fn sweeps_a_manifest_nested_below_a_member() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(dir.path(), "hylla-a", "[package]\n");
        let fuzz = dir.path().join("crates").join("hylla-a").join("fuzz");
        std::fs::create_dir_all(&fuzz).unwrap();
        write_file(
            &fuzz.join("Cargo.toml"),
            "[dependencies]\nfoo = { path = \"..\", features = [\"test-doubles\"] }\n",
        );

        let violations = sweep(dir.path());
        assert_eq!(violations.len(), 1);
        assert_eq!(
            violations[0].file,
            PathBuf::from("crates/hylla-a/fuzz/Cargo.toml")
        );
    }

    /// Build output, vendored JS and git's object store carry manifests nobody
    /// here wrote, at any depth.
    #[test]
    fn skips_build_output_vendored_js_and_the_git_dir() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(dir.path(), "hylla-a", "[package]\n");
        for buried in ["target/debug", "app/node_modules/foo", ".git/modules/x"] {
            let d = dir.path().join(buried);
            std::fs::create_dir_all(&d).unwrap();
            write_file(
                &d.join("Cargo.toml"),
                "[dependencies]\nfoo = { path = \"..\", features = [\"test-doubles\"] }\n",
            );
        }

        assert_eq!(
            manifests(dir.path()).unwrap(),
            vec![dir.path().join("crates/hylla-a/Cargo.toml")]
        );
    }

    /// A symlinked directory is not descended: the walk tests the entry's OWN
    /// `file_type`, so a link cannot smuggle a tree in — nor loop the walk by
    /// pointing back up.
    #[cfg(unix)]
    #[test]
    fn does_not_descend_a_symlinked_directory() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        write_manifest(dir.path(), "hylla-a", "[package]\n");
        write_file(
            &outside.path().join("Cargo.toml"),
            "[dependencies]\nfoo = { path = \"..\", features = [\"test-doubles\"] }\n",
        );
        std::os::unix::fs::symlink(outside.path(), dir.path().join("linked")).unwrap();

        assert_eq!(
            manifests(dir.path()).unwrap(),
            vec![dir.path().join("crates/hylla-a/Cargo.toml")]
        );
    }

    /// A member declared OUTSIDE the root is not reached: the walk descends the
    /// tree, it does not resolve `members`. The violation such a member carries
    /// is therefore unreported — the bound, stated as a verdict.
    #[test]
    fn does_not_reach_an_out_of_tree_member() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("root");
        let shared = parent.path().join("shared");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&shared).unwrap();
        write_file(
            &root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"../shared\"]\n",
        );
        write_file(
            &shared.join("Cargo.toml"),
            "[dependencies]\nfoo = { path = \"..\", features = [\"test-doubles\"] }\n",
        );

        assert_eq!(manifests(&root).unwrap(), vec![root.join("Cargo.toml")]);
        assert_eq!(sweep(&root), vec![]);
    }

    /// The swept set is checked against git's index — an enumeration this file
    /// does not produce — so a new member or a nested manifest cannot go
    /// silently unswept, and no expected count is written down here. ONE-WAY on
    /// purpose: an UNTRACKED manifest in the working tree is swept, is nobody's
    /// defect, and is state this test does not own, so extras are PRINTED and
    /// never asserted. The tracked side is asserted NON-EMPTY first: a
    /// `git ls-files` returning nothing — a foreign or freshly `init`ed index —
    /// leaves the subset comparison true over nothing at all.
    #[test]
    fn every_tracked_manifest_is_swept() {
        let root = repo_root();
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["ls-files", "-z", "*Cargo.toml"])
            .output()
            .expect("git ls-files");
        assert!(out.status.success(), "git ls-files: {}", out.status);
        let mut tracked: Vec<PathBuf> = String::from_utf8(out.stdout)
            .unwrap()
            .split('\0')
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            // `git ls-files '*Cargo.toml'` suffix-matches the BASENAME too, so
            // the filter is what makes both sides one predicate.
            .filter(|p| is_manifest(p))
            .collect();
        tracked.sort();
        assert!(
            !tracked.is_empty(),
            "git ls-files matched no manifest — the oracle is vacuous"
        );

        let mut swept: Vec<PathBuf> = manifests(&root)
            .unwrap()
            .into_iter()
            .map(|p| p.strip_prefix(&root).unwrap().to_path_buf())
            .collect();
        swept.sort();

        let missed: Vec<&PathBuf> = tracked.iter().filter(|p| !swept.contains(p)).collect();
        assert!(
            missed.is_empty(),
            "tracked manifests the walk never returned: {missed:?} — either the walk has a hole, \
             or one of these is tracked yet absent from the working tree (deleted, not staged), \
             or one sits under a SKIPPED_DIRS subtree ({SKIPPED_DIRS:?}) and is force-tracked"
        );

        let extra: Vec<&PathBuf> = swept.iter().filter(|p| !tracked.contains(p)).collect();
        if !extra.is_empty() {
            println!("swept but not tracked (reported, not asserted): {extra:?}");
        }
    }

    /// Both sides take a file named exactly `Cargo.toml` because both call
    /// [`is_manifest`]; were the tracked side to take more, the two
    /// enumerations would disagree over a path git's `*Cargo.toml` glob accepts
    /// and [`manifests`] never returns.
    #[test]
    fn the_tracked_filter_takes_only_exact_basenames() {
        assert!(is_manifest(Path::new("crates/hylla-a/Cargo.toml")));
        assert!(!is_manifest(Path::new("docs/example-Cargo.toml")));
        assert!(!is_manifest(Path::new("Cargo.toml.bak")));
    }

    /// A sweep that read NOTHING is refused: a green line over zero manifests
    /// is indistinguishable from a green line over a clean tree.
    #[test]
    fn check_refuses_a_tree_with_nothing_to_scan() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(manifests(dir.path()).unwrap().len(), 0);
        assert!(check(dir.path()).is_err());
    }

    /// An unreadable tree is an error, never a shorter list.
    #[test]
    fn an_unreadable_tree_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let absent = dir.path().join("no-such-tree");

        assert!(manifests(&absent).is_err());
        assert!(check(&absent).is_err());
    }

    /// `xtask`'s own `CARGO_MANIFEST_DIR` is `<root>/xtask`.
    fn repo_root() -> PathBuf {
        Path::new(crate::test_package_dir())
            .parent()
            .expect("xtask/ has a parent workspace root")
            .to_path_buf()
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

    /// The refusal names every feature it guards, so a reader knows which
    /// one to move.
    #[test]
    fn the_refusal_names_every_guarded_feature() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "hylla-fake",
            "[features]\ndefault = [\"wdio\"]\nwdio = []\n",
        );

        let refused = check(dir.path()).expect_err("a default enabling wdio");
        assert_eq!(
            refused.to_string(),
            "`test-doubles` or `wdio` or `start-fault` is enabled outside [dev-dependencies]: move \
             the entry under [dev-dependencies], or drop the feature from it"
        );
    }

    /// `[package.metadata]` is Cargo's free-form scratch space: Cargo reads no
    /// dependency data from it, so a `features` key below it stands where a
    /// feature list never belongs and its SHAPE decides nothing. A scalar there
    /// is a manifest Cargo builds, and a gate reporting it red fails a clean
    /// tree.
    #[test]
    fn does_not_read_a_package_metadata_subtree_as_a_dependency_table() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "x",
            "[package]\nname = \"x\"\n\n[package.metadata.dependencies.x]\nfeatures = \"a\"\n",
        );

        assert!(sweep(dir.path()).is_empty());
    }

    /// The workspace mirror, and the harder half: the element NAMES the feature,
    /// so silence cannot come from the name failing to match. Nothing under
    /// `[workspace.metadata]` is an edge, whatever it spells.
    #[test]
    fn does_not_read_a_workspace_metadata_subtree_as_a_dependency_table() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            &dir.path().join("Cargo.toml"),
            "[workspace]\nmembers = []\n\n[workspace.metadata.dependencies.x]\nfeatures = [\"test-doubles\"]\n",
        );

        assert!(sweep(dir.path()).is_empty());
    }

    /// The exclusion is a SUBTREE, never the manifest: a real production edge in
    /// the same file still flags, at its own line and under its own label. Keyed
    /// on the `[dependencies]` label so the assertion states what the exclusion
    /// must not cost, independent of what the metadata subtree contributes.
    #[test]
    fn a_metadata_subtree_does_not_silence_the_real_dependency_table() {
        let dir = tempfile::tempdir().unwrap();
        write_manifest(
            dir.path(),
            "x",
            "[package]\nname = \"x\"\n\n[package.metadata.dependencies.x]\nfeatures = [\"test-doubles\"]\n\n[dependencies]\ny = { path = \"../y\", features = [\"test-doubles\"] }\n",
        );

        let real: Vec<Violation> = sweep(dir.path())
            .into_iter()
            .filter(|v| v.section == "[dependencies]")
            .collect();
        assert_eq!(real.len(), 1);
        assert_eq!(real[0].line, 8);
        assert_eq!(real[0].file, PathBuf::from("crates/x/Cargo.toml"));
    }

    /// The skip is ANCHORED at depth 2 under `package`/`workspace`, and a
    /// dependency may legitimately be NAMED `metadata`. The guard walks the
    /// manifest DOM, so all three kind positions report regardless of whether
    /// Cargo would accept the whole file — a virtual manifest carrying
    /// `[dependencies]` is a Cargo error, and `workspace.dependencies` is an
    /// enable only once a member writes `workspace = true` — and what the line
    /// vector locks is DEPTH discrimination, so a predicate matching `metadata`
    /// anywhere in the key path is a false NO over a real edge.
    #[test]
    fn flags_a_production_dependency_named_metadata_at_every_kind_position() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            &dir.path().join("Cargo.toml"),
            "[workspace]\nmembers = []\n\n[workspace.dependencies.metadata]\npath = \"crates/m\"\nfeatures = [\"test-doubles\"]\n\n[dependencies.metadata]\npath = \"crates/m\"\nfeatures = [\"test-doubles\"]\n\n[target.'cfg(unix)'.dependencies.metadata]\npath = \"crates/m\"\nfeatures = [\"test-doubles\"]\n",
        );

        let lines: Vec<usize> = sweep(dir.path()).into_iter().map(|v| v.line).collect();
        assert_eq!(lines, vec![6, 10, 14]);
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
