//! `NodeCore`/`Node` — the graph's identity + content shapes, and the shared
//! `Validate` contract every writable graph-value type implements.
//!
//! `NodeCore` is the pure identity+locator shape consumed by identity-only
//! callers (e.g. `hylla-enrich`'s dep-leveling, which only needs `id`/`kind`,
//! not enrichment state); `Node` adds the version lineage and optional
//! enrichment predicates on top. Splitting them mirrors the trait sketches in
//! `docs/RUST_REWRITE_EVALUATION.md` (`EnrichmentPlan::from_graph(nodes:
//! &[NodeCore], ...)`).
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

use crate::enrichment::Enrichment;
use crate::ids::NodeId;
use crate::locator::{HashHex, Locator, LocatorError};
use crate::scope::Scope;
use crate::snapshot::SnapshotWindow;

/// Deterministic xxHash64 fingerprint of a node's CONTENT-defining fields — the
/// second CAS anchor a locator-less paper root has (DL-44), keyed alongside
/// `version_start` on the [`crate::ChangeSet`] §14.4 `VeracityWrite` path.
///
/// WHY it exists: `version_start` alone is NOT a sufficient CAS token for a
/// veracity write. A same-`version_start` in-place re-apply (the idempotent /
/// crash wipe+redo path) mutates a paper root's content WITHOUT advancing the
/// snapshot, so a stale-read veracity CAS gated on `version_start` only would
/// pass and clobber the concurrent re-ingest (DL-43 MAJOR-1). A code node closes
/// this via its locator's `region_hash`; a paper root has no locator, so this
/// content fingerprint IS its region-hash analog (the GDD anchor idiom).
///
/// WHAT it covers: exactly the STRUCTURAL content a re-ingest rewrites — `kind`,
/// `name`, `content`, and (when present) the locator's stable primitives
/// (`file_path` + the region/file hashes + the node's own byte extent; `line`/
/// `col` excluded, see the locator block below). It
/// DELIBERATELY excludes `veracity` and `enrichment`: those are the grafted
/// weights (`apply_cas` carries the open row's values forward), so a legitimate
/// in-place enrichment/veracity submit at the same `version_start` must NOT read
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
            // node to a new path rewrites it (DL-46.4), so a same-`version_start`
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
    /// `doc.Page`) and is required for every node.
    #[error("node kind must not be empty")]
    EmptyKind,
    /// A human-readable display name is required (distinct from `id`, which
    /// is a path-shaped identifier, not a display string).
    #[error("node name must not be empty")]
    EmptyName,
    /// Propagated from the node's optional [`Locator`], if present.
    #[error("node locator invalid: {0}")]
    InvalidLocator(#[from] LocatorError),
    /// `veracity`, when present, is a durable external-fact weight defined on
    /// `[0.0, 1.0]` (DL-33 OQ1) — mirrors [`crate::edge::EdgeError`]'s
    /// `ConfidenceOutOfRange`. `None` (no external fact) is always valid;
    /// out-of-band `Some` fails loud, never clamped.
    #[error("node veracity must be within [0.0, 1.0], got {value}")]
    VeracityOutOfRange {
        /// The offending out-of-range value.
        value: f32,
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
    /// Stable hierarchical identifier (SPEC §6.9).
    pub id: NodeId,
    /// Where this node lives: one artifact, or corpus-wide (concepts only).
    pub scope: Scope,
    /// Structural kind (e.g. `code.Function`, `doc.Section`).
    pub kind: SmolStr,
    /// Human-readable display name.
    pub name: SmolStr,
    /// Byte-range/hash locator bundle; `None` for non-byte-addressable
    /// content (PDF/EPUB pages, `Position == nil` per SPEC §6.6).
    pub locator: Option<Locator>,
    /// Raw extracted text for nodes whose content is not reconstructible
    /// from a byte-range locator into source (SPEC §6.6.6): PDF/EPUB page
    /// text today. `None` for `code.*`/`concept.*` nodes, whose text lives
    /// in the source file at `locator`'s range and would otherwise
    /// duplicate storage (per the content-duplication invariant, SPEC
    /// around line 55).
    pub content: Option<String>,
    /// Durable external-fact weight in `[0.0, 1.0]` (weighted-graph ruling
    /// 2026-07-12; DL-33 OQ1) — `veracity` ≠ `confidence` (provenance trust)
    /// ≠ `activation` (usage). `None` = NO external fact asserted, the ONLY
    /// truthful legacy value: writing `1.0` as a fabricated measurement is
    /// forbidden (OQ1). Flows through `apply()`; validated in `[0.0, 1.0]`
    /// fail-loud. `#[serde(default)]` keeps pre-veracity JSON (no field)
    /// deserializing to `None`.
    #[serde(default)]
    pub veracity: Option<f32>,
}

impl NodeCore {
    /// This node's [`content_fingerprint`] — the §14.4 `VeracityWrite` CAS
    /// content anchor (DL-44). The caller-side counterpart to the gate's
    /// row-derived hash: a retraction-pipeline writer reads a paper root, calls
    /// this on what it read, and passes the result as its CAS expectation so a
    /// concurrent same-`version_start` content mutation is caught, never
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
}

impl Validate for NodeCore {
    type Error = NodeError;

    fn validate(&self) -> Result<(), NodeError> {
        if self.kind.is_empty() {
            return Err(NodeError::EmptyKind);
        }
        if self.name.is_empty() {
            return Err(NodeError::EmptyName);
        }
        if let Some(locator) = &self.locator {
            locator.validate()?;
        }
        if let Some(v) = self.veracity
            && !(0.0..=1.0).contains(&v)
        {
            return Err(NodeError::VeracityOutOfRange { value: v });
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
    /// The `(version_start, version_end)` lineage window this row is valid
    /// for (SPEC §3.1.2).
    pub version: SnapshotWindow,
    /// Enrichment state, once the bottom-up summary pipeline has reached
    /// this node; `None` before enrichment (or forever, for a node that is
    /// itself content only, never a summary target).
    pub enrichment: Option<Enrichment>,
}

impl Validate for Node {
    type Error = NodeError;

    fn validate(&self) -> Result<(), NodeError> {
        self.core.validate()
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
        }
    }

    #[test]
    fn well_formed_node_core_validates() {
        assert!(node_core().validate().is_ok());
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
        // Any real content change MUST move the hash (the DL-44 anchor's point).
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
        // DL-46.4: a re-ingest that relocates the node to a new path REWRITES it,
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
        assert_eq!(n.validate().unwrap_err(), NodeError::EmptyKind);
    }

    #[test]
    fn empty_name_is_rejected() {
        let mut n = node_core();
        n.name = SmolStr::default();
        assert_eq!(n.validate().unwrap_err(), NodeError::EmptyName);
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
        };
        assert!(node.validate().is_ok());

        let mut invalid_core = node_core();
        invalid_core.kind = SmolStr::default();
        let node = Node {
            core: invalid_core,
            version: SnapshotWindow::open(crate::snapshot::Snapshot::new(1)),
            enrichment: None,
        };
        assert_eq!(node.validate().unwrap_err(), NodeError::EmptyKind);
    }

    #[test]
    fn validate_all_stops_at_first_invalid_item_and_writes_nothing() {
        let good = node_core();
        let mut bad = node_core();
        bad.name = SmolStr::default();
        let items = [good, bad];

        // The point of this helper: a caller iterating to perform writes
        // must check this BEFORE writing anything, so a batch with any
        // invalid item yields zero writes.
        let err = validate_all(items.iter()).unwrap_err();
        assert_eq!(err, NodeError::EmptyName);
    }

    #[test]
    fn validate_all_passes_when_every_item_is_valid() {
        let items = [node_core(), node_core()];
        assert!(validate_all(items.iter()).is_ok());
    }
}
