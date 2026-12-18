//! Doc builder: the markdown section slug-chain.
//!
//! Markdown is a byte-addressable Tier-1 text format that routes through
//! bage's shared `ParserPort` — NOT through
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
//! sub-`section`s), so `collect_sections` recovers the same
//! parent shape [`crate::builder::ids::nest`] recovers for code blocks,
//! without needing that helper.
//!
//! A heading's id is its path, as a declaration's is in
//! [`crate::builder::code::CodeBuilder`]: its parent's id plus the slug its
//! current title mints. A retitled heading therefore gets a new id: the old
//! one closes and the new one opens, and its children move with it.
//!
//! The text no section holds (the whole file when it has no heading, the
//! text above the first heading otherwise) is the file's own. It is cut as
//! plain text is ([`crate::builder::plain`]), at the declared size, into
//! `plain-text.Chunk` nodes under the file, so it can be found and an edit to
//! it reaches the file's summary. A stretch of whitespace alone gives no
//! chunk. A stretch that is not UTF-8 gives no chunk either: the file's
//! sections are still built, and the ingest names the file as not text.

use bage::hashing::{XxHasher, norm_hash, raw_hash};
use bage::parser::{Adapter, Lang, Node as MdNode, ParseError, ParserPort as BageParserPort, Tree};
use bage::region::hash_region;
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, HashHex, Locator, LocatorError, Node, NodeCore,
    NodeId, NodeIdBuilder, Scope, SlugDeduper, Snapshot, SnapshotWindow, derive_slug,
};
use thiserror::Error;

use crate::builder::ids;
use crate::builder::plain::{self, PLAIN_TEXT_CHUNK_KIND, TextRouteError};
use crate::plan::MintedKinds;
use crate::split::SplitSize;

/// The markdown spine's two kinds, named because the prompt taxonomy keys on
/// them and a guard that re-spells them cannot notice a rename here.
pub const MARKDOWN_FILE_KIND: &str = "doc.File";
/// One heading's containment span. See [`MARKDOWN_FILE_KIND`].
pub const MARKDOWN_SECTION_KIND: &str = "doc.Section";

/// Errors building a [`DocBuildOutput`] from a Markdown file.
#[derive(Debug, Error)]
pub enum DocBuildError {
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
    /// bage could not read the links of the parsed Markdown.
    #[error("links of {path}: {source}")]
    Links {
        path: Utf8PathBuf,
        #[source]
        source: bage::inspect::InspectError,
    },
    /// The text no section holds could not be cut as plain text.
    #[error(transparent)]
    Text(#[from] TextRouteError),
    /// A chunk of the text no section holds would carry a heading section's
    /// id: two nodes cannot share one.
    #[error(
        "{path}: the text outside every section cuts into chunk {id}, which a heading's section already is: retitle that heading"
    )]
    ChunkIdTaken { path: Utf8PathBuf, id: NodeId },
}

/// The nodes/edges one markdown file's [`DocBuilder::build_file`] call
/// produces, ready to fold into a `hylla_model::ChangeSet`.
#[derive(Debug, Default)]
pub struct DocBuildOutput {
    /// The file node, one node per heading section, and one
    /// `plain-text.Chunk` node per piece of the text no section holds.
    pub nodes: Vec<Node>,
    /// Some text no section holds is not UTF-8: it gave no chunk, and the
    /// ingest names the file as not text.
    pub outside_not_text: bool,
    /// `contains` (structural) edges.
    pub edges: Vec<Edge>,
    /// Each heading section's node id, in the order of the sections built.
    pub section_ids: Vec<NodeId>,
}

/// Builds a markdown section chain, and cuts the text no section holds into
/// plain-text chunks. It reads no prior state: every id is the heading's path
/// or the chunk's number.
#[derive(Debug, Clone, Copy)]
pub struct DocBuilder {
    /// The size the text no section holds is cut at.
    size: SplitSize,
}

impl DocBuilder {
    /// Builds a `DocBuilder` that cuts the text no section holds at `size`.
    pub fn new(size: SplitSize) -> Self {
        Self { size }
    }

    /// Builds the file node, one node per heading section (nested per the
    /// Markdown containment tree), one chunk node per piece of the text no
    /// section holds, and containment edges for the markdown file at
    /// `file_path`.
    ///
    /// # Errors
    /// See [`DocBuildError`]'s variants.
    pub fn build_file(
        &self,
        artifact: &ArtifactRef,
        version: Snapshot,
        file_path: &Utf8Path,
    ) -> Result<DocBuildOutput, DocBuildError> {
        self.build_file_in(artifact, version, Utf8Path::new(""), file_path)
    }

    /// [`Self::build_file`] reading `root/file_path` while keying ids and
    /// locators on root-relative `file_path`.
    ///
    /// # Errors
    /// See [`DocBuildError`]'s variants.
    pub fn build_file_in(
        &self,
        artifact: &ArtifactRef,
        version: Snapshot,
        root: &Utf8Path,
        file_path: &Utf8Path,
    ) -> Result<DocBuildOutput, DocBuildError> {
        let read_path = root.join(file_path);
        let src = std::fs::read(&read_path).map_err(|source| DocBuildError::Read {
            path: read_path.clone(),
            source,
        })?;
        self.build_bytes(artifact, version, file_path, &src)
    }

    /// [`Self::build_file`] over `src`, the bytes of root-relative
    /// `file_path`.
    ///
    /// # Errors
    /// See [`DocBuildError`]'s variants.
    pub fn build_bytes(
        &self,
        artifact: &ArtifactRef,
        version: Snapshot,
        file_path: &Utf8Path,
        src: &[u8],
    ) -> Result<DocBuildOutput, DocBuildError> {
        let sections = sections_of(file_path, src)?;
        self.build_sections(artifact, version, file_path, src, &sections)
    }

    /// [`Self::build_bytes`] over `sections`, the heading sections already
    /// read off `src`, so an ingest builds from the one parse its counted
    /// parser made.
    ///
    /// # Errors
    /// See [`DocBuildError`]'s variants, minus the read and the parse.
    pub fn build_sections(
        &self,
        artifact: &ArtifactRef,
        version: Snapshot,
        file_path: &Utf8Path,
        src: &[u8],
        sections: &[MarkdownSection],
    ) -> Result<DocBuildOutput, DocBuildError> {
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
            .push(file_node(&file_id, &scope, &file_segment, version));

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
            let slug = dedup.next(&dedup_scope, &base_slug);

            let mut own_segments = parent_segments.clone();
            own_segments.push(slug);
            let id = ids::build_id(artifact, &own_segments);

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

            out.nodes
                .push(section_node(&id, &scope, &section.title, locator, version));
            out.edges
                .push(contains_edge(&parent_id, &id, &scope, version));

            resolved_segments.push(own_segments);
            resolved_ids.push(id);
        }

        let own = own_text(src, sections);
        out.outside_not_text = own.not_text;
        let chunks = plain::plain_text_chunks_of(
            artifact,
            version,
            file_path,
            src,
            &own.chunked,
            self.size,
        )?;
        if let Some(taken) = chunks
            .nodes
            .iter()
            .find(|chunk| resolved_ids.contains(&chunk.core.id))
        {
            return Err(DocBuildError::ChunkIdTaken {
                path: file_path.to_owned(),
                id: taken.core.id.clone(),
            });
        }
        out.nodes.extend(chunks.nodes);
        out.edges.extend(chunks.edges);

        out.section_ids = resolved_ids;
        Ok(out)
    }
}

/// The byte ranges of a file `len` bytes long that no section of `sections`
/// holds, in order: the whole file when it has no heading, else the text
/// above the first heading and any stretch after or between the top-level
/// sections. None is empty.
fn outside_sections(len: usize, sections: &[MarkdownSection]) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut at = 0;
    for section in sections.iter().filter(|s| s.parent.is_none()) {
        if section.start_byte > at {
            ranges.push(at..section.start_byte.min(len));
        }
        at = at.max(section.end_byte);
    }
    if at < len {
        ranges.push(at..len);
    }
    ranges
}

/// The kinds [`DocBuilder::build_sections`] stores for `src` and its
/// `sections`, with nothing written.
pub(crate) fn minted_kinds(src: &[u8], sections: &[MarkdownSection]) -> MintedKinds {
    let mut kinds = MintedKinds::default();
    kinds.fixed.insert(MARKDOWN_FILE_KIND);
    if !sections.is_empty() {
        kinds.fixed.insert(MARKDOWN_SECTION_KIND);
    }
    if !own_text(src, sections).chunked.is_empty() {
        kinds.fixed.insert(PLAIN_TEXT_CHUNK_KIND);
    }
    kinds
}

/// The text no section holds, sorted for cutting.
#[derive(Debug, Default)]
struct OwnText {
    /// The stretches cut into chunks: UTF-8, and not whitespace alone.
    chunked: Vec<std::ops::Range<usize>>,
    /// Some stretch is not UTF-8, so it gives no chunk.
    not_text: bool,
}

/// The stretches of `src` no section of `sections` holds, as
/// [`outside_sections`] finds them: a stretch of whitespace alone holds
/// nothing to find, summarize or embed, and one that is not UTF-8 cannot be
/// cut as text, so neither is chunked.
fn own_text(src: &[u8], sections: &[MarkdownSection]) -> OwnText {
    let mut own = OwnText::default();
    for range in outside_sections(src.len(), sections) {
        match std::str::from_utf8(&src[range.clone()]) {
            Ok(text) if text.trim().is_empty() => {}
            Ok(_) => own.chunked.push(range),
            Err(_) => own.not_text = true,
        }
    }
    own
}

/// Every heading section of `src`, in source order.
fn sections_of(file_path: &Utf8Path, src: &[u8]) -> Result<Vec<MarkdownSection>, DocBuildError> {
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
    Ok(sections_of_tree(&tree, src))
}

/// Every heading section of `tree`, the Markdown `src` parsed, in source
/// order.
pub(crate) fn sections_of_tree(tree: &Tree, src: &[u8]) -> Vec<MarkdownSection> {
    let mut sections = Vec::new();
    collect_sections(&tree.root, src, None, &mut sections);
    sections
}

/// Which attribute of an `<a>` element names an [`HtmlAnchor`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnchorAttribute {
    /// `<a id="…">`.
    Id,
    /// `<a name="…">`.
    Name,
}

/// One HTML anchor written in a Markdown file: a non-empty `id` or `name`
/// attribute of an `<a>` element, which GitHub keeps and a fragment link
/// scrolls to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HtmlAnchor {
    /// Which attribute holds the value.
    pub(crate) attribute: AnchorAttribute,
    /// The attribute's value as written.
    pub(crate) value: String,
    /// The byte whose block the anchor names: the first byte of the heading
    /// it stands directly above, or else the anchor's own first byte.
    pub(crate) marks: usize,
}

/// Every HTML anchor of `tree`, the Markdown `src` parsed, in source order;
/// `sections` are its heading sections, as [`sections_of_tree`] reads them.
///
/// The block grammar gives raw HTML two homes: an `html_block` node, and the
/// text of an `inline` node (or a table cell), where inline HTML stays plain
/// bytes. Both are read here, and nothing else, so an anchor inside a fenced
/// or indented code block is never seen. In inline text a code span is
/// skipped, and so is a backslash-escaped `<`; an HTML comment is skipped in
/// both.
///
/// An anchor marks the heading below it when only blank lines and other
/// `<a>` tags stand between them and nothing but `<a>` tags precede it on
/// its own line: the usual way to give a heading a lasting name.
pub(crate) fn html_anchors_of_tree(
    tree: &Tree,
    src: &[u8],
    sections: &[MarkdownSection],
) -> Vec<HtmlAnchor> {
    let mut tags = Vec::new();
    collect_anchor_tags(&tree.root, src, &mut tags);
    let mut out = Vec::new();
    for tag in tags {
        let marks = heading_below(src, sections, tag.start, tag.end).unwrap_or(tag.start);
        out.extend(
            tag.anchors
                .into_iter()
                .map(|(attribute, value)| HtmlAnchor {
                    attribute,
                    value,
                    marks,
                }),
        );
    }
    out
}

/// One `<a>` opening tag that holds at least one anchor, by its bytes.
struct AnchorTag {
    start: usize,
    end: usize,
    anchors: Vec<(AnchorAttribute, String)>,
}

fn collect_anchor_tags(node: &MdNode, src: &[u8], out: &mut Vec<AnchorTag>) {
    match node.kind.as_str() {
        // A table cell holds its inline content directly.
        "inline" | "pipe_table_cell" => scan_node(node, src, true, out),
        "html_block" => scan_node(node, src, false, out),
        _ => {
            for child in &node.children {
                collect_anchor_tags(child, src, out);
            }
        }
    }
}

/// Scans the bytes of `node` without its named children (a block quote's
/// `>` or a list item's indent on each line after the first), so a code span
/// or a tag that runs across such a line still reads whole.
fn scan_node(node: &MdNode, src: &[u8], inline: bool, out: &mut Vec<AnchorTag>) {
    let mut text = Vec::new();
    // (offset in `text`, offset in `src`) where each kept piece starts.
    let mut pieces: Vec<(usize, usize)> = Vec::new();
    let mut keep = |start: usize, end: usize| {
        if let Some(bytes) = src.get(start..end).filter(|b| !b.is_empty()) {
            pieces.push((text.len(), start));
            text.extend_from_slice(bytes);
        }
    };
    let mut at = node.start_byte;
    for child in node.children.iter().filter(|c| c.named) {
        keep(at, child.start_byte);
        at = child.end_byte;
    }
    keep(at, node.end_byte);
    let to_src = |offset: usize| {
        let piece = pieces
            .partition_point(|&(t, _)| t <= offset)
            .saturating_sub(1);
        pieces.get(piece).map_or(offset, |&(t, s)| s + offset - t)
    };
    for tag in scan_anchor_tags(&text, inline) {
        out.push(AnchorTag {
            start: to_src(tag.start),
            end: to_src(tag.end - 1) + 1,
            anchors: tag.anchors,
        });
    }
}

/// Every `<a>` opening tag of `text` that holds an anchor, by offsets in
/// `text`. `inline` is true for Markdown inline text, where a
/// code span and a backslash escape hide what they hold; raw HTML has
/// neither.
fn scan_anchor_tags(text: &[u8], inline: bool) -> Vec<AnchorTag> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < text.len() {
        match text[at] {
            b'\\' if inline && text.get(at + 1).is_some_and(u8::is_ascii_punctuation) => at += 2,
            b'`' if inline => at = past_code_span(text, at),
            b'<' if text[at..].starts_with(b"<!--") => {
                at = find(text, at + 4, b"-->").map_or(text.len(), |end| end + 3);
            }
            b'<' => match html_tag(text, at) {
                Some(tag) => {
                    let anchors = tag.anchors();
                    if !anchors.is_empty() {
                        out.push(AnchorTag {
                            start: at,
                            end: tag.end,
                            anchors,
                        });
                    }
                    at = tag.end;
                }
                None => at += 1,
            },
            _ => at += 1,
        }
    }
    out
}

/// Where the code span opening at `at` ends: past the next backtick run of
/// the same length, or past the opening run alone when none closes it, which
/// then reads as plain backticks (CommonMark's rule).
fn past_code_span(text: &[u8], at: usize) -> usize {
    let run = |from: usize| text[from..].iter().take_while(|&&b| b == b'`').count();
    let open = run(at);
    let mut from = at + open;
    while let Some(next) = text[from..]
        .iter()
        .position(|&b| b == b'`')
        .map(|p| from + p)
    {
        let close = run(next);
        if close == open {
            return next + close;
        }
        from = next + close;
    }
    at + open
}

fn find(text: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    text.get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| from + p)
}

/// One HTML tag as CommonMark reads raw HTML: an opening tag with its
/// attributes, or a closing tag.
struct HtmlTag<'t> {
    end: usize,
    name: &'t [u8],
    closing: bool,
    attributes: Vec<(&'t [u8], Option<&'t [u8]>)>,
}

impl HtmlTag<'_> {
    /// The anchors an `<a>` opening tag holds, in attribute order. A
    /// repeated attribute keeps its first value and an empty value names
    /// nothing, as a browser reads them.
    fn anchors(&self) -> Vec<(AnchorAttribute, String)> {
        if self.closing || !self.name.eq_ignore_ascii_case(b"a") {
            return Vec::new();
        }
        let mut seen = Vec::new();
        let mut out = Vec::new();
        for &(name, value) in &self.attributes {
            let attribute = if name.eq_ignore_ascii_case(b"id") {
                AnchorAttribute::Id
            } else if name.eq_ignore_ascii_case(b"name") {
                AnchorAttribute::Name
            } else {
                continue;
            };
            if seen.contains(&attribute) {
                continue;
            }
            seen.push(attribute);
            if let Some(value) = value.filter(|v| !v.is_empty()) {
                out.push((attribute, String::from_utf8_lossy(value).into_owned()));
            }
        }
        out
    }
}

fn is_html_space(b: &u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c')
}

/// The HTML tag that opens at `at` (a `<`), or `None` when the bytes there
/// are no tag, by CommonMark's grammar of an open tag and a closing tag.
fn html_tag(text: &[u8], at: usize) -> Option<HtmlTag<'_>> {
    let mut i = at + 1;
    let closing = text.get(i) == Some(&b'/');
    if closing {
        i += 1;
    }
    let name_start = i;
    if !text.get(i)?.is_ascii_alphabetic() {
        return None;
    }
    while text
        .get(i)
        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'-')
    {
        i += 1;
    }
    let name = &text[name_start..i];
    let mut attributes = Vec::new();
    loop {
        let gap = i;
        while text.get(i).is_some_and(is_html_space) {
            i += 1;
        }
        match text.get(i)? {
            b'>' => {
                return Some(HtmlTag {
                    end: i + 1,
                    name,
                    closing,
                    attributes,
                });
            }
            b'/' if !closing && text.get(i + 1) == Some(&b'>') => {
                return Some(HtmlTag {
                    end: i + 2,
                    name,
                    closing,
                    attributes,
                });
            }
            _ if closing || i == gap => return None,
            b if b.is_ascii_alphabetic() || matches!(b, b'_' | b':') => {}
            _ => return None,
        }
        let attribute_start = i;
        while text
            .get(i)
            .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
        {
            i += 1;
        }
        let attribute = &text[attribute_start..i];
        let after_name = i;
        while text.get(i).is_some_and(is_html_space) {
            i += 1;
        }
        if text.get(i) != Some(&b'=') {
            i = after_name;
            attributes.push((attribute, None));
            continue;
        }
        i += 1;
        while text.get(i).is_some_and(is_html_space) {
            i += 1;
        }
        let value = match *text.get(i)? {
            quote @ (b'"' | b'\'') => {
                let start = i + 1;
                let len = text.get(start..)?.iter().position(|&b| b == quote)?;
                i = start + len + 1;
                &text[start..start + len]
            }
            _ => {
                let start = i;
                while text.get(i).is_some_and(|b| {
                    !is_html_space(b) && !matches!(b, b'"' | b'\'' | b'=' | b'<' | b'>' | b'`')
                }) {
                    i += 1;
                }
                if i == start {
                    return None;
                }
                &text[start..i]
            }
        };
        attributes.push((attribute, Some(value)));
    }
}

/// `text`, a heading's inline Markdown, with its raw HTML dropped and its
/// character references decoded: each tag [`html_tag`] reads (opening,
/// closing or self-closing) and each closed HTML comment goes, and each
/// reference [`char_reference`] reads becomes its character. The text
/// between tags stays, and a code span or a backslash escape is kept as
/// written, so what it holds is never read as a tag or a reference. GitHub
/// makes a heading's anchor from the heading's rendered text, which holds no
/// tag and no reference.
pub(crate) fn heading_text(text: &str) -> String {
    drop_inline_html(text, true)
}

/// `text`, a heading's inline Markdown, with its raw HTML dropped as
/// [`heading_text`] drops it, and its character references kept as written:
/// the text of a section's title. A heading's anchor is not made from it but
/// from the text as written ([`MarkdownSection::anchor_text`]), since a
/// title is trimmed and GitHub keeps the space beside a dropped tag.
fn without_inline_html(text: &str) -> String {
    drop_inline_html(text, false)
}

/// [`heading_text`], decoding character references only when `decode`.
fn drop_inline_html(text: &str, decode: bool) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let dropped_to = match bytes[at] {
            b'<' if bytes[at..].starts_with(b"<!--") => {
                find(bytes, at + 4, b"-->").map(|end| end + 3)
            }
            b'<' => html_tag(bytes, at).map(|tag| tag.end),
            _ => None,
        };
        if let Some(end) = dropped_to {
            at = end;
            continue;
        }
        if let Some((decoded, end)) = char_reference(bytes, at).filter(|_| decode) {
            out.extend_from_slice(decoded.encode_utf8(&mut [0; 4]).as_bytes());
            at = end;
            continue;
        }
        let kept_to = match bytes[at] {
            b'\\' if bytes.get(at + 1).is_some_and(u8::is_ascii_punctuation) => at + 2,
            b'`' => past_code_span(bytes, at),
            _ => at + 1,
        };
        out.extend_from_slice(&bytes[at..kept_to]);
        at = kept_to;
    }
    // Every cut falls before a `<` or `&`, or after a `>` or `;`, so the
    // kept bytes are whole characters.
    String::from_utf8_lossy(&out).into_owned()
}

/// `text` with each character reference [`char_reference`] reads decoded,
/// as HTML reads an attribute's value.
pub(crate) fn decode_char_refs(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut kept_from = 0;
    let mut at = 0;
    while at < bytes.len() {
        match char_reference(bytes, at) {
            Some((decoded, end)) => {
                out.push_str(&text[kept_from..at]);
                out.push(decoded);
                at = end;
                kept_from = end;
            }
            None => at += 1,
        }
    }
    out.push_str(&text[kept_from..]);
    out
}

/// The character the reference at `text[at]` names, and the byte after its
/// `;`, as CommonMark reads one: `&#` and 1 to 7 digits, `&#x` and 1 to 6
/// hex digits, or `&` and a name of [`NAMED_REFERENCES`]. A number that
/// names no character, or zero, gives U+FFFD. `None` when no reference
/// starts at `at`, so the `&` stays as written.
fn char_reference(text: &[u8], at: usize) -> Option<(char, usize)> {
    let rest = text.get(at..)?.strip_prefix(b"&")?;
    let semicolon = rest.iter().take(33).position(|&b| b == b';')?;
    let body = std::str::from_utf8(&rest[..semicolon]).ok()?;
    let end = at + 1 + semicolon + 1;
    let number = |digits: &str, radix: u32, most: usize| -> Option<char> {
        if digits.is_empty() || digits.len() > most || !digits.chars().all(|c| c.is_digit(radix)) {
            return None;
        }
        let named = u32::from_str_radix(digits, radix)
            .ok()
            .filter(|&n| n != 0)
            .and_then(char::from_u32);
        Some(named.unwrap_or(char::REPLACEMENT_CHARACTER))
    };
    let decoded = match body.strip_prefix('#') {
        Some(hex) if hex.starts_with(['x', 'X']) => number(&hex[1..], 16, 6)?,
        Some(decimal) => number(decimal, 10, 7)?,
        None => NAMED_REFERENCES
            .iter()
            .find(|(name, _)| *name == body)
            .map(|(_, c)| *c)?,
    };
    Some((decoded, end))
}

/// The named character references [`char_reference`] decodes: the ones a
/// heading most often holds. HTML names over two thousand; a name not listed
/// here stays as written (card
/// 2c3c83d3-9de5-40e0-ad26-522b7e34a312).
const NAMED_REFERENCES: &[(&str, char)] = &[
    ("amp", '&'),
    ("lt", '<'),
    ("gt", '>'),
    ("quot", '"'),
    ("apos", '\''),
    ("nbsp", '\u{a0}'),
    ("ndash", '\u{2013}'),
    ("mdash", '\u{2014}'),
    ("hellip", '\u{2026}'),
    ("lsquo", '\u{2018}'),
    ("rsquo", '\u{2019}'),
    ("ldquo", '\u{201c}'),
    ("rdquo", '\u{201d}'),
    ("laquo", '\u{ab}'),
    ("raquo", '\u{bb}'),
    ("middot", '\u{b7}'),
    ("bull", '\u{2022}'),
    ("times", '\u{d7}'),
    ("copy", '\u{a9}'),
    ("reg", '\u{ae}'),
    ("trade", '\u{2122}'),
    ("rarr", '\u{2192}'),
    ("larr", '\u{2190}'),
    ("harr", '\u{2194}'),
    ("uarr", '\u{2191}'),
    ("darr", '\u{2193}'),
];

/// The first byte of the heading the anchor tag at `start..end` stands
/// directly above, or `None` when other text stands between them or before
/// the tag on its line.
fn heading_below(
    src: &[u8],
    sections: &[MarkdownSection],
    start: usize,
    end: usize,
) -> Option<usize> {
    let line_start = src[..start]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |newline| newline + 1);
    let heading = sections.iter().find(|s| s.start_byte >= end)?.start_byte;
    (only_anchor_markup(&src[line_start..start]) && only_anchor_markup(&src[end..heading]))
        .then_some(heading)
}

/// Whether `text` holds nothing but white space and `<a>` tags, opening or
/// closing.
fn only_anchor_markup(text: &[u8]) -> bool {
    let mut at = 0;
    while at < text.len() {
        if is_html_space(&text[at]) {
            at += 1;
            continue;
        }
        match html_tag(text, at) {
            Some(tag) if tag.name.eq_ignore_ascii_case(b"a") => at = tag.end,
            _ => return false,
        }
    }
    true
}

/// One Markdown heading section discovered by `collect_sections`: its
/// containment parent (index into the same output `Vec`, or `None` for a
/// top-level section), its title text, its byte/line span (the WHOLE
/// section including any nested sub-sections, matching how
/// `crate::builder::ids::nest` treats an enclosing code block).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownSection {
    /// Index of the enclosing section in the same output, `None` at the top.
    pub parent: Option<usize>,
    /// The heading text with its raw HTML dropped, trimmed — the section
    /// node's name.
    pub title: String,
    /// The heading text as written, trimmed: the text its GitHub anchor is
    /// made from (`crate::doc_links::github_slug`). Never stored.
    pub(crate) anchor_text: String,
    /// Inclusive start byte of the whole section.
    pub start_byte: usize,
    /// Exclusive end byte of the whole section, sub-sections included.
    pub end_byte: usize,
    /// 1-based first line.
    pub start_line: usize,
    /// 1-based last line.
    pub end_line: usize,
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
    out: &mut Vec<MarkdownSection>,
) {
    for child in &node.children {
        if child.kind == "section" {
            // tree-sitter-md wraps ALL top-level content in a synthetic
            // "section" node, including any preamble text preceding the
            // first real heading (or the whole file, if headless). Such a
            // section has no `*_heading` child at all. Minting a
            // `doc.Section` for it would produce a phantom empty-slug node,
            // so we skip the
            // node itself but still recurse into its children under the
            // SAME parent — any real headings nested inside a headless
            // preamble (not a real grammar shape today, but keeps this
            // correct if it ever occurs) are still discovered.
            match heading_title(child, src) {
                Some((title, anchor_text)) => {
                    out.push(MarkdownSection {
                        parent,
                        title,
                        anchor_text,
                        start_byte: child.start_byte,
                        end_byte: child.end_byte,
                        start_line: child.start_point.row + 1,
                        end_line: child.end_point.row + 1,
                    });
                    let this_index = out.len() - 1;
                    collect_sections(child, src, Some(this_index), out);
                }
                None => collect_sections(child, src, parent, out),
            }
        } else {
            collect_sections(child, src, parent, out);
        }
    }
}

/// The heading title text for a `section` node, and its anchor text: its
/// first `*_heading` child's `inline` grandchild, as written and trimmed,
/// is the anchor text; the title is that text with its raw HTML dropped
/// ([`without_inline_html`]) and trimmed, or the text as written when that
/// leaves nothing, since a section's name is never empty. `None` when the section has no
/// heading structure at all — the synthetic tree-sitter-md wrapper for
/// preamble/headless content, which [`collect_sections`] must skip rather
/// than mint as a phantom empty-slug `doc.Section` (see its doc comment).
fn heading_title(section: &MdNode, src: &[u8]) -> Option<(String, String)> {
    section
        .children
        .iter()
        .find(|c| c.kind.ends_with("heading"))
        .and_then(|heading| heading.children.iter().find(|c| c.kind == "inline"))
        .map(|inline| {
            let raw = node_text(inline, src);
            let title = without_inline_html(&raw).trim().to_owned();
            let title = if title.is_empty() { raw.clone() } else { title };
            (title, raw)
        })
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

fn file_node(id: &NodeId, scope: &Scope, file_segment: &str, version: Snapshot) -> Node {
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
        enrichment: None,
        position: None,
    }
}

fn section_node(
    id: &NodeId,
    scope: &Scope,
    title: &str,
    locator: Locator,
    version: Snapshot,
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
        enrichment: None,
        position: None,
    }
}

fn contains_edge(from: &NodeId, to: &NodeId, scope: &Scope, version: Snapshot) -> Edge {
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
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// The anchors of `src` as `id=value` or `name=value`, in source order.
    fn anchors(src: &str) -> Vec<String> {
        let tree = Adapter::new()
            .parse(Lang::Markdown, src.as_bytes())
            .expect("parse");
        let sections = sections_of_tree(&tree, src.as_bytes());
        html_anchors_of_tree(&tree, src.as_bytes(), &sections)
            .into_iter()
            .map(|a| match a.attribute {
                AnchorAttribute::Id => format!("id={}", a.value),
                AnchorAttribute::Name => format!("name={}", a.value),
            })
            .collect()
    }

    #[test]
    fn an_html_anchor_is_an_id_or_name_of_an_a_element_outside_code() {
        let cases: &[(&str, &str, &[&str])] = &[
            ("double quotes", "<a id=\"x\"></a>\n", &["id=x"]),
            ("single quotes", "<a id='x'></a>\n", &["id=x"]),
            ("unquoted", "<a id=x></a>\n", &["id=x"]),
            ("name", "<a name=\"x\"></a>\n", &["name=x"]),
            (
                "name and id on one tag, in attribute order",
                "<a name=\"n\" id=\"i\"></a>\n",
                &["name=n", "id=i"],
            ),
            ("tag and attribute case", "<A ID=\"x\"></A>\n", &["id=x"]),
            (
                "another attribute first",
                "<a href=\"#y\" class=c id=\"x\">y</a>\n",
                &["id=x"],
            ),
            ("self-closing", "<a id=\"x\"/>\n", &["id=x"]),
            (
                "inline in a paragraph",
                "Text <a id=\"x\"></a> more.\n",
                &["id=x"],
            ),
            (
                "two on one line",
                "<a id=\"a\"></a><a name=\"b\"></a>\n",
                &["id=a", "name=b"],
            ),
            ("in a heading", "## <a id=\"h\"></a>Title\n", &["id=h"]),
            (
                "in an HTML block",
                "<div>\n<a id=\"x\"></a>\n</div>\n",
                &["id=x"],
            ),
            (
                "in a table cell",
                "| a |\n|---|\n| <a id=\"x\"></a> |\n",
                &["id=x"],
            ),
            ("in a block quote", "> <a id=\"q\"></a>\n", &["id=q"]),
            (
                "a value keeps its case",
                "<a id=\"Mixed\"></a>\n",
                &["id=Mixed"],
            ),
            (
                "a repeated attribute keeps its first value",
                "<a id=\"a\" id=\"b\"></a>\n",
                &["id=a"],
            ),
            (
                "an unclosed backtick is plain text",
                "`<a id=\"x\"></a>\n",
                &["id=x"],
            ),
            (
                "a fenced code block hides it",
                "```\n<a id=\"x\"></a>\n```\n",
                &[],
            ),
            (
                "a tilde fence hides it",
                "~~~html\n<a id=\"x\"></a>\n~~~\n",
                &[],
            ),
            (
                "an indented code block hides it",
                "Text.\n\n    <a id=\"x\"></a>\n",
                &[],
            ),
            ("a code span hides it", "`<a id=\"x\"></a>`\n", &[]),
            (
                "a double-backtick code span hides it",
                "`` <a id=\"x\"> ` ``\n",
                &[],
            ),
            ("a backslash escape hides it", "\\<a id=\"x\"></a>\n", &[]),
            (
                "an HTML comment hides it",
                "<!-- <a id=\"x\"></a> -->\n",
                &[],
            ),
            (
                "an inline comment hides it",
                "Text <!-- <a id=\"x\"></a> --> more.\n",
                &[],
            ),
            ("an id on another element", "<span id=\"x\"></span>\n", &[]),
            ("a longer tag name", "<abbr id=\"x\">X</abbr>\n", &[]),
            ("an empty id", "<a id=\"\"></a>\n", &[]),
            ("an id with no value", "<a id></a>\n", &[]),
            ("an unclosed quote is no tag", "<a id=\"x></a>\n", &[]),
        ];
        for (name, src, want) in cases {
            assert_eq!(anchors(src), *want, "{name}");
        }
    }

    fn size(chars: usize) -> SplitSize {
        SplitSize::declared(std::num::NonZeroUsize::new(chars).expect("positive"))
    }

    fn built(src: &str, chars: usize) -> DocBuildOutput {
        DocBuilder::new(size(chars))
            .build_bytes(
                &ArtifactRef::new("example/doc", "main").expect("artifact"),
                Snapshot::committed(1).expect("snapshot"),
                Utf8Path::new("notes.md"),
                src.as_bytes(),
            )
            .expect("build markdown")
    }

    /// The text no section holds is cut into plain-text chunks under the file:
    /// each holds its own bytes and line span, carries the plain-text label,
    /// and together with the top-level sections the chunks tile the file.
    #[test]
    fn the_text_no_section_holds_is_cut_into_chunks_under_the_file() {
        let rows: &[(&str, &str, usize, &[&str], usize)] = &[
            (
                "no heading",
                "Just prose.\n\nMore prose.\n",
                4000,
                &["Just prose.\n\nMore prose.\n"],
                0,
            ),
            (
                "text above the first heading",
                "Intro.\n\n# A\nBody.\n",
                4000,
                &["Intro.\n\n"],
                1,
            ),
            (
                "text over the size cuts into several chunks",
                "First paragraph here.\n\nSecond paragraph here.\n",
                24,
                &["First paragraph here.\n\n", "Second paragraph here.\n"],
                0,
            ),
            (
                "a heading first leaves no chunk",
                "# A\nBody.\n",
                4000,
                &[],
                1,
            ),
            ("an empty file has no chunk", "", 4000, &[], 0),
        ];
        let mut wrong = Vec::new();
        for &(case, src, chars, want, sections) in rows {
            let out = built(src, chars);
            let file_id = &out.nodes[0].core.id;
            let chunks: Vec<&Node> = out
                .nodes
                .iter()
                .filter(|n| n.core.kind.as_str() == PLAIN_TEXT_CHUNK_KIND)
                .collect();
            let texts: Vec<&str> = chunks
                .iter()
                .map(|n| n.core.content.as_deref().unwrap_or_default())
                .collect();
            if texts != want {
                wrong.push(format!("{case}: chunks {texts:?}"));
            }
            if out.section_ids.len() != sections {
                wrong.push(format!("{case}: {} sections", out.section_ids.len()));
            }
            let mut covered = vec![false; src.len()];
            for (n, chunk) in chunks.iter().enumerate() {
                let want_id = format!("{file_id}/chunk-{n}");
                if chunk.core.id.as_str() != want_id
                    || chunk.core.name.as_str() != format!("chunk-{n}")
                {
                    wrong.push(format!("{case}: chunk {n} is {}", chunk.core.id));
                }
                if chunk.core.split_label != Some(plain::plain_text_label(size(chars))) {
                    wrong.push(format!("{case}: chunk {n} has no plain-text label"));
                }
                if !out.edges.iter().any(|e| {
                    e.edge_family == EdgeFamily::Contains
                        && &e.from == file_id
                        && e.to == chunk.core.id
                }) {
                    wrong.push(format!(
                        "{case}: no contains edge from the file to chunk {n}"
                    ));
                }
                let at = chunk.core.locator.as_ref().expect("a chunk is located");
                let (start, end) = (at.start_byte as usize, at.end_byte as usize);
                if Some(&src[start..end]) != chunk.core.content.as_deref() {
                    wrong.push(format!(
                        "{case}: chunk {n} stores bytes other than its range"
                    ));
                }
                let line = 1 + src[..start].matches('\n').count() as u32;
                let end_line = 1 + src[..end].matches('\n').count() as u32;
                if (at.start_line, at.end_line) != (line, end_line) {
                    wrong.push(format!(
                        "{case}: chunk {n} spans lines {}-{}",
                        at.start_line, at.end_line
                    ));
                }
                covered[start..end].iter_mut().for_each(|c| *c = true);
            }
            for section in out
                .nodes
                .iter()
                .filter(|n| n.core.kind.as_str() == MARKDOWN_SECTION_KIND)
            {
                let at = section.core.locator.as_ref().expect("a section is located");
                covered[at.start_byte as usize..at.end_byte as usize]
                    .iter_mut()
                    .for_each(|c| *c = true);
            }
            if covered.contains(&false) {
                wrong.push(format!("{case}: a byte is in no chunk and no section"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The same bytes give the same chunks and ids, and every id is keyed
    /// on the file's relative path alone.
    #[test]
    fn the_same_bytes_give_the_same_chunks() {
        let src = "Intro paragraph one.\n\nIntro paragraph two.\n\n# A\nBody.\n";
        let ids = |out: &DocBuildOutput| -> Vec<(String, Option<String>)> {
            out.nodes
                .iter()
                .map(|n| (n.core.id.to_string(), n.core.content.clone()))
                .collect()
        };
        assert_eq!(ids(&built(src, 24)), ids(&built(src, 24)));
        assert!(
            ids(&built(src, 24))
                .iter()
                .all(|(id, _)| id.starts_with("example/doc@main/notes.md")),
            "{:?}",
            ids(&built(src, 24))
        );
        assert_eq!(
            built(src, 24)
                .nodes
                .iter()
                .filter(|n| n.core.kind.as_str() == PLAIN_TEXT_CHUNK_KIND)
                .count(),
            2
        );
    }

    /// A heading whose slug is a chunk's number would give two nodes one id:
    /// the file is refused by name rather than one node lost.
    #[test]
    fn a_heading_that_takes_a_chunks_id_is_refused() {
        let error = DocBuilder::new(size(4000))
            .build_bytes(
                &ArtifactRef::new("example/doc", "main").expect("artifact"),
                Snapshot::committed(1).expect("snapshot"),
                Utf8Path::new("notes.md"),
                b"Intro.\n\n# Chunk 0\nBody.\n",
            )
            .expect_err("a section and a chunk share an id");
        assert!(
            matches!(&error, DocBuildError::ChunkIdTaken { id, .. } if id.as_str().ends_with("notes.md/chunk-0")),
            "{error:?}"
        );
    }

    /// Text no section holds that is not UTF-8 gives no chunk and stops
    /// nothing: the sections are built, the output says that text was left
    /// out, and the plan names no chunk. A section's own bytes are not read as
    /// text.
    #[test]
    fn text_outside_every_section_that_is_not_utf8_gives_no_chunk() {
        let rows: [(&str, &[u8], usize, bool); 3] = [
            ("no heading", b"Caf\xe9 au lait.\n", 0, true),
            ("above a heading", b"Intro \xff.\n\n# A\nBody.\n", 1, true),
            ("inside a section only", b"# A\nBody \xff.\n", 1, false),
        ];
        let mut wrong = Vec::new();
        for (case, src, sections, left_out) in rows {
            let out = match DocBuilder::new(size(4000)).build_bytes(
                &ArtifactRef::new("example/doc", "main").expect("artifact"),
                Snapshot::committed(1).expect("snapshot"),
                Utf8Path::new("notes.md"),
                src,
            ) {
                Ok(out) => out,
                Err(error) => {
                    wrong.push(format!("{case}: refused: {error}"));
                    continue;
                }
            };
            if out.section_ids.len() != sections {
                wrong.push(format!("{case}: {} sections", out.section_ids.len()));
            }
            if out
                .nodes
                .iter()
                .any(|n| n.core.kind.as_str() == PLAIN_TEXT_CHUNK_KIND)
            {
                wrong.push(format!("{case}: a chunk was built"));
            }
            if out.outside_not_text != left_out {
                wrong.push(format!("{case}: outside_not_text {}", out.outside_not_text));
            }
            let parsed = markdown_sections(src).expect("parse");
            if minted_kinds(src, &parsed)
                .fixed
                .contains(PLAIN_TEXT_CHUNK_KIND)
            {
                wrong.push(format!("{case}: the plan names a chunk"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A stretch no section holds that is only whitespace gives no chunk, so
    /// no summary and no embedding is spent on empty text.
    #[test]
    fn text_outside_every_section_that_is_only_whitespace_gives_no_chunk() {
        let rows = [
            ("a lone newline above a heading", "\n# A\nBody.\n"),
            (
                "blank lines between two sections",
                "# A\nBody.\n\n\n\n# B\nMore.\n",
            ),
            ("blank lines after the last section", "# A\nBody.\n\n\n\n"),
            ("a file of only spaces", "   "),
            ("a file of only blank lines", "\n\n\n"),
        ];
        let mut wrong = Vec::new();
        for (case, src) in rows {
            let chunks: Vec<Option<String>> = built(src, 4000)
                .nodes
                .into_iter()
                .filter(|n| n.core.kind.as_str() == PLAIN_TEXT_CHUNK_KIND)
                .map(|n| n.core.content)
                .collect();
            if !chunks.is_empty() {
                wrong.push(format!("{case}: chunks {chunks:?}"));
            }
            let sections = markdown_sections(src.as_bytes()).expect("parse");
            if minted_kinds(src.as_bytes(), &sections)
                .fixed
                .contains(PLAIN_TEXT_CHUNK_KIND)
            {
                wrong.push(format!("{case}: the plan names a chunk"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The plan names the chunk kind exactly when the build makes a chunk.
    #[test]
    fn the_planned_kinds_name_a_chunk_only_when_one_is_built() {
        for src in ["Prose.\n", "Intro.\n\n# A\nBody.\n", "# A\nBody.\n", ""] {
            let sections = markdown_sections(src.as_bytes()).expect("parse");
            let planned = minted_kinds(src.as_bytes(), &sections)
                .fixed
                .contains(PLAIN_TEXT_CHUNK_KIND);
            let built_one = built(src, 4000)
                .nodes
                .iter()
                .any(|n| n.core.kind.as_str() == PLAIN_TEXT_CHUNK_KIND);
            assert_eq!(planned, built_one, "{src:?}");
        }
    }

    /// A section's title is its heading's text with its raw HTML dropped:
    /// each tag and each closed comment goes, the text between stays, and a
    /// code span, a backslash escape and a character reference stay as
    /// written (card 2c3c83d3-9de5-40e0-ad26-522b7e34a312).
    #[test]
    fn a_section_title_drops_the_heading_s_inline_html() {
        let cases: &[(&str, &str, &str)] = &[
            ("plain", "## Sub\n", "Sub"),
            (
                "an anchor before the text",
                "## <a id=\"h\"></a>Sub\n",
                "Sub",
            ),
            (
                "an anchor after the text",
                "## Sub <a name=\"h\"></a>\n",
                "Sub",
            ),
            (
                "an inline element keeps its text",
                "## A <b>bold</b> word\n",
                "A bold word",
            ),
            ("a self-closing tag", "## Line<br/>break\n", "Linebreak"),
            ("a closed comment", "## Sub <!-- note -->\n", "Sub"),
            (
                "a tag in a code span stays",
                "## `<a id=\"x\">` tag\n",
                "`<a id=\"x\">` tag",
            ),
            ("a backslash escape stays", "## \\<a> tag\n", "\\<a> tag"),
            (
                "a bare angle bracket stays",
                "## 1 < 2 and 3 <4\n",
                "1 < 2 and 3 <4",
            ),
            (
                "a generic reads as a tag, as on GitHub",
                "## Vec<T> rules\n",
                "Vec rules",
            ),
            (
                "a character reference stays as written",
                "## A &amp; B &lt;b&gt;\n",
                "A &amp; B &lt;b&gt;",
            ),
            (
                "a heading of tags only keeps its text as written",
                "## <a id=\"x\"></a>\n",
                "<a id=\"x\"></a>",
            ),
        ];
        for (name, src, want) in cases {
            let sections = markdown_sections(src.as_bytes()).expect("parse");
            let titles: Vec<&str> = sections.iter().map(|s| s.title.as_str()).collect();
            assert_eq!(titles, [*want], "{name}");
        }
    }
}
