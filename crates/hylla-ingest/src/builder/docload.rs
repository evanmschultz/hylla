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
use crate::plan::MintedKinds;

/// The paged spine's two kinds, named because the prompt taxonomy keys on them
/// and a guard that re-spells them cannot notice a rename here.
pub const PAGED_DOC_KIND: &str = "doc.Doc";
/// One page of a paged document. See [`PAGED_DOC_KIND`].
pub const PAGED_PAGE_KIND: &str = "doc.Page";

/// The kinds [`DocLoadBuilder`] may store for one document. BOUND, stated:
/// which pages exist and which hold text is known only once the loader reads
/// the document, and that read stores blobs, so the whole spine is planned.
pub(crate) fn planned_kinds() -> MintedKinds {
    let mut kinds = MintedKinds::default();
    kinds
        .fixed
        .extend([PAGED_DOC_KIND, PAGED_PAGE_KIND, chunk::PAGE_CHUNK_KIND]);
    kinds
}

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
        self.build_file_in(artifact, version, Utf8Path::new(""), file_path, blobs)
            .await
    }

    /// [`Self::build_file`] reading `root/file_path` while keying ids and
    /// locators on root-relative `file_path`.
    ///
    /// # Errors
    /// See [`DocLoadBuildError`]'s variants.
    pub async fn build_file_in<B: BlobStore>(
        &self,
        artifact: &ArtifactRef,
        version: Snapshot,
        root: &Utf8Path,
        file_path: &Utf8Path,
        blobs: &B,
    ) -> Result<DocLoadOutput, DocLoadBuildError<L::Error>> {
        let read_path = root.join(file_path);
        let bytes = std::fs::read(&read_path).map_err(|source| DocLoadBuildError::Read {
            path: read_path.clone(),
            source,
        })?;
        self.build_bytes(artifact, version, file_path, bytes, blobs)
            .await
    }

    /// [`Self::build_file`] over `bytes`, the content of root-relative
    /// `file_path`.
    ///
    /// # Errors
    /// See [`DocLoadBuildError`]'s variants.
    pub async fn build_bytes<B: BlobStore>(
        &self,
        artifact: &ArtifactRef,
        version: Snapshot,
        file_path: &Utf8Path,
        bytes: Vec<u8>,
        blobs: &B,
    ) -> Result<DocLoadOutput, DocLoadBuildError<L::Error>> {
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
            kind: PAGED_DOC_KIND.into(),
            name: file_segment.into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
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
            kind: PAGED_PAGE_KIND.into(),
            name: format!("page-{index}").into(),
            locator: None,
            content: (!text.is_empty()).then_some(text),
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
        algo_provenance: "hylla-ingest.docload_builder@0.1.0".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(version),
    }
}

/// The mint-side half of `ingest.file_root_kinds`.
///
/// `hylla-config` DECLARES which node kinds name their walked path, and it
/// cannot check that claim: it would have to depend on `hylla-ingest`, which
/// is the wrong direction. So the lockstep is asserted here, where the mint
/// sites are — `file.Source` (`builder::code::file_node`), `doc.File`
/// (`builder::doc::file_node`) and `doc.Doc` ([`doc_node`]) — by RESOLVING the
/// declaration and iterating it. A hand-copied list would go stale silently;
/// iterating means a kind declared with no mint site, or a mint site that
/// stops naming its path, reddens.
#[cfg(test)]
mod file_root_kind_lockstep_tests {
    use std::convert::Infallible;

    use camino::{Utf8Path, Utf8PathBuf};
    use hylla_config::{Cascade, INGEST_DEFAULTS_TOML, Layer, resolve_file_root_kinds};
    use hylla_doc::{DocLoader, LoadedDoc, LoadedPage};
    use hylla_model::{ArtifactRef, Node, NodeId, Scope, Snapshot};
    use hylla_storage::BlobStore;

    use crate::builder::registry::NodeLookup;
    use crate::parser::FileParser;
    use crate::runner::{FileOutcome, run_file};
    use crate::walker;

    /// First ingest: every slot resolves `New`, which is the state that makes
    /// the builders MINT a name rather than reuse a recorded slug.
    struct FreshStore;

    #[async_trait::async_trait]
    impl NodeLookup for FreshStore {
        type Error = Infallible;

        async fn lookup(&self, _scope: &Scope, _id: &NodeId) -> Result<Option<Node>, Self::Error> {
            Ok(None)
        }
    }

    /// Stands in for pdfium, whose native library this workspace does not
    /// vendor. It supplies page PAYLOAD only; the `doc.Doc` name under test is
    /// derived from the walked path inside [`super::DocLoadBuilder`], so the
    /// loader cannot manufacture a pass.
    struct OnePageLoader;

    impl DocLoader for OnePageLoader {
        type Error = Infallible;

        async fn load<B: BlobStore>(
            &self,
            bytes: Vec<u8>,
            blobs: &B,
        ) -> Result<LoadedDoc, Self::Error> {
            let raw = blobs
                .put(&bytes, "application/pdf")
                .await
                .expect("real blob store accepts document bytes");
            let image = blobs
                .put(b"page image bytes", "image/png")
                .await
                .expect("real blob store accepts page image bytes");
            Ok(LoadedDoc {
                raw,
                pages: vec![LoadedPage {
                    index: 0,
                    image,
                    text: "page one text".to_owned(),
                }],
                gate_warnings: Vec::new(),
            })
        }
    }

    /// The SHIPPED declaration, read through the resolver operators read it
    /// through — not a literal restating it.
    fn defaults_cascade() -> Cascade {
        let mut cascade = Cascade::new();
        cascade
            .push(Layer::defaults(INGEST_DEFAULTS_TOML).expect("shipped defaults are valid toml"));
        cascade
    }

    /// Writes one file per ingest route into a tempdir, WALKS it, and runs
    /// every walked file through the production dispatcher, pairing each
    /// minted node with the walked path it came from.
    async fn mint_every_route() -> Vec<(Utf8PathBuf, Node)> {
        let src = tempfile::tempdir().expect("create source tempdir");
        let blob_dir = tempfile::tempdir().expect("create blob tempdir");
        let root = Utf8Path::from_path(src.path()).expect("utf8 tempdir path");

        std::fs::write(root.join("alpha.rs"), "fn alpha() {}\n").expect("write code fixture");
        std::fs::write(root.join("beta.md"), "# Beta\n\nbody\n").expect("write markdown fixture");
        std::fs::write(root.join("gamma.pdf"), b"%PDF-1.4\n").expect("write paged-doc fixture");

        let blobs = hylla_blob_fs::FsBlobStore::new(
            Utf8Path::from_path(blob_dir.path())
                .expect("utf8 blob path")
                .to_owned(),
        );
        let parser = FileParser::new();
        let artifact = ArtifactRef::new("github.com/me/file-roots", "main").expect("artifact ref");
        let version = Snapshot::committed(1).expect("committed snapshot");

        let walked = walker::walk(root).expect("walk the fixture tree").files;
        assert_eq!(walked.len(), 3, "one file per route: {walked:?}");

        let mut minted = Vec::new();
        for file in &walked {
            let outcome = run_file(
                &parser,
                &FreshStore,
                Some(&OnePageLoader),
                &blobs,
                &artifact,
                version,
                &crate::source::SourceTree::dir(root),
                file,
            )
            .await
            .expect("every fixture route builds");
            let FileOutcome::Built(built) = outcome else {
                panic!("{} was skipped, so it minted nothing", file.path);
            };
            for node in built.nodes {
                minted.push((file.path.clone(), node));
            }
        }
        minted
    }

    #[tokio::test]
    async fn every_declared_file_root_kind_is_minted_naming_its_walked_path() {
        let declared = resolve_file_root_kinds(&defaults_cascade())
            .expect("the shipped declaration resolves")
            .value;
        let minted = mint_every_route().await;

        for kind in &declared {
            let of_kind: Vec<_> = minted
                .iter()
                .filter(|(_, node)| node.core.kind.as_str() == kind.as_str())
                .collect();
            assert!(
                !of_kind.is_empty(),
                "declared file-root kind `{kind}` has no mint site on any walked route; \
                 kinds actually minted: {:?}",
                minted
                    .iter()
                    .map(|(_, node)| node.core.kind.as_str())
                    .collect::<std::collections::BTreeSet<_>>()
            );
            for (path, node) in of_kind {
                assert_eq!(
                    node.core.name.as_str(),
                    path.as_str(),
                    "`{kind}` is declared a file-root kind, so its name must BE the walked path"
                );
            }
        }
    }

    #[tokio::test]
    async fn kinds_outside_the_declaration_are_minted_under_something_other_than_the_path() {
        let declared = resolve_file_root_kinds(&defaults_cascade())
            .expect("the shipped declaration resolves")
            .value;
        let minted = mint_every_route().await;

        let mut checked = 0;
        for (path, node) in &minted {
            if declared.iter().any(|kind| kind == node.core.kind.as_str()) {
                continue;
            }
            checked += 1;
            assert_ne!(
                node.core.name.as_str(),
                path.as_str(),
                "`{}` is NOT declared a file-root kind, so a path-keyed inventory must not \
                 match it",
                node.core.kind
            );
        }
        assert!(
            checked > 0,
            "the fixture routes mint no undeclared kinds, so this asserts nothing"
        );
    }
}
