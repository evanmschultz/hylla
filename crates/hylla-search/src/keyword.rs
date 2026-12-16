//! The top-level [`search`] entry point: a thin projection over
//! [`hylla_storage::Storage::search`] that applies the imports facet, the
//! qualified-identifier query-narrowing + ranking bias, and hands back the
//! adapter's own truncation/cursor contract untouched.
//!
//! "Thin" is load-bearing here: this module does not reimplement
//! keyword ranking (bm25 stays the adapter's job) or invent its own paging —
//! it only decides WHAT query text to send and HOW to reorder what comes
//! back.

use hylla_model::{NodeId, Page, SearchHit, SearchQuery, Snapshot};
use hylla_storage::Storage;

use crate::rank::BlendWeights;
use crate::{SearchError, imports, rank};

/// Runs `query` against `storage`, applying (in order):
///
/// 1. **Imports facet dispatch** — if `query.imports` is set, this is a
///    dedicated import-site lookup, never a free-text search:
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
///    `hylla_storage_sqlite::search`) rather than this layer reimplementing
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
/// `query.snapshot` (the temporal pin) rides through on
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
        // below carries `query.snapshot` on `inner_query`.
        let mut page =
            imports::imports_find(storage, query.scope.as_ref(), import_name, query.snapshot)
                .await?;
        if let Some(kind) = query.kind.as_deref() {
            page.items.retain(|hit| hit.kind.as_str() == kind);
        }
        return Ok(page);
    }

    let mut page = storage.search(narrowed(&query)).await?;
    page.items = rank::rerank(page.items, &query.query);
    Ok(page)
}

/// Fetches every candidate for a whole-result blend. Keep the requested
/// ranking blocks: stable ties after blending depend on their order. A wide
/// storage page avoids repeating the same full-text match for each block.
///
/// # Errors
/// Propagates storage and import lookup failures.
pub async fn all_candidates(
    storage: &dyn Storage,
    query: SearchQuery,
) -> Result<Vec<SearchHit>, SearchError> {
    if query.imports.is_some() {
        return Ok(search(storage, query).await?.items);
    }
    let mut raw = narrowed(&query);
    raw.page_rows = Some(std::num::NonZeroU32::MAX);
    let mut page = storage.search(raw.clone()).await?;
    let mut hits = page.items;
    while let Some(cursor) = page.next_cursor {
        raw.after = Some(cursor);
        page = storage.search(raw.clone()).await?;
        if page.items.is_empty() {
            break;
        }
        hits.extend(page.items);
    }
    let block = query
        .page_rows
        .map_or(usize::MAX, |rows| rows.get() as usize);
    for chunk in hits.chunks_mut(block) {
        rank::rerank_page(chunk, &query.query);
    }
    Ok(hits)
}

/// The query text the keyword index is actually sent: a qualified reference
/// (`pkg.Foo`, `pkg::Foo`) narrows to its last segment, the identifier the index
/// can match. Every other field rides through unchanged.
pub(crate) fn narrowed(query: &SearchQuery) -> SearchQuery {
    let segments = rank::tokenize_qualified(&query.query);
    let mut inner = query.clone();
    if segments.len() > 1 {
        inner.query = segments
            .last()
            .expect("segments.len() > 1 guarantees a last element")
            .to_string();
    }
    inner
}

/// [`search`] plus the rest of the ranking pipeline: the adapter's relevance is
/// normalised onto the shared range, fused, blended with veracity and
/// activation, then handed to the exploration stage.
///
/// **A BOUNDED PASS: THE DECLARED DEPTH OF THIS LEG IS THE ADAPTER'S OWN PAGE,
/// and that is a real limit on exploration here.** `retrieve_depth` does NOT
/// apply on this leg — it widens the vector leg only. Widening the read past the caller's limit
/// would strand `next_cursor`: only the adapter that minted a cursor can
/// interpret it, so a page cut back after a wider read would hand out a
/// resume token pointing past rows this leg dropped. The exploration stage
/// therefore re-orders the tail of the page the adapter returned rather than
/// drawing on candidates below it, which is a narrower exploration than the
/// vector leg's.
///
/// A SEPARATE entry point, not a change to [`search`]'s signature, because the
/// blend needs tuning parameters (`weights`) and a recency reference (`now`)
/// the plain FTS callers (e.g. the FE devserver) neither have nor should be
/// forced to resolve — the MCP search leg, which owns the config cascade and
/// the resolved read pin, is the one caller that wires the weighted rank (and,
/// on top of THIS, the OQ8 reinforce-on-served write — this function itself
/// only READS activations, never records them, so it can never perturb the
/// usage signal it ranks by).
///
/// The blend reorders WITHIN the page the adapter already ranked+truncated:
/// each [`SearchHit`] carries its `veracity` (projected pin-bounded by the FTS
/// adapter), so no per-hit node refetch is needed; a hit the adapter's own
/// limit elided is simply not in `page.items` and is neither blended nor
/// (upstream) reinforced. `query.snapshot`/`after` thread through [`search`]
/// unchanged; `now` is the caller's resolved read pin, the recency origin the
/// activation decay measures from.
///
/// # Errors
/// Propagates any [`hylla_storage::StorageError`] from the FTS read, the
/// `activations` batch, or the corpus-wide UCB trial count (an adapter with no
/// activation side-table fails LOUD as
/// [`hylla_storage::StorageError::ActivationUnsupported`] — never a silent
/// unblended fallthrough, and never a blend missing its exploration term).
pub async fn search_weighted(
    storage: &dyn Storage,
    query: SearchQuery,
    weights: &BlendWeights,
    now: Snapshot,
) -> Result<Page<SearchHit>, SearchError> {
    let mut page = search(storage, query).await?;
    if page.items.is_empty() {
        // No hits ⇒ nothing to blend, and skip the activation round-trip.
        return Ok(page);
    }
    let ids: Vec<NodeId> = page.items.iter().map(|hit| hit.id.clone()).collect();
    let activations = storage.activations(&ids).await?;
    let total_retrievals = storage.total_retrievals().await?;
    let staged = rank::Normalized::from_relevance(
        std::mem::take(&mut page.items),
        weights.relevance_half_saturation,
        weights.base_scale,
    );
    let served = staged.len();
    let blended = rank::blend(staged, &activations, weights, now);
    page.items = rank::explore(blended, served, &activations, total_retrievals, weights);
    Ok(page)
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotPredicate,
        SnapshotWindow,
    };
    use hylla_storage_sqlite::SqliteStorage;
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
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
            position: None,
        }
    }

    async fn store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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

        let importer = node(&artifact, "main.rs", "file.Source", "main.rs");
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
            span: None,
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
            "the importer's real kind (file.Source) must be excluded by an unrelated kind filter"
        );
    }

    #[tokio::test]
    async fn search_dispatches_the_imports_facet_instead_of_free_text() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let importer = node(&artifact, "main.rs", "file.Source", "main.rs");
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
            span: None,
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
        // see `hylla-storage-sqlite/src/search.rs`'s documented limitation.
        assert_eq!(page.items[0].language, None);
    }

    /// The thin `hylla_search::search` FTS projection must thread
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
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(snap),
            enrichment: None,
            position: None,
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

    use crate::rank::shipped_default_weights as blend_w;

    /// Wt4 write-isolation: `search_weighted` only READS the activation
    /// side-table to rank — it must NEVER record usage (the OQ8 reinforce hook
    /// lives one layer up, in the MCP search tool, on SERVED ids). After a
    /// weighted search the table stays empty, so a plain `hylla-search` caller
    /// (e.g. the FE devserver) can never silently reinforce.
    #[tokio::test]
    async fn search_weighted_reads_activation_but_records_nothing() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let target = node(
            &artifact,
            "probe.rs",
            "code.Function",
            "weightedisolationprobe",
        );
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![target.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let query = SearchQuery {
            query: "weightedisolationprobe".to_string(),
            scope: Some(scope),
            ..Default::default()
        };
        let page = search_weighted(&storage, query, &blend_w(), Snapshot::new(1))
            .await
            .expect("weighted search");
        assert_eq!(page.items.len(), 1, "the target must still surface");

        // The activation table has no row for the served id — reads never write.
        let acts = storage
            .activations(std::slice::from_ref(&target.core.id))
            .await
            .expect("activations read");
        assert!(
            acts.is_empty(),
            "search_weighted must not reinforce — recorded {} rows",
            acts.len()
        );
    }

    /// Wt4 isolation: the plain (unweighted) `search` entry never touches the
    /// activation side-table at all — no blend, no read, no write.
    #[tokio::test]
    async fn plain_search_never_records_activation() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let target = node(&artifact, "p.rs", "code.Function", "plainisolationprobe");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![target.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let query = SearchQuery {
            query: "plainisolationprobe".to_string(),
            scope: Some(scope),
            ..Default::default()
        };
        let page = search(&storage, query).await.expect("plain search");
        assert_eq!(page.items.len(), 1);

        let acts = storage
            .activations(std::slice::from_ref(&target.core.id))
            .await
            .expect("activations read");
        assert!(acts.is_empty(), "plain search must not reinforce");
    }

    /// Wt4 end-to-end over real SQLite: a retracted node (`veracity 0.0`,
    /// written via `apply` so it is time-travelled) ranks BELOW an
    /// equal-relevance clean node once the blend gates it.
    #[tokio::test]
    async fn search_weighted_suppresses_a_retracted_node_below_a_clean_one() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        // Identical FTS text ⇒ identical bm25 relevance; veracity is the only
        // differentiator the blend can key on.
        let mut retracted = node(
            &artifact,
            "retracted.rs",
            "code.Function",
            "veracityblendterm",
        );
        retracted.core.veracity = Some(0.0);
        let clean = node(&artifact, "clean.rs", "code.Function", "veracityblendterm");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![retracted.clone(), clean.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let query = SearchQuery {
            query: "veracityblendterm".to_string(),
            scope: Some(scope),
            ..Default::default()
        };
        let page = search_weighted(&storage, query, &blend_w(), Snapshot::new(1))
            .await
            .expect("weighted search");
        assert_eq!(page.items.len(), 2);
        assert_eq!(
            page.items[0].id, clean.core.id,
            "the clean node must outrank the retracted (veracity 0) one"
        );
        assert_eq!(page.items[1].id, retracted.core.id);
    }

    /// Over real SQLite WITH recorded usage: the exploration bonus must not
    /// resurrect a retracted node. A retraction makes a node never-served, and
    /// never-served draws the largest finite UCB bid, so an ungated additive
    /// term would rank withdrawn content ABOVE a served live hit.
    ///
    /// `ucb_c` is operator-declared and unbounded above, so the gate must hold
    /// at ANY declared coefficient — this one is large enough that exploration
    /// dominates the adapter's bm25 relevance, the regime where an ungated term
    /// actually inverts the order.
    #[tokio::test]
    async fn search_weighted_keeps_a_retracted_node_under_a_served_one_despite_exploration() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let mut retracted = node(&artifact, "retracted.rs", "code.Function", "ucbgateterm");
        retracted.core.veracity = Some(0.0);
        let live = node(&artifact, "live.rs", "code.Function", "ucbgateterm");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![retracted.clone(), live.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        // Only the live node has usage, so total_retrievals > 0 and the
        // never-served retracted node draws the maximal bonus.
        storage
            .record_activation(&vec![live.core.id.clone(); 50], Snapshot::new(1))
            .await
            .expect("record_activation");

        let weights = crate::rank::BlendWeights {
            ucb_c: hylla_model::NonNegativeWeight::new(100.0).unwrap(),
            ..blend_w()
        };
        let query = SearchQuery {
            query: "ucbgateterm".to_string(),
            scope: Some(scope),
            ..Default::default()
        };
        let page = search_weighted(&storage, query, &weights, Snapshot::new(1))
            .await
            .expect("weighted search");
        assert_eq!(page.items.len(), 2);
        assert_eq!(
            page.items[0].id, live.core.id,
            "the served live node must outrank the retracted one"
        );
        assert_eq!(page.items[1].id, retracted.core.id);
        assert!(
            page.items[1].score < page.items[0].score,
            "retracted {} must score strictly under live {}",
            page.items[1].score,
            page.items[0].score
        );
    }

    /// Seeds a corpus of `count` distinct nodes sharing one query term, with
    /// deliberately varied body lengths and term repetition so the adapter's
    /// bm25 spreads them across a wide relevance range rather than tying.
    async fn seed_spread(storage: &SqliteStorage, scope: &Scope, term: &str, count: usize) {
        let artifact = artifact();
        let filler = [
            "resolve",
            "cascade",
            "storage",
            "snapshot",
            "embedding",
            "activation",
            "veracity",
            "ingest",
            "workflow",
            "harness",
        ];
        let mut nodes = Vec::with_capacity(count);
        for i in 0..count {
            // No name equals the query text, so every hit stays in the blended
            // tier and the tier order cannot stand in for the score order.
            let mut n = node(
                &artifact,
                &format!("spread{i}.rs"),
                if i % 2 == 0 {
                    "code.Function"
                } else {
                    "code.Struct"
                },
                &format!("spreadsym{i}"),
            );
            let repeats = i % 7 + 1;
            let body: String = std::iter::repeat_n(term, repeats)
                .chain((0..(i % 11)).map(|j| filler[(i + j) % filler.len()]))
                .collect::<Vec<_>>()
                .join(" ");
            n.core.content = Some(body);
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
    }

    /// The regression bar, executable rather than argued: with no
    /// exact match and no activations, the weighted order must equal the
    /// unweighted adapter order.
    ///
    /// `search` is the unranked leg and this change does not touch it, so it IS
    /// the before-picture. The bar holds because the normalisation is strictly
    /// increasing and, absent activations, every hit takes the same `r` and the
    /// same `g` — so nothing the pipeline multiplies in can reorder a pair.
    #[tokio::test]
    async fn no_exact_match_and_no_activations_leaves_the_adapter_order_untouched() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        seed_spread(&storage, &scope, "regressionbarterm", 120).await;

        let query = || SearchQuery {
            query: "regressionbarterm".to_string(),
            scope: Some(scope.clone()),
            ..Default::default()
        };
        let plain = search(&storage, query()).await.expect("plain");
        let weighted = search_weighted(&storage, query(), &blend_w(), Snapshot::new(1))
            .await
            .expect("weighted");

        assert!(
            plain.items.len() >= 20,
            "precondition: a page wide enough for an order to move, got {}",
            plain.items.len()
        );
        assert_eq!(
            storage.total_retrievals().await.expect("trials"),
            0,
            "precondition: the corpus really has no activations"
        );
        let names = |page: &Page<SearchHit>| {
            page.items
                .iter()
                .map(|h| h.name.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&plain), names(&weighted));
        assert!(
            weighted.items.iter().all(|h| h.explored.is_none()),
            "nothing may be reported as explored when the corpus has no trials"
        );
    }

    /// The keyword leg's exploration at a corpus size far past the `N ≈ 340`
    /// where the additive term used to swamp the vector leg's whole range.
    ///
    /// Exploration is now a STAGE, so it is neither negligible here nor
    /// dominant anywhere: it owns the declared tail of the served window and
    /// nothing above it, and every pick says it was one.
    #[tokio::test]
    async fn at_a_large_trial_count_exploration_owns_the_tail_and_reports_itself() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        seed_spread(&storage, &scope, "explorationtailterm", 40).await;

        let query = || SearchQuery {
            query: "explorationtailterm".to_string(),
            scope: Some(scope.clone()),
            ..Default::default()
        };
        let plain = search(&storage, query()).await.expect("plain");
        let served = plain.items.len();
        assert!(served >= 8, "precondition: a tail to explore, got {served}");

        // Every hit but the LAST-ranked one is heavily served, so the one
        // never-served node carries the only non-trivial exploration bid and
        // `N` lands far past the measured 340.
        let cold = plain.items.last().expect("a last hit").id.clone();
        let warm: Vec<hylla_model::NodeId> = plain
            .items
            .iter()
            .filter(|h| h.id != cold)
            .flat_map(|h| std::iter::repeat_n(h.id.clone(), 50))
            .collect();
        storage
            .record_activation(&warm, Snapshot::new(1))
            .await
            .expect("record_activation");
        let trials = storage.total_retrievals().await.expect("trials");
        assert!(
            trials > 340,
            "precondition: past the measured inversion point, got {trials}"
        );

        let weighted = search_weighted(&storage, query(), &blend_w(), Snapshot::new(1))
            .await
            .expect("weighted");
        #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
        let reserved = (served as f64 * blend_w().explore_tail_fraction.get()) as usize;
        let head = served - reserved;
        let cold_rank = weighted
            .items
            .iter()
            .position(|h| h.id == cold)
            .expect("the cold node is still served");
        assert_eq!(
            cold_rank, head,
            "the never-served node must take the first reserved position"
        );
        assert_eq!(
            weighted.items[cold_rank].explored,
            Some(true),
            "an exploration pick a caller cannot detect is a silent cap"
        );
        assert!(
            weighted.items[..head].iter().all(|h| h.explored.is_none()),
            "exploration must not reach above the reserved tail"
        );
        let plain_head: Vec<_> = plain.items[..head].iter().map(|h| h.id.clone()).collect();
        let weighted_head: Vec<_> = weighted.items[..head]
            .iter()
            .map(|h| h.id.clone())
            .collect();
        assert_eq!(
            plain_head, weighted_head,
            "the relevance positions above the tail are not exploration's to touch"
        );
    }

    /// The normalisation bound is DECLARED, so a hit's score reads that hit
    /// alone: the same node returned by two queries carries the same number.
    ///
    /// A bound taken from the returned page — its max, its min, its spread — is
    /// the published failure, and it is invisible to any
    /// test whose corpus is uniform, because a page-relative rescale preserves
    /// order there. Two pages of DIFFERENT composition are what expose it.
    #[tokio::test]
    async fn a_hits_score_is_the_same_on_two_pages_of_different_composition() {
        let storage = store().await;
        let term = "declaredboundterm";
        let quiet_artifact = artifact();
        let loud_artifact =
            ArtifactRef::new("github.com/hylla-io/keyword-fixture-loud", "main").unwrap();
        let quiet_scope = Scope::Artifact(quiet_artifact.clone());

        let mut quiet = node(&quiet_artifact, "quiet.rs", "code.Function", "quietsym");
        quiet.core.content = Some(format!(
            "{term} appearing exactly once in a long body of otherwise unrelated \
             filler words that dilute it considerably"
        ));
        let mut loud = node(&loud_artifact, "loud.rs", "code.Function", "loudsym");
        loud.core.content = Some(std::iter::repeat_n(term, 20).collect::<Vec<_>>().join(" "));
        storage
            .apply(ChangeSet {
                scope: quiet_scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![quiet.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply quiet");
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(loud_artifact.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![loud.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply loud");

        let run = |scope: Option<Scope>| {
            let storage = &storage;
            async move {
                search_weighted(
                    storage,
                    SearchQuery {
                        query: term.to_string(),
                        scope,
                        ..Default::default()
                    },
                    &blend_w(),
                    Snapshot::new(1),
                )
                .await
                .expect("weighted")
            }
        };
        let alone = run(Some(quiet_scope)).await;
        let together = run(None).await;
        assert_eq!(alone.items.len(), 1, "control: the quiet hit pages alone");
        assert_eq!(
            together.items.len(),
            2,
            "control: the second page really has a louder companion"
        );
        let quiet_alone = alone.items[0].score;
        let quiet_together = together
            .items
            .iter()
            .find(|h| h.id == quiet.core.id)
            .expect("the quiet hit is on both pages")
            .score;
        assert_eq!(
            quiet_alone, quiet_together,
            "the bound must not be read off the page"
        );
    }

    /// Over real SQLite: an exact name match wins on TIER.
    ///
    /// The proof that no number did it is that the exact hit's own blended
    /// score is STRICTLY LOWER than the decoy it beats. A `+100` bonus could
    /// only ever have produced the opposite — a higher number — and would have
    /// lost the day some legitimate relevance passed the constant.
    #[tokio::test]
    async fn an_exact_name_match_outranks_a_higher_scoring_hit_on_tier_not_on_a_number() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let term = "tierproofterm";
        // A short body repeating the term against a corpus that mostly does not
        // carry it — the measured shape of a HIGH relevance score.
        let mut loud = node(&artifact, "loud.rs", "code.Function", "loudneighbour");
        loud.core.content = Some(std::iter::repeat_n(term, 12).collect::<Vec<_>>().join(" "));
        let mut exact = node(&artifact, "exact.rs", "code.Function", term);
        exact.core.content = Some(format!(
            "{term} once among a great many entirely unrelated filler words placed here \
             so the body is long and the single occurrence carries little weight at all"
        ));
        let mut nodes = vec![loud.clone(), exact.clone()];
        for i in 0..200usize {
            let mut filler = node(
                &artifact,
                &format!("tierfill{i}.rs"),
                "code.Function",
                &format!("tierfill{i}"),
            );
            filler.core.content = Some("unrelated filler words carrying no query term".repeat(3));
            nodes.push(filler);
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

        let raw = storage
            .search(SearchQuery {
                query: term.to_string(),
                scope: Some(scope.clone()),
                ..Default::default()
            })
            .await
            .expect("adapter search");
        let score_of = |id: &hylla_model::NodeId| {
            raw.items
                .iter()
                .find(|h| &h.id == id)
                .expect("hit present")
                .score
        };
        assert!(
            score_of(&loud.core.id) > score_of(&exact.core.id),
            "precondition: relevance alone puts the decoy first, {} vs {}",
            score_of(&loud.core.id),
            score_of(&exact.core.id)
        );

        let page = search_weighted(
            &storage,
            SearchQuery {
                query: term.to_string(),
                scope: Some(scope),
                ..Default::default()
            },
            &blend_w(),
            Snapshot::new(1),
        )
        .await
        .expect("weighted");
        assert_eq!(page.items[0].id, exact.core.id);
        assert_eq!(page.items[0].match_tier, hylla_model::MatchTier::ExactQuery);
        assert!(
            page.items[0].score < page.items[1].score,
            "the tier must win on tier, not on a bigger number: exact {} vs decoy {}",
            page.items[0].score,
            page.items[1].score
        );
    }

    /// The keyword search every client calls, weighted or plain, leaves out
    /// the background kinds, lock files and packages, unless its kind filter
    /// names one, and finds the code symbol that shares the package's name
    /// either way.
    #[tokio::test]
    async fn a_keyword_search_leaves_out_lock_files_and_packages_unless_its_kind_names_them() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut lock_file = node(
            &artifact,
            "Cargo.lock",
            "build.Lockfile.Cargo",
            "Cargo.lock",
        );
        lock_file.core.content = Some("name = \"serde\"".into());
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![
                    node(&artifact, "serde.rs", "code.function_item", "serde"),
                    node(
                        &artifact,
                        "deps-package/cargo/serde@1.0.0",
                        "deps.Package.cargo",
                        "serde",
                    ),
                    lock_file,
                ],
                edges: Vec::new(),
            })
            .await
            .expect("apply");
        let asked = |kind: Option<&str>| SearchQuery {
            query: "serde".to_string(),
            kind: kind.map(Into::into),
            scope: Some(scope.clone()),
            ..Default::default()
        };
        let cases: [(Option<&str>, &[&str]); 3] = [
            (None, &["code.function_item"]),
            (Some("deps.Package.cargo"), &["deps.Package.cargo"]),
            (Some("build.Lockfile.Cargo"), &["build.Lockfile.Cargo"]),
        ];
        for (kind, expected) in cases {
            let kinds = |page: Page<SearchHit>| {
                page.items
                    .iter()
                    .map(|hit| hit.kind.to_string())
                    .collect::<Vec<_>>()
            };
            let plain = search(&storage, asked(kind)).await.expect("search");
            assert_eq!(kinds(plain), expected, "plain, kind {kind:?}");
            let weighted = search_weighted(
                &storage,
                asked(kind),
                &crate::rank::shipped_default_weights(),
                Snapshot::new(1),
            )
            .await
            .expect("weighted search");
            assert_eq!(kinds(weighted), expected, "weighted, kind {kind:?}");
        }
    }
}
