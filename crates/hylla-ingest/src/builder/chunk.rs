//! Deterministic paragraph-aligned chunker for paper page-text (SPEC
//! §6.6.7).
//!
//! Papers ingest as chunk-node trees treated by the summary/concept/
//! cross-artifact machinery exactly like code (§6.6.7), NOT as the flat
//! `doc.Doc -> doc.Page` spine [`crate::builder::docload`] builds — that
//! spine stays as the multimodal/lossless layer, and this module hangs the
//! bottom-up ENRICHMENT tree (`doc.Chunk` leaves) under each `doc.Page`.
//!
//! A `doc.Page` carries no byte-addressable locator into the source file
//! (its text is EXTRACTED, not sliced from disk — see
//! `crate::builder::docload::page_node`), so chunks inherit `locator: None`
//! and carry their text in `NodeCore.content`, the same way page nodes do.
//!
//! Determinism is the load-bearing property (§6.6.7 idempotent re-ingest):
//! [`chunk_text`] is a pure function of `(text, params)` — same input twice
//! yields byte-identical chunk content, so [`build_page_chunks`] mints
//! stable ids (`artifact/file/page/chunk-n`, chunk-n scoped to its page)
//! that a re-ingest upserts in place rather than orphaning.
//!
//! Params ([`ChunkParams`]) come from `hylla-config` `doc.chunk.*` keys
//! (defaults 500–1000 chars, neighbor overlap — R4 ruling 2026-07-12). The
//! config READ lives at the binary edge, not here: `hylla-ingest` does not
//! depend on `hylla-config` (and must not read env), so a caller that has a
//! `Cascade` resolves the keys and injects a [`ChunkParams`]; [`Default`]
//! mirrors the spec defaults so a config-free path still chunks sanely.

use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeId, Scope, Snapshot,
    SnapshotWindow,
};
use thiserror::Error;

use crate::builder::ids;

/// The enrichment leaf hung under each page, named because the prompt taxonomy
/// keys on it and a guard that re-spells it cannot notice a rename here.
pub const PAGE_CHUNK_KIND: &str = "doc.Chunk";

/// Paragraph-alignment + sizing knobs for [`chunk_text`], sourced from
/// `hylla-config` `doc.chunk.*` keys by the caller (§6.6.7 / R4).
///
/// Sizes are in Unicode SCALAR VALUES (`char` count), not bytes — a
/// byte-length target would cut multi-byte text at a non-graphemic point
/// and make chunk boundaries depend on encoding rather than content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkParams {
    /// Soft lower bound: a chunk is never flushed below this many chars
    /// while more paragraphs remain (an oversized final paragraph is the
    /// only way a chunk lands under it — see [`chunk_text`]).
    pub target_min_chars: usize,
    /// Soft upper bound: adding the next paragraph is deferred to a new
    /// chunk once the current one has reached `target_min_chars` and the
    /// addition would cross this. A single paragraph that alone exceeds it
    /// is kept WHOLE (never truncated — §1.1.22 NO SILENT CAPS).
    pub target_max_chars: usize,
    /// Chars of the previous base chunk's tail re-emitted as leading
    /// context on each subsequent chunk (0 = no overlap). Snapped to a word
    /// boundary so overlap never begins mid-token — see [`overlap_tail`].
    pub overlap_chars: usize,
}

impl Default for ChunkParams {
    /// The SPEC §6.6.7 / R4 defaults (500–1000 chars, minor overlap) — the
    /// same values the `doc.chunk.*` config defaults layer carries, so a
    /// config-free ingest path and the default cascade agree.
    fn default() -> Self {
        Self {
            target_min_chars: 500,
            target_max_chars: 1000,
            overlap_chars: 100,
        }
    }
}

/// A [`ChunkParams`] that cannot produce a sane chunking.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ChunkParamsError {
    /// `target_min_chars` exceeds `target_max_chars` — no chunk could
    /// satisfy both bounds.
    #[error("target_min_chars ({min}) must be <= target_max_chars ({max})")]
    MinGtMax {
        /// The offending minimum.
        min: usize,
        /// The offending maximum.
        max: usize,
    },
    /// `target_max_chars` is zero — every chunk would be empty.
    #[error("target_max_chars must be > 0")]
    ZeroMax,
    /// `overlap_chars` >= `target_min_chars` — overlap would swallow whole
    /// chunks, defeating the point of distinct leaves.
    #[error("overlap_chars ({overlap}) must be < target_min_chars ({min})")]
    OverlapGeMin {
        /// The offending overlap.
        overlap: usize,
        /// The minimum it must stay below.
        min: usize,
    },
}

impl ChunkParams {
    /// Validated constructor — the fail-loud path a caller uses after
    /// resolving `doc.chunk.*` config keys, so a nonsensical operator config
    /// errors at ingest start rather than silently producing degenerate
    /// chunks.
    ///
    /// # Errors
    /// [`ChunkParamsError`] when the three bounds are mutually inconsistent.
    pub fn new(
        target_min_chars: usize,
        target_max_chars: usize,
        overlap_chars: usize,
    ) -> Result<Self, ChunkParamsError> {
        if target_max_chars == 0 {
            return Err(ChunkParamsError::ZeroMax);
        }
        if target_min_chars > target_max_chars {
            return Err(ChunkParamsError::MinGtMax {
                min: target_min_chars,
                max: target_max_chars,
            });
        }
        if target_min_chars > 0 && overlap_chars >= target_min_chars {
            return Err(ChunkParamsError::OverlapGeMin {
                overlap: overlap_chars,
                min: target_min_chars,
            });
        }
        Ok(Self {
            target_min_chars,
            target_max_chars,
            overlap_chars,
        })
    }
}

/// The `doc.Chunk` nodes + `page contains chunk` edges one page's text
/// produced.
#[derive(Debug, Default, PartialEq)]
pub struct ChunkBuildOutput {
    /// One `doc.Chunk` node per chunk, in page order.
    pub nodes: Vec<Node>,
    /// One `Contains` edge from the page node to each chunk, in page order.
    pub edges: Vec<Edge>,
}

/// Builds the `doc.Chunk` leaf tree under one `doc.Page`: chunks `page_text`
/// deterministically, mints a node per chunk with a stable
/// `artifact/file/page/chunk-n` id (chunk-n 0-based within THIS page,
/// §6.6.7), and links each under `page_id` with a `Contains` edge.
///
/// `page_segments` is the page node's own segment chain
/// (`[file, page-index]`) so a chunk id is that chain plus a `chunk-{n}`
/// segment — composed through [`ids::build_id`] (the one well-formed
/// [`NodeId`] path) rather than hand-joined, matching every other builder.
///
/// Empty/whitespace-only page text yields ZERO chunks (and zero edges) — an
/// honest "no enrichable text" rather than a phantom empty-content leaf,
/// mirroring how [`crate::builder::docload::page_node`] stores `None` for an
/// empty page.
pub fn build_page_chunks(
    artifact: &ArtifactRef,
    scope: &Scope,
    page_id: &NodeId,
    page_segments: &[String],
    version: Snapshot,
    page_text: &str,
    params: &ChunkParams,
) -> ChunkBuildOutput {
    let mut out = ChunkBuildOutput::default();
    for (n, content) in chunk_text(page_text, params).into_iter().enumerate() {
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

/// Splits `text` into deterministic, paragraph-aligned, overlapping chunks
/// (SPEC §6.6.7).
///
/// Two ordered passes:
/// 1. **Pack** paragraphs (maximal runs of non-blank lines) greedily: a
///    paragraph joins the current chunk unless the chunk has already
///    reached `target_min_chars` AND adding it would cross
///    `target_max_chars`, in which case it starts the next chunk. A lone
///    paragraph longer than `target_max_chars` is emitted WHOLE — never
///    truncated (§1.1.22).
/// 2. **Overlap**: each chunk after the first is prefixed with the
///    word-boundary-snapped last `overlap_chars` chars of the PRECEDING BASE
///    chunk (pass-1 output, so overlap never compounds), giving downstream
///    summarization neighbor context without a separate edge.
///
/// Pure and total: identical `(text, params)` always yields identical
/// output — the idempotent-re-ingest guarantee stable ids rest on.
pub fn chunk_text(text: &str, params: &ChunkParams) -> Vec<String> {
    let paragraphs = paragraphs(text);
    if paragraphs.is_empty() {
        return Vec::new();
    }

    // Pass 1: greedy paragraph packing.
    let mut base: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut cur_chars = 0usize;
    for para in paragraphs {
        let plen = para.chars().count();
        let joined = if cur.is_empty() {
            plen
        } else {
            cur_chars + 2 + plen
        };
        if !cur.is_empty()
            && cur_chars >= params.target_min_chars
            && joined > params.target_max_chars
        {
            base.push(std::mem::take(&mut cur));
            cur_chars = 0;
        }
        if !cur.is_empty() {
            cur.push_str("\n\n");
            cur_chars += 2;
        }
        cur.push_str(&para);
        cur_chars += plen;
    }
    if !cur.is_empty() {
        base.push(cur);
    }

    // Pass 2: prepend word-snapped overlap from each preceding BASE chunk.
    if params.overlap_chars == 0 || base.len() <= 1 {
        return base;
    }
    let mut out = Vec::with_capacity(base.len());
    for (i, chunk) in base.iter().enumerate() {
        match i
            .checked_sub(1)
            .map(|p| overlap_tail(&base[p], params.overlap_chars))
        {
            Some(tail) if !tail.is_empty() => out.push(format!("{tail}\n\n{chunk}")),
            _ => out.push(chunk.clone()),
        }
    }
    out
}

/// The paragraphs of `text`: maximal runs of non-blank lines, each collapsed
/// to its lines joined by `\n` and trimmed, in source order. A blank
/// (whitespace-only) line separates paragraphs; leading/trailing blank runs
/// contribute nothing. Deterministic and allocation-cheap — no regex.
fn paragraphs(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            flush_paragraph(&mut cur, &mut out);
        } else {
            cur.push(line);
        }
    }
    flush_paragraph(&mut cur, &mut out);
    out
}

/// Joins a paragraph's accumulated lines, trims, and pushes it if non-empty,
/// resetting the accumulator. Split out so [`paragraphs`] flushes at both a
/// blank line and end-of-text without duplicating the join/trim/reset.
fn flush_paragraph(lines: &mut Vec<&str>, out: &mut Vec<String>) {
    if lines.is_empty() {
        return;
    }
    let joined = lines.join("\n");
    let trimmed = joined.trim();
    if !trimmed.is_empty() {
        out.push(trimmed.to_string());
    }
    lines.clear();
}

/// The last `overlap` chars of `prev`, snapped FORWARD to the first
/// word boundary so overlap never starts mid-token, then trimmed.
///
/// Taking chars from the end guarantees a UTF-8 boundary (char, not byte,
/// counting); advancing past the first interior whitespace drops a leading
/// partial word. When the tail has no interior whitespace (one long token),
/// the raw char tail is kept rather than emitting nothing.
fn overlap_tail(prev: &str, overlap: usize) -> String {
    let total = prev.chars().count();
    let skip = total.saturating_sub(overlap);
    let tail: String = prev.chars().skip(skip).collect();
    match tail.find(char::is_whitespace) {
        Some(ws) => {
            let snapped = tail[ws..].trim();
            if snapped.is_empty() {
                tail.trim().to_string()
            } else {
                snapped.to_string()
            }
        }
        None => tail.trim().to_string(),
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
        algo_provenance: "hylla-ingest.chunk_builder@0.1.0".into(),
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

    #[test]
    fn params_new_rejects_inconsistent_bounds() {
        assert_eq!(ChunkParams::new(10, 0, 0), Err(ChunkParamsError::ZeroMax));
        assert_eq!(
            ChunkParams::new(1000, 500, 0),
            Err(ChunkParamsError::MinGtMax {
                min: 1000,
                max: 500
            })
        );
        assert_eq!(
            ChunkParams::new(500, 1000, 500),
            Err(ChunkParamsError::OverlapGeMin {
                overlap: 500,
                min: 500
            })
        );
        assert!(ChunkParams::new(500, 1000, 100).is_ok());
    }

    #[test]
    fn empty_and_whitespace_text_yield_no_chunks() {
        let p = ChunkParams::default();
        assert!(chunk_text("", &p).is_empty());
        assert!(chunk_text("   \n\n  \t \n", &p).is_empty());
    }

    #[test]
    fn short_single_paragraph_is_one_chunk() {
        let p = ChunkParams::default();
        let chunks = chunk_text("One short paragraph.", &p);
        assert_eq!(chunks, vec!["One short paragraph.".to_string()]);
    }

    #[test]
    fn packing_respects_min_and_splits_near_max_on_paragraph_boundary() {
        // Two 400-char paragraphs: min=500 keeps them together (first alone
        // is < min); a third pushes past max=1000 only after min is met.
        let para = "a".repeat(400);
        let text = format!("{para}\n\n{para}\n\n{para}");
        let p = ChunkParams::new(500, 1000, 0).unwrap();
        let chunks = chunk_text(&text, &p);
        // chunk 0 = para+para (802 chars, >=min, next would be 1204>max);
        // chunk 1 = the third para.
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].chars().count(), 802);
        assert_eq!(chunks[1].chars().count(), 400);
        // Boundaries land on paragraph edges (no mid-paragraph cut).
        assert!(chunks[0].contains("\n\n"));
        assert!(!chunks[1].contains("\n\n"));
    }

    #[test]
    fn oversized_lone_paragraph_is_kept_whole_never_truncated() {
        let big = "z".repeat(5000);
        let p = ChunkParams::new(500, 1000, 0).unwrap();
        let chunks = chunk_text(&big, &p);
        assert_eq!(chunks, vec![big]);
    }

    #[test]
    fn overlap_prefixes_word_snapped_tail_of_prior_base_chunk() {
        let a = "alpha ".repeat(170); // ~1020 chars: adding `b` crosses max
        let b = "beta gamma delta epsilon.";
        let text = format!("{}\n\n{b}", a.trim());
        let p = ChunkParams::new(500, 1000, 20).unwrap();
        let chunks = chunk_text(&text, &p);
        assert_eq!(chunks.len(), 2);
        // Second chunk carries a non-empty overlap prefix, snapped so it
        // begins at a whole word (starts with "alpha", not a fragment).
        let (prefix, rest) = chunks[1]
            .split_once("\n\n")
            .expect("overlap prefix present");
        assert!(prefix.starts_with("alpha"), "prefix = {prefix:?}");
        assert!(prefix.chars().count() <= 20);
        assert_eq!(rest, b);
    }

    #[test]
    fn no_overlap_when_disabled_or_single_chunk() {
        let text = format!("{}\n\n{}", "a".repeat(600), "b".repeat(600));
        let none = ChunkParams::new(500, 1000, 0).unwrap();
        let with = ChunkParams::new(500, 1000, 50).unwrap();
        // overlap=0 -> chunk 1 is bare paragraph, no "\n\n"-joined prefix.
        assert!(!chunk_text(&text, &none)[1].contains("\n\n"));
        // single chunk -> nothing to overlap even with overlap>0.
        assert_eq!(chunk_text("just one.", &with).len(), 1);
    }

    #[test]
    fn identical_input_yields_byte_identical_chunks_and_ids() {
        let (scope, page_id, segments) = page_ctx();
        let art = artifact();
        let text = format!(
            "{}\n\n{}\n\n{}",
            "para one. ".repeat(60),
            "para two. ".repeat(60),
            "tail."
        );
        let p = ChunkParams::default();
        let first = build_page_chunks(
            &art,
            &scope,
            &page_id,
            &segments,
            Snapshot::new(1),
            &text,
            &p,
        );
        let second = build_page_chunks(
            &art,
            &scope,
            &page_id,
            &segments,
            Snapshot::new(1),
            &text,
            &p,
        );
        assert_eq!(first, second, "chunking must be deterministic");
        assert!(!first.nodes.is_empty());
        for node in &first.nodes {
            assert_eq!(node.core.kind.as_str(), "doc.Chunk");
            assert!(node.core.locator.is_none());
            assert!(node.core.content.is_some());
        }
    }

    #[test]
    fn chunk_ids_are_page_scoped_and_sequential() {
        let (scope, page_id, segments) = page_ctx();
        let art = artifact();
        let text = format!("{}\n\n{}", "x".repeat(900), "y".repeat(900));
        let out = build_page_chunks(
            &art,
            &scope,
            &page_id,
            &segments,
            Snapshot::new(1),
            &text,
            &ChunkParams::new(500, 1000, 0).unwrap(),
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
        // Every edge is page -Contains-> chunk.
        for (edge, node) in out.edges.iter().zip(&out.nodes) {
            assert_eq!(edge.from, page_id);
            assert_eq!(edge.to, node.core.id);
            assert_eq!(edge.edge_family, EdgeFamily::Contains);
        }
    }
}
