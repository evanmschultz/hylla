//! Graph builders: turn parsed source (`crate::parser::ParsedFile`) into
//! `hylla-model` nodes/edges ready for `Storage::apply`.
//!
//! `code` is the orchestrator (containment, hierarchical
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

pub use chunk::{
    ChunkBuildOutput, ChunkParams, ChunkParamsError, PAGE_CHUNK_KIND, build_page_chunks, chunk_text,
};
pub use code::{BuildError, BuildOutput, CodeBuilder, file_node_id};
pub use container::{ARTIFACT_KIND, CONTAINER_KIND_PREFIX, LanguageContainers, build_containers};
pub use doc::{
    DocBuildError, DocBuildOutput, DocBuilder, MARKDOWN_FILE_KIND, MARKDOWN_SECTION_KIND,
};
pub use docload::{
    DocLoadBuildError, DocLoadBuilder, DocLoadOutput, PAGED_DOC_KIND, PAGED_PAGE_KIND, PageContent,
};

/// Every kind the DOCUMENT builders mint and the enrichment tree summarizes.
///
/// Spelled from the constants the builders mint with, so a rename moves both at
/// once. BOUND, stated because a guard hiding its bound is worse than none: a
/// SIXTH document kind added to a builder without being added here is invisible
/// to every consumer of this list.
pub const DOC_SUMMARIZED_KINDS: &[&str] = &[
    MARKDOWN_FILE_KIND,
    MARKDOWN_SECTION_KIND,
    PAGED_DOC_KIND,
    PAGED_PAGE_KIND,
    PAGE_CHUNK_KIND,
];
pub use ids::{BlockPos, build_id, nest};
pub use registry::{NodeLookup, SlotResolution};
