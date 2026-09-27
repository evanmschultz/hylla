//! The `doc.Chunk` leaves under each `doc.Page` (SPEC §6.6.7).
//!
//! Papers are summarised and mapped over this tree like code, NOT over the flat
//! `doc.Doc -> doc.Page` spine [`crate::builder::docload`] builds — that spine
//! stays the multimodal layer.
//!
//! A page's text is split at the DECLARED character size (DL-319, DL-320) by the
//! same splitter every oversized content unit goes through
//! ([`crate::split`]), with ZERO overlap (DL-386 item 3): the chunks PARTITION
//! the page text, so their concatenation in `chunk-n` order is the page text
//! byte for byte and each byte is stored once (DL-348 item 7). With no size
//! declared — an ingest that embeds nothing — a page is one chunk: no number is
//! compiled in to stand for the user's.
//!
//! Page text is EXTRACTED, not sliced from disk, so chunks carry `locator: None`
//! and hold their text in `NodeCore.content`.
//!
//! Deterministic in `(text, size)` alone, so a re-ingest of unchanged bytes at
//! an unchanged size mints the same `artifact/file/page/chunk-n` ids.

use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeId, Scope, Snapshot,
    SnapshotWindow,
};

use crate::builder::ids;
use crate::split::{SplitSize, split_text};

/// The enrichment leaf hung under each page, named because the prompt taxonomy
/// keys on it and a guard that re-spells it cannot notice a rename here.
pub const PAGE_CHUNK_KIND: &str = "doc.Chunk";

/// The `doc.Chunk` nodes + `page contains chunk` edges one page's text
/// produced.
#[derive(Debug, Default, PartialEq)]
pub struct ChunkBuildOutput {
    /// One `doc.Chunk` node per chunk, in page order.
    pub nodes: Vec<Node>,
    /// One `Contains` edge from the page node to each chunk, in page order.
    pub edges: Vec<Edge>,
}

/// Builds the `doc.Chunk` leaves under one `doc.Page`: splits `page_text` at
/// `size`, mints a node per chunk with id `artifact/file/page/chunk-n` (`n`
/// 0-based within THIS page), and links each under `page_id` with a `Contains`
/// edge.
///
/// `page_segments` is the page node's own segment chain (`[file, page-index]`),
/// so a chunk id is that chain plus a `chunk-{n}` segment, composed through
/// [`ids::build_id`] like every other builder.
///
/// Whitespace-only page text yields ZERO chunks: there is nothing to summarise
/// or embed, and a phantom empty leaf would be offered to both.
pub fn build_page_chunks(
    artifact: &ArtifactRef,
    scope: &Scope,
    page_id: &NodeId,
    page_segments: &[String],
    version: Snapshot,
    page_text: &str,
    size: Option<SplitSize>,
) -> ChunkBuildOutput {
    let mut out = ChunkBuildOutput::default();
    for (n, content) in chunk_text(page_text, size).into_iter().enumerate() {
        let segment = format!("chunk-{n}");
        let mut segments = page_segments.to_vec();
        segments.push(segment.clone());
        let id = ids::build_id(artifact, &segments);
        out.nodes
            .push(chunk_node(&id, scope, &segment, content, version));
        out.edges.push(contains_edge(page_id, &id, scope, version));
    }
    out
}

/// `text` split into chunks of at most `size` characters that partition it,
/// or one whole chunk when no size is declared. Empty for whitespace-only
/// text.
pub fn chunk_text(text: &str, size: Option<SplitSize>) -> Vec<String> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    match size {
        Some(size) => split_text(text, size.chars()),
        None => vec![text.to_owned()],
    }
}

/// One `doc.Chunk` leaf. `locator: None` because page-extracted text has no
/// byte range in the source file (see module doc); its text lives in
/// `content` so summarization/embedding can read it directly.
fn chunk_node(id: &NodeId, scope: &Scope, name: &str, content: String, version: Snapshot) -> Node {
    Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: PAGE_CHUNK_KIND.into(),
            name: name.into(),
            locator: None,
            content: Some(content),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
    }
}

fn contains_edge(from: &NodeId, to: &NodeId, scope: &Scope, version: Snapshot) -> Edge {
    Edge {
        from: from.clone(),
        to: to.clone(),
        edge_family: EdgeFamily::Contains,
        relation_kind: None,
        scope: scope.clone(),
        algo_provenance: "hylla-ingest.chunk_builder@0.2.0".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(version),
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use pretty_assertions::assert_eq;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/paper", "main").unwrap()
    }

    /// `[file, page-index]` — the page node's own segment chain a chunk id
    /// extends with `chunk-{n}`.
    fn page_ctx() -> (Scope, NodeId, Vec<String>) {
        let art = artifact();
        let scope = Scope::Artifact(art.clone());
        let segments = vec!["paper.pdf".to_string(), "0".to_string()];
        let page_id = ids::build_id(&art, &segments);
        (scope, page_id, segments)
    }

    fn size(chars: usize) -> Option<SplitSize> {
        Some(
            SplitSize::checked_against_cap(NonZeroUsize::new(chars).expect("positive"), u64::MAX)
                .expect("under cap"),
        )
    }

    /// A realistic page: paragraphs of words, a blank-line gap, a trailing
    /// newline — the shape pdfium's text layer returns.
    fn page_text() -> String {
        let para = "Grounded summaries accumulate from the nodes below them. ".repeat(12);
        format!("{para}\n\n{para}\n{para}\n")
    }

    #[test]
    fn whitespace_only_text_yields_no_chunks() {
        assert!(chunk_text("", size(100)).is_empty());
        assert!(chunk_text("   \n\n  \t \n", size(100)).is_empty());
        assert!(chunk_text("  \n", None).is_empty());
    }

    #[test]
    fn chunks_partition_the_page_with_no_shared_bytes() {
        let text = page_text();
        for limit in [40, 97, 500, 4000] {
            let chunks = chunk_text(&text, size(limit));
            assert_eq!(
                chunks.concat(),
                text,
                "limit {limit}: every byte in exactly one chunk, in order"
            );
            for chunk in &chunks {
                assert!(
                    chunk.chars().count() <= limit,
                    "limit {limit}: chunk of {} chars",
                    chunk.chars().count()
                );
            }
        }
    }

    /// Zero overlap, observed as a count: any re-emitted context makes the
    /// chunks hold more bytes than the page.
    #[test]
    fn stored_chunk_bytes_equal_the_page_bytes() {
        let text = page_text();
        let chunks = chunk_text(&text, size(97));
        assert!(chunks.len() > 3, "the fixture must split: {chunks:?}");
        let total: usize = chunks.iter().map(String::len).sum();
        assert_eq!(total, text.len(), "stored bytes equal page bytes");
    }

    #[test]
    fn the_declared_size_decides_how_many_chunks() {
        let text = page_text();
        let small = chunk_text(&text, size(60)).len();
        let large = chunk_text(&text, size(600)).len();
        assert!(small > large, "{small} chunks at 60, {large} at 600");
        assert_eq!(chunk_text(&text, size(10_000)), vec![text.clone()]);
    }

    #[test]
    fn no_declared_size_keeps_the_page_whole() {
        let text = page_text();
        assert_eq!(chunk_text(&text, None), vec![text]);
    }

    #[test]
    fn identical_input_yields_byte_identical_chunks_and_ids() {
        let (scope, page_id, segments) = page_ctx();
        let art = artifact();
        let text = page_text();
        let build = || {
            build_page_chunks(
                &art,
                &scope,
                &page_id,
                &segments,
                Snapshot::new(1),
                &text,
                size(200),
            )
        };
        let first = build();
        assert_eq!(first, build(), "chunking must be deterministic");
        assert!(first.nodes.len() > 1);
        for node in &first.nodes {
            assert_eq!(node.core.kind.as_str(), PAGE_CHUNK_KIND);
            assert!(node.core.locator.is_none());
        }
    }

    #[test]
    fn chunk_ids_are_page_scoped_and_sequential() {
        let (scope, page_id, segments) = page_ctx();
        let art = artifact();
        let text = format!("{}\n{}", "x".repeat(90), "y".repeat(90));
        let out = build_page_chunks(
            &art,
            &scope,
            &page_id,
            &segments,
            Snapshot::new(1),
            &text,
            size(100),
        );
        assert_eq!(out.nodes.len(), 2);
        assert_eq!(
            out.nodes[0].core.id.as_str(),
            "github.com/me/paper@main/paper.pdf/0/chunk-0"
        );
        assert_eq!(
            out.nodes[1].core.id.as_str(),
            "github.com/me/paper@main/paper.pdf/0/chunk-1"
        );
        for (edge, node) in out.edges.iter().zip(&out.nodes) {
            assert_eq!(edge.from, page_id);
            assert_eq!(edge.to, node.core.id);
            assert_eq!(edge.edge_family, EdgeFamily::Contains);
        }
    }
}
