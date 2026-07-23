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
use hylla_model::{EdgeQuery, Node, NodeId, NodeQuery, Page, Scope, SearchHit, SnapshotPredicate};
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
/// layer (unit G14-B1), AND — when `snapshot` is `Some` — both endpoint nodes
/// are hydrated AS OF that same pin ([`hydrate_endpoint`]), never at HEAD: the
/// import-name match and the returned hit both read the row whose window
/// straddles the pin, so a rename / eviction / in-flight GDD working edit at a
/// later band can never leak its HEAD name into a pinned read (G14-B3
/// falsification). With `snapshot == None` the facet stays HEAD-resolved via
/// `Storage::get_node`.
///
/// For each matching edge this reads both endpoint nodes to confirm the
/// target's display name and to build the returned [`SearchHit`] from the
/// *importer's* real kind/name — a reverse lookup answers "who imports this",
/// so the importer node is what a caller wants back, not the edge or the
/// imported-package node itself.
///
/// Edge liveness is best-effort, not transactional with node liveness:
/// `hylla-storage-libsql`'s `apply()` evicts a file's *nodes* by closing their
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
        let target = match hydrate_endpoint(storage, &edge.scope, &edge.to, snapshot).await {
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
        let importer = match hydrate_endpoint(storage, &edge.scope, &edge.from, snapshot).await {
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
            // `hylla-storage-libsql/src/search.rs`'s own documented
            // limitation) — `None` here for the same honest reason.
            language: None,
            score: IMPORT_HIT_SCORE,
            // Import-facet projection carries no external-fact weight (this
            // path doesn't read the node's veracity column) — `None`.
            veracity: None,
        });
    }

    Ok(Page::complete(hits))
}

/// Hydrates endpoint node `id` in `scope`, honoring the temporal `pin`.
///
/// `None` → HEAD via [`Storage::get_node`] (the facet's documented HEAD
/// boundary — the row a live caller wants). `Some(at)` → the SAME honest
/// O(scope) bounded drain `hylla-mcp`'s `read_node_at` uses: the `nodes` stream
/// carries no id filter and `get_node` no snapshot arg, so the only pin-honoring
/// read is draining `nodes` under `at` + matching the id, skipping working-band
/// rows (`version_start.is_working()`) so a bound pinned read never surfaces
/// another session's in-flight GDD keystrokes. [`StorageError::NodeNotFound`]
/// when nothing matches — a dangling edge (endpoint evicted) or an endpoint that
/// did not exist at the pin — so the caller's existing skip arm handles it.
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
        if &node.core.id == id && !node.version.version_start.is_working() {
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
    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, HashHex, Locator, Node, NodeCore,
        NodeIdBuilder, Snapshot, SnapshotWindow,
    };
    use hylla_storage_libsql::LibsqlStorage;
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
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    /// Like [`node`] but with a real [`Locator`] whose `file_path` matches
    /// `file_path` — needed to reproduce the dangling-edge eviction path,
    /// which is keyed on `nodes.file_path` (`hylla-storage-libsql`'s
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
            },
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
            version: SnapshotWindow::open(Snapshot::new(1)),
        }
    }

    async fn store() -> LibsqlStorage {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    #[tokio::test]
    async fn imports_find_returns_the_importer_of_a_named_package() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let importer = node(&artifact, "main.rs", "code.File", "main.rs");
        let package = node(&artifact, "pkg-glamour", "code.Import", "glamour");
        let edge = imports_edge(scope.clone(), &importer, &package);

        storage
            .apply(ChangeSet {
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

        let importer = node(&artifact, "other.rs", "code.File", "other.rs");
        let unrelated_package = node(&artifact, "pkg-serde", "code.Import", "serde");
        let edge = imports_edge(scope.clone(), &importer, &unrelated_package);

        storage
            .apply(ChangeSet {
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
            version: SnapshotWindow::open(Snapshot::new(1)),
        };

        storage
            .apply(ChangeSet {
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
        let evicted_importer = node_with_locator(&artifact, "main.rs", "code.File", "main.rs");
        let live_importer = node(&artifact, "other.rs", "code.File", "other.rs");
        let package = node(&artifact, "pkg-glamour", "code.Import", "glamour");
        let evicted_edge = imports_edge(scope.clone(), &evicted_importer, &package);
        let live_edge = imports_edge(scope.clone(), &live_importer, &package);

        storage
            .apply(ChangeSet {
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

    /// Unit G14-B1: the imports facet must apply the temporal pin to its EDGE
    /// stream, not silently read HEAD. An `imports` edge that only opens at
    /// committed band 2 must be INVISIBLE to an `At(committed(1))` read (it did
    /// not exist yet at snapshot 1) yet VISIBLE at HEAD.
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
        let importer = at_c2(node(&artifact, "main.rs", "code.File", "main.rs"));
        let package = at_c2(node(&artifact, "pkg-glamour", "code.Import", "glamour"));
        let mut edge = imports_edge(scope.clone(), &importer, &package);
        edge.version = SnapshotWindow::open(c2);

        storage
            .apply(ChangeSet {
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
}
