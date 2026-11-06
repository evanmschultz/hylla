//! Doc builder: the markdown §6.9 section slug-chain.
//!
//! Markdown is a byte-addressable Tier-1 text format that routes through
//! bage's shared `ParserPort` per SPEC §6.6 — NOT through
//! [`crate::builder::docload`], which only handles non-byte-addressable
//! formats (PDF/EPUB) behind `hylla_doc::DocLoader`. This module builds the
//! containment tree of `doc.Section` nodes directly from bage's raw
//! Markdown CST, because `bage::inspect::outline`/`read_blocks` are EMPTY
//! for Markdown: tree-sitter-md's heading/section node kinds
//! (`"atx_heading"`, `"section"`) don't match bage's cross-grammar
//! declaration-kind substring set (`declaration`/`function`/`class`/...) —
//! verified empirically by parsing a markdown fixture through
//! `bage::inspect::outline` and observing zero symbols. tree-sitter-md
//! nests headings as `section` nodes whose byte range already IS the
//! heading's containment span (a `section`'s children include any nested
//! sub-`section`s), so [`collect_sections`] recovers the same
//! parent/ordinal shape [`crate::builder::ids::nest`] recovers for code
//! blocks, without needing that helper.
//!
//! Rename handling reuses [`crate::builder::registry`] as
//! [`crate::builder::code::CodeBuilder`] does: a slot is looked up by a
//! name-independent ordinal key and records the slug its heading's id owns, so
//! a heading retitled any number of times keeps its primary node id and mints
//! a `renamed-to` alias edge instead of orphaning any summary already attached
//! to it.

use std::collections::HashMap;

use bage::hashing::{XxHasher, norm_hash, raw_hash};
use bage::parser::{Adapter, Lang, Node as MdNode, ParseError, ParserPort as BageParserPort};
use bage::region::hash_region;
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, HashHex, Locator, LocatorError, Node, NodeCore,
    NodeId, NodeIdBuilder, Scope, SlugDeduper, Snapshot, SnapshotWindow, derive_slug,
};
use thiserror::Error;

use crate::builder::ids;
use crate::builder::registry::{self, NodeLookup, RecordedSlot, SlotIds};
use crate::plan::MintedKinds;

/// The markdown spine's two kinds, named because the prompt taxonomy keys on
/// them and a guard that re-spells them cannot notice a rename here.
pub const MARKDOWN_FILE_KIND: &str = "doc.File";
/// One heading's containment span. See [`MARKDOWN_FILE_KIND`].
pub const MARKDOWN_SECTION_KIND: &str = "doc.Section";

/// Errors building a [`DocBuildOutput`] from a Markdown file.
#[derive(Debug, Error)]
pub enum DocBuildError<E: std::error::Error + Send + Sync + 'static> {
    /// The file could not be read off disk.
    #[error("read {path}: {source}")]
    Read {
        path: Utf8PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// bage failed to parse the Markdown source.
    #[error("parse {path}: {source}")]
    Parse {
        path: Utf8PathBuf,
        #[source]
        source: ParseError,
    },
    /// A section's byte/line range was internally inconsistent.
    #[error("locator for section {title:?} in {path}: {source}")]
    Locator {
        path: Utf8PathBuf,
        title: String,
        #[source]
        source: LocatorError,
    },
    /// The registry's store-backed slot lookup failed.
    #[error("slot registry lookup failed: {0}")]
    Registry(#[source] E),
}

/// The nodes/edges one markdown file's [`DocBuilder::build_file`] call
/// produces, ready to fold into a `hylla_model::ChangeSet`.
#[derive(Debug, Default)]
pub struct DocBuildOutput {
    /// The file node, one node per heading section, and each section's
    /// `registry.SlotAnchor` bookkeeping row.
    pub nodes: Vec<Node>,
    /// `contains` (structural) and `renamed-to` (alias) edges.
    pub edges: Vec<Edge>,
}

/// Builds a markdown section chain against a store-backed slot registry —
/// see the module doc for why `R: NodeLookup` rather than a concrete
/// storage type.
pub struct DocBuilder<'r, R: NodeLookup> {
    reader: &'r R,
}

impl<'r, R: NodeLookup> DocBuilder<'r, R> {
    /// Builds a `DocBuilder` reading prior slot state through `reader`.
    pub fn new(reader: &'r R) -> Self {
        Self { reader }
    }

    /// Builds the file node, one node per heading section (nested per the
    /// Markdown containment tree), containment edges, and any rename alias
    /// edges for the markdown file at `file_path`.
    ///
    /// # Errors
    /// See [`DocBuildError`]'s variants.
    pub async fn build_file(
        &self,
        artifact: &ArtifactRef,
        version: Snapshot,
        axes: hylla_model::AxisWindows,
        file_path: &Utf8Path,
    ) -> Result<DocBuildOutput, DocBuildError<R::Error>> {
        self.build_file_in(artifact, version, axes, Utf8Path::new(""), file_path)
            .await
    }

    /// [`Self::build_file`] reading `root/file_path` while keying ids and
    /// locators on root-relative `file_path`.
    ///
    /// # Errors
    /// See [`DocBuildError`]'s variants.
    pub async fn build_file_in(
        &self,
        artifact: &ArtifactRef,
        version: Snapshot,
        axes: hylla_model::AxisWindows,
        root: &Utf8Path,
        file_path: &Utf8Path,
    ) -> Result<DocBuildOutput, DocBuildError<R::Error>> {
        let read_path = root.join(file_path);
        let src = std::fs::read(&read_path).map_err(|source| DocBuildError::Read {
            path: read_path.clone(),
            source,
        })?;
        self.build_bytes(artifact, version, axes, file_path, &src)
            .await
    }

    /// [`Self::build_file`] over `src`, the bytes of root-relative
    /// `file_path`.
    ///
    /// # Errors
    /// See [`DocBuildError`]'s variants.
    pub async fn build_bytes(
        &self,
        artifact: &ArtifactRef,
        version: Snapshot,
        axes: hylla_model::AxisWindows,
        file_path: &Utf8Path,
        src: &[u8],
    ) -> Result<DocBuildOutput, DocBuildError<R::Error>> {
        let sections = sections_of(file_path, src)?;
        self.build_sections(artifact, version, axes, file_path, src, &sections)
            .await
    }

    /// [`Self::build_bytes`] over `sections`, the heading sections already
    /// read off `src`, so an ingest builds from the one parse its counted
    /// parser made.
    ///
    /// # Errors
    /// See [`DocBuildError`]'s variants, minus the read and the parse.
    pub async fn build_sections(
        &self,
        artifact: &ArtifactRef,
        version: Snapshot,
        axes: hylla_model::AxisWindows,
        file_path: &Utf8Path,
        src: &[u8],
        sections: &[MarkdownSection],
    ) -> Result<DocBuildOutput, DocBuildError<R::Error>> {
        let hasher = XxHasher;
        // bage's XxHasher always emits a 16-char lowercase-hex xxh64 digest
        // — same internal invariant `crate::parser::FileParser` relies on.
        let file_raw_hash = HashHex::parse(raw_hash(&hasher, src))
            .expect("bage XxHasher always emits a well-formed 16-char hex digest");
        let file_norm_hash = HashHex::parse(norm_hash(&hasher, src))
            .expect("bage XxHasher always emits a well-formed 16-char hex digest");

        let scope = Scope::Artifact(artifact.clone());
        let file_segment = file_path.as_str().to_string();
        let file_id = NodeIdBuilder::new(artifact)
            .segment(file_segment.clone())
            .build();

        let mut out = DocBuildOutput::default();
        out.nodes
            .push(file_node(&file_id, &scope, &file_segment, version, axes));

        let mut dedup = SlugDeduper::new();
        let mut resolved_ids: Vec<NodeId> = Vec::with_capacity(sections.len());
        let mut resolved_segments: Vec<Vec<String>> = Vec::with_capacity(sections.len());

        for section in sections {
            let (parent_segments, parent_id): (Vec<String>, NodeId) = match section.parent {
                Some(p) => (resolved_segments[p].clone(), resolved_ids[p].clone()),
                None => (vec![file_segment.clone()], file_id.clone()),
            };

            let base_slug = derive_slug(&section.title);
            let dedup_scope = format!("{}#section", parent_segments.join("/"));
            let candidate_slug = dedup.next(&dedup_scope, &base_slug);

            let slot = SlotIds::new(
                artifact,
                &parent_segments,
                &format!("#section-{}", section.ordinal),
            );
            let prior = registry::read(self.reader, &scope, &slot)
                .await
                .map_err(DocBuildError::Registry)?;
            let stable_slug = prior.map_or_else(|| candidate_slug.clone(), |p| p.owns);
            let renamed_from = (stable_slug != candidate_slug).then(|| stable_slug.clone());

            out.nodes.extend(registry::rows(
                &slot,
                &scope,
                &RecordedSlot {
                    name: candidate_slug.clone(),
                    owns: stable_slug.clone(),
                },
                version,
                axes,
            ));

            let mut own_segments = parent_segments.clone();
            own_segments.push(stable_slug.clone());
            let id = ids::build_id(artifact, &own_segments);

            if renamed_from.is_some() {
                let mut naive_segments = parent_segments.clone();
                naive_segments.push(candidate_slug.clone());
                let naive_id = ids::build_id(artifact, &naive_segments);
                out.edges
                    .push(rename_edge(&id, &naive_id, &scope, version, axes));
            }

            let region_hash =
                HashHex::parse(hash_region(src, section.start_byte, section.end_byte))
                    .expect("bage region_hash is always a well-formed 16-char hex digest");
            let locator = Locator {
                file_path: file_path.to_owned(),
                start_byte: section.start_byte as u64,
                end_byte: section.end_byte as u64,
                start_line: section.start_line as u32,
                start_col: 0,
                end_line: section.end_line as u32,
                end_col: 0,
                region_hash,
                file_raw_hash: file_raw_hash.clone(),
                file_norm_hash: file_norm_hash.clone(),
            };
            locator
                .validate()
                .map_err(|source| DocBuildError::Locator {
                    path: file_path.to_owned(),
                    title: section.title.clone(),
                    source,
                })?;

            out.nodes.push(section_node(
                &id,
                &scope,
                &section.title,
                locator,
                version,
                axes,
            ));
            out.edges
                .push(contains_edge(&parent_id, &id, &scope, version, axes));

            resolved_segments.push(own_segments);
            resolved_ids.push(id);
        }

        Ok(out)
    }
}

/// The kinds [`DocBuilder::build_sections`] stores for `sections`, with
/// nothing written.
pub(crate) fn minted_kinds(sections: &[MarkdownSection]) -> MintedKinds {
    let mut kinds = MintedKinds::default();
    kinds.fixed.insert(MARKDOWN_FILE_KIND);
    if !sections.is_empty() {
        kinds.fixed.insert(MARKDOWN_SECTION_KIND);
    }
    kinds
}

/// Every heading section of `src`, in source order.
fn sections_of<E>(
    file_path: &Utf8Path,
    src: &[u8],
) -> Result<Vec<MarkdownSection>, DocBuildError<E>>
where
    E: std::error::Error + Send + Sync + 'static,
{
    markdown_sections(src).map_err(|source| DocBuildError::Parse {
        path: file_path.to_owned(),
        source,
    })
}

/// Every heading section of the Markdown `src`, in source order — the ONE
/// definition of a section, shared by ingest and by the GDD edit leg's
/// re-parse, so an edited file's sections are the sections ingest minted.
///
/// # Errors
/// bage's parse failure.
pub fn markdown_sections(src: &[u8]) -> Result<Vec<MarkdownSection>, ParseError> {
    sections_in(&Adapter::new(), src)
}

/// [`markdown_sections`], parsed through `parser`: an ingest passes its own
/// counted parser so every tree it builds is seen.
pub(crate) fn sections_in(
    parser: &impl BageParserPort,
    src: &[u8],
) -> Result<Vec<MarkdownSection>, ParseError> {
    let tree = parser.parse(Lang::Markdown, src)?;
    let mut sections = Vec::new();
    let mut counters: HashMap<Option<usize>, u32> = HashMap::new();
    collect_sections(&tree.root, src, None, &mut counters, &mut sections);
    Ok(sections)
}

/// One Markdown heading section discovered by [`collect_sections`]: its
/// containment parent (index into the same output `Vec`, or `None` for a
/// top-level section), its title text, its byte/line span (the WHOLE
/// section including any nested sub-sections, matching how
/// `crate::builder::ids::nest` treats an enclosing code block), and its
/// ordinal among sibling sections sharing that parent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownSection {
    /// Index of the enclosing section in the same output, `None` at the top.
    pub parent: Option<usize>,
    /// The heading text, trimmed — the section node's name.
    pub title: String,
    /// Inclusive start byte of the whole section.
    pub start_byte: usize,
    /// Exclusive end byte of the whole section, sub-sections included.
    pub end_byte: usize,
    /// 1-based first line.
    pub start_line: usize,
    /// 1-based last line.
    pub end_line: usize,
    /// Position among the sections sharing `parent`.
    pub ordinal: u32,
}

/// Recursively collects every `section` node under `node` into `out`, in
/// source order, tracking each one's containment parent by index into
/// `out` itself.
///
/// tree-sitter-md nests a heading's content AND any deeper sub-headings
/// inside one `section` node, so a `section`'s own children are exactly
/// "this heading's body, possibly containing further sections" — no
/// separate enclosure computation (like [`crate::builder::ids::nest`]'s
/// byte-range stack) is needed here.
fn collect_sections(
    node: &MdNode,
    src: &[u8],
    parent: Option<usize>,
    counters: &mut HashMap<Option<usize>, u32>,
    out: &mut Vec<MarkdownSection>,
) {
    for child in &node.children {
        if child.kind == "section" {
            // tree-sitter-md wraps ALL top-level content in a synthetic
            // "section" node, including any preamble text preceding the
            // first real heading (or the whole file, if headless). Such a
            // section has no `*_heading` child at all. Minting a
            // `doc.Section` for it would produce a phantom empty-slug node
            // and shift every real sibling's ordinal by one, so we skip the
            // node itself but still recurse into its children under the
            // SAME parent — any real headings nested inside a headless
            // preamble (not a real grammar shape today, but keeps this
            // correct if it ever occurs) are still discovered.
            match heading_title(child, src) {
                Some(title) => {
                    let ordinal = *counters.entry(parent).or_insert(0);
                    counters.insert(parent, ordinal + 1);
                    out.push(MarkdownSection {
                        parent,
                        title,
                        start_byte: child.start_byte,
                        end_byte: child.end_byte,
                        start_line: child.start_point.row + 1,
                        end_line: child.end_point.row + 1,
                        ordinal,
                    });
                    let this_index = out.len() - 1;
                    collect_sections(child, src, Some(this_index), counters, out);
                }
                None => collect_sections(child, src, parent, counters, out),
            }
        } else {
            collect_sections(child, src, parent, counters, out);
        }
    }
}

/// The heading title text for a `section` node: its first `*_heading`
/// child's `inline` grandchild, trimmed. `None` when the section has no
/// heading structure at all — the synthetic tree-sitter-md wrapper for
/// preamble/headless content, which [`collect_sections`] must skip rather
/// than mint as a phantom empty-slug `doc.Section` (see its doc comment).
fn heading_title(section: &MdNode, src: &[u8]) -> Option<String> {
    section
        .children
        .iter()
        .find(|c| c.kind.ends_with("heading"))
        .and_then(|heading| heading.children.iter().find(|c| c.kind == "inline"))
        .map(|inline| node_text(inline, src))
}

/// The raw source text of `n`, bounds-guarded and trimmed; empty when the
/// node's byte range does not fit `src`.
fn node_text(n: &MdNode, src: &[u8]) -> String {
    if n.end_byte < n.start_byte || n.end_byte > src.len() {
        return String::new();
    }
    String::from_utf8_lossy(&src[n.start_byte..n.end_byte])
        .trim()
        .to_string()
}

fn file_node(
    id: &NodeId,
    scope: &Scope,
    file_segment: &str,
    version: Snapshot,
    axes: hylla_model::AxisWindows,
) -> Node {
    Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: MARKDOWN_FILE_KIND.into(),
            name: file_segment.into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(version),
        axes,
        enrichment: None,
    }
}

fn section_node(
    id: &NodeId,
    scope: &Scope,
    title: &str,
    locator: Locator,
    version: Snapshot,
    axes: hylla_model::AxisWindows,
) -> Node {
    Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: MARKDOWN_SECTION_KIND.into(),
            name: title.into(),
            locator: Some(locator),
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(version),
        axes,
        enrichment: None,
    }
}

fn contains_edge(
    from: &NodeId,
    to: &NodeId,
    scope: &Scope,
    version: Snapshot,
    axes: hylla_model::AxisWindows,
) -> Edge {
    Edge {
        from: from.clone(),
        to: to.clone(),
        edge_family: EdgeFamily::Contains,
        relation_kind: None,
        scope: scope.clone(),
        algo_provenance: "hylla-ingest.doc_builder@0.1.0".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(version),
        axes,
    }
}

fn rename_edge(
    from: &NodeId,
    to: &NodeId,
    scope: &Scope,
    version: Snapshot,
    axes: hylla_model::AxisWindows,
) -> Edge {
    Edge {
        from: from.clone(),
        to: to.clone(),
        // Rename-alias edge (§6.9) — see code builder's rename_edge note.
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("renamed-to".into()),
        scope: scope.clone(),
        algo_provenance: "hylla-ingest.doc_rename_registry@0.1.0".into(),
        confidence: 0.8,
        confidence_tier: ConfidenceTier::Inferred,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(version),
        axes,
    }
}
