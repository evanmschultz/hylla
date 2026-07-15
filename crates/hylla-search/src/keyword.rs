//! The top-level [`search`] entry point: a thin projection over
//! [`hylla_storage::Storage::search`] that applies the imports facet, the
//! qualified-identifier query-narrowing + ranking bias, and hands back the
//! adapter's own truncation/cursor contract untouched.
//!
//! "Thin" is load-bearing here (`docs/MVP_BUILD_PLAN.md` U4.1: "thin
//! projection over `Storage::search`"): this module does not reimplement
//! keyword ranking (bm25 stays the adapter's job) or invent its own paging —
//! it only decides WHAT query text to send and HOW to reorder what comes
//! back.

use hylla_model::{Page, SearchHit, SearchQuery};
use hylla_storage::Storage;

use crate::{SearchError, imports, rank};

/// Runs `query` against `storage`, applying (in order):
///
/// 1. **Imports facet dispatch** — if `query.imports` is set, this is a
///    dedicated import-site lookup (SPEC §5.9), never a free-text search:
///    delegates entirely to [`imports::imports_find`], ignoring
///    `query.query`. [`imports::imports_find`] has no `kind` parameter of its
///    own (out of that unit's file scope), so `query.kind`, if set, is
///    applied here as a strict post-filter on the facet's own result —
///    still an exact-match exclusion, never a ranking boost.
/// 2. **Qualified-identifier narrowing** — otherwise, if `query.query` looks
///    like a qualified reference (`pkg.Foo`, `pkg::Foo`), the text actually
///    sent to the storage adapter is narrowed to the last segment (`Foo`) —
///    the identifier itself is what the keyword index can usefully match,
///    not the punctuated qualifier a caller wrote it with. `query.kind` is
///    passed straight through on `inner_query`, so the storage adapter
///    applies it as its own strict `WHERE`-clause filter (see
///    `hylla_storage_libsql::search`) rather than this layer reimplementing
///    it as a boost.
/// 3. **Reranking** — [`rank::rerank`] reorders the returned page's items by
///    the original (unnarrowed) query text, applying the exact-match /
///    qualified-segment / behavior-over-data-carrier biases.
///
/// The returned [`Page`]'s `truncated`/`next_cursor` are the adapter's own —
/// this function never re-truncates or hides them. `query.after` (a caller
/// resuming a previously-truncated page) is likewise passed straight through
/// on `inner_query` untouched — only the storage adapter that minted the
/// cursor knows how to interpret it.
///
/// `query.snapshot` (the temporal pin, unit G14-B1) rides through on
/// `inner_query.clone()` for the FTS branch and is handed to
/// [`imports::imports_find`] for the facet branch — threaded unchanged, never
/// re-defaulted to HEAD in this layer.
///
/// # Errors
/// Propagates any [`hylla_storage::StorageError`] from the underlying
/// `Storage::search`/imports-facet call.
pub async fn search(
    storage: &dyn Storage,
    query: SearchQuery,
) -> Result<Page<SearchHit>, SearchError> {
    if let Some(import_name) = query.imports.as_deref() {
        // Thread the temporal pin through unchanged (no re-defaulting): the
        // imports facet applies it to its edge stream, same as the FTS branch
        // below carries `query.snapshot` on `inner_query` (unit G14-B1).
        let mut page =
            imports::imports_find(storage, query.scope.as_ref(), import_name, query.snapshot)
                .await?;
        if let Some(kind) = query.kind.as_deref() {
            page.items.retain(|hit| hit.kind.as_str() == kind);
        }
        return Ok(page);
    }

    let segments = rank::tokenize_qualified(&query.query);
    let effective_query = match segments.len() {
        0 | 1 => query.query.clone(),
        _ => segments
            .last()
            .expect("segments.len() > 1 guarantees a last element")
            .to_string(),
    };

    let mut inner_query = query.clone();
    inner_query.query = effective_query;

    let mut page = storage.search(inner_query).await?;
    page.items = rank::rerank(page.items, &query.query);
    Ok(page)
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotPredicate,
        SnapshotWindow,
    };
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/keyword-fixture", "main").unwrap()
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
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    async fn store() -> LibsqlStorage {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .ensure_search_schema()
            .await
            .expect("ensure_search_schema");
        storage
    }

    #[tokio::test]
    async fn search_beats_naive_substring_ranking_on_an_exact_name_match() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        // A decoy whose name only contains "distinctivesearchtarget" as a
        // substring amid unrelated tokens, vs. the exact node the query
        // names — a naive substring scan has no principled way to prefer
        // one over the other; ranked search must put the exact node first.
        let decoy = node(
            &artifact,
            "decoy.rs",
            "code.Function",
            "prefix distinctivesearchtarget suffix noise words",
        );
        let target = node(
            &artifact,
            "target.rs",
            "code.Function",
            "distinctivesearchtarget",
        );

        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![decoy.clone(), target.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let query = SearchQuery {
            query: "distinctivesearchtarget".to_string(),
            scope: Some(scope),
            ..Default::default()
        };
        let page = search(&storage, query).await.expect("search");
        assert!(!page.items.is_empty());
        assert_eq!(
            page.items[0].id, target.core.id,
            "the exact-name match must rank first, beating the longer decoy"
        );
    }

    #[tokio::test]
    async fn search_narrows_a_qualified_identifier_to_its_last_segment() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let target = node(&artifact, "handler.rs", "code.Function", "HandleRequest");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![target.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        // "pkg.HandleRequest" as a literal FTS phrase would not match a node
        // named just "HandleRequest" — qualified-identifier narrowing must
        // extract "HandleRequest" before querying the adapter.
        let query = SearchQuery {
            query: "pkg.HandleRequest".to_string(),
            scope: Some(scope),
            ..Default::default()
        };
        let page = search(&storage, query).await.expect("search");
        assert!(
            page.items.iter().any(|hit| hit.id == target.core.id),
            "qualified reference must recall the identifier it names"
        );
    }

    /// The bake-off bug this unit fixes: two nodes matching the same query
    /// text at different kinds must not both surface once `kind` narrows the
    /// request — this is a strict exclusion, never a ranking boost.
    #[tokio::test]
    async fn search_with_a_kind_filter_returns_only_that_exact_kind() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let struct_node = node(
            &artifact,
            "struct.rs",
            "code.struct_item",
            "kindfilterprobe",
        );
        let fn_node = node(&artifact, "fn.rs", "code.function_item", "kindfilterprobe");

        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![struct_node.clone(), fn_node.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let query = SearchQuery {
            query: "kindfilterprobe".to_string(),
            kind: Some("code.struct_item".into()),
            scope: Some(scope),
            ..Default::default()
        };
        let page = search(&storage, query).await.expect("kind-filtered search");
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, struct_node.core.id);
        assert_eq!(page.items[0].kind.as_str(), "code.struct_item");
    }

    /// The imports facet has no `kind` parameter of its own — `kind` must
    /// still apply as a strict post-filter on that branch.
    #[tokio::test]
    async fn search_kind_filter_also_applies_to_the_imports_facet_branch() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let importer = node(&artifact, "main.rs", "code.File", "main.rs");
        let package = node(&artifact, "pkg-glamour", "code.Import", "glamour");
        let edge = hylla_model::Edge {
            from: importer.core.id.clone(),
            to: package.core.id.clone(),
            edge_family: hylla_model::EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: scope.clone(),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: hylla_model::ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        };
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![importer.clone(), package],
                edges: vec![edge],
            })
            .await
            .expect("apply");

        let query = SearchQuery {
            query: "irrelevant".to_string(),
            imports: Some("glamour".into()),
            kind: Some("code.Class".into()),
            scope: Some(scope),
            ..Default::default()
        };
        let page = search(&storage, query)
            .await
            .expect("kind-filtered imports search");
        assert!(
            page.items.is_empty(),
            "the importer's real kind (code.File) must be excluded by an unrelated kind filter"
        );
    }

    #[tokio::test]
    async fn search_dispatches_the_imports_facet_instead_of_free_text() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let importer = node(&artifact, "main.rs", "code.File", "main.rs");
        let package = node(&artifact, "pkg-glamour", "code.Import", "glamour");
        let edge = hylla_model::Edge {
            from: importer.core.id.clone(),
            to: package.core.id.clone(),
            edge_family: hylla_model::EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: scope.clone(),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: hylla_model::ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        };
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![importer.clone(), package],
                edges: vec![edge],
            })
            .await
            .expect("apply");

        let query = SearchQuery {
            query: "irrelevant free text".to_string(),
            imports: Some("glamour".into()),
            scope: Some(scope),
            ..Default::default()
        };
        let page = search(&storage, query).await.expect("search");
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, importer.core.id);
    }

    #[tokio::test]
    async fn search_threads_the_after_cursor_through_to_the_storage_adapter() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let total = 25;
        let mut nodes = Vec::with_capacity(total);
        for i in 0..total {
            let mut n = node(
                &artifact,
                &format!("cursorthread{i}.rs"),
                "code.Function",
                "x",
            );
            n.core.name = "cursorthreadtargetterm".into();
            nodes.push(n);
        }
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes,
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let query = SearchQuery {
            query: "cursorthreadtargetterm".to_string(),
            scope: Some(scope.clone()),
            ..Default::default()
        };
        let page1 = search(&storage, query).await.expect("page 1");
        assert!(page1.truncated);
        let cursor = page1.next_cursor.clone().expect("cursor");

        let query2 = SearchQuery {
            query: "cursorthreadtargetterm".to_string(),
            scope: Some(scope),
            after: Some(cursor),
            ..Default::default()
        };
        let page2 = search(&storage, query2).await.expect("page 2");
        assert!(!page2.truncated, "the remaining 5 rows fit on page 2");
        assert_eq!(page2.items.len(), 5);

        let page1_ids: std::collections::HashSet<_> =
            page1.items.iter().map(|h| h.id.clone()).collect();
        assert!(
            page2.items.iter().all(|h| !page1_ids.contains(&h.id)),
            "the thin `hylla_search::search` wrapper must not skip or repeat rows across a cursor-resumed page"
        );
    }

    #[tokio::test]
    async fn search_hits_carry_a_present_language_field() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let target = node(&artifact, "probe.rs", "code.Function", "languagefieldprobe");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![target],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let query = SearchQuery {
            query: "languagefieldprobe".to_string(),
            scope: Some(scope),
            ..Default::default()
        };
        let page = search(&storage, query).await.expect("search");
        assert_eq!(page.items.len(), 1);
        // The field is present on every hit (compiles, always readable) even
        // though this adapter has no language data to populate it with yet —
        // see `hylla-storage-libsql/src/search.rs`'s documented limitation.
        assert_eq!(page.items[0].language, None);
    }

    /// Unit G14-B1: the thin `hylla_search::search` FTS projection must thread
    /// `query.snapshot` down to `Storage::search`, not silently read HEAD. One
    /// identity, two committed windows sharing FTS token `temporaltok`: `None`
    /// sees the latest window, `At(committed(1))` sees window 1 and NOT
    /// window 2's content.
    #[tokio::test]
    async fn search_threads_the_snapshot_pin_to_the_storage_adapter() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let versioned = |snap: Snapshot, label: &str| Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact)
                    .segment("temporaltarget")
                    .build(),
                scope: scope.clone(),
                kind: "code.Function".into(),
                name: format!("temporaltok {label}").into(),
                locator: None,
                content: None,
                veracity: None,
            },
            version: SnapshotWindow::open(snap),
            enrichment: None,
        };

        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        for node in [versioned(c1, "versionone"), versioned(c2, "versiontwo")] {
            storage
                .apply(ChangeSet {
                    scope: scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![node],
                    edges: Vec::new(),
                })
                .await
                .expect("apply");
        }

        let names = |pred: Option<SnapshotPredicate>| {
            let storage = &storage;
            let scope = scope.clone();
            async move {
                let page = search(
                    storage,
                    SearchQuery {
                        query: "temporaltok".to_string(),
                        scope: Some(scope),
                        snapshot: pred,
                        ..Default::default()
                    },
                )
                .await
                .expect("search");
                page.items
                    .iter()
                    .map(|h| h.name.to_string())
                    .collect::<Vec<_>>()
            }
        };

        assert_eq!(
            names(None).await,
            vec!["temporaltok versiontwo"],
            "HEAD sees the latest committed window"
        );
        assert_eq!(
            names(Some(SnapshotPredicate::At(c1))).await,
            vec!["temporaltok versionone"],
            "the snapshot pin must reach the adapter — At(1) sees window 1, not window 2"
        );
    }
}
