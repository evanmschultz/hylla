//! Docload builder: the `doc.Doc` -> `doc.Page` spine for non-byte-addressable
//! formats (PDF/EPUB), sourced from a `hylla_doc::DocLoader` (SPEC §6.6.6).
//!
//! Unlike [`crate::builder::code`]/[`crate::builder::doc`], these formats
//! carry no byte-addressable position in the source file — every node here
//! has `locator: None` (`Position == nil` per SPEC §6.6) — so there is no
//! stable-slug/rename-registry concern: a PDF's page count and page N's
//! identity are the document's own pagination, not a heading title that can
//! be retitled.
//!
//! `hylla_model::NodeCore` has no field for a blob reference or extracted
//! text (only `id`/`scope`/`kind`/`name`/`locator` — verified against
//! `crates/hylla-model/src/node.rs`), so [`DocLoadOutput`] carries the
//! Layer0/Layer1/Layer2 payload ([`DocLoadOutput::raw`],
//! [`PageContent::image`], [`PageContent::text`]) as auxiliary data
//! alongside the structural `nodes`/`edges` a `ChangeSet` accepts today,
//! keyed by the node id each payload belongs to. Wiring a blob-ref/text
//! predicate onto `Node` itself is `hylla-model` schema work outside this
//! unit's file scope — surfaced to the orchestrator as a follow-up need
//! rather than worked around by overloading an existing field.

//! This spine is the multimodal/lossless layer only. The bottom-up
//! ENRICHMENT hierarchy papers are summarized/mapped over (SPEC §6.6.7) is
//! the `doc.Chunk` tree [`crate::builder::chunk`] hangs UNDER each
//! `doc.Page`: [`DocLoadBuilder::build_file`] runs the deterministic chunker
//! on every page's extracted text and appends those `doc.Chunk` nodes +
//! `page contains chunk` edges to the same [`DocLoadOutput`].

use camino::Utf8Path;
use hylla_doc::DocLoader;
use hylla_model::{
    ArtifactRef, BlobRef, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeId, NodeIdBuilder,
    Scope, Snapshot, SnapshotWindow,
};
use hylla_storage::BlobStore;
use thiserror::Error;

use crate::builder::chunk::{self, ChunkParams};

/// Errors building a [`DocLoadOutput`] from a non-byte-addressable document.
#[derive(Debug, Error)]
pub enum DocLoadBuildError<E: std::error::Error + Send + Sync + 'static> {
    /// The file could not be read off disk.
    #[error("read {path}: {source}")]
    Read {
        path: camino::Utf8PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// The `DocLoader` failed to load/render the document.
    #[error("load {path}: {source}")]
    Load {
        path: camino::Utf8PathBuf,
        #[source]
        source: E,
    },
}

/// One page's Layer1 (rendered image) + Layer2 (extracted text) auxiliary
/// payload, keyed to the `doc.Page` node [`DocLoadOutput`] minted for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageContent {
    /// The `doc.Page` node this payload belongs to.
    pub node_id: NodeId,
    /// Layer1: content-addressed reference to the page's rendered image.
    pub image: BlobRef,
    /// Layer2: the page's extracted plain text.
    pub text: String,
}

/// The full output of loading one non-byte-addressable document: the
/// `doc.Doc` root plus one `doc.Page` node per page, `contains` edges
/// linking them, the document's Layer0 raw-bytes blob reference, and each
/// page's Layer1/Layer2 payload.
#[derive(Debug, Default)]
pub struct DocLoadOutput {
    /// The `doc.Doc` root, one `doc.Page` node per page, and the
    /// `doc.Chunk` leaves the §6.6.7 chunker mints under each page.
    pub nodes: Vec<Node>,
    /// `contains` edges: `doc.Doc` -> each `doc.Page`, and each `doc.Page`
    /// -> its `doc.Chunk` leaves.
    pub edges: Vec<Edge>,
    /// Layer0: the document's original-bytes blob reference.
    pub raw: Option<BlobRef>,
    /// One entry per page, in document order.
    pub pages: Vec<PageContent>,
}

/// Builds a `doc.Doc` -> `doc.Page` spine from a [`DocLoader`]-backed
/// non-byte-addressable document.
pub struct DocLoadBuilder<'l, L: DocLoader> {
    loader: &'l L,
    /// Paragraph-alignment/sizing knobs for the per-page §6.6.7 chunker.
    /// Defaults to [`ChunkParams::default`] (the spec 500–1000/overlap
    /// values); a caller holding a `hylla-config` `Cascade` resolves
    /// `doc.chunk.*` and injects overrides via [`DocLoadBuilder::with_params`]
    /// — `hylla-ingest` itself never reads config/env (it has no such dep).
    params: ChunkParams,
}

impl<'l, L: DocLoader> DocLoadBuilder<'l, L> {
    /// Builds a `DocLoadBuilder` over `loader` with default chunk params.
    pub fn new(loader: &'l L) -> Self {
        Self {
            loader,
            params: ChunkParams::default(),
        }
    }

    /// Overrides the per-page chunker's [`ChunkParams`] (the binary-edge
    /// injection point for config-resolved `doc.chunk.*` values, §6.6.7/R4).
    #[must_use]
    pub fn with_params(mut self, params: ChunkParams) -> Self {
        self.params = params;
        self
    }

    /// Reads `file_path` off disk, loads it through `loader` (storing
    /// Layer0/Layer1 bytes in `blobs`), and builds its `doc.Doc` ->
    /// `doc.Page` spine.
    ///
    /// # Errors
    /// See [`DocLoadBuildError`]'s variants.
    pub async fn build_file<B: BlobStore>(
        &self,
        artifact: &ArtifactRef,
        version: Snapshot,
        file_path: &Utf8Path,
        blobs: &B,
    ) -> Result<DocLoadOutput, DocLoadBuildError<L::Error>> {
        let bytes = std::fs::read(file_path).map_err(|source| DocLoadBuildError::Read {
            path: file_path.to_owned(),
            source,
        })?;
        let loaded =
            self.loader
                .load(bytes, blobs)
                .await
                .map_err(|source| DocLoadBuildError::Load {
                    path: file_path.to_owned(),
                    source,
                })?;

        let scope = Scope::Artifact(artifact.clone());
        let file_segment = file_path.as_str().to_string();
        let doc_id = NodeIdBuilder::new(artifact)
            .segment(file_segment.clone())
            .build();

        let mut out = DocLoadOutput {
            raw: Some(loaded.raw),
            ..Default::default()
        };
        out.nodes
            .push(doc_node(&doc_id, &scope, &file_segment, version));

        for page in loaded.pages {
            let page_segments = vec![file_segment.clone(), page.index.to_string()];
            let page_id = NodeIdBuilder::new(artifact)
                .segment(file_segment.clone())
                .segment(page.index.to_string())
                .build();
            out.nodes.push(page_node(
                &page_id,
                &scope,
                page.index,
                version,
                page.text.clone(),
            ));
            out.edges
                .push(contains_edge(&doc_id, &page_id, &scope, version));

            // §6.6.7 enrichment tree: deterministic paragraph-aligned
            // chunks hung under THIS page as its `doc.Chunk` leaves.
            let chunks = chunk::build_page_chunks(
                artifact,
                &scope,
                &page_id,
                &page_segments,
                version,
                &page.text,
                &self.params,
            );
            out.nodes.extend(chunks.nodes);
            out.edges.extend(chunks.edges);

            out.pages.push(PageContent {
                node_id: page_id,
                image: page.image,
                text: page.text,
            });
        }

        Ok(out)
    }
}

fn doc_node(id: &NodeId, scope: &Scope, file_segment: &str, version: Snapshot) -> Node {
    Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: "doc.Doc".into(),
            name: file_segment.into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
    }
}

/// Builds one `doc.Page` node, persisting Layer2's extracted page text
/// (SPEC §6.6.6) into `NodeCore.content` — page text has no byte-addressable
/// locator to fall back on for later recall (`locator: None`, unlike
/// code/markdown nodes, whose text is always reconstructible from the source
/// file at their locator's range), so it must land in `content` directly or
/// be lost after ingest. `content: None` (rather than `Some(String::new())`)
/// for a page whose extraction yielded no text, so downstream readers/search
/// see an honest "no text" rather than an indexable-but-empty string.
fn page_node(id: &NodeId, scope: &Scope, index: usize, version: Snapshot, text: String) -> Node {
    Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: "doc.Page".into(),
            name: format!("page-{index}").into(),
            locator: None,
            content: (!text.is_empty()).then_some(text),
            veracity: None,
            embedding_rejected: false,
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
        algo_provenance: "hylla-ingest.docload_builder@0.1.0".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        version: SnapshotWindow::open(version),
    }
}
