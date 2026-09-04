//! Gate: no dependency edge outside `[dev-dependencies]` may enable the
//! `test-doubles` feature, and no `[features]` key other than the feature
//! itself may enable it.
//!
//! Cargo features are public on stable, so a test double gated behind one
//! cannot be made unreachable by construction. What IS enforceable is the
//! declaration that no shipped edge turns it on — this fails loud the moment
//! an edit moves such an edge under a production table, or wires it into
//! another feature (`default = ["test-doubles"]` ships the double in every
//! build without touching a dependency table at all).
//!
//! Textual, like [`crate::env_guard`]: no toml parser dependency. It reads
//! quoted strings, table headers, dotted keys, and inline-table keys inside a
//! value — that fourth shape is what [`feature_values`]' brace stack walks, and
//! it is what names the table in `flags_a_nested_inline_dependencies_table`.
//! That stack CROSSES lines, because the keys naming the table and the array
//! they name it for need not share one —
//! `flags_a_nested_inline_dependencies_table_split_across_lines`. What Cargo
//! BUILDS is what this must read: executed `cargo metadata` on cargo 1.98
//! ACCEPTS an inline table split over lines, and accepts a triple-quoted string
//! spanning them inside one, where a TOML-1.0-strict reader would refuse the
//! split table — so a scan bounded by the stricter grammar leaves a buildable
//! edge silent, per
//! `flags_a_multi_line_basic_string_inside_an_inline_dependency_table`.
//!
//! Declared limits, each locked by a test naming it:
//!
//! - The OUTERMOST kind-named component decides — the header's kind where the
//!   header names one, else the first kind-named component of the value path.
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
//! - A violation is labelled by the component that DECIDED: the header's OWN
//!   spelling where the header's kind decided —
//!   `labels_a_target_header_violation_with_the_headers_own_spelling`,
//!   `flags_a_quoted_dependencies_header` — else the bare `[kind]`
//!   (`flags_a_nested_inline_dependencies_table`). The label names the deciding
//!   kind: `file:line` is what locates the violation.
//!
//! - At most ONE violation per LINE: the report quotes the line, so a second
//!   enabling array on it would only repeat the same text. A line enabling
//!   under `dependencies` AND `build-dependencies` reports one row, labelled by
//!   the first arm that decided —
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
fn manifests(workspace_root: &Path) -> Result<Vec<PathBuf>> {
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
    // Carried across lines so a multi-line array is still attributed to the
    // feature key that opened it. `None` = this line is outside `[features]`.
    let mut feature_key: Option<String> = None;
    // What the previous line left unterminated.
    let mut open_value = OpenValue::default();
    // The key PATH down to the array the previous line left open, so a
    // headerless `dependencies.foo = { features = [` still names its table on
    // the line that holds the element — see
    // `flags_a_headerless_dotted_dependency_across_a_multiline_array`.
    let mut open_key: Option<Vec<String>> = None;
    for (idx, raw) in content.lines().enumerate() {
        let line = strip_comment(raw);
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            header = parse_header(trimmed);
            feature_key = None;
            open_value = OpenValue::default();
            open_key = None;
            continue;
        }

        let line_key = dotted_key(line);
        if let Some(key) = &line_key {
            feature_key = features_key(header.as_ref(), key);
        }

        // Scanned on EVERY line, used on some: the carried state is only right
        // if every line advances it.
        let was_open = open_value.depth > 0;
        let was_nested = !open_value.braces.is_empty();
        let arrays = feature_values(line, &mut open_value);
        // A line inside an open array may still carry a key of its own —
        // closing the array and starting a further field puts a top-level `=`
        // on it, and `dotted_key` then reads the element plus the `]` as the
        // key — so the carried key must win, not merely fill in, per
        // `flags_a_headerless_dotted_dependency_closing_with_a_trailing_field`.
        // A line that closes one array and opens a SECOND keeps the first
        // opener's key, which sits under the same top-level table there, per
        // `flags_a_second_array_opened_on_the_line_that_closed_the_first`.
        // An inline table an earlier line left open carries the path down to a
        // NON-DOTTED continuation key, so the line's OWN key must not be
        // prepended to it: doing so would put a dependency NAMED for a kind
        // ahead of the table it actually sits under, and `kind_at` takes the
        // outermost — see
        // `does_not_flag_a_dependency_named_for_the_production_table_split_across_lines`.
        // Bounded there: a DOTTED continuation key (`dependencies.foo = {…}`)
        // names components the brace stack never saw, and dropping the line's
        // own key drops them with it.
        let base = if was_open {
            open_key.clone()
        } else if was_nested {
            None
        } else {
            line_key.clone()
        };
        // Per ARRAY, not per line: two `features` arrays on one line may sit
        // under different dependency kinds, and pooling them attributes both to
        // whichever the walk saw last — see
        // `flags_only_the_production_array_of_two_kinds_on_one_line`.
        let paths: Vec<Option<Vec<String>>> = arrays
            .iter()
            .map(|a| match &a.nested {
                None => open_key.clone(),
                Some(nested) => match &base {
                    Some(b) => Some(b.iter().chain(nested).cloned().collect()),
                    None if !nested.is_empty() => Some(nested.clone()),
                    None => None,
                },
            })
            .collect();
        if open_value.depth > 0 {
            open_key = paths.last().cloned().flatten();
        }

        let section = match feature_key.as_deref() {
            // The same-name passthrough IS the declaration of the feature;
            // only some OTHER key turning it on is an unwanted enable.
            Some(key) => (key != FEATURE
                && feature_key_values(line).into_iter().any(names_feature))
            .then(|| features_section(header.as_ref())),
            // At most one violation per LINE: the report quotes the line, so a
            // second enabling array on it would repeat the same text.
            None => arrays
                .iter()
                .zip(&paths)
                .filter(|(a, _)| a.values.iter().copied().any(names_feature))
                .find_map(|(_, path)| production_section(header.as_ref(), path.as_deref())),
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
/// classification. `key` is the path down to ONE `features` array — its own
/// dotted key plus the inline-table keys that array sits under — or, for an
/// array an earlier line left open, the path of the line that opened it.
///
/// The label names the component that DECIDED, so the section never contradicts
/// the verdict: `at < header_len` exactly where the header's own kind won, and
/// the bare kind is printed where a value path decided — the header spelling in
/// `labels_a_target_header_violation_with_the_headers_own_spelling`, whose header
/// raw and bare kind DIFFER so the two arms are distinguishable, the walked one
/// in `flags_a_nested_inline_dependencies_table`.
fn production_section(header: Option<&Header>, key: Option<&[String]>) -> Option<String> {
    let mut parts: Vec<String> = header.map(|h| h.parts.clone()).unwrap_or_default();
    let header_len = parts.len();
    if let Some(key) = key
        && (key.len() > 1 || header.is_none())
    {
        parts.extend(key.iter().cloned());
    }
    let (at, kind) = kind_at(&parts)?;
    if kind == ALLOWED_SECTION {
        return None;
    }
    Some(match header {
        Some(h) if at < header_len => h.raw.clone(),
        _ => format!("[{kind}]"),
    })
}

/// The `[features]` key a line declares, or `None` when the line's key belongs
/// to some other table. A DOTTED key carries its own table path, so
/// `features.default = […]` before any header names the table a `[features]`
/// header would; a bare key at file scope names no table at all.
fn features_key(header: Option<&Header>, key: &[String]) -> Option<String> {
    let (name, prefix) = key.split_last()?;
    let mut table: Vec<&str> = header
        .map(|h| h.parts.iter().map(String::as_str).collect())
        .unwrap_or_default();
    table.extend(prefix.iter().map(String::as_str));
    (table == ["features"]).then(|| name.clone())
}

/// How a `[features]` violation is reported: the header's own spelling where
/// one owns the line, else the table the dotted key named.
fn features_section(header: Option<&Header>) -> String {
    match header {
        Some(h) if h.is_features() => h.raw.clone(),
        _ => "[features]".to_string(),
    }
}

/// Which dependency table a dotted path names, and WHERE that component sits so
/// the caller can label the decision by its own source. `[patch.*]` and
/// `[replace]` are top-level only and are matched at the ROOT of the path, so a
/// dependency NAMED `patch` under the dev table does not read as one; otherwise
/// the OUTERMOST matching component decides, because everything below a kind
/// position is a dependency NAME. `target.'cfg(unix)'.dev-dependencies.foo`
/// reads as dev, and so does `…dev-dependencies.dependencies`, a dev edge on a
/// crate that renamed itself with `package`.
fn kind_at(parts: &[String]) -> Option<(usize, &str)> {
    if let Some(root @ ("patch" | "replace")) = parts.first().map(String::as_str) {
        return Some((0, root));
    }
    parts
        .iter()
        .enumerate()
        .find_map(|(i, p)| match p.as_str() {
            kind @ ("dependencies" | "dev-dependencies" | "build-dependencies") => Some((i, kind)),
            _ => None,
        })
}

/// The dotted key path left of a line's first top-level `=`, unquoted, or
/// `None` where the line holds no such `=`. It is only a KEY where the line
/// starts one: inside an array a closing `]` drives [`top_level_eq`]'s depth
/// negative, so a further field after it yields the element and the bracket —
/// which is why the caller prefers the carried key while an array is open.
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

/// Is this feature-list ELEMENT [`FEATURE`]? The bare name, or a
/// `<dep>/test-doubles` forwarding form including the weak `<dep>?/` and
/// explicit `dep:<dep>/` spellings. Compared whole, never as a substring, so
/// `test-doubles-extra` is a different feature.
fn names_feature(s: &str) -> bool {
    s == FEATURE
        || s.strip_suffix(FEATURE)
            .is_some_and(|prefix| prefix.ends_with('/'))
}

/// The elements a `[features]` key declares: every quoted string RIGHT of the
/// key, so a key spelling the feature is not read as its own enable. A line
/// holding no top-level `=` is all value.
fn feature_key_values(line: &str) -> Vec<&str> {
    match top_level_eq(line) {
        Some(eq) => quoted_strings(&line[eq + 1..]),
        None => quoted_strings(line),
    }
}

/// One `features = [...]` value found on a line, kept apart from its siblings
/// so each resolves against the table IT sits under.
struct FeatureArray<'a> {
    /// The inline-table keys the array sits under, outermost first, or `None`
    /// for an array a PREVIOUS line opened — the caller's carried key names
    /// that one. Where such a line closes the array and starts a FURTHER field,
    /// its own key reads the element plus the `]`, per
    /// `flags_a_headerless_dotted_dependency_closing_with_a_trailing_field`.
    nested: Option<Vec<String>>,
    /// The quoted elements of THIS array.
    values: Vec<&'a str>,
}

/// What a line leaves unterminated for the next one. ALL THREE halves must
/// cross the break: an inline dependency TABLE may be opened on one line and
/// its `features` array written on the next, and a continuation line rebuilt
/// from its own text alone names no table at all — see
/// `flags_a_nested_inline_dependencies_table_split_across_lines`. A
/// triple-quoted string crosses it too: executed `cargo metadata` on cargo 1.98
/// ACCEPTS `path = """` closed on the next line inside such a table, so a scan
/// that ends the string at the line end reads the `features` array after the
/// closer as string content and the edge goes silent —
/// `flags_a_multi_line_basic_string_inside_an_inline_dependency_table`.
#[derive(Default)]
struct OpenValue {
    /// Bracket depth of a `features = [` value left open.
    depth: i32,
    /// One entry per inline table still open, outermost first, holding the key
    /// it was assigned to — `None` where it opened under no key. Pushed at
    /// `= {`; popped by any `}` seen at depth 0, so a `{` that opened inside a
    /// non-`features` ARRAY (never pushed, since the scan is inside that
    /// array's depth) can pop an ancestor it never matched. That underflow
    /// drops real ancestors and is DECLARED, not resolved: it needs the brace
    /// stack to distinguish array-borne braces from table-borne ones.
    braces: Vec<Option<String>>,
    /// The delimiter of a triple-quoted string left open, `"` or `'`. Such a
    /// string is ONE token that may span lines, so everything up to the
    /// matching closer is content — not a key, not a fresh opener.
    multiline: Option<char>,
}

/// The feature names a DEPENDENCY line enables: the elements of every
/// `features = [...]` value on it and nothing else. Only that list can turn a
/// feature on, while a `path`, `git`, `package` or `registry` value may spell
/// one and enable nothing (`path = "../test-doubles"`). `open` is read as the
/// state this line INHERITS and left holding the state it passes on.
///
/// Each array carries the INLINE-TABLE keys it sits under: a dependency table
/// spelled inside the VALUE (`x = { dependencies = { b = { features = [`) is
/// named by nothing left of the first `=`, so without them that shape
/// classifies as no table at all — see `flags_a_nested_inline_dependencies_table`.
fn feature_values<'a>(line: &'a str, open: &mut OpenValue) -> Vec<FeatureArray<'a>> {
    let cs: Vec<(usize, char)> = line.char_indices().collect();
    let mut out: Vec<FeatureArray<'a>> = Vec::new();
    let mut depth = open.depth;
    // The array elements land in: `Some` exactly while `depth > 0`.
    let mut current: Option<FeatureArray<'a>> = (depth > 0).then(|| FeatureArray {
        nested: None,
        values: Vec::new(),
    });
    // What an `=` would assign to; only `features` opens a value list.
    let mut key: Option<&str> = None;
    let mut braces: Vec<Option<String>> = std::mem::take(&mut open.braces);
    let mut multiline = open.multiline.take();
    // Where the open multi-line string's content starts on THIS line: a string
    // an earlier line opened runs from the line's first byte.
    let mut ml_start = 0;
    let mut i = 0;
    while i < cs.len() {
        let (at, c) = cs[i];
        if let Some(q) = multiline {
            // A basic string takes escapes, so `\"` inside one is content and
            // cannot start the closer; a literal string takes none.
            if q == '"' && c == '\\' {
                i += 2;
                continue;
            }
            if triple_at(&cs, i, q) {
                let s = &line[ml_start..at];
                if let Some(array) = current.as_mut() {
                    array.values.push(s);
                }
                key = Some(s);
                multiline = None;
                i += 3;
                continue;
            }
            i += 1;
            continue;
        }
        if c == '"' || c == '\'' {
            if triple_at(&cs, i, c) {
                multiline = Some(c);
                ml_start = cs.get(i + 3).map_or(line.len(), |&(b, _)| b);
                i += 3;
                continue;
            }
            let start = at + c.len_utf8();
            let mut j = i + 1;
            while j < cs.len() && cs[j].1 != c {
                j += 1;
            }
            let s = &line[start..cs.get(j).map_or(line.len(), |&(b, _)| b)];
            if let Some(array) = current.as_mut() {
                array.values.push(s);
            }
            key = Some(s);
            i = j + 1;
            continue;
        }
        if depth > 0 {
            match c {
                '[' | '{' => depth += 1,
                ']' | '}' => depth -= 1,
                _ => {}
            }
            if depth == 0
                && let Some(array) = current.take()
            {
                out.push(array);
            }
            i += 1;
            continue;
        }
        if c == '=' {
            let value_at = cs[i + 1..]
                .iter()
                .position(|&(_, ch)| !ch.is_whitespace())
                .map(|p| i + 1 + p);
            if key == Some("features")
                && let Some(v) = value_at
                && cs[v].1 == '['
            {
                depth = 1;
                current = Some(FeatureArray {
                    nested: Some(braces.iter().flatten().cloned().collect()),
                    values: Vec::new(),
                });
                key = None;
                i = v + 1;
                continue;
            }
            if let Some(v) = value_at
                && cs[v].1 == '{'
            {
                braces.push(key.map(str::to_string));
                key = None;
                i = v + 1;
                continue;
            }
            key = None;
            i += 1;
            continue;
        }
        if is_key_char(c) {
            let mut j = i;
            while j < cs.len() && is_key_char(cs[j].1) {
                j += 1;
            }
            key = Some(&line[at..cs.get(j).map_or(line.len(), |&(b, _)| b)]);
            i = j;
            continue;
        }
        if c == '}' {
            braces.pop();
        }
        // A dot joins a dotted key (`dependencies.foo.features`); whitespace
        // separates a key from its `=`. Anything else ends the key, so
        // `default-features` and a `,`-separated neighbour cannot be mistaken
        // for one.
        if !c.is_whitespace() && c != '.' {
            key = None;
        }
        i += 1;
    }
    open.depth = depth;
    open.braces = braces;
    open.multiline = multiline;
    // An array left open runs on to the next line; its elements from THIS line
    // are still elements of it.
    out.extend(current);
    out
}

/// Do three copies of `q` start at `i`? The delimiter of a multi-line string,
/// which opens and closes on the same shape.
fn triple_at(cs: &[(usize, char)], i: usize, q: char) -> bool {
    cs.len() >= i + 3 && cs[i..i + 3].iter().all(|&(_, c)| c == q)
}

/// Bare-key characters, so `default-features` reads as one token rather than
/// ending in a `features` key.
fn is_key_char(c: char) -> bool {
    c.is_alphanumeric() || c == '-' || c == '_'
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

    /// A dependency ENTRY may open its array and end the line, so the flag
    /// rests on the depth `feature_values` carries out through `open_features`:
    /// zero that carry and the element line reads as depth 0, collecting
    /// nothing.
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
    /// continuation line whose `dotted_key` is `None` — so the section can only
    /// come from the key carried across the open array.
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

    /// …and the carried key classifies as precisely as an inline one, so the
    /// carry is no blanket flag: the dev spelling of that shape stays exempt.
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

    /// The element and the CLOSING bracket may share a line with a further
    /// field, and then the continuation line does carry a `top_level_eq`: the
    /// `]` drives [`top_level_eq`]'s depth negative, so `package =` reads as a
    /// top-level separator and [`dotted_key`] returns the element plus the
    /// bracket as a key. That garbage must lose to the key carried across the
    /// open array, or a headerless entry names no table and stays silent.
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

    /// The same shape with the array split over lines: the walked path must be
    /// what the opener CARRIES, or the element line falls back to a key naming
    /// no table.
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

    /// The nested TABLE itself split over lines, not just its array: the keys
    /// naming `dependencies` are all on the opening line, so a walk that
    /// rebuilds them per line sees only `b` and names no table. Asserted under a
    /// header and at file scope, because the header supplies a path prefix and
    /// could hide a value path that resolves to nothing.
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

    /// A triple-quoted string is ONE token that may span lines: `cargo 1.98`
    /// accepts a `path` written that way inside an inline dependency table, so
    /// the `features` array after its closer is a live production edge. Pairing
    /// the opening `"""` as an empty string plus a fresh opener swallows that
    /// array and the edge goes silent. Both spellings, because a literal `'''`
    /// takes no escapes and a basic `"""` does.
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

    /// A continuation line may close one entry's array and open a sibling's on
    /// the same line: the carried key still names `a` while the element belongs
    /// to `b`, and both sit under the one top-level table the section reports.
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

    /// `features` must be the WHOLE key: `-` is a bare-key character in
    /// [`is_key_char`], so `x-features` is ONE token and opens no list. Drop the
    /// `-` there and this line flags.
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
        Path::new(env!("CARGO_MANIFEST_DIR"))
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
