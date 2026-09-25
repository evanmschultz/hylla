//! Lossless content splitting at NODE PARSING SIZE (DL-319, DL-320).
//!
//! A unit whose content exceeds the DECLARED character size becomes several
//! nodes carrying the original path id enumerated `_N`. It is never rejected
//! and never truncated: rejecting an oversized content unit is a defect, not an
//! outcome, and no eligible byte may be absent from every node.
//!
//! Split size is node parsing size, so this runs on the BUILT graph before it
//! becomes a `ChangeSet` — after that point an edge would point at an id the
//! split removed. Every edge that named the original is re-pointed here, so the
//! transform leaves no dangling endpoint.
//!
//! WHAT SPLITS IS WHAT THE DECLARATION SAYS EMBEDS ITS CONTENT. A container
//! embeds only its summary (DL-348 item 6), so its bytes are not an embedding
//! unit and splitting them would tear the containment tree for nothing. The
//! caller supplies that classification; this module decides no kind itself, and
//! a function-level unit that ALSO contains nodes — a body with interstitial
//! runs between its declarations — still splits, with those children re-pointed
//! to the piece whose bytes hold them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::num::NonZeroUsize;

use bage::region::hash_region;
use hylla_model::{ContainsSpan, Edge, EdgeFamily, HashHex, Node, NodeId};
use thiserror::Error;

/// A validated content-split size in characters.
///
/// Newtype rather than a bare number so a size reaches the transform only
/// through a constructor that has checked it: there is no compiled default and
/// no path that clamps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitSize(NonZeroUsize);

/// Refusals of a declared split size — loud, never a clamp.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum SplitSizeError {
    /// The declared size cannot fit the model's own input cap.
    ///
    /// A character is never fewer than one token, so a piece of `chars`
    /// characters can be `chars` tokens. When that exceeds the cap, the
    /// declaration is one the model CANNOT take for any input, which is a
    /// misdeclaration rather than a runtime condition.
    #[error(
        "declared split size {chars} chars exceeds the embedding model's {cap_tokens}-token cap: a piece that size can never be embedded"
    )]
    AboveModelCap {
        /// The user's declared character size.
        chars: usize,
        /// The model's effective per-input token cap.
        cap_tokens: u64,
    },
}

impl SplitSize {
    /// A size declared with no model to check it against.
    #[must_use]
    pub fn declared(chars: NonZeroUsize) -> Self {
        Self(chars)
    }

    /// A declared size checked against the embedding model's input cap.
    ///
    /// # Errors
    /// [`SplitSizeError::AboveModelCap`] when the declared size is one no piece
    /// of that length could ever be embedded at. The check is NECESSARY, not
    /// sufficient — a piece under it can still be over cap in tokens, and the
    /// per-item guard reports that loudly too.
    pub fn checked_against_cap(
        chars: NonZeroUsize,
        cap_tokens: u64,
    ) -> Result<Self, SplitSizeError> {
        if u64::try_from(chars.get()).is_ok_and(|declared| declared <= cap_tokens) {
            return Ok(Self(chars));
        }
        Err(SplitSizeError::AboveModelCap {
            chars: chars.get(),
            cap_tokens,
        })
    }

    /// The declared character count.
    #[must_use]
    pub fn chars(self) -> usize {
        self.0.get()
    }
}

/// One unit the transform split, for the ingest report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitUnit {
    /// The path id the pieces enumerate.
    pub original: NodeId,
    /// The minted pieces, in source order.
    pub pieces: Vec<NodeId>,
    /// Character length of the original content.
    pub chars: usize,
}

/// What the transform did — empty when nothing was over size.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SplitReport {
    /// Every split unit, ordered by path id so a re-ingest reports identically.
    pub units: Vec<SplitUnit>,
}

impl SplitReport {
    /// Nothing exceeded the declared size.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.units.is_empty()
    }
}

/// Splits every over-size content unit in place and re-points its edges.
///
/// `content_unit` answers whether a node's kind embeds its CONTENT under the
/// caller's declaration. A kind it answers `false` for is left whole — if that
/// kind was over cap after all, the embedding guard refuses loudly rather than
/// this transform guessing a class nobody declared.
///
/// Deterministic in its inputs alone: piece ids come from the original path id
/// and an ordinal, so re-ingesting unchanged bytes at an unchanged size
/// re-derives the identical graph.
pub fn split_oversized_content(
    nodes: &mut Vec<Node>,
    edges: &mut Vec<Edge>,
    size: SplitSize,
    content_unit: &dyn Fn(&Node) -> bool,
) -> SplitReport {
    split_oversized_units(nodes, edges, size, content_unit, &|_| None)
}

/// [`split_oversized_content`] for a graph that also holds LOCATOR-ONLY units —
/// a document section stores no bytes and embeds the region its locator names,
/// so it is exactly as over-size as a unit carrying content.
///
/// `region_text` answers such a node's region text, or `None` when it cannot
/// be read as text; a `None` unit is left whole and the embedding guard
/// judges it. Its pieces stay locator-only, each naming and hashing its own
/// sub-range, so content is still stored once.
pub fn split_oversized_units(
    nodes: &mut Vec<Node>,
    edges: &mut Vec<Edge>,
    size: SplitSize,
    content_unit: &dyn Fn(&Node) -> bool,
    region_text: &dyn Fn(&Node) -> Option<String>,
) -> SplitReport {
    let mut pieces_of: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
    let mut piece_bytes: HashMap<NodeId, (u64, u64)> = HashMap::new();
    let mut units: BTreeMap<NodeId, SplitUnit> = BTreeMap::new();
    let mut rebuilt: Vec<Node> = Vec::with_capacity(nodes.len());

    for node in std::mem::take(nodes) {
        let Some((fragments, chars, locator_only)) =
            oversize_fragments(&node, size, content_unit, region_text)
        else {
            rebuilt.push(node);
            continue;
        };
        let original = node.core.id.clone();
        let mut minted = Vec::with_capacity(fragments.len());
        let mut byte_cursor = node.core.locator.as_ref().map_or(0, |l| l.start_byte);
        let ranges_are_real = locator_only || locator_spans_the_content(&node);

        for (ordinal, fragment) in fragments.iter().enumerate() {
            let ordinal = u32::try_from(ordinal).expect("a unit holds fewer than 2^32 pieces");
            let id = original.piece(ordinal);
            let mut piece = node.clone();
            piece.core.id = id.clone();
            piece.core.content = (!locator_only).then(|| fragment.clone());
            let fragment_len = u64::try_from(fragment.len()).expect("a fragment fits in u64");
            if ranges_are_real && let Some(locator) = piece.core.locator.as_mut() {
                locator.start_byte = byte_cursor;
                locator.end_byte = byte_cursor + fragment_len;
                locator.region_hash =
                    HashHex::parse(hash_region(fragment.as_bytes(), 0, fragment.len()))
                        .expect("bage region_hash is always a well-formed 16-char hex digest");
            }
            if let Some(locator) = piece.core.locator.as_ref() {
                piece_bytes.insert(id.clone(), (locator.start_byte, locator.end_byte));
            }
            byte_cursor += fragment_len;
            minted.push(id);
            rebuilt.push(piece);
        }

        units.insert(
            original.clone(),
            SplitUnit {
                original: original.clone(),
                pieces: minted.clone(),
                chars,
            },
        );
        pieces_of.insert(original, minted);
    }

    *nodes = rebuilt;
    if pieces_of.is_empty() {
        return SplitReport::default();
    }
    let node_starts: HashMap<NodeId, u64> = nodes
        .iter()
        .filter_map(|node| {
            node.core
                .locator
                .as_ref()
                .map(|locator| (node.core.id.clone(), locator.start_byte))
        })
        .collect();
    repoint_edges(edges, &pieces_of, &piece_bytes, &node_starts);
    SplitReport {
        units: units.into_values().collect(),
    }
}

/// The fragments an over-size unit splits into, its character length, and
/// whether its text came from its locator rather than stored content; `None`
/// when the node is not a split candidate.
fn oversize_fragments(
    node: &Node,
    size: SplitSize,
    content_unit: &dyn Fn(&Node) -> bool,
    region_text: &dyn Fn(&Node) -> Option<String>,
) -> Option<(Vec<String>, usize, bool)> {
    if !content_unit(node) {
        return None;
    }
    let (text, locator_only) = match node.core.content.as_deref() {
        Some(content) => (content.to_owned(), false),
        None if node.core.locator.is_some() => (region_text(node)?, true),
        None => return None,
    };
    let chars = text.chars().count();
    if chars <= size.chars() {
        return None;
    }
    Some((split_text(&text, size.chars()), chars, locator_only))
}

/// A node's content is exactly the bytes its locator names.
///
/// Only then can a piece's byte range be derived by advancing through the
/// content; otherwise every piece keeps the original range, which is coarse but
/// never a fabricated offset.
fn locator_spans_the_content(node: &Node) -> bool {
    let (Some(locator), Some(content)) = (node.core.locator.as_ref(), node.core.content.as_ref())
    else {
        return false;
    };
    locator.end_byte.saturating_sub(locator.start_byte)
        == u64::try_from(content.len()).unwrap_or(u64::MAX)
}

/// Splits `text` into fragments of at most `limit` characters.
///
/// Greedy, preferring the last line break and then the last whitespace inside
/// the window, so a fragment ends where a reader would; a window with neither
/// cuts at `limit` rather than growing past it. Fragments PARTITION the input:
/// their concatenation is byte-identical to `text`, which is what makes the
/// split lossless.
fn split_text(text: &str, limit: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let Some((cut, _)) = rest.char_indices().nth(limit) else {
            out.push(rest.to_owned());
            break;
        };
        let window = &rest[..cut];
        let boundary = window
            .rfind('\n')
            .map(|at| at + 1)
            .or_else(|| {
                window
                    .char_indices()
                    .rfind(|(_, c)| c.is_whitespace())
                    .map(|(at, c)| at + c.len_utf8())
            })
            .filter(|at| *at > 0)
            .unwrap_or(cut);
        out.push(rest[..boundary].to_owned());
        rest = &rest[boundary..];
    }
    out
}

/// Re-points every edge that named a split original.
///
/// A `contains` edge INTO a split unit fans out to EVERY piece — the parent
/// contains all of them — and the affected container's spans are renumbered in
/// byte order so the pieces tile it exactly. A `contains` edge OUT of one
/// follows the child's bytes to the piece that holds them, so a body's
/// interstitial runs stay under the piece they are part of. Every other edge
/// attaches to piece `_0`, the head of the unit, which is where a reference to
/// the declaration lands.
fn repoint_edges(
    edges: &mut Vec<Edge>,
    pieces_of: &HashMap<NodeId, Vec<NodeId>>,
    piece_bytes: &HashMap<NodeId, (u64, u64)>,
    node_starts: &HashMap<NodeId, u64>,
) {
    let mut rebuilt: Vec<Edge> = Vec::with_capacity(edges.len());
    let mut renumber: HashSet<NodeId> = HashSet::new();

    for edge in std::mem::take(edges) {
        if let Some(pieces) = pieces_of.get(&edge.to) {
            if edge.edge_family == EdgeFamily::Contains {
                renumber.insert(edge.from.clone());
                for piece in pieces {
                    let mut fanned = edge.clone();
                    fanned.to = piece.clone();
                    if let (Some(span), Some((start, end))) =
                        (fanned.span.as_mut(), piece_bytes.get(piece))
                    {
                        span.start = *start;
                        span.end = *end;
                    }
                    rebuilt.push(fanned);
                }
                continue;
            }
            let mut moved = edge;
            moved.to = pieces[0].clone();
            rebuilt.push(moved);
            continue;
        }
        if let Some(pieces) = pieces_of.get(&edge.from) {
            let mut moved = edge;
            moved.from = if moved.edge_family == EdgeFamily::Contains {
                let holder =
                    piece_holding(pieces, piece_bytes, node_starts.get(&moved.to).copied());
                renumber.insert(holder.clone());
                holder
            } else {
                pieces[0].clone()
            };
            rebuilt.push(moved);
            continue;
        }
        rebuilt.push(edge);
    }

    renumber_container_spans(&mut rebuilt, &renumber);
    *edges = rebuilt;
}

/// The piece whose byte range holds `start`, or the head piece when the child
/// has no locator to place it by.
///
/// Never `None`: a child must land somewhere, and leaving it on an id the split
/// removed is the one outcome this whole transform exists to prevent.
fn piece_holding(
    pieces: &[NodeId],
    piece_bytes: &HashMap<NodeId, (u64, u64)>,
    start: Option<u64>,
) -> NodeId {
    let Some(start) = start else {
        return pieces[0].clone();
    };
    pieces
        .iter()
        .find(|piece| {
            piece_bytes
                .get(*piece)
                .is_some_and(|(from, to)| (*from..*to).contains(&start))
        })
        .unwrap_or(&pieces[0])
        .clone()
}

/// Renumbers `contains` span ordinals in byte order for the named containers.
///
/// A split replaces one child with several, so every later sibling's ordinal
/// moves. Only containers that actually gained pieces are touched — renumbering
/// a container the split never reached would rewrite ordinals the builder
/// already got right.
fn renumber_container_spans(edges: &mut [Edge], containers: &HashSet<NodeId>) {
    for container in containers {
        let mut spanned: Vec<usize> = edges
            .iter()
            .enumerate()
            .filter(|(_, edge)| {
                edge.edge_family == EdgeFamily::Contains
                    && &edge.from == container
                    && edge.span.is_some()
            })
            .map(|(index, _)| index)
            .collect();
        spanned.sort_by_key(|index| {
            let span = edges[*index].span.as_ref().expect("filtered to spanned");
            (span.start, span.end, edges[*index].to.clone())
        });
        for (ordinal, index) in spanned.into_iter().enumerate() {
            let ordinal = u32::try_from(ordinal).expect("a container holds fewer than 2^32 pieces");
            if let Some(span) = edges[index].span.as_mut() {
                *span = ContainsSpan {
                    ordinal,
                    start: span.start,
                    end: span.end,
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use hylla_model::{
        ArtifactRef, ConfidenceTier, Locator, NodeCore, NodeIdBuilder, Scope, Snapshot,
        SnapshotWindow,
    };
    use pretty_assertions::assert_eq;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("example/split", "main").expect("artifact")
    }

    fn scope() -> Scope {
        Scope::Artifact(artifact())
    }

    fn id(segments: &[&str]) -> NodeId {
        let mut builder = NodeIdBuilder::new(&artifact());
        for segment in segments {
            builder = builder.segment(*segment);
        }
        builder.build()
    }

    fn locator(start: u64, end: u64) -> Locator {
        Locator {
            file_path: Utf8PathBuf::from("lib.rs"),
            start_byte: start,
            end_byte: end,
            start_line: 1,
            start_col: 0,
            end_line: 1,
            end_col: 0,
            region_hash: HashHex::parse("ef46db3751d8e999").unwrap(),
            file_raw_hash: HashHex::parse("ef46db3751d8e999").unwrap(),
            file_norm_hash: HashHex::parse("ef46db3751d8e999").unwrap(),
        }
    }

    fn node(id: NodeId, content: Option<&str>, start: u64) -> Node {
        let end = start + content.map_or(0, |c| c.len() as u64);
        Node {
            core: NodeCore {
                id,
                scope: scope(),
                kind: "code.Function".into(),
                name: "big".into(),
                locator: Some(locator(start, end)),
                content: content.map(str::to_owned),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
            },
            version: SnapshotWindow::open(Snapshot::committed(1).expect("snapshot")),
            enrichment: None,
        }
    }

    fn contains(from: NodeId, to: NodeId, span: Option<ContainsSpan>) -> Edge {
        Edge {
            from,
            to,
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: scope(),
            algo_provenance: "test@0.1.0".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(Snapshot::committed(1).expect("snapshot")),
            span,
        }
    }

    fn depends(from: NodeId, to: NodeId) -> Edge {
        Edge {
            from,
            to,
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".into()),
            scope: scope(),
            algo_provenance: "test@0.1.0".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(Snapshot::committed(1).expect("snapshot")),
            span: None,
        }
    }

    fn size(chars: usize) -> SplitSize {
        SplitSize::declared(NonZeroUsize::new(chars).expect("positive"))
    }

    /// A declaration under which every node embeds its content.
    fn unit_rule() -> impl Fn(&Node) -> bool {
        |_| true
    }

    /// A declaration under which `kind` embeds only its summary.
    fn summary_only(kind: &'static str) -> impl Fn(&Node) -> bool {
        move |node: &Node| node.core.kind.as_str() != kind
    }

    /// Property 1: an oversized unit produces MULTIPLE NODES, not an error.
    #[test]
    fn an_oversized_unit_becomes_several_nodes_and_never_an_error() {
        let big = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu";
        let mut nodes = vec![node(id(&["lib.rs", "big"]), Some(big), 0)];
        let mut edges = Vec::new();

        let report = split_oversized_content(&mut nodes, &mut edges, size(20), &unit_rule());

        assert!(nodes.len() > 1, "split must mint pieces: {nodes:?}");
        assert_eq!(report.units.len(), 1);
        assert_eq!(report.units[0].pieces.len(), nodes.len());
        assert!(
            nodes.iter().all(|n| !n.core.embedding_rejected),
            "a split is not a rejection"
        );
        assert!(
            nodes.iter().all(|n| n
                .core
                .content
                .as_ref()
                .is_some_and(|c| c.chars().count() <= 20)),
            "every piece is within the declared size"
        );
    }

    /// Property 2: piece ids are the original enumerated `_N`, deterministically.
    #[test]
    fn piece_ids_enumerate_the_original_and_re_split_identically() {
        let big = "one two three four five six seven eight nine ten eleven twelve";
        let original = id(&["lib.rs", "big"]);
        let build = || {
            let mut nodes = vec![node(original.clone(), Some(big), 0)];
            let mut edges = Vec::new();
            let report = split_oversized_content(&mut nodes, &mut edges, size(16), &unit_rule());
            (nodes, report)
        };

        let (first, report) = build();
        let (second, _) = build();

        let ids: Vec<&str> = first.iter().map(|n| n.core.id.as_str()).collect();
        assert_eq!(
            ids[0],
            format!("{original}_0"),
            "the first piece enumerates the original path id"
        );
        for (ordinal, node) in first.iter().enumerate() {
            assert_eq!(node.core.id, original.piece(ordinal as u32));
        }
        assert_eq!(
            ids,
            second
                .iter()
                .map(|n| n.core.id.as_str())
                .collect::<Vec<_>>(),
            "unchanged bytes at an unchanged size re-derive the same ids"
        );
        assert!(
            !first.iter().any(|n| n.core.id == original),
            "the original id is gone: {report:?}"
        );
    }

    /// Property 3: EDGES ATTACH TO THE SPLIT NODES — no endpoint dangles.
    #[test]
    fn every_edge_that_named_the_original_lands_on_a_piece() {
        let big = "alpha beta gamma delta epsilon zeta eta theta iota kappa";
        let file = id(&["lib.rs"]);
        let original = id(&["lib.rs", "big"]);
        let caller = id(&["lib.rs", "caller"]);
        let callee = id(&["lib.rs", "callee"]);
        let mut nodes = vec![
            node(file.clone(), None, 0),
            node(original.clone(), Some(big), 0),
            node(caller.clone(), Some("c"), 200),
            node(callee.clone(), Some("d"), 300),
        ];
        let mut edges = vec![
            contains(
                file.clone(),
                original.clone(),
                Some(ContainsSpan {
                    ordinal: 0,
                    start: 0,
                    end: big.len() as u64,
                }),
            ),
            contains(
                file.clone(),
                caller.clone(),
                Some(ContainsSpan {
                    ordinal: 1,
                    start: 200,
                    end: 201,
                }),
            ),
            depends(caller.clone(), original.clone()),
            depends(original.clone(), callee.clone()),
        ];

        split_oversized_content(&mut nodes, &mut edges, size(18), &unit_rule());

        let live: HashSet<&str> = nodes.iter().map(|n| n.core.id.as_str()).collect();
        for edge in &edges {
            assert!(
                live.contains(edge.from.as_str()),
                "dangling `from` {}: node was split away",
                edge.from
            );
            assert!(
                live.contains(edge.to.as_str()),
                "dangling `to` {}: node was split away",
                edge.to
            );
        }

        let pieces: Vec<&str> = nodes
            .iter()
            .map(|n| n.core.id.as_str())
            .filter(|s| s.starts_with(&format!("{original}_")))
            .collect();
        assert!(pieces.len() > 1);
        let contained: Vec<&str> = edges
            .iter()
            .filter(|e| e.edge_family == EdgeFamily::Contains && e.from == file)
            .map(|e| e.to.as_str())
            .collect();
        for piece in &pieces {
            assert!(
                contained.contains(piece),
                "the file must contain every piece: {contained:?}"
            );
        }
        let mut ordinals: Vec<u32> = edges
            .iter()
            .filter(|e| e.edge_family == EdgeFamily::Contains && e.from == file)
            .filter_map(|e| e.span.as_ref().map(|s| s.ordinal))
            .collect();
        ordinals.sort_unstable();
        assert_eq!(
            ordinals,
            (0..u32::try_from(ordinals.len()).unwrap()).collect::<Vec<_>>(),
            "container spans renumber so the pieces tile it without a gap or a repeat"
        );
        assert_eq!(
            edges
                .iter()
                .filter(|e| e.relation_kind.as_deref() == Some("calls")
                    && e.to.as_str().starts_with(original.as_str()))
                .count(),
            1,
            "an incoming call lands on exactly one piece, never fanned out"
        );
    }

    /// Property 4: NO ELIGIBLE BYTE IS LOST.
    #[test]
    fn concatenating_the_pieces_reproduces_the_original_content_exactly() {
        for text in [
            "alpha beta gamma delta epsilon zeta eta theta",
            "no-whitespace-anywhere-in-this-run-at-all-so-it-must-hard-cut",
            "line one\nline two\nline three\nline four\nline five\n",
            "unicode ☃ snowman ☃ repeated ☃ across ☃ many ☃ pieces ☃ here",
            "trailing whitespace   \n\n\n   and leading\t\ttabs",
        ] {
            for limit in [1, 2, 7, 13, 20] {
                let mut nodes = vec![node(id(&["lib.rs", "big"]), Some(text), 0)];
                let mut edges = Vec::new();
                split_oversized_content(&mut nodes, &mut edges, size(limit), &unit_rule());
                let rejoined: String = nodes
                    .iter()
                    .map(|n| n.core.content.clone().unwrap_or_default())
                    .collect();
                assert_eq!(
                    rejoined, text,
                    "limit {limit} lost or rewrote bytes of {text:?}"
                );
                assert!(
                    nodes.iter().all(|n| n
                        .core
                        .content
                        .as_ref()
                        .is_some_and(|c| !c.is_empty() && c.chars().count() <= limit)),
                    "limit {limit} left an empty or over-size piece"
                );
            }
        }
    }

    /// Property 5: a size the model cannot take is LOUD, never a silent clamp.
    #[test]
    fn a_size_above_the_model_cap_is_refused_rather_than_clamped() {
        let declared = NonZeroUsize::new(9000).expect("positive");
        let error = SplitSize::checked_against_cap(declared, 8192)
            .expect_err("9000 chars cannot fit an 8192-token cap");
        assert_eq!(
            error,
            SplitSizeError::AboveModelCap {
                chars: 9000,
                cap_tokens: 8192
            }
        );
        assert!(
            error.to_string().contains("9000") && error.to_string().contains("8192"),
            "the refusal names both numbers: {error}"
        );
        let ok = SplitSize::checked_against_cap(NonZeroUsize::new(8192).unwrap(), 8192)
            .expect("a size at the cap is accepted");
        assert_eq!(ok.chars(), 8192, "an accepted size is never adjusted");
    }

    #[test]
    fn a_unit_within_the_declared_size_is_untouched() {
        let original = id(&["lib.rs", "small"]);
        let mut nodes = vec![node(original.clone(), Some("tiny"), 0)];
        let mut edges = vec![depends(id(&["lib.rs", "caller"]), original.clone())];
        let before = nodes.clone();

        let report = split_oversized_content(&mut nodes, &mut edges, size(100), &unit_rule());

        assert!(report.is_empty());
        assert_eq!(nodes, before);
        assert_eq!(edges[0].to, original);
    }

    #[test]
    fn a_summary_only_kind_is_never_split_even_when_its_content_is_over_size() {
        let container = id(&["lib.rs"]);
        let big = "alpha beta gamma delta epsilon zeta eta theta iota kappa";
        let mut nodes = vec![node(container.clone(), Some(big), 0)];
        nodes[0].core.kind = "file.Source".into();
        let mut edges = Vec::new();

        let report = split_oversized_content(
            &mut nodes,
            &mut edges,
            size(10),
            &summary_only("file.Source"),
        );

        assert!(
            report.is_empty(),
            "a container embeds its summary, not its content"
        );
        assert_eq!(nodes[0].core.id, container);
        assert_eq!(
            nodes[0].core.content.as_deref(),
            Some(big),
            "and its bytes are untouched"
        );
    }

    /// A function body holds interstitial runs, so a content unit is often a
    /// container too. Splitting it must carry those children to the piece whose
    /// bytes hold them, never leave them pointing at the id the split removed.
    #[test]
    fn a_content_unit_that_contains_nodes_carries_its_children_into_the_pieces() {
        let big = "alpha beta gamma delta epsilon zeta eta theta iota kappa";
        let unit = id(&["lib.rs", "wide"]);
        let early = id(&["lib.rs", "wide", "gap0"]);
        let late = id(&["lib.rs", "wide", "gap1"]);
        let mut nodes = vec![
            node(unit.clone(), Some(big), 0),
            node(early.clone(), Some("x"), 2),
            node(late.clone(), Some("y"), 50),
        ];
        let mut edges = vec![
            contains(
                unit.clone(),
                early.clone(),
                Some(ContainsSpan {
                    ordinal: 0,
                    start: 2,
                    end: 3,
                }),
            ),
            contains(
                unit.clone(),
                late.clone(),
                Some(ContainsSpan {
                    ordinal: 1,
                    start: 50,
                    end: 51,
                }),
            ),
        ];

        let report = split_oversized_content(&mut nodes, &mut edges, size(18), &unit_rule());

        assert_eq!(report.units.len(), 1, "the content unit splits");
        let live: HashSet<&str> = nodes.iter().map(|n| n.core.id.as_str()).collect();
        for edge in &edges {
            assert!(
                live.contains(edge.from.as_str()) && live.contains(edge.to.as_str()),
                "edge {} -> {} dangles after the split",
                edge.from,
                edge.to
            );
        }
        let holder = |child: &NodeId| -> NodeId {
            edges
                .iter()
                .find(|e| &e.to == child)
                .expect("child keeps a parent")
                .from
                .clone()
        };
        assert_eq!(
            holder(&early),
            unit.piece(0),
            "a child at byte 2 belongs to the first piece"
        );
        assert_ne!(
            holder(&late),
            unit.piece(0),
            "a child at byte 50 belongs to a later piece, not the head"
        );
    }

    /// A section stores no bytes and embeds its locator's region, so it is
    /// split from that region: its pieces tile the range, hash their own bytes,
    /// and stay locator-only so content is still stored once.
    #[test]
    fn a_locator_only_unit_splits_from_its_region_and_stores_no_content() {
        let file = "# Notes\n\nalpha beta gamma delta epsilon zeta eta theta iota kappa\n";
        let section = id(&["notes.md", "notes"]);
        let mut unit = node(section.clone(), None, 0);
        unit.core.kind = "doc.Section".into();
        unit.core.locator = Some(locator(0, file.len() as u64));
        let mut nodes = vec![unit];
        let mut edges = vec![contains(id(&["notes.md"]), section.clone(), None)];

        let report = split_oversized_units(&mut nodes, &mut edges, size(20), &unit_rule(), &|n| {
            let l = n.core.locator.as_ref()?;
            Some(file[l.start_byte as usize..l.end_byte as usize].to_owned())
        });

        assert_eq!(report.units.len(), 1, "the region is over size");
        assert!(nodes.len() > 1);
        let mut cursor = 0u64;
        let mut rebuilt = String::new();
        for piece in &nodes {
            assert_eq!(piece.core.content, None, "a piece stores no second copy");
            let l = piece.core.locator.as_ref().expect("piece keeps a locator");
            assert_eq!(l.start_byte, cursor, "pieces tile without a gap");
            let bytes = &file[l.start_byte as usize..l.end_byte as usize];
            assert!(bytes.chars().count() <= 20, "piece over the declared size");
            assert_eq!(
                l.region_hash,
                HashHex::parse(hash_region(
                    file.as_bytes(),
                    l.start_byte as usize,
                    l.end_byte as usize
                ))
                .unwrap(),
                "a piece's anchor hashes its own region of the file"
            );
            rebuilt.push_str(bytes);
            cursor = l.end_byte;
        }
        assert_eq!(rebuilt, file, "no byte of the region is lost");
        assert_eq!(
            edges
                .iter()
                .filter(|e| e.to.as_str().starts_with(section.as_str()))
                .count(),
            nodes.len(),
            "the file contains every piece"
        );
    }

    #[test]
    fn an_unreadable_region_leaves_the_unit_whole() {
        let mut unit = node(id(&["notes.md", "notes"]), None, 0);
        unit.core.locator = Some(locator(0, 500));
        let mut nodes = vec![unit.clone()];
        let report =
            split_oversized_units(&mut nodes, &mut Vec::new(), size(20), &unit_rule(), &|_| {
                None
            });
        assert!(report.is_empty());
        assert_eq!(nodes, vec![unit]);
    }

    #[test]
    fn piece_byte_ranges_tile_the_original_and_rehash_their_own_bytes() {
        let big = "alpha beta gamma delta epsilon zeta eta theta";
        let mut nodes = vec![node(id(&["lib.rs", "big"]), Some(big), 40)];
        let mut edges = Vec::new();

        split_oversized_content(&mut nodes, &mut edges, size(12), &unit_rule());

        let mut cursor = 40u64;
        for piece in &nodes {
            let locator = piece.core.locator.as_ref().expect("piece keeps a locator");
            let content = piece.core.content.as_ref().expect("piece has content");
            assert_eq!(locator.start_byte, cursor, "pieces tile without a gap");
            assert_eq!(locator.end_byte, cursor + content.len() as u64);
            assert_eq!(
                locator.region_hash,
                HashHex::parse(hash_region(content.as_bytes(), 0, content.len())).unwrap(),
                "a piece's anchor hashes the piece's own bytes, never the original's"
            );
            cursor = locator.end_byte;
        }
        assert_eq!(cursor, 40 + big.len() as u64);
    }
}
