//! `NodeCore`/`Node` — the graph's identity + content shapes, and the shared
//! `Validate` contract every writable graph-value type implements.
//!
//! `NodeCore` is the pure identity+locator shape consumed by identity-only
//! callers (e.g. `hylla-enrich`'s dep-leveling, which only needs `id`/`kind`,
//! not enrichment state); `Node` adds the version lineage and optional
//! enrichment predicates on top, so planning code can take `&[NodeCore]`
//! without the version lineage.
//!
//! [`Validate`] is the shared per-item validation contract every
//! `hylla-storage` `apply(ChangeSet)` write item implements
//! (`NodeCore`/`Node`, `Edge`, `BlobRef`). The storage `apply()` write path
//! achieves ChangeSet-level all-or-nothing semantics by validating every item
//! in the batch — via [`validate_all`] — BEFORE issuing a single write: if
//! any item fails validation, the whole batch is rejected and zero writes
//! happen, rather than a partial write landing mid-batch.

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;
use thiserror::Error;
use xxhash_rust::xxh64::xxh64;

use crate::ModelError;
use crate::artifact::ArtifactRef;
use crate::enrichment::Enrichment;
use crate::ids::{NodeId, NodeIdBuilder};
use crate::locator::{HashHex, Locator, LocatorError};
use crate::scope::{Scope, corpus_concept_namespace};
use crate::snapshot::SnapshotWindow;

/// Deterministic xxHash64 fingerprint of a node's CONTENT-defining fields — the
/// second CAS anchor a locator-less paper root has, keyed alongside
/// `snapshot_start` on the [`crate::ChangeSet`] `VeracityWrite` path.
///
/// WHY it exists: `snapshot_start` alone is NOT a sufficient CAS token for a
/// veracity write. A same-`snapshot_start` in-place re-apply (the idempotent /
/// crash wipe+redo path) mutates a paper root's content WITHOUT advancing the
/// snapshot, so a stale-read veracity CAS gated on `snapshot_start` only would
/// pass and clobber the concurrent re-ingest. A code node closes
/// this via its locator's `region_hash`; a paper root has no locator, so this
/// content fingerprint IS its region-hash analog (the GDD anchor idiom).
///
/// WHAT it covers: exactly the STRUCTURAL content a re-ingest rewrites — `kind`,
/// `name`, `content`, and (when present) the locator's stable primitives
/// (`file_path` + the region/file hashes + the node's own byte extent; `line`/
/// `col` excluded, see the locator block below). It
/// DELIBERATELY excludes `veracity` and `enrichment`: those are the grafted
/// weights (`apply_cas` carries the open row's values forward), so a legitimate
/// in-place enrichment/veracity submit at the same `snapshot_start` must NOT read
/// as content drift, and the veracity write itself changes `veracity` (folding
/// it in would make the CAS self-defeatingly always-mismatch).
///
/// Length-prefixed field framing (u64 LE len ‖ bytes) makes the byte stream
/// injective, so no two distinct field tuples collide by concatenation
/// (`"ab"+"c"` ≠ `"a"+"bc"`). Presence tags (`0`/`1`) keep `content: None`
/// distinct from `content: Some("")` and a located node distinct from a
/// locator-less one.
#[must_use]
pub fn content_fingerprint(
    kind: &str,
    name: &str,
    content: Option<&str>,
    locator: Option<&Locator>,
) -> HashHex {
    fn push(buf: &mut Vec<u8>, bytes: &[u8]) {
        buf.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        buf.extend_from_slice(bytes);
    }

    let mut buf: Vec<u8> = Vec::new();
    push(&mut buf, kind.as_bytes());
    push(&mut buf, name.as_bytes());
    match content {
        Some(c) => {
            buf.push(1);
            push(&mut buf, c.as_bytes());
        }
        None => buf.push(0),
    }
    match locator {
        Some(l) => {
            buf.push(1);
            // `file_path` IS structural content: a re-ingest that relocates a
            // node to a new path rewrites it, so a same-`snapshot_start`
            // in-place move must read as content drift and reject a stale
            // VeracityWrite CAS — folding the path in is what makes it. `start_
            // line/col`/`end_line/col` are excluded as DERIVED/REDUNDANT, NOT as
            // upstream-edit-drift protection: they are a line-oriented presentation
            // of the SAME positions `start_byte`/`end_byte` already pin exactly, so
            // folding them in adds no discriminating power (two rows equal on the
            // byte extent are equal on line/col too). The anchor is NOT
            // upstream-edit-stable in any case — `file_raw_hash`/`file_norm_hash`
            // are ALREADY folded in, so any file change drifts the fingerprint
            // regardless; line/col would merely duplicate the byte extent, never
            // guard a drift.
            push(&mut buf, l.file_path.as_str().as_bytes());
            push(&mut buf, l.region_hash.as_str().as_bytes());
            push(&mut buf, l.file_raw_hash.as_str().as_bytes());
            push(&mut buf, l.file_norm_hash.as_str().as_bytes());
            buf.extend_from_slice(&l.start_byte.to_le_bytes());
            buf.extend_from_slice(&l.end_byte.to_le_bytes());
        }
        None => buf.push(0),
    }
    // xxh64 → exactly 16 lowercase-hex chars, the `HashHex` well-formedness
    // contract; the parse can never fail for a `{:016x}` u64 rendering.
    HashHex::parse(format!("{:016x}", xxh64(&buf, 0)))
        .expect("xxh64 renders as 16 lowercase-hex chars")
}

/// The EXACT `kind` of a locator-less, content-less bookkeeping row a stored
/// graph may still hold. No ingest writes one: an id is its path, so nothing
/// records an id across a rename. Readers keep refusing the kind so a stored
/// row never reaches embedding, enrichment or a view.
///
/// Public here because [`NodeCore::embedding_eligibility`] is the single
/// authority over embed-pass entry, and its bookkeeping arm matches this
/// kind EXACTLY — never a `registry.*` prefix glob, so a future real
/// `registry.*` content node is not silently excluded. Downstream filters keep
/// their own lists; this is the model-level spelling the embed/enrich gates
/// share.
pub const SLOT_ANCHOR_KIND: &str = "registry.SlotAnchor";

/// The EXACT `kind` `hylla-ingest`'s `builder::code::file_node` mints for a
/// walked source file: the per-file holder of the byte tiling, and the root of
/// the ordered piece edges whose offsets are file-relative.
///
/// OUTSIDE the `code.` namespace by construction: a code node is a language
/// unit, and no language calls a file one. The prefix is what
/// routes a node to a per-language parser-kind declaration, and no declaration
/// can speak for a node Hylla's own builder mints.
///
/// Public because that producer blanks `content` to `None` IFF the file's bytes
/// are not valid UTF-8, and the node is locator-less — so this kind is the ONLY
/// structural signal separating "a file whose bytes could not be decoded" from
/// "a genuinely contentless row". Without it
/// [`NodeCore::embedding_eligibility`] would report
/// [`EmbeddingIneligibleReason::NoContent`] for a file that HAS bytes.
pub const SOURCE_FILE_KIND: &str = "file.Source";

/// The kind prefix of every lock file node, `build.Lockfile.<tag>`.
///
/// Public because the lock file surface mints its kinds under it and
/// [`NodeCore::embedding_eligibility`] refuses every one of them: the developer
/// ruled that a lock file is never enriched, with no embedding and no summary,
/// only graph navigation.
pub const LOCKFILE_KIND_PREFIX: &str = "build.Lockfile.";

/// The kind prefix of every locked package node, `deps.Package.<ecosystem>`.
pub const PACKAGE_KIND_PREFIX: &str = "deps.Package.";

/// The kind prefixes of the background kinds: the nodes a lock file stands
/// for, the lock file itself and each package it pins.
///
/// A background kind is a real node, always in the graph, that affects code;
/// default search and the default view do not put it in front, and naming its
/// kind brings it forward. The developer ruled that these stay in the graph so
/// the dependency chain can be walked: a search that names no kind leaves them
/// out, and no route summarizes them. A lock file is refused
/// content embedding by its kind; a package carries no content or locator, so
/// it has nothing to embed. One list, so the search and the enrichment rules
/// cannot drift apart.
pub const LOCK_GRAPH_KIND_PREFIXES: [&str; 2] = [LOCKFILE_KIND_PREFIX, PACKAGE_KIND_PREFIX];

/// Whether `kind` is a background kind: under one of [`LOCK_GRAPH_KIND_PREFIXES`].
#[must_use]
pub fn is_lock_graph_kind(kind: &str) -> bool {
    LOCK_GRAPH_KIND_PREFIXES
        .iter()
        .any(|prefix| kind.starts_with(prefix))
}

/// Whether a node may enter the structural-exit content-embedding pass.
///
/// Purely STRUCTURAL: derived from `kind`/`content`/`locator` alone — no model,
/// tokenizer, cap, or I/O. It answers "is there, in principle, content to
/// embed?", never "did the embed succeed?".
///
/// **Not `embedding_rejected`.** [`NodeCore::embedding_rejected`] is the
/// QUERYABLE half of the vector-OR-rejected XOR: the pass RAN
/// and refused an over-cap input. Structural ineligibility sits OUTSIDE that
/// XOR — an ineligible node gets neither a vector nor the flag, and B1R reports
/// the two populations SEPARATELY ("Contentless ineligible nodes
/// are reported separately and never masquerade as rejection").
///
/// Derives are ordinary typed equality/debug/copy only: this is a computed
/// verdict, never a persisted or wire-serialized contract.
///
/// Reachable today only as `hylla_model::node::…`: the crate-root re-export
/// (alongside [`SLOT_ANCHOR_KIND`]) is DEFERRED to B1R, which owns the first
/// cross-crate consumer and lands it with that call site. Do not add it here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbeddingEligibility {
    /// Content exists directly, or is resolvable from a non-empty locator range
    /// — the embed pass MUST attempt it.
    ///
    /// **Locator-eligible obliges the B1R caller to resolve the EXACT bytes at
    /// the locator's range**: for a `content: None` + located node — the
    /// mainline `doc.Section` shape (`hylla-ingest`'s `builder::doc`
    /// `section_node`), whose text stays in the source file instead of being
    /// duplicated on the node — `content` ALONE IS INSUFFICIENT embed input.
    /// Embedding `name`/`kind` in its place would persist a fabricated vector.
    ///
    /// **When those bytes are not valid UTF-8**, B1R MUST emit a TYPED, REPORTED
    /// per-item outcome for that node (the index-preserving per-item
    /// result shape, siblings unaffected) — NEVER `String::from_utf8_lossy`
    /// (a silently degraded vector over replacement characters) and NEVER
    /// `name`/`kind` substitution. Structural eligibility says only that bytes
    /// exist to resolve; it makes no decodability promise.
    Eligible,
    /// Nothing embeddable exists; see the typed reason.
    Ineligible(EmbeddingIneligibleReason),
}

/// Why a node is structurally ineligible for content embedding.
///
/// Typed (never a bool/string) so B1R's run report counts the populations
/// distinctly: bookkeeping rows are EXPECTED noise, whereas a `NoContent` real
/// node is a legitimately contentless structural/stub or document-root row.
///
/// `NoContent` says NOTHING about summarizability: that is a SEPARATE
/// `hylla-enrich` `EligibilityPolicy` decision over `kind`, and the two verdicts
/// genuinely diverge — a `code.ImportTarget` stub is `NoContent` here AND
/// enrichment-INELIGIBLE (`ExternalStub`), whereas a `doc.Doc` root is
/// `NoContent` here yet enrichment-`Summarizable`. Never infer one from the
/// other. Derives follow [`EmbeddingEligibility`]'s computed-verdict rationale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbeddingIneligibleReason {
    /// Exactly [`SLOT_ANCHOR_KIND`] — a slug-slot shadow row, never a semantic
    /// unit. Wins over EVERY other signal, including a malformed
    /// anchor that somehow carries content and/or a locator: such a row's vector
    /// would pollute similarity search regardless of its payload.
    Bookkeeping,
    /// No embeddable text: `content` is `Some` but empty/whitespace-only, or
    /// `content` is `None` with no locator, or with a locator whose byte range
    /// is empty/degenerate (`start_byte >= end_byte`) so resolving it would
    /// yield zero bytes.
    NoContent,
    /// A [`SOURCE_FILE_KIND`] row whose producer blanked `content` because the
    /// file's bytes are not valid UTF-8. The file HAS bytes, so `NoContent`
    /// would be a confident falsehood; the omission is a decode failure and is
    /// reported as one.
    NonUtf8Source,
    /// A lock file, by its kind (`LOCKFILE_KIND_PREFIX`): read as a package
    /// graph, never embedded however much text it holds. Like `Bookkeeping`,
    /// it wins over content and locator.
    LockFile,
    /// The node's language declares its parser kind a container or graph-only,
    /// so its raw content never becomes a content vector however much text it
    /// holds. Decided by the per-language declaration, never by
    /// [`NodeCore::embedding_eligibility`], which reads structure alone.
    DeclaredNotUnit,
}

/// The per-item validation contract for anything a `ChangeSet` can carry.
///
/// An associated `Error` type (rather than one shared error enum) keeps each
/// value type's error variants local to the type that can produce them —
/// `hylla-storage` composes these into its own batch-level error when it
/// implements the actual `apply()` all-or-nothing gate.
pub trait Validate {
    /// The typed error this value type's validation can fail with.
    type Error: std::error::Error;

    /// Checks internal consistency, returning the first violation found.
    fn validate(&self) -> Result<(), Self::Error>;
}

/// Validates every item in a homogeneous batch, stopping at the first
/// failure.
///
/// This is the reusable "ChangeSet-level all-or-nothing" building block: a
/// caller (the storage `apply()` write path) runs this over `ChangeSet.nodes`
/// and again over `ChangeSet.edges` BEFORE performing any write. Because
/// validation never mutates storage, a failure here guarantees zero writes
/// happened for the whole batch — there is no partial-write window to close.
pub fn validate_all<'a, T, I>(items: I) -> Result<(), T::Error>
where
    T: Validate + 'a,
    I: IntoIterator<Item = &'a T>,
{
    for item in items {
        item.validate()?;
    }
    Ok(())
}

/// Errors validating a [`NodeCore`] or [`Node`].
///
/// `Eq` is deliberately NOT derived: [`NodeError::VeracityOutOfRange`] carries
/// an `f32` (no total order/`Eq`), mirroring [`crate::edge::EdgeError`]'s
/// `ConfidenceOutOfRange`. `PartialEq` is enough for the crate's assertions.
#[derive(Debug, Error, PartialEq)]
pub enum NodeError {
    /// `kind` names the node's structural role (e.g. `code.Function`,
    /// `doc.Page`) and is required for every node. Carries the id so a
    /// batch-level failure points at the offending source, not just the rule.
    #[error("node {id} kind must not be empty")]
    EmptyKind {
        /// The offending node id.
        id: NodeId,
    },
    /// A human-readable display name is required (distinct from `id`, which
    /// is a path-shaped identifier, not a display string). Carries id and kind
    /// so a batch-level failure points at the builder that minted it.
    #[error("node {id} (kind {kind}) name must not be empty")]
    EmptyName {
        /// The offending node id.
        id: NodeId,
        /// The offending node's kind.
        kind: SmolStr,
    },
    /// Propagated from the node's optional [`Locator`], if present.
    #[error("node locator invalid: {0}")]
    InvalidLocator(#[from] LocatorError),
    /// AF8 (`docs/DEFERRED.md`): a node's `id` is INCOHERENT with its declared
    /// `scope` — an artifact-scoped node whose id is not built under that
    /// artifact's `id@branch` prefix, or a corpus-scoped node whose id is not
    /// built under the [`corpus_concept_namespace`] prefix. The exact
    /// buggy-writer class: a mint that put a concept under a per-artifact scope
    /// (or vice versa) would silently write an unreachable row. `expected_prefix`
    /// names the prefix the id had to match (be equal to, or start with
    /// `prefix + "/"`). NODES only — edges legitimately cross scopes (an
    /// `expresses` edge is artifact-scoped with a corpus `to`), so this check
    /// does NOT exist on [`crate::Edge`].
    #[error(
        "node id {id} incoherent with scope: id must be `{expected_prefix}` or under `{expected_prefix}/`"
    )]
    IdScopeMismatch {
        /// The offending node id.
        id: NodeId,
        /// The `id@branch` (artifact) or `__corpus__@concepts` (corpus) prefix
        /// the id was required to be, or sit under.
        expected_prefix: String,
    },
    /// Propagated from the node's [`SnapshotWindow`] — a negative
    /// `snapshot_start` or a non-forward closed window, caught at the write
    /// boundary (rides [`crate::ChangeSet::validate`]). See
    /// [`SnapshotWindow::validate`].
    #[error("node version window invalid: {0}")]
    InvalidWindow(#[from] ModelError),
    /// `veracity`, when present, is a durable external-fact weight defined on
    /// `[0.0, 1.0]` — mirrors [`crate::edge::EdgeError`]'s
    /// `ConfidenceOutOfRange`. `None` (no external fact) is always valid;
    /// out-of-band `Some` fails loud, never clamped. The interval itself is
    /// [`crate::Veracity`]'s, so this arm and [`crate::SearchHit`]'s field
    /// cannot come to disagree about it.
    #[error("node veracity must be within [0.0, 1.0], got {value}")]
    VeracityOutOfRange {
        /// The offending out-of-range value.
        value: f32,
    },
    /// The node's declared [`Scope::Artifact`] ref carries an empty
    /// `artifact_id` or `branch` — the struct-literal / serde bypass of
    /// [`crate::ArtifactRef::new`]'s guard. AF8 above checks only the RENDERED
    /// id prefix (`{artifact_id:"", branch:"main"}` renders `@main`), so an
    /// empty-field scope ref escaped until this variant carries the
    /// [`ArtifactRef::validate`](crate::ArtifactRef::validate) [`ModelError`].
    /// NOT `#[from] ModelError` — that impl is taken by [`Self::InvalidWindow`]
    /// (a distinct scope-vs-window failure), so this arm maps explicitly.
    #[error("node scope invalid: {0}")]
    InvalidScope(ModelError),
    /// A node of the plain-text route without its label, or a label no size
    /// could have cut at. Refused at the write boundary, so
    /// no path can store a size-cut node a reader takes for a structural one.
    #[error(
        "node {id} (kind {kind}) must carry the `plain-text` label with its splitter version and a non-zero size"
    )]
    MissingSplitLabel {
        /// The offending node id.
        id: NodeId,
        /// The offending node's kind.
        kind: SmolStr,
    },
}

/// The pure identity + locator shape shared by every consumer that only
/// needs to know "which node, what kind, where" without caring about
/// enrichment or version state (e.g. dependency-graph leveling).
// `Eq` intentionally NOT derived: the `veracity: Option<f32>` field has no
// total-order/`Eq` (mirrors `Edge`, which is `PartialEq`-only for the same
// reason). `PartialEq` covers every equality assertion in the crate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeCore {
    /// Stable hierarchical identifier.
    pub id: NodeId,
    /// Where this node lives: one artifact, or corpus-wide (concepts only).
    pub scope: Scope,
    /// Structural kind (e.g. `code.Function`, `doc.Section`).
    pub kind: SmolStr,
    /// Human-readable display name.
    pub name: SmolStr,
    /// Byte-range/hash locator bundle; `None` for non-byte-addressable
    /// content (PDF/EPUB pages, `Position == nil`).
    pub locator: Option<Locator>,
    /// Raw text a node carries directly. Presence is NOT "locator-less only" —
    /// the ACTUAL producer shapes (byte-verified) are:
    ///
    /// * **Locator-less + content**: PDF/EPUB page text (`hylla-ingest`
    ///   `builder::docload` `page_node`, `Some(text)` iff non-empty) and — since E6 (R6
    ///   closed) — a `concept.*` node's
    ///   grounded summary, whose durable home IS this field (a corpus concept
    ///   node is locator-less, so its summary has nowhere else to live).
    /// * **`file.Source`**: carries the WHOLE file source (`builder::code`
    ///   `file_node`, full conformance) so a skill/enrichment reader never
    ///   re-reads disk; `None` iff the file is not valid UTF-8.
    /// * **Declarations and tier-2 sites**: carry the EXACT source slice of
    ///   their locator's byte range (`builder::code` `decl_node`, tier-2 site
    ///   nodes) — located AND content-bearing, so `code.*` is emphatically NOT a
    ///   blanket `None`.
    /// * **`content: None` + locator**: the important case is `doc.Section`
    ///   (`builder::doc` `section_node`), whose text stays in the source file at
    ///   the locator's range; a reader MUST resolve those bytes (see
    ///   [`EmbeddingEligibility::Eligible`]).
    /// * **`content: None`, no locator**: bookkeeping/stub/root rows
    ///   ([`SLOT_ANCHOR_KIND`], `doc.File`, `doc.Doc`).
    ///
    /// [`Validate`] imposes NO presence rule on `content` — a concept node with
    /// `Some(summary)` and a `doc.Section` with `None` both validate; presence
    /// is a per-kind producer convention, not an invariant.
    pub content: Option<String>,
    /// Durable external-fact weight in `[0.0, 1.0]` (weighted-graph ruling
    /// 2026-07-12) — `veracity` ≠ `confidence` (provenance trust)
    /// ≠ `activation` (usage). `None` = NO external fact asserted, the ONLY
    /// truthful legacy value: writing `1.0` as a fabricated measurement is
    /// forbidden (OQ1). Flows through `apply()`; validated in `[0.0, 1.0]`
    /// fail-loud. `#[serde(default)]` keeps pre-veracity JSON (no field)
    /// deserializing to `None`.
    #[serde(default)]
    pub veracity: Option<f32>,
    /// `true` when the structural-exit embed pass REJECTED this node's content
    /// as over-cap (per-model `max_input_tokens` guard) so no
    /// vector was written — the QUERYABLE half of the invariant
    /// (every node has a vector OR a queryable rejected flag). `false` = the
    /// truthful legacy/default (embedded, or not yet embed-attempted); a
    /// re-embed that later succeeds flips it back. `#[serde(default)]` keeps
    /// pre-flag JSON (no field) deserializing to `false`, never a silent `true`.
    #[serde(default)]
    pub embedding_rejected: bool,
    /// Calls this node makes to things the graph does not hold — the standard
    /// library, an uningested dependency — as their language server named them.
    /// An absent dependency is data on the node that depends on it, never a
    /// node of its own, so the edge can be made once the dependency is
    /// ingested. Sorted and distinct.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub external_calls: Vec<ExternalCall>,
    /// How this node's bytes were cut when no parser shaped them: set on
    /// every node of the opt-in plain-text route, `None` on
    /// every node a parser or a declared file rule built. A reader, a ranker
    /// or a reviewer can then tell a size-cut piece from a structural one
    /// without parsing its kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_label: Option<SplitLabel>,
    /// `true` when a declared structural-only ingest wrote this node: its
    /// content has NO embedding, so vector search cannot reach it, and ingest
    /// wrote NO summary for it. `false` for every node an embedding ingest
    /// wrote. A reader must never treat a labelled node as searchable by
    /// meaning.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub structural_only: bool,
}

/// The label a size-cut node carries: which splitter cut it,
/// that splitter's version, and the declared size it cut at.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SplitLabel {
    /// The route's label, e.g. [`PLAIN_TEXT_LABEL`].
    pub label: SmolStr,
    /// The version of the splitting rule that made the cut.
    pub splitter_version: u32,
    /// The declared split size, in characters.
    pub size_chars: u64,
}

/// The label of the opt-in plain-text route.
pub const PLAIN_TEXT_LABEL: &str = "plain-text";

/// One call to a declaration outside the graph, as a language server's call
/// hierarchy reported it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ExternalCall {
    /// The callee's name.
    pub name: String,
    /// The server's description of the callee, often its signature; empty
    /// when the server gave none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// Where the callee is declared: root-relative when inside the ingested
    /// tree, otherwise as the server reported it, which is what carries the
    /// dependency's package and version.
    pub path: String,
    /// Zero-based line of the callee's name.
    pub line: u32,
    /// Zero-based UTF-16 character of the callee's name.
    pub character: u32,
}

/// FIELD-GROWTH CONTRACT (how to add a `NodeCore` field cheaply).
///
/// `NodeCore` grows over time (`veracity` then `embedding_rejected` landed
/// post-MVP). Rust has NO defaulted-fields-in-literals, so a naive add breaks
/// every exhaustive `NodeCore { .. }` literal in the workspace (~120 across ~58
/// files). This [`Default`] impl is the escape hatch that keeps growth
/// non-breaking on the wire + construction paths:
///
/// 1. Give the new field `#[serde(default)]` on the struct — pre-field JSON then
///    deserializes with ZERO call-site edits (see `veracity` above, and the
///    `veracity_none_is_the_default_serde_shape` test).
/// 2. Extend THIS impl with the new field's zero value (`None`/`false`/`0`) so
///    `NodeCore { ..Default::default() }` covers it automatically.
/// 3. Any construction site written as `NodeCore { a, b, ..Default::default() }`
///    needs NO edit; only EXHAUSTIVE literals (every field named, no spread)
///    must add `field: <val>,` — a purely mechanical one-line sweep.
///
/// So the cost of the NEXT field = (exhaustive literals that don't spread), not
/// "58 files". Migrating hot literals to the `..Default::default()` idiom (this
/// crate's own test literals shown below; the rest = follow-up sweep) shrinks
/// that set further.
///
/// **Base is deliberately an INVALID node, on EVERY identity axis (fail-loud >
/// silent identity coercion).** `kind`/`name` default EMPTY, AND `id` defaults to
/// the reserved [`af8_incoherent_default_id`] sentinel — coherent with NO real
/// [`Scope`] (not the default [`Scope::Corpus`], not any artifact scope). So a
/// spread that forgets identity — e.g. `NodeCore { kind, name, ..Default::default() }`
/// (the exact `..Default::default()` promotion mistake) — FAILS
/// [`Validate::validate`] loud ([`NodeError::IdScopeMismatch`], or `EmptyKind`
/// first for the bare default), NEVER validates with a shared placeholder id that
/// the identity-triple upsert in `apply()` would then silently overwrite a real
/// row with. A valid node REQUIRES the caller to supply a real `id` (+ `kind`/
/// `name`); the default only ever fills the non-identity tail (`locator`/`content`
/// /`veracity`/future fields).
impl Default for NodeCore {
    fn default() -> Self {
        Self {
            // Reserved AF8-INCOHERENT placeholder id: a spread caller MUST
            // overwrite it, else `validate()` rejects loud. `NodeId` has no
            // public empty ctor from this module, so the one in-crate builder
            // mints it under the sentinel namespace.
            id: af8_incoherent_default_id(),
            scope: Scope::Corpus,
            kind: SmolStr::default(),
            name: SmolStr::default(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        }
    }
}

/// The reserved, non-production placeholder [`NodeId`] the [`Default`] base mints.
///
/// WHY it is INCOHERENT by construction: AF8 (see [`Validate::validate`]) requires
/// a node's id to equal, or sit under, its scope's prefix — `__corpus__@concepts`
/// for [`Scope::Corpus`], `artifact_id@branch` for an artifact scope. This id sits
/// under NEITHER (its own `__af8_incoherent__@default` namespace shares no prefix
/// with the corpus sentinel, and no real ingest ever names an artifact
/// `__af8_incoherent__`). So `NodeCore::default()`'s id coheres with the default
/// `Scope::Corpus` FALSE — any node that keeps this id (a spread that forgot to set
/// a real `id`) fails validation loud instead of inheriting a shared, real-looking
/// identity. NOT a namespace any production node is minted under.
fn af8_incoherent_default_id() -> NodeId {
    // `.expect`: static, non-empty (artifact_id, branch) — infallible.
    let ns = ArtifactRef::new("__af8_incoherent__", "default")
        .expect("static non-empty ArtifactRef segments");
    NodeIdBuilder::new(&ns).segment("__unset__").build()
}

impl NodeCore {
    /// This node's [`content_fingerprint`] — the `VeracityWrite` CAS
    /// content anchor. The caller-side counterpart to the gate's
    /// row-derived hash: a retraction-pipeline writer reads a paper root, calls
    /// this on what it read, and passes the result as its CAS expectation so a
    /// concurrent same-`snapshot_start` content mutation is caught, never
    /// clobbered.
    #[must_use]
    pub fn content_fingerprint(&self) -> HashHex {
        content_fingerprint(
            &self.kind,
            &self.name,
            self.content.as_deref(),
            self.locator.as_ref(),
        )
    }

    /// This node's structural [`EmbeddingEligibility`] for the
    /// content-embedding pass — PURE (no I/O, no model, no mutation).
    ///
    /// Precedence, in order (each arm shadows the ones below):
    ///
    /// 1. `kind ==` [`SLOT_ANCHOR_KIND`], by exact full-kind equality and never
    ///    a prefix match ⇒ `Ineligible(Bookkeeping)` ALWAYS, even for a
    ///    malformed anchor carrying content and/or a locator.
    /// 2. `kind` under [`LOCKFILE_KIND_PREFIX`] ⇒ `Ineligible(LockFile)`
    ///    ALWAYS: a lock file's whole-file locator never reaches the provider.
    /// 3. `content: Some(non-whitespace)` ⇒ `Eligible`.
    /// 4. `content: Some(empty | whitespace-only)` ⇒ `Ineligible(NoContent)`
    ///    EVEN IF a locator exists: `Some("")` explicitly asserts the node's own
    ///    text IS empty, so falling through to the locator would embed bytes the
    ///    node declared it does not carry.
    /// 5. `content: None` + locator with `start_byte < end_byte` ⇒ `Eligible`
    ///    (the mainline `doc.Section` shape); no locator, or an
    ///    empty/degenerate range ⇒ `Ineligible(NoContent)` — EXCEPT for
    ///    [`SOURCE_FILE_KIND`], whose producer blanks `content` only on a UTF-8
    ///    decode failure ⇒ `Ineligible(NonUtf8Source)`.
    ///
    /// **Caller obligations (B1R).** Arm-5 `Eligible` REQUIRES resolving the
    /// EXACT locator-range bytes as embed input; `name`/`kind` substitution
    /// would persist a fabricated vector, and non-UTF-8 bytes there MUST yield a
    /// typed reported per-item outcome, never `from_utf8_lossy` (see
    /// [`EmbeddingEligibility::Eligible`]). `Ineligible` is NOT
    /// [`NodeCore::embedding_rejected`] — this method never touches that flag,
    /// structural ineligibility lies OUTSIDE the vector-or-rejected XOR, and
    /// ineligible nodes are reported as their own counted population.
    #[must_use]
    pub fn embedding_eligibility(&self) -> EmbeddingEligibility {
        use EmbeddingEligibility::{Eligible, Ineligible};
        use EmbeddingIneligibleReason::{Bookkeeping, LockFile, NoContent, NonUtf8Source};

        if self.kind == SLOT_ANCHOR_KIND {
            return Ineligible(Bookkeeping);
        }
        if self.kind.starts_with(LOCKFILE_KIND_PREFIX) {
            return Ineligible(LockFile);
        }
        match self.content.as_deref() {
            Some(c) if !c.trim().is_empty() => Eligible,
            Some(_) => Ineligible(NoContent),
            None => match &self.locator {
                Some(l) if l.start_byte < l.end_byte => Eligible,
                _ if self.kind == SOURCE_FILE_KIND => Ineligible(NonUtf8Source),
                _ => Ineligible(NoContent),
            },
        }
    }
}

impl Validate for NodeCore {
    type Error = NodeError;

    fn validate(&self) -> Result<(), NodeError> {
        if self.kind.is_empty() {
            return Err(NodeError::EmptyKind {
                id: self.id.clone(),
            });
        }
        if self.name.is_empty() {
            return Err(NodeError::EmptyName {
                id: self.id.clone(),
                kind: self.kind.clone(),
            });
        }
        // Scope-ref non-emptiness PRECEDES the AF8 prefix check below: AF8
        // renders `expected_prefix` FROM this scope, and an empty-field
        // `ArtifactRef` (pub fields / serde bypass `ArtifactRef::new`) renders a
        // degenerate `@branch` prefix an id can still sit coherently under —
        // masking the bad scope. Validate the ref first so the write path fails
        // loud on the real fault, not a spurious (or absent) AF8 mismatch.
        if let Scope::Artifact(a) = &self.scope {
            a.validate().map_err(NodeError::InvalidScope)?;
        }
        if let Some(locator) = &self.locator {
            locator.validate()?;
        }
        if let Some(v) = self.veracity {
            crate::Veracity::new(v).map_err(|refused| NodeError::VeracityOutOfRange {
                value: refused.value,
            })?;
        }
        // The plain-text namespace is the route's own, so its kind alone says
        // the label is owed; a label anywhere must name a real cut.
        let owes_label = self
            .kind
            .strip_prefix(PLAIN_TEXT_LABEL)
            .is_some_and(|rest| rest.starts_with('.'));
        let label_ok = match &self.split_label {
            Some(label) => {
                !label.label.is_empty()
                    && label.size_chars > 0
                    && (!owes_label || label.label == PLAIN_TEXT_LABEL)
            }
            None => !owes_label,
        };
        if !label_ok {
            return Err(NodeError::MissingSplitLabel {
                id: self.id.clone(),
                kind: self.kind.clone(),
            });
        }
        // AF8 id↔scope coherence (NODES only): the id must EQUAL the scope's
        // prefix or sit strictly UNDER it. The `/` boundary is load-bearing —
        // `…@main` (prefix) must NOT match id `…@mainline/x`, so a bare
        // `starts_with(prefix)` is wrong; require the remainder to be empty or
        // begin with `/`. Artifact scope ⇒ `id@branch` prefix; corpus scope ⇒
        // the [`corpus_concept_namespace`] prefix (the one concept-id
        // constructor). NOTE the prefix string is NOT injective across the
        // (artifact_id, branch) split: the `@` separator is not escaped, so
        // `("a@b","c")` and `("a","b@c")` BOTH render `a@b@c` — this verifies
        // declared-scope CONSISTENCY, not global id uniqueness, which is all the
        // buggy-writer class needs.
        let expected_prefix = match &self.scope {
            Scope::Artifact(a) => a.to_string(),
            Scope::Corpus => corpus_concept_namespace().to_string(),
        };
        let coherent = self
            .id
            .as_str()
            .strip_prefix(&expected_prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
        if !coherent {
            return Err(NodeError::IdScopeMismatch {
                id: self.id.clone(),
                expected_prefix,
            });
        }
        Ok(())
    }
}

/// A full graph node: identity/locator plus version lineage and (once
/// enriched) the flat enrichment predicates.
// `Eq` intentionally NOT derived: the `veracity: Option<f32>` field has no
// total-order/`Eq` (mirrors `Edge`, which is `PartialEq`-only for the same
// reason). `PartialEq` covers every equality assertion in the crate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    /// Identity, kind, and locator.
    pub core: NodeCore,
    /// The `(snapshot_start, snapshot_end)` lineage window this row is valid
    /// for.
    pub version: SnapshotWindow,
    /// Enrichment state, once the bottom-up summary pipeline has reached
    /// this node; `None` before enrichment (or forever, for a node that is
    /// itself content only, never a summary target).
    pub enrichment: Option<Enrichment>,
    /// The node's place among its container's pieces: the same number as the
    /// span ordinal of the `contains` edge into it. `None` for a node no
    /// spanned `contains` edge reaches (a file, a tier-2 site, a node built
    /// with no locator). Kept out of [`NodeCore::content_fingerprint`]: a
    /// place is not content. Nothing stores it yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<u32>,
}

impl Validate for Node {
    type Error = NodeError;

    fn validate(&self) -> Result<(), NodeError> {
        self.core.validate()?;
        // Window validity (negative start / non-forward close) rides here so a
        // struct-literal/serde-built Node cannot land an invalid window through
        // ChangeSet::validate. ModelError → NodeError::InvalidWindow via `#[from]`.
        self.version.validate()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::artifact::ArtifactRef;
    use crate::ids::NodeIdBuilder;
    use crate::locator::HashHex;

    fn locator() -> Locator {
        Locator {
            file_path: Utf8PathBuf::from("src/lib.rs"),
            start_byte: 0,
            end_byte: 10,
            start_line: 1,
            start_col: 0,
            end_line: 1,
            end_col: 10,
            region_hash: HashHex::parse("ef46db3751d8e999").unwrap(),
            file_raw_hash: HashHex::parse("ea797be75ac87c05").unwrap(),
            file_norm_hash: HashHex::parse("eff696b098387009").unwrap(),
        }
    }

    fn node_core() -> NodeCore {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        NodeCore {
            id: NodeIdBuilder::new(&artifact).segment("lib.rs").build(),
            scope: Scope::Artifact(artifact),
            kind: SmolStr::from("code.Function"),
            name: SmolStr::from("do_thing"),
            locator: Some(locator()),
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        }
    }

    #[test]
    fn well_formed_node_core_validates() {
        assert!(node_core().validate().is_ok());
    }

    /// A plain-text node owes its label, and any label must name a real cut;
    /// a node of any other kind carries none or a valid one.
    #[test]
    fn a_plain_text_node_without_its_label_is_refused() {
        let label = SplitLabel {
            label: PLAIN_TEXT_LABEL.into(),
            splitter_version: 1,
            size_chars: 40,
        };
        for kind in ["plain-text.File", "plain-text.Chunk"] {
            let mut n = node_core();
            n.kind = kind.into();
            assert_eq!(
                n.validate().unwrap_err(),
                NodeError::MissingSplitLabel {
                    id: n.id.clone(),
                    kind: n.kind.clone(),
                },
                "{kind} with no label"
            );
            n.split_label = Some(SplitLabel {
                label: "other".into(),
                ..label.clone()
            });
            assert!(n.validate().is_err(), "{kind} with a foreign label");
            n.split_label = Some(label.clone());
            n.validate().expect("a labelled plain-text node validates");
        }

        let mut n = node_core();
        n.kind = "plain-textual.Thing".into();
        n.validate()
            .expect("only the `plain-text.` namespace owes the label");
        n.split_label = Some(SplitLabel {
            size_chars: 0,
            ..label
        });
        assert!(n.validate().is_err(), "a label no size could cut at");
    }

    #[test]
    fn content_fingerprint_is_deterministic_and_16_lowercase_hex() {
        let a = node_core().content_fingerprint();
        let b = node_core().content_fingerprint();
        assert_eq!(a, b, "same inputs must hash identically");
        assert_eq!(a.as_str().len(), 16, "xxh64 renders as 16 hex chars");
        assert!(
            a.as_str()
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()),
            "HashHex form is lowercase hex"
        );
    }

    #[test]
    fn content_fingerprint_tracks_content_but_ignores_veracity_and_enrichment() {
        let base = node_core();
        // veracity is a grafted weight, NOT content — must not perturb the hash.
        let mut veracity_only = base.clone();
        veracity_only.veracity = Some(0.7);
        assert_eq!(
            base.content_fingerprint(),
            veracity_only.content_fingerprint(),
            "veracity is excluded from the content anchor"
        );
        // Any real content change MUST move the hash (the anchor's point).
        let mut mutated = base.clone();
        mutated.content = Some("new body".into());
        assert_ne!(
            base.content_fingerprint(),
            mutated.content_fingerprint(),
            "a content mutation must change the fingerprint"
        );
        // None vs Some("") are distinct (presence tag), not conflated.
        let mut empty = base.clone();
        empty.content = Some(String::new());
        assert_ne!(
            base.content_fingerprint(),
            empty.content_fingerprint(),
            "content None must not collide with Some(\"\")"
        );
    }

    #[test]
    fn content_fingerprint_tracks_file_path_but_ignores_line_col() {
        let base = node_core();
        // A re-ingest that relocates the node to a new path REWRITES it,
        // so the path is structural content — moving it must change the anchor.
        let mut moved = base.clone();
        moved.locator.as_mut().unwrap().file_path = Utf8PathBuf::from("src/other.rs");
        assert_ne!(
            base.content_fingerprint(),
            moved.content_fingerprint(),
            "a file_path change must move the fingerprint"
        );
        // line/col are derived presentations that shift on an unrelated edit
        // ABOVE the node (byte extent unchanged) — they must NOT perturb the
        // anchor, or an upstream edit would spuriously reject a stale CAS.
        let mut shifted = base.clone();
        {
            let l = shifted.locator.as_mut().unwrap();
            l.start_line += 5;
            l.start_col += 2;
            l.end_line += 5;
            l.end_col += 2;
        }
        assert_eq!(
            base.content_fingerprint(),
            shifted.content_fingerprint(),
            "a line/col shift with an unchanged byte extent must not move the fingerprint"
        );
    }

    #[test]
    fn empty_kind_is_rejected() {
        let mut n = node_core();
        n.kind = SmolStr::default();
        assert_eq!(
            n.validate().unwrap_err(),
            NodeError::EmptyKind { id: n.id.clone() }
        );
    }

    #[test]
    fn empty_name_is_rejected() {
        let mut n = node_core();
        n.name = SmolStr::default();
        assert_eq!(
            n.validate().unwrap_err(),
            NodeError::EmptyName {
                id: n.id.clone(),
                kind: n.kind.clone(),
            }
        );
    }

    #[test]
    fn empty_name_error_names_the_offending_node_and_kind() {
        let mut n = node_core();
        n.name = SmolStr::default();
        let rendered = n.validate().unwrap_err().to_string();
        assert!(
            rendered.contains(n.id.as_str()),
            "error must name the node id, got: {rendered}"
        );
        assert!(
            rendered.contains(n.kind.as_str()),
            "error must name the node kind, got: {rendered}"
        );
    }

    #[test]
    fn empty_kind_error_names_the_offending_node() {
        let mut n = node_core();
        n.kind = SmolStr::default();
        let rendered = n.validate().unwrap_err().to_string();
        assert!(
            rendered.contains(n.id.as_str()),
            "error must name the node id, got: {rendered}"
        );
    }

    #[test]
    fn empty_scope_artifact_id_is_rejected_struct_literal() {
        // The previously-FALSE shape: a `pub`-field `ArtifactRef` with empty
        // `artifact_id`, whose rendered `@main` prefix an id `@main/lib.rs` still
        // sits coherently under — AF8-invisible, caught by the scope guard.
        let mut n = node_core();
        let bad_ref = ArtifactRef {
            artifact_id: SmolStr::default(),
            branch: SmolStr::from("main"),
        };
        n.scope = Scope::Artifact(bad_ref.clone());
        // Id built from the SAME degenerate ref → `@main/lib.rs`, coherent with
        // the `@main` prefix (`/lib.rs` remainder begins with `/`), so AF8 would
        // PASS — proving the scope guard, not AF8, is what rejects this shape.
        n.id = NodeIdBuilder::new(&bad_ref).segment("lib.rs").build();
        assert_eq!(
            n.validate().unwrap_err(),
            NodeError::InvalidScope(ModelError::EmptyArtifactId)
        );
    }

    #[test]
    fn empty_scope_branch_is_rejected_struct_literal() {
        let mut n = node_core();
        n.scope = Scope::Artifact(ArtifactRef {
            artifact_id: SmolStr::from("github.com/me/foo"),
            branch: SmolStr::default(),
        });
        assert_eq!(
            n.validate().unwrap_err(),
            NodeError::InvalidScope(ModelError::EmptyBranch)
        );
    }

    #[test]
    fn empty_scope_from_serde_is_rejected() {
        // The serde-deserialize `new`-bypass: a NodeCore whose scope ref has an
        // empty branch parses fine, then fails loud at the write-path guard.
        let core: NodeCore = serde_json::from_str(
            r#"{"id":"@main/lib.rs","scope":{"Artifact":{"artifact_id":"a","branch":""}},"kind":"code.Function","name":"do_thing","locator":null,"content":null}"#,
        )
        .expect("parses");
        assert_eq!(
            core.validate().unwrap_err(),
            NodeError::InvalidScope(ModelError::EmptyBranch)
        );
    }

    #[test]
    fn invalid_locator_propagates_as_node_error() {
        let mut n = node_core();
        let mut bad_locator = locator();
        bad_locator.end_byte = 0; // inverted vs start_byte=0..10
        bad_locator.start_byte = 10;
        n.locator = Some(bad_locator);
        assert!(matches!(
            n.validate().unwrap_err(),
            NodeError::InvalidLocator(_)
        ));
    }

    #[test]
    fn veracity_none_is_valid_and_is_the_default_serde_shape() {
        let mut n = node_core();
        n.veracity = None;
        assert!(n.validate().is_ok());
        // Pre-veracity JSON (field absent) must deserialize to None via serde
        // default. Derive the legacy shape by removing the field from the
        // parsed object (field-order independent) rather than string-replacing
        // a specific serialization or hardcoding NodeId/Scope wire shape.
        let mut value = serde_json::to_value(&n).expect("serialize");
        value
            .as_object_mut()
            .expect("node serializes to a JSON object")
            .remove("veracity")
            .expect("current serialization carries the veracity field");
        assert!(
            value.get("veracity").is_none(),
            "legacy JSON omits the field"
        );
        let back: NodeCore = serde_json::from_value(value).expect("legacy JSON without veracity");
        assert_eq!(back.veracity, None);
    }

    /// No external call serializes as no field, so every node written before
    /// the field keeps its wire bytes; calls round-trip exactly.
    #[test]
    fn external_calls_are_absent_when_empty_and_round_trip_when_present() {
        let mut n = node_core();
        let value = serde_json::to_value(&n).expect("serialize");
        assert!(value.get("external_calls").is_none(), "{value}");
        let back: NodeCore = serde_json::from_value(value).expect("legacy JSON");
        assert!(back.external_calls.is_empty());

        n.external_calls = vec![ExternalCall {
            name: "trim".into(),
            detail: "pub fn trim(&self) -> &str".into(),
            path: "/toolchain/library/core/src/str/mod.rs".into(),
            line: 2105,
            character: 11,
        }];
        let back: NodeCore =
            serde_json::from_value(serde_json::to_value(&n).expect("serialize")).expect("parse");
        assert_eq!(back, n);
    }

    #[test]
    fn veracity_boundary_values_are_accepted() {
        let mut n = node_core();
        n.veracity = Some(0.0);
        assert!(n.validate().is_ok());
        n.veracity = Some(1.0);
        assert!(n.validate().is_ok());
    }

    #[test]
    fn veracity_above_one_is_rejected() {
        let mut n = node_core();
        n.veracity = Some(1.5);
        assert_eq!(
            n.validate().unwrap_err(),
            NodeError::VeracityOutOfRange { value: 1.5 }
        );
    }

    #[test]
    fn veracity_below_zero_is_rejected() {
        let mut n = node_core();
        n.veracity = Some(-0.1);
        assert_eq!(
            n.validate().unwrap_err(),
            NodeError::VeracityOutOfRange { value: -0.1 }
        );
    }

    #[test]
    fn node_without_locator_is_still_valid() {
        let mut n = node_core();
        n.locator = None;
        assert!(n.validate().is_ok());
    }

    #[test]
    fn node_validate_delegates_to_core() {
        let node = Node {
            core: node_core(),
            version: SnapshotWindow::open(crate::snapshot::Snapshot::new(1)),
            enrichment: None,
            position: None,
        };
        assert!(node.validate().is_ok());

        let mut invalid_core = node_core();
        invalid_core.kind = SmolStr::default();
        let id = invalid_core.id.clone();
        let node = Node {
            core: invalid_core,
            version: SnapshotWindow::open(crate::snapshot::Snapshot::new(1)),
            enrichment: None,
            position: None,
        };
        assert_eq!(node.validate().unwrap_err(), NodeError::EmptyKind { id });
    }

    #[test]
    fn validate_all_stops_at_first_invalid_item_and_writes_nothing() {
        let good = node_core();
        let mut bad = node_core();
        bad.name = SmolStr::default();
        let expected = NodeError::EmptyName {
            id: bad.id.clone(),
            kind: bad.kind.clone(),
        };
        let items = [good, bad];

        // The point of this helper: a caller iterating to perform writes
        // must check this BEFORE writing anything, so a batch with any
        // invalid item yields zero writes.
        let err = validate_all(items.iter()).unwrap_err();
        assert_eq!(err, expected);
    }

    #[test]
    fn validate_all_passes_when_every_item_is_valid() {
        let items = [node_core(), node_core()];
        assert!(validate_all(items.iter()).is_ok());
    }

    // --- Default / field-growth contract (MOD1) ----------------------------

    #[test]
    fn default_node_core_has_expected_zero_values() {
        // Locks the field-growth contract's base: every field at its zero value.
        // A new field MUST extend the Default impl to keep `..Default::default()`
        // total — this assertion forces that (add-a-field-without-Default =
        // compile break here).
        let d = NodeCore::default();
        assert!(d.kind.is_empty(), "kind defaults empty");
        assert!(d.name.is_empty(), "name defaults empty");
        assert_eq!(d.locator, None, "locator defaults None");
        assert_eq!(d.content, None, "content defaults None");
        assert_eq!(d.veracity, None, "veracity defaults None");
        assert!(
            !d.embedding_rejected,
            "embedding_rejected defaults false (embedded/not-yet-attempted, never a silent reject)"
        );
        assert_eq!(d.scope, Scope::Corpus, "scope defaults corpus");
        assert_eq!(
            d.id,
            af8_incoherent_default_id(),
            "id defaults to the reserved AF8-incoherent sentinel, NOT a real namespace"
        );
        // The sentinel must NOT sit under the corpus-concept prefix — that
        // coherence is exactly what made a forgotten-id spread validate silently.
        assert!(
            !d.id
                .as_str()
                .starts_with(corpus_concept_namespace().to_string().as_str()),
            "default id must be incoherent with the default corpus scope"
        );
    }

    #[test]
    fn default_spread_that_forgets_id_fails_loud_not_silent() {
        // THE class MOD1 closes: `NodeCore { kind, name, ..Default::default() }`
        // (the `..Default::default()` promotion mistake — id/scope forgotten) must
        // NOT validate with a shared sentinel identity that `apply()`'s
        // identity-triple upsert would silently overwrite a real row with. It
        // fails loud on AF8 id↔scope coherence instead.
        let half = NodeCore {
            kind: SmolStr::from("code.Function"),
            name: SmolStr::from("do_thing"),
            ..Default::default()
        };
        assert_eq!(
            half.validate().unwrap_err(),
            NodeError::IdScopeMismatch {
                id: af8_incoherent_default_id(),
                expected_prefix: corpus_concept_namespace().to_string(),
            },
            "forgotten id must reject loud, never coerce to a shared identity"
        );
    }

    #[test]
    fn default_node_core_fails_validation_loud() {
        // Deliberate: the Default base is NOT a valid node (empty kind), so a
        // half-initialized value fails loud rather than silently writing a
        // placeholder. E4C-0 relies on Default only as a construction base.
        assert_eq!(
            NodeCore::default().validate().unwrap_err(),
            NodeError::EmptyKind {
                id: af8_incoherent_default_id()
            }
        );
    }

    #[test]
    fn default_spread_construction_matches_full_literal() {
        // Proves the idiom E4C-0's follow-up sweep migrates literals to: a
        // partial literal + `..Default::default()` is byte-identical to the full
        // exhaustive literal when the omitted fields equal their defaults. This
        // is what makes the NEXT field's add cost ~5 files, not 58.
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let id = NodeIdBuilder::new(&artifact).segment("lib.rs").build();
        let spread = NodeCore {
            id: id.clone(),
            scope: Scope::Artifact(artifact.clone()),
            kind: SmolStr::from("code.Function"),
            name: SmolStr::from("do_thing"),
            locator: Some(locator()),
            ..Default::default()
        };
        let full = NodeCore {
            id,
            scope: Scope::Artifact(artifact),
            kind: SmolStr::from("code.Function"),
            name: SmolStr::from("do_thing"),
            locator: Some(locator()),
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        };
        assert_eq!(spread, full, "spread must equal the exhaustive literal");
        assert!(spread.validate().is_ok(), "the spread-built node is valid");
    }

    /// The structural-only label is on the wire when set and
    /// absent otherwise, so JSON written before the field existed still reads
    /// as an unlabelled node and an embedded node's JSON does not change.
    #[test]
    fn structural_only_label_serializes_only_when_set() {
        let plain = node_core();
        let json = serde_json::to_string(&plain).unwrap();
        assert!(!json.contains("structural_only"), "{json}");
        assert_eq!(serde_json::from_str::<NodeCore>(&json).unwrap(), plain);

        let labelled = NodeCore {
            structural_only: true,
            ..node_core()
        };
        let json = serde_json::to_string(&labelled).unwrap();
        assert!(json.contains("\"structural_only\":true"), "{json}");
        assert_eq!(serde_json::from_str::<NodeCore>(&json).unwrap(), labelled);
    }

    // --- AF8 id↔scope coherence (D2) ---------------------------------------

    #[test]
    fn af8_artifact_scope_with_foreign_artifact_id_is_rejected() {
        // id built for artifact Y, scope declares artifact X — the buggy-writer
        // class. Previously validated Ok (no id↔scope check existed).
        let x = ArtifactRef::new("github.com/me/x", "main").unwrap();
        let y = ArtifactRef::new("github.com/me/y", "main").unwrap();
        let mut n = node_core();
        n.id = NodeIdBuilder::new(&y).segment("lib.rs").build();
        n.scope = Scope::Artifact(x.clone());
        assert_eq!(
            n.validate().unwrap_err(),
            NodeError::IdScopeMismatch {
                id: n.id.clone(),
                expected_prefix: x.to_string(),
            }
        );
    }

    #[test]
    fn af8_prefix_boundary_is_load_bearing() {
        // `…@main` scope must NOT accept an id under `…@mainline/…`: a bare
        // starts_with(prefix) would wrongly pass; the `/`-boundary guard rejects.
        let main = ArtifactRef::new("github.com/me/repo", "main").unwrap();
        let mainline = ArtifactRef::new("github.com/me/repo", "mainline").unwrap();
        let mut n = node_core();
        n.id = NodeIdBuilder::new(&mainline).segment("f").build(); // …@mainline/f
        n.scope = Scope::Artifact(main.clone());
        assert_eq!(
            n.validate().unwrap_err(),
            NodeError::IdScopeMismatch {
                id: n.id.clone(),
                expected_prefix: main.to_string(),
            }
        );
    }

    #[test]
    fn af8_artifact_id_equal_to_prefix_is_accepted() {
        // The artifact-root node (id == `id@branch`, no trailing segment) is
        // coherent: strip_prefix yields an empty remainder.
        let a = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let mut n = node_core();
        n.id = NodeIdBuilder::new(&a).build();
        n.scope = Scope::Artifact(a);
        assert!(n.validate().is_ok());
    }

    #[test]
    fn af8_corpus_scope_with_artifact_shaped_id_is_rejected() {
        // A corpus node whose id was built under an artifact prefix is incoherent.
        let a = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let mut n = node_core();
        n.id = NodeIdBuilder::new(&a).segment("concept").build();
        n.scope = Scope::Corpus;
        assert_eq!(
            n.validate().unwrap_err(),
            NodeError::IdScopeMismatch {
                id: n.id.clone(),
                expected_prefix: corpus_concept_namespace().to_string(),
            }
        );
    }

    #[test]
    fn af8_corpus_scope_with_corpus_namespace_id_is_accepted() {
        // The production concept-node shape: id under corpus_concept_namespace(),
        // scope Corpus.
        let mut n = node_core();
        n.id = NodeIdBuilder::new(&corpus_concept_namespace())
            .segment("binary-search")
            .build();
        n.scope = Scope::Corpus;
        n.locator = None; // concept nodes are locator-less
        assert!(n.validate().is_ok());
    }

    #[test]
    fn corpus_concept_node_with_summary_content_validates() {
        // E6: a concept node's grounded summary lives in `content`.
        // `validate` imposes NO content-presence rule, so the production shape
        // (corpus scope, corpus-namespace id, locator None, content Some) is Ok.
        let mut n = node_core();
        n.id = NodeIdBuilder::new(&corpus_concept_namespace())
            .segment("binary-search")
            .build();
        n.scope = Scope::Corpus;
        n.locator = None;
        n.content = Some("A search over sorted collections in O(log n).".to_string());
        assert!(n.validate().is_ok());
    }

    // --- Embedding eligibility (E4C-1B1E) -----------------------------------

    const ELIGIBLE: EmbeddingEligibility = EmbeddingEligibility::Eligible;
    const BOOKKEEPING: EmbeddingEligibility =
        EmbeddingEligibility::Ineligible(EmbeddingIneligibleReason::Bookkeeping);
    const NO_CONTENT: EmbeddingEligibility =
        EmbeddingEligibility::Ineligible(EmbeddingIneligibleReason::NoContent);

    /// A node with the exact (kind, content, locator byte range) shape under
    /// test; the range narrows the [`locator`] fixture.
    fn shaped(kind: &str, content: Option<&str>, range: Option<(u64, u64)>) -> NodeCore {
        let mut n = node_core();
        n.kind = SmolStr::from(kind);
        n.content = content.map(str::to_string);
        n.locator = range.map(|(start, end)| {
            let mut l = locator();
            l.start_byte = start;
            l.end_byte = end;
            l
        });
        n
    }

    #[test]
    fn slot_anchor_kind_is_the_exact_ingest_literal() {
        // Locks the spelling stored rows already carry; a drift here silently
        // re-admits every bookkeeping row written before it to the pass.
        assert_eq!(SLOT_ANCHOR_KIND, "registry.SlotAnchor");
    }

    #[test]
    fn embedding_eligibility_precedence_table() {
        // Rows: (kind, content, locator byte range, expected, why).
        // Arm 1 — the exact bookkeeping kind wins over EVERY other signal,
        //   including anchor rows that (wrongly) carry payload — but
        //   by EXACT full-kind equality, never a `registry.` glob, so a future
        //   real registry-family content node stays embeddable.
        // Arm 2/3 — Some(non-whitespace) embeds; Some(empty|whitespace) ASSERTS
        //   the node's own text is empty and must NOT fall through to the
        //   locator's bytes.
        // Arm 4 — the mainline `doc.Section` shape (text stays in the source
        //   file, B1R resolves the EXACT range); zero resolvable bytes or no
        //   locator leaves nothing to embed.
        type Case = (&'static str, Option<&'static str>, Option<(u64, u64)>);
        let cases: [(Case, EmbeddingEligibility, &str); 15] = [
            ((SLOT_ANCHOR_KIND, None, None), BOOKKEEPING, "plain anchor"),
            ((SLOT_ANCHOR_KIND, Some("x"), None), BOOKKEEPING, "+content"),
            ((SLOT_ANCHOR_KIND, None, Some((0, 10))), BOOKKEEPING, "+loc"),
            (
                (SLOT_ANCHOR_KIND, Some("x"), Some((0, 10))),
                BOOKKEEPING,
                "both",
            ),
            (
                ("registry.SlotAnchorX", Some("c"), None),
                ELIGIBLE,
                "longer",
            ),
            (("registry.Slot", Some("c"), None), ELIGIBLE, "shorter"),
            (("registry.", Some("c"), None), ELIGIBLE, "bare prefix"),
            (("Registry.SlotAnchor", Some("c"), None), ELIGIBLE, "case"),
            (
                ("concept.Concept", Some("sorted search"), None),
                ELIGIBLE,
                "content",
            ),
            (
                ("code.Function", Some(""), Some((0, 10))),
                NO_CONTENT,
                "empty+loc",
            ),
            (
                ("code.Function", Some(" \n\t"), Some((0, 10))),
                NO_CONTENT,
                "ws+loc",
            ),
            (
                ("code.Function", Some("   "), None),
                NO_CONTENT,
                "whitespace",
            ),
            (
                ("doc.Section", None, Some((0, 10))),
                ELIGIBLE,
                "located, no body",
            ),
            (
                ("doc.Section", None, Some((10, 10))),
                NO_CONTENT,
                "zero-length",
            ),
            (
                ("code.Function", None, None),
                NO_CONTENT,
                "nothing to embed",
            ),
        ];
        for ((kind, content, range), expected, why) in cases {
            let node = shaped(kind, content, range);
            assert_eq!(node.embedding_eligibility(), expected, "{why}");
        }
    }

    #[test]
    fn lock_file_kinds_are_never_embedded_table() {
        // Rows: (kind, content, locator byte range, expected, why). Every
        // `build.Lockfile.<tag>` is refused whatever it carries, by the
        // prefix with its dot; a package node carries no text, so it is
        // `NoContent`; a kind that only looks like a lock file keeps its
        // structural answer.
        const LOCK_FILE: EmbeddingEligibility =
            EmbeddingEligibility::Ineligible(EmbeddingIneligibleReason::LockFile);
        type Case = (&'static str, Option<&'static str>, Option<(u64, u64)>);
        let cases: [(Case, EmbeddingEligibility, &str); 9] = [
            (
                ("build.Lockfile.Cargo", None, Some((0, 10))),
                LOCK_FILE,
                "whole file",
            ),
            (
                ("build.Lockfile.Npm", None, Some((0, 10))),
                LOCK_FILE,
                "npm",
            ),
            (
                ("build.Lockfile.Bun", Some("x"), None),
                LOCK_FILE,
                "content",
            ),
            (
                ("build.Lockfile.Uv", Some("x"), Some((0, 10))),
                LOCK_FILE,
                "both",
            ),
            (("build.Lockfile.Pdm", None, None), LOCK_FILE, "nothing"),
            (("deps.Package.npm", None, None), NO_CONTENT, "package"),
            (("build.LockfileX", None, Some((0, 10))), ELIGIBLE, "no dot"),
            (("ci.Workflow", None, Some((0, 10))), ELIGIBLE, "other"),
            (
                ("Build.Lockfile.Cargo", None, Some((0, 10))),
                ELIGIBLE,
                "case",
            ),
        ];
        for ((kind, content, range), expected, why) in cases {
            let node = shaped(kind, content, range);
            assert_eq!(node.embedding_eligibility(), expected, "{why}");
        }
        assert_eq!(LOCKFILE_KIND_PREFIX, "build.Lockfile.");
    }

    #[test]
    fn lock_graph_kinds_are_the_lock_files_and_their_packages_table() {
        // The prefixes keep their dot, so a kind that only begins alike is not
        // swept in, and the match is case-exact like every kind.
        let cases = [
            ("build.Lockfile.Cargo", true),
            ("build.Lockfile.Yarn", true),
            ("deps.Package.cargo", true),
            ("deps.Package.npm", true),
            ("deps.Package", false),
            ("deps.PackageX.npm", false),
            ("deps.Finding", false),
            ("build.LockfileX", false),
            ("Deps.Package.npm", false),
            ("code.function_item", false),
        ];
        for (kind, expected) in cases {
            assert_eq!(is_lock_graph_kind(kind), expected, "{kind}");
        }
    }

    #[test]
    fn non_utf8_source_file_is_not_reported_as_no_content() {
        // The producer shape a non-UTF-8 file exits ingest with
        // (hylla-ingest `builder::code::file_node`: locator-less, `content: None`
        // IFF the bytes did not decode). The file HAS bytes, so `NoContent` is a
        // falsehood the receipt would carry.
        assert_eq!(SOURCE_FILE_KIND, "file.Source");
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let file = NodeCore {
            id: NodeIdBuilder::new(&artifact).segment("logo.bin.rs").build(),
            scope: Scope::Artifact(artifact),
            kind: SmolStr::from(SOURCE_FILE_KIND),
            name: SmolStr::from("logo.bin.rs"),
            ..Default::default()
        };
        assert!(file.validate().is_ok());
        assert_eq!(
            file.embedding_eligibility(),
            EmbeddingEligibility::Ineligible(EmbeddingIneligibleReason::NonUtf8Source)
        );
        assert_ne!(file.embedding_eligibility(), NO_CONTENT);
    }

    #[test]
    fn contentless_doc_doc_root_is_no_content_not_bookkeeping() {
        // The real document-root shape (`doc.Doc`: locator-less, content-less —
        // see hylla-ingest `builder::docload` `doc_node`). Ineligible for LACK
        // OF CONTENT, NOT bookkeeping: it stays a legitimate bottom-up
        // SUMMARIZABLE enrichment target, so B1R must never conflate the two
        // populations.
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let doc_root = NodeCore {
            id: NodeIdBuilder::new(&artifact).segment("paper.pdf").build(),
            scope: Scope::Artifact(artifact),
            kind: SmolStr::from("doc.Doc"),
            name: SmolStr::from("paper.pdf"),
            ..Default::default()
        };
        assert!(doc_root.validate().is_ok(), "the doc root is a valid node");
        assert_eq!(doc_root.embedding_eligibility(), NO_CONTENT);
    }

    #[test]
    fn eligibility_never_touches_embedding_rejected() {
        // Structural ineligibility sits OUTSIDE the vector-or-rejected XOR: the
        // method is pure and the flag stays at its truthful default.
        let n = shaped("code.Function", None, None);
        let before = n.clone();
        assert_eq!(n.embedding_eligibility(), NO_CONTENT);
        assert!(
            !n.embedding_rejected,
            "ineligible is NOT embedding_rejected"
        );
        assert_eq!(n, before, "embedding_eligibility must not mutate the node");
    }

    // --- Node window validation rides Node::validate (D2) -------------------

    #[test]
    fn node_validate_rejects_backward_window() {
        // A struct-literal Node with a backward-closed window: core is fine, the
        // window is not — Node::validate surfaces it as InvalidWindow. Previously
        // Node::validate only checked core, so this validated Ok.
        let node = Node {
            core: node_core(),
            version: SnapshotWindow {
                snapshot_start: crate::snapshot::Snapshot::new(5),
                snapshot_end: Some(crate::snapshot::Snapshot::new(3)),
            },
            enrichment: None,
            position: None,
        };
        assert_eq!(
            node.validate().unwrap_err(),
            NodeError::InvalidWindow(crate::ModelError::NonForwardVersion { start: 5, end: 3 })
        );
    }

    #[test]
    fn node_validate_rejects_negative_window_start() {
        let node = Node {
            core: node_core(),
            version: SnapshotWindow {
                snapshot_start: crate::snapshot::Snapshot::new(-1),
                snapshot_end: None,
            },
            enrichment: None,
            position: None,
        };
        assert_eq!(
            node.validate().unwrap_err(),
            NodeError::InvalidWindow(crate::ModelError::NegativeSnapshot { value: -1 })
        );
    }
    /// A node with no place serializes exactly as a node did before the field
    /// existed, so every stored or sent node keeps its bytes; a place
    /// round-trips.
    #[test]
    fn position_is_absent_when_none_and_round_trips_when_present() {
        #[derive(Serialize)]
        struct BeforePosition<'a> {
            core: &'a NodeCore,
            version: &'a SnapshotWindow,
            enrichment: &'a Option<Enrichment>,
        }
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let mut locatorless = node_core();
        locatorless.locator = None;
        locatorless.content = Some("fn do_thing() {}".to_owned());
        let source_file = NodeCore {
            id: NodeIdBuilder::new(&artifact).segment("lib.rs").build(),
            scope: Scope::Artifact(artifact),
            kind: SmolStr::from(SOURCE_FILE_KIND),
            name: SmolStr::from("lib.rs"),
            content: Some("fn do_thing() {}".to_owned()),
            ..Default::default()
        };
        let cases = [
            ("located", node_core()),
            ("locator-less", locatorless),
            ("file.Source", source_file),
        ];
        for (name, core) in cases {
            let mut node = Node {
                core,
                version: SnapshotWindow::open(crate::snapshot::Snapshot::new(1)),
                enrichment: None,
                position: None,
            };
            let before = serde_json::to_string(&BeforePosition {
                core: &node.core,
                version: &node.version,
                enrichment: &node.enrichment,
            })
            .expect("serialize");
            assert_eq!(
                serde_json::to_string(&node).expect("serialize"),
                before,
                "{name}: no place, no new bytes"
            );
            let back: Node = serde_json::from_str(&before).expect("JSON from before the field");
            assert_eq!(
                back, node,
                "{name}: JSON from before the field reads as no place"
            );

            node.position = Some(3);
            let json = serde_json::to_value(&node).expect("serialize");
            assert_eq!(json.get("position"), Some(&serde_json::json!(3)), "{name}");
            let back: Node = serde_json::from_value(json).expect("parse");
            assert_eq!(back, node, "{name}: a place round-trips");
        }
    }

    /// A place is not content: moving a piece among its siblings leaves its
    /// fingerprint as it was.
    #[test]
    fn position_stays_out_of_the_content_fingerprint() {
        let core = node_core();
        let before = core.content_fingerprint();
        let node = Node {
            core,
            version: SnapshotWindow::open(crate::snapshot::Snapshot::new(1)),
            enrichment: None,
            position: Some(7),
        };
        assert_eq!(node.core.content_fingerprint(), before);
    }
}
