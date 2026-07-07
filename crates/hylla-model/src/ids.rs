//! Hierarchical `NodeId` construction (SPEC §6.9).
//!
//! Node IDs are built as
//! `<artifact_id>@<branch>/<file-path>/<section-slug-chain>/<paragraph-index>`
//! — e.g. `github.com/me/foo@main/README.md/installation/quick-start/0`. This
//! module supplies the newtype + an order-preserving builder so every
//! producer (code builder, doc builder, GDD re-ingest) composes IDs the same
//! way instead of hand-formatting strings.

use std::fmt;

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

use crate::artifact::ArtifactRef;

/// A stable, hierarchical identifier for a node in the graph.
///
/// Newtype over `SmolStr` (most node IDs are short and this is the hot type
/// for map keys / comparisons across the whole graph) rather than a bare
/// `String`, matching the workspace's identity-key conventions.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NodeId(SmolStr);

impl NodeId {
    /// Borrows the underlying string form of the ID.
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Builds a hierarchical [`NodeId`] one path segment at a time.
///
/// The builder only concatenates segments in call order with `/`; it does
/// not itself derive slugs (see [`crate::slug::derive_slug`]) or decide what
/// the segments should be — that policy belongs to the code/doc builders in
/// `hylla-ingest`, which is why this type stays in the pure-data crate.
pub struct NodeIdBuilder {
    prefix: String,
    segments: Vec<String>,
}

impl NodeIdBuilder {
    /// Starts a builder rooted at `<artifact_id>@<branch>`.
    pub fn new(artifact: &ArtifactRef) -> Self {
        Self {
            prefix: artifact.to_string(),
            segments: Vec::new(),
        }
    }

    /// Appends a raw path segment (e.g. a file path or a pre-derived slug).
    ///
    /// Takes `impl Into<String>` rather than requiring callers to derive a
    /// slug first: file-path segments are used verbatim (they are already
    /// the canonical disambiguator for cross-file collisions per §6.9).
    pub fn segment(mut self, segment: impl Into<String>) -> Self {
        self.segments.push(segment.into());
        self
    }

    /// Consumes the builder, producing the final [`NodeId`].
    pub fn build(self) -> NodeId {
        let mut out = self.prefix;
        for segment in &self.segments {
            out.push('/');
            out.push_str(segment);
        }
        NodeId(SmolStr::from(out))
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn builds_the_spec_example_id() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let id = NodeIdBuilder::new(&artifact)
            .segment("README.md")
            .segment("installation")
            .segment("quick-start")
            .segment("0")
            .build();
        assert_eq!(
            id.as_str(),
            "github.com/me/foo@main/README.md/installation/quick-start/0"
        );
    }

    #[test]
    fn builder_with_no_segments_is_just_the_artifact_prefix() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let id = NodeIdBuilder::new(&artifact).build();
        assert_eq!(id.as_str(), "github.com/me/foo@main");
    }

    #[test]
    fn display_matches_as_str() {
        let artifact = ArtifactRef::new("a", "main").unwrap();
        let id = NodeIdBuilder::new(&artifact).segment("x").build();
        assert_eq!(id.to_string(), id.as_str());
    }

    #[test]
    fn distinct_segment_chains_produce_distinct_ids() {
        let artifact = ArtifactRef::new("a", "main").unwrap();
        let id1 = NodeIdBuilder::new(&artifact).segment("overview").build();
        let id2 = NodeIdBuilder::new(&artifact).segment("overview-2").build();
        assert_ne!(id1, id2);
    }
}
