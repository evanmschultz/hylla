//! Graph builders: turn parsed source (`crate::parser::ParsedFile`) into
//! `hylla-model` nodes/edges ready for `Storage::apply`.
//!
//! `code` is the orchestrator (containment + import edges, hierarchical
//! IDs); `ids` is the pure containment/ID-composition helper it uses;
//! `registry` is the store-backed stable-slug lookup that keeps a
//! declaration's primary ID unchanged across a rename (SPEC §6.9); `doc` is
//! the markdown section slug-chain builder (also registry-backed); `docload`
//! is the `doc.Doc`->`doc.Page` spine builder for non-byte-addressable
//! formats (PDF/EPUB) sourced from a `hylla_doc::DocLoader`; `chunk` is the
//! deterministic paragraph-aligned paper chunker (§6.6.7) that hangs the
//! `doc.Chunk` enrichment tree under each `doc.Page`.

pub mod chunk;
pub mod code;
pub mod container;
pub mod doc;
pub mod docload;
pub mod ids;
pub mod registry;

pub use chunk::{ChunkBuildOutput, ChunkParams, ChunkParamsError, build_page_chunks, chunk_text};
pub use code::{
    BuildError, BuildOutput, CodeBuilder, CrossFileOutput, ReferenceOutput, file_node_id,
    link_imports, link_references,
};
pub use container::{ARTIFACT_KIND, CONTAINER_KIND_PREFIX, LanguageContainers, build_containers};
pub use doc::{DocBuildError, DocBuildOutput, DocBuilder};
pub use docload::{DocLoadBuildError, DocLoadBuilder, DocLoadOutput, PageContent};
pub use ids::{BlockPos, build_id, nest};
pub use registry::{NodeLookup, SlotResolution};
