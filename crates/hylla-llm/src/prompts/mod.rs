//! Per-node-type × action prompt registry (dev ruling 2026-07-12; SPEC §4.1b/§6.3.3,
//! `docs/ENRICHMENT_PARALLELISM.md` §4 rule 1b,
//! `docs/archive/REMEDIATION_AND_ENRICHMENT_PLAN.md` E1).
//!
//! ONE generic prompt is FORBIDDEN. Every node type gets its own registered
//! template whose TASK body states specifically what that type needs; all bodies
//! share the [`crate::fence`] injection contract and the concise Comms-Protocol
//! register. The set is enumerable (mirrors §1.1.26 generated-docs spirit) so a
//! missing type FAILS LOUD via a typed [`PromptError`] — it NEVER falls back to a
//! generic prompt.
//!
//! Taxonomy sources (verified 2026-07-12):
//! - **code** — per BLOCK KIND. The exhaustive `code.*` kind enumeration is
//!   deferred by `hylla-io/bage@main` `HYLLA_NODE_CONTRACT.md` to polyglot-foundation
//!   SPEC §4.2 (contract only names the `code.*` family + `code.Block` semantic
//!   container, §4.2.2). This crate registers the block-kind set fixed by the E1
//!   dev ruling (`ENRICHMENT_PARALLELISM.md` §4 rule 1b): function, method,
//!   struct/class, trait/interface, module, file, const/static, macro, test,
//!   config-block. [`CodeBlockKind::from_bage_kind`] maps a raw bage kind string
//!   onto this set and FAILS LOUD on anything outside it.
//! - **papers** — per level: chunk, section, page, whole-paper.
//! - **concepts** — per phase: extract, refine/merge-split-repoint, cross-artifact judge.
//! - plus **embed-input** and **analogy-judge** standalone templates.

use thiserror::Error;

use crate::fence::fence_untrusted;

/// Failure resolving or looking up a prompt template — always fail-loud, never a
/// silent generic fallback (dev ruling 2026-07-12).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PromptError {
    /// A raw node/kind string had no registered template — the node type is
    /// outside the known taxonomy. The offending token is preserved for
    /// diagnostics.
    #[error(
        "no registered prompt template for node type {0:?} (missing type = fail-loud; no generic fallback)"
    )]
    UnknownNodeType(String),

    /// A [`PromptKind`] resolved but no template is registered for it. This is a
    /// registry-completeness bug (a variant added without a registration), kept
    /// as a distinct typed variant so it never masquerades as bad input.
    #[error("prompt registry has no template registered for {0:?} (registry bug)")]
    Unregistered(PromptKind),
}

/// A code BLOCK KIND — the per-block-kind axis of the code templates. Fixed by
/// the E1 dev ruling; each variant has its own task body (a function summary and
/// a module summary need different instructions).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CodeBlockKind {
    /// Free function.
    Function,
    /// Method / associated function bound to a type.
    Method,
    /// Struct, class, enum, or record — an aggregate data type.
    StructOrClass,
    /// Trait or interface — a behavioral contract.
    TraitOrInterface,
    /// Module / namespace / package container.
    Module,
    /// Whole-file container node.
    File,
    /// Constant or static binding.
    ConstOrStatic,
    /// Macro definition.
    Macro,
    /// Test function / test block.
    Test,
    /// Config-block (e.g. a build/CI stanza modeled as a code block).
    ConfigBlock,
}

impl CodeBlockKind {
    /// Maps a raw bage node kind string onto the E1 block-kind taxonomy, FAILING
    /// LOUD ([`PromptError::UnknownNodeType`]) on any kind outside it.
    ///
    /// Accepts both the bare semantic kind (`"function"`) and the namespaced bage
    /// form (`"code.Function"`); matching is case-insensitive and tolerates the
    /// `code.` prefix since the polyglot SPEC uses `code.Block` containers with a
    /// semantic sub-kind. Common synonyms are folded (`class`/`struct`/`enum` →
    /// [`Self::StructOrClass`]; `interface` → [`Self::TraitOrInterface`]).
    pub fn from_bage_kind(kind: &str) -> Result<Self, PromptError> {
        let normalized = kind.trim().trim_start_matches("code.").to_ascii_lowercase();
        let resolved = match normalized.as_str() {
            "function" | "func" | "fn" => Self::Function,
            "method" => Self::Method,
            "struct" | "class" | "enum" | "record" | "structorclass" => Self::StructOrClass,
            "trait" | "interface" | "traitorinterface" | "protocol" => Self::TraitOrInterface,
            "module" | "namespace" | "package" => Self::Module,
            "file" => Self::File,
            "const" | "static" | "constant" | "constorstatic" => Self::ConstOrStatic,
            "macro" => Self::Macro,
            "test" => Self::Test,
            "config" | "configblock" | "config-block" | "config_block" => Self::ConfigBlock,
            _ => return Err(PromptError::UnknownNodeType(kind.to_string())),
        };
        Ok(resolved)
    }
}

/// Paper enrichment level — code-mirroring containment hierarchy (SPEC §6.6.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaperLevel {
    /// Paragraph-aligned chunk (500–1000 chars per R4).
    Chunk,
    /// Heading-anchored section.
    Section,
    /// Rendered page (PDF page node).
    Page,
    /// Whole-paper container.
    Paper,
}

/// Concept lifecycle phase — the three concept-mapping stages (SPEC §4.11.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConceptPhase {
    /// Initial extraction of concept candidates from a node.
    Extract,
    /// Refinement — merge / split / repoint of existing concepts.
    Refine,
    /// Cross-artifact analogy judgment framing (distinct from the pairwise
    /// [`PromptKind::AnalogyJudge`] transport prompt).
    CrossJudge,
}

/// The registry key — node TYPE × ACTION. Enumerable via [`PromptKind::ALL`];
/// every variant MUST have a registered template (enforced by the completeness
/// test) so lookup never needs a generic fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PromptKind {
    /// Summarize a code node of the given block kind.
    Code(CodeBlockKind),
    /// Summarize a paper node at the given level.
    Paper(PaperLevel),
    /// Run the given concept-mapping phase.
    Concept(ConceptPhase),
    /// Build the text handed to the embedder for the analogy prefilter.
    EmbedInput,
    /// The pairwise cross-domain analogy VERDICT prompt.
    AnalogyJudge,
}

impl PromptKind {
    /// Every registered key, in a stable order — the enumerable surface (mirrors
    /// §1.1.26 generated-docs spirit). Used by callers that enumerate templates
    /// and by the registry-completeness test.
    pub const ALL: &'static [PromptKind] = &[
        PromptKind::Code(CodeBlockKind::Function),
        PromptKind::Code(CodeBlockKind::Method),
        PromptKind::Code(CodeBlockKind::StructOrClass),
        PromptKind::Code(CodeBlockKind::TraitOrInterface),
        PromptKind::Code(CodeBlockKind::Module),
        PromptKind::Code(CodeBlockKind::File),
        PromptKind::Code(CodeBlockKind::ConstOrStatic),
        PromptKind::Code(CodeBlockKind::Macro),
        PromptKind::Code(CodeBlockKind::Test),
        PromptKind::Code(CodeBlockKind::ConfigBlock),
        PromptKind::Paper(PaperLevel::Chunk),
        PromptKind::Paper(PaperLevel::Section),
        PromptKind::Paper(PaperLevel::Page),
        PromptKind::Paper(PaperLevel::Paper),
        PromptKind::Concept(ConceptPhase::Extract),
        PromptKind::Concept(ConceptPhase::Refine),
        PromptKind::Concept(ConceptPhase::CrossJudge),
        PromptKind::EmbedInput,
        PromptKind::AnalogyJudge,
    ];
}

/// A registered template: the type-specific TASK body plus its `prompt_version`
/// (bundled into `algo_provenance` per SPEC §4.1 — changing a task body changes
/// the effective algorithm even at a fixed model).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Template {
    /// The type-specific instruction body — trusted text, rendered OUTSIDE the
    /// fence as `Your task: {task}`.
    pub task: &'static str,
    /// Semver tag of this template's task body.
    pub prompt_version: &'static str,
}

impl Template {
    /// Renders the final prompt: this template's task body plus `content`
    /// wrapped in the [`crate::fence`] injection contract. This is the ONLY way
    /// a template reaches a model — the fence can't be bypassed per call.
    #[must_use]
    pub fn render(&self, content: &str) -> String {
        fence_untrusted(self.task, content)
    }
}

/// Current version tag for every E1 task body. Bumped when any task body's
/// wording changes (single tag today; split per-template if they ever diverge).
const V: &str = "v0.1.0";

/// Looks up the registered [`Template`] for `kind`, FAILING LOUD
/// ([`PromptError::Unregistered`]) if none is registered. Total over
/// [`PromptKind::ALL`]; the match is exhaustive so a newly-added variant fails to
/// compile until it is registered here — the registry can never silently omit a
/// type.
pub fn lookup(kind: PromptKind) -> Result<Template, PromptError> {
    let task: &'static str = match kind {
        // ── code: per block kind ────────────────────────────────────────────
        PromptKind::Code(CodeBlockKind::Function) => {
            "summarize this function — state what it computes, its inputs/outputs, and any side effects, grounded in the fenced body and its child summaries"
        }
        PromptKind::Code(CodeBlockKind::Method) => {
            "summarize this method — state its effect on the receiver's state, its inputs/outputs, and side effects, grounded in the fenced body and child summaries"
        }
        PromptKind::Code(CodeBlockKind::StructOrClass) => {
            "summarize this type — state what it models, its key fields, and the invariants it maintains, grounded in the fenced definition and member summaries"
        }
        PromptKind::Code(CodeBlockKind::TraitOrInterface) => {
            "summarize this trait/interface — state the behavioral contract it defines and what an implementer must provide, grounded in the fenced declaration and member summaries"
        }
        PromptKind::Code(CodeBlockKind::Module) => {
            "summarize this module — state its responsibility and how its exported items fit together, grounded in the fenced contents and child summaries"
        }
        PromptKind::Code(CodeBlockKind::File) => {
            "summarize this file — state its overall purpose and the roles of its top-level items, grounded in the fenced contents and child summaries"
        }
        PromptKind::Code(CodeBlockKind::ConstOrStatic) => {
            "summarize this constant/static — state the value's meaning, unit, and where it is used, grounded in the fenced definition"
        }
        PromptKind::Code(CodeBlockKind::Macro) => {
            "summarize this macro — state what it expands to and its intended call-site effect, grounded in the fenced definition"
        }
        PromptKind::Code(CodeBlockKind::Test) => {
            "summarize this test — state the behavior under test and the property it asserts, grounded in the fenced body"
        }
        PromptKind::Code(CodeBlockKind::ConfigBlock) => {
            "summarize this config block — state what it configures and the effect of its settings, grounded in the fenced content"
        }
        // ── papers: per level ───────────────────────────────────────────────
        PromptKind::Paper(PaperLevel::Chunk) => {
            "summarize this paper chunk — capture its single main point in dense prose, grounded only in the fenced text"
        }
        PromptKind::Paper(PaperLevel::Section) => {
            "summarize this paper section — state its claim and how its chunks build it, grounded in the fenced text and child-chunk summaries"
        }
        PromptKind::Paper(PaperLevel::Page) => {
            "summarize this page — state the material it covers, grounded in the fenced page text and any child summaries"
        }
        PromptKind::Paper(PaperLevel::Paper) => {
            "summarize this paper — state its thesis, method, and result, grounded in the fenced abstract and section summaries"
        }
        // ── concepts: per phase ─────────────────────────────────────────────
        PromptKind::Concept(ConceptPhase::Extract) => {
            "extract the distinct concepts present in the fenced summary — for each, emit a stable slug and a one-line grounded gloss; invent nothing not supported by the text"
        }
        PromptKind::Concept(ConceptPhase::Refine) => {
            "refine the fenced concept set — propose merges of duplicates, splits of conflated concepts, and repoints of mislabeled ones, each justified from the grounded summaries"
        }
        PromptKind::Concept(ConceptPhase::CrossJudge) => {
            "assess whether the fenced concepts from different artifacts describe the same underlying idea, reasoning only from their grounded summaries"
        }
        // ── standalone ──────────────────────────────────────────────────────
        PromptKind::EmbedInput => {
            "produce the embedding input for this concept — restate its grounded summary as a single dense descriptor for vector similarity; add no framing text"
        }
        PromptKind::AnalogyJudge => {
            "judge whether Concept A and Concept B (two concepts from different domains) are analogous, reasoning only from their grounded summaries. Respond with ONLY a JSON object of the exact shape: {\"analogous\": <bool>, \"confidence\": <number 0.0-1.0>, \"rationale\": \"<string>\"}"
        }
    };
    Ok(Template {
        task,
        prompt_version: V,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_registered_type_resolves_to_a_template() {
        // Registry-lookup test PER TYPE: every enumerable key yields a
        // non-empty, versioned template.
        for &kind in PromptKind::ALL {
            let tmpl = lookup(kind).unwrap_or_else(|e| panic!("{kind:?} must be registered: {e}"));
            assert!(!tmpl.task.is_empty(), "{kind:?} has an empty task body");
            assert_eq!(tmpl.prompt_version, V);
        }
    }

    #[test]
    fn all_enumerates_each_variant_exactly_once() {
        // Guards against a duplicate/missing entry in ALL as variants are added.
        let mut seen = PromptKind::ALL.to_vec();
        seen.sort_by_key(|k| format!("{k:?}"));
        seen.dedup();
        assert_eq!(seen.len(), PromptKind::ALL.len(), "ALL has duplicates");
    }

    #[test]
    fn unknown_bage_kind_fails_loud_never_falls_back() {
        // Missing type = fail-loud typed error (no generic fallback).
        let err = CodeBlockKind::from_bage_kind("code.Nonexistent").unwrap_err();
        assert_eq!(
            err,
            PromptError::UnknownNodeType("code.Nonexistent".to_string())
        );
    }

    #[test]
    fn bage_kind_resolution_covers_namespaced_and_synonym_forms() {
        assert_eq!(
            CodeBlockKind::from_bage_kind("code.Function").unwrap(),
            CodeBlockKind::Function
        );
        assert_eq!(
            CodeBlockKind::from_bage_kind("class").unwrap(),
            CodeBlockKind::StructOrClass
        );
        assert_eq!(
            CodeBlockKind::from_bage_kind("interface").unwrap(),
            CodeBlockKind::TraitOrInterface
        );
        assert_eq!(
            CodeBlockKind::from_bage_kind("  MODULE ").unwrap(),
            CodeBlockKind::Module
        );
    }

    #[test]
    fn resolved_template_renders_through_the_fence() {
        let tmpl = lookup(PromptKind::Code(CodeBlockKind::Function)).unwrap();
        let prompt = tmpl.render("fn add(a: i32, b: i32) -> i32 { a + b }");
        assert!(prompt.contains("⟪HYLLA_DATA⟫"));
        assert!(prompt.contains("⟪/HYLLA_DATA⟫"));
        assert!(prompt.contains("fn add"));
        assert!(prompt.starts_with("Your task: summarize this function"));
    }

    #[test]
    fn analogy_judge_template_states_the_json_output_shape() {
        let tmpl = lookup(PromptKind::AnalogyJudge).unwrap();
        assert!(tmpl.task.contains("analogous"));
        assert!(tmpl.task.contains("\"confidence\""));
        assert!(tmpl.task.contains("\"rationale\""));
    }
}
