//! Eligibility policy — decides which nodes are valid enrichment (summary)
//! targets (SPEC §4.14, `docs/archive/RUST_REWRITE_EVALUATION.md` "concept-analogy"
//! trait sketch).
//!
//! The Go MVP defined an `enrichment_ineligible` status but nothing ever
//! stamped it (`docs/archive/RUST_REWRITE_EVALUATION.md` line ~397), so anonymous
//! blocks were summarized as trivia — wasted LLM calls and noise nodes that
//! rendered as bare numbers in the FE. This module makes the policy an
//! explicit, testable trait rather than an unimplemented status value: decls
//! (functions/methods/types), files, packages, and doc sections are
//! summarizable; anonymous blocks and external/stdlib stubs are not — their
//! content instead folds into their parent's enrichment context.

use std::fmt;

use hylla_model::node::{NodeCore, SLOT_ANCHOR_KIND};

/// The result of classifying a node for enrichment eligibility.
///
/// Mirrors the eval doc's `Eligibility` sketch exactly: a node is either a
/// valid summary target, or explicitly ineligible with a typed reason (never
/// a bare `bool`, so a caller can distinguish "external stub" from
/// "anonymous block" without string-matching a status field).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eligibility {
    /// A valid enrichment target: the agent-driven pipeline may summarize
    /// this node once its containment children are satisfied.
    Summarizable,
    /// Not a valid target — see [`IneligibleReason`] for why.
    Ineligible(IneligibleReason),
}

impl Eligibility {
    /// Whether this classification satisfies a parent's containment-gate
    /// dependency the same way an actual summary would.
    ///
    /// This is the "ineligible counts as satisfied" rule
    /// (`docs/archive/RUST_REWRITE_EVALUATION.md` line ~383): it is how stub/external
    /// deps and anonymous blocks avoid deadlocking the bottom-up cascade
    /// without the gate needing any special-case code — see
    /// [`crate::gate::containment_complete`], which is passed the set of
    /// node IDs already classified `Ineligible` by this policy.
    pub fn satisfies_containment(&self) -> bool {
        matches!(self, Eligibility::Summarizable | Eligibility::Ineligible(_))
    }
}

/// Why a node was classified [`Eligibility::Ineligible`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IneligibleReason {
    /// An unnamed structural block (e.g. a bare `{ ... }` scope, a loop
    /// body) with no declaration identity of its own — its content is
    /// folded into the parent declaration's enrichment context instead of
    /// being summarized standalone.
    AnonymousBlock,
    /// A reference to code/content outside this artifact's scope (external
    /// library, stdlib stub) that Hylla did not ingest the body of, so there
    /// is nothing to summarize. Also the synthetic `code.ImportTarget` stub an
    /// import edge points at (R5 ready-frontier widening): it carries only a
    /// target name — no locator, no body — so it is ineligible and therefore
    /// counts satisfied, letting an `imports` dep never deadlock the frontier.
    ExternalStub,
    /// The node has no content to ground a summary in (e.g. an empty file).
    NoContent,
    /// A tier-2 analysis-substrate node (SPEC §1.2.4.4, §6.2): a structural
    /// resource/control-flow site (allocation, resource acquire/release, early
    /// return, panic, defer, spawn, lock acquire/release) emitted by static
    /// analysis to be *graph-walked by skills*, never summarized. Distinct from
    /// [`AnonymousBlock`](IneligibleReason::AnonymousBlock) — a tier-2 node is a
    /// deliberate substrate emission with its own identity/locator, not an
    /// unnamed scope folded into a parent's context — so the reasons must not be
    /// conflated (a caller reporting *why* a node was skipped needs the true
    /// cause). Classified BEFORE tier-2 nodes can exist (this ordering is
    /// load-bearing: unknown kinds default `Summarizable`, so shipping this
    /// denylist entry ahead of the emitter prevents a window where substrate
    /// nodes get wastefully summarized).
    AnalysisSubstrate,
    /// Exactly [`SLOT_ANCHOR_KIND`] — a slug-slot shadow row minted by ingest
    /// to carry slot identity, never a semantic unit anyone could ground a
    /// summary in (DL-124). Matched on the FULL kind, never a `registry.*`
    /// prefix glob, so a future real `registry.*` content node stays
    /// summarizable. Distinct from [`NoContent`](IneligibleReason::NoContent):
    /// the verdict is the row's BOOKKEEPING ROLE, so a malformed anchor that
    /// somehow carries content/locator is still ineligible — mirroring
    /// `NodeCore::embedding_eligibility`'s bookkeeping arm, which is the
    /// separate embed-pass authority (never infer one from the other).
    Bookkeeping,
}

impl IneligibleReason {
    /// This reason's STABLE snake-case tag — the spelling every caller-facing
    /// surface (MCP wire tags, logs, agent-visible errors) reuses so a reason
    /// is machine-branchable without string-matching prose.
    #[must_use]
    pub const fn tag(self) -> &'static str {
        match self {
            IneligibleReason::AnonymousBlock => "anonymous_block",
            IneligibleReason::ExternalStub => "external_stub",
            IneligibleReason::NoContent => "no_content",
            IneligibleReason::AnalysisSubstrate => "analysis_substrate",
            IneligibleReason::Bookkeeping => "bookkeeping",
        }
    }
}

impl fmt::Display for IneligibleReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.tag())
    }
}

/// The frozen tier-2 analysis-substrate structural subtypes (SPEC §1.2.4.4):
/// resource + control-flow sites static analysis emits for the skill graph.
/// Kept as an explicit const (not inline match literals) so the set is
/// enumerable by tests and stays a single source of truth in lockstep with the
/// bage tier-2 emitter (S2b). Matched on the `<domain>.<Subtype>` subtype
/// segment, so a `code.Allocation` kind hits `"Allocation"`.
pub const TIER2_ANALYSIS_SUBSTRATE_SUBTYPES: [&str; 9] = [
    "Allocation",
    "ResourceAcquisition",
    "ResourceRelease",
    "EarlyReturn",
    "Panic",
    "Defer",
    "Spawn",
    "LockAcquire",
    "LockRelease",
];

/// Classifies [`NodeCore`]s for enrichment eligibility.
///
/// A trait (not a free function) because the classification a corpus needs
/// may vary — SPEC anticipates artifact-specific overrides later — but the
/// MVP ships exactly one implementation, [`DefaultEligibilityPolicy`], per
/// the "two concrete uses before extracting further abstraction" rule; the
/// trait boundary here exists because the gate (`hylla-enrich::gate`) and any
/// future policy variant both need to depend on the same seam.
pub trait EligibilityPolicy: Send + Sync {
    /// Classifies a single node. Pure and total: every `NodeCore` maps to
    /// exactly one `Eligibility`.
    fn classify(&self, node: &NodeCore) -> Eligibility;
}

/// The MVP eligibility policy: classifies by the node kind's structural
/// subtype (SPEC §6.9 kind strings are `<domain>.<Subtype>`, e.g.
/// `code.Function`, `doc.Section`).
///
/// Anonymous blocks, external stubs, and import-target stubs are ineligible;
/// every other kind
/// (declarations, files, packages, doc sections/pages) is summarizable. This
/// is a denylist rather than an allowlist deliberately: the alternative (an
/// allowlist of every decl kind across 20+ languages) is exactly the
/// per-language kind-map duplication `docs/archive/RUST_REWRITE_EVALUATION.md` flags as a
/// Go MVP defect, whereas "not one of these two carve-outs" is stable across
/// languages.
#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultEligibilityPolicy;

impl DefaultEligibilityPolicy {
    /// The structural subtype is the segment after the last `.` in `kind`
    /// (e.g. `code.Function` -> `Function`); a bare kind with no `.` is used
    /// as-is.
    fn subtype(kind: &str) -> &str {
        kind.rsplit('.').next().unwrap_or(kind)
    }
}

impl EligibilityPolicy for DefaultEligibilityPolicy {
    fn classify(&self, node: &NodeCore) -> Eligibility {
        // EXACT full-kind bookkeeping arm FIRST, before any subtype match: the
        // subtype segment (`SlotAnchor`) is not the identity — the whole kind
        // is — and this ordering keeps a hypothetical `code.SlotAnchor` from
        // borrowing the anchor verdict. No content/locator test is consulted
        // here or anywhere in this policy: legitimate contentless aggregates
        // (`doc.Doc`, `doc.File`, `code.Package`) are exactly the bottom-up
        // roots enrichment exists to summarize, so a blanket "no content =>
        // ineligible" rule would silently kill the cascade's top half.
        if node.kind.as_str() == SLOT_ANCHOR_KIND {
            return Eligibility::Ineligible(IneligibleReason::Bookkeeping);
        }
        match Self::subtype(node.kind.as_str()) {
            "Block" | "AnonymousBlock" => Eligibility::Ineligible(IneligibleReason::AnonymousBlock),
            "ExternalStub" | "Stub" | "ImportTarget" => {
                Eligibility::Ineligible(IneligibleReason::ExternalStub)
            }
            // Tier-2 substrate: ineligible (never a summary target) yet
            // `satisfies_containment` (see below) so a parent whose only
            // children are substrate sites is still containment-complete with
            // zero summaries and never deadlocks the bottom-up cascade.
            k if TIER2_ANALYSIS_SUBSTRATE_SUBTYPES.contains(&k) => {
                Eligibility::Ineligible(IneligibleReason::AnalysisSubstrate)
            }
            _ => Eligibility::Summarizable,
        }
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, HashHex, Locator, NodeIdBuilder, Scope};
    use pretty_assertions::assert_eq;

    use super::*;

    fn node_with_kind(kind: &str) -> NodeCore {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        NodeCore {
            id: NodeIdBuilder::new(&artifact).segment("x").build(),
            scope: Scope::Artifact(artifact),
            kind: kind.into(),
            name: "x".into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
        }
    }

    #[test]
    fn decls_are_summarizable() {
        let policy = DefaultEligibilityPolicy;
        for kind in ["code.Function", "code.Method", "code.Struct", "code.Enum"] {
            assert_eq!(
                policy.classify(&node_with_kind(kind)),
                Eligibility::Summarizable
            );
        }
    }

    #[test]
    fn files_and_packages_are_summarizable() {
        let policy = DefaultEligibilityPolicy;
        assert_eq!(
            policy.classify(&node_with_kind("code.File")),
            Eligibility::Summarizable
        );
        assert_eq!(
            policy.classify(&node_with_kind("code.Package")),
            Eligibility::Summarizable
        );
    }

    #[test]
    fn doc_sections_are_summarizable() {
        let policy = DefaultEligibilityPolicy;
        assert_eq!(
            policy.classify(&node_with_kind("doc.Section")),
            Eligibility::Summarizable
        );
    }

    #[test]
    fn anonymous_blocks_are_ineligible_trivia() {
        let policy = DefaultEligibilityPolicy;
        assert_eq!(
            policy.classify(&node_with_kind("code.Block")),
            Eligibility::Ineligible(IneligibleReason::AnonymousBlock)
        );
        assert_eq!(
            policy.classify(&node_with_kind("code.AnonymousBlock")),
            Eligibility::Ineligible(IneligibleReason::AnonymousBlock)
        );
    }

    #[test]
    fn external_stubs_are_ineligible() {
        let policy = DefaultEligibilityPolicy;
        assert_eq!(
            policy.classify(&node_with_kind("code.ExternalStub")),
            Eligibility::Ineligible(IneligibleReason::ExternalStub)
        );
    }

    #[test]
    fn import_target_stubs_are_ineligible() {
        // R5: an `imports` dep resolves to a synthetic `code.ImportTarget`
        // stub (name-only, no body) — it must classify ineligible so it
        // counts satisfied and never deadlocks the widened ready frontier.
        let policy = DefaultEligibilityPolicy;
        assert_eq!(
            policy.classify(&node_with_kind("code.ImportTarget")),
            Eligibility::Ineligible(IneligibleReason::ExternalStub)
        );
    }

    #[test]
    fn every_tier2_kind_is_ineligible_analysis_substrate() {
        // §1.2.4.4: the whole frozen tier-2 set classifies Ineligible with the
        // distinct AnalysisSubstrate reason — never AnonymousBlock/ExternalStub.
        let policy = DefaultEligibilityPolicy;
        for subtype in TIER2_ANALYSIS_SUBSTRATE_SUBTYPES {
            let kind = format!("code.{subtype}");
            assert_eq!(
                policy.classify(&node_with_kind(&kind)),
                Eligibility::Ineligible(IneligibleReason::AnalysisSubstrate),
                "tier-2 kind {kind} must be Ineligible(AnalysisSubstrate)"
            );
        }
    }

    #[test]
    fn tier2_substrate_counts_satisfied_but_is_not_summarizable() {
        // The dual property that keeps parents from deadlocking: a substrate
        // node is NOT a summary target, yet satisfies a parent's containment.
        let policy = DefaultEligibilityPolicy;
        let e = policy.classify(&node_with_kind("code.LockAcquire"));
        assert_eq!(
            e,
            Eligibility::Ineligible(IneligibleReason::AnalysisSubstrate)
        );
        assert_ne!(e, Eligibility::Summarizable);
        assert!(e.satisfies_containment());
    }

    #[test]
    fn tier1_decls_stay_summarizable_alongside_tier2() {
        // Regression guard: adding the tier-2 arm must not reclassify real
        // decls/doc sections — code.Function / doc.Section stay Summarizable.
        let policy = DefaultEligibilityPolicy;
        for kind in ["code.Function", "doc.Section"] {
            assert_eq!(
                policy.classify(&node_with_kind(kind)),
                Eligibility::Summarizable
            );
        }
    }

    /// DL-124: the EXACT bookkeeping kind is ineligible; near-miss kinds and
    /// legitimate contentless aggregates are NOT — one table, three classes.
    #[test]
    fn bookkeeping_is_exact_kind_only_and_contentless_roots_stay_summarizable() {
        let policy = DefaultEligibilityPolicy;
        let cases: [(&str, Eligibility, &str); 6] = [
            (
                SLOT_ANCHOR_KIND,
                Eligibility::Ineligible(IneligibleReason::Bookkeeping),
                "the exact anchor kind",
            ),
            (
                "registry.SlotAnchorX",
                Eligibility::Summarizable,
                "near miss: longer subtype, never a prefix glob",
            ),
            (
                "code.SlotAnchor",
                Eligibility::Summarizable,
                "near miss: same subtype, different domain",
            ),
            (
                "doc.Doc",
                Eligibility::Summarizable,
                "contentless doc root: the cascade's top half",
            ),
            (
                "doc.File",
                Eligibility::Summarizable,
                "contentless doc file",
            ),
            (
                "code.Package",
                Eligibility::Summarizable,
                "contentless code aggregate",
            ),
        ];
        for (kind, expect, why) in cases {
            assert_eq!(policy.classify(&node_with_kind(kind)), expect, "{why}");
        }
    }

    /// A malformed anchor carrying content/locator is STILL bookkeeping — the
    /// verdict is the row's role, never a payload sniff.
    #[test]
    fn bookkeeping_wins_over_content_and_locator() {
        let policy = DefaultEligibilityPolicy;
        let mut n = node_with_kind(SLOT_ANCHOR_KIND);
        n.content = Some("stray text".to_string());
        assert_eq!(
            policy.classify(&n),
            Eligibility::Ineligible(IneligibleReason::Bookkeeping)
        );
    }

    /// The wire/log tags are STABLE and unique — callers branch on them.
    #[test]
    fn ineligible_reason_tags_are_stable_and_unique() {
        let tagged = [
            (IneligibleReason::AnonymousBlock, "anonymous_block"),
            (IneligibleReason::ExternalStub, "external_stub"),
            (IneligibleReason::NoContent, "no_content"),
            (IneligibleReason::AnalysisSubstrate, "analysis_substrate"),
            (IneligibleReason::Bookkeeping, "bookkeeping"),
        ];
        for (reason, tag) in tagged {
            assert_eq!(reason.tag(), tag);
            assert_eq!(reason.to_string(), tag);
        }
        let unique: std::collections::HashSet<&str> = tagged.iter().map(|(_, tag)| *tag).collect();
        assert_eq!(unique.len(), tagged.len());
    }

    #[test]
    fn ineligible_and_summarizable_both_satisfy_containment() {
        assert!(Eligibility::Summarizable.satisfies_containment());
        assert!(Eligibility::Ineligible(IneligibleReason::AnonymousBlock).satisfies_containment());
    }

    #[test]
    fn locator_is_irrelevant_to_classification() {
        // Regression guard: classification is purely kind-based, so a node
        // with a full locator classifies identically to one without.
        let policy = DefaultEligibilityPolicy;
        let mut n = node_with_kind("code.Function");
        n.locator = Some(Locator {
            file_path: "src/lib.rs".into(),
            start_byte: 0,
            end_byte: 10,
            start_line: 1,
            start_col: 0,
            end_line: 1,
            end_col: 10,
            region_hash: HashHex::parse("ef46db3751d8e999").unwrap(),
            file_raw_hash: HashHex::parse("ea797be75ac87c05").unwrap(),
            file_norm_hash: HashHex::parse("eff696b098387009").unwrap(),
        });
        assert_eq!(policy.classify(&n), Eligibility::Summarizable);
    }
}
