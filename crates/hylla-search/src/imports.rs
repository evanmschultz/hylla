//! The import-site reverse-lookup facet (SPEC §5.9).
//!
//! "Find imports of `glamour`" is a graph-structural question, not a
//! free-text one: it asks which nodes carry an `imports` edge whose target
//! is the package/module named `glamour`. Folding this into the keyword FTS
//! query would only find nodes whose *name* happens to contain the string
//! `glamour` — missing every importer whose own name doesn't mention it (the
//! overwhelmingly common case) and false-positiving on anything that merely
//! mentions the word. [`imports_find`] instead walks real `imports` edges.
//!
//! `hylla_storage::Storage::edges` is cursor-drained by default (no
//! `first:N` cap — SPEC §1.1.22), so this reverse-lookup itself never
//! silently truncates: it returns every importer of `import_name`, however
//! many there are.

use futures::StreamExt;
use hylla_model::{
    Edge, EdgeQuery, Node, NodeId, NodeQuery, Page, Scope, SearchHit, SnapshotPredicate,
};
use hylla_storage::{Storage, StorageError};

use crate::SearchError;

/// Edge kind carrying an import relationship (SPEC §5.9's imports facet;
/// `hylla-ingest`'s code builder is the producer, out of this crate's
/// scope).
const IMPORTS_EDGE_KIND: &str = "imports";

/// Relevance score assigned to every hit: an import-edge match is a
/// structural fact, not a graded text-relevance guess, so every hit is
/// equally authoritative (unlike a keyword hit's bm25-derived score).
const IMPORT_HIT_SCORE: f32 = 1.0;

/// Finds every node with an `imports` edge whose target's `name` is exactly
/// `import_name`, restricted to `scope` if given and to the temporal
/// `snapshot` pin (`None` = HEAD) — threaded unchanged from the caller's
/// [`hylla_model::SearchQuery::snapshot`], never re-defaulted here.
///
/// The pin filters the `imports` EDGE stream via [`EdgeQuery::snapshot`] so a
/// closed/uncommitted import edge outside the window is excluded at the storage
/// layer, AND both endpoint nodes are hydrated as of a pin too ([`endpoint_pin`],
/// [`hydrate_endpoint`]), never at HEAD — the import-name match and the returned
/// hit read the same row, so a rename / eviction / in-flight GDD working edit at
/// a later band can never leak its HEAD name into a pinned read.
///
/// WHICH pin depends on the caller's shape, because an inequality asks about a
/// RANGE while an endpoint read answers about one instant. Under `At` the
/// caller's own pin hydrates both endpoints. Under the four inequalities the edge
/// stream yields one row PER HISTORICAL EDGE, and each is hydrated at its own
/// `version_start` — so the answer is one hit per historical edge carrying the
/// endpoints as they stood when that edge existed, rather than an unspecified
/// pick among every version of the endpoint id (see [`endpoint_pin`] for why the
/// caller's predicate cannot serve here).
///
/// The import-name half is locked by
/// `imports_find_at_a_pin_reads_the_band_one_name_and_not_a_band_two_edge`, whose
/// endpoint-node and edge windows move INDEPENDENTLY — either pin dropped alone
/// turns it red, so neither can shadow the other. The RETURNED-HIT half owes a
/// SEPARATE lock, because a path-derived id is shared across versions of one
/// logical node and so survives a rename unchanged, leaving an id-only assertion
/// blind to a HEAD-hydrated importer:
/// `imports_find_at_a_pin_returns_the_hit_under_its_band_one_name_and_kind`
/// renames the IMPORTER and asserts the hit's own `name`/`kind`. The per-edge
/// rule is locked by
/// `imports_find_under_an_inequality_pin_hydrates_each_edge_at_its_own_start`,
/// which renames BOTH endpoints and asserts each band's edge under its own
/// spelling. With `snapshot == None` the facet stays HEAD-resolved via
/// `Storage::get_node`.
///
/// For each matching edge this reads both endpoint nodes to confirm the
/// target's display name and to build the returned [`SearchHit`] from the
/// *importer's* real kind/name — a reverse lookup answers "who imports this",
/// so the importer node is what a caller wants back, not the edge or the
/// imported-package node itself.
///
/// Edge liveness is best-effort, not transactional with node liveness:
/// `hylla-storage-sqlite`'s `apply()` evicts a file's *nodes* by closing their
/// version windows but never retracts `imports` edges that pointed at (or
/// from) that file — so an ordinary re-ingest/delete can leave a dangling
/// `imports` edge whose `to` or `from` no longer resolves via `get_node`
/// (`StorageError::NodeNotFound`). Since that is routine storage-layer
/// behavior rather than a caller mistake, a dangling edge is skipped rather
/// than failing the whole reverse lookup — one stale edge must never discard
/// every hit already found (or every valid importer not yet visited). Any
/// other [`hylla_storage::StorageError`] variant (a real backend failure) is
/// still propagated, since that is not a "this edge is stale" situation.
///
/// # Errors
/// Propagates any [`hylla_storage::StorageError`] from the edge stream, or
/// from a `get_node` call whose failure is not `NodeNotFound`.
pub async fn imports_find(
    storage: &dyn Storage,
    scope: Option<&Scope>,
    import_name: &str,
    snapshot: Option<SnapshotPredicate>,
) -> Result<Page<SearchHit>, SearchError> {
    let query = EdgeQuery {
        scope: scope.cloned(),
        kinds: vec![IMPORTS_EDGE_KIND.into()],
        snapshot,
        ..Default::default()
    };

    let mut edges = storage.edges(query);
    let mut hits = Vec::new();
    while let Some(edge) = edges.next().await {
        let edge = edge?;
        let pin = endpoint_pin(snapshot, &edge);
        let target = match hydrate_endpoint(storage, &edge.scope, &edge.to, pin).await {
            Ok(node) => node,
            // Dangling edge: the target node was evicted (e.g. by a normal
            // file re-ingest) but the edge row itself was left open. Skip
            // this one edge rather than failing the whole lookup.
            Err(StorageError::NodeNotFound { .. }) => continue,
            Err(other) => return Err(other.into()),
        };
        if target.core.name.as_str() != import_name {
            continue;
        }
        let importer = match hydrate_endpoint(storage, &edge.scope, &edge.from, pin).await {
            Ok(node) => node,
            // Same dangling-edge situation, this time on the importer side.
            Err(StorageError::NodeNotFound { .. }) => continue,
            Err(other) => return Err(other.into()),
        };
        hits.push(SearchHit {
            id: importer.core.id,
            kind: importer.core.kind,
            name: importer.core.name,
            // SPEC §6.4 wants `language` present on every hit; this
            // adapter-facing projection carries whatever the storage layer
            // tracks, which today is nothing (see
            // `hylla-storage-sqlite/src/search.rs`'s own documented
            // limitation) — `None` here for the same honest reason.
            language: None,
            score: IMPORT_HIT_SCORE,
            // Import-facet projection carries no external-fact weight (this
            // path doesn't read the node's veracity column) — `None`.
            veracity: None,
            matched_facet: None,
            approximate: None,
            match_tier: hylla_model::MatchTier::Blended,
            explored: None,
        });
    }

    Ok(Page::complete(hits))
}

/// The pin ONE edge's two endpoints must be read at, given the caller's.
///
/// `None` and `At` ask about a single instant, so the caller's pin already names
/// the one row each endpoint had then — passed through untouched.
///
/// The four inequalities do not: they select by `version_start`, so one identity
/// yields EVERY historical row ([`SnapshotPredicate`]) and the edge stream returns
/// one row per historical edge. Threading such a predicate into an endpoint read
/// would leave the hydrated row an unspecified pick among all of that id's
/// versions — the HEAD row among them — since nothing orders rows sharing a
/// node_id. An edge is only ever true of the world it opened in, so its endpoints
/// are read AT its own start: a range query answers one hit per historical edge,
/// each carrying the endpoints as they stood when that edge existed. A
/// working-band start resolves as that session's overlay, since storage owns the
/// band rule for `At`.
///
/// Locked by
/// `imports_find_under_an_inequality_pin_hydrates_each_edge_at_its_own_start`.
fn endpoint_pin(caller: Option<SnapshotPredicate>, edge: &Edge) -> Option<SnapshotPredicate> {
    match caller {
        None | Some(SnapshotPredicate::At(_)) => caller,
        Some(
            SnapshotPredicate::Before(_)
            | SnapshotPredicate::AtOrBefore(_)
            | SnapshotPredicate::After(_)
            | SnapshotPredicate::AtOrAfter(_)
            | SnapshotPredicate::ClosedAfter(_),
        ) => Some(SnapshotPredicate::at(edge.version.version_start)),
    }
}

/// Hydrates endpoint node `id` in `scope`, honoring the temporal `pin`.
///
/// `None` → HEAD via [`Storage::get_node`] (the facet's documented HEAD
/// boundary — the row a live caller wants). `Some(at)` → the SAME honest
/// O(scope) bounded drain `hylla-mcp`'s `read_node_at` uses: the `nodes` stream
/// carries no id filter and `get_node` no snapshot arg, so the only pin-honoring
/// read is draining `nodes` under `at` + matching the id.
///
/// STORAGE OWNS THE BAND RULE — this hydration holds no predicate of its own, so
/// there is one definition of "working" rather than a Rust copy that can drift
/// from it. A COMMITTED `At` pin routes through `push_exclude_working_band`
/// (`hylla-storage-sqlite/src/reads.rs`), which excludes the scaled in-flight
/// overlay (`version_start >= SCALE` off a boundary) while deliberately KEEPING
/// legacy band-0 raw committed content (`version_start` below `SCALE`) — a
/// Rust-side band test cannot express that, because `Snapshot`'s modulo reports
/// such a raw row as in-flight. A WORKING `At` pin resolves that session's own
/// overlay as a plain half-open window. Every inequality comparator excludes the
/// working band via `push_committed_only`. HEAD is open windows only.
///
/// [`StorageError::NodeNotFound`] when nothing matches — a dangling edge
/// (endpoint evicted) or an endpoint that did not exist at the pin — so the
/// caller's existing skip arm handles it.
async fn hydrate_endpoint(
    storage: &dyn Storage,
    scope: &Scope,
    id: &NodeId,
    pin: Option<SnapshotPredicate>,
) -> Result<Node, StorageError> {
    let Some(at) = pin else {
        return storage.get_node(scope, id).await;
    };
    let mut stream = storage.nodes(NodeQuery {
        scope: Some(scope.clone()),
        snapshot: Some(at),
        ..Default::default()
    });
    while let Some(node) = stream.next().await {
        let node = node?;
        if &node.core.id == id {
            return Ok(node);
        }
    }
    Err(StorageError::NodeNotFound {
        scope: scope.clone(),
        id: id.clone(),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, HashHex, Locator, Node, NodeCore,
        NodeIdBuilder, Snapshot, SnapshotWindow,
    };
    use hylla_storage::{WorkingEdgeOpen, WorkingOpen, WorkingSetOp};
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/imports-fixture", "main").unwrap()
    }

    fn node(artifact: &ArtifactRef, segment: &str, kind: &str, name: &str) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: name.into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            axes: hylla_test_support::fixtures::fixture_axes(),
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    /// Like [`node`] but with a real [`Locator`] whose `file_path` matches
    /// `file_path` — needed to reproduce the dangling-edge eviction path,
    /// which is keyed on `nodes.file_path` (`hylla-storage-sqlite`'s
    /// `apply()` only evicts nodes carrying a locator).
    fn node_with_locator(artifact: &ArtifactRef, segment: &str, kind: &str, name: &str) -> Node {
        let hash = HashHex::parse("0000000000000001").unwrap();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: name.into(),
                locator: Some(Locator {
                    file_path: "main.rs".into(),
                    start_byte: 0,
                    end_byte: 1,
                    start_line: 1,
                    start_col: 0,
                    end_line: 1,
                    end_col: 1,
                    region_hash: hash.clone(),
                    file_raw_hash: hash.clone(),
                    file_norm_hash: hash,
                }),
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            axes: hylla_test_support::fixtures::fixture_axes(),
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    fn imports_edge(scope: Scope, from: &Node, to: &Node) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(IMPORTS_EDGE_KIND.into()),
            scope,
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            axes: hylla_test_support::fixtures::fixture_axes(),
            version: SnapshotWindow::open(Snapshot::new(1)),
        }
    }

    async fn store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    #[tokio::test]
    async fn imports_find_returns_the_importer_of_a_named_package() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let importer = node(&artifact, "main.rs", "file.Source", "main.rs");
        let package = node(&artifact, "pkg-glamour", "code.Import", "glamour");
        let edge = imports_edge(scope.clone(), &importer, &package);

        storage
            .apply(ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![importer.clone(), package],
                edges: vec![edge],
            })
            .await
            .expect("apply");

        let page = imports_find(&storage, Some(&scope), "glamour", None)
            .await
            .expect("imports_find");
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, importer.core.id);
        assert!(!page.truncated);
    }

    #[tokio::test]
    async fn imports_find_ignores_edges_pointing_at_a_differently_named_package() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let importer = node(&artifact, "other.rs", "file.Source", "other.rs");
        let unrelated_package = node(&artifact, "pkg-serde", "code.Import", "serde");
        let edge = imports_edge(scope.clone(), &importer, &unrelated_package);

        storage
            .apply(ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![importer, unrelated_package],
                edges: vec![edge],
            })
            .await
            .expect("apply");

        let page = imports_find(&storage, Some(&scope), "glamour", None)
            .await
            .expect("imports_find");
        assert!(
            page.items.is_empty(),
            "an import edge targeting a differently-named package must not match"
        );
    }

    #[tokio::test]
    async fn imports_find_ignores_non_import_edges() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let caller = node(&artifact, "caller.rs", "code.Function", "caller");
        let callee = node(&artifact, "callee.rs", "code.Function", "glamour");
        let calls_edge = Edge {
            from: caller.core.id.clone(),
            to: callee.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".into()),
            scope: scope.clone(),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            axes: hylla_test_support::fixtures::fixture_axes(),
            version: SnapshotWindow::open(Snapshot::new(1)),
        };

        storage
            .apply(ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![caller, callee],
                edges: vec![calls_edge],
            })
            .await
            .expect("apply");

        let page = imports_find(&storage, Some(&scope), "glamour", None)
            .await
            .expect("imports_find");
        assert!(
            page.items.is_empty(),
            "a non-`imports` edge kind must never satisfy the imports facet"
        );
    }

    #[tokio::test]
    async fn imports_find_skips_a_dangling_edge_left_by_file_eviction() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        // Two importers, one under `main.rs` (will be evicted below) and one
        // under `other.rs` (stays live), both importing `glamour`.
        let evicted_importer = node_with_locator(&artifact, "main.rs", "file.Source", "main.rs");
        let live_importer = node(&artifact, "other.rs", "file.Source", "other.rs");
        let package = node(&artifact, "pkg-glamour", "code.Import", "glamour");
        let evicted_edge = imports_edge(scope.clone(), &evicted_importer, &package);
        let live_edge = imports_edge(scope.clone(), &live_importer, &package);

        storage
            .apply(ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![evicted_importer.clone(), live_importer.clone(), package],
                edges: vec![evicted_edge, live_edge],
            })
            .await
            .expect("initial apply");

        let page = imports_find(&storage, Some(&scope), "glamour", None)
            .await
            .expect("imports_find before eviction");
        assert_eq!(page.items.len(), 2);

        // A routine re-ingest evicts `main.rs`'s node (its version window
        // closes) but leaves the `imports` edge that referenced it wide
        // open — the dangling-edge scenario this fix targets. A harmless
        // unrelated node bump gives the batch a version to evict at.
        let bump = node(&artifact, "bump", "code.Marker", "bump");
        storage
            .apply(ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: scope.clone(),
                evict_file_paths: vec!["main.rs".into()],
                nodes: vec![Node {
                    version: SnapshotWindow::open(Snapshot::new(2)),
                    ..bump
                }],
                edges: Vec::new(),
            })
            .await
            .expect("eviction apply");

        let page = imports_find(&storage, Some(&scope), "glamour", None)
            .await
            .expect("imports_find must skip the dangling edge, not fail outright");
        assert_eq!(
            page.items.len(),
            1,
            "the live importer's hit must still come back even though the evicted \
             importer's edge is now dangling"
        );
        assert_eq!(page.items[0].id, live_importer.core.id);
    }

    /// The imports facet applies the temporal pin to its EDGE stream rather than
    /// silently reading HEAD. An `imports` edge that only opens at committed band
    /// 2 must be INVISIBLE to an `At(committed(1))` read (it did not exist yet at
    /// snapshot 1) yet VISIBLE at HEAD.
    #[tokio::test]
    async fn imports_find_honors_the_snapshot_pin_on_the_edge_stream() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let c2 = Snapshot::committed(2).unwrap();
        let at_c2 = |n: Node| Node {
            version: SnapshotWindow::open(c2),
            ..n
        };
        let importer = at_c2(node(&artifact, "main.rs", "file.Source", "main.rs"));
        let package = at_c2(node(&artifact, "pkg-glamour", "code.Import", "glamour"));
        let mut edge = imports_edge(scope.clone(), &importer, &package);
        edge.version = SnapshotWindow::open(c2);

        storage
            .apply(ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![importer.clone(), package],
                edges: vec![edge],
            })
            .await
            .expect("apply");

        let head = imports_find(&storage, Some(&scope), "glamour", None)
            .await
            .expect("imports_find HEAD");
        assert_eq!(head.items.len(), 1, "the import edge is live at HEAD");
        assert_eq!(head.items[0].id, importer.core.id);

        let pinned = imports_find(
            &storage,
            Some(&scope),
            "glamour",
            Some(SnapshotPredicate::At(Snapshot::committed(1).unwrap())),
        )
        .await
        .expect("imports_find pinned");
        assert!(
            pinned.items.is_empty(),
            "an edge that only opened at band 2 must not surface for an At(band 1) read"
        );
    }

    /// The two pins are INDEPENDENT axes, so the fixture moves them apart: both
    /// importers and the imported package are open from band 1, one import edge
    /// opens at band 1 and the other only at band 2, and the package row is
    /// RENAMED at band 2 (band-1 row closed, successor opened under the new name,
    /// same path id). A read `At(committed(1))` therefore answers wrongly in two
    /// distinguishable ways: hydrating at HEAD reads the renamed row and matches
    /// nothing, while streaming edges at HEAD admits the band-2 importer.
    #[tokio::test]
    async fn imports_find_at_a_pin_reads_the_band_one_name_and_not_a_band_two_edge() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        let opened_at = |n: Node, s: Snapshot| Node {
            version: SnapshotWindow::open(s),
            ..n
        };

        let early = opened_at(node(&artifact, "early.rs", "file.Source", "early.rs"), c1);
        let late = opened_at(node(&artifact, "late.rs", "file.Source", "late.rs"), c1);
        let package = opened_at(node(&artifact, "pkg-glamour", "code.Import", "glamour"), c1);
        let mut early_edge = imports_edge(scope.clone(), &early, &package);
        early_edge.version = SnapshotWindow::open(c1);

        storage
            .apply(ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![early.clone(), late.clone(), package.clone()],
                edges: vec![early_edge],
            })
            .await
            .expect("band 1 apply");

        let renamed = Node {
            core: NodeCore {
                name: "glamour2".into(),
                ..package.core.clone()
            },
            axes: hylla_test_support::fixtures::fixture_axes(),
            version: SnapshotWindow::open(c2),
            enrichment: None,
        };
        let mut late_edge = imports_edge(scope.clone(), &late, &package);
        late_edge.version = SnapshotWindow::open(c2);
        storage
            .apply(ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![renamed],
                edges: vec![late_edge],
            })
            .await
            .expect("band 2 apply");

        assert_eq!(
            found_importers(&storage, &scope, "glamour2", None).await,
            {
                let mut both = vec![early.core.id.clone(), late.core.id.clone()];
                both.sort();
                both
            },
            "at HEAD the package answers to its band-2 name and both edges are live"
        );
        assert!(
            found_importers(&storage, &scope, "glamour", None)
                .await
                .is_empty(),
            "at HEAD the band-1 name is gone — the rename really landed"
        );

        let at_c1 = Some(SnapshotPredicate::at(c1));
        assert_eq!(
            found_importers(&storage, &scope, "glamour", at_c1).await,
            vec![early.core.id.clone()],
            "the pinned read matches the band-1 NAME and admits only the band-1 edge"
        );
        assert!(
            found_importers(&storage, &scope, "glamour2", at_c1)
                .await
                .is_empty(),
            "the band-2 name did not exist at band 1"
        );
    }

    /// The pin governs what the returned HIT CARRIES, not merely which importers
    /// come back. A path-derived [`NodeId`] is SHARED across versions of one
    /// logical node, so an id-only assertion cannot distinguish the pinned row
    /// from its HEAD successor: the importer here is renamed AND re-kinded at
    /// band 2, making the hit's own `name`/`kind` the observable that separates
    /// a pin-honoring importer hydration from a HEAD one.
    #[tokio::test]
    async fn imports_find_at_a_pin_returns_the_hit_under_its_band_one_name_and_kind() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        let opened_at = |n: Node, s: Snapshot| Node {
            version: SnapshotWindow::open(s),
            ..n
        };

        let importer = opened_at(node(&artifact, "early.rs", "file.Source", "early.rs"), c1);
        let package = opened_at(node(&artifact, "pkg-glamour", "code.Import", "glamour"), c1);
        let mut edge = imports_edge(scope.clone(), &importer, &package);
        edge.version = SnapshotWindow::open(c1);

        storage
            .apply(ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![importer.clone(), package],
                edges: vec![edge],
            })
            .await
            .expect("band 1 apply");

        let renamed_importer = Node {
            core: NodeCore {
                name: "early2.rs".into(),
                kind: "code.Module".into(),
                ..importer.core.clone()
            },
            axes: hylla_test_support::fixtures::fixture_axes(),
            version: SnapshotWindow::open(c2),
            enrichment: None,
        };
        storage
            .apply(ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![renamed_importer],
                edges: Vec::new(),
            })
            .await
            .expect("band 2 apply");

        let head = imports_find(&storage, Some(&scope), "glamour", None)
            .await
            .expect("imports_find HEAD");
        assert_eq!(head.items.len(), 1, "the band-1 edge is still open at HEAD");
        assert_eq!(
            (head.items[0].name.as_str(), head.items[0].kind.as_str()),
            ("early2.rs", "code.Module"),
            "control: the rename landed, so a HEAD-hydrated hit is distinguishable"
        );

        let pinned = imports_find(
            &storage,
            Some(&scope),
            "glamour",
            Some(SnapshotPredicate::at(c1)),
        )
        .await
        .expect("imports_find pinned");
        assert_eq!(pinned.items.len(), 1);
        assert_eq!(
            pinned.items[0].id, importer.core.id,
            "one logical node, one path id across both bands"
        );
        assert_eq!(
            (pinned.items[0].name.as_str(), pinned.items[0].kind.as_str()),
            ("early.rs", "file.Source"),
            "the hit carries the row whose window straddles the pin, never the HEAD row"
        );
    }

    /// An INEQUALITY pin ranges over history, so the edge stream yields one row
    /// per historical edge and NO single endpoint pin can be right for all of
    /// them: threading the caller's predicate into the endpoint read leaves the
    /// hydrated row an unspecified pick among every version of that id, HEAD
    /// included. Each edge is only ever true of the world it opened in, so the
    /// fixture renames BOTH endpoints at band 2 — package `glamour` → `glamour2`,
    /// importer `early.rs`/`file.Source` → `early2.rs`/`code.Module` — and asserts
    /// each edge's hit carries its OWN band's spelling. `Before` then excludes the
    /// band-2 edge entirely, proving the range really moved.
    #[tokio::test]
    async fn imports_find_under_an_inequality_pin_hydrates_each_edge_at_its_own_start() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        let opened_at = |n: Node, s: Snapshot| Node {
            version: SnapshotWindow::open(s),
            ..n
        };

        let importer = opened_at(node(&artifact, "early.rs", "file.Source", "early.rs"), c1);
        let package = opened_at(node(&artifact, "pkg-glamour", "code.Import", "glamour"), c1);
        let mut band_one_edge = imports_edge(scope.clone(), &importer, &package);
        band_one_edge.version = SnapshotWindow::open(c1);

        storage
            .apply(ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![importer.clone(), package.clone()],
                edges: vec![band_one_edge],
            })
            .await
            .expect("band 1 apply");

        let renamed_package = Node {
            core: NodeCore {
                name: "glamour2".into(),
                ..package.core.clone()
            },
            axes: hylla_test_support::fixtures::fixture_axes(),
            version: SnapshotWindow::open(c2),
            enrichment: None,
        };
        let renamed_importer = Node {
            core: NodeCore {
                name: "early2.rs".into(),
                kind: "code.Module".into(),
                ..importer.core.clone()
            },
            axes: hylla_test_support::fixtures::fixture_axes(),
            version: SnapshotWindow::open(c2),
            enrichment: None,
        };
        let mut band_two_edge = imports_edge(scope.clone(), &importer, &package);
        band_two_edge.version = SnapshotWindow::open(c2);
        storage
            .apply(ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![renamed_package, renamed_importer],
                edges: vec![band_two_edge],
            })
            .await
            .expect("band 2 apply");

        let spelling = |page: &Page<SearchHit>| -> Vec<(String, String)> {
            page.items
                .iter()
                .map(|hit| (hit.name.to_string(), hit.kind.to_string()))
                .collect()
        };

        let at_or_before_c2 = Some(SnapshotPredicate::AtOrBefore(c2));
        let band_one = imports_find(&storage, Some(&scope), "glamour", at_or_before_c2)
            .await
            .expect("imports_find AtOrBefore band-1 name");
        assert_eq!(
            spelling(&band_one),
            vec![("early.rs".to_string(), "file.Source".to_string())],
            "the band-1 edge answers to the band-1 package name and carries the band-1 importer row"
        );

        let band_two = imports_find(&storage, Some(&scope), "glamour2", at_or_before_c2)
            .await
            .expect("imports_find AtOrBefore band-2 name");
        assert_eq!(
            spelling(&band_two),
            vec![("early2.rs".to_string(), "code.Module".to_string())],
            "the band-2 edge answers to the band-2 package name and carries the band-2 importer row"
        );

        let before_c2 = Some(SnapshotPredicate::Before(c2));
        assert_eq!(
            spelling(
                &imports_find(&storage, Some(&scope), "glamour", before_c2)
                    .await
                    .expect("imports_find Before band-1 name")
            ),
            vec![("early.rs".to_string(), "file.Source".to_string())],
            "only the band-1 edge opened strictly before band 2"
        );
        assert!(
            imports_find(&storage, Some(&scope), "glamour2", before_c2)
                .await
                .expect("imports_find Before band-2 name")
                .items
                .is_empty(),
            "the band-2 edge did not open before band 2, so its name answers nothing here"
        );

        // A range over closes, not opens: only the band-1 edge closed after
        // band 1, and its hit still carries the importer as it stood then.
        let closed_after_c1 = Some(SnapshotPredicate::ClosedAfter(c1));
        assert_eq!(
            spelling(
                &imports_find(&storage, Some(&scope), "glamour", closed_after_c1)
                    .await
                    .expect("imports_find ClosedAfter band-1 name")
            ),
            vec![("early.rs".to_string(), "file.Source".to_string())],
            "the band-1 edge closed at band 2 and hydrates at its own start"
        );
        assert!(
            imports_find(&storage, Some(&scope), "glamour2", closed_after_c1)
                .await
                .expect("imports_find ClosedAfter band-2 name")
                .items
                .is_empty(),
            "the band-2 edge is still open, so no close names it"
        );
    }

    /// The answer the STORAGE reads alone yield at `pin`: every importer of
    /// `import_name` whose `imports` edge and whose two endpoints the edge and
    /// node streams return at that same pin. The oracle [`imports_find`] must
    /// equal — the facet owes no band rule of its own.
    async fn storage_importers(
        storage: &SqliteStorage,
        scope: &Scope,
        import_name: &str,
        pin: Option<SnapshotPredicate>,
    ) -> Vec<NodeId> {
        let mut names: HashMap<NodeId, String> = HashMap::new();
        let mut nodes = storage.nodes(NodeQuery {
            scope: Some(scope.clone()),
            snapshot: pin,
            ..Default::default()
        });
        while let Some(node) = nodes.next().await {
            let node = node.expect("node row");
            names.insert(node.core.id, node.core.name.to_string());
        }

        let mut importers = Vec::new();
        let mut edges = storage.edges(EdgeQuery {
            scope: Some(scope.clone()),
            kinds: vec![IMPORTS_EDGE_KIND.into()],
            snapshot: pin,
            ..Default::default()
        });
        while let Some(edge) = edges.next().await {
            let edge = edge.expect("edge row");
            if names.get(&edge.to).map(String::as_str) == Some(import_name)
                && names.contains_key(&edge.from)
            {
                importers.push(edge.from);
            }
        }
        importers.sort();
        importers
    }

    async fn found_importers(
        storage: &SqliteStorage,
        scope: &Scope,
        import_name: &str,
        pin: Option<SnapshotPredicate>,
    ) -> Vec<NodeId> {
        let page = imports_find(storage, Some(scope), import_name, pin)
            .await
            .expect("imports_find");
        let mut ids: Vec<NodeId> = page.items.into_iter().map(|hit| hit.id).collect();
        ids.sort();
        ids
    }

    /// The facet answers exactly what storage answers, on all three pin shapes
    /// that differ. A WORKING `At` pin resolves the session's own overlay, so
    /// dropping it would call an importer absent that storage returns. A
    /// COMMITTED pin is another caller's question and never sees that overlay.
    /// A legacy band-0 RAW row (`version_start` below `SCALE`) reads as
    /// in-flight by the modulo yet is committed content storage deliberately
    /// KEEPS at a committed pin — the arm a Rust-side band predicate gets wrong.
    #[tokio::test]
    async fn imports_find_equals_the_storage_reads_at_a_working_pin_a_committed_pin_and_head() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let legacy_raw = Snapshot::new(7);
        let working = Snapshot::working(1, 1).unwrap();

        let opened_at = |n: Node, s: Snapshot| Node {
            version: SnapshotWindow::open(s),
            ..n
        };
        let package = opened_at(
            node(&artifact, "pkg-glamour", "code.Import", "glamour"),
            legacy_raw,
        );
        let legacy_importer = opened_at(
            node(&artifact, "legacy.rs", "file.Source", "legacy.rs"),
            legacy_raw,
        );
        let mut legacy_edge = imports_edge(scope.clone(), &legacy_importer, &package);
        legacy_edge.version = SnapshotWindow::open(legacy_raw);

        storage
            .apply(ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![package.clone(), legacy_importer.clone()],
                edges: vec![legacy_edge],
            })
            .await
            .expect("legacy apply");

        let wip = opened_at(node(&artifact, "wip.rs", "file.Source", "wip.rs"), working);
        let mut wip_edge = imports_edge(scope.clone(), &wip, &package);
        wip_edge.version = SnapshotWindow::open(working);
        storage
            .advance_working_set(vec![
                WorkingSetOp::Open(WorkingOpen {
                    position: hylla_test_support::fixtures::fixture_position(),
                    node: wip.clone(),
                }),
                WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
                    position: hylla_test_support::fixtures::fixture_position(),
                    edge: wip_edge,
                }),
            ])
            .await
            .expect("working open");

        let mut both = vec![legacy_importer.core.id.clone(), wip.core.id.clone()];
        both.sort();

        let at_working = Some(SnapshotPredicate::at(working));
        assert_eq!(
            storage_importers(&storage, &scope, "glamour", at_working).await,
            both,
            "storage resolves the session's own overlay alongside the legacy row"
        );
        assert_eq!(
            found_importers(&storage, &scope, "glamour", at_working).await,
            storage_importers(&storage, &scope, "glamour", at_working).await,
            "the facet is the storage read at a working pin"
        );

        let at_committed = Some(SnapshotPredicate::at(Snapshot::committed(2).unwrap()));
        assert_eq!(
            storage_importers(&storage, &scope, "glamour", at_committed).await,
            vec![legacy_importer.core.id.clone()],
            "storage keeps legacy band-0 raw committed content and drops the overlay"
        );
        assert_eq!(
            found_importers(&storage, &scope, "glamour", at_committed).await,
            storage_importers(&storage, &scope, "glamour", at_committed).await,
            "the facet is the storage read at a committed pin"
        );

        assert_eq!(
            storage_importers(&storage, &scope, "glamour", None).await,
            both,
            "HEAD is every open window"
        );
        assert_eq!(
            found_importers(&storage, &scope, "glamour", None).await,
            storage_importers(&storage, &scope, "glamour", None).await,
            "the facet is the storage read at HEAD"
        );
    }
}
