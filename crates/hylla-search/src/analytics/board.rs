//! [`board`]: one drill-down board for a code node, read in bounded steps.
//!
//! A board shows a node in three columns: what uses it on the left, what it
//! holds in the middle, what it uses on the right. What a node holds is the
//! `contains` tree. Every other edge is a use, read in the edge's own
//! direction: `from` uses `to`. A use by anything inside the node counts as
//! the node's, credited to the child it sits under. The node at the far end is
//! rolled up to the board's own level: its ancestor that sits as deep in the
//! `contains` tree as the board's node, or the far node itself when it sits
//! no deeper.
//!
//! Every read names its ids: the rows, or the incident edges, of a list of ids
//! at one pin. [`BoardReads`] is the whole port, so a board cannot drain a
//! scope. Each bound that cuts the answer is counted in [`LeftOut`]; a caller
//! that wants the rest raises that bound, or opens a child as its own board.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::NonZeroU32;

use futures::StreamExt;
use futures::stream::BoxStream;
use hylla_model::{Edge, Node, NodeId, Scope, Snapshot};
use hylla_storage::{Storage, StorageError};

use crate::SearchError;
use crate::analytics::folders::{FilePlace, FolderChip, chips};

/// The label of a containment edge.
const CONTAINS: &str = "contains";

/// A `contains` chain longer than this is treated as a cycle and cut there.
const MAX_CHAIN: usize = 256;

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
/// never implicitly unbounded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardBounds {
    /// Nodes under the board's node walked to credit their uses, the node's
    /// own children included.
    pub max_descendants: NonZeroU32,
    /// Use edges read, into and out of the walked nodes together.
    pub max_edges: NonZeroU32,
    /// Items each column shows.
    pub max_per_column: NonZeroU32,
}

/// One node on a board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardItem {
    /// The node.
    pub id: NodeId,
    /// Structural kind, from the node's row at the pin.
    pub kind: String,
    /// Display name, from the node's row at the pin.
    pub name: String,
    /// Use edges rolled into this item. Zero on the breadcrumb and the focus.
    pub edges: usize,
}

/// The uses between two items, rolled into one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardEdge {
    /// The item that uses.
    pub from: NodeId,
    /// The item used.
    pub to: NodeId,
    /// The edge labels rolled into this line, sorted.
    pub labels: Vec<String>,
    /// How many edges rolled into this line.
    pub count: usize,
    /// Whether the line is a wait, drawn in its own style and never deciding a
    /// column. No code edge is a wait.
    pub wait: bool,
}

/// What the bounds cut. All zero and `false` means the board is complete.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LeftOut {
    /// Nodes under the board's node that `max_descendants` kept out of the
    /// walk, so their uses are not counted. A lower bound: what lies below a
    /// node left out is unread.
    pub descendants: usize,
    /// The use edge read stopped at `max_edges`, so the counts are lower bounds.
    pub edges_unread: bool,
    /// Items past `max_per_column` in the left column.
    pub used_by: usize,
    /// Items past `max_per_column` in the middle column; a chip counts as none.
    pub contents: usize,
    /// Items past `max_per_column` in the right column.
    pub uses: usize,
    /// Use edges whose far end is absent at the pin, so they count nowhere.
    pub missing: usize,
}

/// One board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    /// The board's node.
    pub focus: BoardItem,
    /// The nodes that hold the focus, the tree's root first and the focus's
    /// parent last.
    pub breadcrumb: Vec<BoardItem>,
    /// Left column: the items that use the focus, most edges first.
    pub used_by: Vec<BoardItem>,
    /// Middle column: the focus's children that sit in no chip, in id order.
    pub contents: Vec<BoardItem>,
    /// Right column: the items the focus uses, most edges first.
    pub uses: Vec<BoardItem>,
    /// The folders among the children that hold so many files they show as
    /// one chip each.
    pub chips: Vec<FolderChip>,
    /// The uses between shown items and chip members, rolled per pair.
    pub edges: Vec<BoardEdge>,
    /// What the bounds cut.
    pub left_out: LeftOut,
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
    let depth = breadcrumb_ids.len();

    let walk = Walk::down(reads, scope, at, focus, bounds).await?;
    let uses = Uses::read(reads, scope, at, &walk, bounds).await?;

    // Roll each far end up to the board's level.
    let far: Vec<NodeId> = uses
        .far
        .iter()
        .map(|(_, far, _)| far.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    tree.climb(reads, scope, at, far.clone()).await?;
    let mut rolled: HashMap<NodeId, Option<NodeId>> = HashMap::new();
    let mut unwalked = HashSet::new();
    for id in &far {
        let chain = tree.chain(id);
        if chain.contains(focus) {
            unwalked.insert(id.clone());
            rolled.insert(id.clone(), None);
            continue;
        }
        let item = chain
            .get(depth)
            .filter(|_| chain.len() > depth + 1)
            .unwrap_or(id)
            .clone();
        rolled.insert(id.clone(), Some(item));
    }

    let mut wanted: BTreeSet<NodeId> = breadcrumb_ids.iter().cloned().collect();
    wanted.extend(walk.children.iter().cloned());
    wanted.extend(far.iter().cloned());
    wanted.extend(rolled.values().flatten().cloned());
    let wanted: Vec<NodeId> = wanted.into_iter().collect();
    let found = rows(reads, scope, at, &wanted).await?;

    let mut left_out = LeftOut {
        descendants: walk.cut.len() + unwalked.iter().filter(|id| !walk.cut.contains(*id)).count(),
        edges_unread: uses.unread,
        ..LeftOut::default()
    };

    let mut used_by: HashMap<NodeId, usize> = HashMap::new();
    let mut using: HashMap<NodeId, usize> = HashMap::new();
    let mut credited: HashMap<NodeId, usize> = HashMap::new();
    let mut lines: BTreeMap<(NodeId, NodeId), (BTreeSet<String>, usize)> = BTreeMap::new();
    for (inner, far_id, edge) in &uses.far {
        let Some(item) = rolled.get(far_id).cloned().flatten() else {
            continue;
        };
        if !found.contains_key(far_id) || !found.contains_key(&item) {
            left_out.missing += 1;
            continue;
        }
        let owner = walk.owner[inner].clone();
        *credited.entry(owner.clone()).or_default() += 1;
        let key = if edge.from == *far_id {
            *used_by.entry(item.clone()).or_default() += 1;
            (item, owner)
        } else {
            *using.entry(item.clone()).or_default() += 1;
            (owner, item)
        };
        let line = lines.entry(key).or_default();
        line.0.insert(edge.label().to_owned());
        line.1 += 1;
    }
    for edge in &uses.inside {
        let (from, to) = (walk.owner[&edge.from].clone(), walk.owner[&edge.to].clone());
        if from == to {
            continue;
        }
        *credited.entry(from.clone()).or_default() += 1;
        *credited.entry(to.clone()).or_default() += 1;
        let line = lines.entry((from, to)).or_default();
        line.0.insert(edge.label().to_owned());
        line.1 += 1;
    }

    let cap = bounds.max_per_column.get() as usize;
    let item = |id: &NodeId, edges: usize| {
        found.get(id).map(|row| BoardItem {
            id: id.clone(),
            kind: row.core.kind.to_string(),
            name: row.core.name.to_string(),
            edges,
        })
    };
    let column = |counts: HashMap<NodeId, usize>, cut: &mut usize| {
        let mut items: Vec<BoardItem> = counts.iter().filter_map(|(id, n)| item(id, *n)).collect();
        items.sort_by(|a, b| {
            b.edges
                .cmp(&a.edges)
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });
        *cut = items.len().saturating_sub(cap);
        items.truncate(cap);
        items
    };
    let used_by = column(used_by, &mut left_out.used_by);
    let uses_column = column(using, &mut left_out.uses);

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
    let chips = chips(&places);
    let chipped: HashSet<&NodeId> = chips.iter().flat_map(|chip| chip.members.iter()).collect();
    let mut contents: Vec<BoardItem> = walk
        .children
        .iter()
        .filter(|id| !chipped.contains(id))
        .filter_map(|id| item(id, credited.get(id).copied().unwrap_or(0)))
        .collect();
    left_out.contents = contents.len().saturating_sub(cap);
    contents.truncate(cap);

    let mut shown: HashSet<&NodeId> = HashSet::from([focus]);
    shown.extend(chipped.iter().copied());
    shown.extend(contents.iter().map(|i| &i.id));
    shown.extend(used_by.iter().map(|i| &i.id));
    shown.extend(uses_column.iter().map(|i| &i.id));
    let edges = lines
        .into_iter()
        .filter(|((from, to), _)| shown.contains(from) && shown.contains(to))
        .map(|((from, to), (labels, count))| BoardEdge {
            from,
            to,
            labels: labels.into_iter().collect(),
            count,
            wait: false,
        })
        .collect();

    Ok(Some(Board {
        focus: BoardItem {
            id: focus.clone(),
            kind: focus_row.core.kind.to_string(),
            name: focus_row.core.name.to_string(),
            edges: 0,
        },
        breadcrumb: breadcrumb_ids.iter().filter_map(|id| item(id, 0)).collect(),
        used_by,
        contents,
        uses: uses_column,
        chips,
        edges,
        left_out,
    }))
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
    /// Nodes `max_descendants` kept out.
    cut: HashSet<NodeId>,
}

impl Walk {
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
            cut: HashSet::new(),
        };
        let mut frontier = vec![focus.clone()];
        while !frontier.is_empty() {
            let mut next = Vec::new();
            let mut stream = reads.incident_at(scope, &frontier, false, &[CONTAINS.to_owned()], at);
            while let Some(edge) = stream.next().await {
                let edge = edge?;
                if walk.owner.contains_key(&edge.to) {
                    continue;
                }
                if walk.owner.len() > max {
                    walk.cut.insert(edge.to);
                    continue;
                }
                let owner = if edge.from == *focus {
                    walk.children.push(edge.to.clone());
                    edge.to.clone()
                } else {
                    walk.owner[&edge.from].clone()
                };
                walk.owner.insert(edge.to.clone(), owner);
                next.push(edge.to);
            }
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

/// The use edges of the walked nodes.
struct Uses {
    /// Edges with one end walked and one not: the walked end, the far end and
    /// the edge.
    far: Vec<(NodeId, NodeId, Edge)>,
    /// Edges with both ends walked, each once.
    inside: Vec<Edge>,
    /// The read stopped at `max_edges`.
    unread: bool,
}

impl Uses {
    async fn read<R: BoardReads + ?Sized>(
        reads: &R,
        scope: &Scope,
        at: Snapshot,
        walk: &Walk,
        bounds: &BoardBounds,
    ) -> Result<Self, SearchError> {
        let max = bounds.max_edges.get() as usize;
        let ids = walk.ids();
        let mut uses = Self {
            far: Vec::new(),
            inside: Vec::new(),
            unread: false,
        };
        let mut read = 0;
        for incoming in [false, true] {
            let mut stream = reads.incident_at(scope, &ids, incoming, &[], at);
            while let Some(edge) = stream.next().await {
                let edge = edge?;
                if edge.label() == CONTAINS {
                    continue;
                }
                let (inner, other) = if incoming {
                    (&edge.to, &edge.from)
                } else {
                    (&edge.from, &edge.to)
                };
                let other_walked = walk.owner.contains_key(other);
                // An edge between two walked nodes was met on the way out.
                if incoming && other_walked {
                    continue;
                }
                if read >= max {
                    uses.unread = true;
                    break;
                }
                read += 1;
                if other_walked {
                    uses.inside.push(edge);
                } else {
                    let (inner, other) = (inner.clone(), other.clone());
                    uses.far.push((inner, other, edge));
                }
            }
            if uses.unread {
                break;
            }
        }
        Ok(uses)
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
        assert_eq!(names(&cut.contents), vec![("a/one.rs", 0)]);
        assert_eq!(
            cut.left_out.descendants, 2,
            "a/two.rs and a/one.rs/run were kept out"
        );

        let one_edge = BoardBounds {
            max_edges: NonZeroU32::new(1).unwrap(),
            ..wide()
        };
        let cut = board(&storage, &scope(), at(), &id("a"), &one_edge)
            .await
            .expect("board")
            .expect("present");
        assert!(cut.left_out.edges_unread);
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
