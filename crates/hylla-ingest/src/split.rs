//! Lossless content splitting at NODE PARSING SIZE.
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
//! WHAT SPLITS IS WHAT THE DECLARATION SAYS EMBEDS ITS CONTENT. The caller
//! supplies that classification; this module decides no kind itself. A unit
//! that ALSO contains nodes — a body with interstitial runs between its
//! declarations — reaches this transform having ALREADY given its bytes to
//! those children, so it splits as a LOCATOR-ONLY unit whose pieces store no
//! second copy of them, with the children re-pointed to the
//! piece whose bytes hold them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::num::NonZeroUsize;

use bage::region::hash_region;
use camino::Utf8PathBuf;
use hylla_model::edge::ANNOTATES_VERB;
use hylla_model::{ContainsSpan, Edge, EdgeFamily, HashHex, Node, NodeId, Splitter};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use unicode_segmentation::UnicodeSegmentation;

/// Where a node's bytes are: the file, and the half-open range inside it.
///
/// File AND range, never the offset alone — two nodes in different files share
/// offsets freely, so a range test without the path places an edge on whichever
/// unit happens to straddle the same number.
type Extent = (Utf8PathBuf, u64, u64);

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

/// A piece id a node in the same graph already carries.
///
/// `_N` is the ruled spelling, so a unit named `foo` beside a sibling
/// genuinely named `foo_0` has no collision-free enumeration available. Two
/// nodes under one id would clobber each other in the write, so the split
/// refuses and names both, which an operator can act on.
///
/// The per-ingest knob is named as the DECLARATION spells it: every route
/// reaches this refusal, and a CLI flag sends an MCP caller to a switch its
/// route has no way to set.
#[derive(Debug, Error, PartialEq, Eq)]
#[error(
    "splitting {unit} ({chars} chars) mints piece id {piece}, which another node in this artifact already carries: rename one of them, or declare a size above {chars} so {unit} is not split — `split_max_chars` for this ingest, or `ingest.split.max_chars` globally"
)]
pub struct SplitIdCollision {
    /// The over-size unit that was being split.
    pub unit: NodeId,
    /// The minted id another node already owns.
    pub piece: NodeId,
    /// Character length of the unit's content.
    pub chars: usize,
}

/// One user-perceived character longer than the declared size.
///
/// A cut must fall between grapheme clusters AND leave every
/// piece within the declared size, and for this cluster both cannot hold. The
/// size is the user's declaration, so the fix is theirs to make: never a
/// silently over-size piece, never a cut through the character.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
#[error(
    "one character at byte {at_byte} is {chars} code points long, above the declared split size of {limit}: no cut can keep it whole and within size, so declare a size of at least {chars} — `split_max_chars` for this ingest, or `ingest.split.max_chars` globally"
)]
pub struct ClusterOverSize {
    /// Byte offset of the cluster within the text being split.
    pub at_byte: usize,
    /// The cluster's length in code points.
    pub chars: usize,
    /// The declared split size in code points.
    pub limit: usize,
}

/// Why a split refused. Every refusal is raised before the graph is rewritten.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum SplitError {
    /// A minted piece id is one another node already carries.
    #[error(transparent)]
    IdCollision(#[from] SplitIdCollision),
    /// A unit holds a grapheme cluster longer than the declared size.
    #[error("splitting {unit}: {source}")]
    ClusterOverSize {
        /// The over-size unit that was being split.
        unit: NodeId,
        /// Where the cluster is and how long it is.
        #[source]
        source: ClusterOverSize,
    },
}

impl SplitSize {
    /// A declared size checked against the embedding model's input cap: the
    /// constructor for every size an embedding model must take.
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

    /// A declared size no embedding model checked: the size of an ingest whose
    /// embedding runtime carries none. A piece still over a model's cap meets
    /// that model's declared fallback.
    #[must_use]
    pub fn declared(chars: NonZeroUsize) -> Self {
        Self(chars)
    }

    /// The declared character count.
    #[must_use]
    pub fn chars(self) -> usize {
        self.0.get()
    }
}

/// One unit the transform split, for the ingest report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
///
/// Cuts under [`Splitter::Lines`]; a caller holding a type's declared
/// splitter uses [`split_oversized_units`].
///
/// # Errors
/// [`SplitError::IdCollision`] when a minted piece id is one another node
/// already carries; [`SplitError::ClusterOverSize`] when a unit holds one
/// character longer than the declared size.
pub fn split_oversized_content(
    nodes: &mut Vec<Node>,
    edges: &mut Vec<Edge>,
    size: SplitSize,
    content_unit: &dyn Fn(&Node) -> bool,
) -> Result<SplitReport, SplitError> {
    split_oversized_units(nodes, edges, size, Splitter::Lines, content_unit, &|_| None)
}

/// [`split_oversized_content`] for a graph that also holds LOCATOR-ONLY units —
/// a document section stores no bytes and embeds the region its locator names,
/// so it is exactly as over-size as a unit carrying content.
///
/// `region_text` answers such a node's region text, or `None` when it cannot
/// be read as text; a `None` unit is left whole and the embedding guard
/// judges it. Its pieces stay locator-only, each naming and hashing its own
/// sub-range, so content is still stored once.
///
/// `splitter` is the rule every cut is made under: the declared type's.
///
/// # Errors
/// As [`split_oversized_content`]. Raised before `nodes` is rewritten, so a
/// refused split leaves the graph as it was.
pub fn split_oversized_units(
    nodes: &mut Vec<Node>,
    edges: &mut Vec<Edge>,
    size: SplitSize,
    splitter: Splitter,
    content_unit: &dyn Fn(&Node) -> bool,
    region_text: &dyn Fn(&Node) -> Option<String>,
) -> Result<SplitReport, SplitError> {
    let mut pieces_of: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
    let mut piece_bytes: HashMap<NodeId, Extent> = HashMap::new();
    let mut units: BTreeMap<NodeId, SplitUnit> = BTreeMap::new();
    let mut rebuilt: Vec<Node> = Vec::with_capacity(nodes.len());

    // Every fragmentation decided, and every minted id checked, BEFORE a byte
    // of the graph moves: a refusal half-way through a rewrite would leave the
    // caller a graph that is neither the original nor a split one.
    let mut plan: HashMap<usize, (Vec<String>, usize, bool)> = HashMap::new();
    let taken: HashSet<&NodeId> = nodes.iter().map(|n| &n.core.id).collect();
    for (index, node) in nodes.iter().enumerate() {
        let Some((fragments, chars, locator_only)) =
            oversize_fragments(node, size, splitter, content_unit, region_text).map_err(
                |source| SplitError::ClusterOverSize {
                    unit: node.core.id.clone(),
                    source,
                },
            )?
        else {
            continue;
        };
        for ordinal in 0..u32::try_from(fragments.len()).unwrap_or(u32::MAX) {
            let piece = node.core.id.piece(ordinal);
            if taken.contains(&piece) {
                return Err(SplitIdCollision {
                    unit: node.core.id.clone(),
                    piece,
                    chars,
                }
                .into());
            }
        }
        plan.insert(index, (fragments, chars, locator_only));
    }
    drop(taken);

    for (index, node) in std::mem::take(nodes).into_iter().enumerate() {
        let Some((fragments, chars, locator_only)) = plan.remove(&index) else {
            rebuilt.push(node);
            continue;
        };
        let original = node.core.id.clone();
        let mut minted = Vec::with_capacity(fragments.len());
        let mut byte_cursor = node.core.locator.as_ref().map_or(0, |l| l.start_byte);
        let (mut line, mut col) = node
            .core
            .locator
            .as_ref()
            .map_or((1, 0), |l| (l.start_line, l.start_col));
        let ranges_are_real = locator_only || locator_spans_the_content(&node);

        for (ordinal, fragment) in fragments.iter().enumerate() {
            let ordinal = u32::try_from(ordinal).expect("a unit holds fewer than 2^32 pieces");
            let id = original.piece(ordinal);
            let mut piece = node.clone();
            piece.core.id = id.clone();
            piece.core.content = (!locator_only).then(|| fragment.clone());
            let fragment_len = u64::try_from(fragment.len()).expect("a fragment fits in u64");
            if ranges_are_real && let Some(locator) = piece.core.locator.as_mut() {
                let (end_line, end_col) = advance(line, col, fragment);
                locator.start_byte = byte_cursor;
                locator.end_byte = byte_cursor + fragment_len;
                locator.start_line = line;
                locator.start_col = col;
                locator.end_line = end_line;
                locator.end_col = end_col;
                (line, col) = (end_line, end_col);
                locator.region_hash =
                    HashHex::parse(hash_region(fragment.as_bytes(), 0, fragment.len()))
                        .expect("bage region_hash is always a well-formed 16-char hex digest");
            }
            if let Some(locator) = piece.core.locator.as_ref() {
                piece_bytes.insert(
                    id.clone(),
                    (
                        locator.file_path.clone(),
                        locator.start_byte,
                        locator.end_byte,
                    ),
                );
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
        return Ok(SplitReport::default());
    }
    let node_starts: HashMap<NodeId, (Utf8PathBuf, u64)> = nodes
        .iter()
        .filter_map(|node| {
            node.core.locator.as_ref().map(|locator| {
                (
                    node.core.id.clone(),
                    (locator.file_path.clone(), locator.start_byte),
                )
            })
        })
        .collect();
    let renumbered = repoint_edges(edges, &pieces_of, &piece_bytes, &node_starts);
    place_renumbered_nodes(nodes, edges, &renumbered, &pieces_of);
    Ok(SplitReport {
        units: units.into_values().collect(),
    })
}

/// The fragments an over-size unit splits into, its character length, and
/// whether its text came from its locator rather than stored content; `None`
/// when the node is not a split candidate.
fn oversize_fragments(
    node: &Node,
    size: SplitSize,
    splitter: Splitter,
    content_unit: &dyn Fn(&Node) -> bool,
    region_text: &dyn Fn(&Node) -> Option<String>,
) -> Result<Option<(Vec<String>, usize, bool)>, ClusterOverSize> {
    if !content_unit(node) {
        return Ok(None);
    }
    let (text, locator_only) = match node.core.content.as_deref() {
        Some(content) => (content.to_owned(), false),
        None if node.core.locator.is_some() => match region_text(node) {
            Some(text) => (text, true),
            None => return Ok(None),
        },
        None => return Ok(None),
    };
    let chars = text.chars().count();
    if chars <= size.chars() {
        return Ok(None);
    }
    Ok(Some((
        split_text(&text, size.chars(), splitter)?,
        chars,
        locator_only,
    )))
}

/// Line and column reached after reading `text` from `(line, col)`.
///
/// A column is a byte offset within its own line, so a fragment holding no
/// line break only moves the column along.
fn advance(line: u32, col: u32, text: &str) -> (u32, u32) {
    let breaks = u32::try_from(text.matches('\n').count()).unwrap_or(u32::MAX);
    match text.rfind('\n') {
        Some(at) => (
            line.saturating_add(breaks),
            u32::try_from(text.len() - at - 1).unwrap_or(u32::MAX),
        ),
        None => (
            line,
            col.saturating_add(u32::try_from(text.len()).unwrap_or(u32::MAX)),
        ),
    }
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

/// Version of the plain-text splitting rule ([`Splitter::Paragraphs`]). A
/// change to where it cuts changes this, so a node labelled with it names the
/// rule that made it.
pub const SPLITTER_VERSION: u32 = 1;

/// Splits `text` into fragments of at most `limit` characters under `cuts`.
///
/// Greedy, preferring the boundaries `cuts` names in order, so a fragment
/// ends where a reader would; a window with none of them cuts at the last
/// grapheme boundary rather than growing past `limit`. A cut NEVER falls
/// inside a grapheme cluster: a multi-part emoji, a flag, a
/// base letter and its combining marks and a CRLF pair each stay whole.
/// Fragments PARTITION the input: their concatenation is byte-identical to
/// `text`, which is what makes the split lossless.
///
/// # Errors
/// [`ClusterOverSize`] when one cluster alone is longer than `limit`.
pub(crate) fn split_text(
    text: &str,
    limit: usize,
    cuts: Splitter,
) -> Result<Vec<String>, ClusterOverSize> {
    let mut out = Vec::new();
    let mut offset = 0;
    while offset < text.len() {
        let rest = &text[offset..];
        if rest.chars().nth(limit).is_none() {
            out.push(rest.to_owned());
            break;
        }
        let at_line_start = offset == 0 || text[..offset].ends_with(['\n', '\r']);
        let Some(boundary) = cut_point(rest, limit, at_line_start, cuts) else {
            let first = rest.graphemes(true).next().unwrap_or(rest);
            return Err(ClusterOverSize {
                at_byte: offset,
                chars: first.chars().count(),
                limit,
            });
        };
        out.push(rest[..boundary].to_owned());
        offset += boundary;
    }
    Ok(out)
}

/// Where to cut `rest` so the piece holds at most `limit` characters: the end
/// of a grapheme cluster, preferring the boundaries `cuts` names. `None` when
/// the first cluster alone is over `limit`.
///
/// `at_line_start` says whether `rest` opens a line, so a line the previous
/// piece began is never mistaken for a blank one.
fn cut_point(rest: &str, limit: usize, at_line_start: bool, cuts: Splitter) -> Option<usize> {
    let mut chars = 0;
    let (mut blank, mut line, mut space, mut any) = (None, None, None, None);
    let mut line_is_blank = at_line_start;
    for (at, cluster) in rest.grapheme_indices(true) {
        chars += cluster.chars().count();
        if chars > limit {
            break;
        }
        let end = at + cluster.len();
        any = Some(end);
        let breaks_line = match cuts {
            Splitter::Lines => cluster.ends_with('\n'),
            Splitter::Paragraphs => cluster.ends_with(['\n', '\r']),
        };
        if breaks_line {
            if line_is_blank {
                blank = Some(end);
            }
            line = Some(end);
            line_is_blank = true;
        } else if cluster.chars().any(char::is_whitespace) {
            space = Some(end);
        } else {
            line_is_blank = false;
        }
    }
    match cuts {
        Splitter::Lines => line.or(space).or(any),
        Splitter::Paragraphs => blank.or(line).or(space).or(any),
    }
}

/// Re-points every edge that named a split original, on BOTH sides.
///
/// An edge OUT of a split unit lands on the piece whose bytes carry it: the
/// target's own position decides, exactly as it does for `contains`, so a
/// nested declaration's edge stays under the piece it sits in. A target outside
/// the unit's bytes — a callee in another file, another declaration — has no
/// position inside the unit to place it by, and the HEAD is right for it
/// because the head carries the declaration a cross-unit reference names.
///
/// A `contains` edge INTO a split unit fans out to EVERY piece — the parent
/// contains all of them — each landing on the parent piece whose own bytes hold
/// it, taking that piece's range as its span and a fresh ordinal in byte order.
/// An `annotates` edge INTO one binds a tier-2 marker to the BYTES it marks, so
/// it follows them to the piece holding the site; left on the head, the pieces
/// below it would carry no tier-2 scope at all. A dependency edge INTO one
/// ([`Edge::is_dependency_ordering`]) fans out to EVERY piece but the one
/// holding its source: a call names the whole function, which is all of its
/// pieces, so a change in any piece reaches the caller. Ids do not change. Every other edge INTO one (a link, a
/// rename alias) lands on the head, so it is counted once. Only edges that
/// exist when the split runs are moved here: the language-server passes run
/// later and fan out their own edges over the pieces (`symbols::pieces_of`).
///
/// SPANS TILE ONLY WHERE THE PIECES CARRY REAL BYTE RANGES, and the ordinals
/// are contiguous either way — so a contiguous ordinal run is NOT evidence of a
/// tiling. Two residuals, both measured and both pinned by tests: a split unit
/// with NO locator has no piece range to narrow to, so the fan REPEATS the
/// original span once per piece; and a span is never re-cut at a piece
/// boundary, so a child straddling a cut names bytes past its new parent's end
/// while the piece after the cut holds no span for them.
///
/// Returns the containers whose span ordinals it renumbered.
fn repoint_edges(
    edges: &mut Vec<Edge>,
    pieces_of: &HashMap<NodeId, Vec<NodeId>>,
    piece_bytes: &HashMap<NodeId, Extent>,
    node_starts: &HashMap<NodeId, (Utf8PathBuf, u64)>,
) -> HashSet<NodeId> {
    let mut rebuilt: Vec<Edge> = Vec::with_capacity(edges.len());
    let mut renumber: HashSet<NodeId> = HashSet::new();
    // A split original is gone from `node_starts`; its first piece opens at the
    // same byte, so an edge naming it is still placeable.
    let position_of = |id: &NodeId| -> Option<&(Utf8PathBuf, u64)> {
        node_starts
            .get(id)
            .or_else(|| node_starts.get(pieces_of.get(id)?.first()?))
    };

    for edge in std::mem::take(edges) {
        let from_pieces = pieces_of.get(&edge.from);
        let to_pieces = pieces_of.get(&edge.to);
        if from_pieces.is_none() && to_pieces.is_none() {
            rebuilt.push(edge);
            continue;
        }
        match to_pieces {
            Some(pieces) if edge.edge_family == EdgeFamily::Contains => {
                // Per piece, never once for the fan: the pieces tile a range
                // wider than any one of them, so a single placement taken from
                // the first would hang later pieces off a parent whose bytes
                // end before they begin.
                for piece in pieces {
                    let from = match from_pieces {
                        None => edge.from.clone(),
                        Some(parents) => piece_holding(
                            parents,
                            piece_bytes,
                            piece_bytes
                                .get(piece)
                                .map(|(path, start, _)| (path.clone(), *start))
                                .as_ref(),
                        ),
                    };
                    renumber.insert(from.clone());
                    let mut fanned = edge.clone();
                    fanned.from = from;
                    fanned.to = piece.clone();
                    if let (Some(span), Some((_, start, end))) =
                        (fanned.span.as_mut(), piece_bytes.get(piece))
                    {
                        span.start = *start;
                        span.end = *end;
                    }
                    rebuilt.push(fanned);
                }
            }
            to_pieces => {
                let from = match from_pieces {
                    None => edge.from.clone(),
                    Some(pieces) => piece_holding(pieces, piece_bytes, position_of(&edge.to)),
                };
                if edge.edge_family == EdgeFamily::Contains {
                    renumber.insert(from.clone());
                }
                let mut moved = edge;
                moved.from = from;
                match to_pieces {
                    None => rebuilt.push(moved),
                    Some(pieces) if moved.relation_kind.as_deref() == Some(ANNOTATES_VERB) => {
                        moved.to = piece_holding(pieces, piece_bytes, position_of(&moved.from));
                        rebuilt.push(moved);
                    }
                    Some(pieces) if !moved.is_dependency_ordering() => {
                        moved.to = pieces[0].clone();
                        rebuilt.push(moved);
                    }
                    Some(pieces) => {
                        // A piece holding the source holds it by containment.
                        let source = position_of(&moved.from);
                        let holds_source = |piece: &NodeId| {
                            source.zip(piece_bytes.get(piece)).is_some_and(
                                |((path, at), (file, from, to))| {
                                    file == path && (*from..*to).contains(at)
                                },
                            )
                        };
                        for piece in pieces.iter().filter(|piece| !holds_source(piece)) {
                            let mut fanned = moved.clone();
                            fanned.to = piece.clone();
                            rebuilt.push(fanned);
                        }
                    }
                }
            }
        }
    }

    renumber_container_spans(&mut rebuilt, &renumber);
    *edges = rebuilt;
    renumber
}

/// Gives each node under a renumbered container the span ordinal of the
/// `contains` edge into it as its position, so a node's place never disagrees
/// with its edge. A piece that no spanned edge reaches holds no place: the
/// place it copied from its original is no longer its own.
fn place_renumbered_nodes(
    nodes: &mut [Node],
    edges: &[Edge],
    containers: &HashSet<NodeId>,
    pieces_of: &HashMap<NodeId, Vec<NodeId>>,
) {
    let pieces: HashSet<&NodeId> = pieces_of.values().flatten().collect();
    let places: HashMap<&NodeId, u32> = edges
        .iter()
        .filter(|edge| edge.edge_family == EdgeFamily::Contains && containers.contains(&edge.from))
        .filter_map(|edge| edge.span.as_ref().map(|span| (&edge.to, span.ordinal)))
        .collect();
    for node in nodes {
        match places.get(&node.core.id) {
            Some(ordinal) => node.position = Some(*ordinal),
            None if pieces.contains(&node.core.id) => node.position = None,
            None => {}
        }
    }
}

/// The piece whose bytes hold `target`, or the head piece when nothing places
/// it there.
///
/// File AND offset must both match: pieces of one unit can only hold a target
/// in their own file, and an offset test alone would claim a same-numbered
/// position in an unrelated file.
///
/// Never `None`: an edge must land somewhere, and leaving it on an id the split
/// removed is the one outcome this whole transform exists to prevent.
fn piece_holding(
    pieces: &[NodeId],
    piece_bytes: &HashMap<NodeId, Extent>,
    target: Option<&(Utf8PathBuf, u64)>,
) -> NodeId {
    let Some((path, start)) = target else {
        return pieces[0].clone();
    };
    pieces
        .iter()
        .find(|piece| {
            piece_bytes
                .get(*piece)
                .is_some_and(|(file, from, to)| file == path && (*from..*to).contains(start))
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
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).expect("snapshot")),
            enrichment: None,
            position: None,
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

    fn annotates(from: NodeId, to: NodeId) -> Edge {
        Edge {
            relation_kind: Some(hylla_model::edge::ANNOTATES_VERB.into()),
            ..depends(from, to)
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
        SplitSize::checked_against_cap(NonZeroUsize::new(chars).expect("positive"), u64::MAX)
            .expect("under any cap")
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

        let report = split_oversized_content(&mut nodes, &mut edges, size(20), &unit_rule())
            .expect("no piece id collision");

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

    /// A split moves every later sibling's place: each node's position follows
    /// the renumbered span ordinal of the `contains` edge into it, the pieces'
    /// and the siblings' alike.
    #[test]
    fn a_split_renumbers_node_positions_with_their_contains_ordinals() {
        let big = "alpha beta gamma delta epsilon zeta eta theta iota kappa";
        let file = id(&["lib.rs"]);
        let original = id(&["lib.rs", "big"]);
        let sibling = id(&["lib.rs", "after"]);
        let placed = |mut node: Node, position: u32| {
            node.position = Some(position);
            node
        };
        let mut nodes = vec![
            node(file.clone(), None, 0),
            placed(node(original.clone(), Some(big), 0), 0),
            placed(node(sibling.clone(), Some("c"), 200), 1),
        ];
        let span = |ordinal, start, end| {
            Some(ContainsSpan {
                ordinal,
                start,
                end,
            })
        };
        let mut edges = vec![
            contains(file.clone(), original.clone(), span(0, 0, big.len() as u64)),
            contains(file.clone(), sibling.clone(), span(1, 200, 201)),
        ];

        split_oversized_content(&mut nodes, &mut edges, size(18), &unit_rule())
            .expect("no piece id collision");

        let ordinal_into: HashMap<&NodeId, u32> = edges
            .iter()
            .filter(|e| e.edge_family == EdgeFamily::Contains)
            .filter_map(|e| e.span.as_ref().map(|s| (&e.to, s.ordinal)))
            .collect();
        let pieces = nodes
            .iter()
            .filter(|n| n.core.id.as_str().starts_with(&format!("{original}_")))
            .count();
        assert!(pieces > 1, "the unit splits: {nodes:?}");
        for node in &nodes {
            assert_eq!(
                node.position,
                ordinal_into.get(&node.core.id).copied(),
                "{}",
                node.core.id
            );
        }
        let after = nodes
            .iter()
            .find(|n| n.core.id == sibling)
            .expect("sibling");
        assert_eq!(
            after.position,
            Some(u32::try_from(pieces).unwrap()),
            "the sibling moves past every piece"
        );
    }

    /// An over-size unit is cut under the splitter the caller names — the
    /// declared type's — so one unit at one size gives different pieces under
    /// `lines` and `paragraphs`, each partitioning the content.
    #[test]
    fn an_oversized_unit_is_cut_under_the_named_splitter() {
        let body = "fn a() {}\n\nfn b() {}\nfn c_is_long() {}\n";
        let pieces = |splitter: Splitter| {
            let mut nodes = vec![node(id(&["lib.rs", "big"]), Some(body), 0)];
            split_oversized_units(
                &mut nodes,
                &mut Vec::new(),
                size(24),
                splitter,
                &unit_rule(),
                &|_| None,
            )
            .expect("no collision");
            nodes
                .into_iter()
                .map(|n| n.core.content.expect("piece content"))
                .collect::<Vec<_>>()
        };
        let lines = pieces(Splitter::Lines);
        let paragraphs = pieces(Splitter::Paragraphs);
        assert_eq!(lines.concat(), body);
        assert_eq!(paragraphs.concat(), body);
        assert_eq!(lines[0], "fn a() {}\n\nfn b() {}\n");
        assert_eq!(paragraphs[0], "fn a() {}\n\n");
    }

    /// Property 2: piece ids are the original enumerated `_N`, deterministically.
    #[test]
    fn piece_ids_enumerate_the_original_and_re_split_identically() {
        let big = "one two three four five six seven eight nine ten eleven twelve";
        let original = id(&["lib.rs", "big"]);
        let build = || {
            let mut nodes = vec![node(original.clone(), Some(big), 0)];
            let mut edges = Vec::new();
            let report = split_oversized_content(&mut nodes, &mut edges, size(16), &unit_rule())
                .expect("no piece id collision");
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

        split_oversized_content(&mut nodes, &mut edges, size(18), &unit_rule())
            .expect("no piece id collision");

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
            pieces.len(),
            "an incoming call lands on every piece, once each"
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
                split_oversized_content(&mut nodes, &mut edges, size(limit), &unit_rule())
                    .expect("no piece id collision");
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

    /// A cut inside a user-perceived character splits one symbol across two
    /// nodes, and neither half means what the reader saw. Each
    /// fixture is one cluster repeated with no whitespace, so the only legal
    /// cuts are at multiples of its byte length, and every limit is at least
    /// one cluster long, so a legal cut always exists within it.
    #[test]
    fn a_hard_cut_never_lands_inside_a_grapheme_cluster() {
        for (cluster, limit) in [
            // ZWJ family: five scalar values, one symbol.
            ("\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}", 7),
            // Flag: two regional indicators.
            ("\u{1F1F8}\u{1F1EA}", 3),
            // Combining accent after its base letter.
            ("e\u{301}", 3),
            // Skin-tone modifier on its base emoji.
            ("\u{1F44B}\u{1F3FD}", 3),
        ] {
            let text = cluster.repeat(6);
            for cuts in [Splitter::Lines, Splitter::Paragraphs] {
                let fragments =
                    split_text(&text, limit, cuts).expect("every cluster fits the limit");
                assert_eq!(fragments.concat(), text, "{cluster:?}: bytes lost");
                let mut offset = 0;
                for fragment in &fragments {
                    assert!(
                        fragment.chars().count() <= limit,
                        "{cluster:?} at limit {limit} under {cuts:?}: {fragment:?} is over size"
                    );
                    offset += fragment.len();
                    assert_eq!(
                        offset % cluster.len(),
                        0,
                        "{cluster:?} at limit {limit} under {cuts:?}: a cut at byte {offset} splits a cluster: {fragments:?}"
                    );
                }
            }
        }
    }

    /// The splitter every non-plain-text route used before grapheme-safe cuts
    /// existed: the last line feed, then the last whitespace, then exactly
    /// `limit` characters. Kept verbatim as the oracle the next test compares
    /// against.
    fn cut_by_the_previous_rule(text: &str, limit: usize) -> Vec<String> {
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

    /// Code units, `.jsonl` records and PDF pages keep the `_N` boundaries an
    /// existing corpus holds: wherever the rule before it cut
    /// only between grapheme clusters, the line rule cuts exactly where it
    /// did, blank lines included. Where it tore a cluster (inside a CRLF
    /// pair), the line rule must differ, because that cut was the defect. The
    /// plain-text rule, run on the same inputs, moves some untorn boundaries,
    /// so the comparison can fail.
    #[test]
    fn the_line_rule_cuts_where_the_previous_rule_cut() {
        let texts = [
            "fn main() {\n    let a = 1;\n\n    let b = 2;\n\n\n    call(a, b);\n}\n",
            "one two\r\n\r\nthree four\nfive six seven eight nine",
            "alpha beta gamma delta epsilon zeta eta theta iota kappa",
            "no-whitespace-anywhere-in-this-run-at-all-so-it-must-hard-cut",
            "tabs\tand\ttrailing   \n\n\n   spaces\r\nand a lone \r carriage return",
            "unicode ☃ snowman ☃ repeated ☃ across ☃ many ☃ pieces ☃ here\n\nend",
        ];
        let (mut compared, mut torn, mut moved_by_paragraphs) = (0, 0, 0);
        for text in texts {
            let boundaries: HashSet<usize> = text
                .grapheme_indices(true)
                .map(|(at, _)| at)
                .chain([text.len()])
                .collect();
            // From 2: a CRLF pair is one two-code-point cluster, and size 1
            // refuses it rather than tear it.
            for limit in 2..=text.chars().count() {
                let expected = cut_by_the_previous_rule(text, limit);
                let lines = split_text(text, limit, Splitter::Lines).expect("no cluster over 2");
                let mut offset = 0;
                let tore = expected.iter().any(|piece| {
                    offset += piece.len();
                    !boundaries.contains(&offset)
                });
                if tore {
                    torn += 1;
                    assert_ne!(lines, expected, "limit {limit} kept a torn cut in {text:?}");
                    continue;
                }
                compared += 1;
                assert_eq!(
                    lines, expected,
                    "limit {limit} moved a boundary in {text:?}"
                );
                if split_text(text, limit, Splitter::Paragraphs).expect("fits") != expected {
                    moved_by_paragraphs += 1;
                }
            }
        }
        assert!(
            compared > 100 && torn > 0,
            "precondition: both kinds of case ran ({compared} compared, {torn} torn)"
        );
        assert!(
            moved_by_paragraphs > 0,
            "the plain-text rule matched the previous rule everywhere, so this comparison cannot tell the two rules apart"
        );
    }

    /// Mixed prose with ZWJ emoji, combining marks and CRLF line ends, split
    /// at every size from the longest cluster up: each cut lands on a boundary
    /// UAX #29 itself reports, so no emoji, accent or CRLF pair is torn, and
    /// the pieces still rejoin to the input byte for byte.
    #[test]
    fn a_split_of_mixed_text_cuts_only_on_grapheme_boundaries() {
        let text = concat!(
            "Team \u{1F469}\u{200D}\u{1F4BB}\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}",
            " shipped\r\n",
            "Cafe\u{301} na\u{303}o x\u{327}\u{30C}\u{302}\r\n",
            "\r\n",
            "\u{1F3F3}\u{FE0F}\u{200D}\u{1F308}\u{1F1F8}\u{1F1EA}\u{1F44B}\u{1F3FD}",
            "\u{1F9D1}\u{1F3FF}\u{200D}\u{1F91D}\u{200D}\u{1F9D1}\u{1F3FB}\r\n",
            "end\u{301}\u{301}\u{301}",
        );
        let boundaries: HashSet<usize> = text
            .grapheme_indices(true)
            .map(|(at, _)| at)
            .chain([text.len()])
            .collect();
        let longest = text
            .graphemes(true)
            .map(|g| g.chars().count())
            .max()
            .expect("non-empty");
        assert!(longest >= 7, "precondition: a long ZWJ cluster: {longest}");
        let crlf_at: Vec<usize> = text.match_indices("\r\n").map(|(at, _)| at + 1).collect();
        assert_eq!(crlf_at.len(), 4, "precondition: four CRLF pairs");

        for cuts in [Splitter::Lines, Splitter::Paragraphs] {
            for limit in longest..=text.chars().count() {
                let fragments = split_text(text, limit, cuts).expect("every cluster fits");
                assert_eq!(fragments.concat(), text, "limit {limit}: bytes lost");
                let mut offset = 0;
                for fragment in &fragments {
                    assert!(
                        !fragment.is_empty() && fragment.chars().count() <= limit,
                        "limit {limit} under {cuts:?}: {fragment:?} is empty or over size"
                    );
                    offset += fragment.len();
                    assert!(
                        boundaries.contains(&offset),
                        "limit {limit} under {cuts:?}: a cut at byte {offset} tears a cluster: {fragments:?}"
                    );
                    assert!(
                        !crlf_at.contains(&offset),
                        "limit {limit} under {cuts:?}: a cut at byte {offset} separates CR from LF"
                    );
                }
            }
        }
    }

    /// A plain-text window holding a paragraph break, a line break and spaces
    /// cuts at the paragraph break: the coarsest boundary that fits wins.
    /// The line rule, on the same window, takes the last line
    /// break as it always has.
    #[test]
    fn a_split_prefers_a_blank_line_then_a_line_then_a_space() {
        let text = "one two\r\n\r\nthree four\nfive six seven eight nine";
        let fragments =
            split_text(text, 24, Splitter::Paragraphs).expect("no cluster is over size");
        assert_eq!(fragments[0], "one two\r\n\r\n", "{fragments:?}");
        assert_eq!(fragments[1], "three four\n", "{fragments:?}");
        assert_eq!(fragments.concat(), text);
        assert_eq!(
            split_text(text, 24, Splitter::Lines).expect("fits")[0],
            "one two\r\n\r\nthree four\n",
            "the line rule ignores the blank line"
        );

        let no_blank = "alpha beta\ngamma delta epsilon";
        assert_eq!(
            split_text(no_blank, 15, Splitter::Paragraphs).expect("fits")[0],
            "alpha beta\n",
            "a line break outranks the later space"
        );
    }

    /// An over-size content unit splits under the line rule, never the
    /// plain-text one: its window's blank line is passed over for the last
    /// line break, so a re-ingest keeps the pieces the corpus already holds.
    #[test]
    fn an_over_size_unit_splits_under_the_line_rule() {
        let body = "fn f() {\n    a();\n\n    b();\n    c();\n}\n";
        let mut nodes = vec![node(id(&["lib.rs", "f"]), Some(body), 0)];
        split_oversized_content(&mut nodes, &mut Vec::new(), size(30), &unit_rule())
            .expect("no piece id collision");
        assert_eq!(
            nodes[0].core.content.as_deref(),
            Some("fn f() {\n    a();\n\n    b();\n"),
            "{nodes:?}"
        );
    }

    /// A piece that begins mid-line did not open a blank line, even when the
    /// only thing left on that line is whitespace.
    #[test]
    fn a_line_the_previous_piece_began_is_not_a_blank_line() {
        let text = "abcdefgh   \nij\nklmnopqrst";
        let fragments = split_text(text, 9, Splitter::Paragraphs).expect("fits");
        assert_eq!(fragments.concat(), text);
        assert_eq!(fragments[0], "abcdefgh ", "{fragments:?}");
        assert_eq!(
            fragments[1], "  \nij\n",
            "the tail of line one is no blank line, so the later line break wins: {fragments:?}"
        );
    }

    /// One character longer than the declared size cannot be kept whole AND
    /// within size, so the split refuses by position and length instead of
    /// tearing it or passing an over-size piece.
    #[test]
    fn a_cluster_longer_than_the_size_is_refused_not_torn() {
        let zalgo = format!("ok {}", "e\u{301}\u{302}\u{303}\u{304}");
        let error =
            split_text(&zalgo, 4, Splitter::Lines).expect_err("a 5-code-point cluster at size 4");
        assert_eq!(
            error,
            ClusterOverSize {
                at_byte: 3,
                chars: 5,
                limit: 4
            }
        );
        let message = error.to_string();
        for needle in ["byte 3", "5 code points", "split_max_chars"] {
            assert!(message.contains(needle), "{needle}: {message}");
        }
        assert!(
            split_text(&zalgo, 5, Splitter::Lines).is_ok(),
            "the size that fits is accepted"
        );

        let mut nodes = vec![node(id(&["lib.rs", "big"]), Some(&zalgo), 0)];
        let before = nodes.clone();
        let error = split_oversized_content(&mut nodes, &mut Vec::new(), size(4), &unit_rule())
            .expect_err("the unit holds the over-size cluster");
        assert!(
            matches!(&error, SplitError::ClusterOverSize { unit, .. } if *unit == id(&["lib.rs", "big"])),
            "{error:?}"
        );
        assert_eq!(nodes, before, "a refused split leaves the graph as it was");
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

        let report = split_oversized_content(&mut nodes, &mut edges, size(100), &unit_rule())
            .expect("no piece id collision");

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
        )
        .expect("no piece id collision");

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

        let report = split_oversized_content(&mut nodes, &mut edges, size(18), &unit_rule())
            .expect("no piece id collision");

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

    /// Every piece owes its OWN dependencies: an outgoing edge whose target
    /// sits in a piece's bytes belongs to that piece, or the pieces below the
    /// head depend on nothing, compute dependency level 0, and are never
    /// re-summarised when what they use changes.
    #[test]
    fn an_outgoing_edge_lands_on_the_piece_whose_bytes_carry_its_target() {
        let big = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu";
        let wide = id(&["lib.rs", "wide"]);
        let inner = [
            (id(&["lib.rs", "wide", "a"]), 4u64),
            (id(&["lib.rs", "wide", "b"]), 30),
            (id(&["lib.rs", "wide", "c"]), 60),
        ];
        // Same OFFSET as `b`, a different FILE: a placement that tests the
        // number alone would put this on `b`'s piece.
        let elsewhere = id(&["other.rs", "helper"]);
        let mut nodes = vec![node(wide.clone(), Some(big), 0)];
        for (child, at) in &inner {
            nodes.push(node(child.clone(), Some("x"), *at));
        }
        let mut far = node(elsewhere.clone(), Some("y"), 30);
        if let Some(locator) = far.core.locator.as_mut() {
            locator.file_path = Utf8PathBuf::from("other.rs");
        }
        nodes.push(far);
        let mut edges: Vec<Edge> = inner
            .iter()
            .map(|(child, _)| depends(wide.clone(), child.clone()))
            .collect();
        edges.push(depends(wide.clone(), elsewhere.clone()));

        let report = split_oversized_content(&mut nodes, &mut edges, size(22), &unit_rule())
            .expect("no piece id collision");

        assert!(report.units[0].pieces.len() >= 3, "several pieces");
        let holder = |target: &NodeId| -> NodeId {
            edges
                .iter()
                .find(|e| &e.to == target && e.edge_family == EdgeFamily::DependsOn)
                .expect("edge survives")
                .from
                .clone()
        };
        let owners: Vec<NodeId> = inner.iter().map(|(child, _)| holder(child)).collect();
        for ((child, at), owner) in inner.iter().zip(&owners) {
            let piece = nodes
                .iter()
                .find(|n| &n.core.id == owner)
                .expect("owner is a live node");
            let locator = piece.core.locator.as_ref().expect("piece keeps a locator");
            assert!(
                (locator.start_byte..locator.end_byte).contains(at),
                "{child} sits at byte {at}, outside {owner}'s {}..{}",
                locator.start_byte,
                locator.end_byte
            );
        }
        assert_eq!(
            owners.iter().collect::<HashSet<_>>().len(),
            3,
            "three targets in three pieces land on three different pieces: {owners:?}"
        );
        assert_eq!(
            holder(&elsewhere),
            wide.piece(0),
            "a target in another file is placed by no piece's bytes, so it stays on the head"
        );
    }

    /// A tier-2 marker binds to the BYTES it marks, so it must follow them into
    /// the piece that holds them. Left on the head, every site in the unit
    /// annotates one piece and the tier-2 scope of the pieces below it is
    /// empty. Every OTHER incoming family names the whole unit, so it lands on
    /// every piece; this family is placed differently on purpose.
    #[test]
    fn an_annotates_edge_lands_on_the_piece_whose_bytes_its_site_marks() {
        let big = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu";
        let wide = id(&["lib.rs", "wide"]);
        let site = id(&["lib.rs", "wide", "#tier2:resource:0"]);
        let caller = id(&["lib.rs", "caller"]);
        let mut nodes = vec![
            node(wide.clone(), Some(big), 0),
            node(site.clone(), Some("s"), 50),
            node(caller.clone(), Some("c"), 500),
        ];
        let mut edges = vec![
            annotates(site.clone(), wide.clone()),
            depends(caller.clone(), wide.clone()),
        ];

        split_oversized_content(&mut nodes, &mut edges, size(20), &unit_rule())
            .expect("no piece id collision");

        let target = |from: &NodeId| -> NodeId {
            edges
                .iter()
                .find(|e| &e.from == from)
                .expect("edge survives")
                .to
                .clone()
        };
        let holder = nodes
            .iter()
            .find(|n| n.core.id == target(&site))
            .expect("the annotated id is a live node");
        let locator = holder.core.locator.as_ref().expect("piece keeps a locator");
        assert!(
            (locator.start_byte..locator.end_byte).contains(&50),
            "the site at byte 50 annotates {}, which spans {}..{}",
            holder.core.id,
            locator.start_byte,
            locator.end_byte
        );
        let mut called: Vec<NodeId> = edges
            .iter()
            .filter(|e| e.from == caller)
            .map(|e| e.to.clone())
            .collect();
        called.sort();
        let mut pieces: Vec<NodeId> = nodes
            .iter()
            .map(|n| n.core.id.clone())
            .filter(|n| n.as_str().starts_with(&format!("{wide}_")))
            .collect();
        pieces.sort();
        assert!(pieces.len() > 1, "precondition: the unit splits");
        assert_eq!(
            called, pieces,
            "a call names the whole unit, so it lands on every piece"
        );
    }

    /// A unit its children already hold the bytes of arrives here with no
    /// content of its own, so its pieces store none either: a piece that gained
    /// no child would otherwise keep bytes a child of another piece already
    /// carries.
    #[test]
    fn a_container_splits_from_its_region_and_its_pieces_store_no_second_copy() {
        let file = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu";
        let unit = id(&["lib.rs", "wide"]);
        let child = id(&["lib.rs", "wide", "inner"]);
        let mut container = node(unit.clone(), None, 0);
        container.core.locator = Some(locator(0, file.len() as u64));
        let mut nodes = vec![container, node(child.clone(), Some(file), 0)];
        let mut edges = vec![contains(
            unit.clone(),
            child.clone(),
            Some(ContainsSpan {
                ordinal: 0,
                start: 0,
                end: file.len() as u64,
            }),
        )];

        let report = split_oversized_units(
            &mut nodes,
            &mut edges,
            size(18),
            Splitter::Lines,
            &unit_rule(),
            &|n| {
                let l = n.core.locator.as_ref()?;
                Some(file[l.start_byte as usize..l.end_byte as usize].to_owned())
            },
        )
        .expect("no piece id collision");

        let minted = &report
            .units
            .iter()
            .find(|u| u.original == unit)
            .expect("the container's region is a split candidate")
            .pieces;
        let pieces: Vec<&Node> = nodes
            .iter()
            .filter(|n| minted.contains(&n.core.id))
            .collect();
        assert!(pieces.len() > 1, "the container's region is over size");
        assert!(
            pieces.iter().all(|n| n.core.content.is_none()),
            "a piece of a container stores no second copy of its children's bytes"
        );
        assert!(
            edges.iter().any(|e| pieces
                .iter()
                .any(|p| p.core.id == e.from && e.to.as_str().starts_with(child.as_str()))),
            "the child still hangs from a piece"
        );
    }

    /// A call names the whole function, and a split function is all of its
    /// pieces: an incoming dependency lands on EVERY piece, so a change in any
    /// piece reaches its callers. An `annotates` edge stays on the one piece
    /// whose bytes its site marks. Any other verb (a link, a rename alias) is
    /// no dependency and stays on the head, so it is counted once.
    ///
    /// A unit test of `repoint_edges` on hand-built edges: the language-server
    /// passes make their edges after the split, and `tests/it/split_callers.rs`
    /// proves those at ingest level.
    #[test]
    fn an_incoming_reference_to_a_split_unit_lands_on_every_piece() {
        let big = "aaaaaaaaaaaaaaaaaa\nbbbbbbbbbbbbbbbbbb\ncccccccccccccccccc\n";
        let wide = id(&["lib.rs", "wide"]);
        let site = id(&["lib.rs", "wide", "#tier2:resource:0"]);
        let caller = id(&["lib.rs", "caller"]);
        for verb in [
            "calls",
            "imports",
            hylla_model::edge::ANNOTATES_VERB,
            hylla_model::edge::LINKS_TO_VERB,
            "renamed-to",
        ] {
            let mut nodes = vec![
                node(wide.clone(), Some(big), 0),
                node(site.clone(), Some("s"), 25),
                node(caller.clone(), Some("c"), 500),
            ];
            let from = if verb == hylla_model::edge::ANNOTATES_VERB {
                site.clone()
            } else {
                caller.clone()
            };
            let mut edges = vec![Edge {
                relation_kind: Some(verb.into()),
                ..depends(from.clone(), wide.clone())
            }];

            let report = split_oversized_content(&mut nodes, &mut edges, size(20), &unit_rule())
                .expect("no piece id collision");

            let pieces = &report
                .units
                .iter()
                .find(|u| u.original == wide)
                .expect("the function splits")
                .pieces;
            assert_eq!(pieces.len(), 3, "{verb}: precondition: three pieces");
            let mut targets: Vec<NodeId> = edges
                .iter()
                .filter(|e| e.from == from && e.relation_kind.as_deref() == Some(verb))
                .map(|e| e.to.clone())
                .collect();
            targets.sort();
            if verb == hylla_model::edge::ANNOTATES_VERB {
                assert_eq!(
                    targets,
                    vec![wide.piece(1)],
                    "{verb}: the site at byte 25 marks the second piece only"
                );
            } else if verb == hylla_model::edge::LINKS_TO_VERB || verb == "renamed-to" {
                assert_eq!(
                    targets,
                    vec![wide.piece(0)],
                    "{verb}: no dependency, so one edge, on the head"
                );
            } else {
                assert_eq!(
                    targets,
                    vec![wide.piece(0), wide.piece(1), wide.piece(2)],
                    "{verb}: one edge per piece"
                );
            }
        }
    }

    /// A unit nested in a piece of a split unit that calls that unit lands on
    /// every piece but the one holding it: that piece holds it by containment.
    #[test]
    fn an_incoming_call_from_a_unit_nested_in_a_piece_skips_that_piece() {
        let big = "aaaaaaaaaaaaaaaaaa\nbbbbbbbbbbbbbbbbbb\ncccccccccccccccccc\n";
        let wide = id(&["lib.rs", "wide"]);
        let nested = id(&["lib.rs", "wide", "nested"]);
        let mut nodes = vec![
            node(wide.clone(), Some(big), 0),
            node(nested.clone(), Some("n"), 25),
        ];
        let mut edges = vec![Edge {
            relation_kind: Some("calls".into()),
            ..depends(nested.clone(), wide.clone())
        }];

        let report = split_oversized_content(&mut nodes, &mut edges, size(20), &unit_rule())
            .expect("no piece id collision");

        assert_eq!(
            report.units[0].pieces.len(),
            3,
            "precondition: three pieces"
        );
        let mut targets: Vec<NodeId> = edges
            .iter()
            .filter(|e| e.from == nested)
            .map(|e| e.to.clone())
            .collect();
        targets.sort();
        assert_eq!(
            targets,
            vec![wide.piece(0), wide.piece(2)],
            "the second piece holds byte 25, where the caller opens"
        );
    }

    /// Both endpoints split: the `to` side must not consume the edge and leave
    /// `from` naming an id the split removed.
    #[test]
    fn an_edge_between_two_split_units_keeps_both_endpoints_live() {
        let big = "alpha beta gamma delta epsilon zeta eta theta iota kappa";
        let wide = id(&["lib.rs", "wide"]);
        let tall = id(&["lib.rs", "tall"]);
        let mut nodes = vec![
            node(wide.clone(), Some(big), 0),
            node(tall.clone(), Some(big), 500),
        ];
        let mut edges = vec![depends(wide.clone(), tall.clone())];

        split_oversized_content(&mut nodes, &mut edges, size(18), &unit_rule())
            .expect("no piece id collision");

        let live: HashSet<&str> = nodes.iter().map(|n| n.core.id.as_str()).collect();
        for edge in &edges {
            assert!(
                live.contains(edge.from.as_str()),
                "dangling `from` {}",
                edge.from
            );
            assert!(live.contains(edge.to.as_str()), "dangling `to` {}", edge.to);
        }
    }

    /// Both sides split and the target is NESTED in the source: the edge leaves
    /// from the source piece holding the target's bytes, once for each target
    /// piece. The target's own id is gone by then, so only its first piece can
    /// place it; leaving from the head instead leaves the piece that really
    /// uses it depending on nothing.
    #[test]
    fn an_edge_to_a_nested_unit_that_also_split_leaves_the_piece_holding_it() {
        let file = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi";
        let unit = id(&["lib.rs", "wide"]);
        let child = id(&["lib.rs", "wide", "inner"]);
        let mut container = node(unit.clone(), None, 0);
        container.core.locator = Some(locator(0, file.len() as u64));
        let mut nodes = vec![container, node(child.clone(), Some(&file[20..]), 20)];
        let mut edges = vec![depends(unit.clone(), child.clone())];

        let report = split_oversized_units(
            &mut nodes,
            &mut edges,
            size(18),
            Splitter::Lines,
            &unit_rule(),
            &|n| {
                let l = n.core.locator.as_ref()?;
                Some(file[l.start_byte as usize..l.end_byte as usize].to_owned())
            },
        )
        .expect("no piece id collision");

        assert!(
            [&unit, &child]
                .iter()
                .all(|split| report.units.iter().any(|u| &u.original == *split)),
            "precondition: both endpoints split: {:?}",
            report.units
        );
        let child_pieces = &report
            .units
            .iter()
            .find(|u| u.original == child)
            .expect("the child split")
            .pieces;
        let mut targets: Vec<NodeId> = edges.iter().map(|e| e.to.clone()).collect();
        targets.sort();
        let mut expected = child_pieces.clone();
        expected.sort();
        assert_eq!(
            targets, expected,
            "a reference lands on every piece, once each"
        );
        let sources: HashSet<&NodeId> = edges.iter().map(|e| &e.from).collect();
        let [source] = sources.into_iter().collect::<Vec<_>>()[..] else {
            panic!("every fanned edge leaves one source piece: {edges:?}");
        };
        let holder = nodes
            .iter()
            .find(|n| &n.core.id == source)
            .expect("the source is a live node");
        let l = holder.core.locator.as_ref().expect("piece keeps a locator");
        assert!(
            (l.start_byte..l.end_byte).contains(&20),
            "the target opens at byte 20, outside {}'s {}..{}",
            source,
            l.start_byte,
            l.end_byte
        );
        assert_ne!(source, &unit.piece(0), "the head ends before byte 20");
    }

    /// `_N` is the ruled spelling, so a sibling genuinely named `wide_0` leaves
    /// no collision-free enumeration: refuse, naming both, rather than let two
    /// nodes clobber each other under one id.
    #[test]
    fn a_piece_id_a_sibling_already_carries_is_refused_by_name() {
        let big = "alpha beta gamma delta epsilon zeta eta theta iota kappa";
        let wide = id(&["lib.rs", "wide"]);
        let sibling = id(&["lib.rs", "wide_0"]);
        let mut nodes = vec![
            node(wide.clone(), Some(big), 0),
            node(sibling.clone(), Some("s"), 500),
        ];
        let before = nodes.clone();
        let mut edges = vec![depends(sibling.clone(), wide.clone())];

        let error = split_oversized_content(&mut nodes, &mut edges, size(18), &unit_rule())
            .expect_err("the minted id is taken");
        let SplitError::IdCollision(error) = error else {
            panic!("expected an id collision, got {error:?}");
        };

        assert_eq!(error.unit, wide);
        assert_eq!(error.piece, sibling);
        assert_eq!(error.chars, big.chars().count());
        let message = error.to_string();
        // A run launched with the per-ingest flag overrides the global key, so
        // a refusal naming only the global one sends the operator to a knob
        // this run never read.
        for needle in [
            sibling.as_str(),
            "split_max_chars",
            "ingest.split.max_chars",
        ] {
            assert!(
                message.contains(needle),
                "the refusal must name {needle}: {message}"
            );
        }
        assert!(
            !message.contains("--split-max-chars"),
            "every route reaches this refusal, and a CLI flag names a switch an \
             MCP caller cannot set: {message}"
        );
        assert_eq!(nodes, before, "a refused split leaves the graph as it was");
    }

    /// The tiling `ContainsSpan` promises, held where the pieces carry real
    /// byte ranges: replaying a container's spans in ordinal order walks the
    /// split child's bytes front to back with no gap and no overlap.
    #[test]
    fn the_fan_of_a_split_child_tiles_its_original_span() {
        let big = "alpha beta gamma delta epsilon zeta eta theta iota kappa";
        let file = id(&["lib.rs"]);
        let unit = id(&["lib.rs", "wide"]);
        let mut nodes = vec![
            node(file.clone(), None, 0),
            node(unit.clone(), Some(big), 0),
        ];
        let mut edges = vec![contains(
            file.clone(),
            unit,
            Some(ContainsSpan {
                ordinal: 0,
                start: 0,
                end: big.len() as u64,
            }),
        )];

        split_oversized_content(&mut nodes, &mut edges, size(18), &unit_rule())
            .expect("no piece id collision");

        let mut fan: Vec<ContainsSpan> = edges
            .iter()
            .filter(|e| e.from == file)
            .filter_map(|e| e.span)
            .collect();
        fan.sort_by_key(|s| s.ordinal);
        assert!(fan.len() > 1, "the unit must split: {fan:?}");
        let mut cursor = 0;
        for (ordinal, span) in fan.iter().enumerate() {
            assert_eq!(u32::try_from(ordinal), Ok(span.ordinal), "{fan:?}");
            assert_eq!(span.start, cursor, "a gap or an overlap: {fan:?}");
            cursor = span.end;
        }
        assert_eq!(cursor, big.len() as u64, "the fan stops short: {fan:?}");
    }

    /// RESIDUAL, measured: a split unit carrying NO locator has no piece ranges
    /// to narrow to, so the fan repeats the ORIGINAL span once per piece — an
    /// overlap, not a gap. Reachable wherever content is not byte-addressable
    /// (PDF/EPUB pages). Pinned so the shape is visible rather than
    /// discovered again.
    #[test]
    fn a_fanned_contains_span_repeats_when_the_pieces_have_no_byte_range() {
        let text = "alpha beta gamma delta epsilon zeta eta theta iota kappa";
        let doc = id(&["book.epub"]);
        let page = id(&["book.epub", "page-1"]);
        let mut unlocated = node(page.clone(), Some(text), 0);
        unlocated.core.locator = None;
        let mut nodes = vec![node(doc.clone(), None, 0), unlocated];
        let whole = ContainsSpan {
            ordinal: 0,
            start: 0,
            end: text.len() as u64,
        };
        let mut edges = vec![contains(doc, page, Some(whole))];

        split_oversized_content(&mut nodes, &mut edges, size(18), &unit_rule())
            .expect("no piece id collision");

        let spans: Vec<ContainsSpan> = edges.iter().filter_map(|e| e.span).collect();
        assert!(spans.len() > 1, "the page splits: {spans:?}");
        assert!(
            spans
                .iter()
                .all(|s| (s.start, s.end) == (whole.start, whole.end)),
            "every piece keeps the original range: {spans:?}"
        );
    }

    /// RESIDUAL, measured: a `contains` span is never RE-CUT to the piece it
    /// lands on, so a child whose bytes straddle a cut names bytes past its new
    /// parent's end, and the piece after the cut holds no span for them.
    #[test]
    fn a_child_straddling_a_cut_names_bytes_past_its_parent_piece() {
        let big = "alpha beta gamma delta epsilon zeta eta theta iota kappa";
        let unit = id(&["lib.rs", "wide"]);
        let child = id(&["lib.rs", "wide", "straddles"]);
        let mut straddling = node(child.clone(), Some("x"), 10);
        if let Some(l) = straddling.core.locator.as_mut() {
            l.end_byte = 30;
        }
        let mut nodes = vec![node(unit.clone(), Some(big), 0), straddling];
        let mut edges = vec![contains(
            unit.clone(),
            child.clone(),
            Some(ContainsSpan {
                ordinal: 0,
                start: 10,
                end: 30,
            }),
        )];

        split_oversized_content(&mut nodes, &mut edges, size(18), &unit_rule())
            .expect("no piece id collision");

        let edge = edges
            .iter()
            .find(|e| e.to == child)
            .expect("the child keeps a parent");
        assert_eq!(edge.from, unit.piece(0), "placed by its START byte");
        let span = edge.span.expect("the span survives");
        let parent = nodes
            .iter()
            .find(|n| n.core.id == edge.from)
            .expect("the parent is a live node");
        let end = parent
            .core
            .locator
            .as_ref()
            .expect("a piece has a locator")
            .end_byte;
        assert_eq!(
            (span.start, span.end, end),
            (10, 30, 17),
            "the span is the child's own, uncut by the piece boundary"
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

        let report = split_oversized_units(
            &mut nodes,
            &mut edges,
            size(20),
            Splitter::Lines,
            &unit_rule(),
            &|n| {
                let l = n.core.locator.as_ref()?;
                Some(file[l.start_byte as usize..l.end_byte as usize].to_owned())
            },
        )
        .expect("no piece id collision");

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
        let report = split_oversized_units(
            &mut nodes,
            &mut Vec::new(),
            size(20),
            Splitter::Lines,
            &unit_rule(),
            &|_| None,
        )
        .expect("no piece id collision");
        assert!(report.is_empty());
        assert_eq!(nodes, vec![unit]);
    }

    /// Both sides split: every fanned piece hangs from the PARENT piece whose
    /// own bytes hold it. Placed once for the whole fan, every piece after the
    /// first lands on a parent that ends before it begins.
    #[test]
    fn each_piece_of_a_split_child_hangs_from_the_parent_piece_holding_it() {
        let file = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi";
        let unit = id(&["lib.rs", "wide"]);
        let child = id(&["lib.rs", "wide", "inner"]);
        let mut container = node(unit.clone(), None, 0);
        container.core.locator = Some(locator(0, file.len() as u64));
        let mut nodes = vec![container, node(child.clone(), Some(&file[20..]), 20)];
        let mut edges = vec![contains(
            unit.clone(),
            child.clone(),
            Some(ContainsSpan {
                ordinal: 0,
                start: 20,
                end: file.len() as u64,
            }),
        )];

        split_oversized_units(
            &mut nodes,
            &mut edges,
            size(18),
            Splitter::Lines,
            &unit_rule(),
            &|n| {
                let l = n.core.locator.as_ref()?;
                Some(file[l.start_byte as usize..l.end_byte as usize].to_owned())
            },
        )
        .expect("no piece id collision");

        let extent = |id: &NodeId| -> (u64, u64) {
            let l = nodes
                .iter()
                .find(|n| &n.core.id == id)
                .expect("a live node")
                .core
                .locator
                .as_ref()
                .expect("piece keeps a locator");
            (l.start_byte, l.end_byte)
        };
        let fanned: Vec<&Edge> = edges
            .iter()
            .filter(|e| e.edge_family == EdgeFamily::Contains)
            .collect();
        assert!(fanned.len() > 1, "precondition: the child split too");
        assert!(
            fanned.iter().map(|e| &e.from).collect::<HashSet<_>>().len() > 1,
            "every piece hangs from one parent: {:?}",
            fanned.iter().map(|e| e.from.as_str()).collect::<Vec<_>>()
        );
        for edge in fanned {
            let (from_start, from_end) = extent(&edge.from);
            let (to_start, _) = extent(&edge.to);
            assert!(
                (from_start..from_end).contains(&to_start),
                "{} opens at {to_start}, outside its parent {}'s {from_start}..{from_end}",
                edge.to,
                edge.from
            );
        }
    }

    /// A locator points at a place, so a piece's line and column are its OWN.
    /// Left as the original's, everything that opens a node at its locator —
    /// an editor, a GDD edit, a reviewer — lands somewhere else.
    #[test]
    fn each_piece_carries_the_line_and_column_of_its_own_bytes() {
        let big = "alpha beta\ngamma delta\nepsilon zeta\neta theta iota\n";
        let mut nodes = vec![node(id(&["lib.rs", "big"]), Some(big), 0)];
        nodes[0].core.locator = Some(Locator {
            start_line: 1,
            start_col: 0,
            end_line: 5,
            end_col: 0,
            ..locator(0, big.len() as u64)
        });
        let mut edges = Vec::new();

        split_oversized_content(&mut nodes, &mut edges, size(12), &unit_rule())
            .expect("no piece id collision");

        assert!(nodes.len() > 2, "precondition: several pieces");
        assert!(
            nodes
                .iter()
                .filter_map(|n| n.core.locator.as_ref().map(|l| l.start_line))
                .collect::<HashSet<_>>()
                .len()
                > 1,
            "every piece kept the original's start line"
        );
        for piece in &nodes {
            let l = piece.core.locator.as_ref().expect("piece keeps a locator");
            let before = &big[..l.start_byte as usize];
            let after = &big[..l.end_byte as usize];
            let at = |text: &str| -> (u32, u32) {
                let line = 1 + text.matches('\n').count() as u32;
                let col = text
                    .rfind('\n')
                    .map_or(text.len(), |nl| text.len() - nl - 1) as u32;
                (line, col)
            };
            assert_eq!(
                (l.start_line, l.start_col),
                at(before),
                "{} opens at the wrong place",
                piece.core.id
            );
            assert_eq!(
                (l.end_line, l.end_col),
                at(after),
                "{} closes at the wrong place",
                piece.core.id
            );
        }
    }

    #[test]
    fn piece_byte_ranges_tile_the_original_and_rehash_their_own_bytes() {
        let big = "alpha beta gamma delta epsilon zeta eta theta";
        let mut nodes = vec![node(id(&["lib.rs", "big"]), Some(big), 40)];
        let mut edges = Vec::new();

        split_oversized_content(&mut nodes, &mut edges, size(12), &unit_rule())
            .expect("no piece id collision");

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
