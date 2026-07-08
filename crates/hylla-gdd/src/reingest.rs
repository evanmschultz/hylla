//! Structural-only incremental re-ingest from a bage `EditResult` (SPEC
//! §6.7.6.4).
//!
//! A GDD edit that lands through [`crate::coordinator::Coordinator`] returns
//! a `bage::region::EditResult` describing exactly what changed (byte range,
//! recomputed region/file hashes, new line range) for ONE region. This
//! module folds that back into the graph's own [`Node`] representation —
//! CST/byte-range/hash fields update, nothing else does. In particular
//! `enrichment` is carried across UNCHANGED: an edit's structural re-ingest
//! must never fire the LLM summary/embedding/concept-extraction pipeline
//! (that is a separate, explicit, batch-level call gated behind all
//! consumer-configured checks passing), so this module has no seam that
//! could even touch it.

use bage::region::EditResult;
use hylla_model::{
    ChangeSet, HashHex, HashHexError, LocatorError, Node, Scope, Version, VersionWindow,
};
use thiserror::Error;

/// Errors folding an [`EditResult`] into a [`Node`]'s locator.
#[derive(Debug, Error)]
pub enum ReingestError {
    /// `existing` has no [`hylla_model::Locator`] — it is not
    /// byte-addressable (e.g. a PDF page, SPEC §6.6), so there is no region
    /// to update from a file-leg edit.
    #[error("node {0} has no locator to structurally reingest (not byte-addressable)")]
    NotByteAddressable(hylla_model::NodeId),
    /// `edit` was resolved against a different file than the one
    /// `existing`'s locator points at — the caller matched the wrong edit to
    /// the wrong node.
    #[error("edit path {edit_path:?} does not match node locator path {node_path:?}")]
    PathMismatch {
        edit_path: String,
        node_path: String,
    },
    /// One of `edit`'s hash strings was not a well-formed xxHash64 digest.
    #[error("edit hash: {0}")]
    Hash(#[from] HashHexError),
    /// The updated locator's byte/line ranges came back inverted.
    #[error("updated locator: {0}")]
    Locator(#[from] LocatorError),
}

/// Folds `edit` into `existing`, producing the updated [`Node`] that should
/// replace it at `next_version` — same identity, same `kind`/`name`/
/// `enrichment`, only the locator's byte range/lines/hashes and the version
/// window change.
///
/// Start/end COLUMN fields are NOT updated: `EditResult` carries only the
/// new LINE range (SPEC §8.2's shape), and byte range is authoritative per
/// `hylla_model::Locator`'s own doc — the stale columns are a derived
/// convenience only, never relied on for correctness.
///
/// # Errors
/// See [`ReingestError`].
pub fn reingest_node(
    existing: &Node,
    edit: &EditResult,
    next_version: Version,
) -> Result<Node, ReingestError> {
    let mut node = existing.clone();
    let locator = node
        .core
        .locator
        .as_mut()
        .ok_or_else(|| ReingestError::NotByteAddressable(existing.core.id.clone()))?;

    if locator.file_path.as_str() != edit.path {
        return Err(ReingestError::PathMismatch {
            edit_path: edit.path.clone(),
            node_path: locator.file_path.to_string(),
        });
    }

    locator.start_byte = edit.changed_start as u64;
    locator.end_byte = edit.changed_end as u64;
    locator.start_line = edit.new_start_line as u32;
    locator.end_line = edit.new_end_line as u32;
    locator.region_hash = HashHex::parse(edit.new_region_hash.as_str())?;
    locator.file_raw_hash = HashHex::parse(edit.new_file_raw_hash.as_str())?;
    locator.file_norm_hash = HashHex::parse(edit.new_file_norm_hash.as_str())?;
    locator.validate()?;

    node.version = VersionWindow::open(next_version);
    Ok(node)
}

/// Wraps [`reingest_node`]'s result into the single-node [`ChangeSet`] a
/// `Storage::apply` call needs — structural re-ingest is one atomic write,
/// same as every other GDD graph-leg transition.
///
/// # Errors
/// See [`ReingestError`].
pub fn reingest_changeset(
    scope: Scope,
    existing: &Node,
    edit: &EditResult,
    next_version: Version,
) -> Result<ChangeSet, ReingestError> {
    let node = reingest_node(existing, edit, next_version)?;
    Ok(ChangeSet {
        scope,
        evict_file_paths: Vec::new(),
        nodes: vec![node],
        edges: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use bage::hashing::{XxHasher, norm_hash, raw_hash};
    use bage::region::hash_region;
    use camino::Utf8PathBuf;
    use hylla_model::{
        ArtifactRef, Enrichment, EnrichmentStatus, Locator, NodeCore, NodeIdBuilder, Scope,
    };
    use pretty_assertions::assert_eq;

    use super::*;

    const SRC: &str = "package main\n\nfunc a() {}\n\nfunc b() {}\n";

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    fn locator_for(path: &str, src: &str, needle: &str) -> Locator {
        let start = src.find(needle).unwrap();
        let end = start + needle.len();
        Locator {
            file_path: Utf8PathBuf::from(path),
            start_byte: start as u64,
            end_byte: end as u64,
            start_line: 1,
            start_col: 0,
            end_line: 1,
            end_col: 0,
            region_hash: HashHex::parse(hash_region(src.as_bytes(), start, end)).unwrap(),
            file_raw_hash: HashHex::parse(raw_hash(&XxHasher, src.as_bytes())).unwrap(),
            file_norm_hash: HashHex::parse(norm_hash(&XxHasher, src.as_bytes())).unwrap(),
        }
    }

    fn enriched_node(path: &str) -> Node {
        let artifact = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment("main.go/a").build(),
                scope: Scope::Artifact(artifact),
                kind: "code.Function".into(),
                name: "a".into(),
                locator: Some(locator_for(path, SRC, "func a() {}")),
                content: None,
            },
            version: VersionWindow::open(Version::new(1)),
            enrichment: Some(Enrichment {
                algo_provenance: "summarize@0.1.0".into(),
                algo_version: "v1".into(),
                review_due: false,
                last_reviewed_at: None,
                review_pass: 1,
                status: EnrichmentStatus::Enriched,
                summary: "a does the thing".to_string(),
            }),
        }
    }

    fn edit_result(path: &str, changed: &str) -> EditResult {
        let start = SRC.find("func a() {}").unwrap();
        let new_src = SRC.replacen("func a() {}", changed, 1);
        let end = start + changed.len();
        EditResult {
            path: path.to_string(),
            changed_start: start,
            changed_end: end,
            new_region_hash: hash_region(new_src.as_bytes(), start, end),
            new_file_raw_hash: raw_hash(&XxHasher, new_src.as_bytes()),
            new_file_norm_hash: norm_hash(&XxHasher, new_src.as_bytes()),
            new_start_line: 3,
            new_end_line: 3,
        }
    }

    #[test]
    fn reingest_updates_locator_and_preserves_enrichment_and_identity() {
        let path = "main.go";
        let existing = enriched_node(path);
        let edit = edit_result(path, "func a() { return }");

        let updated = reingest_node(&existing, &edit, Version::new(2)).unwrap();

        assert_eq!(updated.core.id, existing.core.id, "identity is unchanged");
        assert_eq!(updated.core.kind, existing.core.kind);
        assert_eq!(updated.core.name, existing.core.name);
        assert_eq!(
            updated.enrichment, existing.enrichment,
            "structural reingest must NOT touch enrichment — summaries untouched"
        );

        let locator = updated.core.locator.as_ref().unwrap();
        assert_eq!(locator.start_byte, edit.changed_start as u64);
        assert_eq!(locator.end_byte, edit.changed_end as u64);
        assert_eq!(locator.region_hash.as_str(), edit.new_region_hash);
        assert_eq!(locator.file_raw_hash.as_str(), edit.new_file_raw_hash);
        assert_ne!(
            locator.region_hash,
            existing.core.locator.unwrap().region_hash,
            "region_hash actually changed"
        );

        assert!(updated.version.is_open());
        assert_eq!(updated.version.version_start, Version::new(2));
    }

    #[test]
    fn reingest_rejects_a_node_with_no_locator() {
        let mut existing = enriched_node("main.go");
        existing.core.locator = None;
        let edit = edit_result("main.go", "func a() { return }");

        let err = reingest_node(&existing, &edit, Version::new(2)).unwrap_err();
        assert!(matches!(err, ReingestError::NotByteAddressable(_)));
    }

    #[test]
    fn reingest_rejects_a_mismatched_file_path() {
        let existing = enriched_node("main.go");
        let edit = edit_result("other.go", "func a() { return }");

        let err = reingest_node(&existing, &edit, Version::new(2)).unwrap_err();
        assert!(matches!(err, ReingestError::PathMismatch { .. }));
    }

    #[test]
    fn reingest_changeset_wraps_the_updated_node_alone() {
        let path = "main.go";
        let existing = enriched_node(path);
        let edit = edit_result(path, "func a() { return }");
        let scope = existing.core.scope.clone();

        let cs = reingest_changeset(scope.clone(), &existing, &edit, Version::new(2)).unwrap();

        assert_eq!(cs.scope, scope);
        assert_eq!(cs.nodes.len(), 1);
        assert!(cs.edges.is_empty());
        assert!(cs.evict_file_paths.is_empty());
        assert_eq!(cs.nodes[0].core.id, existing.core.id);
    }
}
