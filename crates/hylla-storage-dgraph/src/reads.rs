//! Cursor-drained + keyset-paged reads for the DGraph adapter — the read
//! side matching [`hylla_storage::Storage`]'s `get_node`/`nodes`/
//! `nodes_page`/`edges`/`edges_page` shapes, mirroring
//! `hylla-storage-turso::reads` (see that module's doc comment for the two
//! rules every query built here follows: cursor-drained by default with
//! explicit-`limit` the only truncation, and real `as_of_version`
//! time-travel).
//!
//! # Cursor-drained streams over a stateless RPC
//!
//! Unlike libsql's `Rows` cursor (a genuine server-side streaming handle),
//! DGraph's `Query` RPC always returns one complete JSON body per call — so
//! [`DgraphStorage::nodes`]/[`DgraphStorage::edges`] cannot hold one open
//! server-side cursor the way `hylla-storage-turso::reads::row_stream` does.
//! Instead they walk [`STREAM_BATCH_SIZE`]-sized keyset pages internally
//! (via the same `hylla.identity`-ordered query [`nodes_page`]/[`edges_page`]
//! issue), buffering each batch and re-querying once it drains — genuinely
//! cursor-drained (every row is walked, no artificial cap on the TOTAL
//! result), just implemented as N internal round trips instead of one
//! held-open cursor. [`STREAM_BATCH_SIZE`] is purely an internal chunk size,
//! invisible to callers: a caller draining the stream to completion always
//! sees every matching row.

use std::collections::VecDeque;
use std::num::NonZeroU32;

use futures::stream::{BoxStream, unfold};
use hylla_model::{Cursor, Edge, EdgeQuery, Node, NodeId, NodeQuery, Page, Scope};

use crate::apply::{DgraphError, map_client_err};
use crate::dql::{
    EDGE_FIELDS, EdgeRowsResponse, NODE_FIELDS, NodeRowsResponse, after_clause, build_page,
    build_query, kinds_clause, parse_rows, row_to_edge, row_to_node, scope_clause, version_clause,
};
use crate::{DgraphClient, DgraphStorage};

/// Internal batch size for [`DgraphStorage::nodes`]/[`DgraphStorage::edges`]'s
/// page-at-a-time drain — not a cap on the total stream, see the module doc.
const STREAM_BATCH_SIZE: u32 = 500;

impl DgraphStorage {
    /// Reads one node by `id` within `scope`, at HEAD (the currently-open
    /// window) — mirrors [`hylla_storage::Storage::get_node`]'s no-time-travel
    /// contract (time-travel reads go through `nodes`/`nodes_page`'s
    /// `NodeQuery::as_of_version` instead). Returns `Ok(None)` rather than a
    /// typed not-found error: the [`hylla_storage::Storage`] impl (this
    /// crate's `lib.rs`) promotes a `None` into
    /// [`hylla_storage::StorageError::NodeNotFound`], since that variant
    /// lives on the port's own error type, not this crate's [`DgraphError`].
    ///
    /// # Errors
    /// [`DgraphError::CorruptRow`] if more than one open row matched (this
    /// adapter's own "at most one open row per identity" invariant), or a
    /// transport/(de)serialization failure.
    pub async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Option<Node>, DgraphError> {
        let mut client = self.client.clone();
        let clauses = vec![
            format!(
                "eq(hylla.node_id, {})",
                crate::schema::dql_string_literal(id.as_str())
            ),
            scope_clause(scope),
            version_clause(None),
        ];
        let query = build_query("HyllaNode", NODE_FIELDS, &clauses, None);
        let resp = client.query(query).await.map_err(map_client_err)?;
        let parsed: NodeRowsResponse = parse_rows(&resp.json)?;

        match parsed.q.len() {
            0 => Ok(None),
            1 => Ok(Some(row_to_node(parsed.q.into_iter().next().unwrap())?)),
            n => Err(DgraphError::CorruptRow(format!(
                "expected at most one open row for this identity, found {n}"
            ))),
        }
    }

    /// Streams every node matching `q` — the DEFAULT read shape (SPEC
    /// §1.1.22 NO SILENT CAPS). See the module doc for how this is
    /// implemented over DGraph's request/response (not server-streaming)
    /// `Query` RPC.
    pub fn nodes(&self, q: NodeQuery) -> BoxStream<'static, Result<Node, DgraphError>> {
        let state = NodeStreamState {
            client: self.client.clone(),
            q,
            buffer: VecDeque::new(),
            after: None,
            done: false,
        };
        Box::pin(unfold(state, node_stream_step))
    }

    /// Reads one bounded page of nodes matching `q`. `limit` is the ONLY way
    /// fewer-than-all rows are returned, and [`Page::truncated`] reports it
    /// explicitly.
    ///
    /// # Errors
    /// Propagates [`DgraphError::Client`]/[`DgraphError::Json`] on a
    /// transport/parse failure, or [`DgraphError::CorruptRow`] on a
    /// malformed stored row.
    pub async fn nodes_page(
        &self,
        q: NodeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Node>, DgraphError> {
        let mut client = self.client.clone();
        nodes_page_inner(&mut client, &q, limit, after.as_ref()).await
    }

    /// Streams every edge matching `q` — see [`DgraphStorage::nodes`] for the
    /// cursor-drained-by-default contract this mirrors.
    pub fn edges(&self, q: EdgeQuery) -> BoxStream<'static, Result<Edge, DgraphError>> {
        let state = EdgeStreamState {
            client: self.client.clone(),
            q,
            buffer: VecDeque::new(),
            after: None,
            done: false,
        };
        Box::pin(unfold(state, edge_stream_step))
    }

    /// Reads one bounded page of edges matching `q` — see
    /// [`DgraphStorage::nodes_page`] for the explicit-limit/`truncated`
    /// contract this mirrors.
    ///
    /// # Errors
    /// See [`DgraphStorage::nodes_page`].
    pub async fn edges_page(
        &self,
        q: EdgeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Edge>, DgraphError> {
        let mut client = self.client.clone();
        edges_page_inner(&mut client, &q, limit, after.as_ref()).await
    }
}

/// Builds + issues one `NODE_FIELDS`-shaped, `limit + 1`-capped DQL query for
/// `q`/`after`, then slices the over-fetched batch into a [`Page<Node>`] —
/// the shared body behind both [`DgraphStorage::nodes_page`] and the
/// internal per-batch fetch [`node_stream_step`] drives.
async fn nodes_page_inner(
    client: &mut DgraphClient,
    q: &NodeQuery,
    limit: NonZeroU32,
    after: Option<&Cursor>,
) -> Result<Page<Node>, DgraphError> {
    let mut clauses = Vec::new();
    if let Some(scope) = &q.scope {
        clauses.push(scope_clause(scope));
    }
    if let Some(k) = kinds_clause("hylla.kind", &q.kinds) {
        clauses.push(k);
    }
    clauses.push(version_clause(q.as_of_version));
    if let Some(a) = after {
        clauses.push(after_clause(a));
    }

    let fetch_limit = i64::from(limit.get()) + 1;
    let query = build_query("HyllaNode", NODE_FIELDS, &clauses, Some(fetch_limit));
    let resp = client.query(query).await.map_err(map_client_err)?;
    let parsed: NodeRowsResponse = parse_rows(&resp.json)?;

    let rows_page = build_page(parsed.q, limit, |row| row.identity.as_str());
    let truncated = rows_page.truncated;
    let next_cursor = rows_page.next_cursor;
    let mut items = Vec::with_capacity(rows_page.items.len());
    for row in rows_page.items {
        items.push(row_to_node(row)?);
    }
    Ok(Page {
        items,
        next_cursor,
        truncated,
    })
}

/// The edge-query sibling of [`nodes_page_inner`].
async fn edges_page_inner(
    client: &mut DgraphClient,
    q: &EdgeQuery,
    limit: NonZeroU32,
    after: Option<&Cursor>,
) -> Result<Page<Edge>, DgraphError> {
    let mut clauses = Vec::new();
    if let Some(scope) = &q.scope {
        clauses.push(scope_clause(scope));
    }
    if let Some(k) = kinds_clause("hylla.edge_kind", &q.kinds) {
        clauses.push(k);
    }
    if let Some(from) = &q.from {
        clauses.push(format!(
            "eq(hylla.from_id, {})",
            crate::schema::dql_string_literal(from.as_str())
        ));
    }
    if let Some(to) = &q.to {
        clauses.push(format!(
            "eq(hylla.to_id, {})",
            crate::schema::dql_string_literal(to.as_str())
        ));
    }
    clauses.push(version_clause(q.as_of_version));
    if let Some(a) = after {
        clauses.push(after_clause(a));
    }

    let fetch_limit = i64::from(limit.get()) + 1;
    let query = build_query("HyllaEdge", EDGE_FIELDS, &clauses, Some(fetch_limit));
    let resp = client.query(query).await.map_err(map_client_err)?;
    let parsed: EdgeRowsResponse = parse_rows(&resp.json)?;

    let rows_page = build_page(parsed.q, limit, |row| row.identity.as_str());
    let truncated = rows_page.truncated;
    let next_cursor = rows_page.next_cursor;
    let mut items = Vec::with_capacity(rows_page.items.len());
    for row in rows_page.items {
        items.push(row_to_edge(row)?);
    }
    Ok(Page {
        items,
        next_cursor,
        truncated,
    })
}

/// State threaded through [`unfold`] for [`DgraphStorage::nodes`]'s
/// page-at-a-time drain (see the module doc).
struct NodeStreamState {
    client: DgraphClient,
    q: NodeQuery,
    buffer: VecDeque<Node>,
    after: Option<Cursor>,
    done: bool,
}

async fn node_stream_step(
    mut state: NodeStreamState,
) -> Option<(Result<Node, DgraphError>, NodeStreamState)> {
    loop {
        if let Some(node) = state.buffer.pop_front() {
            return Some((Ok(node), state));
        }
        if state.done {
            return None;
        }
        let limit = NonZeroU32::new(STREAM_BATCH_SIZE).expect("STREAM_BATCH_SIZE is nonzero");
        match nodes_page_inner(&mut state.client, &state.q, limit, state.after.as_ref()).await {
            Ok(page) => {
                state.done = !page.truncated;
                state.after = page.next_cursor;
                if page.items.is_empty() {
                    state.done = true;
                    return None;
                }
                state.buffer.extend(page.items);
            }
            Err(e) => {
                state.done = true;
                return Some((Err(e), state));
            }
        }
    }
}

/// The edge-stream sibling of [`NodeStreamState`]/[`node_stream_step`].
struct EdgeStreamState {
    client: DgraphClient,
    q: EdgeQuery,
    buffer: VecDeque<Edge>,
    after: Option<Cursor>,
    done: bool,
}

async fn edge_stream_step(
    mut state: EdgeStreamState,
) -> Option<(Result<Edge, DgraphError>, EdgeStreamState)> {
    loop {
        if let Some(edge) = state.buffer.pop_front() {
            return Some((Ok(edge), state));
        }
        if state.done {
            return None;
        }
        let limit = NonZeroU32::new(STREAM_BATCH_SIZE).expect("STREAM_BATCH_SIZE is nonzero");
        match edges_page_inner(&mut state.client, &state.q, limit, state.after.as_ref()).await {
            Ok(page) => {
                state.done = !page.truncated;
                state.after = page.next_cursor;
                if page.items.is_empty() {
                    state.done = true;
                    return None;
                }
                state.buffer.extend(page.items);
            }
            Err(e) => {
                state.done = true;
                return Some((Err(e), state));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use futures::StreamExt;
    use hylla_model::{ArtifactRef, ChangeSet, NodeCore, NodeIdBuilder, Version, VersionWindow};
    use pretty_assertions::assert_eq;

    use super::*;

    /// Cross-process advisory lock serializing every real
    /// `dgraph/standalone` container this crate's `#[ignore]`-gated tests
    /// start. `cargo nextest` schedules each `#[test]` as its own OS process
    /// with (by default) num-CPU-wide parallelism, so multiple dgraph-tier
    /// tests can otherwise start containers concurrently; reproduced live —
    /// enough concurrent DGraph Alpha instances starve each other and a
    /// `Query`/`Mutate` RPC fails mid-call with a transport-level
    /// `BrokenPipe`, not a real product bug. A single well-known lock file
    /// under the OS temp dir, held via `std::fs::File::lock` (stable in
    /// `std` since Rust 1.89, no new dependency) for the caller's whole test
    /// body, makes every test using this same helper serialize against each
    /// other regardless of which process nextest schedules concurrently. The
    /// lock releases automatically when the returned `File` (and thus its
    /// underlying fd) drops at the end of the test function.
    ///
    /// Duplicated in `search.rs`'s test module and `tests/contract.rs` at
    /// the identical well-known path (`hylla-dgraph-tier.lock`) rather than
    /// shared through one function, since those live in different modules/
    /// compilation units — see [`real_storage`]'s own doc comment for the
    /// same out-of-scope-sharing rationale. A complete, crate-wide fix would
    /// also cover `apply.rs`/`artifact.rs`'s own real-container tests (out
    /// of this unit's file scope) or a workspace-level nextest test-group;
    /// this lock only guarantees the tests in files this unit owns
    /// (`reads.rs`, `search.rs`, `tests/contract.rs`) never race each other.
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

    /// Spins up a real `dgraph/standalone:v25.3.5` container, applies the
    /// schema, and returns a ready [`DgraphStorage`] plus the container (kept
    /// alive for the caller's whole test) — mirrors `crate::apply::tests::real_storage`
    /// exactly, duplicated here rather than shared because that helper is
    /// private to `apply.rs`'s own test module (out of this unit's file
    /// scope). Callers must acquire [`dgraph_tier_lock`] first (see that
    /// function's doc comment) and hold the guard for their whole test body.
    async fn real_storage() -> (
        DgraphStorage,
        testcontainers::ContainerAsync<testcontainers::GenericImage>,
    ) {
        let container = hylla_test_support::containers::start_dgraph()
            .await
            .expect("start dgraph/standalone container");
        let port = container
            .get_host_port_ipv4(hylla_test_support::containers::DGRAPH_GRPC_PORT)
            .await
            .expect("mapped grpc port");
        let client = DgraphClient::connect(format!("http://127.0.0.1:{port}"))
            .await
            .expect("connect to dgraph");
        let storage = DgraphStorage::new(client);
        storage.ensure_schema().await.expect("ensure_schema");
        (storage, container)
    }

    /// dgraph tier — the load-bearing acceptance test for this unit:
    /// `get_node`/`nodes`/`nodes_page` all round-trip a real write through
    /// this adapter's `apply` (a prior unit) and agree on the same stored
    /// shape. Run with
    /// `cargo nextest run -p hylla-storage-dgraph --run-ignored ignored-only`
    /// (Docker must be up).
    #[tokio::test]
    #[ignore = "needs Docker: starts a real dgraph/standalone:v25.3.5 container"]
    async fn get_node_and_stream_and_page_agree_against_real_dgraph() {
        let _dgraph_tier_guard = dgraph_tier_lock();
        let (storage, _container) = real_storage().await;
        let artifact = ArtifactRef::new("github.com/me/reads-fixture", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("thing").build();

        let node = Node {
            core: NodeCore {
                id: id.clone(),
                scope: scope.clone(),
                kind: "code.Function".into(),
                name: "thing".into(),
                locator: None,
                content: None,
            },
            version: VersionWindow::open(Version::new(1)),
            enrichment: None,
        };
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![node.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let got = storage
            .get_node(&scope, &id)
            .await
            .expect("get_node")
            .expect("node must be found");
        assert_eq!(got, node);

        let streamed: Vec<_> = storage
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            })
            .map(|r| r.expect("stream item"))
            .collect()
            .await;
        assert_eq!(streamed.len(), 1);
        assert_eq!(streamed[0], node);

        let page = storage
            .nodes_page(
                NodeQuery {
                    scope: Some(scope),
                    ..Default::default()
                },
                NonZeroU32::new(10).unwrap(),
                None,
            )
            .await
            .expect("nodes_page");
        assert_eq!(page.items.len(), 1);
        assert!(!page.truncated);
    }

    /// dgraph tier — a >`STREAM_BATCH_SIZE`-row fixture must still fully
    /// drain via the unlimited stream (SPEC §1.1.22 NO SILENT CAPS), proving
    /// the internal page-at-a-time walk in [`node_stream_step`] actually
    /// re-fetches past its own internal batch boundary rather than silently
    /// stopping at it. Run with
    /// `cargo nextest run -p hylla-storage-dgraph --run-ignored ignored-only`
    /// (Docker must be up).
    #[tokio::test]
    #[ignore = "needs Docker: starts a real dgraph/standalone:v25.3.5 container"]
    async fn unlimited_stream_spans_multiple_internal_batches_against_real_dgraph() {
        let _dgraph_tier_guard = dgraph_tier_lock();
        let (storage, _container) = real_storage().await;
        let artifact = ArtifactRef::new("github.com/me/reads-batch-fixture", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());

        let total = (STREAM_BATCH_SIZE as usize) + 5;
        let nodes: Vec<Node> = (0..total)
            .map(|i| Node {
                core: NodeCore {
                    id: NodeIdBuilder::new(&artifact)
                        .segment(format!("fn_{i}"))
                        .build(),
                    scope: scope.clone(),
                    kind: "code.Function".into(),
                    name: format!("fn_{i}").into(),
                    locator: None,
                    content: None,
                },
                version: VersionWindow::open(Version::new(1)),
                enrichment: None,
            })
            .collect();
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes,
                edges: Vec::new(),
            })
            .await
            .expect("apply the over-batch-size fixture");

        let streamed: Vec<_> = storage
            .nodes(NodeQuery {
                scope: Some(scope),
                ..Default::default()
            })
            .map(|r| r.expect("stream item"))
            .collect()
            .await;
        assert_eq!(
            streamed.len(),
            total,
            "an unlimited stream must return every row even past one internal batch boundary"
        );
    }
}
