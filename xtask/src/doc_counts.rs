//! Gate: the constitution's §10 crate table, held in [`TABLE_DOC`], must match
//! the real workspace.
//!
//! WHY: hand-written counts decay silently while the table still reads as
//! authoritative. Both the declared `N` and the row keys are checked against
//! the filesystem, and no crate name or count is hardcoded here — a new crate
//! turns the gate red until §10 records it.
//!
//! Fail-loud: an unfindable/unparseable table is an ERROR, never a skip. A
//! check that passes when it cannot see its target is worse than no check.

use std::path::Path;

use anyhow::{Context, Result, bail};

/// The §10 detail file: HYLLA.md §10 points here instead of carrying the table.
const TABLE_DOC: &str = "docs/constitution/crates.md";

/// §10's toon header, split around the declared row count: the full line is
/// `crates[N]{crate,role,invariants}:`. Matching both ends anchors the parse to
/// the real table instead of any prose mentioning "crates", and a changed
/// column list fails loud rather than being parsed under the wrong schema.
const HEADER_PREFIX: &str = "crates[";
const HEADER_SUFFIX: &str = "]{crate,role,invariants}:";

/// Non-`crates/` members §10 must also carry: `xtask` (workspace member) and
/// the fork `app/` (workspace-EXCLUDED, keyed with its slash in the table).
const EXTRA_KEYS: [&str; 2] = ["xtask", "app/"];

/// `cargo xtask doc-counts`: assert the §10 table's declared `N`, its row count,
/// and its row-key set all agree with `crates/` + [`EXTRA_KEYS`]. Reports EVERY
/// mismatch, not just the first.
pub fn check(workspace_root: &Path) -> Result<()> {
    let path = workspace_root.join(TABLE_DOC);
    let doc = std::fs::read_to_string(&path)
        .with_context(|| format!("read {} (the §10 crate table lives here)", path.display()))?;
    let (declared, mut rows) = parse_table(&doc)?;
    let mut expected = expected_keys(workspace_root)?;
    rows.sort();
    expected.sort();

    let problems = problems(declared, &rows, &expected);
    if problems.is_empty() {
        println!("doc-counts: {TABLE_DOC} crates[{declared}] matches the workspace");
        return Ok(());
    }
    eprintln!(
        "\x1b[31mdoc-counts: {TABLE_DOC} crate table has drifted ({} problem(s)):\x1b[0m",
        problems.len()
    );
    for p in &problems {
        eprintln!("  {p}");
    }
    bail!("{TABLE_DOC}'s crate table disagrees with the real workspace — edit it to match")
}

/// Compare declared count, row count, and the two key sets. Inputs MUST be
/// sorted so the reported diff is deterministic.
fn problems(declared: usize, rows: &[String], expected: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    if declared != rows.len() {
        out.push(format!(
            "header says crates[{declared}] but the table has {} rows — fix the `crates[N]` header",
            rows.len()
        ));
    }
    if declared != expected.len() {
        out.push(format!(
            "header says crates[{declared}] but the workspace has {} entries (crates/* + {})",
            expected.len(),
            EXTRA_KEYS.join(" + ")
        ));
    }
    for e in expected {
        if !rows.contains(e) {
            out.push(format!("missing from the table: {e}"));
        }
    }
    for r in rows {
        if !expected.contains(r) {
            out.push(format!("in the table but no such crate: {r}"));
        }
    }
    out
}

/// Extract the declared `N` and every row key from §10's fenced toon block.
/// Every deviation (no header, unparseable `N`, unclosed fence, a line that is
/// not a `  key,"…"` row) is an error — a silently skipped row would defeat the
/// count assertion.
fn parse_table(doc: &str) -> Result<(usize, Vec<String>)> {
    let mut lines = doc.lines().enumerate();
    let (idx, header) = lines
        .find(|(_, l)| l.starts_with(HEADER_PREFIX) && l.ends_with(HEADER_SUFFIX))
        .with_context(|| {
            format!("no `crates[N]{{crate,role,invariants}}:` header found in {TABLE_DOC}")
        })?;
    let n = &header[HEADER_PREFIX.len()..header.len() - HEADER_SUFFIX.len()];
    let declared: usize = n
        .parse()
        .with_context(|| format!("{TABLE_DOC}:{}: `crates[{n}]` is not a count", idx + 1))?;

    let mut keys = Vec::new();
    for (n, line) in lines {
        if line.trim_end() == "```" {
            return Ok((declared, keys));
        }
        if line.trim().is_empty() {
            continue;
        }
        keys.push(row_key(line).with_context(|| {
            format!(
                "{TABLE_DOC}:{}: not a `  <key>,\"…\"` §10 row: {line}",
                n + 1
            )
        })?);
    }
    bail!(
        "{TABLE_DOC}:{}: §10's toon block is never closed by ```",
        idx + 1
    )
}

/// A row is exactly `  <key>,"…`: two spaces, a whitespace/quote-free key, a
/// comma, then the quoted role cell. Strict so a wrapped or malformed line
/// errors instead of being counted as a crate.
fn row_key(line: &str) -> Option<String> {
    let rest = line.strip_prefix("  ")?;
    let (key, tail) = rest.split_once(',')?;
    if key.is_empty() || key.contains([' ', '\t', '"']) || !tail.starts_with('"') {
        return None;
    }
    Some(key.to_string())
}

/// The expected key set, derived from the filesystem: every DIRECTORY under
/// `crates/` (files like `.DS_Store` are skipped) plus [`EXTRA_KEYS`].
fn expected_keys(workspace_root: &Path) -> Result<Vec<String>> {
    let dir = workspace_root.join("crates");
    let mut keys: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(&dir).with_context(|| format!("read_dir {}", dir.display()))? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let name = entry
            .file_name()
            .into_string()
            .map_err(|raw| anyhow::anyhow!("non-UTF-8 crate directory name: {raw:?}"))?;
        keys.push(name);
    }
    keys.extend(EXTRA_KEYS.iter().map(|k| (*k).to_string()));
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: &str = "prose\n```toon\ncrates[3]{crate,role,invariants}:\n  \
                         hylla-model,\"role\",\"rule\"\n  xtask,\"role\",\"rule\"\n  \
                         app/,\"role\",\"rule\"\n```\nmore prose\n";

    fn workspace_root() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask sits one level below the workspace root")
            .to_path_buf()
    }

    fn owned(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    /// Parser extracts the declared N and every row key, stopping at the fence.
    #[test]
    fn parses_declared_count_and_row_keys() {
        let (declared, keys) = parse_table(BLOCK).expect("parses");
        assert_eq!(declared, 3);
        assert_eq!(keys, owned(&["hylla-model", "xtask", "app/"]));
    }

    /// Declared N ≠ row count is reported.
    #[test]
    fn count_mismatch_is_reported() {
        let rows = owned(&["a", "b"]);
        let out = problems(3, &rows, &rows);
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(out[0].contains("2 rows"), "{out:?}");
        assert!(out[1].contains("2 entries"), "{out:?}");
    }

    /// Set mismatch names BOTH directions.
    #[test]
    fn set_mismatch_reports_both_directions() {
        let rows = owned(&["ghost", "keep"]);
        let expected = owned(&["keep", "new-crate"]);
        let out = problems(2, &rows, &expected);
        assert_eq!(
            out,
            owned(&[
                "missing from the table: new-crate",
                "in the table but no such crate: ghost",
            ])
        );
    }

    /// An exactly-matching table yields zero problems.
    #[test]
    fn matching_table_has_no_problems() {
        let rows = owned(&["app/", "hylla-model", "xtask"]);
        assert!(problems(3, &rows, &rows).is_empty());
    }

    /// Absent header ERRORS — never a silent pass.
    #[test]
    fn absent_header_errors() {
        let err = parse_table("no table here\n").expect_err("must error");
        assert!(err.to_string().contains("no `crates[N]"), "{err}");
    }

    /// A header whose column list differs from the one §10 uses is not the table:
    /// matching it would let a renamed schema pass unread.
    #[test]
    fn mismatched_header_columns_error() {
        let doc = "crates[1]{crate,role,invariants_gotchas}:\n  a,\"b\"\n```\n";
        let err = parse_table(doc).expect_err("must error");
        assert!(err.to_string().contains("no `crates[N]"), "{err}");
    }

    /// The real §10 detail file carries the header this parser anchors on.
    #[test]
    fn real_table_doc_header_parses() {
        let doc =
            std::fs::read_to_string(workspace_root().join(TABLE_DOC)).expect("read TABLE_DOC");
        parse_table(&doc).expect("§10 table header parses");
    }

    /// HYLLA.md §10 points at the table's file, so the table cannot move again
    /// without the pointer going stale in a way this test names.
    #[test]
    fn hylla_md_points_at_the_table_doc() {
        let hylla =
            std::fs::read_to_string(workspace_root().join("HYLLA.md")).expect("read HYLLA.md");
        assert!(
            hylla.contains(TABLE_DOC),
            "HYLLA.md §10 must name {TABLE_DOC}"
        );
    }

    /// The real §10 table matches the real workspace.
    #[test]
    fn real_table_matches_workspace() {
        check(&workspace_root()).expect("§10 table matches the workspace");
    }

    /// Non-numeric N ERRORS.
    #[test]
    fn malformed_count_errors() {
        let doc = "crates[many]{crate,role,invariants}:\n```\n";
        let err = parse_table(doc).expect_err("must error");
        assert!(err.to_string().contains("not a count"), "{err}");
    }

    /// A line inside the block that is not a row ERRORS rather than being skipped.
    #[test]
    fn non_row_line_inside_block_errors() {
        let doc = "crates[1]{crate,role,invariants}:\n  wrapped continuation text\n```\n";
        let err = parse_table(doc).expect_err("must error");
        assert!(err.to_string().contains("not a `  <key>"), "{err}");
    }

    /// Unclosed fence ERRORS.
    #[test]
    fn unclosed_block_errors() {
        let doc = "crates[1]{crate,role,invariants}:\n  a,\"b\"\n";
        let err = parse_table(doc).expect_err("must error");
        assert!(err.to_string().contains("never closed"), "{err}");
    }
}
