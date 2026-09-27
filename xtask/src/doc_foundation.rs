//! Gate: the normative docs (HYLLA.md and its §10 detail file, SPEC, plan)
//! state the founding ingest model as DL-348 rules it,
//! credit where it comes from, and carry none of the wording it superseded.
//!
//! WHY: HYLLA.md summarizes rulings, and a summary loses clauses silently while
//! every other gate stays green. Each clause below is pinned to the record that
//! owns it, so a rewrite that drops one, or restores a superseded one, fails
//! here by name.
//!
//! Matching runs on whitespace-collapsed text: a re-wrap of a paragraph must
//! not read as a deleted clause, and a clause split across lines must match.
//!
//! Fail-loud: an unreadable doc is an ERROR, never a skip.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};

const HYLLA: &str = "HYLLA.md";
const SPEC: &str = "SPEC.md";
const PLAN: &str = "docs/MVP_EXECUTION_PLAN.md";
const LOG: &str = "docs/MVP_DECISIONS_LOG.md";
/// HYLLA.md §10's crate table, moved to the constitution's detail tier.
const CRATES: &str = "docs/constitution/crates.md";

/// Every file a clause may name; a clause naming another file is a gate defect
/// caught by `every_clause_names_a_loaded_file`.
const FILES: [&str; 5] = [HYLLA, SPEC, PLAN, LOG, CRATES];

/// One pinned sentence fragment: `text` must (or must not) occur in `file`,
/// and `record` names the ruling that decides it.
struct Clause {
    file: &'static str,
    record: &'static str,
    text: &'static str,
}

const fn c(file: &'static str, record: &'static str, text: &'static str) -> Clause {
    Clause { file, record, text }
}

const REQUIRED: &[Clause] = &[
    // The record itself, so the docs cannot be checked against an absent ruling.
    c(LOG, "DL-348", "## DL-348 · THE FOUNDING INGEST MODEL"),
    c(
        LOG,
        "DL-348 credit",
        "Code-Craft / HCGS (Sounthiraraj et al., Cisco, arXiv:2504.08975)",
    ),
    // HYLLA §1 foundation bullet.
    c(
        HYLLA,
        "DL-348 items 1-10",
        "(DL-345, DL-346, DL-348 items 1-10). THESE ARE THE FOUNDATION",
    ),
    c(
        HYLLA,
        "DL-348 credit",
        "the developer's own 2023 fenec/python_parser work",
    ),
    c(
        HYLLA,
        "DL-348 credit",
        "Code-Craft / HCGS (Sounthiraraj et al., Cisco, arXiv:2504.08975)",
    ),
    c(
        HYLLA,
        "DL-348 item 1",
        "A code language whose server is not on the system is NOT ingested",
    ),
    c(
        HYLLA,
        "DL-348 item 1",
        "static resolution is NEVER a fallback",
    ),
    c(
        HYLLA,
        "DL-348 item 2",
        "LEVEL MEANS DEPENDENCY LEVEL, never nesting",
    ),
    c(
        HYLLA,
        "DL-348 item 2",
        "level n is ALWAYS the artifact itself",
    ),
    c(
        HYLLA,
        "DL-348 item 2",
        "Code nodes are language units, never file nodes",
    ),
    c(
        HYLLA,
        "DL-348 item 3",
        "A change re-summarises everything above it",
    ),
    c(
        HYLLA,
        "DL-348 item 4",
        "Path ids are relative to the ARTIFACT root",
    ),
    c(
        HYLLA,
        "DL-348 item 5",
        "Ingest reads ONE DECLARED branch, default `main`",
    ),
    c(
        HYLLA,
        "DL-348 item 6",
        "EMBEDDING UNITS ARE PER-LANGUAGE DECLARED RULES",
    ),
    c(HYLLA, "DL-348 item 7", "CONTENT IS STORED ONCE"),
    c(HYLLA, "DL-348 item 8", "Vector search is EXACT by default"),
    c(
        HYLLA,
        "DL-348 item 9",
        "including a graphify head-to-head (DL-348 item 9)",
    ),
    c(
        HYLLA,
        "DL-348 item 10",
        "no one may mark them done or skip them (DL-348 item 10)",
    ),
    c(
        HYLLA,
        "DL-348 item 11",
        "Only the developer defers or drops a ruled requirement, project-wide (DL-348 item 11)",
    ),
    // HYLLA §1 GDD merge, EMBEDDINGS and persistence bullets.
    c(
        HYLLA,
        "DL-348 item 3",
        "a dependant of a changed node re-summarises (DL-348 item 3)",
    ),
    c(
        HYLLA,
        "DL-348 item 6",
        "a FUNCTION-LEVEL unit embeds its CONTENT",
    ),
    c(
        HYLLA,
        "DL-348 item 6",
        "a CONTAINER (module, crate, package and above) embeds ONLY its summary",
    ),
    c(
        HYLLA,
        "DL-348 item 6",
        "declared mode and the language's declared unit rule (DL-328, DL-348 item 6)",
    ),
    c(
        HYLLA,
        "DL-348 item 18",
        "Persistence split — FOUR databases",
    ),
    c(HYLLA, "DL-348 item 18", "`work.db` (the WORK graph"),
    // HYLLA §4.
    c(
        HYLLA,
        "DL-348 item 11",
        "A fork touching the SCOPE of a ruled requirement is NEVER the orchestrator's to rule",
    ),
    // §10's crate table, which HYLLA.md §10 points at.
    c(
        CRATES,
        "DL-348 item 2",
        "`level` IS DEPENDENCY LEVEL, NEVER NESTING (DL-348 item 2)",
    ),
    c(
        CRATES,
        "DL-348 item 3",
        "A CHANGE RE-SUMMARISES EVERY DEPENDANT UP TO THE ARTIFACT",
    ),
    c(CRATES, "DL-348 item 18", "hylla-work,\"work.db store"),
    // SPEC.
    c(
        SPEC,
        "DL-348 credit",
        "the developer's own 2023 fenec/python_parser work",
    ),
    c(
        SPEC,
        "DL-348 credit",
        "Code-Craft / HCGS (Sounthiraraj et al., Cisco, arXiv:2504.08975)",
    ),
    c(
        SPEC,
        "DL-348 item 1",
        "INV-063 — Edge sources: tree-sitter within a unit, the LANGUAGE SERVER across files",
    ),
    c(
        SPEC,
        "DL-348 item 1",
        "static cross-file resolution is NEVER a fallback for a code language",
    ),
    c(
        SPEC,
        "DL-348 item 1",
        "INV-183 — A missing language server REFUSES that code language's ingest, loudly (DL-348 item 1)",
    ),
    c(
        SPEC,
        "DL-348 item 2",
        "A block's LEVEL is its DEPENDENCY level, never its nesting depth (DL-348 item 2)",
    ),
    c(
        SPEC,
        "DL-348 item 2",
        "the highest level is ALWAYS the artifact itself",
    ),
    c(
        SPEC,
        "DL-348 item 3",
        "INV-094 — A change re-summarises every dependant, all the way up (DL-348 item 3)",
    ),
    c(SPEC, "DL-348 item 4", "**relative to the ARTIFACT root**"),
    c(
        SPEC,
        "DL-348 item 6",
        "a function-level code unit embeds its CONTENT",
    ),
    c(
        SPEC,
        "DL-348 item 6",
        "a container (module, crate, package and above) embeds ONLY its summary, never raw content",
    ),
    c(SPEC, "DL-348 item 7", "content is stored ONCE"),
    c(
        SPEC,
        "DL-348 item 18",
        "work (`work.db`, DL-348 item 18) databases",
    ),
    // MVP_EXECUTION_PLAN.
    c(
        PLAN,
        "DL-348 items 1-10",
        "### Track F — the founding ingest model (DL-345, DL-346, DL-348 items 1-10)",
    ),
    c(
        PLAN,
        "DL-348 credit",
        "the developer's own 2023 fenec/python_parser work",
    ),
    c(
        PLAN,
        "DL-348 credit",
        "Code-Craft / HCGS (Sounthiraraj et al., Cisco, arXiv:2504.08975)",
    ),
    c(
        PLAN,
        "DL-348 item 1",
        "static resolution NEVER a fallback (DL-348 item 1)",
    ),
    c(
        PLAN,
        "DL-348 item 6",
        "code embeds by the language's declared unit rule (DL-348 item 6)",
    ),
];

/// Wording DL-348 superseded. Its return is a regression, whatever surrounds it.
const FORBIDDEN: &[Clause] = &[
    c(
        HYLLA,
        "DL-348 item 6 supersedes DL-328 for functions",
        "In FULL mode CODE embeds its SUMMARY, never its raw content",
    ),
    c(
        HYLLA,
        "DL-348 item 3",
        "carrying over unchanged nodes' summaries by path id + content hash;",
    ),
    c(
        HYLLA,
        "DL-348 item 2",
        "`level` MUST remain agent-facing presentation",
    ),
    c(
        HYLLA,
        "DL-348 items 1-3",
        "The dependency set is {containment, imports}",
    ),
    c(
        HYLLA,
        "DL-348 item 4",
        "Path ids are relative to the project root",
    ),
    c(
        HYLLA,
        "DL-348 item 18",
        "(third db, distinct from corpus + settings)",
    ),
    // The §10 table's superseded wording, wherever the table lives.
    c(
        CRATES,
        "DL-348 item 2",
        "`level` MUST remain agent-facing presentation",
    ),
    c(
        CRATES,
        "DL-348 items 1-3",
        "The dependency set is {containment, imports}",
    ),
    c(
        CRATES,
        "DL-348 item 18",
        "(third db, distinct from corpus + settings)",
    ),
    c(
        SPEC,
        "DL-348 item 1",
        "A missing language server degrades EDGES, never NODES",
    ),
    c(
        SPEC,
        "DL-348 item 1",
        "tree-sitter static cross-file → `Extracted` when provably unique",
    ),
    c(
        SPEC,
        "DL-348 item 3",
        "Merge cascade touches ancestors only",
    ),
    c(SPEC, "DL-348 item 3", "bounded by O(depth)"),
    c(
        SPEC,
        "DL-348 item 6",
        "In full mode code raw content is NEVER embedded and code embeds its SUMMARY",
    ),
    c(
        PLAN,
        "DL-348 item 1",
        "LSP > tree-sitter-heuristic > LLM-last-resort",
    ),
    c(
        PLAN,
        "DL-348 item 6",
        "code embeds by declared mode (DL-328): summary in full mode",
    ),
];

/// `cargo xtask doc-foundation`: every REQUIRED clause present, every
/// FORBIDDEN clause absent. Reports EVERY problem, not just the first.
pub fn check(workspace_root: &Path) -> Result<()> {
    let docs = load(workspace_root)?;
    let problems = problems(&docs);
    if problems.is_empty() {
        println!(
            "doc-foundation: {} required clause(s) present, {} superseded clause(s) absent",
            REQUIRED.len(),
            FORBIDDEN.len()
        );
        return Ok(());
    }
    eprintln!(
        "\x1b[31mdoc-foundation: the docs have drifted from DL-348 ({} problem(s)):\x1b[0m",
        problems.len()
    );
    for p in &problems {
        eprintln!("  {p}");
    }
    bail!(
        "normative docs disagree with DL-348 — correct the doc, never the clause list, unless a newer DL supersedes it"
    )
}

/// Reads and normalizes every file in [`FILES`].
fn load(workspace_root: &Path) -> Result<BTreeMap<&'static str, String>> {
    FILES
        .iter()
        .map(|&rel| {
            let path = workspace_root.join(rel);
            let raw = std::fs::read_to_string(&path)
                .with_context(|| format!("read {}", path.display()))?;
            Ok((rel, normalize(&raw)))
        })
        .collect()
}

/// Collapses every whitespace run to one space so wrapping cannot hide or fake a clause.
fn normalize(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A file absent from `docs` is a problem for every clause naming it, so a
/// dropped file can never read as "nothing forbidden found".
fn problems(docs: &BTreeMap<&'static str, String>) -> Vec<String> {
    let mut out = Vec::new();
    for cl in REQUIRED {
        match docs.get(cl.file) {
            None => out.push(format!(
                "{}: not loaded, cannot check [{}]",
                cl.file, cl.record
            )),
            Some(doc) if !doc.contains(cl.text) => out.push(format!(
                "{}: missing required clause [{}]: {:?}",
                cl.file, cl.record, cl.text
            )),
            Some(_) => {}
        }
    }
    for cl in FORBIDDEN {
        match docs.get(cl.file) {
            None => out.push(format!(
                "{}: not loaded, cannot check [{}]",
                cl.file, cl.record
            )),
            Some(doc) if doc.contains(cl.text) => out.push(format!(
                "{}: carries superseded clause [{}]: {:?}",
                cl.file, cl.record, cl.text
            )),
            Some(_) => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask/ has a parent workspace root")
            .to_path_buf()
    }

    fn real_docs() -> BTreeMap<&'static str, String> {
        load(&root()).expect("the normative docs load")
    }

    /// The live docs satisfy the gate, so drift turns the ordinary test run red.
    #[test]
    fn repo_docs_satisfy_every_clause() {
        let out = problems(&real_docs());
        assert!(out.is_empty(), "{out:#?}");
    }

    /// Positive control per REQUIRED clause: deleting it from the real doc fires
    /// exactly that clause, so no entry is a clause the gate cannot see.
    #[test]
    fn deleting_any_required_clause_fails_naming_it() {
        let base = real_docs();
        for cl in REQUIRED {
            let mut docs = base.clone();
            let doc = docs.get_mut(cl.file).expect("clause file loaded");
            *doc = doc.replace(cl.text, "");
            let out = problems(&docs);
            assert!(
                out.iter().any(|p| p.contains("missing required clause")
                    && p.contains(&format!("{:?}", cl.text))),
                "deleting {:?} from {} went unnoticed: {out:#?}",
                cl.text,
                cl.file
            );
        }
    }

    /// Positive control per FORBIDDEN clause: restoring superseded wording fires.
    #[test]
    fn restoring_any_superseded_clause_fails_naming_it() {
        let base = real_docs();
        for cl in FORBIDDEN {
            let mut docs = base.clone();
            docs.get_mut(cl.file)
                .expect("clause file loaded")
                .push_str(&format!(" {}", cl.text));
            let out = problems(&docs);
            assert!(
                out.iter().any(|p| p.contains("carries superseded clause")
                    && p.contains(&format!("{:?}", cl.text))),
                "restoring {:?} into {} went unnoticed: {out:#?}",
                cl.text,
                cl.file
            );
        }
    }

    /// A clause re-wrapped across lines still matches; a clause text holding a
    /// newline or double space could never match and is a gate defect.
    #[test]
    fn clause_texts_are_normalized_and_wrapping_is_invisible() {
        for cl in REQUIRED.iter().chain(FORBIDDEN) {
            assert!(!cl.text.is_empty(), "empty clause for {}", cl.record);
            assert_eq!(
                normalize(cl.text),
                cl.text,
                "clause not normalized: {:?}",
                cl.text
            );
        }
        let wrapped = normalize("Path ids are relative\n  to the ARTIFACT root");
        assert!(wrapped.contains("Path ids are relative to the ARTIFACT root"));
    }

    #[test]
    fn every_clause_names_a_loaded_file() {
        for cl in REQUIRED.iter().chain(FORBIDDEN) {
            assert!(FILES.contains(&cl.file), "{} is not in FILES", cl.file);
        }
    }

    /// An unloaded file is reported per clause, never read as a clean pass.
    #[test]
    fn missing_file_is_reported_not_skipped() {
        let mut docs = real_docs();
        docs.remove(SPEC);
        let out = problems(&docs);
        assert!(
            out.iter().any(|p| p.starts_with("SPEC.md: not loaded")),
            "{out:#?}"
        );
    }

    /// An unreadable workspace errors instead of passing.
    #[test]
    fn unreadable_root_errors() {
        let dir = tempfile::tempdir().expect("tempdir");
        let err = check(dir.path()).expect_err("must error");
        assert!(err.to_string().contains("HYLLA.md"), "{err}");
    }
}
