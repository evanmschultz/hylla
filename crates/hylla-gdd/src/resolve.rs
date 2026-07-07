//! `node_id` → bage `Region` resolution: the [`NodeLocatorResolver`] port
//! plus the pure conversions from Hylla's [`Locator`] into the bage
//! `region::Region`/`FileAnchor` shapes `bage::session::Session` consumes.
//!
//! The GDD edit leg's caller thinks in `NodeId`s (a stable graph identity);
//! bage's `Session::prepare`/`commit` think in byte-range `Region`s anchored
//! by a content hash. This module is the seam between the two: a `NodeId`
//! must be looked up against whatever holds the current locator (today an
//! in-memory index; once `hylla-storage` wires a real backend, a thin
//! `Storage`-backed adapter implements the same trait) before it can be
//! handed to bage at all.

use std::collections::HashMap;

use bage::region::{FileAnchor, Region};
use hylla_model::{Locator, NodeId};
use thiserror::Error;

/// Errors resolving a [`NodeId`] to its current [`Locator`].
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ResolveNodeError {
    /// No locator is known for this node — either the id is wrong or the
    /// node is not byte-addressable (e.g. a PDF page, per SPEC §6.6).
    #[error("no locator known for node {0}")]
    NotFound(NodeId),
}

/// The port a GDD [`crate::coordinator::Coordinator`] uses to turn a
/// `NodeId` into the [`Locator`] bage needs to build a `Region`.
///
/// Kept as a plain `Send + Sync` trait (not generic + associated `Error`)
/// so a `Coordinator` can hold `Box<dyn NodeLocatorResolver>` — every real
/// implementation (in-memory index today, a `hylla-storage`-backed lookup
/// once that adapter exists) fails the same way: "no locator for this id".
pub trait NodeLocatorResolver: Send + Sync {
    /// Looks up the current locator for `node_id`.
    fn locate(&self, node_id: &NodeId) -> Result<Locator, ResolveNodeError>;
}

/// An in-memory `NodeId` → `Locator` index.
///
/// This is a real, complete implementation of [`NodeLocatorResolver`] — not
/// a test double standing in for one — and is the right adapter for a
/// single ingest-then-edit session where the caller already holds the
/// locators it just parsed (e.g. `hylla-ingest`'s output) in memory. A
/// `hylla-storage`-backed resolver is a separate adapter behind the same
/// trait once that crate's read path is wired; nothing here anticipates it.
#[derive(Debug, Default)]
pub struct InMemoryLocatorResolver {
    locators: HashMap<NodeId, Locator>,
}

impl InMemoryLocatorResolver {
    /// Builds an empty index.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records (or replaces) the locator for `node_id`.
    pub fn insert(&mut self, node_id: NodeId, locator: Locator) -> &mut Self {
        self.locators.insert(node_id, locator);
        self
    }
}

impl NodeLocatorResolver for InMemoryLocatorResolver {
    fn locate(&self, node_id: &NodeId) -> Result<Locator, ResolveNodeError> {
        self.locators
            .get(node_id)
            .cloned()
            .ok_or_else(|| ResolveNodeError::NotFound(node_id.clone()))
    }
}

/// Converts a Hylla [`Locator`] into the bage `Region` it anchors.
///
/// Byte/line/col fields and `region_hash` carry straight across — both
/// sides share the same xxHash64-over-normalized-bytes convention
/// (`HYLLA_NODE_CONTRACT.md` §4), so no recomputation happens here.
pub fn locator_to_region(locator: &Locator) -> Region {
    Region {
        path: locator.file_path.to_string(),
        start_byte: locator.start_byte as i64,
        end_byte: locator.end_byte as i64,
        start_line: locator.start_line as i64,
        end_line: locator.end_line as i64,
        start_col: locator.start_col as i64,
        end_col: locator.end_col as i64,
        region_hash: locator.region_hash.as_str().to_string(),
    }
}

/// Converts a Hylla [`Locator`]'s whole-file hashes into the bage
/// `FileAnchor` `Session::prepare` uses as the per-file drift gate.
pub fn locator_to_anchor(locator: &Locator) -> FileAnchor {
    FileAnchor {
        path: locator.file_path.to_string(),
        raw_hash: locator.file_raw_hash.as_str().to_string(),
        norm_hash: locator.file_norm_hash.as_str().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use hylla_model::HashHex;
    use pretty_assertions::assert_eq;

    use super::*;

    fn artifact_node_id(segment: &str) -> NodeId {
        use hylla_model::{ArtifactRef, NodeIdBuilder};
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        NodeIdBuilder::new(&artifact).segment(segment).build()
    }

    fn locator() -> Locator {
        Locator {
            file_path: Utf8PathBuf::from("src/lib.rs"),
            start_byte: 3,
            end_byte: 15,
            start_line: 1,
            start_col: 3,
            end_line: 1,
            end_col: 15,
            region_hash: HashHex::parse("5215e13b207d6d8c").unwrap(),
            file_raw_hash: HashHex::parse("ea797be75ac87c05").unwrap(),
            file_norm_hash: HashHex::parse("eff696b098387009").unwrap(),
        }
    }

    #[test]
    fn in_memory_resolver_finds_inserted_locator() {
        let mut resolver = InMemoryLocatorResolver::new();
        let id = artifact_node_id("lib.rs");
        resolver.insert(id.clone(), locator());

        assert_eq!(resolver.locate(&id).unwrap(), locator());
    }

    #[test]
    fn in_memory_resolver_reports_missing_node() {
        let resolver = InMemoryLocatorResolver::new();
        let id = artifact_node_id("missing.rs");

        assert_eq!(
            resolver.locate(&id).unwrap_err(),
            ResolveNodeError::NotFound(id)
        );
    }

    #[test]
    fn locator_to_region_carries_every_field_across() {
        let region = locator_to_region(&locator());
        assert_eq!(region.path, "src/lib.rs");
        assert_eq!((region.start_byte, region.end_byte), (3, 15));
        assert_eq!((region.start_line, region.end_line), (1, 1));
        assert_eq!((region.start_col, region.end_col), (3, 15));
        assert_eq!(region.region_hash, "5215e13b207d6d8c");
    }

    #[test]
    fn locator_to_anchor_carries_both_file_hashes() {
        let anchor = locator_to_anchor(&locator());
        assert_eq!(anchor.path, "src/lib.rs");
        assert_eq!(anchor.raw_hash, "ea797be75ac87c05");
        assert_eq!(anchor.norm_hash, "eff696b098387009");
    }
}
