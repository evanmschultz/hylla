//! Gate: the normative docs (the constitution's detail files on what Hylla is,
//! on how work is run and on the crate table, and the plan) state the founding
//! ingest model as the developer ruled it, credit where it comes from, and carry
//! none of the wording it superseded.
//!
//! WHY: the constitution summarizes rulings, and a summary loses clauses silently
//! while every other gate stays green. Each clause below carries a label that
//! names its requirement, so a rewrite that drops one, or restores a superseded
//! one, fails here by name.
//!
//! Matching runs on whitespace-collapsed text: a re-wrap of a paragraph must
//! not read as a deleted clause, and a clause split across lines must match.
//!
//! A newer ruling of the developer replaces a clause: its new words become
//! REQUIRED and its old words move to FORBIDDEN, with the card of the ruling.
//!
//! Fail-loud: an unreadable doc is an ERROR, never a skip.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};

/// The constitution's section on what Hylla is, where the founding model is stated.
const ARCH: &str = "docs/constitution/architecture.md";
/// The constitution's section on how work is run, which holds the scope-fork rule.
const PREAMBLE: &str = "docs/constitution/preamble.md";
const PLAN: &str = "docs/MVP_EXECUTION_PLAN.md";
/// The constitution's crate table.
const CRATES: &str = "docs/constitution/crates.md";

/// Every file a clause may name; a clause naming another file is a gate defect
/// caught by `every_clause_names_a_loaded_file`.
const FILES: [&str; 4] = [ARCH, PREAMBLE, PLAN, CRATES];

/// One pinned sentence fragment: `text` must (or must not) occur in `file`,
/// and `label` names the requirement it pins.
struct Clause {
    file: &'static str,
    label: &'static str,
    text: &'static str,
}

const fn c(file: &'static str, label: &'static str, text: &'static str) -> Clause {
    Clause { file, label, text }
}

const REQUIRED: &[Clause] = &[
    // The foundation bullet of what Hylla is.
    c(
        ARCH,
        "ingest-model-is-the-foundation",
        "BRANCH-TRUE AND SUMMARY-EMBEDDED. THESE ARE THE FOUNDATION",
    ),
    c(
        ARCH,
        "credit-fenec-python-parser",
        "the developer's own 2023 fenec/python_parser work",
    ),
    c(
        ARCH,
        "credit-code-craft-hcgs",
        "Code-Craft / HCGS (Sounthiraraj et al., Cisco, arXiv:2504.08975)",
    ),
    c(
        ARCH,
        "no-language-server-no-ingest",
        "A code language whose server is not on the system is NOT ingested",
    ),
    c(
        ARCH,
        "static-resolution-never-a-fallback",
        "static resolution is NEVER a fallback",
    ),
    c(
        ARCH,
        "level-is-dependency-level",
        "LEVEL MEANS DEPENDENCY LEVEL, never nesting",
    ),
    c(
        ARCH,
        "artifact-is-the-top-level",
        "level n is ALWAYS the artifact itself",
    ),
    c(
        ARCH,
        "change-re-summarises-above",
        "A change re-summarises everything above it",
    ),
    c(
        ARCH,
        "path-ids-relative-to-artifact-root",
        "Path ids are relative to the ARTIFACT root",
    ),
    // The developer's ruling: card 704b4914-455d-4f9e-b323-9786785bb768.
    c(
        ARCH,
        "ingest-reads-the-checked-out-branch",
        "Ingest reads ONE branch: the branch the checkout has checked out",
    ),
    c(
        ARCH,
        "embedding-units-declared-per-language",
        "EMBEDDING UNITS ARE PER-LANGUAGE DECLARED RULES",
    ),
    c(ARCH, "content-stored-once", "CONTENT IS STORED ONCE"),
    c(
        ARCH,
        "vector-search-exact-by-default",
        "Vector search is EXACT by default",
    ),
    c(
        ARCH,
        "retrieval-benchmarked-against-graphify",
        "Every retrieval claim is benchmarked against known-good baselines, including a graphify head-to-head",
    ),
    c(
        ARCH,
        "foundation-tests-never-skipped",
        "stay red until the founding behaviour exists, and no one may mark them done or skip them",
    ),
    c(
        ARCH,
        "only-the-developer-drops-scope",
        "Only the developer defers or drops a ruled requirement, project-wide",
    ),
    // The GDD merge, EMBEDDINGS and persistence bullets.
    c(
        ARCH,
        "merge-re-summarises-dependants",
        "a dependant of a changed node re-summarises",
    ),
    c(
        ARCH,
        "function-unit-embeds-content",
        "a FUNCTION-LEVEL unit embeds its CONTENT",
    ),
    c(
        ARCH,
        "container-embeds-only-summary",
        "a CONTAINER (module, crate, package and above) embeds ONLY its summary",
    ),
    c(
        ARCH,
        "code-embeds-by-declared-unit-rule",
        "code embeds by declared mode and the language's declared unit rule",
    ),
    c(ARCH, "four-databases", "Persistence split — FOUR databases"),
    c(
        ARCH,
        "work-db-holds-the-work-graph",
        "`work.db` (the WORK graph",
    ),
    // How work is run.
    c(
        PREAMBLE,
        "scope-fork-is-never-orch-ruled",
        "A fork touching the SCOPE of a ruled requirement is NEVER the orchestrator's to rule",
    ),
    // The crate table.
    c(
        CRATES,
        "crate-table-level-is-dependency-level",
        "`level` IS DEPENDENCY LEVEL, NEVER NESTING",
    ),
    c(
        CRATES,
        "crate-table-change-re-summarises-dependants",
        "A CHANGE RE-SUMMARISES EVERY DEPENDANT UP TO THE ARTIFACT",
    ),
    c(
        CRATES,
        "crate-table-work-db-store",
        "hylla-work,\"work.db store",
    ),
    // MVP_EXECUTION_PLAN.
    c(
        PLAN,
        "plan-track-f-founding-ingest-model",
        "### Track F — the founding ingest model",
    ),
    c(
        PLAN,
        "plan-credit-fenec-python-parser",
        "the developer's own 2023 fenec/python_parser work",
    ),
    c(
        PLAN,
        "plan-credit-code-craft-hcgs",
        "Code-Craft / HCGS (Sounthiraraj et al., Cisco, arXiv:2504.08975)",
    ),
    c(
        PLAN,
        "plan-static-resolution-never-a-fallback",
        "with static resolution NEVER a fallback",
    ),
    c(
        PLAN,
        "plan-code-embeds-by-declared-unit-rule",
        "code embeds by the language's declared unit rule",
    ),
];

/// Wording the founding ruling superseded. Its return is a regression, whatever surrounds it.
const FORBIDDEN: &[Clause] = &[
    c(
        ARCH,
        "superseded-code-embeds-only-its-summary",
        "In FULL mode CODE embeds its SUMMARY, never its raw content",
    ),
    c(
        ARCH,
        "superseded-carry-over-of-unchanged-summaries",
        "carrying over unchanged nodes' summaries by path id + content hash;",
    ),
    c(
        ARCH,
        "superseded-level-is-presentation",
        "`level` MUST remain agent-facing presentation",
    ),
    c(
        ARCH,
        "superseded-dependency-set-containment-imports",
        "The dependency set is {containment, imports}",
    ),
    c(
        ARCH,
        "superseded-path-ids-relative-to-project-root",
        "Path ids are relative to the project root",
    ),
    c(
        ARCH,
        "superseded-work-db-as-third-db",
        "(third db, distinct from corpus + settings)",
    ),
    // The branch is the checkout's, always: card 704b4914-455d-4f9e-b323-9786785bb768.
    c(
        ARCH,
        "superseded-ingest-reads-one-declared-branch",
        "Ingest reads ONE DECLARED branch, default `main`",
    ),
    // The crate table's superseded wording, wherever the table lives.
    c(
        CRATES,
        "superseded-crate-table-level-is-presentation",
        "`level` MUST remain agent-facing presentation",
    ),
    c(
        CRATES,
        "superseded-crate-table-dependency-set-containment-imports",
        "The dependency set is {containment, imports}",
    ),
    c(
        CRATES,
        "superseded-crate-table-work-db-as-third-db",
        "(third db, distinct from corpus + settings)",
    ),
    c(
        PLAN,
        "superseded-plan-resolution-ladder",
        "LSP > tree-sitter-heuristic > LLM-last-resort",
    ),
    c(
        PLAN,
        "superseded-plan-code-embeds-by-declared-mode",
        ": summary in full mode",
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
        "\x1b[31mdoc-foundation: the docs have drifted from the foundation clauses ({} problem(s)):\x1b[0m",
        problems.len()
    );
    for p in &problems {
        eprintln!("  {p}");
    }
    bail!(
        "normative docs disagree with the founding ingest model — correct the doc, never the clause list, unless a newer ruling of the developer supersedes it"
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
                cl.file, cl.label
            )),
            Some(doc) if !doc.contains(cl.text) => out.push(format!(
                "{}: missing required clause [{}]: {:?}",
                cl.file, cl.label, cl.text
            )),
            Some(_) => {}
        }
    }
    for cl in FORBIDDEN {
        match docs.get(cl.file) {
            None => out.push(format!(
                "{}: not loaded, cannot check [{}]",
                cl.file, cl.label
            )),
            Some(doc) if doc.contains(cl.text) => out.push(format!(
                "{}: carries superseded clause [{}]: {:?}",
                cl.file, cl.label, cl.text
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
        Path::new(crate::test_package_dir())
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
                    && p.contains(&format!("[{}]", cl.label))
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
            assert!(!cl.text.is_empty(), "empty clause for {}", cl.label);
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

    /// Whether `s` carries a pointer the docs rule forbids, by the rule's own pattern:
    /// `SPEC\.md|HYLLA\.md|SPEC (INV|DES|REQ)|INV-[0-9]+|§|DL-[0-9]+`.
    fn old_citation(s: &str) -> bool {
        let numbered = |prefix: &str| {
            s.match_indices(prefix).any(|(i, _)| {
                s[i + prefix.len()..]
                    .chars()
                    .next()
                    .is_some_and(|ch| ch.is_ascii_digit())
            })
        };
        [
            "SPEC.md", "HYLLA.md", "SPEC INV", "SPEC DES", "SPEC REQ", "§",
        ]
        .iter()
        .any(|p| s.contains(p))
            || numbered("INV-")
            || numbered("DL-")
    }

    /// The docs must lose every old citation, so a pinned clause that carried one would
    /// turn the gate red on the first clean-up: no clause and no label may carry one.
    #[test]
    fn no_clause_and_no_label_carries_an_old_citation() {
        for (case, s, want) in [
            ("decision number", "(DL-348 item 2)", true),
            ("invariant", "INV-001", true),
            ("spec invariant", "SPEC DES-120", true),
            ("section sign", "§1", true),
            ("spec file", "SPEC.md", true),
            ("plain words", "DL number or heading", false),
        ] {
            assert_eq!(old_citation(s), want, "matcher case {case}: {s:?}");
        }
        for cl in REQUIRED.iter().chain(FORBIDDEN) {
            assert!(!old_citation(cl.text), "clause text cites: {:?}", cl.text);
            assert!(!old_citation(cl.label), "label cites: {:?}", cl.label);
        }
    }

    /// A label names one requirement, so a failure message points at one clause.
    #[test]
    fn every_label_is_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for cl in REQUIRED.iter().chain(FORBIDDEN) {
            assert!(seen.insert(cl.label), "label used twice: {}", cl.label);
        }
    }

    #[test]
    fn every_clause_names_a_loaded_file() {
        for cl in REQUIRED.iter().chain(FORBIDDEN) {
            assert!(FILES.contains(&cl.file), "{} is not in FILES", cl.file);
        }
    }

    /// Every loaded file carries at least one clause, so no file is read for nothing.
    #[test]
    fn every_loaded_file_carries_a_clause() {
        for file in FILES {
            assert!(
                REQUIRED.iter().chain(FORBIDDEN).any(|cl| cl.file == file),
                "{file} is loaded but no clause names it"
            );
        }
    }

    /// An unloaded file is reported per clause, never read as a clean pass.
    #[test]
    fn missing_file_is_reported_not_skipped() {
        let mut docs = real_docs();
        docs.remove(ARCH);
        let out = problems(&docs);
        assert!(
            out.iter()
                .any(|p| p.starts_with(&format!("{ARCH}: not loaded"))),
            "{out:#?}"
        );
    }

    /// An unreadable workspace errors instead of passing.
    #[test]
    fn unreadable_root_errors() {
        let dir = tempfile::tempdir().expect("tempdir");
        let err = check(dir.path()).expect_err("must error");
        assert!(err.to_string().contains(ARCH), "{err}");
    }
}
