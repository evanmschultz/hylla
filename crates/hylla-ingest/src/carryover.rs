//! Summary carry-over across a re-ingest.
//!
//! A node that depends on nothing that changed KEEPS its summary; a node whose
//! own bytes changed, or any of whose dependencies changed, owes a new one all
//! the way up to the artifact. Without this, every re-ingest
//! re-spends the whole corpus's tokens.
//!
//! "Changed" is a node that is new, whose own bytes changed (its kind, name,
//! text, file, own span hash or calls out of the graph), whose surrounding
//! text changed (all text directly above it back to a blank line, the raw
//! bytes of a range no piece of its own holds, the head of each container
//! that holds it), whose own dependencies are not the ones it had (a summary
//! built from a callee that is gone describes a call that is not there), or
//! that spells, in the same file, the name of something that changed there
//! (a constant, a type, a macro, an import, a callee no edge reaches). A
//! node that only moved in its file, or whose file changed elsewhere, says
//! what it said before, so it seeds nothing; the keep step still writes its
//! row with its new place, because it compares whole rows. When unsure it
//! seeds: a missed seed is a stale summary, an extra one only costs time.
//! Only the files whose raw bytes changed are read around their nodes.
//! "Depends on" is [`Edge::is_dependency_ordering`] plus containment: a
//! container's summary accumulates from its children, which is what carries
//! staleness up to the artifact node.
//!
//! The same set is what the unchanged-row keep must restate: a dependant owes
//! a new generation, and with it a new row id, whether or not it held a
//! summary.

use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::num::NonZeroU32;

use camino::Utf8Path;
use hylla_llm::EmbedOutcome;
use hylla_llm::fallback::{FallbackAction, FallbackEvent, FallbackField};
use hylla_model::node::SOURCE_FILE_KIND;
use hylla_model::{
    Edge, EdgeFamily, EnrichmentStatus, HashHex, Locator, Node, NodeCore, NodeId, Snapshot,
};
use hylla_storage::{EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite};

use crate::builder::code::INTERSTITIAL_KIND;
use crate::embedding::{ContentEmbeddingRuntime, ContentFallback, EmbeddingLowerError};

/// What the carry-over decided, for the ingest report.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CarryOverReport {
    /// Candidate nodes that kept the previous summary.
    pub summaries_carried: usize,
    /// Candidate nodes the previous ingest had summarised that now owe a new
    /// one.
    pub summaries_invalidated: usize,
}

/// Copies each previous summary onto its candidate node, except where the node
/// or anything it depends on changed.
///
/// `previous` is the node set at the base snapshot and `previous_edges` its
/// edges there; `nodes` are the candidate's nodes, which ingest builds with
/// no enrichment, and `edges` the candidate's.
pub fn carry_summaries(
    previous: &HashMap<NodeId, Node>,
    previous_edges: &[Edge],
    nodes: &mut [Node],
    edges: &[Edge],
) -> CarryOverReport {
    let stale = restated(previous, previous_edges, nodes, edges);
    carry(previous, nodes, &stale)
}

/// Whether `edge` makes its `from` node's summary accumulate its `to` node's.
fn accumulates(edge: &Edge) -> bool {
    edge.edge_family == EdgeFamily::Contains || edge.is_dependency_ordering()
}

/// One dependency of a node: what it depends on, and how.
type Dependency<'a> = (&'a str, &'a str, &'a str);

/// Each node's accumulating dependencies among `edges`.
fn dependencies<'a>(
    edges: impl Iterator<Item = &'a Edge>,
) -> HashMap<&'a NodeId, BTreeSet<Dependency<'a>>> {
    let mut out: HashMap<&NodeId, BTreeSet<Dependency<'_>>> = HashMap::new();
    for edge in edges.filter(|edge| accumulates(edge)) {
        out.entry(&edge.from).or_default().insert((
            edge.to.as_str(),
            edge.edge_family.as_str(),
            edge.relation_kind.as_deref().unwrap_or(""),
        ));
    }
    out
}

/// Whether what `after` says differs from what `before` said.
///
/// First what the node holds itself: its kind, its name, its text, its file,
/// the hash of its own span, and the calls it makes out of the graph (a
/// callee outside it has no node whose change would reach this one). The span
/// hash covers the node's own normalized bytes and no offset, so a node moved
/// by an edit above it reads as unchanged. Its place and its file's hashes are
/// left out: they change with any edit to the file, and a node seeded by them
/// would restate every node that depends on it. A node with no locator, such
/// as a source file whose text is its content, is compared by that content.
///
/// Then what its file says around it, read from the pieces that tile the file
/// on each side ([`FileText`]): its leading block, all text directly above it
/// back to the nearest blank line, whatever the syntax (the developer's
/// ruling: editing only the doc comment changes the item, and attributes and
/// decorators say what it is too); the raw bytes of its range when it holds
/// no content and no piece of its own tiles it (a markdown section, a marker),
/// which its normalized span hash reads past; and the head of each container
/// that holds it, out to the outermost ([`Side::head`]: the container's
/// leading block and its header, so an attribute added above an impl, a
/// decorator above a class, a `#[cfg]` on an enclosing module, an impl's
/// bounds or a class's base all reach each member). Where the pieces do not
/// hold its file's text (a markdown file, a file that is not UTF-8), any
/// change to the file's raw bytes seeds it: a missed seed is a stale summary,
/// an extra one only costs time.
fn own_bytes_changed<'a>(
    before: &'a NodeCore,
    before_side: &'a Side<'a>,
    after: &'a NodeCore,
    after_side: &'a Side<'a>,
    same: &mut SameBytes<'a>,
) -> bool {
    fn span(core: &NodeCore) -> Option<(&Utf8Path, &HashHex)> {
        core.locator
            .as_ref()
            .map(|l| (l.file_path.as_path(), &l.region_hash))
    }
    if before.kind != after.kind
        || before.name != after.name
        || before.content != after.content
        || before.external_calls != after.external_calls
        || span(before) != span(after)
    {
        return true;
    }
    let (Some(was), Some(is)) = (before.locator.as_ref(), after.locator.as_ref()) else {
        return false;
    };
    // The same raw file and the same place: every byte around the node is
    // what it was.
    if was.file_raw_hash == is.file_raw_hash
        && was.start_byte == is.start_byte
        && was.end_byte == is.end_byte
    {
        return false;
    }
    let (Some(old), Some(new)) = (
        before_side.text(&was.file_path),
        after_side.text(&is.file_path),
    ) else {
        return was.file_raw_hash != is.file_raw_hash;
    };
    let (Some(old_range), Some(new_range)) = (old.range(was), new.range(is)) else {
        return was.file_raw_hash != is.file_raw_hash;
    };
    let old_block = (old.block_start(old_range.0), old_range.0);
    let new_block = (new.block_start(new_range.0), new_range.0);
    if !same.bytes(
        (was.file_path.as_path(), old),
        old_block,
        (is.file_path.as_path(), new),
        new_block,
    ) {
        return true;
    }
    let untiled = |side: &Side<'_>, core: &NodeCore| !side.tiled.contains(&core.id);
    if before.content.is_none()
        && (untiled(before_side, before) || untiled(after_side, after))
        && !same.bytes(
            (was.file_path.as_path(), old),
            old_range,
            (is.file_path.as_path(), new),
            new_range,
        )
    {
        return true;
    }
    let (old_holders, new_holders) = (
        before_side.holders(&before.id),
        after_side.holders(&after.id),
    );
    old_holders.len() != new_holders.len()
        || old_holders
            .iter()
            .zip(&new_holders)
            .any(|(old, new)| head_changed(before_side, old, after_side, new, same))
}

/// Whether the head of the container `after` ([`Side::head`]) differs from
/// that of `before`.
fn head_changed<'a>(
    before_side: &'a Side<'a>,
    before: &'a NodeCore,
    after_side: &'a Side<'a>,
    after: &'a NodeCore,
    same: &mut SameBytes<'a>,
) -> bool {
    match (before_side.head(before), after_side.head(after)) {
        (None, None) => false,
        (Some((old_file, old_text, old_head)), Some((new_file, new_text, new_head))) => !same
            .bytes(
                (old_file, old_text),
                old_head,
                (new_file, new_text),
                new_head,
            ),
        _ => true,
    }
}

/// One side's nodes in the files whose raw bytes changed, as the files they
/// tile: what [`own_bytes_changed`] and [`seed_by_name`] read around a
/// node. A file whose raw bytes are the same on both sides has no node here:
/// none of its nodes can have changed around it.
struct Side<'a> {
    /// Each file's pieces: the located nodes holding the exact text of their
    /// range. A file's text is stitched from them on first use, so only the
    /// files a changed node sits in are ever stitched.
    pieces: HashMap<&'a Utf8Path, (Vec<Piece<'a>>, OnceCell<FileText>)>,
    /// Each node's direct container, when that container is no file holder:
    /// the node whose header the node reads.
    container: HashMap<&'a NodeId, &'a NodeCore>,
    /// Each container's items, by where each starts, in order, and its
    /// header once read.
    items: HashMap<&'a NodeId, Items>,
    /// The nodes whose bytes their own pieces tile: a change inside one
    /// reaches it through its pieces.
    tiled: HashSet<&'a NodeId>,
    /// Each container's members, the inverse of `container`.
    members: HashMap<&'a NodeId, Vec<&'a NodeCore>>,
}

/// A container's items, by where each starts, in order, and its header once
/// read.
type Items = (Vec<u64>, OnceCell<Option<(usize, usize)>>);

/// One piece of a file: its range, its id (the tie-break between two pieces
/// of one range) and its text.
type Piece<'a> = (u64, u64, &'a NodeId, &'a str);

impl<'a> Side<'a> {
    /// The side of `nodes` and `edges` in `files` alone.
    fn of(
        nodes: impl Iterator<Item = &'a Node>,
        edges: &'a [Edge],
        files: &HashSet<&'a Utf8Path>,
    ) -> Self {
        let mut by_id: HashMap<&'a NodeId, &'a NodeCore> = HashMap::new();
        let mut pieces: HashMap<&'a Utf8Path, (Vec<Piece<'a>>, OnceCell<FileText>)> =
            HashMap::new();
        let in_files = |node: &&'a Node| {
            node.core
                .locator
                .as_ref()
                .is_some_and(|at| files.contains(at.file_path.as_path()))
        };
        for node in nodes.filter(in_files) {
            by_id.insert(&node.core.id, &node.core);
            let (Some(at), Some(text)) = (node.core.locator.as_ref(), node.core.content.as_deref())
            else {
                continue;
            };
            if at.start_byte < at.end_byte
                && u64::try_from(text.len()).is_ok_and(|len| len == at.end_byte - at.start_byte)
            {
                pieces.entry(at.file_path.as_path()).or_default().0.push((
                    at.start_byte,
                    at.end_byte,
                    &node.core.id,
                    text,
                ));
            }
        }
        let mut container: HashMap<&'a NodeId, &'a NodeCore> = HashMap::new();
        let mut items: HashMap<&'a NodeId, Items> = HashMap::new();
        let mut tiled = HashSet::new();
        for edge in edges
            .iter()
            .filter(|e| e.edge_family == EdgeFamily::Contains)
        {
            if edge.span.is_none() {
                continue;
            }
            let (Some(&holder), Some(&item)) = (by_id.get(&edge.from), by_id.get(&edge.to)) else {
                if by_id.contains_key(&edge.from) {
                    tiled.insert(&edge.from);
                }
                continue;
            };
            tiled.insert(&edge.from);
            let (Some(outer), Some(inner)) = (holder.locator.as_ref(), item.locator.as_ref())
            else {
                continue;
            };
            if holder.kind == SOURCE_FILE_KIND
                || outer.file_path != inner.file_path
                || inner.start_byte < outer.start_byte
            {
                continue;
            }
            // A node held twice reads the header of the lesser id, on each
            // side alike.
            container
                .entry(&item.id)
                .and_modify(|held| {
                    if holder.id < held.id {
                        *held = holder;
                    }
                })
                .or_insert(holder);
            if item.kind != INTERSTITIAL_KIND {
                items
                    .entry(&holder.id)
                    .or_default()
                    .0
                    .push(inner.start_byte);
            }
        }
        for (starts, _) in items.values_mut() {
            starts.sort_unstable();
        }
        let mut members: HashMap<&'a NodeId, Vec<&'a NodeCore>> = HashMap::new();
        for (&item, holder) in &container {
            if let Some(&item) = by_id.get(item) {
                members.entry(&holder.id).or_default().push(item);
            }
        }
        Self {
            pieces,
            container,
            items,
            tiled,
            members,
        }
    }

    /// `file`'s text as its pieces hold it, stitched once.
    fn text(&self, file: &Utf8Path) -> Option<&FileText> {
        let (pieces, text) = self.pieces.get(file)?;
        Some(text.get_or_init(|| FileText::stitch(pieces)))
    }

    /// The containers holding `id`, the direct one first, out to the
    /// outermost one that is no file holder.
    fn holders(&self, id: &NodeId) -> Vec<&'a NodeCore> {
        let mut out: Vec<&'a NodeCore> = Vec::new();
        let mut at = id;
        while let Some(&holder) = self.container.get(at) {
            // Two nodes holding each other over one range would loop.
            if out.iter().any(|seen| seen.id == holder.id) {
                break;
            }
            out.push(holder);
            at = &holder.id;
        }
        out
    }

    /// The head of the container `holder`: its leading block, from where
    /// that begins (so the attributes and decorators above it count), to the
    /// end of its header ([`FileText::header`]). Its file, the file's text,
    /// and the head's range in it.
    fn head(&self, holder: &'a NodeCore) -> Option<(&'a Utf8Path, &FileText, (usize, usize))> {
        let at = holder.locator.as_ref()?;
        let text = self.text(&at.file_path)?;
        let (starts, header) = self.items.get(&holder.id)?;
        let (start, end) = (*header.get_or_init(|| text.header(at, starts)))?;
        Some((at.file_path.as_path(), text, (text.block_start(start), end)))
    }
}

/// One file's text as its pieces hold it, and where each blank line ends.
struct FileText {
    text: String,
    /// The byte after each line that holds only whitespace, in order.
    blank_ends: Vec<usize>,
    /// Whether the pieces covered every byte up to the text's end. A hole
    /// is filled with NUL bytes so offsets stay true, but its bytes are
    /// unknown, so nothing in such a file is compared by them.
    whole: bool,
}

impl FileText {
    /// The text of `pieces`, laid end to end by range. Where pieces overlap,
    /// the one starting first, then the longer, then the lesser id wins:
    /// an order that does not depend on how the nodes were read.
    fn stitch(pieces: &[Piece<'_>]) -> Self {
        let mut ordered: Vec<&Piece<'_>> = pieces.iter().collect();
        ordered.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)).then(a.2.cmp(b.2)));
        let mut text = String::new();
        let mut whole = true;
        for &&(start, end, _, piece) in &ordered {
            let (Ok(start), Ok(end)) = (usize::try_from(start), usize::try_from(end)) else {
                whole = false;
                continue;
            };
            if end <= text.len() {
                continue;
            }
            if start > text.len() {
                whole = false;
                text.push_str(&"\0".repeat(start - text.len()));
            }
            match piece.get(text.len() - start..) {
                Some(rest) => text.push_str(rest),
                None => whole = false,
            }
        }
        let mut blank_ends = Vec::new();
        let mut line_start = 0;
        for (at, byte) in text.bytes().enumerate() {
            if byte == b'\n' {
                if text[line_start..at].trim().is_empty() {
                    blank_ends.push(at + 1);
                }
                line_start = at + 1;
            }
        }
        Self {
            text,
            blank_ends,
            whole,
        }
    }

    /// `at`'s range in this text, when the pieces hold every byte of it.
    fn range(&self, at: &Locator) -> Option<(usize, usize)> {
        let start = usize::try_from(at.start_byte).ok()?;
        let end = usize::try_from(at.end_byte).ok()?;
        (self.whole && start <= end && end <= self.text.len()).then_some((start, end))
    }

    /// The header of a container at `at` whose items start at `starts`, in
    /// order: from its start to the first item that begins a line of its
    /// own, cut at the last blank line above that item when one lies inside,
    /// so the item's leading block stays out. An item sharing a line with
    /// the text before it, such as a trait bound, is part of the header.
    /// With no item on a line of its own, the whole container is its header.
    /// Each byte is read once.
    fn header(&self, at: &Locator, starts: &[u64]) -> Option<(usize, usize)> {
        let (start, end) = self.range(at)?;
        let bytes = self.text.as_bytes();
        let mut scanned = start;
        let mut line: Option<usize> = None;
        for &item in starts {
            let item = usize::try_from(item).ok()?;
            if item < scanned || item > end {
                continue;
            }
            if let Some(newline) = bytes[scanned..item].iter().rposition(|&b| b == b'\n') {
                line = Some(scanned + newline + 1);
            }
            scanned = item;
            if let Some(line) = line
                && self
                    .text
                    .get(line..item)
                    .is_some_and(|lead| lead.trim().is_empty())
            {
                let cut = self.block_start(item);
                return Some((start, if cut > start { cut } else { item }));
            }
        }
        Some((start, end))
    }

    /// Where the leading block of an item starting at `start` begins: just
    /// after the last blank line that ends at or before `start`, or the
    /// file's start.
    fn block_start(&self, start: usize) -> usize {
        let after = self.blank_ends.partition_point(|&end| end <= start);
        after.checked_sub(1).map_or(0, |i| self.blank_ends[i])
    }
}

/// Byte comparisons between the two sides, each run once per pair of start
/// offsets: how far the two texts agree from there is kept and extended as
/// longer ranges are asked. Every leading block of one stretch between two
/// blank lines starts at one offset, so a stretch's bytes are read once
/// however many items it holds.
#[derive(Default)]
struct SameBytes<'a> {
    agreed: HashMap<(&'a Utf8Path, usize, &'a Utf8Path, usize), (usize, bool)>,
}

impl<'a> SameBytes<'a> {
    /// Whether `old`'s text in `old_range` is `new`'s text in `new_range`.
    fn bytes(
        &mut self,
        (old_file, old): (&'a Utf8Path, &FileText),
        old_range: (usize, usize),
        (new_file, new): (&'a Utf8Path, &FileText),
        new_range: (usize, usize),
    ) -> bool {
        let len = old_range.1 - old_range.0;
        if len != new_range.1 - new_range.0 {
            return false;
        }
        if len == 0 {
            return true;
        }
        let (agreed, ended) = self
            .agreed
            .entry((old_file, old_range.0, new_file, new_range.0))
            .or_insert((0, false));
        if *agreed >= len {
            return true;
        }
        if *ended {
            return false;
        }
        let old_bytes = &old.text.as_bytes()[old_range.0..old_range.1];
        let new_bytes = &new.text.as_bytes()[new_range.0..new_range.1];
        let more = old_bytes[*agreed..]
            .iter()
            .zip(&new_bytes[*agreed..])
            .take_while(|(a, b)| a == b)
            .count();
        *agreed += more;
        *ended = *agreed < len;
        !*ended
    }
}

/// Each file whose raw bytes differ between the two sides, or that only one
/// side holds: the files [`Side`] reads. A file whose raw bytes are the
/// same holds every byte it held, so none of its nodes changed around it.
fn changed_files<'a>(
    previous: impl Iterator<Item = &'a Node>,
    nodes: &'a [Node],
) -> HashSet<&'a Utf8Path> {
    let mut hashes: HashMap<&'a Utf8Path, [Option<&'a HashHex>; 2]> = HashMap::new();
    let sides = previous
        .map(|node| (0, node))
        .chain(nodes.iter().map(|node| (1, node)));
    for (side, node) in sides {
        if let Some(at) = node.core.locator.as_ref() {
            hashes.entry(at.file_path.as_path()).or_default()[side]
                .get_or_insert(&at.file_raw_hash);
        }
    }
    hashes
        .into_iter()
        .filter(|(_, [old, new])| old != new)
        .map(|(file, _)| file)
        .collect()
}

/// Whether `core` is an item of its file: no run between items and no file
/// holder.
fn is_item(core: &NodeCore) -> bool {
    core.kind != INTERSTITIAL_KIND && core.kind != SOURCE_FILE_KIND
}

/// The run between two items that opens a container: its header, which
/// the container's own name stands for.
fn opens_container(side: &Side<'_>, core: &NodeCore) -> bool {
    let start = |core: &NodeCore| core.locator.as_ref().map(|at| at.start_byte);
    side.container
        .get(&core.id)
        .is_some_and(|holder| start(holder) == start(core))
}

/// Each identifier of `text` and where it starts: a maximal run of ASCII
/// letters, digits and `_` that does not start with a digit, two bytes or
/// longer. A non-ASCII byte parts two runs, so every cut falls on a
/// character boundary.
fn identifiers(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let bytes = text.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut at = 0;
    std::iter::from_fn(move || {
        loop {
            while at < bytes.len() && !word(bytes[at]) {
                at += 1;
            }
            if at == bytes.len() {
                return None;
            }
            let start = at;
            while at < bytes.len() && word(bytes[at]) {
                at += 1;
            }
            if at - start >= 2 && !bytes[start].is_ascii_digit() {
                return Some((start, &text[start..at]));
            }
        }
    })
}

/// The identifier a use of the item named `name` spells: the name itself,
/// or its last path segment (`Mutex` of `std::sync::Mutex`).
fn name_identifier(name: &str) -> Option<&str> {
    identifiers(name).last().map(|(_, word)| word)
}

/// Whether `line` is only a comment, by the markers most languages use. A
/// comment names nothing another item reads, so its words seed nothing.
fn is_comment(line: &str) -> bool {
    let line = line.trim_start();
    ["//", "/*", "*", "--", "<!--", "# "]
        .iter()
        .any(|marker| line.starts_with(marker))
        || line == "#"
}

/// Seeds, in each file whose raw bytes changed, every node that names what
/// changed there. A use in the same file often has no edge: a constant, a
/// static, a type, a field, a macro, an import or a module variable is read
/// with no call, and a call has no edge where no server placed it. So the
/// names of what changed are looked for in the rest of the file:
///
/// - the name (its last path segment) of each seeded item that holds its
///   own text, of each container whose head changed or that is new, and of
///   each such item the previous side held and the candidate does not;
/// - the name of each container that gained or lost an item (an enum's
///   variant), looked for in items and leading blocks only: another
///   container of that name holds what it held;
/// - each identifier on a line that changed in the runs between items
///   (imports, module variables, statements), comparing the old and the new
///   lines of the file's runs as two multisets, a comment line left out. A
///   container's header run is left out too: the container's name stands
///   for it.
///
/// A node holding one of those identifiers as a whole word in its own text
/// or its leading block is a seed; a container holding one in its head
/// ([`Side::head`]) is a seed with every node it holds, transitively. Each
/// node seeded so adds its own name in turn, as an edge would carry its
/// change to what reads it. The over-seeding accepted: a common name (`new`,
/// `id`) that changes seeds each node of its file that spells it, and a
/// name used before the first blank line of a one-line file seeds every item
/// after it there. Another file is never read: its uses reach it by edges.
///
/// Each changed file's text is cut into identifiers once, each identifier
/// is looked for once and each node is reached once by its leading block,
/// so the cost is linear in the bytes and nodes of the changed files.
fn seed_by_name<'a>(
    previous: &'a HashMap<NodeId, Node>,
    nodes: &'a [Node],
    index: &HashMap<&'a NodeId, usize>,
    files: &HashSet<&'a Utf8Path>,
    (before, after): (&'a Side<'a>, &'a Side<'a>),
    same: &mut SameBytes<'a>,
    stale: &mut [bool],
) {
    type InFile<'a> = (Vec<&'a Node>, Vec<usize>);
    let mut by_file: HashMap<&'a Utf8Path, InFile<'a>> = HashMap::new();
    let in_files = |node: &'a Node| {
        node.core
            .locator
            .as_ref()
            .map(|at| at.file_path.as_path())
            .filter(|file| files.contains(file))
    };
    for node in previous.values() {
        if let Some(file) = in_files(node) {
            by_file.entry(file).or_default().0.push(node);
        }
    }
    for (i, node) in nodes.iter().enumerate() {
        if let Some(file) = in_files(node) {
            by_file.entry(file).or_default().1.push(i);
        }
    }
    for (file, (old, new)) in by_file {
        // Where the pieces do not hold the text, the file's raw hash
        // seeded every node of it.
        let Some(text) = after.text(file).filter(|text| text.whole) else {
            continue;
        };
        // Each name to look for, and whether a container's head that spells
        // it makes the container a seed with all it holds.
        let mut names: Vec<(&'a str, bool)> = Vec::new();
        let container = |side: &Side<'_>, core: &NodeCore| side.members.contains_key(&core.id);
        let items_of = |side: &Side<'a>, id: &NodeId| -> BTreeSet<&'a NodeId> {
            side.members
                .get(id)
                .into_iter()
                .flatten()
                .filter(|member| is_item(member))
                .map(|member| &member.id)
                .collect()
        };
        for &i in &new {
            let core = &nodes[i].core;
            if !stale[i] || !is_item(core) {
                continue;
            }
            let full = core.content.is_some()
                || (container(after, core)
                    && previous
                        .get(&core.id)
                        .is_none_or(|prev| head_changed(before, &prev.core, after, core, same)));
            // A container that gained or lost an item (an enum's variant)
            // says something new to what spells its name, but not to every
            // other container of that name: what each holds is unchanged.
            let held = container(after, core)
                && previous.get(&core.id).is_some_and(|prev| {
                    items_of(before, &prev.core.id) != items_of(after, &core.id)
                });
            if full || held {
                names.extend(name_identifier(&core.name).map(|name| (name, full)));
            }
        }
        let mut lines: HashMap<&'a str, i64> = HashMap::new();
        for prev in &old {
            let core = &prev.core;
            let gone = !index.contains_key(&core.id);
            if gone && is_item(core) && (core.content.is_some() || container(before, core)) {
                names.extend(name_identifier(&core.name).map(|name| (name, true)));
            }
        }
        let runs = old
            .iter()
            .map(|prev| (&prev.core, before, -1))
            .chain(new.iter().map(|&i| (&nodes[i].core, after, 1)));
        for (core, side, count) in runs {
            if core.kind != INTERSTITIAL_KIND || opens_container(side, core) {
                continue;
            }
            for line in core.content.as_deref().unwrap_or_default().split('\n') {
                *lines.entry(line.trim_end()).or_default() += count;
            }
        }
        for (line, count) in lines {
            if count != 0 && !is_comment(line) {
                names.extend(identifiers(line).map(|(_, word)| (word, true)));
            }
        }
        if names.is_empty() {
            continue;
        }
        let mut seeds = ByName::of(text, nodes, &new, after, index, stale);
        seeds.todo = names;
        seeds.run();
    }
}

/// The search [`seed_by_name`] runs in one changed file.
struct ByName<'a, 's> {
    text: &'a FileText,
    nodes: &'a [Node],
    after: &'a Side<'a>,
    index: &'s HashMap<&'a NodeId, usize>,
    stale: &'s mut [bool],
    /// The identifiers still to look for, and those looked for, each with
    /// whether a container's head that spells it closes the container.
    todo: Vec<(&'a str, bool)>,
    seen: HashSet<(&'a str, bool)>,
    /// Where each identifier of the file's text starts.
    at: HashMap<&'a str, Vec<usize>>,
    /// The file's pieces (start, end, node), by start.
    pieces: Vec<(usize, usize, usize)>,
    /// The items a leading block belongs to (start, node), by start, and
    /// for each the next one not yet reached ([`Self::next`]).
    items: Vec<(usize, usize)>,
    next: Vec<usize>,
    /// The containers whose members are all seeds.
    closed: HashSet<usize>,
}

impl<'a, 's> ByName<'a, 's> {
    fn of(
        text: &'a FileText,
        nodes: &'a [Node],
        in_file: &[usize],
        after: &'a Side<'a>,
        index: &'s HashMap<&'a NodeId, usize>,
        stale: &'s mut [bool],
    ) -> Self {
        let mut at: HashMap<&'a str, Vec<usize>> = HashMap::new();
        for (start, word) in identifiers(&text.text) {
            at.entry(word).or_default().push(start);
        }
        let mut pieces = Vec::new();
        let mut items = Vec::new();
        for &i in in_file {
            let core = &nodes[i].core;
            let Some((start, end)) = core.locator.as_ref().and_then(|l| {
                Some((
                    usize::try_from(l.start_byte).ok()?,
                    usize::try_from(l.end_byte).ok()?,
                ))
            }) else {
                continue;
            };
            let holds_text = core
                .content
                .as_deref()
                .is_some_and(|content| start < end && content.len() == end - start);
            if holds_text {
                pieces.push((start, end, i));
            }
            if is_item(core) && (holds_text || after.members.contains_key(&core.id)) {
                items.push((start, i));
            }
        }
        pieces.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
        items.sort_unstable();
        let next = (0..=items.len()).collect();
        Self {
            text,
            nodes,
            after,
            index,
            stale,
            todo: Vec::new(),
            seen: HashSet::new(),
            at,
            pieces,
            items,
            next,
            closed: HashSet::new(),
        }
    }

    fn run(&mut self) {
        while let Some((word, full)) = self.todo.pop() {
            if self.seen.contains(&(word, true)) || !self.seen.insert((word, full)) {
                continue;
            }
            self.look(word, full);
        }
    }

    /// Seeds each node that holds `word` where it is spelt; when `full`, a
    /// container whose head spells it is a seed with all it holds.
    fn look(&mut self, word: &'a str, full: bool) {
        let (nodes, after) = (self.nodes, self.after);
        for h in self.at.get(word).cloned().unwrap_or_default() {
            let end = h + word.len();
            // The pieces holding it, and the containers whose head does.
            let last = self.pieces.partition_point(|piece| piece.0 <= h);
            let first_start = last.checked_sub(1).map(|k| self.pieces[k].0);
            let mut k = last;
            while k > 0 && Some(self.pieces[k - 1].0) == first_start {
                k -= 1;
                let (_, stop, i) = self.pieces[k];
                if end > stop {
                    continue;
                }
                let core = &nodes[i].core;
                if is_item(core) {
                    self.seed(i);
                }
                let holders = if full {
                    after.holders(&core.id)
                } else {
                    Vec::new()
                };
                for holder in holders {
                    if let Some((_, _, (from, to))) = after.head(holder)
                        && from <= h
                        && end <= to
                        && let Some(&c) = self.index.get(&holder.id)
                    {
                        self.close(c);
                    }
                }
            }
            // The items whose leading block holds it: those that start after
            // it and before the next blank line.
            let blank = self.text.blank_ends.partition_point(|&e| e <= h);
            let until = self
                .text
                .blank_ends
                .get(blank)
                .copied()
                .unwrap_or(usize::MAX);
            let mut j = self.next_from(self.items.partition_point(|item| item.0 < end));
            while j < self.items.len() && self.items[j].0 < until {
                self.next[j] = j + 1;
                let i = self.items[j].1;
                if full && after.members.contains_key(&nodes[i].core.id) {
                    self.close(i);
                } else {
                    self.seed(i);
                }
                j = self.next_from(j + 1);
            }
        }
    }

    /// The first item from `j` on that no leading block has reached yet.
    fn next_from(&mut self, mut j: usize) -> usize {
        let mut root = j;
        while self.next[root] != root {
            root = self.next[root];
        }
        while j != root {
            let up = self.next[j];
            self.next[j] = root;
            j = up;
        }
        root
    }

    /// Seeds node `i`; an item that holds its own text or a container adds
    /// its name to look for.
    fn seed(&mut self, i: usize) {
        if self.stale[i] {
            return;
        }
        self.stale[i] = true;
        let core = &self.nodes[i].core;
        if is_item(core) && (core.content.is_some() || self.after.members.contains_key(&core.id)) {
            self.todo
                .extend(name_identifier(&core.name).map(|name| (name, true)));
        }
    }

    /// Seeds container `c` and every node it holds, transitively.
    fn close(&mut self, c: usize) {
        let (nodes, after) = (self.nodes, self.after);
        let mut open = vec![c];
        while let Some(c) = open.pop() {
            if !self.closed.insert(c) {
                continue;
            }
            self.todo
                .extend(name_identifier(&nodes[c].core.name).map(|name| (name, true)));
            self.seed(c);
            for member in after.members.get(&nodes[c].core.id).into_iter().flatten() {
                if let Some(&m) = self.index.get(&member.id) {
                    if after.members.contains_key(&member.id) {
                        open.push(m);
                    } else {
                        self.seed(m);
                    }
                }
            }
        }
    }
}

/// Every candidate node that owes a new generation: new, changed, depending on
/// other nodes than before, or depending — transitively — on one that is.
#[must_use]
pub fn restated(
    previous: &HashMap<NodeId, Node>,
    previous_edges: &[Edge],
    nodes: &[Node],
    edges: &[Edge],
) -> HashSet<NodeId> {
    let index: HashMap<&NodeId, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (&n.core.id, i))
        .collect();

    // The base graph as read at the base, whatever closed after it: a retry of
    // an applied candidate reads the same rows its first attempt did.
    let before = dependencies(previous_edges.iter());
    let after = dependencies(edges.iter());

    let files = changed_files(previous.values(), nodes);
    let side_before = Side::of(previous.values(), previous_edges, &files);
    let side_after = Side::of(nodes.iter(), edges, &files);
    let mut same = SameBytes::default();
    let mut stale: Vec<bool> = Vec::with_capacity(nodes.len());
    for n in nodes {
        stale.push(match previous.get(&n.core.id) {
            None => true,
            Some(prev) => {
                own_bytes_changed(&prev.core, &side_before, &n.core, &side_after, &mut same)
                    || before.get(&n.core.id) != after.get(&n.core.id)
            }
        });
    }
    seed_by_name(
        previous,
        nodes,
        &index,
        &files,
        (&side_before, &side_after),
        &mut same,
        &mut stale,
    );

    // dependants[i] = the candidate nodes whose summary accumulates node i.
    let mut dependants: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    for edge in edges.iter().filter(|edge| accumulates(edge)) {
        if let (Some(&from), Some(&to)) = (index.get(&edge.from), index.get(&edge.to)) {
            dependants[to].push(from);
        }
    }

    // A cycle (mutual recursion, an SCC of calls) settles because a node is
    // pushed only on the transition to stale.
    let mut frontier: Vec<usize> = stale
        .iter()
        .enumerate()
        .filter_map(|(i, &s)| s.then_some(i))
        .collect();
    while let Some(i) = frontier.pop() {
        for &dependant in &dependants[i] {
            if !stale[dependant] {
                stale[dependant] = true;
                frontier.push(dependant);
            }
        }
    }
    nodes
        .iter()
        .zip(stale)
        .filter(|(_, stale)| *stale)
        .map(|(node, _)| node.core.id.clone())
        .collect()
}

/// Copies each previous summary onto its candidate node, except onto the
/// `restated` ones.
pub(crate) fn carry(
    previous: &HashMap<NodeId, Node>,
    nodes: &mut [Node],
    restated: &HashSet<NodeId>,
) -> CarryOverReport {
    let mut report = CarryOverReport::default();
    for node in nodes.iter_mut() {
        let Some(enrichment) = previous
            .get(&node.core.id)
            .and_then(|prev| prev.enrichment.as_ref())
        else {
            continue;
        };
        if restated.contains(&node.core.id) {
            report.summaries_invalidated += 1;
        } else {
            node.enrichment = Some(enrichment.clone());
            report.summaries_carried += 1;
        }
    }
    report
}

/// One carried summary that owes a vector on its node's new generation.
///
/// The old vector closed with the old generation, and a summary is always
/// embedded, so a carried text without one is unfindable by
/// what it means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarriedSummary {
    node_id: NodeId,
    snapshot_start: Snapshot,
    content_fingerprint: HashHex,
    summary: String,
}

impl CarriedSummary {
    /// The text to embed, byte-identical to what enrichment embedded.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.summary
    }
}

/// Every candidate node holding an accepted, non-empty summary — after
/// [`carry_summaries`], exactly the carried ones, since ingest builds nodes
/// bare. Mirrors the storage gate so no write it refuses is ever planned.
#[must_use]
pub fn carried_summaries(nodes: &[Node]) -> Vec<CarriedSummary> {
    nodes
        .iter()
        .filter_map(|node| {
            let enrichment = node.enrichment.as_ref()?;
            (enrichment.status == EnrichmentStatus::Enriched && !enrichment.summary.is_empty())
                .then(|| CarriedSummary {
                    node_id: node.core.id.clone(),
                    snapshot_start: node.version.snapshot_start,
                    content_fingerprint: node.core.content_fingerprint(),
                    summary: enrichment.summary.clone(),
                })
        })
        .collect()
}

/// The event names the DECLARED policy, so a reader sees what the user chose;
/// the outcome is the refusal, because no content policy applies to a summary.
fn over_cap_event(
    node_id: &NodeId,
    tokens: Option<usize>,
    cap: usize,
    fallback: ContentFallback,
    model: &str,
    run_id: &str,
) -> FallbackEvent {
    FallbackEvent {
        node: node_id.to_string(),
        field: FallbackField::Summary,
        model: model.to_owned(),
        tokens: tokens.map(|count| u64::try_from(count).expect("usize fits u64")),
        cap,
        policy: fallback.policy_token().to_owned(),
        outcome: FallbackAction::Reject,
        run_id: run_id.to_owned(),
    }
}

/// Over-cap carried summaries found by the local counter before any provider
/// call, so a refusal spends no tokens on the content batch it would discard.
///
/// # Errors
/// [`EmbeddingLowerError::CarriedSummaryOverCap`], one event per offender.
pub fn refuse_carried_over_cap_preflight(
    runtime: &ContentEmbeddingRuntime,
    carried: &[CarriedSummary],
    run_id: &str,
) -> Result<(), EmbeddingLowerError> {
    let cap = runtime.guard().effective_cap();
    let events: Vec<FallbackEvent> = carried
        .iter()
        .filter_map(|target| {
            let tokens = runtime.token_counter().count(target.text());
            (tokens > cap).then(|| {
                over_cap_event(
                    &target.node_id,
                    Some(tokens),
                    cap,
                    runtime.fallback(),
                    runtime.model(),
                    run_id,
                )
            })
        })
        .collect();
    if events.is_empty() {
        Ok(())
    } else {
        Err(EmbeddingLowerError::CarriedSummaryOverCap { events })
    }
}

/// Lowers provider outcomes for [`carried_summaries`] into summary-facet
/// writes, all or nothing.
///
/// # Errors
/// A count or width mismatch, and any over-cap summary: a summary that fitted
/// when accepted but no longer fits the declared model is a capacity failure
/// to surface, never a vector to drop.
pub fn lower_carried_summaries(
    targets: Vec<CarriedSummary>,
    outcomes: Vec<EmbedOutcome>,
    dimension: NonZeroU32,
    fallback: ContentFallback,
    model: &str,
    run_id: &str,
) -> Result<Vec<EmbeddingWrite>, EmbeddingLowerError> {
    if outcomes.len() != targets.len() {
        return Err(EmbeddingLowerError::OutcomeCountMismatch {
            expected: targets.len(),
            actual: outcomes.len(),
        });
    }
    let width = usize::try_from(dimension.get()).expect("configured u32 dimension fits usize");
    let mut writes = Vec::with_capacity(targets.len());
    let mut events = Vec::new();
    for (target, outcome) in targets.into_iter().zip(outcomes) {
        match outcome {
            EmbedOutcome::Embedded(vector) if vector.len() != width => {
                return Err(EmbeddingLowerError::VectorDimensionMismatch {
                    node_id: target.node_id,
                    expected: dimension,
                    actual: vector.len(),
                });
            }
            EmbedOutcome::Embedded(vector) => writes.push(EmbeddingWrite {
                node_id: target.node_id,
                facet: EmbeddingFacet::Summary,
                expected_snapshot_start: target.snapshot_start,
                expected_content_fingerprint: target.content_fingerprint,
                outcome: EmbeddingOutcome::Embedded(vector),
            }),
            EmbedOutcome::TooLong { tokens, cap } => events.push(over_cap_event(
                &target.node_id,
                tokens,
                cap,
                fallback,
                model,
                run_id,
            )),
        }
    }
    if !events.is_empty() {
        return Err(EmbeddingLowerError::CarriedSummaryOverCap { events });
    }
    Ok(writes)
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ConfidenceTier, ContainsSpan, Enrichment, ExternalCall, Locator, NodeCore,
        NodeIdBuilder, Scope, SnapshotWindow,
    };

    use super::*;

    const PIN: i64 = 1;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("carryover/fixture", "main").expect("artifact ref")
    }

    fn window() -> SnapshotWindow {
        SnapshotWindow::open(Snapshot::committed(PIN).expect("committed pin"))
    }

    fn id(path: &str) -> NodeId {
        NodeIdBuilder::new(&artifact()).segment(path).build()
    }

    fn node(path: &str, content: &str) -> Node {
        Node {
            core: NodeCore {
                id: id(path),
                scope: Scope::Artifact(artifact()),
                kind: "code.Function".into(),
                name: path.into(),
                locator: None,
                content: Some(content.to_owned()),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: window(),
            enrichment: None,
        }
    }

    fn summarized(path: &str, content: &str) -> Node {
        let mut n = node(path, content);
        n.enrichment = Some(Enrichment {
            algo_provenance: "test".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 0,
            status: EnrichmentStatus::Enriched,
            summary: format!("summary of {path}"),
        });
        n
    }

    fn edge(from: &str, to: &str, family: EdgeFamily, verb: Option<&str>) -> Edge {
        Edge {
            from: id(from),
            to: id(to),
            edge_family: family,
            relation_kind: verb.map(Into::into),
            scope: Scope::Artifact(artifact()),
            algo_provenance: "structural-ingest@v1".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: window(),
            span: None,
        }
    }

    fn previous_of(nodes: Vec<Node>) -> HashMap<NodeId, Node> {
        nodes.into_iter().map(|n| (n.core.id.clone(), n)).collect()
    }

    fn summary_of(nodes: &[Node], path: &str) -> Option<String> {
        nodes
            .iter()
            .find(|n| n.core.id == id(path))
            .expect("node in candidate")
            .enrichment
            .as_ref()
            .map(|e| e.summary.clone())
    }

    /// `caller` calls `callee`; `unrelated` calls nothing. Only `callee`'s
    /// bytes change.
    fn world() -> (HashMap<NodeId, Node>, Vec<Node>, Vec<Edge>) {
        let previous = previous_of(vec![
            summarized("artifact", ""),
            summarized("callee", "old"),
            summarized("caller", "caller body"),
            summarized("unrelated", "unrelated body"),
        ]);
        let candidate = vec![
            node("artifact", ""),
            node("callee", "new"),
            node("caller", "caller body"),
            node("unrelated", "unrelated body"),
        ];
        let edges = vec![
            edge("artifact", "callee", EdgeFamily::Contains, None),
            edge("artifact", "caller", EdgeFamily::Contains, None),
            edge("artifact", "unrelated", EdgeFamily::Contains, None),
            edge("caller", "callee", EdgeFamily::DependsOn, Some("calls")),
        ];
        (previous, candidate, edges)
    }

    #[test]
    fn a_node_whose_own_bytes_changed_loses_its_summary() {
        let (previous, mut candidate, edges) = world();
        carry_summaries(&previous, &edges, &mut candidate, &edges);
        assert_eq!(summary_of(&candidate, "callee"), None);
    }

    #[test]
    fn a_node_whose_dependency_changed_loses_its_summary() {
        let (previous, mut candidate, edges) = world();
        carry_summaries(&previous, &edges, &mut candidate, &edges);
        assert_eq!(
            summary_of(&candidate, "caller"),
            None,
            "`caller` calls the changed `callee`, so its summary no longer holds"
        );
    }

    #[test]
    fn staleness_reaches_the_artifact_through_containment() {
        let (previous, mut candidate, edges) = world();
        carry_summaries(&previous, &edges, &mut candidate, &edges);
        assert_eq!(summary_of(&candidate, "artifact"), None);
    }

    #[test]
    fn an_unrelated_node_keeps_its_summary() {
        let (previous, mut candidate, edges) = world();
        let report = carry_summaries(&previous, &edges, &mut candidate, &edges);
        assert_eq!(
            summary_of(&candidate, "unrelated"),
            Some("summary of unrelated".to_owned())
        );
        assert_eq!(
            report,
            CarryOverReport {
                summaries_carried: 1,
                summaries_invalidated: 3,
            }
        );
    }

    /// `cites` shares the family but carries no ordering, so a change on the
    /// cited node must not invalidate the citer.
    #[test]
    fn a_non_ordering_verb_does_not_propagate_staleness() {
        let previous = previous_of(vec![
            summarized("cited", "old"),
            summarized("citer", "citer body"),
        ]);
        let mut candidate = vec![node("cited", "new"), node("citer", "citer body")];
        let edges = vec![edge("citer", "cited", EdgeFamily::DependsOn, Some("cites"))];
        carry_summaries(&previous, &edges, &mut candidate, &edges);
        assert_eq!(
            summary_of(&candidate, "citer"),
            Some("summary of citer".to_owned())
        );
    }

    /// A changed trait re-summarises its implementor, and a changed exposed
    /// name the barrel re-exporting it, though neither dependant's bytes moved.
    #[test]
    fn a_changed_trait_or_re_exported_name_re_summarises_its_dependant() {
        for verb in ["implements", "re-exports"] {
            let previous = previous_of(vec![
                summarized("used", "old"),
                summarized("user", "user body"),
            ]);
            let mut candidate = vec![node("used", "new"), node("user", "user body")];
            let edges = vec![edge("user", "used", EdgeFamily::DependsOn, Some(verb))];
            carry_summaries(&previous, &edges, &mut candidate, &edges);
            assert_eq!(summary_of(&candidate, "user"), None, "{verb}");
        }
    }

    /// A node whose bytes did not move but whose dependencies did — a call the
    /// server no longer reports — owes a new summary, and so does everything
    /// above it; a node beside it does not.
    #[test]
    fn a_node_whose_dependencies_changed_loses_its_summary() {
        let (previous, mut candidate, edges) = world();
        let mut candidate_edges = edges.clone();
        candidate_edges.retain(|e| e.relation_kind.as_deref() != Some("calls"));
        let mut previous = previous;
        // The callee's bytes as the candidate holds them: only the call moved.
        previous.insert(id("callee"), summarized("callee", "new"));
        let report = carry_summaries(&previous, &edges, &mut candidate, &candidate_edges);
        assert_eq!(summary_of(&candidate, "caller"), None, "its call is gone");
        assert_eq!(summary_of(&candidate, "artifact"), None, "above it");
        assert_eq!(
            summary_of(&candidate, "callee"),
            Some("summary of callee".to_owned()),
            "nothing it depends on changed"
        );
        assert_eq!(report.summaries_invalidated, 2, "{report:?}");
    }

    /// `node` placed at `start` in `file.rs`, whose whole bytes hash to
    /// `file_hash`, its own span hashing to `region`.
    fn located(path: &str, content: &str, start: u64, file_hash: &str, region: &str) -> Node {
        let mut n = summarized(path, content);
        n.core.locator = Some(Locator {
            file_path: "file.rs".into(),
            start_byte: start,
            end_byte: start + content.len() as u64,
            start_line: u32::try_from(start).expect("small") + 1,
            start_col: 0,
            end_line: u32::try_from(start).expect("small") + 2,
            end_col: 0,
            region_hash: HashHex::parse(region).expect("hex"),
            file_raw_hash: HashHex::parse(file_hash).expect("hex"),
            file_norm_hash: HashHex::parse(file_hash).expect("hex"),
        });
        n
    }

    /// A comment above `callee`, a blank line between, moves it and changes
    /// its file's hashes, not one byte of its own: neither it nor `caller`
    /// owes a new summary. A change of its own bytes does, and reaches
    /// `caller`.
    #[test]
    fn a_node_is_stale_by_its_own_bytes_not_by_its_place_or_its_files() {
        let edges = vec![edge(
            "caller",
            "callee",
            EdgeFamily::DependsOn,
            Some("calls"),
        )];
        for (case, above, body, stale) in [
            ("moved", "// a note\n\n", "body", false),
            ("edited", "", "bodY", true),
        ] {
            let mut prior = laid_out(&[(Some("callee"), "body"), (None, "\n")]);
            for n in &mut prior {
                n.enrichment = summarized("callee", "body").enrichment;
            }
            prior.push(summarized("caller", "caller body"));
            let previous = previous_of(prior);
            let mut candidate = laid_out(&[(None, above), (Some("callee"), body), (None, "\n")]);
            candidate.push(node("caller", "caller body"));
            for n in &mut candidate {
                n.enrichment = None;
            }
            carry_summaries(&previous, &edges, &mut candidate, &edges);
            for path in ["callee", "caller"] {
                assert_eq!(
                    summary_of(&candidate, path).is_none(),
                    stale,
                    "{case}: {path}"
                );
            }
        }
    }

    /// The nodes of `file.rs` laid out end to end from `pieces`: a named
    /// piece is a declaration, an unnamed one the interstitial run between
    /// declarations, as the parser tiles a file. Every declaration's own span
    /// hashes alike, so only the runs differ between two layouts; the file's
    /// raw hash is a hash of the whole text, as the parser's is.
    fn laid_out(pieces: &[(Option<&str>, &str)]) -> Vec<Node> {
        let file_hash = text_hash(pieces.iter().map(|(_, text)| *text));
        let mut at = 0;
        let mut out = Vec::new();
        for (ordinal, (name, text)) in pieces.iter().enumerate() {
            if text.is_empty() {
                continue;
            }
            let mut n = match name {
                Some(name) => node(name, text),
                None => {
                    let mut gap = node(&format!("interstitial {ordinal}"), text);
                    gap.core.kind = crate::builder::code::INTERSTITIAL_KIND.into();
                    gap
                }
            };
            n.core.locator = located("", text, at, &file_hash, "aaaaaaaaaaaaaaaa")
                .core
                .locator;
            at += text.len() as u64;
            out.push(n);
        }
        out
    }

    /// A 16-hex hash of the text `parts` make end to end (FNV-1a): two
    /// layouts of one text share it, two texts almost never do.
    fn text_hash<'t>(parts: impl Iterator<Item = &'t str>) -> String {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in parts.flat_map(str::bytes) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
        format!("{hash:016x}")
    }

    /// `file.rs` laid out around `shape` and `other`: the run `above_shape`,
    /// `shape`, the run `above_other`, `other`. Text between two `|` in a
    /// run is a declaration of its own, as the parser reads an attribute or a
    /// decorator; the rest are interstitial runs. `square` and `user` sit in
    /// other files.
    fn around_shape_and_other(above_shape: &str, above_other: &str) -> Vec<Node> {
        let mut pieces: Vec<(Option<String>, &str)> = Vec::new();
        for (run, item, text) in [
            (above_shape, "shape", "pub trait Shape {}"),
            (above_other, "other", "pub fn other() {}"),
        ] {
            for (i, piece) in run.split('|').enumerate() {
                let name = (i % 2 == 1).then(|| format!("attribute {}", pieces.len()));
                pieces.push((name, piece));
            }
            pieces.push((Some(item.to_owned()), text));
        }
        pieces.push((None, "\n"));
        let pieces: Vec<(Option<&str>, &str)> = pieces
            .iter()
            .map(|(name, text)| (name.as_deref(), *text))
            .collect();
        let mut nodes = laid_out(&pieces);
        nodes.push(node("square", "impl Shape for Square {}"));
        nodes.push(node("user", "fn user() { other() }"));
        nodes
    }

    /// The developer's ruling: the comment block directly above an item, and
    /// its attributes, are part of it, though its span starts below them. The
    /// block is all text directly above the item back to the nearest blank
    /// line, in any syntax. `square` implements `shape` and `user` calls
    /// `other`. Each row edits the runs above them and names which of the
    /// four owe a new summary.
    #[test]
    fn the_text_directly_above_an_item_back_to_a_blank_line_is_part_of_it() {
        let edges = vec![
            edge("square", "shape", EdgeFamily::DependsOn, Some("implements")),
            edge("user", "other", EdgeFamily::DependsOn, Some("calls")),
        ];
        let header = "//! The file.\n\n";
        let doc_added = format!("{header}/// Anything with an area.\n");
        let shape: &[&str] = &["shape", "square"];
        let other: &[&str] = &["other", "user"];
        let none: &[&str] = &[];
        let rows: Vec<(&str, [&str; 4], &[&str])> = vec![
            (
                "a /// doc added above a trait",
                [header, &doc_added, "\n\n", "\n\n"],
                shape,
            ),
            (
                "a JSDoc added above a function",
                [
                    "import { x } from \"y\";\n\n",
                    "import { x } from \"y\";\n\n/**\n * Anything with an area.\n */\n",
                    "\n\n",
                    "\n\n",
                ],
                shape,
            ),
            (
                "a // line added directly above",
                ["", "// What it does.\n", "\n\n", "\n\n"],
                shape,
            ),
            (
                "a /// doc edited",
                ["/// Old words.\n", "/// New words.\n", "\n\n", "\n\n"],
                shape,
            ),
            (
                "an attribute added above",
                ["/// Doc.\n", "/// Doc.\n|#[inline]|\n", "\n\n", "\n\n"],
                shape,
            ),
            (
                "a doc edited above an attribute",
                [
                    "/// Old\n|#[must_use]|\n",
                    "/// New\n|#[must_use]|\n",
                    "\n\n",
                    "\n\n",
                ],
                shape,
            ),
            (
                "an attribute edited",
                [
                    "|#[derive(Debug)]|\n",
                    "|#[derive(Debug, Clone)]|\n",
                    "\n\n",
                    "\n\n",
                ],
                shape,
            ),
            (
                "a multi-line attribute edited",
                [
                    "|#[serde(\n    rename = \"a\",\n)]|\n",
                    "|#[serde(\n    rename = \"b\",\n)]|\n",
                    "\n\n",
                    "\n\n",
                ],
                shape,
            ),
            (
                "a multi-line decorator edited",
                [
                    "|@app.route(\n    \"/old\",\n)|\n",
                    "|@app.route(\n    \"/new\",\n)|\n",
                    "\n\n",
                    "\n\n",
                ],
                shape,
            ),
            (
                "a SQL comment edited",
                ["-- Old note.\n", "-- New note.\n", "\n\n", "\n\n"],
                shape,
            ),
            (
                "an HTML comment edited",
                [
                    "<!-- Old note. -->\n",
                    "<!-- New note. -->\n",
                    "\n\n",
                    "\n\n",
                ],
                shape,
            ),
            (
                "a block comment edited",
                [
                    "/* Old\n * note. */\n",
                    "/* New\n * note. */\n",
                    "\n\n",
                    "\n\n",
                ],
                shape,
            ),
            (
                "a CRLF doc edited",
                ["/// Old.\r\n", "/// New.\r\n", "\r\n\r\n", "\r\n\r\n"],
                shape,
            ),
            (
                "an attribute of the other item edited",
                ["", "", "\n\n|#[inline]|\n", "\n\n|#[cold]|\n"],
                other,
            ),
            (
                "a comment added above another item",
                [header, header, "\n\n", "\n\n// About other.\n"],
                other,
            ),
            // Over-seeding the ruling accepts: no blank line parts the file's
            // own header, or a line of code, from the item below it.
            (
                "the file's own inner doc added directly above the first item",
                ["", "//! The file.\n", "\n\n", "\n\n"],
                shape,
            ),
            (
                "a comment added at the end of the line of code directly above",
                ["use a::b;\n", "use a::b; // why\n", "\n\n", "\n\n"],
                shape,
            ),
            (
                "a comment added two lines above, a blank line between",
                ["", "// A note.\n\n", "\n\n", "\n\n// A note.\n\n"],
                none,
            ),
            (
                "a comment a blank line above edited",
                ["// Old note.\n\n", "// New note.\n\n", "\n\n", "\n\n"],
                none,
            ),
            (
                "a comment a line of spaces above edited",
                ["// Old note.\n   \n", "// New note.\n   \n", "\n\n", "\n\n"],
                none,
            ),
            (
                "a CRLF comment a blank line above edited",
                ["// Old.\r\n\r\n", "// New.\r\n\r\n", "\r\n\r\n", "\r\n\r\n"],
                none,
            ),
            (
                "a comment above another item, a blank line below it, edited",
                ["", "", "\n\n// Old.\n\n", "\n\n// New.\n\n"],
                none,
            ),
            (
                "a licence block added at the top, a blank line below it",
                ["", "// Licence: MIT.\n\n", "\n\n", "\n\n"],
                none,
            ),
            (
                "the item moved down by a blank line",
                ["/// Doc.\n", "\n/// Doc.\n", "\n\n", "\n\n\n"],
                none,
            ),
        ];
        let mut wrong = Vec::new();
        for (case, [shape_before, shape_after, other_before, other_after], owed) in rows {
            let previous = previous_of(around_shape_and_other(shape_before, other_before));
            let candidate = around_shape_and_other(shape_after, other_after);
            let stale = restated(&previous, &edges, &candidate, &edges);
            let owe: BTreeSet<&str> = ["shape", "square", "other", "user"]
                .into_iter()
                .filter(|name| stale.contains(&id(name)))
                .collect();
            let want: BTreeSet<&str> = owed.iter().copied().collect();
            if owe != want {
                wrong.push(format!("{case}: owes {owe:?}, expected {want:?}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A node whose calls out of the graph changed says something new though
    /// no byte of it moved: `use serde_json::to_string` became `use
    /// toml::to_string` above an unchanged `save`. Its caller owes a new
    /// summary with it.
    #[test]
    fn a_node_whose_external_calls_changed_owes_a_new_summary() {
        let call = |path: &str| ExternalCall {
            name: "to_string".into(),
            detail: String::new(),
            path: path.into(),
            line: 0,
            character: 7,
        };
        let body = "fn save() -> String { to_string() }";
        let mut before = summarized("save", body);
        before.core.external_calls = vec![call("serde_json/src/ser.rs")];
        let previous = previous_of(vec![before, summarized("caller", "fn caller() { save() }")]);
        let edges = vec![edge("caller", "save", EdgeFamily::DependsOn, Some("calls"))];
        for (case, path, owed) in [
            ("its callee moved to another crate", "toml/src/ser.rs", true),
            ("its callee stayed", "serde_json/src/ser.rs", false),
        ] {
            let mut save = node("save", body);
            save.core.external_calls = vec![call(path)];
            let candidate = vec![save, node("caller", "fn caller() { save() }")];
            let stale = restated(&previous, &edges, &candidate, &edges);
            assert_eq!(stale.contains(&id("save")), owed, "{case}: save");
            assert_eq!(stale.contains(&id("caller")), owed, "{case}: caller");
        }
    }

    /// `file.rs` holding one container whose header is `header`: in it `a`,
    /// then, a blank line between, `b`, each a piece the container's spanned
    /// `contains` edges reach. `user` calls `b` from another file.
    fn in_container(header: &str) -> (Vec<Node>, Vec<Edge>) {
        let runs = [
            (None, format!("{header}\n    ")),
            (Some("a"), "fn a() {}".to_owned()),
            (None, "\n\n    ".to_owned()),
            (Some("b"), "fn b() {}".to_owned()),
            (None, "\n}\n".to_owned()),
        ];
        let pieces: Vec<(Option<&str>, &str)> = runs
            .iter()
            .map(|(name, text)| (*name, text.as_str()))
            .collect();
        let mut nodes = laid_out(&pieces);
        let mut edges: Vec<Edge> = nodes
            .iter()
            .enumerate()
            .map(|(ordinal, piece)| {
                let at = piece.core.locator.as_ref().expect("a piece is located");
                spanned("container", &piece.core.id, at, ordinal)
            })
            .collect();
        edges.push(edge("user", "b", EdgeFamily::DependsOn, Some("calls")));
        let end = runs.iter().map(|(_, text)| text.len() as u64).sum();
        let mut container = node("container", "");
        container.core.content = None;
        let mut at = nodes[0].core.locator.clone().expect("located");
        at.end_byte = end;
        container.core.locator = Some(at);
        nodes.push(container);
        nodes.push(node("user", "fn user() { b() }"));
        (nodes, edges)
    }

    /// A spanned `contains` edge from `from` to the piece `to` at `at`.
    fn spanned(from: &str, to: &NodeId, at: &Locator, ordinal: usize) -> Edge {
        let mut contains = edge(from, from, EdgeFamily::Contains, None);
        contains.to = to.clone();
        contains.span = Some(ContainsSpan {
            ordinal: u32::try_from(ordinal).expect("a small fixture"),
            start: at.start_byte,
            end: at.end_byte,
        });
        contains
    }

    /// What a method says depends on the header of the impl, class or trait
    /// that holds it: each item in a container whose header changed owes a
    /// new summary, and so does each node that depends on one.
    #[test]
    fn a_changed_container_header_restates_each_item_in_it() {
        let rows = [
            (
                "a bound changed",
                "impl<T: Clone> Foo<T> {",
                "impl<T: Copy> Foo<T> {",
                true,
            ),
            ("made unsafe", "impl Foo {", "unsafe impl Foo {", true),
            (
                "a class's base changed",
                "class A extends B {",
                "class A extends C {",
                true,
            ),
            ("unchanged", "impl Foo {", "impl Foo {", false),
        ];
        let mut wrong = Vec::new();
        for (case, before, after, owed) in rows {
            let (prior, prior_edges) = in_container(before);
            let (candidate, edges) = in_container(after);
            let stale = restated(&previous_of(prior), &prior_edges, &candidate, &edges);
            for name in ["a", "b", "user"] {
                if stale.contains(&id(name)) != owed {
                    wrong.push(format!("{case}: {name} owes {}", !owed));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// `nodes` with their file's raw hash set to `file_hash`.
    fn in_file_hashed(mut nodes: Vec<Node>, file_hash: &str) -> Vec<Node> {
        for n in &mut nodes {
            if let Some(at) = n.core.locator.as_mut() {
                at.file_raw_hash = HashHex::parse(file_hash).expect("hex");
            }
        }
        nodes
    }

    /// A located node with no content of its own (a markdown section, a
    /// marker, a piece of a file that is not UTF-8) is compared by the raw
    /// bytes of its range, which its region hash reads past: a hard break's
    /// two trailing spaces, a CR. Where its file's pieces hold no text, its
    /// whole file's raw hash decides.
    #[test]
    fn a_node_without_content_is_stale_by_its_raw_bytes() {
        const OLD_FILE: &str = "1111111111111111";
        const NEW_FILE: &str = "2222222222222222";
        let bare = |name: &str, text: &str, start: u64, file_hash: &str| {
            let mut n = located(name, text, start, file_hash, "aaaaaaaaaaaaaaaa");
            n.core.content = None;
            n
        };
        // No piece holds the file's text: a markdown file, a file that is not
        // UTF-8.
        for (case, after, owed) in [
            ("its file changed", NEW_FILE, true),
            ("unchanged", OLD_FILE, false),
        ] {
            let previous = previous_of(vec![
                bare("section", "## Title\nText.\n", 0, OLD_FILE),
                bare("next", "## Next\n", 15, OLD_FILE),
            ]);
            let candidate = vec![
                bare("section", "## Title  \nText.\n", 0, after),
                bare("next", "## Next\n", 17, after),
            ];
            let stale = restated(&previous, &[], &candidate, &[]);
            for name in ["section", "next"] {
                assert_eq!(stale.contains(&id(name)), owed, "{case}: {name}");
            }
        }
        // The pieces hold the text: two markers, one over bytes that changed
        // only by trailing spaces, one over bytes that did not.
        let file = |gap: &str, file_hash: &str| {
            let mut nodes = laid_out(&[
                (Some("f"), "fn f() {}"),
                (None, gap),
                (Some("g"), "fn g() {}"),
                (None, "\n"),
            ]);
            nodes.push(bare("trailing", gap, 9, file_hash));
            nodes.push(bare("steady", "fn f() {}", 0, file_hash));
            in_file_hashed(nodes, file_hash)
        };
        let previous = previous_of(file("\n// x\n\n", OLD_FILE));
        let candidate = file("\n// x  \n\n", NEW_FILE);
        let stale = restated(&previous, &[], &candidate, &[]);
        assert!(stale.contains(&id("trailing")), "its own bytes changed");
        assert!(!stale.contains(&id("steady")), "no byte of it changed");
    }

    /// `src` parsed as `name` by the shipped parser and laid out as the code
    /// builder lays it out: the file holder, each block (one holding others
    /// keeps no content), each run between blocks, and a spanned `contains`
    /// edge to each piece.
    fn parsed(name: &str, src: &str) -> (Vec<Node>, Vec<Edge>, crate::parser::ParsedFile) {
        let parsed = crate::parser::FileParser::new()
            .parse_bytes(Utf8Path::new(name), src.as_bytes())
            .expect("parse");
        let positions = crate::builder::ids::nest(&parsed.blocks);
        let mut paths: Vec<String> = Vec::with_capacity(parsed.blocks.len());
        for (block, pos) in parsed.blocks.iter().zip(&positions) {
            let above = pos
                .parent
                .map_or_else(|| name.to_owned(), |p| paths[p].clone());
            paths.push(format!(
                "{above}/{}:{}:{}",
                block.kind, block.name, pos.kind_ordinal
            ));
        }
        let holder = |parent: Option<usize>| parent.map_or(name, |p| paths[p].as_str());
        let mut file = node(name, "");
        file.core.kind = hylla_model::node::SOURCE_FILE_KIND.into();
        file.core.locator.clone_from(&parsed.locator);
        file.core.content = if parsed.blocks.is_empty() {
            parsed.content.clone()
        } else {
            None
        };
        let mut nodes = vec![file];
        let mut edges = Vec::new();
        for (i, (block, pos)) in parsed.blocks.iter().zip(&positions).enumerate() {
            let mut n = node(&paths[i], "");
            n.core.kind = format!("code.{}", block.kind).into();
            n.core.locator = Some(block.locator.clone());
            n.core.content = if positions.iter().any(|p| p.parent == Some(i)) {
                None
            } else {
                block.content.clone()
            };
            edges.push(spanned(holder(pos.parent), &n.core.id, &block.locator, i));
            nodes.push(n);
        }
        for (g, gap) in parsed.gaps.iter().enumerate() {
            let mut n = node(&format!("{}/gap {g}", holder(gap.parent)), "");
            n.core.kind = crate::builder::code::INTERSTITIAL_KIND.into();
            n.core.locator = Some(gap.locator.clone());
            n.core.content.clone_from(&gap.content);
            edges.push(spanned(holder(gap.parent), &n.core.id, &gap.locator, g));
            nodes.push(n);
        }
        (nodes, edges, parsed)
    }

    /// The node of `nodes` that holds `marker` most narrowly: the item a row
    /// edits around, or the file holder when the parser found no block.
    fn holding<'n>(nodes: &'n [Node], src: &str, marker: &str) -> &'n Node {
        let at = src.find(marker).expect("the marker is in the source") as u64;
        let end = at + marker.len() as u64;
        nodes
            .iter()
            .filter(|n| n.core.kind.as_str() != crate::builder::code::INTERSTITIAL_KIND)
            .filter(|n| {
                n.core
                    .locator
                    .as_ref()
                    .is_some_and(|l| l.start_byte <= at && end <= l.end_byte)
            })
            .min_by_key(|n| {
                let l = n.core.locator.as_ref().expect("located");
                l.end_byte - l.start_byte
            })
            .expect("the file holder holds every byte")
    }

    /// Rows through the shipped parser: (file, before, after, the text of
    /// the item, whether it and the node that calls it owe a new summary).
    const PARSED_ROWS: [(&str, &str, &str, &str, bool); 9] = [
        (
            "lib.rs",
            "/// Old\n#[must_use]\npub fn f() -> i32 {\n    1\n}\n",
            "/// New\n#[must_use]\npub fn f() -> i32 {\n    1\n}\n",
            "pub fn f",
            true,
        ),
        (
            "lib.rs",
            "#[serde(\n    rename = \"a\",\n)]\npub struct S;\n",
            "#[serde(\n    rename = \"b\",\n)]\npub struct S;\n",
            "pub struct S",
            true,
        ),
        (
            "lib.rs",
            "// Old.\n\npub fn f() {}\n",
            "// New.\n\npub fn f() {}\n",
            "pub fn f",
            false,
        ),
        (
            "lib.rs",
            "impl<T: Clone> Foo<T> {\n    fn a() {}\n\n    fn b() {}\n}\n",
            "impl<T: Copy> Foo<T> {\n    fn a() {}\n\n    fn b() {}\n}\n",
            "fn b",
            true,
        ),
        (
            "m.py",
            "import os\n\n@app.route(\n    \"/old\",\n)\ndef h():\n    return 1\n",
            "import os\n\n@app.route(\n    \"/new\",\n)\ndef h():\n    return 1\n",
            "def h",
            true,
        ),
        (
            "m.py",
            "class A(B):\n    x = 1\n\n    def m(self):\n        pass\n",
            "class A(C):\n    x = 1\n\n    def m(self):\n        pass\n",
            "def m",
            true,
        ),
        (
            "schema.sql",
            "-- Old note.\nCREATE TABLE t (id INTEGER);\n",
            "-- New note.\nCREATE TABLE t (id INTEGER);\n",
            "CREATE TABLE",
            true,
        ),
        (
            "page.html",
            "<html>\n<body>\n<!-- Old note. -->\n<p>Hi</p>\n</body>\n</html>\n",
            "<html>\n<body>\n<!-- New note. -->\n<p>Hi</p>\n</body>\n</html>\n",
            "<p>Hi",
            true,
        ),
        (
            "lib.rs",
            "pub fn f() {}\r\n\r\n// Old.\r\n\r\npub fn g() {}\r\n",
            "pub fn f() {}\r\n\r\n// New.\r\n\r\npub fn g() {}\r\n",
            "pub fn g",
            false,
        ),
    ];

    /// The rows of [`PARSED_ROWS`] through the shipped parser: the pieces it
    /// cuts carry the text above an item, whatever the language.
    #[test]
    fn the_shipped_parser_s_pieces_carry_the_text_above_an_item() {
        let mut wrong = Vec::new();
        for (name, before, after, marker, owed) in PARSED_ROWS {
            let (prior, mut prior_edges, _) = parsed(name, before);
            let (candidate, mut edges, _) = parsed(name, after);
            let item = holding(&candidate, after, marker).core.id.clone();
            for side in [&mut prior_edges, &mut edges] {
                let mut calls = edge("user", "user", EdgeFamily::DependsOn, Some("calls"));
                calls.to = item.clone();
                side.push(calls);
            }
            let mut prior = prior;
            prior.push(node("user", "fn user() {}"));
            let mut candidate = candidate;
            candidate.push(node("user", "fn user() {}"));
            let stale = restated(&previous_of(prior), &prior_edges, &candidate, &edges);
            let user = id("user");
            for (what, owing) in [("the item", &item), ("its caller", &user)] {
                if stale.contains(owing) != owed {
                    wrong.push(format!("{name} {marker:?}: {what} {owing} owes {}", !owed));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// `pub fn lone`: a function that spells nothing the rows change.
    const LONE: &str = "\n\npub fn lone() -> u32 {\n    7\n}\n";

    /// (case, file, before, after, owing, keeping), as [`same_file_rows`]
    /// reads.
    type SameFileRow = (
        &'static str,
        &'static str,
        String,
        String,
        Vec<&'static str>,
        Vec<&'static str>,
    );

    /// Rows through the shipped parser with no edge but containment: (case,
    /// file, before, after, text inside each node that must owe a new
    /// summary, text inside each node that must keep its own). A same-file
    /// use has no edge, so the name of what changed carries it; an attribute
    /// above a container reaches all it holds.
    fn same_file_rows() -> Vec<SameFileRow> {
        let rust = |case, before: &str, after: &str, owed, kept| {
            (
                case,
                "lib.rs",
                format!("{before}{LONE}"),
                format!("{after}{LONE}"),
                owed,
                kept,
            )
        };
        let lone = vec!["fn lone"];
        vec![
            rust(
                "a const read by a function",
                "pub const MAX_RETRIES: u32 = 3;\n\npub fn fetch() -> u32 {\n    MAX_RETRIES\n}",
                "pub const MAX_RETRIES: u32 = 5;\n\npub fn fetch() -> u32 {\n    MAX_RETRIES\n}",
                vec!["fn fetch"],
                lone.clone(),
            ),
            rust(
                "a static read by a function",
                "pub static LIMIT: u32 = 3;\n\npub fn fetch() -> u32 {\n    LIMIT\n}",
                "pub static LIMIT: u32 = 5;\n\npub fn fetch() -> u32 {\n    LIMIT\n}",
                vec!["fn fetch"],
                lone.clone(),
            ),
            rust(
                "a type alias a function returns",
                "pub type Count = u32;\n\npub fn fetch() -> Count {\n    1\n}",
                "pub type Count = u64;\n\npub fn fetch() -> Count {\n    1\n}",
                vec!["fn fetch"],
                lone.clone(),
            ),
            rust(
                "a struct field its impl reads",
                "pub struct Db {\n    lock: u32,\n}\n\nimpl Db {\n    pub fn get(&self) -> u32 {\n        self.lock\n    }\n}",
                "pub struct Db {\n    lock: u64,\n}\n\nimpl Db {\n    pub fn get(&self) -> u32 {\n        self.lock\n    }\n}",
                vec!["self.lock"],
                lone.clone(),
            ),
            rust(
                "a macro_rules body a function expands",
                "macro_rules! double {\n    ($x:expr) => {\n        $x * 2\n    };\n}\n\npub fn twice() -> u32 {\n    double!(4)\n}",
                "macro_rules! double {\n    ($x:expr) => {\n        $x * 3\n    };\n}\n\npub fn twice() -> u32 {\n    double!(4)\n}",
                vec!["fn twice"],
                lone.clone(),
            ),
            rust(
                "an enum variant added, matched by a _ arm",
                "pub enum Shape {\n    Square,\n}\n\npub fn sides(s: Shape) -> u32 {\n    match s {\n        Shape::Square => 4,\n        _ => 0,\n    }\n}",
                "pub enum Shape {\n    Square,\n    Circle,\n}\n\npub fn sides(s: Shape) -> u32 {\n    match s {\n        Shape::Square => 4,\n        _ => 0,\n    }\n}",
                vec!["fn sides"],
                lone.clone(),
            ),
            rust(
                "a trait's default method an implementor calls",
                "pub trait Shape {\n    fn describe(&self) -> u32 {\n        1\n    }\n}\n\npub struct Square;\n\nimpl Shape for Square {\n    fn describe(&self) -> u32 {\n        2\n    }\n}\n\nimpl Square {\n    pub fn label(&self) -> u32 {\n        self.describe() + 1\n    }\n}",
                "pub trait Shape {\n    fn describe(&self) -> u32 {\n        3\n    }\n}\n\npub struct Square;\n\nimpl Shape for Square {\n    fn describe(&self) -> u32 {\n        2\n    }\n}\n\nimpl Square {\n    pub fn label(&self) -> u32 {\n        self.describe() + 1\n    }\n}",
                vec!["        2\n", "self.describe() + 1"],
                lone.clone(),
            ),
            rust(
                "an import a struct field names",
                "use std::sync::Mutex;\n\npub struct Db {\n    lock: Mutex<u32>,\n}",
                "use parking_lot::Mutex;\n\npub struct Db {\n    lock: Mutex<u32>,\n}",
                vec!["lock: Mutex"],
                lone.clone(),
            ),
            rust(
                "a callee's body, no edge to its caller",
                "pub fn helper() -> u32 {\n    1\n}\n\npub fn caller() -> u32 {\n    helper() + 1\n}",
                "pub fn helper() -> u32 {\n    2\n}\n\npub fn caller() -> u32 {\n    helper() + 1\n}",
                vec!["helper() + 1"],
                lone.clone(),
            ),
            rust(
                "an attribute added above an impl",
                "pub trait Store {\n    fn get(&self) -> u32;\n}\n\npub struct Db;\n\nimpl Store for Db {\n    fn get(&self) -> u32 {\n        1\n    }\n}",
                "pub trait Store {\n    fn get(&self) -> u32;\n}\n\npub struct Db;\n\n#[async_trait]\nimpl Store for Db {\n    fn get(&self) -> u32 {\n        1\n    }\n}",
                vec!["        1\n"],
                lone.clone(),
            ),
            rust(
                "a cfg added above an enclosing module",
                "mod inner {\n    pub struct Db;\n\n    impl Db {\n        pub fn get(&self) -> u32 {\n            1\n        }\n    }\n}",
                "#[cfg(test)]\nmod inner {\n    pub struct Db;\n\n    impl Db {\n        pub fn get(&self) -> u32 {\n            1\n        }\n    }\n}",
                vec!["            1\n"],
                lone.clone(),
            ),
            rust(
                "a comment at the top, a blank line below it",
                "pub fn helper() -> u32 {\n    1\n}",
                "// Licence: helper and lone.\n\npub fn helper() -> u32 {\n    1\n}",
                vec![],
                vec!["fn helper", "fn lone"],
            ),
            rust(
                "an item whose name no other node spells",
                "pub fn helper() -> u32 {\n    1\n}",
                "pub fn helper() -> u32 {\n    2\n}",
                vec!["fn helper"],
                lone.clone(),
            ),
            (
                "an interface a function takes",
                "m.ts",
                "export interface Opts {\n  retries: number;\n}\n\nexport function run(o: Opts): number {\n  return o.retries;\n}\n\nexport function lone(): number {\n  return 7;\n}\n".to_owned(),
                "export interface Opts {\n  retries: number;\n  timeout: number;\n}\n\nexport function run(o: Opts): number {\n  return o.retries;\n}\n\nexport function lone(): number {\n  return 7;\n}\n".to_owned(),
                vec!["function run"],
                vec!["function lone"],
            ),
            (
                "a module variable a function reads",
                "m.py",
                "RETRIES = 3\n\n\ndef fetch():\n    return RETRIES\n\n\ndef lone():\n    return 7\n".to_owned(),
                "RETRIES = 5\n\n\ndef fetch():\n    return RETRIES\n\n\ndef lone():\n    return 7\n".to_owned(),
                vec!["def fetch"],
                vec!["def lone"],
            ),
            (
                "a decorator added above a class",
                "m.py",
                "class Point:\n    x: int = 0\n\n    def norm(self):\n        return self.x\n\n\ndef lone():\n    return 7\n".to_owned(),
                "@dataclass\nclass Point:\n    x: int = 0\n\n    def norm(self):\n        return self.x\n\n\ndef lone():\n    return 7\n".to_owned(),
                vec!["def norm"],
                vec!["def lone"],
            ),
        ]
    }

    #[test]
    fn a_same_file_use_owes_what_it_names_and_nothing_else() {
        let mut wrong = Vec::new();
        for (case, name, before, after, owed, kept) in same_file_rows() {
            let (prior, prior_edges, _) = parsed(name, &before);
            let (candidate, edges, _) = parsed(name, &after);
            let stale = restated(&previous_of(prior), &prior_edges, &candidate, &edges);
            for (markers, owes) in [(&owed, true), (&kept, false)] {
                for marker in markers {
                    let unit = holding(&candidate, &after, marker);
                    if stale.contains(&unit.core.id) != owes {
                        wrong.push(format!(
                            "{case}: {} {marker:?} owes {}",
                            unit.core.kind, !owes
                        ));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A minified file is one line: no blank line ends a leading block, so
    /// each reaches back to the file's start. Those blocks share one start,
    /// so the bytes they cover are compared once, not once per item: an edit
    /// at the file's end over 20,000 pieces finishes at once and seeds only
    /// the edited item.
    #[test]
    fn a_one_line_file_of_many_pieces_is_read_once() {
        const ITEMS: usize = 10_000;
        let names: Vec<String> = (0..ITEMS).map(|i| format!("item {i}")).collect();
        let layout = |last: &str| {
            let mut pieces: Vec<(Option<&str>, &str)> = Vec::with_capacity(2 * ITEMS);
            for (i, name) in names.iter().enumerate() {
                let text = if i + 1 == ITEMS { last } else { "{\"k\":1}" };
                pieces.push((Some(name.as_str()), text));
                pieces.push((None, ","));
            }
            laid_out(&pieces)
        };
        let previous = previous_of(layout("{\"k\":1}"));
        let candidate = layout("{\"k\":2}");
        assert_eq!(
            candidate.len(),
            2 * ITEMS,
            "a one-line file of 20,000 pieces"
        );
        let stale = restated(&previous, &[], &candidate, &[]);
        let items: Vec<&String> = names
            .iter()
            .filter(|name| stale.contains(&id(name)))
            .collect();
        assert_eq!(items, [&names[ITEMS - 1]], "only the edited item");
    }

    /// Two pieces of one range: the stitched text is the same whatever order
    /// the nodes were read in.
    #[test]
    fn two_pieces_of_one_range_stitch_alike_in_any_order() {
        let (first, second) = (id("first"), id("second"));
        let pieces: [Piece<'_>; 3] = [
            (0, 3, &first, "abc"),
            (0, 3, &second, "xyz"),
            (3, 4, &first, "\n"),
        ];
        let mut texts = BTreeSet::new();
        for order in [[0, 1, 2], [1, 0, 2], [2, 1, 0], [2, 0, 1]] {
            let read: Vec<Piece<'_>> = order.iter().map(|&i| pieces[i]).collect();
            let text = FileText::stitch(&read);
            assert!(text.whole);
            texts.insert(text.text);
        }
        assert_eq!(texts.len(), 1, "{texts:?}");
    }

    /// Mutual recursion is a cycle in the dependency graph: it must settle,
    /// and both members must go stale when one of them changes.
    #[test]
    fn a_dependency_cycle_settles_and_both_members_go_stale() {
        let previous = previous_of(vec![summarized("ping", "old"), summarized("pong", "pong")]);
        let mut candidate = vec![node("ping", "new"), node("pong", "pong")];
        let edges = vec![
            edge("ping", "pong", EdgeFamily::DependsOn, Some("calls")),
            edge("pong", "ping", EdgeFamily::DependsOn, Some("calls")),
        ];
        carry_summaries(&previous, &edges, &mut candidate, &edges);
        assert_eq!(summary_of(&candidate, "ping"), None);
        assert_eq!(summary_of(&candidate, "pong"), None);
    }

    const DIM: NonZeroU32 = NonZeroU32::new(2).expect("non-zero");

    fn carried_world() -> Vec<CarriedSummary> {
        let (previous, mut candidate, edges) = world();
        carry_summaries(&previous, &edges, &mut candidate, &edges);
        carried_summaries(&candidate)
    }

    #[test]
    fn only_carried_summaries_owe_a_vector_anchored_at_the_new_generation() {
        let (previous, mut candidate, edges) = world();
        carry_summaries(&previous, &edges, &mut candidate, &edges);
        let unrelated = candidate
            .iter()
            .find(|n| n.core.id == id("unrelated"))
            .expect("node in candidate");
        assert_eq!(
            carried_summaries(&candidate),
            vec![CarriedSummary {
                node_id: id("unrelated"),
                snapshot_start: unrelated.version.snapshot_start,
                content_fingerprint: unrelated.core.content_fingerprint(),
                summary: "summary of unrelated".to_owned(),
            }]
        );
    }

    #[test]
    fn an_ineligible_mark_is_not_a_summary_to_embed() {
        let mut marked = summarized("marked", "body");
        marked.enrichment.as_mut().expect("summarized").status =
            EnrichmentStatus::EnrichmentIneligible;
        assert!(carried_summaries(&[marked]).is_empty());
    }

    /// Storage refuses a summary vector over an empty summary, so planning one
    /// would fail the whole ingest on a write nobody can make.
    #[test]
    fn an_empty_accepted_summary_is_not_a_summary_to_embed() {
        let mut blank = summarized("blank", "body");
        blank.enrichment.as_mut().expect("summarized").summary = String::new();
        assert!(carried_summaries(&[blank]).is_empty());
    }

    #[test]
    fn an_embedded_carried_summary_lowers_to_a_summary_facet_write() {
        let writes = lower_carried_summaries(
            carried_world(),
            vec![EmbedOutcome::Embedded(vec![0.5, 0.5])],
            DIM,
            ContentFallback::Reject,
            "model",
            "run",
        )
        .expect("lowers");
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].node_id, id("unrelated"));
        assert_eq!(writes[0].facet, EmbeddingFacet::Summary);
        assert_eq!(
            writes[0].outcome,
            EmbeddingOutcome::Embedded(vec![0.5, 0.5])
        );
    }

    #[test]
    fn an_over_cap_carried_summary_refuses_the_batch_naming_the_declared_policy() {
        for (declared, token) in [
            (ContentFallback::Reject, "reject"),
            (ContentFallback::Split, "split"),
        ] {
            let error = lower_carried_summaries(
                carried_world(),
                vec![EmbedOutcome::TooLong {
                    tokens: Some(9),
                    cap: 4,
                }],
                DIM,
                declared,
                "model",
                "run",
            )
            .expect_err("an over-cap summary is never dropped");
            let EmbeddingLowerError::CarriedSummaryOverCap { events } = error else {
                panic!("expected a carried-summary capacity refusal: {error:?}");
            };
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].field, FallbackField::Summary);
            assert_eq!(events[0].node, id("unrelated").to_string());
            assert_eq!(events[0].policy, token, "the event names what was declared");
            assert_eq!(events[0].outcome, FallbackAction::Reject);
        }
    }

    fn one_long_summary() -> Vec<CarriedSummary> {
        let mut long = summarized("long", "body");
        long.enrichment.as_mut().expect("summarized").summary = "word ".repeat(64);
        carried_summaries(&[summarized("short", "body"), long])
    }

    #[test]
    fn the_preflight_refuses_an_over_cap_carried_summary_under_the_declared_policy() {
        let runtime =
            crate::testing::capped_text_embedding_runtime(16, hylla_llm::FallbackPolicy::Split);
        let error = refuse_carried_over_cap_preflight(&runtime, &one_long_summary(), "run")
            .expect_err("a summary over the cap is refused before any provider call");
        let EmbeddingLowerError::CarriedSummaryOverCap { events } = error else {
            panic!("expected a carried-summary capacity refusal: {error:?}");
        };
        assert_eq!(events.len(), 1, "only the long summary: {events:?}");
        assert_eq!(events[0].node, id("long").to_string());
        assert_eq!(events[0].policy, "split");
        assert_eq!(events[0].cap, 16);
        assert!(events[0].tokens.is_some_and(|t| t > 16), "{events:?}");
    }

    #[test]
    fn the_preflight_passes_summaries_within_the_cap() {
        let runtime =
            crate::testing::capped_text_embedding_runtime(16, hylla_llm::FallbackPolicy::Reject);
        refuse_carried_over_cap_preflight(
            &runtime,
            &carried_summaries(&[summarized("short", "body")]),
            "run",
        )
        .expect("a summary within the cap passes");
    }

    #[test]
    fn a_wrong_width_or_count_refuses_the_batch() {
        let width = lower_carried_summaries(
            carried_world(),
            vec![EmbedOutcome::Embedded(vec![0.5])],
            DIM,
            ContentFallback::Reject,
            "model",
            "run",
        );
        assert!(
            matches!(
                width,
                Err(EmbeddingLowerError::VectorDimensionMismatch { actual: 1, .. })
            ),
            "{width:?}"
        );
        let count = lower_carried_summaries(
            carried_world(),
            Vec::new(),
            DIM,
            ContentFallback::Reject,
            "model",
            "run",
        );
        assert!(
            matches!(
                count,
                Err(EmbeddingLowerError::OutcomeCountMismatch {
                    expected: 1,
                    actual: 0
                })
            ),
            "{count:?}"
        );
    }

    /// A first ingest has no base: nothing to carry, and no panic.
    #[test]
    fn an_empty_previous_carries_nothing() {
        let (_, mut candidate, edges) = world();
        let report = carry_summaries(&HashMap::new(), &[], &mut candidate, &edges);
        assert_eq!(report, CarryOverReport::default());
        assert!(candidate.iter().all(|n| n.enrichment.is_none()));
    }
}
