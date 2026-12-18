//! [`board`]: one drill-down board for a code node, read in bounded steps.
//!
//! A board shows a node in three columns: what uses it on the left, what it
//! holds in the middle, what it uses on the right. What a node holds is the
//! `contains` tree. A use is an edge whose verb is one of [`BOARD_USE_VERBS`],
//! read in the edge's own direction: `from` uses `to`. The labels in
//! [`RELATED_LABELS`] (`expresses`, `annotates`, `cites`, `renamed-to`,
//! `analogous-to` and the rest) are relations that are no use. Each is shown
//! apart, in [`Board::related`], with its verb and the direction it is stored
//! in, and never in a use column. A label in neither list is not read; a test
//! holds that every label the shipped edge weights name is in one list.
//!
//! A use or relation by anything inside the node counts as the node's,
//! credited to the child it sits under. The node at the far end is rolled up to
//! the board's own level: its ancestor that sits as deep in the `contains` tree
//! as the board's node, or the far node itself when it sits no deeper. A far
//! end that holds the board's node is drawn to its place in the breadcrumb.
//!
//! A far end whose id lies outside the board's scope is shown as external, by
//! its whole id, and no row of it is read. Neither the edge row nor any row
//! the board reads names the far end's scope, so the board names none. Code
//! ingest stores no use edge across artifacts: a call out of the artifact is
//! kept on its caller as an external call, not as an edge. The edges that
//! cross scopes are the concept relations, such as `expresses` into the
//! corpus.
//!
//! Every read names its ids: the rows, or the incident edges, of a list of ids
//! at one pin. [`BoardReads`] is the whole port, so a board cannot drain a
//! scope. Each bound stops its read: the board takes one row past it, to learn
//! whether more exist, uses none past it, and [`LeftOut`] says when more do.
//! The store may fetch up to one chunk of rows past that row before the read
//! is dropped. A caller that wants the rest raises that bound, or opens a
//! child as its own board.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::NonZeroU32;
use std::pin::Pin;

use futures::StreamExt;
use futures::stream::{BoxStream, Peekable};
use hylla_model::edge::{ANNOTATES_VERB, LINKS_TO_VERB};
use hylla_model::{
    DEPENDENCY_VERBS, Edge, Node, NodeId, Scope, Snapshot, corpus_concept_namespace,
};
use hylla_storage::{Storage, StorageError};

use crate::SearchError;
use crate::analytics::folders::{FilePlace, FolderChip, chips, folder_level};

/// The label of a containment edge.
const CONTAINS: &str = "contains";

/// A `contains` chain longer than this is treated as a cycle and cut there.
const MAX_CHAIN: usize = 256;

/// The label a lock file stores from a package to a package it needs.
const DEPENDS_ON: &str = "depends_on";

/// The labels a board reads as a use: [`DEPENDENCY_VERBS`] and `depends_on`.
/// A lock file's `depends_on` is the dependency itself, so a package board
/// shows what it needs on the right and what needs it on the left.
/// [`DEPENDENCY_VERBS`] stays as it is: it is the set a summary accumulates
/// through.
pub const BOARD_USE_VERBS: [&str; DEPENDENCY_VERBS.len() + 1] = {
    let mut verbs = [DEPENDS_ON; DEPENDENCY_VERBS.len() + 1];
    let mut i = 0;
    while i < DEPENDENCY_VERBS.len() {
        verbs[i] = DEPENDENCY_VERBS[i];
        i += 1;
    }
    verbs
};

/// The labels a shipped writer stores that are neither containment nor a use:
/// a board shows each apart from the uses, with its verb and direction.
pub const RELATED_LABELS: [&str; 16] = [
    "defines_value_of",
    ANNOTATES_VERB,
    "cites",
    LINKS_TO_VERB,
    "retracts",
    "corrects",
    "concern",
    "reinstates",
    "renamed-to",
    "expresses",
    "alias-of",
    "analogous-to",
    "analogous-to-candidate",
    "analogy-candidate",
    "analogy-rejected",
    "flags",
];

/// The only reads a board makes: the rows of named ids, and the edges incident
/// to named ids, at one pin.
pub trait BoardReads: Sync {
    /// The rows of `ids` present at `at`; absent ids are omitted.
    fn rows_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>>;

    /// The edges into `ids` (`incoming`) or out of them at `at`, of the
    /// given labels; empty `kinds` reads every label.
    fn incident_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        incoming: bool,
        kinds: &[String],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>>;
}

impl<S: Storage + ?Sized> BoardReads for S {
    fn rows_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.nodes_by_ids_at(scope, ids, at)
    }

    fn incident_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        incoming: bool,
        kinds: &[String],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.edges_by_ids_at(scope, ids, incoming, kinds, at)
    }
}

/// The caller's bounds on one board. Every field is explicit, so a board is
/// never implicitly unbounded. Each read bound counts the rows read, not the
/// rows shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardBounds {
    /// `contains` rows read under the board's node, its own children
    /// included.
    pub max_descendants: NonZeroU32,
    /// Use edge rows read. Half goes to the edges out of the walked nodes and
    /// half to the edges into them; what one direction leaves unused goes to
    /// the other.
    pub max_edges: NonZeroU32,
    /// Relation edge rows read, shared between the two directions as
    /// `max_edges` is.
    pub max_related: NonZeroU32,
    /// Items each column shows.
    pub max_per_column: NonZeroU32,
}

/// One node on a board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardItem {
    /// The node.
    pub id: NodeId,
    /// Structural kind, from the node's row at the pin; empty for an external
    /// node, whose row is not read.
    pub kind: String,
    /// Display name, from the node's row at the pin; for an external node,
    /// its whole id.
    pub name: String,
    /// Edges rolled into this item. Zero on the focus.
    pub edges: usize,
    /// Whether the node lies outside the board's scope, its row unread. No
    /// row the board reads names that scope, so it is not named.
    pub external: bool,
}

/// One item of the relations column: a node joined to the focus by a label
/// that is no use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelatedItem {
    /// The node, with the edges of this label and direction rolled into it.
    pub item: BoardItem,
    /// The label of those edges.
    pub label: String,
    /// Whether the edges are stored from the focus side to this item; `false`
    /// when they are stored from this item to the focus side.
    pub outgoing: bool,
}

/// The edges between two items, rolled into one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardEdge {
    /// The item the edges are stored from: for a use, the item that uses.
    pub from: NodeId,
    /// The item the edges are stored to: for a use, the item used.
    pub to: NodeId,
    /// The edge labels rolled into this line, sorted.
    pub labels: Vec<String>,
    /// How many edges rolled into this line.
    pub count: usize,
    /// Whether the line is a wait, drawn in its own style and never deciding a
    /// column. No code edge is a wait.
    pub wait: bool,
    /// Whether the line is a relation that is no use.
    pub related: bool,
}

/// What the middle column holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentsLevel {
    /// Every child was read: the children, with a folder of many files shown
    /// as one chip.
    Children,
    /// The children could not all be read within `max_descendants`: every
    /// folder among the children read is a chip, its file count a lower
    /// bound, and the middle column holds only the children in no file.
    Folders,
}

/// What the bounds cut. All zero and `false` means the board is complete.
/// A `true` flag says that a read stopped at its bound, so more rows may exist
/// that were not read; it is never a count, which would cost the read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LeftOut {
    /// The walk under the board's node stopped at `max_descendants`, so the
    /// uses of nodes past it are not counted.
    pub descendants_unread: bool,
    /// The read of use edges out of the walked nodes stopped at its share of
    /// `max_edges`, so the right column's counts are lower bounds.
    pub uses_unread: bool,
    /// The read of use edges into the walked nodes stopped at its share of
    /// `max_edges`, so the left column's counts are lower bounds.
    pub used_by_unread: bool,
    /// The read of relation edges stopped at `max_related`.
    pub related_unread: bool,
    /// Items past `max_per_column` in the left column.
    pub used_by: usize,
    /// Items past `max_per_column` in the middle column; a chip counts as none.
    pub contents: usize,
    /// Items past `max_per_column` in the right column.
    pub uses: usize,
    /// Items past `max_per_column` in the relations column.
    pub related: usize,
    /// Edges whose far end, in the board's scope, is absent at the pin, so
    /// they count nowhere.
    pub missing: usize,
    /// Children of the board's node absent at the pin, so neither the middle
    /// column nor a chip shows them.
    pub contents_missing: usize,
}

/// One board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    /// The board's node.
    pub focus: BoardItem,
    /// The nodes that hold the focus, the tree's root first and the focus's
    /// parent last. An edge to one of them is drawn to it here and counted on
    /// it, never shown again in a column.
    pub breadcrumb: Vec<BoardItem>,
    /// Left column: the items that use the focus, most edges first.
    pub used_by: Vec<BoardItem>,
    /// Middle column: the focus's children that sit in no chip, in id order.
    pub contents: Vec<BoardItem>,
    /// What the middle column and the chips show.
    pub contents_level: ContentsLevel,
    /// Right column: the items the focus uses, most edges first.
    pub uses: Vec<BoardItem>,
    /// The relations that are no use, most edges first.
    pub related: Vec<RelatedItem>,
    /// The folders among the children shown as one chip each.
    pub chips: Vec<FolderChip>,
    /// The edges between shown items and chip members, rolled per pair and
    /// kind.
    pub edges: Vec<BoardEdge>,
    /// What the bounds cut.
    pub left_out: LeftOut,
}

/// Which label list an edge was read under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Kind {
    Use,
    Related,
}

/// Reads the board of `focus` within `scope` at `at`. `None` when the focus is
/// absent at the pin.
///
/// # Errors
/// Propagates any [`StorageError`] from a row or edge read.
pub async fn board<R: BoardReads + ?Sized>(
    reads: &R,
    scope: &Scope,
    at: Snapshot,
    focus: &NodeId,
    bounds: &BoardBounds,
) -> Result<Option<Board>, SearchError> {
    let mut focus_rows = rows(reads, scope, at, std::slice::from_ref(focus)).await?;
    let Some(focus_row) = focus_rows.remove(focus) else {
        return Ok(None);
    };

    let mut tree = Tree::default();
    tree.climb(reads, scope, at, vec![focus.clone()]).await?;
    let breadcrumb_ids = {
        let mut chain = tree.chain(focus);
        chain.pop();
        chain
    };
    let ancestors: HashSet<&NodeId> = breadcrumb_ids.iter().collect();
    let depth = breadcrumb_ids.len();

    let walk = Walk::down(reads, scope, at, focus, bounds).await?;
    let use_labels: Vec<String> = BOARD_USE_VERBS.iter().map(|v| (*v).to_owned()).collect();
    let related_labels: Vec<String> = RELATED_LABELS.iter().map(|v| (*v).to_owned()).collect();
    let uses = Edges::read(reads, scope, at, &walk, &use_labels, bounds.max_edges).await?;
    let related = Edges::read(reads, scope, at, &walk, &related_labels, bounds.max_related).await?;
    let far_edges: Vec<(Kind, &(NodeId, NodeId, Edge))> = uses
        .far
        .iter()
        .map(|far| (Kind::Use, far))
        .chain(related.far.iter().map(|far| (Kind::Related, far)))
        .collect();

    // Roll each far end in the board's scope up to the board's level; an end
    // in another scope stays itself, unread.
    let prefix = scope_prefix(scope);
    let mut external: HashSet<NodeId> = HashSet::new();
    let mut far: BTreeSet<NodeId> = BTreeSet::new();
    for (_, (_, far_id, _)) in &far_edges {
        if far_id.as_str().starts_with(&prefix) {
            far.insert(far_id.clone());
        } else {
            external.insert(far_id.clone());
        }
    }
    let far: Vec<NodeId> = far.into_iter().collect();
    tree.climb(reads, scope, at, far.clone()).await?;
    let mut rolled: HashMap<NodeId, Option<NodeId>> = HashMap::new();
    let mut unwalked = false;
    for id in &far {
        let chain = tree.chain(id);
        if chain.contains(focus) {
            unwalked = true;
            rolled.insert(id.clone(), None);
            continue;
        }
        let item = if ancestors.contains(id) {
            id
        } else {
            chain
                .get(depth)
                .filter(|_| chain.len() > depth + 1)
                .unwrap_or(id)
        };
        rolled.insert(id.clone(), Some(item.clone()));
    }

    let mut wanted: BTreeSet<NodeId> = breadcrumb_ids.iter().cloned().collect();
    wanted.extend(walk.children.iter().cloned());
    wanted.extend(far.iter().cloned());
    wanted.extend(rolled.values().flatten().cloned());
    let wanted: Vec<NodeId> = wanted.into_iter().collect();
    let found = rows(reads, scope, at, &wanted).await?;

    let mut left_out = LeftOut {
        descendants_unread: walk.unread || unwalked,
        uses_unread: uses.out_unread,
        used_by_unread: uses.in_unread,
        related_unread: related.out_unread || related.in_unread,
        ..LeftOut::default()
    };

    let mut used_by: HashMap<NodeId, usize> = HashMap::new();
    let mut using: HashMap<NodeId, usize> = HashMap::new();
    let mut relating: HashMap<(NodeId, String, bool), usize> = HashMap::new();
    let mut on_ancestor: HashMap<NodeId, usize> = HashMap::new();
    let mut credited: HashMap<NodeId, usize> = HashMap::new();
    let mut lines: BTreeMap<(NodeId, NodeId, Kind), (BTreeSet<String>, usize)> = BTreeMap::new();
    for (kind, (inner, far_id, edge)) in &far_edges {
        let item = if external.contains(far_id) {
            far_id.clone()
        } else {
            let Some(item) = rolled.get(far_id).cloned().flatten() else {
                continue;
            };
            if !found.contains_key(far_id) || !found.contains_key(&item) {
                left_out.missing += 1;
                continue;
            }
            item
        };
        let owner = walk.owner[inner].clone();
        *credited.entry(owner.clone()).or_default() += 1;
        let into_focus = edge.from == *far_id;
        if ancestors.contains(&item) {
            *on_ancestor.entry(item.clone()).or_default() += 1;
        } else {
            match kind {
                Kind::Use if into_focus => *used_by.entry(item.clone()).or_default() += 1,
                Kind::Use => *using.entry(item.clone()).or_default() += 1,
                Kind::Related => {
                    *relating
                        .entry((item.clone(), edge.label().to_owned(), !into_focus))
                        .or_default() += 1;
                }
            }
        }
        let key = if into_focus {
            (item, owner, *kind)
        } else {
            (owner, item, *kind)
        };
        let line = lines.entry(key).or_default();
        line.0.insert(edge.label().to_owned());
        line.1 += 1;
    }
    let inside = uses
        .inside
        .iter()
        .map(|edge| (Kind::Use, edge))
        .chain(related.inside.iter().map(|edge| (Kind::Related, edge)));
    for (kind, edge) in inside {
        let (from, to) = (walk.owner[&edge.from].clone(), walk.owner[&edge.to].clone());
        if from == to {
            continue;
        }
        *credited.entry(from.clone()).or_default() += 1;
        *credited.entry(to.clone()).or_default() += 1;
        let line = lines.entry((from, to, kind)).or_default();
        line.0.insert(edge.label().to_owned());
        line.1 += 1;
    }

    let cap = bounds.max_per_column.get() as usize;
    let item = |id: &NodeId, edges: usize| {
        if external.contains(id) {
            return Some(BoardItem {
                id: id.clone(),
                kind: String::new(),
                name: id.as_str().to_owned(),
                edges,
                external: true,
            });
        }
        found.get(id).map(|row| BoardItem {
            id: id.clone(),
            kind: row.core.kind.to_string(),
            name: row.core.name.to_string(),
            edges,
            external: false,
        })
    };
    let by_edges = |a: &BoardItem, b: &BoardItem| {
        b.edges
            .cmp(&a.edges)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    };
    let column = |counts: HashMap<NodeId, usize>, cut: &mut usize| {
        let mut items: Vec<BoardItem> = counts.iter().filter_map(|(id, n)| item(id, *n)).collect();
        items.sort_by(by_edges);
        *cut = items.len().saturating_sub(cap);
        items.truncate(cap);
        items
    };
    let used_by = column(used_by, &mut left_out.used_by);
    let uses_column = column(using, &mut left_out.uses);
    let mut related_column: Vec<RelatedItem> = relating
        .into_iter()
        .filter_map(|((id, label, outgoing), n)| {
            item(&id, n).map(|item| RelatedItem {
                item,
                label,
                outgoing,
            })
        })
        .collect();
    related_column.sort_by(|a, b| {
        by_edges(&a.item, &b.item)
            .then_with(|| a.label.cmp(&b.label))
            .then_with(|| a.outgoing.cmp(&b.outgoing))
    });
    left_out.related = related_column.len().saturating_sub(cap);
    related_column.truncate(cap);

    let places: Vec<FilePlace> = walk
        .children
        .iter()
        .filter_map(|id| {
            let path = found.get(id)?.core.locator.as_ref()?.file_path.as_str();
            Some(FilePlace {
                id: id.clone(),
                file_path: path.to_owned(),
                folder: path
                    .rsplit_once('/')
                    .map_or("", |(folder, _)| folder)
                    .to_owned(),
            })
        })
        .collect();
    let (contents_level, chips) = if walk.children_whole {
        (ContentsLevel::Children, chips(&places))
    } else {
        (ContentsLevel::Folders, folder_level(&places))
    };
    let chipped: HashSet<&NodeId> = chips.iter().flat_map(|chip| chip.members.iter()).collect();
    let mut contents: Vec<BoardItem> = Vec::new();
    for id in walk.children.iter().filter(|id| !chipped.contains(id)) {
        match item(id, credited.get(id).copied().unwrap_or(0)) {
            Some(child) => contents.push(child),
            None => left_out.contents_missing += 1,
        }
    }
    left_out.contents = contents.len().saturating_sub(cap);
    contents.truncate(cap);

    let mut shown: HashSet<&NodeId> = HashSet::from([focus]);
    shown.extend(breadcrumb_ids.iter());
    shown.extend(chipped.iter().copied());
    shown.extend(contents.iter().map(|i| &i.id));
    shown.extend(used_by.iter().map(|i| &i.id));
    shown.extend(uses_column.iter().map(|i| &i.id));
    shown.extend(related_column.iter().map(|i| &i.item.id));
    let edges = lines
        .into_iter()
        .filter(|((from, to, _), _)| shown.contains(from) && shown.contains(to))
        .map(|((from, to, kind), (labels, count))| BoardEdge {
            from,
            to,
            labels: labels.into_iter().collect(),
            count,
            wait: false,
            related: kind == Kind::Related,
        })
        .collect();

    Ok(Some(Board {
        focus: BoardItem {
            id: focus.clone(),
            kind: focus_row.core.kind.to_string(),
            name: focus_row.core.name.to_string(),
            edges: 0,
            external: false,
        },
        breadcrumb: breadcrumb_ids
            .iter()
            .filter_map(|id| item(id, on_ancestor.get(id).copied().unwrap_or(0)))
            .collect(),
        used_by,
        contents,
        contents_level,
        uses: uses_column,
        related: related_column,
        chips,
        edges,
        left_out,
    }))
}

/// The id prefix every node of `scope` carries, its `/` included.
fn scope_prefix(scope: &Scope) -> String {
    match scope {
        Scope::Artifact(artifact) => format!("{artifact}/"),
        Scope::Corpus => format!("{}/", corpus_concept_namespace()),
    }
}

/// The rows of `ids` present at `at`, by id.
async fn rows<R: BoardReads + ?Sized>(
    reads: &R,
    scope: &Scope,
    at: Snapshot,
    ids: &[NodeId],
) -> Result<HashMap<NodeId, Node>, SearchError> {
    let mut found = HashMap::new();
    let mut stream = reads.rows_at(scope, ids, at);
    while let Some(node) = stream.next().await {
        let node = node?;
        found.insert(node.core.id.clone(), node);
    }
    Ok(found)
}

/// The parent of each node climbed so far; `None` for a root.
#[derive(Default)]
struct Tree {
    parent: HashMap<NodeId, Option<NodeId>>,
}

impl Tree {
    /// Reads the parents above `starts`, one list read per level, until every
    /// chain reaches a root, a node already known or [`MAX_CHAIN`] levels.
    async fn climb<R: BoardReads + ?Sized>(
        &mut self,
        reads: &R,
        scope: &Scope,
        at: Snapshot,
        starts: Vec<NodeId>,
    ) -> Result<(), SearchError> {
        let mut level: Vec<NodeId> = starts
            .into_iter()
            .filter(|id| !self.parent.contains_key(id))
            .collect();
        for _ in 0..MAX_CHAIN {
            if level.is_empty() {
                break;
            }
            let mut found: HashMap<NodeId, NodeId> = HashMap::new();
            let mut stream = reads.incident_at(scope, &level, true, &[CONTAINS.to_owned()], at);
            while let Some(edge) = stream.next().await {
                let edge = edge?;
                // A tree has one parent; if bad data gives two, the lowest id
                // wins so every read agrees.
                let slot = found.entry(edge.to).or_insert_with(|| edge.from.clone());
                if edge.from < *slot {
                    *slot = edge.from;
                }
            }
            drop(stream);
            let mut next = Vec::new();
            for id in level {
                let parent = found.remove(&id);
                if let Some(parent) = &parent
                    && !self.parent.contains_key(parent)
                {
                    next.push(parent.clone());
                }
                self.parent.insert(id, parent);
            }
            next.sort();
            next.dedup();
            level = next;
        }
        Ok(())
    }

    /// The chain from the root down to `id`, `id` last, as far as climbed.
    fn chain(&self, id: &NodeId) -> Vec<NodeId> {
        let mut chain = vec![id.clone()];
        let mut current = id;
        while let Some(Some(parent)) = self.parent.get(current) {
            if chain.len() > MAX_CHAIN || chain.contains(parent) {
                break;
            }
            chain.push(parent.clone());
            current = parent;
        }
        chain.reverse();
        chain
    }
}

/// The nodes under the focus, walked breadth first.
struct Walk {
    /// Each walked node, the focus included, mapped to the item its uses are
    /// credited to: the focus, or the focus's child it sits under.
    owner: HashMap<NodeId, NodeId>,
    /// The focus's children that were walked, in the order read.
    children: Vec<NodeId>,
    /// Whether every child of the focus was read.
    children_whole: bool,
    /// The walk stopped at `max_descendants` rows.
    unread: bool,
}

impl Walk {
    /// Reads the `contains` rows under `focus`, one list read per level, and
    /// stops at `max_descendants` rows read.
    async fn down<R: BoardReads + ?Sized>(
        reads: &R,
        scope: &Scope,
        at: Snapshot,
        focus: &NodeId,
        bounds: &BoardBounds,
    ) -> Result<Self, SearchError> {
        let max = bounds.max_descendants.get() as usize;
        let mut walk = Self {
            owner: HashMap::from([(focus.clone(), focus.clone())]),
            children: Vec::new(),
            children_whole: false,
            unread: false,
        };
        let mut read = 0;
        let mut frontier = vec![focus.clone()];
        let mut first = true;
        while !frontier.is_empty() {
            let mut next = Vec::new();
            let mut stream = reads
                .incident_at(scope, &frontier, false, &[CONTAINS.to_owned()], at)
                .peekable();
            let whole = take(&mut stream, max - read, |edge| {
                read += 1;
                if walk.owner.contains_key(&edge.to) {
                    return;
                }
                let owner = if edge.from == *focus {
                    walk.children.push(edge.to.clone());
                    edge.to.clone()
                } else {
                    walk.owner[&edge.from].clone()
                };
                walk.owner.insert(edge.to.clone(), owner);
                next.push(edge.to);
            })
            .await?;
            if !whole {
                walk.unread = true;
                break;
            }
            walk.children_whole |= first;
            first = false;
            frontier = next;
        }
        Ok(walk)
    }

    fn ids(&self) -> Vec<NodeId> {
        let mut ids: Vec<NodeId> = self.owner.keys().cloned().collect();
        ids.sort();
        ids
    }
}

/// A read whose next row can be looked at before it is taken.
type Rows<'a, T> = Peekable<BoxStream<'a, Result<T, StorageError>>>;

/// Hands at most `budget` rows of `stream` to `sink`, then looks at one row
/// more and keeps it in the stream. `true` when the stream ended within the
/// budget; `false` when a row past it exists.
async fn take<T>(
    stream: &mut Rows<'_, T>,
    budget: usize,
    mut sink: impl FnMut(T),
) -> Result<bool, SearchError> {
    for _ in 0..budget {
        match stream.next().await {
            Some(row) => sink(row?),
            None => return Ok(true),
        }
    }
    match Pin::new(&mut *stream).peek().await {
        None => Ok(true),
        Some(Ok(_)) => Ok(false),
        Some(Err(_)) => match stream.next().await {
            Some(Err(error)) => Err(error.into()),
            _ => Ok(false),
        },
    }
}

/// The edges of one label list incident to the walked nodes.
struct Edges {
    /// Edges with one end walked and one not: the walked end, the far end and
    /// the edge.
    far: Vec<(NodeId, NodeId, Edge)>,
    /// Edges with both ends walked, each once.
    inside: Vec<Edge>,
    /// The read out of the walked nodes stopped at its budget.
    out_unread: bool,
    /// The read into the walked nodes stopped at its budget.
    in_unread: bool,
}

impl Edges {
    /// Reads the `labels` edges out of and into the walked nodes, `max` rows
    /// in all: half each way, and what one way leaves unused to the other.
    async fn read<R: BoardReads + ?Sized>(
        reads: &R,
        scope: &Scope,
        at: Snapshot,
        walk: &Walk,
        labels: &[String],
        max: NonZeroU32,
    ) -> Result<Self, SearchError> {
        let max = max.get() as usize;
        let ids = walk.ids();
        let mut edges = Self {
            far: Vec::new(),
            inside: Vec::new(),
            out_unread: false,
            in_unread: false,
        };
        let mut seen: HashSet<(NodeId, NodeId, String)> = HashSet::new();
        let mut out = reads.incident_at(scope, &ids, false, labels, at).peekable();
        let mut into = reads.incident_at(scope, &ids, true, labels, at).peekable();
        let out_share = max / 2;
        let mut out_read = 0;
        let out_whole = take(&mut out, out_share, |edge| {
            out_read += 1;
            edges.sort(edge, false, walk, &mut seen);
        })
        .await?;
        let in_budget = max - out_share + if out_whole { out_share - out_read } else { 0 };
        let mut in_read = 0;
        let in_whole = take(&mut into, in_budget, |edge| {
            in_read += 1;
            edges.sort(edge, true, walk, &mut seen);
        })
        .await?;
        drop(into);
        let out_whole = if !out_whole && in_whole && in_read < in_budget {
            take(&mut out, in_budget - in_read, |edge| {
                edges.sort(edge, false, walk, &mut seen);
            })
            .await?
        } else {
            out_whole
        };
        edges.out_unread = !out_whole;
        edges.in_unread = !in_whole;
        Ok(edges)
    }

    /// Files one edge read out of (or, when `incoming`, into) the walked
    /// nodes. An edge between two walked nodes is met from both ends and kept
    /// once.
    fn sort(
        &mut self,
        edge: Edge,
        incoming: bool,
        walk: &Walk,
        seen: &mut HashSet<(NodeId, NodeId, String)>,
    ) {
        let (inner, other) = if incoming {
            (&edge.to, &edge.from)
        } else {
            (&edge.from, &edge.to)
        };
        if walk.owner.contains_key(other) {
            let key = (edge.from.clone(), edge.to.clone(), edge.label().to_owned());
            if seen.insert(key) {
                self.inside.push(edge);
            }
        } else {
            let (inner, other) = (inner.clone(), other.clone());
            self.far.push((inner, other, edge));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, EdgeFamily, HashHex, Locator, NodeCore,
        NodeIdBuilder, SnapshotWindow,
    };
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/board-fixture", "main").unwrap()
    }

    fn scope() -> Scope {
        Scope::Artifact(artifact())
    }

    fn at() -> Snapshot {
        Snapshot::committed(1).unwrap()
    }

    fn id(segment: &str) -> NodeId {
        NodeIdBuilder::new(&artifact()).segment(segment).build()
    }

    fn locator(file_path: &str) -> Locator {
        Locator {
            file_path: file_path.into(),
            start_byte: 0,
            end_byte: 1,
            start_line: 1,
            start_col: 0,
            end_line: 1,
            end_col: 1,
            region_hash: HashHex::parse("ef46db3751d8e999").unwrap(),
            file_raw_hash: HashHex::parse("ea797be75ac87c05").unwrap(),
            file_norm_hash: HashHex::parse("eff696b098387009").unwrap(),
        }
    }

    fn node(segment: &str, kind: &str, file: Option<&str>) -> Node {
        Node {
            core: NodeCore {
                id: id(segment),
                scope: scope(),
                kind: kind.into(),
                name: segment.into(),
                locator: file.map(locator),
                ..Default::default()
            },
            version: SnapshotWindow::open(at()),
            enrichment: None,
            position: None,
        }
    }

    fn edge(from: &str, to: &str, family: EdgeFamily, verb: Option<&str>) -> Edge {
        Edge {
            from: id(from),
            to: id(to),
            edge_family: family,
            relation_kind: verb.map(Into::into),
            scope: scope(),
            algo_provenance: "board-fixture@0".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(at()),
        }
    }

    fn contains(parent: &str, child: &str) -> Edge {
        edge(parent, child, EdgeFamily::Contains, None)
    }

    fn uses(from: &str, to: &str, verb: &str) -> Edge {
        edge(from, to, EdgeFamily::DependsOn, Some(verb))
    }

    async fn store(nodes: Vec<Node>, edges: Vec<Edge>) -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: scope(),
                evict_file_paths: Vec::new(),
                nodes,
                edges,
            })
            .await
            .expect("apply");
        storage
    }

    /// root holds packages a, b and c; each package holds files, each file
    /// a function. b's function calls a's first function and imports a's
    /// second file; a's second function calls c's function and a's first.
    fn three_packages() -> (Vec<Node>, Vec<Edge>) {
        let mut nodes = vec![node("root", "container.artifact", None)];
        let mut edges = Vec::new();
        for (package, files) in [
            ("a", &["a/one.rs", "a/two.rs"][..]),
            ("b", &["b/one.rs"]),
            ("c", &["c/one.rs"]),
        ] {
            nodes.push(node(package, "container.package", None));
            edges.push(contains("root", package));
            for file in files {
                let function = format!("{file}/run");
                nodes.push(node(file, "file.Source", Some(file)));
                nodes.push(node(&function, "code.Function", Some(file)));
                edges.push(contains(package, file));
                edges.push(contains(file, &function));
            }
        }
        edges.push(uses("b/one.rs/run", "a/one.rs/run", "calls"));
        edges.push(uses("b/one.rs/run", "a/two.rs", "imports"));
        edges.push(uses("a/two.rs/run", "c/one.rs/run", "calls"));
        edges.push(uses("a/two.rs/run", "a/one.rs/run", "calls"));
        (nodes, edges)
    }

    fn wide() -> BoardBounds {
        BoardBounds {
            max_descendants: NonZeroU32::new(1_000).unwrap(),
            max_edges: NonZeroU32::new(1_000).unwrap(),
            max_related: NonZeroU32::new(1_000).unwrap(),
            max_per_column: NonZeroU32::new(100).unwrap(),
        }
    }

    fn names(items: &[BoardItem]) -> Vec<(&str, usize)> {
        items.iter().map(|i| (i.name.as_str(), i.edges)).collect()
    }

    fn lines(board: &Board, nodes: &[Node]) -> Vec<(String, String, Vec<String>, usize)> {
        let name = |id: &NodeId| {
            let node = nodes
                .iter()
                .find(|n| &n.core.id == id)
                .expect("a fixture node");
            node.core.name.to_string()
        };
        board
            .edges
            .iter()
            .map(|e| (name(&e.from), name(&e.to), e.labels.clone(), e.count))
            .collect()
    }

    /// Uses from inside the package are credited to the file they sit under,
    /// and the far end is rolled up to a package, the board's own level.
    #[tokio::test]
    async fn uses_roll_up_to_the_boards_level_and_credit_the_child_they_sit_under() {
        let (nodes, edges) = three_packages();
        let storage = store(nodes.clone(), edges).await;
        let board = board(&storage, &scope(), at(), &id("a"), &wide())
            .await
            .expect("board")
            .expect("a is present");

        assert_eq!(board.focus.name, "a");
        assert_eq!(names(&board.breadcrumb), vec![("root", 0)]);
        assert_eq!(names(&board.used_by), vec![("b", 2)]);
        assert_eq!(names(&board.uses), vec![("c", 1)]);
        assert_eq!(
            names(&board.contents),
            vec![("a/one.rs", 2), ("a/two.rs", 3)]
        );
        assert!(board.chips.is_empty());
        assert_eq!(
            lines(&board, &nodes),
            vec![
                (
                    "a/two.rs".into(),
                    "a/one.rs".into(),
                    vec!["calls".into()],
                    1
                ),
                ("a/two.rs".into(), "c".into(), vec!["calls".into()], 1),
                ("b".into(), "a/one.rs".into(), vec!["calls".into()], 1),
                ("b".into(), "a/two.rs".into(), vec!["imports".into()], 1),
            ]
        );
        assert!(
            board.edges.iter().all(|e| !e.wait),
            "no code edge is a wait"
        );
        assert_eq!(board.left_out, LeftOut::default());
    }

    /// One level down, a sibling file and a file of another package are both
    /// rolled up to files.
    #[tokio::test]
    async fn a_file_board_rolls_far_ends_up_to_files() {
        let (nodes, edges) = three_packages();
        let storage = store(nodes, edges).await;
        let board = board(&storage, &scope(), at(), &id("a/one.rs"), &wide())
            .await
            .expect("board")
            .expect("present");

        assert_eq!(names(&board.breadcrumb), vec![("root", 0), ("a", 0)]);
        assert_eq!(
            names(&board.used_by),
            vec![("a/two.rs", 1), ("b/one.rs", 1)]
        );
        assert!(board.uses.is_empty());
        assert_eq!(names(&board.contents), vec![("a/one.rs/run", 2)]);
    }

    /// A package of 25 files in one folder and one beside it: the 25 are one
    /// chip, the one stays a card.
    #[tokio::test]
    async fn a_folder_above_24_files_is_a_chip_not_25_cards() {
        let mut nodes = vec![node("a", "container.package", None)];
        let mut edges = Vec::new();
        for n in 0..25 {
            let file = format!("a/many/f{n:02}.rs");
            nodes.push(node(&file, "file.Source", Some(&file)));
            edges.push(contains("a", &file));
        }
        nodes.push(node("a/lib.rs", "file.Source", Some("a/lib.rs")));
        edges.push(contains("a", "a/lib.rs"));
        let storage = store(nodes, edges).await;
        let board = board(&storage, &scope(), at(), &id("a"), &wide())
            .await
            .expect("board")
            .expect("present");

        assert_eq!(names(&board.contents), vec![("a/lib.rs", 0)]);
        assert_eq!(board.chips.len(), 1);
        assert_eq!(board.chips[0].folder, "a/many");
        assert_eq!(board.chips[0].files, 25);
        assert_eq!(board.left_out.contents, 0, "a chip is no card past the cap");
    }

    /// Each bound that cuts is counted, never silent.
    #[tokio::test]
    async fn every_cut_is_counted_in_left_out() {
        let (nodes, edges) = three_packages();
        let storage = store(nodes, edges).await;

        let one_column = BoardBounds {
            max_per_column: NonZeroU32::new(1).unwrap(),
            ..wide()
        };
        let cut = board(&storage, &scope(), at(), &id("a/one.rs"), &one_column)
            .await
            .expect("board")
            .expect("present");
        assert_eq!(cut.used_by.len(), 1);
        assert_eq!(cut.left_out.used_by, 1);

        let one_descendant = BoardBounds {
            max_descendants: NonZeroU32::new(1).unwrap(),
            ..wide()
        };
        let cut = board(&storage, &scope(), at(), &id("a"), &one_descendant)
            .await
            .expect("board")
            .expect("present");
        assert!(cut.left_out.descendants_unread);
        assert_eq!(cut.contents_level, ContentsLevel::Folders);
        assert_eq!(cut.chips.len(), 1, "the one child read sits in folder a");
        assert_eq!(cut.chips[0].members, vec![id("a/one.rs")]);

        let one_edge = BoardBounds {
            max_edges: NonZeroU32::new(1).unwrap(),
            ..wide()
        };
        let cut = board(&storage, &scope(), at(), &id("a"), &one_edge)
            .await
            .expect("board")
            .expect("present");
        assert!(cut.left_out.uses_unread || cut.left_out.used_by_unread);
    }

    /// Every file hangs from the root, as in a Rust artifact. A board of the
    /// root is handed at most one row past each bound, says the read stopped,
    /// and offers the folders of the children it read. The spy counts the rows
    /// handed to the board, not the rows the store fetched.
    #[tokio::test]
    async fn a_root_of_2000_files_is_handed_at_most_one_row_past_each_bound() {
        let mut nodes = vec![node("root", "container.artifact", None)];
        let mut edges = Vec::new();
        for n in 0..2_000 {
            let file = format!("src/f{n:04}.rs");
            nodes.push(node(&file, "file.Source", Some(&file)));
            edges.push(contains("root", &file));
            if n > 0 {
                edges.push(uses(&file, &format!("src/f{:04}.rs", n - 1), "imports"));
                edges.push(uses(&file, &format!("src/f{:04}.rs", n - 1), "cites"));
            }
        }
        let spy = RowSpy {
            inner: store(nodes, edges).await,
            node_rows: AtomicUsize::new(0),
            edge_rows: AtomicUsize::new(0),
        };
        let (walk, uses_rows, related_rows) = (100, 50, 20);
        let bounds = BoardBounds {
            max_descendants: NonZeroU32::new(walk).unwrap(),
            max_edges: NonZeroU32::new(uses_rows).unwrap(),
            max_related: NonZeroU32::new(related_rows).unwrap(),
            max_per_column: NonZeroU32::new(10).unwrap(),
        };
        let board = board(&spy, &scope(), at(), &id("root"), &bounds)
            .await
            .expect("board")
            .expect("present");

        let far_ends = (uses_rows + related_rows) as usize;
        let edge_rows = spy.edge_rows.load(Ordering::SeqCst);
        // The walk, both edge reads, one row past each of the five reads that
        // stop (the walk, and each direction of both edge reads), and one
        // parent row per far end climbed.
        let edge_bound = (walk + uses_rows + related_rows) as usize + 5 + far_ends;
        assert!(
            edge_rows <= edge_bound,
            "{edge_rows} edge rows read, bound {edge_bound}"
        );
        let node_rows = spy.node_rows.load(Ordering::SeqCst);
        let node_bound = 1 + walk as usize + 2 * far_ends;
        assert!(
            node_rows <= node_bound,
            "{node_rows} node rows read, bound {node_bound}"
        );

        assert!(board.left_out.descendants_unread);
        assert_eq!(board.contents_level, ContentsLevel::Folders);
        assert_eq!(board.chips.len(), 1, "the one folder of the files read");
        assert_eq!(board.chips[0].folder, "src");
        assert_eq!(board.chips[0].files, walk as usize, "a lower bound");
        assert!(board.contents.is_empty());
    }

    /// A node that uses many others still reads its users: each direction
    /// gets half the budget.
    #[tokio::test]
    async fn the_edge_budget_is_shared_between_the_two_directions() {
        let mut nodes = vec![node("busy", "code.Function", None)];
        let mut edges = Vec::new();
        for n in 0..10 {
            let callee = format!("callee{n}");
            nodes.push(node(&callee, "code.Function", None));
            edges.push(uses("busy", &callee, "calls"));
        }
        for n in 0..3 {
            let caller = format!("caller{n}");
            nodes.push(node(&caller, "code.Function", None));
            edges.push(uses(&caller, "busy", "calls"));
        }
        let storage = store(nodes, edges).await;
        let budget = |max_edges: u32| BoardBounds {
            max_edges: NonZeroU32::new(max_edges).unwrap(),
            ..wide()
        };

        let half = board(&storage, &scope(), at(), &id("busy"), &budget(4))
            .await
            .expect("board")
            .expect("present");
        assert_eq!((half.uses.len(), half.used_by.len()), (2, 2));
        assert!(half.left_out.uses_unread && half.left_out.used_by_unread);

        // The three users leave five of the eight unused: they go to the uses.
        let shared = board(&storage, &scope(), at(), &id("busy"), &budget(8))
            .await
            .expect("board")
            .expect("present");
        assert_eq!((shared.uses.len(), shared.used_by.len()), (5, 3));
        assert!(shared.left_out.uses_unread);
        assert!(!shared.left_out.used_by_unread);

        let whole = board(&storage, &scope(), at(), &id("busy"), &budget(14))
            .await
            .expect("board")
            .expect("present");
        assert_eq!((whole.uses.len(), whole.used_by.len()), (10, 3));
        assert!(!whole.left_out.uses_unread && !whole.left_out.used_by_unread);
    }

    /// A use of an ancestor of the focus is drawn to the breadcrumb and
    /// counted there, not shown again in a column.
    #[tokio::test]
    async fn an_ancestor_is_drawn_in_the_breadcrumb_not_shown_twice() {
        let (nodes, mut edges) = three_packages();
        edges.push(uses("a/one.rs/run", "root", "references"));
        let storage = store(nodes.clone(), edges).await;
        let board = board(&storage, &scope(), at(), &id("a"), &wide())
            .await
            .expect("board")
            .expect("present");
        assert_eq!(names(&board.uses), vec![("c", 1)]);
        assert_eq!(names(&board.breadcrumb), vec![("root", 1)]);
        assert!(
            lines(&board, &nodes).contains(&(
                "a/one.rs".into(),
                "root".into(),
                vec!["references".into()],
                1
            )),
            "{:?}",
            board.edges
        );
    }

    /// Each label that is no use is shown apart, with its verb and the
    /// direction it is stored in; none fills a use column.
    #[tokio::test]
    async fn a_label_that_is_no_use_is_shown_apart_with_its_direction() {
        let (mut nodes, mut edges) = three_packages();
        nodes.push(node("b/marker", "marker.EarlyReturn", Some("b/one.rs")));
        edges.push(contains("b/one.rs", "b/marker"));
        edges.push(uses("b/marker", "a/one.rs/run", ANNOTATES_VERB));
        edges.push(uses("a/one.rs/run", "c/one.rs/run", "cites"));
        edges.push(uses("a/one.rs/run", "b/one.rs/run", "renamed-to"));
        edges.push(uses("c/one.rs/run", "a/one.rs/run", "analogous-to"));
        edges.push(uses("a/one.rs/run", "a/two.rs/run", "cites"));
        edges.push(uses("a/one.rs/run", "b/one.rs/run", LINKS_TO_VERB));
        let storage = store(nodes.clone(), edges).await;
        let board = board(&storage, &scope(), at(), &id("a"), &wide())
            .await
            .expect("board")
            .expect("present");

        assert_eq!(
            names(&board.used_by),
            vec![("b", 2)],
            "the calls and the import"
        );
        assert_eq!(names(&board.uses), vec![("c", 1)], "the call only");
        let related: Vec<(&str, &str, bool, usize)> = board
            .related
            .iter()
            .map(|r| {
                (
                    r.item.name.as_str(),
                    r.label.as_str(),
                    r.outgoing,
                    r.item.edges,
                )
            })
            .collect();
        assert_eq!(
            related,
            vec![
                ("b", "annotates", false, 1),
                ("b", "links-to", true, 1),
                ("b", "renamed-to", true, 1),
                ("c", "analogous-to", false, 1),
                ("c", "cites", true, 1),
            ]
        );
        let related_lines: Vec<_> = board.edges.iter().filter(|e| e.related).collect();
        assert!(
            related_lines.iter().any(|e| e.from == id("a/one.rs")
                && e.to == id("a/two.rs")
                && e.labels == ["cites"]),
            "a relation inside the node is a line between its children: {related_lines:?}"
        );
        assert!(
            board.edges.iter().filter(|e| !e.related).all(|e| e
                .labels
                .iter()
                .all(|l| BOARD_USE_VERBS.contains(&l.as_str()))),
            "no use line carries a relation"
        );
    }

    /// Every label the shipped edge weights name is containment, a use or a
    /// relation, and no label is in two of those. It compares the lists with
    /// the weights file only, not with every label shipped code writes.
    #[test]
    fn every_label_the_shipped_weights_name_is_containment_a_use_or_a_relation() {
        use crate::analytics::EdgeKindWeights;
        let weights = EdgeKindWeights::shipped().expect("the shipped weights");
        let shipped: BTreeSet<&str> = weights.as_map().keys().map(String::as_str).collect();
        let mut classified: BTreeSet<&str> = BTreeSet::from([CONTAINS]);
        classified.extend(BOARD_USE_VERBS);
        classified.extend(RELATED_LABELS);
        assert_eq!(
            classified.len(),
            1 + BOARD_USE_VERBS.len() + RELATED_LABELS.len(),
            "a label is in two lists"
        );
        let unread: Vec<&&str> = shipped.difference(&classified).collect();
        assert!(unread.is_empty(), "labels no list reads: {unread:?}");
    }

    /// The board's use labels are the summary's, and `depends_on`.
    #[test]
    fn the_boards_use_labels_are_the_dependency_verbs_and_depends_on() {
        assert_eq!(BOARD_USE_VERBS[..DEPENDENCY_VERBS.len()], DEPENDENCY_VERBS);
        assert_eq!(BOARD_USE_VERBS[DEPENDENCY_VERBS.len()], "depends_on");
    }

    /// A use into another artifact, and a concept relation into the corpus,
    /// are external, shown by their whole id, and never missing.
    #[tokio::test]
    async fn an_edge_into_another_scope_is_external_and_never_missing() {
        let (nodes, mut edges) = three_packages();
        let other = ArtifactRef::new("github.com/other/lib", "main").unwrap();
        let mut call = uses("a/one.rs/run", "a/one.rs/run", "calls");
        call.to = NodeIdBuilder::new(&other).segment("src/lib.rs/run").build();
        let mut expresses = uses("a/one.rs/run", "a/one.rs/run", "expresses");
        expresses.to = NodeIdBuilder::new(&corpus_concept_namespace())
            .segment("sense")
            .build();
        edges.extend([call, expresses]);
        let storage = store(nodes, edges).await;
        let board = board(&storage, &scope(), at(), &id("a"), &wide())
            .await
            .expect("board")
            .expect("present");

        assert_eq!(board.left_out.missing, 0);
        let external: Vec<(&str, bool)> = board
            .uses
            .iter()
            .map(|i| (i.name.as_str(), i.external))
            .collect();
        assert_eq!(
            external,
            vec![
                ("c", false),
                ("github.com/other/lib@main/src/lib.rs/run", true)
            ]
        );
        assert_eq!(board.related.len(), 1);
        assert_eq!(board.related[0].label, "expresses");
        assert!(board.related[0].item.external);
        assert_eq!(board.related[0].item.name, "__corpus__@concepts/sense");
    }

    /// In a lock file's graph, a package's `depends_on` is the dependency
    /// itself: what depends on the package is on the left, what it depends on
    /// on the right.
    #[tokio::test]
    async fn a_lock_file_packages_depends_on_fills_the_use_columns() {
        let mut nodes = vec![node("lock", "build.Lockfile.Cargo", None)];
        let mut edges = Vec::new();
        for package in ["app", "serde", "itoa"] {
            nodes.push(node(package, "deps.Package.cargo", None));
            edges.push(contains("lock", package));
        }
        edges.push(uses("app", "serde", "depends_on"));
        edges.push(uses("serde", "itoa", "depends_on"));
        let storage = store(nodes, edges).await;
        let board = board(&storage, &scope(), at(), &id("serde"), &wide())
            .await
            .expect("board")
            .expect("present");
        assert_eq!(names(&board.used_by), vec![("app", 1)]);
        assert_eq!(names(&board.uses), vec![("itoa", 1)]);
        assert!(board.related.is_empty(), "{:?}", board.related);
    }

    /// A read that ends exactly at its bound is whole: a focus with exactly
    /// `max_descendants` children shows them as children, a walk that fits its
    /// bound leaves nothing unread, and an edge budget that fits every edge
    /// leaves no column a lower bound.
    #[tokio::test]
    async fn a_read_that_ends_exactly_at_its_bound_is_whole() {
        let (nodes, edges) = three_packages();
        let storage = store(nodes, edges).await;
        let walk = |max: u32| BoardBounds {
            max_descendants: NonZeroU32::new(max).unwrap(),
            ..wide()
        };
        let two = board(&storage, &scope(), at(), &id("a"), &walk(2))
            .await
            .expect("board")
            .expect("present");
        assert_eq!(two.contents_level, ContentsLevel::Children);
        let shown: Vec<&str> = two.contents.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(shown, ["a/one.rs", "a/two.rs"]);
        assert!(
            two.left_out.descendants_unread,
            "their functions are unread"
        );

        let four = board(&storage, &scope(), at(), &id("a"), &walk(4))
            .await
            .expect("board")
            .expect("present");
        assert!(!four.left_out.descendants_unread, "{:?}", four.left_out);

        let mut nodes = vec![node("busy", "code.Function", None)];
        let mut edges = Vec::new();
        for n in 0..10 {
            let callee = format!("callee{n}");
            nodes.push(node(&callee, "code.Function", None));
            edges.push(uses("busy", &callee, "calls"));
        }
        for n in 0..3 {
            let caller = format!("caller{n}");
            nodes.push(node(&caller, "code.Function", None));
            edges.push(uses(&caller, "busy", "calls"));
        }
        let storage = store(nodes, edges).await;
        let exact = BoardBounds {
            max_edges: NonZeroU32::new(13).unwrap(),
            ..wide()
        };
        let busy = board(&storage, &scope(), at(), &id("busy"), &exact)
            .await
            .expect("board")
            .expect("present");
        assert_eq!((busy.uses.len(), busy.used_by.len()), (10, 3));
        assert!(
            !busy.left_out.uses_unread && !busy.left_out.used_by_unread,
            "{:?}",
            busy.left_out
        );
    }

    /// An external far end shows its whole id: no row the board reads names
    /// its scope, so none is guessed from the id's text, which a branch that
    /// holds `/` would cut in the wrong place.
    #[tokio::test]
    async fn an_external_far_end_keeps_its_whole_id_and_no_guessed_scope() {
        let (nodes, mut edges) = three_packages();
        let other = ArtifactRef::new("github.com/other/lib", "feature/x").unwrap();
        let far = NodeIdBuilder::new(&other).segment("src/lib.rs/run").build();
        let mut call = uses("a/one.rs/run", "a/one.rs/run", "calls");
        call.to = far.clone();
        edges.push(call);
        let storage = store(nodes, edges).await;
        let board = board(&storage, &scope(), at(), &id("a"), &wide())
            .await
            .expect("board")
            .expect("present");
        let item = board
            .uses
            .iter()
            .find(|i| i.id == far)
            .expect("the external item");
        assert_eq!(item.name, far.as_str());
        assert!(item.external);
    }

    /// A `contains` child with no row at the pin is no item, and it is counted.
    #[tokio::test]
    async fn a_child_with_no_row_is_counted_not_dropped() {
        let (nodes, mut edges) = three_packages();
        edges.push(contains("a", "a/gone.rs"));
        let storage = store(nodes, edges).await;
        let board = board(&storage, &scope(), at(), &id("a"), &wide())
            .await
            .expect("board")
            .expect("present");
        assert_eq!(
            names(&board.contents),
            vec![("a/one.rs", 2), ("a/two.rs", 3)]
        );
        assert_eq!(board.left_out.contents_missing, 1, "{:?}", board.left_out);
    }

    #[tokio::test]
    async fn an_absent_focus_is_no_board() {
        let (nodes, edges) = three_packages();
        let storage = store(nodes, edges).await;
        let none = board(&storage, &scope(), at(), &id("gone"), &wide())
            .await
            .expect("board");
        assert!(none.is_none());
    }

    /// Counts the rows each read returns, over the real store.
    struct RowSpy {
        inner: SqliteStorage,
        node_rows: AtomicUsize,
        edge_rows: AtomicUsize,
    }

    impl BoardReads for RowSpy {
        fn rows_at(
            &self,
            scope: &Scope,
            ids: &[NodeId],
            at: Snapshot,
        ) -> BoxStream<'_, Result<Node, StorageError>> {
            Box::pin(
                Storage::nodes_by_ids_at(&self.inner, scope, ids, at).inspect(|_| {
                    self.node_rows.fetch_add(1, Ordering::SeqCst);
                }),
            )
        }

        fn incident_at(
            &self,
            scope: &Scope,
            ids: &[NodeId],
            incoming: bool,
            kinds: &[String],
            at: Snapshot,
        ) -> BoxStream<'_, Result<Edge, StorageError>> {
            Box::pin(
                Storage::edges_by_ids_at(&self.inner, scope, ids, incoming, kinds, at).inspect(
                    |_| {
                        self.edge_rows.fetch_add(1, Ordering::SeqCst);
                    },
                ),
            )
        }
    }

    /// The board of a small package beside a large one reads the rows around
    /// the small one only: the large one's 2000 files and 2000 uses are never
    /// read.
    #[tokio::test]
    async fn a_board_reads_only_the_rows_around_its_node() {
        let (mut nodes, mut edges) = three_packages();
        nodes.push(node("z", "container.package", None));
        edges.push(contains("root", "z"));
        for n in 0..2_000 {
            let file = format!("z/f{n:04}.rs");
            nodes.push(node(&file, "file.Source", Some(&file)));
            edges.push(contains("z", &file));
            if n > 0 {
                edges.push(uses(&file, &format!("z/f{:04}.rs", n - 1), "imports"));
            }
        }
        let spy = RowSpy {
            inner: store(nodes, edges).await,
            node_rows: AtomicUsize::new(0),
            edge_rows: AtomicUsize::new(0),
        };
        let board = board(&spy, &scope(), at(), &id("a"), &wide())
            .await
            .expect("board")
            .expect("present");
        assert_eq!(names(&board.used_by), vec![("b", 2)]);
        let (node_rows, edge_rows) = (
            spy.node_rows.load(Ordering::SeqCst),
            spy.edge_rows.load(Ordering::SeqCst),
        );
        assert!(node_rows < 20, "{node_rows} node rows read");
        assert!(edge_rows < 40, "{edge_rows} edge rows read");
    }
}
