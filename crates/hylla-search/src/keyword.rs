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
///    `query.query`.
/// 2. **Qualified-identifier narrowing** — otherwise, if `query.query` looks
///    like a qualified reference (`pkg.Foo`, `pkg::Foo`), the text actually
///    sent to the storage adapter is narrowed to the last segment (`Foo`) —
///    the identifier itself is what the keyword index can usefully match,
///    not the punctuated qualifier a caller wrote it with.
/// 3. **Reranking** — [`rank::rerank`] reorders the returned page's items by
///    the original (unnarrowed) query text, applying the exact-match /
///    qualified-segment / behavior-over-data-carrier biases.
///
/// The returned [`Page`]'s `truncated`/`next_cursor` are the adapter's own —
/// this function never re-truncates or hides them.
///
/// # Errors
/// Propagates any [`hylla_storage::StorageError`] from the underlying
/// `Storage::search`/imports-facet call.
pub async fn search(
    storage: &dyn Storage,
    query: SearchQuery,
) -> Result<Page<SearchHit>, SearchError> {
    if let Some(import_name) = query.imports.as_deref() {
        return imports::imports_find(storage, query.scope.as_ref(), import_name).await;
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
        ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Scope, Version, VersionWindow,
    };
    use hylla_storage_turso::TursoStorage;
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
            },
            version: VersionWindow::open(Version::new(1)),
            enrichment: None,
        }
    }

    async fn store() -> TursoStorage {
        let storage = TursoStorage::open_in_memory().await.expect("open");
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
            kind: "imports".into(),
            scope: scope.clone(),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: hylla_model::ConfidenceTier::Extracted,
            version: VersionWindow::open(Version::new(1)),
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
        // see `hylla-storage-turso/src/search.rs`'s documented limitation.
        assert_eq!(page.items[0].language, None);
    }
}
