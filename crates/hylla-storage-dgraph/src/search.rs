//! Search projection over DQL — the [`hylla_storage::Storage::search`]
//! capability surface for the DGraph adapter, mirroring
//! `hylla-storage-turso::search`'s module doc for the honestly-documented
//! limitations this MVP unit carries (see below).
//!
//! **Why exact `eq`, not a tokenized/fulltext index:** `schema.rs` (a prior
//! unit, out of this unit's file scope) declares `hylla.name: string` with no
//! `@index(term)`/`@index(fulltext)` tokenizer. DQL comparison functions
//! (`eq`, `ge`, ...) may be applied inside a `@filter` clause even against an
//! un-indexed predicate — Dgraph evaluates them against the candidate set the
//! query root already selected, just without an index to narrow that
//! candidate set first (slower at corpus scale, not incorrect) — so
//! `search()` filters on `eq(hylla.name, q.query)` rather than failing
//! outright. This recalls an exact-name match (which is what this crate's own
//! test + the shared `storage_contract_suite` smoke check both exercise); a
//! future schema-owning unit adding a `term`/`fulltext` tokenizer to
//! `hylla.name` would let this module widen to genuine substring/token
//! matching without changing its public shape.
//!
//! [`hylla_model::SearchQuery::fields`]/`::imports` are not applied (this
//! adapter indexes only `name`, and tracks no import-site data) and
//! [`hylla_model::SearchHit::language`] is always `None` (no `language`
//! predicate on `HyllaNode` yet) — the same two honestly-documented gaps
//! `hylla-storage-turso::search` carries. [`hylla_model::SearchQuery::language`]
//! is, however, a real filter a caller might rely on to narrow results: rather
//! than silently ignoring it and returning every-language hits (SPEC §1.1.22
//! NO SILENT CAPS), it is rejected loudly via [`SearchError::UnsupportedLanguageFilter`].

use hylla_model::{Cursor, Page, SearchHit, SearchQuery};
use serde::Deserialize;
use thiserror::Error;

use crate::DgraphStorage;
use crate::apply::{DgraphError, map_client_err};
use crate::dql::{parse_node_id, parse_rows, scope_clause};
use crate::schema::dql_string_literal;

/// Errors specific to this unit's `search` DQL projection — kept separate
/// from [`DgraphError`] (owned by a different unit, out of this unit's file
/// scope) rather than adding a variant there; converted to
/// [`hylla_storage::StorageError`] the same opaque way
/// `hylla-storage-turso::TursoError::UnsupportedLanguageFilter` is (wrapped
/// in `StorageError::Backend` — see `lib.rs`'s `Storage::search` impl).
#[derive(Debug, Error)]
pub enum SearchError {
    /// `q.language` was set, but this adapter's schema carries no `language`
    /// predicate to filter on — see the module doc for why this is rejected
    /// loudly rather than silently ignored.
    #[error(
        "search language filter {language:?} is not yet supported by this adapter (no language predicate tracked on HyllaNode)"
    )]
    UnsupportedLanguageFilter {
        /// The language facet the caller requested.
        language: String,
    },

    /// Any other failure (transport, (de)serialization, a corrupt stored
    /// row) — delegated to [`DgraphError`] rather than re-derived here.
    #[error(transparent)]
    Dgraph(#[from] DgraphError),
}

/// Single-page result cap for `search()`, mirroring
/// `hylla-storage-turso::search::DEFAULT_SEARCH_LIMIT`'s documented-default-bound
/// rationale: [`hylla_model::SearchQuery`] takes no `limit`/`after` of its
/// own, so this is the adapter's own bound, and [`Page::truncated`] still
/// reports honestly when more rows matched (SPEC §1.1.22 NO SILENT CAPS).
const DEFAULT_SEARCH_LIMIT: u32 = 20;

#[derive(Debug, Deserialize)]
struct SearchRow {
    #[serde(rename = "hylla.node_id")]
    node_id: String,
    #[serde(rename = "hylla.kind")]
    kind: String,
    #[serde(rename = "hylla.name")]
    name: String,
}

#[derive(Debug, Deserialize, Default)]
struct SearchRowsResponse {
    #[serde(default)]
    q: Vec<SearchRow>,
}

impl DgraphStorage {
    /// Runs `q` against the DQL exact-name projection described in the
    /// module doc.
    ///
    /// # Errors
    /// [`SearchError::UnsupportedLanguageFilter`] if `q.language` is set;
    /// otherwise propagates [`DgraphError`] on a transport/(de)serialization
    /// failure or a corrupt stored row.
    pub async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, SearchError> {
        if let Some(language) = &q.language {
            return Err(SearchError::UnsupportedLanguageFilter {
                language: language.to_string(),
            });
        }

        let mut clauses = vec![
            format!("eq(hylla.name, {})", dql_string_literal(&q.query)),
            "NOT has(hylla.version_end)".to_string(),
        ];
        if let Some(scope) = &q.scope {
            clauses.push(scope_clause(scope));
        }

        let fetch_limit = i64::from(DEFAULT_SEARCH_LIMIT) + 1;
        let query = format!(
            "{{ q(func: type(HyllaNode), first: {fetch_limit}) @filter({}) {{ hylla.node_id hylla.kind hylla.name }} }}",
            clauses.join(" AND ")
        );

        let mut client = self.client.clone();
        let resp: crate::pb::Response = client.query(query).await.map_err(map_client_err)?;
        let parsed: SearchRowsResponse = parse_rows(&resp.json)?;

        let mut items = Vec::with_capacity(parsed.q.len());
        for row in parsed.q {
            items.push(row_to_hit(row)?);
        }
        Ok(build_search_page(items))
    }
}

/// Reconstructs one [`SearchHit`] from a `search()` result row. `language`
/// is always `None` and `score` is a constant `1.0` — see the module doc's
/// honestly-documented limitations (no language predicate, no relevance
/// ranking without a fulltext/term index).
fn row_to_hit(row: SearchRow) -> Result<SearchHit, DgraphError> {
    let id = parse_node_id(&row.node_id)?;
    Ok(SearchHit {
        id,
        kind: row.kind.into(),
        name: row.name.into(),
        language: None,
        score: 1.0,
    })
}

/// Turns an over-fetched (`DEFAULT_SEARCH_LIMIT + 1`) batch into a
/// `Page<SearchHit>` — mirrors `hylla-storage-turso::search::build_search_page`
/// exactly, including its honest caveat that the resulting cursor cannot
/// currently be resumed (`SearchQuery` has no `after` field yet).
fn build_search_page(mut items: Vec<SearchHit>) -> Page<SearchHit> {
    let limit = DEFAULT_SEARCH_LIMIT as usize;
    if items.len() > limit {
        items.truncate(limit);
        let cursor = Cursor::new(format!("search-offset:{limit}"));
        Page::truncated(items, cursor)
    } else {
        Page::complete(items)
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Scope, Version, VersionWindow,
    };
    use pretty_assertions::assert_eq;

    use super::*;

    /// Cross-process advisory lock serializing every real
    /// `dgraph/standalone` container this crate's `#[ignore]`-gated tests
    /// start — identical mechanism + rationale to `reads.rs`'s own
    /// `dgraph_tier_lock` (see that function's doc comment); duplicated here
    /// rather than shared because the two live in different modules and
    /// this unit's file scope doesn't include a shared test-utility module.
    /// Uses the same well-known lock file path so a test in this file and a
    /// test in `reads.rs`/`tests/contract.rs` never race each other even
    /// though each has its own copy of this function.
    fn dgraph_tier_lock() -> std::fs::File {
        let path = std::env::temp_dir().join("hylla-dgraph-tier.lock");
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .expect("open (or create) the shared dgraph-tier lock file");
        file.lock().expect("acquire the shared dgraph-tier lock");
        file
    }

    #[test]
    fn row_to_hit_carries_a_none_language_and_a_positive_score() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let id = NodeIdBuilder::new(&artifact).segment("thing").build();
        let row = SearchRow {
            node_id: id.as_str().to_string(),
            kind: "code.Function".to_string(),
            name: "thing".to_string(),
        };
        let hit = row_to_hit(row).unwrap();
        assert_eq!(hit.id, id);
        assert_eq!(hit.language, None);
        assert!(hit.score > 0.0);
    }

    #[test]
    fn build_search_page_reports_truncated_past_the_default_limit() {
        let total = (DEFAULT_SEARCH_LIMIT as usize) + 3;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let items: Vec<SearchHit> = (0..total)
            .map(|i| SearchHit {
                id: NodeIdBuilder::new(&artifact)
                    .segment(format!("fn_{i}"))
                    .build(),
                kind: "code.Function".into(),
                name: format!("fn_{i}").into(),
                language: None,
                score: 1.0,
            })
            .collect();
        let page = build_search_page(items);
        assert_eq!(page.items.len(), DEFAULT_SEARCH_LIMIT as usize);
        assert!(page.truncated);
        assert!(page.next_cursor.is_some());
    }

    #[test]
    fn build_search_page_under_limit_is_complete() {
        let page = build_search_page(vec![]);
        assert!(!page.truncated);
        assert_eq!(page.next_cursor, None);
    }

    /// dgraph tier — proves the exact-name DQL projection actually recalls a
    /// real, previously-applied node against a live DGraph, and honors the
    /// scope filter. Run with
    /// `cargo nextest run -p hylla-storage-dgraph --run-ignored ignored-only`
    /// (Docker must be up).
    #[tokio::test]
    #[ignore = "needs Docker: starts a real dgraph/standalone:v25.3.5 container"]
    async fn search_recalls_a_written_node_by_exact_name_against_real_dgraph() {
        let _dgraph_tier_guard = dgraph_tier_lock();
        let container = hylla_test_support::containers::start_dgraph()
            .await
            .expect("start dgraph/standalone container");
        let port = container
            .get_host_port_ipv4(hylla_test_support::containers::DGRAPH_GRPC_PORT)
            .await
            .expect("mapped grpc port");
        let client = crate::DgraphClient::connect(format!("http://127.0.0.1:{port}"))
            .await
            .expect("connect to dgraph");
        let storage = DgraphStorage::new(client);
        storage.ensure_schema().await.expect("ensure_schema");

        let artifact = ArtifactRef::new("github.com/me/search-fixture", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let target = Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact)
                    .segment("distinctive-search-target-xyz123")
                    .build(),
                scope: scope.clone(),
                kind: "code.Function".into(),
                name: "distinctive-search-target-xyz123".into(),
                locator: None,
                content: None,
            },
            version: VersionWindow::open(Version::new(1)),
            enrichment: None,
        };
        let target_id = target.core.id.clone();
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![target],
                edges: Vec::new(),
            })
            .await
            .expect("apply the search fixture");

        let q = SearchQuery {
            query: "distinctive-search-target-xyz123".to_string(),
            scope: Some(scope),
            ..Default::default()
        };
        let page = storage.search(q).await.expect("search");
        assert!(
            page.items.iter().any(|h| h.id == target_id),
            "exact-name search must recall the node it names"
        );
    }
}
