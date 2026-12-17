//! [`graph_step()`]: one typed hop up or down from a set of nodes, paged.
//!
//! A person who checks ingest by hand clicks a node, then steps up to what
//! holds it and what depends on it, or down to what it holds and what it
//! depends on. Each step is one call here, so the answer never depends on what
//! a client has already loaded.
//!
//! Up reads the edges into each start, down the edges out of it. A request
//! names one relation ([`StepRelation`]): containment, or the dependency
//! verbs of [`DEPENDENCY_VERBS`] only, so parents and dependents arrive as
//! two lists, each paged alone, and every item names the edge's family and
//! verb.
//!
//! Nothing is cut silently. A page holds at most `limit` edge rows, and
//! `truncated` with `next_cursor` says more remain. An edge whose far end has
//! no node row at the pin is named in `missing_ends`, and the package and lock
//! file nodes the default view leaves out are counted in `left_out`. The first
//! page also names each start with no row in `missing_starts`, and, for the
//! dependency relation, counts by verb in `left_out_verbs` the other
//! `depends_on` edges of the starts (`links-to`, `cites`, `renamed-to`, a
//! marker's `annotates`, and any other verb outside [`DEPENDENCY_VERBS`]).
//!
//! A cursor carries a digest of the request it was made for (the starts, the
//! direction, the relation and the package choice) and of its own position,
//! so a cursor of another request, or one changed by hand, is refused with
//! [`SearchError::InvalidStep`] before any read.
//!
//! Cost: one label read for the starts, one keyset edge page per start the
//! page reaches, at most one one-row probe per later start once the page is
//! full, and one label read for the far ends. A first dependency page adds one
//! grouped count per start. No read is a read of the scope.

use std::collections::{BTreeMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::num::NonZeroU32;

use hylla_model::{
    Cursor, DEPENDENCY_VERBS, Edge, EdgeFamily, EdgeQuery, NodeId, Scope, SnapshotPredicate,
};
use hylla_storage::Storage;
use serde::{Deserialize, Serialize};

use crate::SearchError;
use crate::analytics::endpoint::open_node_labels_by_ids;
use crate::analytics::graph_view::left_out_by_default;

/// Edge rows a page holds when the request names no limit.
pub const DEFAULT_STEP_LIMIT: u32 = 100;
/// The most edge rows a page holds; a larger request is clamped to it.
pub const MAX_STEP_LIMIT: u32 = 500;
/// The most starts one request takes; more is refused, never cut.
pub const MAX_STEP_STARTS: usize = 500;

const CURSOR_PREFIX: &str = "step:";
const CONTAINS_KINDS: [&str; 1] = ["contains"];

/// Which way the step goes from each start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepDirection {
    /// Edges into the start: what contains it, what depends on it.
    Up,
    /// Edges out of the start: what it contains, what it depends on.
    Down,
}

/// Which edges the step follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepRelation {
    /// `contains`: parents up, children down.
    Contains,
    /// Every dependency verb ([`DEPENDENCY_VERBS`]): dependents up,
    /// dependencies down.
    Depends,
}

impl StepRelation {
    /// The edge labels this relation follows, as [`EdgeQuery::kinds`] matches
    /// them: the verb of a `depends_on` edge, else the family.
    #[must_use]
    pub fn edge_kinds(self) -> &'static [&'static str] {
        match self {
            Self::Contains => &CONTAINS_KINDS,
            Self::Depends => &DEPENDENCY_VERBS,
        }
    }
}

/// What the caller asks for. An unknown key is refused naming it, so a
/// misspelt limit never reads as its default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepRequest {
    /// The nodes the step starts from, at most [`MAX_STEP_STARTS`]. A repeated
    /// start is read once.
    pub starts: Vec<NodeId>,
    /// Up or down.
    pub direction: StepDirection,
    /// Containment or dependency.
    pub relation: StepRelation,
    /// Whether package and lock file nodes are shown; the default counts them
    /// in [`GraphStep::left_out`] instead, as the default graph view does.
    #[serde(default)]
    pub include_packages: bool,
    /// Edge rows a page holds, 1 to [`MAX_STEP_LIMIT`]. Zero is refused; a
    /// larger limit is clamped to [`MAX_STEP_LIMIT`], and the answer's
    /// [`GraphStep::limit`] says the limit used.
    #[serde(default)]
    pub limit: Option<u32>,
    /// The `next_cursor` of the previous page of this same request.
    #[serde(default)]
    pub after: Option<Cursor>,
}

impl StepRequest {
    /// The page limit this request asks for, default filled and clamped into
    /// 1 to [`MAX_STEP_LIMIT`]. The step refuses a zero limit before it asks.
    #[must_use]
    pub fn limit(&self) -> NonZeroU32 {
        NonZeroU32::new(
            self.limit
                .unwrap_or(DEFAULT_STEP_LIMIT)
                .clamp(1, MAX_STEP_LIMIT),
        )
        .unwrap_or(NonZeroU32::MIN)
    }
}

/// One node the step reached, with the edge that reached it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StepItem {
    /// The start this edge belongs to.
    pub start: NodeId,
    /// The far end.
    pub id: NodeId,
    /// Structural kind, from the far end's own row at the pin.
    pub kind: String,
    /// Display name, from the far end's own row at the pin.
    pub name: String,
    /// The stored edge family.
    pub family: EdgeFamily,
    /// The dependency verb; `None` off `depends_on`.
    pub verb: Option<String>,
}

/// An edge whose far end has no node row at the pin: a link end ingest wrote
/// no node for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MissingEnd {
    /// The start this edge belongs to.
    pub start: NodeId,
    /// The far end the edge names.
    pub id: NodeId,
    /// The stored edge family.
    pub family: EdgeFamily,
    /// The dependency verb; `None` off `depends_on`.
    pub verb: Option<String>,
}

/// A `depends_on` verb the [`StepRelation::Depends`] step does not follow,
/// with the count of the starts' edges that carry it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LeftOutVerb {
    /// The verb, for example `links-to` or `cites`.
    pub verb: String,
    /// The edges of the starts, in the step's direction, that carry it.
    pub edges: u64,
}

/// One page of a step.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct GraphStep {
    /// The nodes reached, in the order storage pages the edges, start by start.
    pub items: Vec<StepItem>,
    /// Edges on this page whose far end has no node row at the pin.
    pub missing_ends: Vec<MissingEnd>,
    /// Edges on this page to a package or lock file node the request left out.
    pub left_out: usize,
    /// The `depends_on` edges of the starts that [`StepRelation::Depends`]
    /// leaves out because their verb is not in [`DEPENDENCY_VERBS`], counted
    /// by verb and sorted by it. Reported once, on the first page of a
    /// dependency step; empty on later pages and for containment.
    pub left_out_verbs: Vec<LeftOutVerb>,
    /// Starts with no node row at the pin; a step from them reads nothing.
    /// Reported once, on the first page (no `after`), and empty on every page
    /// after it.
    pub missing_starts: Vec<NodeId>,
    /// The page limit used: edge rows, items, missing ends and left-out ones
    /// together.
    pub limit: u32,
    /// Pass as `after` to read the next page; `None` on the last page.
    pub next_cursor: Option<Cursor>,
    /// More edge rows remain past this page.
    pub truncated: bool,
}

/// One step from `request.starts` within `scope` AS OF `at`: every node and
/// edge row is read at `at`. It pages and reports as [`graph_step_at_head()`]
/// does, which reads HEAD.
///
/// # Errors
/// As [`graph_step_at_head()`].
pub async fn graph_step(
    storage: &dyn Storage,
    scope: &Scope,
    at: SnapshotPredicate,
    request: &StepRequest,
) -> Result<GraphStep, SearchError> {
    step(storage, scope, Some(at), request).await
}

/// One step from `request.starts` within `scope` at HEAD: its open rows only.
///
/// # Errors
/// [`SearchError::InvalidStep`] for more than [`MAX_STEP_STARTS`] starts, a
/// zero limit, or a cursor this read did not make for this same request; any [`hylla_storage::StorageError`] from a
/// node or edge read.
pub async fn graph_step_at_head(
    storage: &dyn Storage,
    scope: &Scope,
    request: &StepRequest,
) -> Result<GraphStep, SearchError> {
    step(storage, scope, None, request).await
}

/// The step at `at`, or at HEAD when `at` is `None`.
async fn step(
    storage: &dyn Storage,
    scope: &Scope,
    at: Option<SnapshotPredicate>,
    request: &StepRequest,
) -> Result<GraphStep, SearchError> {
    let mut seen = HashSet::new();
    let starts: Vec<NodeId> = request
        .starts
        .iter()
        .filter(|start| seen.insert(*start))
        .cloned()
        .collect();
    if starts.len() > MAX_STEP_STARTS {
        return Err(SearchError::InvalidStep(format!(
            "{} starts; a step takes at most {MAX_STEP_STARTS}",
            starts.len()
        )));
    }
    if request.limit == Some(0) {
        return Err(SearchError::InvalidStep(
            "limit 0; a step reads at least 1 edge row".to_owned(),
        ));
    }
    let key = request_digest(&starts, request);
    let first_page = request.after.is_none();
    let (first, mut after) = match &request.after {
        None => (0, None),
        Some(cursor) => parse_cursor(cursor, key, starts.len())?,
    };
    let limit = request.limit();
    let kinds = request.relation.edge_kinds();
    let outgoing = request.direction == StepDirection::Down;
    let query = |start: &NodeId| EdgeQuery {
        scope: Some(scope.clone()),
        kinds: kinds.iter().map(|kind| (*kind).into()).collect(),
        from: outgoing.then(|| start.clone()),
        to: (!outgoing).then(|| start.clone()),
        snapshot: at,
        version: None,
        git: None,
    };

    let present = open_node_labels_by_ids(storage, scope, &starts, at).await?;
    let missing_starts: Vec<NodeId> = if first_page {
        starts
            .iter()
            .filter(|start| !present.contains_key(*start))
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let mut left_out_verbs = Vec::new();
    if first_page && request.relation == StepRelation::Depends {
        let mut by_verb: BTreeMap<String, u64> = BTreeMap::new();
        for start in starts.iter().filter(|start| present.contains_key(*start)) {
            let every_label = EdgeQuery {
                kinds: Vec::new(),
                ..query(start)
            };
            for count in storage.edge_counts(every_label).await? {
                // A label that is a family token is an edge with no verb, so
                // not a `depends_on` edge.
                let followed = DEPENDENCY_VERBS.contains(&count.label.as_str())
                    || EdgeFamily::from_token(&count.label).is_some();
                if !followed {
                    *by_verb.entry(count.label).or_default() += count.edges;
                }
            }
        }
        left_out_verbs = by_verb
            .into_iter()
            .map(|(verb, edges)| LeftOutVerb { verb, edges })
            .collect();
    }

    let mut rows: Vec<(NodeId, Edge)> = Vec::new();
    let mut room = limit.get() as usize;
    let mut next_cursor = None;
    for (index, start) in starts.iter().enumerate().skip(first) {
        let resume = after.take();
        if !present.contains_key(start) {
            continue;
        }
        let Some(want) = u32::try_from(room).ok().and_then(NonZeroU32::new) else {
            // The page is full: a probe of one row tells a start with more
            // rows from an empty one, so the last page is never empty.
            let probe = storage
                .edges_page(query(start), NonZeroU32::MIN, None)
                .await?;
            if !probe.items.is_empty() {
                next_cursor = Some(make_cursor(key, index, None));
                break;
            }
            continue;
        };
        let page = storage.edges_page(query(start), want, resume).await?;
        room -= page.items.len();
        rows.extend(page.items.into_iter().map(|edge| (start.clone(), edge)));
        if page.truncated {
            next_cursor = Some(make_cursor(key, index, page.next_cursor.as_ref()));
            break;
        }
    }

    let far = |edge: &Edge| {
        if outgoing {
            edge.to.clone()
        } else {
            edge.from.clone()
        }
    };
    let far_ids: Vec<NodeId> = rows.iter().map(|(_, edge)| far(edge)).collect();
    let labels = open_node_labels_by_ids(storage, scope, &far_ids, at).await?;
    let mut answer = GraphStep {
        missing_starts,
        left_out_verbs,
        limit: limit.get(),
        truncated: next_cursor.is_some(),
        next_cursor,
        ..GraphStep::default()
    };
    for (start, edge) in rows {
        let id = far(&edge);
        let verb = edge.relation_kind.as_ref().map(ToString::to_string);
        match labels.get(&id) {
            None => answer.missing_ends.push(MissingEnd {
                start,
                id,
                family: edge.edge_family,
                verb,
            }),
            Some(label) if left_out_by_default(&label.kind, &[], request.include_packages) => {
                answer.left_out += 1;
            }
            Some(label) => answer.items.push(StepItem {
                start,
                id,
                kind: label.kind.clone(),
                name: label.name.clone(),
                family: edge.edge_family,
                verb,
            }),
        }
    }
    Ok(answer)
}

/// A digest of what a cursor must agree with: the deduplicated starts in
/// order, the direction, the relation and the package choice. The page size
/// is left out, so a later page may ask for another.
fn request_digest(starts: &[NodeId], request: &StepRequest) -> u64 {
    let mut hasher = DefaultHasher::new();
    for start in starts {
        start.as_str().hash(&mut hasher);
    }
    starts.len().hash(&mut hasher);
    matches!(request.direction, StepDirection::Up).hash(&mut hasher);
    matches!(request.relation, StepRelation::Contains).hash(&mut hasher);
    request.include_packages.hash(&mut hasher);
    hasher.finish()
}

/// The check a cursor carries: the request digest bound to the cursor's own
/// position, so neither part can be changed alone. The standard hasher is
/// fixed within one build, so a cursor an older build made is refused and the
/// client reads the first page again.
fn cursor_check(key: u64, position: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    position.hash(&mut hasher);
    hasher.finish()
}

/// The cursor that resumes at start `index`, past `inner` when the storage
/// page that start was on was cut, for the request whose digest is `key`.
fn make_cursor(key: u64, index: usize, inner: Option<&Cursor>) -> Cursor {
    let position = match inner {
        Some(inner) => format!("{index}:{inner}"),
        None => index.to_string(),
    };
    let check = cursor_check(key, &position);
    Cursor::new(format!("{CURSOR_PREFIX}{check:016x}:{position}"))
}

/// The start index and storage cursor `cursor` resumes at, or a refusal when
/// it is not one [`make_cursor`] made for the request whose digest is `key`
/// and which has `starts` starts.
fn parse_cursor(
    cursor: &Cursor,
    key: u64,
    starts: usize,
) -> Result<(usize, Option<Cursor>), SearchError> {
    let refuse = || {
        SearchError::InvalidStep(format!(
            "cursor {:?} was not made by this step request",
            cursor.as_str()
        ))
    };
    let body = cursor
        .as_str()
        .strip_prefix(CURSOR_PREFIX)
        .ok_or_else(refuse)?;
    let (check, position) = body.split_once(':').ok_or_else(refuse)?;
    let check = u64::from_str_radix(check, 16).map_err(|_| refuse())?;
    if check != cursor_check(key, position) {
        return Err(refuse());
    }
    let (index, inner) = match position.split_once(':') {
        Some((index, inner)) => (index, Some(Cursor::new(inner))),
        None => (position, None),
    };
    let index: usize = index.parse().map_err(|_| refuse())?;
    if index >= starts {
        return Err(refuse());
    }
    Ok((index, inner))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Node, NodeCore, NodeIdBuilder, Snapshot,
        SnapshotWindow,
    };
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::analytics::counting_storage::CountingNodeRows;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/step-fixture", "main").unwrap()
    }

    fn scope() -> Scope {
        Scope::Artifact(artifact())
    }

    fn id(segment: &str) -> NodeId {
        NodeIdBuilder::new(&artifact()).segment(segment).build()
    }

    fn node(segment: &str, kind: &str) -> Node {
        Node {
            core: NodeCore {
                id: id(segment),
                scope: scope(),
                kind: kind.into(),
                name: segment.into(),
                ..Default::default()
            },
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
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
            algo_provenance: "step-fixture@0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        }
    }

    fn contains(from: &str, to: &str) -> Edge {
        edge(from, to, EdgeFamily::Contains, None)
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

    /// `file` contains `a` and `b`; `a` calls `b` and `lib` (a package),
    /// imports `ghost` (no node row), and `c` references `a`.
    async fn fixture() -> SqliteStorage {
        store(
            vec![
                node("file", "code.File"),
                node("a", "code.Function"),
                node("b", "code.Function"),
                node("c", "code.Function"),
                node("lib", "deps.Package.cargo"),
            ],
            vec![
                contains("file", "a"),
                contains("file", "b"),
                uses("a", "b", "calls"),
                uses("a", "lib", "calls"),
                uses("a", "ghost", "imports"),
                uses("c", "a", "references"),
                uses("a", "b", "links-to"),
            ],
        )
        .await
    }

    fn request(starts: &[&str], direction: StepDirection, relation: StepRelation) -> StepRequest {
        StepRequest {
            starts: starts.iter().map(|s| id(s)).collect(),
            direction,
            relation,
            include_packages: false,
            limit: None,
            after: None,
        }
    }

    fn short(id: &NodeId) -> String {
        id.as_str().rsplit('/').next().unwrap().to_owned()
    }

    /// Each item as (start, far end, verb), by the last segment of each id.
    type Reached = Vec<(String, String, Option<String>)>;

    fn reached(step: &GraphStep) -> Reached {
        let mut got: Vec<_> = step
            .items
            .iter()
            .map(|i| (short(&i.start), short(&i.id), i.verb.clone()))
            .collect();
        got.sort();
        got
    }

    fn v(verb: &str) -> Option<String> {
        Some(verb.to_owned())
    }

    /// Each direction and relation reads its own typed list, one hop, and
    /// nothing of the other.
    #[tokio::test]
    async fn each_direction_and_relation_reads_its_own_list() {
        let storage = fixture().await;
        use StepDirection::{Down, Up};
        use StepRelation::{Contains, Depends};
        let cases: Vec<(&str, &str, StepDirection, StepRelation, Reached)> = vec![
            (
                "parents of a",
                "a",
                Up,
                Contains,
                vec![("a".into(), "file".into(), None)],
            ),
            (
                "dependents of a",
                "a",
                Up,
                Depends,
                vec![("a".into(), "c".into(), v("references"))],
            ),
            (
                "children of file",
                "file",
                Down,
                Contains,
                vec![
                    ("file".into(), "a".into(), None),
                    ("file".into(), "b".into(), None),
                ],
            ),
            (
                "dependencies of a",
                "a",
                Down,
                Depends,
                vec![("a".into(), "b".into(), v("calls"))],
            ),
            ("no children of a", "a", Down, Contains, vec![]),
        ];
        for (name, start, direction, relation, want) in cases {
            let got =
                graph_step_at_head(&storage, &scope(), &request(&[start], direction, relation))
                    .await
                    .expect(name);
            assert_eq!(reached(&got), want, "{name}");
            assert!(!got.truncated, "{name}");
            assert_eq!(got.next_cursor, None, "{name}");
        }
    }

    /// The far end's kind and name come from its own row, and the edge's
    /// family is named.
    #[tokio::test]
    async fn an_item_names_the_far_end_and_the_edge() {
        let storage = fixture().await;
        let got = graph_step_at_head(
            &storage,
            &scope(),
            &request(&["a"], StepDirection::Up, StepRelation::Contains),
        )
        .await
        .expect("step");
        assert_eq!(
            got.items,
            vec![StepItem {
                start: id("a"),
                id: id("file"),
                kind: "code.File".into(),
                name: "file".into(),
                family: EdgeFamily::Contains,
                verb: None,
            }]
        );
        assert_eq!(got.limit, DEFAULT_STEP_LIMIT);
    }

    /// A link end with no node row is named, a package is counted left out by
    /// default and shown when asked for, and an absent start is named.
    #[tokio::test]
    async fn missing_ends_packages_and_absent_starts_are_reported() {
        let storage = fixture().await;
        let mut ask = request(
            &["a", "nowhere"],
            StepDirection::Down,
            StepRelation::Depends,
        );
        let got = graph_step_at_head(&storage, &scope(), &ask)
            .await
            .expect("default");
        assert_eq!(reached(&got), vec![("a".into(), "b".into(), v("calls"))]);
        assert_eq!(
            got.missing_ends,
            vec![MissingEnd {
                start: id("a"),
                id: id("ghost"),
                family: EdgeFamily::DependsOn,
                verb: v("imports"),
            }]
        );
        assert_eq!(got.left_out, 1);
        assert_eq!(got.missing_starts, vec![id("nowhere")]);

        ask.include_packages = true;
        let got = graph_step_at_head(&storage, &scope(), &ask)
            .await
            .expect("packages");
        assert_eq!(
            reached(&got),
            vec![
                ("a".into(), "b".into(), v("calls")),
                ("a".into(), "lib".into(), v("calls")),
            ]
        );
        assert_eq!(got.left_out, 0);
    }

    /// `hub` has `n` callers. Every row read through the cursor, over several
    /// starts, comes back once, and only the last page is untruncated.
    #[tokio::test]
    async fn the_cursor_drains_every_row_once_across_starts() {
        let mut nodes = vec![node("hub", "code.Function"), node("other", "code.Function")];
        let mut edges = Vec::new();
        for n in 0..7 {
            let caller = format!("caller_{n}");
            edges.push(uses(&caller, "hub", "calls"));
            nodes.push(node(&caller, "code.Function"));
        }
        edges.push(uses("caller_0", "other", "calls"));
        edges.push(uses("caller_1", "other", "imports"));
        let storage = store(nodes, edges).await;

        for limit in [1u32, 2, 3, 8, 9, 100] {
            let mut ask = request(&["hub", "other"], StepDirection::Up, StepRelation::Depends);
            ask.limit = Some(limit);
            let mut all = Vec::new();
            let mut pages = 0;
            loop {
                let page = graph_step_at_head(&storage, &scope(), &ask)
                    .await
                    .expect("page");
                pages += 1;
                assert!(page.items.len() <= limit as usize, "limit {limit}");
                assert_eq!(page.truncated, page.next_cursor.is_some(), "limit {limit}");
                all.extend(reached(&page));
                match page.next_cursor {
                    Some(next) => ask.after = Some(next),
                    None => break,
                }
                assert!(pages < 20, "limit {limit}: the cursor never ends");
            }
            all.sort();
            let mut want: Vec<_> = (0..7)
                .map(|n| ("hub".to_owned(), format!("caller_{n}"), v("calls")))
                .collect();
            want.push(("other".into(), "caller_0".into(), v("calls")));
            want.push(("other".into(), "caller_1".into(), v("imports")));
            want.sort();
            assert_eq!(all, want, "limit {limit}");
            assert_eq!(
                pages,
                9_usize.div_ceil(limit as usize),
                "limit {limit}: no empty last page"
            );
        }
    }

    /// A limit outside its range is clamped, and the limit used is reported.
    #[test]
    fn the_limit_is_clamped_and_reported() {
        for (asked, used) in [
            (None, DEFAULT_STEP_LIMIT),
            (Some(7), 7),
            (Some(u32::MAX), MAX_STEP_LIMIT),
        ] {
            let mut ask = request(&["a"], StepDirection::Up, StepRelation::Contains);
            ask.limit = asked;
            assert_eq!(ask.limit().get(), used, "{asked:?}");
        }
    }

    /// A cursor this read did not make, or too many starts, is refused, never
    /// read as a first page.
    #[tokio::test]
    async fn a_foreign_cursor_and_too_many_starts_are_refused() {
        let storage = fixture().await;
        let mut ask = request(&["a"], StepDirection::Up, StepRelation::Contains);
        for token in ["rowid:4", "step:9", "step:x:1"] {
            ask.after = Some(Cursor::new(token));
            let refused = graph_step_at_head(&storage, &scope(), &ask).await;
            assert!(
                matches!(refused, Err(SearchError::InvalidStep(_))),
                "{token}: {refused:?}"
            );
        }
        let many: Vec<String> = (0..=MAX_STEP_STARTS).map(|n| format!("n{n}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let refused = graph_step_at_head(
            &storage,
            &scope(),
            &request(&many, StepDirection::Up, StepRelation::Contains),
        )
        .await;
        assert!(
            matches!(refused, Err(SearchError::InvalidStep(_))),
            "{refused:?}"
        );
    }

    /// A cursor answers only the request that made it: the same request with
    /// another page size reads on, and a request with other starts, another
    /// direction, relation or package choice is refused.
    #[tokio::test]
    async fn a_cursor_is_refused_by_another_request() {
        let storage = fixture().await;
        let mut ask = request(&["file"], StepDirection::Down, StepRelation::Contains);
        ask.limit = Some(1);
        let first = graph_step_at_head(&storage, &scope(), &ask)
            .await
            .expect("first page");
        let cursor = first.next_cursor.expect("two children, one per page");

        let mut same = ask.clone();
        same.limit = Some(5);
        same.after = Some(cursor.clone());
        graph_step_at_head(&storage, &scope(), &same)
            .await
            .expect("the same request with another page size reads on");

        let others: Vec<(&str, StepRequest)> = vec![
            (
                "other starts",
                request(&["a"], StepDirection::Down, StepRelation::Contains),
            ),
            (
                "other direction",
                request(&["file"], StepDirection::Up, StepRelation::Contains),
            ),
            (
                "other relation",
                request(&["file"], StepDirection::Down, StepRelation::Depends),
            ),
            ("packages shown", {
                let mut other = request(&["file"], StepDirection::Down, StepRelation::Contains);
                other.include_packages = true;
                other
            }),
        ];
        for (name, mut other) in others {
            other.after = Some(cursor.clone());
            let refused = graph_step_at_head(&storage, &scope(), &other).await;
            assert!(
                matches!(refused, Err(SearchError::InvalidStep(_))),
                "{name}: {refused:?}"
            );
        }
    }

    /// A cursor whose storage part is not the one the step made is the typed
    /// refusal, never a storage error.
    #[tokio::test]
    async fn a_malformed_storage_part_is_refused() {
        let storage = fixture().await;
        let mut ask = request(&["file"], StepDirection::Down, StepRelation::Contains);
        ask.limit = Some(1);
        let first = graph_step_at_head(&storage, &scope(), &ask)
            .await
            .expect("first page");
        let made = first.next_cursor.expect("a cursor").as_str().to_owned();
        let (head, _) = made.rsplit_once(':').expect("a storage part");
        for token in [
            "step:0:xyz".to_owned(),
            format!("{head}:xyz"),
            format!("{made}x"),
        ] {
            ask.after = Some(Cursor::new(token.clone()));
            let refused = graph_step_at_head(&storage, &scope(), &ask).await;
            assert!(
                matches!(refused, Err(SearchError::InvalidStep(_))),
                "{token}: {refused:?}"
            );
        }
    }

    /// An absent start is named on the first page only, not again on each
    /// page after it.
    #[tokio::test]
    async fn missing_starts_come_on_the_first_page_only() {
        let storage = fixture().await;
        let mut ask = request(
            &["nowhere", "file"],
            StepDirection::Down,
            StepRelation::Contains,
        );
        ask.limit = Some(1);
        let first = graph_step_at_head(&storage, &scope(), &ask)
            .await
            .expect("first page");
        assert_eq!(first.missing_starts, vec![id("nowhere")]);
        ask.after = Some(first.next_cursor.expect("a second page"));
        let second = graph_step_at_head(&storage, &scope(), &ask)
            .await
            .expect("second page");
        assert_eq!(second.items.len(), 1);
        assert_eq!(second.missing_starts, Vec::<NodeId>::new());
    }

    /// The depends step follows the dependency verbs only, and counts every
    /// other `depends_on` edge of the starts by verb on the first page, so
    /// none is cut silently. Containment counts none.
    #[tokio::test]
    async fn depends_counts_the_verbs_it_leaves_out() {
        let storage = store(
            vec![
                node("doc", "doc.Section"),
                node("other", "doc.Section"),
                node("paper", "doc.Section"),
                node("f", "code.Function"),
            ],
            vec![
                uses("doc", "other", "links-to"),
                uses("doc", "paper", "links-to"),
                uses("doc", "paper", "cites"),
                uses("doc", "f", "references"),
                contains("doc", "f"),
            ],
        )
        .await;
        let mut ask = request(&["doc"], StepDirection::Down, StepRelation::Depends);
        ask.limit = Some(1);
        let first = graph_step_at_head(&storage, &scope(), &ask)
            .await
            .expect("first page");
        assert_eq!(
            reached(&first),
            vec![("doc".into(), "f".into(), v("references"))]
        );
        assert_eq!(
            first.left_out_verbs,
            vec![
                LeftOutVerb {
                    verb: "cites".into(),
                    edges: 1
                },
                LeftOutVerb {
                    verb: "links-to".into(),
                    edges: 2
                },
            ]
        );
        assert!(!first.truncated, "one dependency edge, one page");

        let contains = graph_step_at_head(
            &storage,
            &scope(),
            &request(&["doc"], StepDirection::Down, StepRelation::Contains),
        )
        .await
        .expect("contains");
        assert_eq!(contains.left_out_verbs, Vec::new());
    }

    /// The left-out verbs come on the first page only.
    #[tokio::test]
    async fn left_out_verbs_come_on_the_first_page_only() {
        let storage = fixture().await;
        let mut ask = request(&["a"], StepDirection::Down, StepRelation::Depends);
        ask.limit = Some(1);
        ask.include_packages = true;
        let first = graph_step_at_head(&storage, &scope(), &ask)
            .await
            .expect("first page");
        assert_eq!(
            first.left_out_verbs,
            vec![LeftOutVerb {
                verb: "links-to".into(),
                edges: 1
            }]
        );
        ask.after = Some(first.next_cursor.expect("a second page"));
        let second = graph_step_at_head(&storage, &scope(), &ask)
            .await
            .expect("second page");
        assert_eq!(second.left_out_verbs, Vec::new());
    }

    /// A limit of zero is refused, never read as one.
    #[tokio::test]
    async fn a_zero_limit_is_refused() {
        let storage = fixture().await;
        let mut ask = request(&["a"], StepDirection::Up, StepRelation::Contains);
        ask.limit = Some(0);
        let refused = graph_step_at_head(&storage, &scope(), &ask).await;
        assert!(
            matches!(refused, Err(SearchError::InvalidStep(_))),
            "{refused:?}"
        );
    }

    /// The wire request refuses an unknown key and takes every default.
    #[test]
    fn the_wire_request_refuses_an_unknown_key() {
        let ok: StepRequest = serde_json::from_value(serde_json::json!({
            "starts": [id("a")], "direction": "up", "relation": "contains"
        }))
        .expect("defaults");
        assert_eq!(
            ok,
            request(&["a"], StepDirection::Up, StepRelation::Contains)
        );
        let misspelt = serde_json::from_value::<StepRequest>(serde_json::json!({
            "starts": [], "direction": "up", "relation": "contains", "limt": 3
        }))
        .expect_err("an unknown key");
        assert!(misspelt.to_string().contains("limt"), "{misspelt}");
    }

    /// One page on a hub of many callers reads its page of edge rows and two
    /// label reads, never the hub's whole side.
    #[tokio::test]
    async fn a_page_reads_its_rows_not_the_whole_side() {
        let mut nodes = vec![node("hub", "code.Function")];
        let mut edges = Vec::new();
        for n in 0..1_000 {
            let caller = format!("caller_{n:04}");
            edges.push(uses(&caller, "hub", "calls"));
            nodes.push(node(&caller, "code.Function"));
        }
        let storage = CountingNodeRows::new(store(nodes, edges).await);
        let mut ask = request(&["hub"], StepDirection::Up, StepRelation::Depends);
        ask.limit = Some(20);
        let page = graph_step_at_head(&storage, &scope(), &ask)
            .await
            .expect("page");
        assert_eq!(page.items.len(), 20);
        assert!(page.truncated);
        assert!(
            storage.edge_rows.load(Ordering::SeqCst) <= 21,
            "edge rows read"
        );
        assert_eq!(storage.label_reads.load(Ordering::SeqCst), 2, "label reads");
        assert_eq!(
            storage.node_rows.load(Ordering::SeqCst),
            21,
            "node rows read"
        );
    }
}
