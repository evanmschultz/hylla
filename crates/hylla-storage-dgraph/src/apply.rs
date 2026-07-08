//! `DgraphStorage` + `apply(ChangeSet)` — the sole write primitive for the
//! DGraph adapter, mirroring `hylla-storage-turso::apply`'s semantics
//! EXACTLY (see that module's doc comment) over DGraph's uid/predicate model
//! instead of SQL rows.
//!
//! # Window-closing via query `@filter`, never mutation `@if`
//!
//! Per `schema.rs`'s module doc, the currently-open row for an identity
//! (scope + node/edge key, `NOT has(hylla.version_end)`) is found by running
//! a DQL query with an `@filter` clause via [`DgraphClient::query_in_txn`],
//! and the result is inspected in application code — zero matches, one
//! match, or (a corruption condition) more than one — rather than guarding a
//! mutation with `@if`, which would make DGraph silently skip an
//! already-closed/missing row with a normal, non-error response
//! indistinguishable from "there was nothing to do".
//!
//! # One DGraph transaction per attempt, fresh on abort
//!
//! Every node/edge upsert and file eviction in a `ChangeSet` is applied as a
//! sequence of `query_in_txn`/`mutate` RPCs sharing ONE `start_ts` (DGraph's
//! transaction identifier — assigned by the server on the first RPC of the
//! attempt, since `0` there means "assign me a fresh one"), finalized by a
//! single [`DgraphClient::commit_or_abort`]. DGraph can abort a transaction
//! two ways: an RPC returns gRPC status `ABORTED` (surfaced as
//! [`DgraphClientError::Rpc`] with that code), or a successful
//! `CommitOrAbort` echoes back `aborted: true` in its payload (a "lost race"
//! at commit time — see that method's own doc comment). Both are mapped to
//! [`DgraphError::Aborted`] here and retried with a BRAND NEW transaction
//! (fresh `start_ts`, nothing carried over) — a DGraph transaction can never
//! be resumed after either kind of abort, so retrying the same `start_ts`
//! would be meaningless. [`retry_aborted`] is this module's own retry
//! combinator (distinct from `retry::retry_on_aborted`, which only checks
//! the RPC-status abort signal over `DgraphClientError`): it retries over
//! [`DgraphError::Aborted`], which every RPC call site above maps BOTH abort
//! signals into via [`map_client_err`]/the explicit `committed.aborted`
//! check, so one retry predicate covers both.

use std::future::Future;

use hylla_model::{
    ApplyReport, ChangeSet, ChangeSetError, ConfidenceTier, Edge, ModelError, Node, Scope, Version,
    VersionWindow,
};
use serde::Deserialize;
use thiserror::Error;
use tonic::Code;
#[cfg(test)]
use tonic::Status;

use crate::pb::{Mutation, TxnContext};
use crate::schema::{dql_string_literal, edge_identity, node_identity, scope_identity_segments};
use crate::{DgraphClient, DgraphClientError};

/// Errors this crate's write-side operations can fail with.
///
/// Mirrors `hylla_storage_turso::TursoError`'s variant shapes one-for-one
/// (see that enum's own doc comment) so the eventual `impl Storage for
/// DgraphStorage` converts via the same `From` pattern both adapters share.
#[derive(Debug, Error)]
pub enum DgraphError {
    /// `get_artifact` was asked for a key with no row.
    #[error("artifact not found: {0}")]
    ArtifactNotFound(hylla_model::ArtifactRef),

    /// `apply(ChangeSet)` was given a batch that failed its own pre-write
    /// validation — per the all-or-nothing contract, zero writes happened.
    #[error("changeset failed validation, no writes performed: {0}")]
    Validation(#[from] ChangeSetError),

    /// A node or edge in the batch declared a `scope` different from the
    /// `ChangeSet`'s own `scope` — see `hylla-storage-turso::apply`'s
    /// identical check for why this is caught here rather than left to
    /// `ChangeSet::validate`.
    #[error("changeset item scope {actual:?} does not match changeset scope {expected:?}")]
    ScopeMismatch {
        /// The `ChangeSet`'s own declared scope.
        expected: Scope,
        /// The scope actually carried by the offending node/edge.
        actual: Scope,
    },

    /// `evict_file_paths` was non-empty but the changeset carried no
    /// nodes/edges to establish the version the eviction closes at.
    #[error(
        "evict_file_paths is non-empty but the changeset has no nodes/edges to establish a write version"
    )]
    EvictionRequiresVersion,

    /// A version-window transition was invalid (e.g. attempting to close a
    /// window at a non-forward version — a backward or duplicate write
    /// against an already-open row at a different `version_start`).
    #[error("version window transition invalid: {0}")]
    Version(#[from] ModelError),

    /// A row read back from DGraph could not be reconstructed into a valid
    /// domain value, or violated this adapter's own "at most one open row
    /// per identity" invariant (more than one match for a query that should
    /// only ever match zero or one row) — surfaced loudly rather than
    /// silently picking the first match.
    #[error("stored row failed to reconstruct a valid domain value: {0}")]
    CorruptRow(String),

    /// The whole attempt's transaction was aborted by DGraph (either an RPC
    /// returned gRPC status `ABORTED`, or a successful `CommitOrAbort`
    /// echoed back `aborted: true`) — [`apply`]'s retry loop catches this
    /// variant specifically and retries with a fresh transaction; it should
    /// never escape to a caller of `apply`.
    #[error("dgraph transaction was aborted")]
    Aborted,

    /// A stored JSON column (locator/enrichment) failed to (de)serialize, or
    /// a DGraph JSON query response failed to parse into the shape this
    /// adapter expects.
    #[error("failed to (de)serialize JSON: {0}")]
    Json(#[from] serde_json::Error),

    /// An adapter-internal DGraph client failure (transport, gRPC status
    /// other than `ABORTED`, malformed DQL).
    #[error("dgraph client error: {0}")]
    Client(#[from] DgraphClientError),
}

/// True when `err` is a gRPC-status-level DGraph abort (see the module doc's
/// "one DGraph transaction per attempt" section).
fn is_rpc_aborted(err: &DgraphClientError) -> bool {
    matches!(err, DgraphClientError::Rpc { source, .. } if source.code() == Code::Aborted)
}

/// Maps `err` to [`DgraphError::Aborted`] if it is an RPC-level DGraph
/// abort, otherwise wraps it as [`DgraphError::Client`] — the single
/// translation point every RPC call site in this module goes through so the
/// retry loop only has one variant to check.
pub(crate) fn map_client_err(err: DgraphClientError) -> DgraphError {
    if is_rpc_aborted(&err) {
        DgraphError::Aborted
    } else {
        DgraphError::Client(err)
    }
}

/// Tracks the open DGraph transaction across the sequence of RPCs one
/// attempt issues: `query_in_txn`/`mutate` each return an updated
/// [`TxnContext`] whose `start_ts` must be threaded into every subsequent
/// call in the same attempt, and whose `keys` accumulate for the final
/// `commit_or_abort`'s conflict check.
#[derive(Debug, Default)]
struct TxnState {
    start_ts: u64,
    keys: Vec<String>,
}

impl TxnState {
    /// Folds in the [`TxnContext`] a `query_in_txn`/`mutate` response
    /// carried, if any (a response to a `read_only` query with no writes may
    /// carry `None`).
    fn record(&mut self, txn: Option<TxnContext>) {
        if let Some(txn) = txn {
            self.start_ts = txn.start_ts;
            self.keys.extend(txn.keys);
        }
    }

    /// True once at least one RPC has established a transaction.
    fn is_open(&self) -> bool {
        self.start_ts != 0
    }
}

/// The subset of a DGraph query response this module needs from an "open
/// window" lookup: the matching row's `uid` plus its `hylla.version_start`
/// (used to decide idempotent-reapply / forward-close / backward-reject —
/// see the module doc).
#[derive(Debug, Deserialize)]
struct OpenRow {
    uid: String,
    #[serde(rename = "hylla.version_start")]
    version_start: i64,
}

#[derive(Debug, Deserialize, Default)]
struct OpenRowsResponse {
    #[serde(default)]
    q: Vec<OpenRow>,
}

/// The subset of a DGraph query response an eviction lookup needs: just the
/// matching rows' `uid`s (every currently-open node under an evicted path).
#[derive(Debug, Deserialize)]
struct UidRow {
    uid: String,
}

#[derive(Debug, Deserialize, Default)]
struct UidRowsResponse {
    #[serde(default)]
    q: Vec<UidRow>,
}

/// Parses `json` (a DGraph query response body) into `T`, or a
/// [`DgraphError::CorruptRow`] wrapping the parse failure's cause.
fn parse_query_json<T: serde::de::DeserializeOwned>(json: &[u8]) -> Result<T, DgraphError> {
    if json.is_empty() {
        // An empty body for a query that always projects a top-level `q`
        // key is DGraph's shape for "matched nothing" — equivalent to a
        // `q: []` response, so this parses to the same default rather than
        // failing.
        return Ok(serde_json::from_slice(b"{}")?);
    }
    serde_json::from_slice(json).map_err(DgraphError::from)
}

/// Looks up the currently-open row (if any) for `identity_query` — a DQL
/// query with exactly one top-level `q(...)` block filtered to
/// `NOT has(hylla.version_end)`. Returns `None` if no row matches, or
/// [`DgraphError::CorruptRow`] if more than one does (this adapter's own
/// "at most one open row per identity" invariant, which should never be
/// violated by correctly-applied writes).
async fn find_open_row(
    client: &mut DgraphClient,
    txn: &mut TxnState,
    identity_query: String,
) -> Result<Option<OpenRow>, DgraphError> {
    let resp = client
        .query_in_txn(identity_query, txn.start_ts)
        .await
        .map_err(map_client_err)?;
    txn.record(resp.txn.clone());
    let parsed: OpenRowsResponse = parse_query_json(&resp.json)?;
    match parsed.q.len() {
        0 => Ok(None),
        1 => Ok(parsed.q.into_iter().next()),
        n => Err(DgraphError::CorruptRow(format!(
            "expected at most one open row for this identity, found {n}"
        ))),
    }
}

/// Retries `attempt` up to `max_attempts` times, retrying ONLY on
/// [`DgraphError::Aborted`] — every other failure is returned immediately.
/// `attempt` must issue fresh RPCs on every invocation (a DGraph transaction
/// cannot be resumed after an abort). Shared by [`super::DgraphStorage::apply`]
/// and `artifact::upsert_artifact`'s own query-then-mutate CAS.
///
/// # Panics
/// Panics if `max_attempts` is `0`.
///
/// # Errors
/// Once `max_attempts` attempts have all aborted, returns
/// [`DgraphError::Aborted`].
pub(crate) async fn retry_aborted<F, Fut, T>(
    max_attempts: usize,
    mut attempt: F,
) -> Result<T, DgraphError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, DgraphError>>,
{
    assert!(max_attempts > 0, "max_attempts must be at least 1");
    let mut last_aborted = None;
    for _ in 0..max_attempts {
        match attempt().await {
            Ok(value) => return Ok(value),
            Err(DgraphError::Aborted) => last_aborted = Some(DgraphError::Aborted),
            Err(other) => return Err(other),
        }
    }
    Err(last_aborted.expect(
        "loop ran at least once (max_attempts > 0 is asserted above), so an aborted error was always recorded",
    ))
}

/// Runs every check `apply` must perform BEFORE issuing any RPC (so a
/// rejected changeset guarantees zero writes happened): batch-level
/// validation, scope-mismatch, and the eviction-needs-a-version rule.
/// Returns the version this batch writes at, if any.
fn validate_changeset(cs: &ChangeSet) -> Result<Option<Version>, DgraphError> {
    cs.validate()?;

    for node in &cs.nodes {
        if node.core.scope != cs.scope {
            return Err(DgraphError::ScopeMismatch {
                expected: cs.scope.clone(),
                actual: node.core.scope.clone(),
            });
        }
    }
    for edge in &cs.edges {
        if edge.scope != cs.scope {
            return Err(DgraphError::ScopeMismatch {
                expected: cs.scope.clone(),
                actual: edge.scope.clone(),
            });
        }
    }

    let batch_version: Option<Version> = cs
        .nodes
        .iter()
        .map(|n| n.version.version_start)
        .chain(cs.edges.iter().map(|e| e.version.version_start))
        .max();

    if !cs.evict_file_paths.is_empty() && batch_version.is_none() {
        return Err(DgraphError::EvictionRequiresVersion);
    }

    Ok(batch_version)
}

impl super::DgraphStorage {
    /// Applies `cs` atomically: every node/edge upsert and every file
    /// eviction in the batch lands, or none of it does — retried against a
    /// fresh transaction on abort (see the module doc).
    ///
    /// # Errors
    /// See [`DgraphError`]'s variants; [`DgraphError::Aborted`] never
    /// escapes this method (the retry loop exhausting its budget surfaces
    /// the last abort as [`DgraphError::Aborted`] too, but only after
    /// `MAX_ATTEMPTS` fresh-transaction retries).
    pub async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, DgraphError> {
        let batch_version = validate_changeset(&cs)?;

        const MAX_ATTEMPTS: usize = 5;
        retry_aborted(MAX_ATTEMPTS, || self.apply_once(&cs, batch_version)).await
    }

    /// One fresh-transaction attempt at applying `cs` in full. See the
    /// module doc for the abort-detection contract that makes this safe to
    /// retry from scratch.
    async fn apply_once(
        &self,
        cs: &ChangeSet,
        batch_version: Option<Version>,
    ) -> Result<ApplyReport, DgraphError> {
        let (scope_kind, artifact_id, branch) = scope_identity_segments(&cs.scope);
        // Clone rather than lock the shared template client — see
        // `DgraphStorage`'s doc comment: two overlapping `apply()` calls must
        // be able to open two genuinely concurrent DGraph transactions for
        // the abort/retry loop below to ever actually fire against a real
        // DGraph-level conflict.
        let mut client = self.client.clone();
        let mut txn = TxnState::default();
        let mut windows_closed: u64 = 0;

        // Evictions run first — closing every still-open node under an
        // evicted path before any of this batch's own nodes are inserted,
        // mirroring `hylla-storage-turso::apply`'s ordering exactly.
        if let Some(version) = batch_version {
            for path in &cs.evict_file_paths {
                windows_closed += evict_file_path(
                    &mut client,
                    &mut txn,
                    scope_kind,
                    artifact_id,
                    branch,
                    path.as_str(),
                    version,
                )
                .await?;
            }
        }

        for node in &cs.nodes {
            windows_closed +=
                apply_node(&mut client, &mut txn, scope_kind, artifact_id, branch, node).await?;
        }
        for edge in &cs.edges {
            windows_closed +=
                apply_edge(&mut client, &mut txn, scope_kind, artifact_id, branch, edge).await?;
        }

        let mut report = ApplyReport::for_changeset(cs);
        report.windows_closed = windows_closed;

        if !txn.is_open() {
            // Nothing queried/mutated (an entirely empty changeset) — no
            // transaction was ever established, so there is nothing to
            // commit.
            return Ok(report);
        }

        let committed = client
            .commit_or_abort(TxnContext {
                start_ts: txn.start_ts,
                keys: txn.keys,
                ..Default::default()
            })
            .await
            .map_err(map_client_err)?;

        if committed.aborted {
            return Err(DgraphError::Aborted);
        }

        Ok(report)
    }
}

/// Closes every still-open node row under `file_path` at `version`. Returns
/// the number of rows closed.
async fn evict_file_path(
    client: &mut DgraphClient,
    txn: &mut TxnState,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    file_path: &str,
    version: Version,
) -> Result<u64, DgraphError> {
    let query = format!(
        "{{ q(func: eq(hylla.file_path, {file_path})) @filter(eq(hylla.scope_kind, {scope_kind}) AND eq(hylla.artifact_id, {artifact_id}) AND eq(hylla.branch, {branch}) AND NOT has(hylla.version_end)) {{ uid }} }}",
        file_path = dql_string_literal(file_path),
        scope_kind = dql_string_literal(scope_kind),
        artifact_id = dql_string_literal(artifact_id),
        branch = dql_string_literal(branch),
    );
    let resp = client
        .query_in_txn(query, txn.start_ts)
        .await
        .map_err(map_client_err)?;
    txn.record(resp.txn.clone());
    let parsed: UidRowsResponse = parse_query_json(&resp.json)?;

    if parsed.q.is_empty() {
        return Ok(0);
    }

    let mut nquads = String::new();
    for row in &parsed.q {
        nquads.push_str(&format!(
            "<{}> <hylla.version_end> \"{}\"^^<xs:int> .\n",
            row.uid,
            version.value()
        ));
    }
    let mutate_resp = client
        .mutate(
            Mutation {
                set_nquads: nquads.into_bytes(),
                ..Default::default()
            },
            txn.start_ts,
            false,
        )
        .await
        .map_err(map_client_err)?;
    txn.record(mutate_resp.txn.clone());

    Ok(parsed.q.len() as u64)
}

/// Closes any open prior window for `node`'s identity, then upserts its row
/// at its own `version_start` — see `hylla-storage-turso::apply::apply_node`
/// for the shared shape this mirrors. Returns 0/1 closed rows.
async fn apply_node(
    client: &mut DgraphClient,
    txn: &mut TxnState,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    node: &Node,
) -> Result<u64, DgraphError> {
    let node_id = node.core.id.as_str();
    let new_start = node.version.version_start.value();

    let open_query = format!(
        "{{ q(func: eq(hylla.node_id, {node_id})) @filter(eq(hylla.scope_kind, {scope_kind}) AND eq(hylla.artifact_id, {artifact_id}) AND eq(hylla.branch, {branch}) AND NOT has(hylla.version_end)) {{ uid hylla.version_start }} }}",
        node_id = dql_string_literal(node_id),
        scope_kind = dql_string_literal(scope_kind),
        artifact_id = dql_string_literal(artifact_id),
        branch = dql_string_literal(branch),
    );
    let open_row = find_open_row(client, txn, open_query).await?;

    let file_path = node
        .core
        .locator
        .as_ref()
        .map(|l| l.file_path.as_str().to_string());
    let locator_json = node
        .core
        .locator
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let enrichment_json = node
        .enrichment
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let version_end = node.version.version_end.map(Version::value);
    let content = node.core.content.as_deref();

    let mut nquads = String::new();
    let mut closed = 0u64;

    match open_row {
        Some(row) if row.version_start == new_start => {
            // Idempotent reapply of the SAME version — update the existing
            // uid's mutable fields in place, no window close.
            push_mutable_node_fields(
                &mut nquads,
                &Subject::Uid(&row.uid),
                node.core.kind.as_str(),
                node.core.name.as_str(),
                file_path.as_deref(),
                locator_json.as_deref(),
                version_end,
                enrichment_json.as_deref(),
                content,
            );
        }
        Some(row) => {
            // Enforce forward-only via the domain model's own guard — never
            // a raw comparison re-derived here.
            VersionWindow::open(Version::new(row.version_start)).close(Version::new(new_start))?;
            nquads.push_str(&format!(
                "<{}> <hylla.version_end> \"{new_start}\"^^<xs:int> .\n",
                row.uid
            ));
            closed = 1;
            push_new_node(
                &mut nquads,
                scope_kind,
                artifact_id,
                branch,
                node_id,
                new_start,
                node.core.kind.as_str(),
                node.core.name.as_str(),
                file_path.as_deref(),
                locator_json.as_deref(),
                version_end,
                enrichment_json.as_deref(),
                content,
            );
        }
        None => {
            push_new_node(
                &mut nquads,
                scope_kind,
                artifact_id,
                branch,
                node_id,
                new_start,
                node.core.kind.as_str(),
                node.core.name.as_str(),
                file_path.as_deref(),
                locator_json.as_deref(),
                version_end,
                enrichment_json.as_deref(),
                content,
            );
        }
    }

    let mutate_resp = client
        .mutate(
            Mutation {
                set_nquads: nquads.into_bytes(),
                ..Default::default()
            },
            txn.start_ts,
            false,
        )
        .await
        .map_err(map_client_err)?;
    txn.record(mutate_resp.txn.clone());

    Ok(closed)
}

/// Which N-Quads subject a mutation targets: a brand-new blank node
/// (referenced by its literal `_:label` token), or an existing uid found by
/// a prior query.
enum Subject<'a> {
    Uid(&'a str),
    Blank(&'a str),
}

impl Subject<'_> {
    fn render(&self) -> String {
        match self {
            Subject::Uid(uid) => format!("<{uid}>"),
            Subject::Blank(label) => (*label).to_string(),
        }
    }
}

/// Appends N-Quads setting `subject`'s mutable node fields (everything
/// EXCEPT identity/scope/node_id/version_start, which never change once a
/// row exists) — shared by the idempotent-reapply-in-place branch of
/// [`apply_node`].
#[allow(clippy::too_many_arguments)]
fn push_mutable_node_fields(
    out: &mut String,
    subject: &Subject<'_>,
    kind: &str,
    name: &str,
    file_path: Option<&str>,
    locator_json: Option<&str>,
    version_end: Option<i64>,
    enrichment_json: Option<&str>,
    content: Option<&str>,
) {
    let s = subject.render();
    out.push_str(&format!(
        "{s} <hylla.kind> {} .\n",
        dql_string_literal(kind)
    ));
    out.push_str(&format!(
        "{s} <hylla.name> {} .\n",
        dql_string_literal(name)
    ));
    if let Some(fp) = file_path {
        out.push_str(&format!(
            "{s} <hylla.file_path> {} .\n",
            dql_string_literal(fp)
        ));
    }
    if let Some(lj) = locator_json {
        out.push_str(&format!(
            "{s} <hylla.locator_json> {} .\n",
            dql_string_literal(lj)
        ));
    }
    if let Some(end) = version_end {
        out.push_str(&format!("{s} <hylla.version_end> \"{end}\"^^<xs:int> .\n"));
    }
    if let Some(ej) = enrichment_json {
        out.push_str(&format!(
            "{s} <hylla.enrichment_json> {} .\n",
            dql_string_literal(ej)
        ));
    }
    if let Some(c) = content {
        out.push_str(&format!(
            "{s} <hylla.content> {} .\n",
            dql_string_literal(c)
        ));
    }
}

/// Appends N-Quads inserting a brand-new node row as a blank node
/// (`_:newnode`), including its identity/scope/version_start fields plus
/// every mutable field [`push_mutable_node_fields`] also sets.
#[allow(clippy::too_many_arguments)]
fn push_new_node(
    out: &mut String,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    node_id: &str,
    version_start: i64,
    kind: &str,
    name: &str,
    file_path: Option<&str>,
    locator_json: Option<&str>,
    version_end: Option<i64>,
    enrichment_json: Option<&str>,
    content: Option<&str>,
) {
    let identity = node_identity(scope_kind, artifact_id, branch, node_id, version_start);
    out.push_str(&format!(
        "_:newnode <hylla.identity> {} .\n",
        dql_string_literal(&identity)
    ));
    out.push_str(&format!(
        "_:newnode <hylla.scope_kind> {} .\n",
        dql_string_literal(scope_kind)
    ));
    out.push_str(&format!(
        "_:newnode <hylla.artifact_id> {} .\n",
        dql_string_literal(artifact_id)
    ));
    out.push_str(&format!(
        "_:newnode <hylla.branch> {} .\n",
        dql_string_literal(branch)
    ));
    out.push_str(&format!(
        "_:newnode <hylla.node_id> {} .\n",
        dql_string_literal(node_id)
    ));
    out.push_str(&format!(
        "_:newnode <hylla.version_start> \"{version_start}\"^^<xs:int> .\n"
    ));
    out.push_str("_:newnode <dgraph.type> \"HyllaNode\" .\n");
    push_mutable_node_fields(
        out,
        &Subject::Blank("_:newnode"),
        kind,
        name,
        file_path,
        locator_json,
        version_end,
        enrichment_json,
        content,
    );
}

/// Closes any open prior window for `edge`'s identity, then upserts its row
/// at its own `version_start`. See [`apply_node`] for the shared shape.
async fn apply_edge(
    client: &mut DgraphClient,
    txn: &mut TxnState,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    edge: &Edge,
) -> Result<u64, DgraphError> {
    let from_id = edge.from.as_str();
    let to_id = edge.to.as_str();
    let kind = edge.kind.as_str();
    let new_start = edge.version.version_start.value();

    let open_query = format!(
        "{{ q(func: eq(hylla.from_id, {from_id})) @filter(eq(hylla.to_id, {to_id}) AND eq(hylla.edge_kind, {kind}) AND eq(hylla.scope_kind, {scope_kind}) AND eq(hylla.artifact_id, {artifact_id}) AND eq(hylla.branch, {branch}) AND NOT has(hylla.version_end)) {{ uid hylla.version_start }} }}",
        from_id = dql_string_literal(from_id),
        to_id = dql_string_literal(to_id),
        kind = dql_string_literal(kind),
        scope_kind = dql_string_literal(scope_kind),
        artifact_id = dql_string_literal(artifact_id),
        branch = dql_string_literal(branch),
    );
    let open_row = find_open_row(client, txn, open_query).await?;
    let version_end = edge.version.version_end.map(Version::value);

    let mut nquads = String::new();
    let mut closed = 0u64;

    match open_row {
        Some(row) if row.version_start == new_start => {
            push_mutable_edge_fields(&mut nquads, &format!("<{}>", row.uid), edge, version_end);
        }
        Some(row) => {
            VersionWindow::open(Version::new(row.version_start)).close(Version::new(new_start))?;
            nquads.push_str(&format!(
                "<{}> <hylla.version_end> \"{new_start}\"^^<xs:int> .\n",
                row.uid
            ));
            closed = 1;
            push_new_edge(
                &mut nquads,
                scope_kind,
                artifact_id,
                branch,
                from_id,
                to_id,
                kind,
                new_start,
                edge,
                version_end,
            );
        }
        None => {
            push_new_edge(
                &mut nquads,
                scope_kind,
                artifact_id,
                branch,
                from_id,
                to_id,
                kind,
                new_start,
                edge,
                version_end,
            );
        }
    }

    let mutate_resp = client
        .mutate(
            Mutation {
                set_nquads: nquads.into_bytes(),
                ..Default::default()
            },
            txn.start_ts,
            false,
        )
        .await
        .map_err(map_client_err)?;
    txn.record(mutate_resp.txn.clone());

    Ok(closed)
}

fn confidence_tier_str(tier: ConfidenceTier) -> &'static str {
    match tier {
        ConfidenceTier::Extracted => "EXTRACTED",
        ConfidenceTier::Inferred => "INFERRED",
        ConfidenceTier::Ambiguous => "AMBIGUOUS",
    }
}

fn push_mutable_edge_fields(
    out: &mut String,
    subject: &str,
    edge: &Edge,
    version_end: Option<i64>,
) {
    out.push_str(&format!(
        "{subject} <hylla.algo_provenance> {} .\n",
        dql_string_literal(edge.algo_provenance.as_str())
    ));
    out.push_str(&format!(
        "{subject} <hylla.confidence> \"{}\"^^<xs:float> .\n",
        edge.confidence
    ));
    out.push_str(&format!(
        "{subject} <hylla.confidence_tier> {} .\n",
        dql_string_literal(confidence_tier_str(edge.confidence_tier))
    ));
    if let Some(end) = version_end {
        out.push_str(&format!(
            "{subject} <hylla.version_end> \"{end}\"^^<xs:int> .\n"
        ));
    }
}

#[allow(clippy::too_many_arguments)]
fn push_new_edge(
    out: &mut String,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    from_id: &str,
    to_id: &str,
    kind: &str,
    version_start: i64,
    edge: &Edge,
    version_end: Option<i64>,
) {
    let identity = edge_identity(
        scope_kind,
        artifact_id,
        branch,
        from_id,
        to_id,
        kind,
        version_start,
    );
    out.push_str(&format!(
        "_:newedge <hylla.identity> {} .\n",
        dql_string_literal(&identity)
    ));
    out.push_str(&format!(
        "_:newedge <hylla.scope_kind> {} .\n",
        dql_string_literal(scope_kind)
    ));
    out.push_str(&format!(
        "_:newedge <hylla.artifact_id> {} .\n",
        dql_string_literal(artifact_id)
    ));
    out.push_str(&format!(
        "_:newedge <hylla.branch> {} .\n",
        dql_string_literal(branch)
    ));
    out.push_str(&format!(
        "_:newedge <hylla.from_id> {} .\n",
        dql_string_literal(from_id)
    ));
    out.push_str(&format!(
        "_:newedge <hylla.to_id> {} .\n",
        dql_string_literal(to_id)
    ));
    out.push_str(&format!(
        "_:newedge <hylla.edge_kind> {} .\n",
        dql_string_literal(kind)
    ));
    out.push_str(&format!(
        "_:newedge <hylla.version_start> \"{version_start}\"^^<xs:int> .\n"
    ));
    out.push_str("_:newedge <dgraph.type> \"HyllaEdge\" .\n");
    push_mutable_edge_fields(out, "_:newedge", edge, version_end);
}

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, NodeCore, NodeIdBuilder, Scope, VersionWindow};
    use pretty_assertions::assert_eq;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    fn node_at(version_start: i64) -> Node {
        let artifact = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment("thing").build(),
                scope: Scope::Artifact(artifact),
                kind: "code.Function".into(),
                name: "thing".into(),
                locator: None,
                content: None,
            },
            version: VersionWindow::open(Version::new(version_start)),
            enrichment: None,
        }
    }

    fn changeset_with(nodes: Vec<Node>) -> ChangeSet {
        ChangeSet {
            scope: Scope::Artifact(artifact()),
            evict_file_paths: Vec::new(),
            nodes,
            edges: Vec::new(),
        }
    }

    #[test]
    fn is_rpc_aborted_distinguishes_status_codes() {
        let aborted = DgraphClientError::Rpc {
            rpc: "Query",
            source: Status::new(Code::Aborted, "abort"),
        };
        let denied = DgraphClientError::Rpc {
            rpc: "Query",
            source: Status::new(Code::PermissionDenied, "nope"),
        };
        assert!(is_rpc_aborted(&aborted));
        assert!(!is_rpc_aborted(&denied));
    }

    #[test]
    fn map_client_err_translates_aborted_rpc_to_dgraph_error_aborted() {
        let err = DgraphClientError::Rpc {
            rpc: "Query",
            source: Status::new(Code::Aborted, "abort"),
        };
        assert!(matches!(map_client_err(err), DgraphError::Aborted));
    }

    #[test]
    fn map_client_err_wraps_non_aborted_errors_as_client() {
        let err = DgraphClientError::Rpc {
            rpc: "Query",
            source: Status::new(Code::PermissionDenied, "nope"),
        };
        assert!(matches!(map_client_err(err), DgraphError::Client(_)));
    }

    #[test]
    fn parse_query_json_treats_empty_body_as_no_matches() {
        let parsed: OpenRowsResponse = parse_query_json(b"").unwrap();
        assert!(parsed.q.is_empty());
    }

    #[test]
    fn parse_query_json_parses_a_well_formed_open_row() {
        let json = br#"{"q":[{"uid":"0x3","hylla.version_start":1}]}"#;
        let parsed: OpenRowsResponse = parse_query_json(json).unwrap();
        assert_eq!(parsed.q.len(), 1);
        assert_eq!(parsed.q[0].uid, "0x3");
        assert_eq!(parsed.q[0].version_start, 1);
    }

    /// Spins up a real `dgraph/standalone:v25.3.5` container, applies the
    /// schema, and returns a ready [`crate::DgraphStorage`] plus the
    /// container (kept alive for the caller's whole test).
    async fn real_storage() -> (
        crate::DgraphStorage,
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
        let storage = crate::DgraphStorage::new(client);
        storage.ensure_schema().await.expect("ensure_schema");
        (storage, container)
    }

    /// dgraph tier — the load-bearing acceptance test for this unit: apply
    /// the same node identity twice at increasing versions and confirm BOTH
    /// rows physically survive in DGraph afterward, the first with a closed
    /// window and the second still open (real time-travel, mirroring
    /// `hylla-storage-turso::apply`'s identical test). Run with
    /// `cargo nextest run -p hylla-storage-dgraph --run-ignored ignored-only`
    /// (Docker must be up).
    #[tokio::test]
    #[ignore = "needs Docker: starts a real dgraph/standalone:v25.3.5 container"]
    async fn apply_twice_closes_the_first_rows_window_against_real_dgraph() {
        let (storage, _container) = real_storage().await;

        let report1 = storage
            .apply(changeset_with(vec![node_at(1)]))
            .await
            .expect("first apply");
        assert_eq!(report1.nodes_written, 1);
        assert_eq!(report1.windows_closed, 0);

        let report2 = storage
            .apply(changeset_with(vec![node_at(2)]))
            .await
            .expect("second apply");
        assert_eq!(report2.nodes_written, 1);
        assert_eq!(
            report2.windows_closed, 1,
            "the second apply must close the first row's window"
        );

        let node_id_query = format!(
            "{{ q(func: eq(hylla.node_id, {})) {{ hylla.version_start hylla.version_end }} }}",
            dql_string_literal(node_at(1).core.id.as_str())
        );
        let mut client = storage.client.clone();
        let resp = client.query(node_id_query).await.expect("query rows back");
        let parsed: serde_json::Value = serde_json::from_slice(&resp.json).expect("parse json");
        let rows = parsed["q"].as_array().expect("q array");
        assert_eq!(rows.len(), 2, "exactly two physical rows must survive");

        let mut starts: Vec<(i64, Option<i64>)> = rows
            .iter()
            .map(|r| {
                (
                    r["hylla.version_start"].as_i64().unwrap(),
                    r["hylla.version_end"].as_i64(),
                )
            })
            .collect();
        starts.sort();
        assert_eq!(
            starts,
            vec![(1, Some(2)), (2, None)],
            "first row closed at v2, second row still open (HEAD)"
        );
    }

    /// dgraph tier — proves the retry-on-abort loop actually recovers a real
    /// concurrent conflict: two `apply` calls racing to write the SAME new
    /// node identity concurrently must both succeed (one committing first,
    /// the other retried against a fresh transaction after DGraph aborts
    /// it), and exactly one row survives — never two duplicate open rows for
    /// one identity. Run with
    /// `cargo nextest run -p hylla-storage-dgraph --run-ignored ignored-only`
    /// (Docker must be up).
    #[tokio::test]
    #[ignore = "needs Docker: starts a real dgraph/standalone:v25.3.5 container"]
    async fn concurrent_applies_of_the_same_identity_are_idempotent_against_real_dgraph() {
        let (storage, _container) = real_storage().await;
        let storage = std::sync::Arc::new(storage);

        let a = storage.clone();
        let b = storage.clone();
        let (r1, r2) = tokio::join!(
            tokio::spawn(async move { a.apply(changeset_with(vec![node_at(1)])).await }),
            tokio::spawn(async move { b.apply(changeset_with(vec![node_at(1)])).await }),
        );
        r1.expect("task 1 join").expect("concurrent apply 1");
        r2.expect("task 2 join").expect("concurrent apply 2");

        let node_id_query = format!(
            "{{ q(func: eq(hylla.node_id, {})) {{ uid }} }}",
            dql_string_literal(node_at(1).core.id.as_str())
        );
        let mut client = storage.client.clone();
        let resp = client.query(node_id_query).await.expect("query rows back");
        let parsed: serde_json::Value = serde_json::from_slice(&resp.json).expect("parse json");
        let rows = parsed["q"].as_array().expect("q array");
        assert_eq!(
            rows.len(),
            1,
            "two concurrent applies of the identical identity must converge to exactly one row"
        );
    }

    /// dgraph tier — regression test mirroring
    /// `hylla-storage-turso::apply::backward_version_write_is_rejected_and_does_not_open_a_second_row`
    /// EXACTLY: applying a node at `version_start=5` (opening a row), then
    /// applying the SAME identity at `version_start=2` (backward) must be
    /// REJECTED with [`DgraphError::Version`], and must leave exactly the
    /// original open row in place — never a second, simultaneously-open row
    /// for one identity. A subsequent forward write must still succeed
    /// afterward, proving the rejection did not corrupt state. Run with
    /// `cargo nextest run -p hylla-storage-dgraph --run-ignored ignored-only`
    /// (Docker must be up).
    #[tokio::test]
    #[ignore = "needs Docker: starts a real dgraph/standalone:v25.3.5 container"]
    async fn backward_version_write_is_rejected_and_does_not_open_a_second_row_against_real_dgraph()
    {
        let (storage, _container) = real_storage().await;

        storage
            .apply(changeset_with(vec![node_at(5)]))
            .await
            .expect("first apply opens v5");

        let err = storage
            .apply(changeset_with(vec![node_at(2)]))
            .await
            .expect_err("backward write must be rejected");
        assert!(
            matches!(err, DgraphError::Version(_)),
            "expected DgraphError::Version, got {err:?}"
        );

        let node_id_query = format!(
            "{{ q(func: eq(hylla.node_id, {})) {{ hylla.version_start hylla.version_end }} }}",
            dql_string_literal(node_at(5).core.id.as_str())
        );
        let mut client = storage.client.clone();
        let resp = client.query(node_id_query).await.expect("query rows back");
        let parsed: serde_json::Value = serde_json::from_slice(&resp.json).expect("parse json");
        let rows = parsed["q"].as_array().expect("q array");
        assert_eq!(
            rows.len(),
            1,
            "no second row was created by the rejected backward write"
        );
        assert_eq!(
            rows[0]["hylla.version_start"].as_i64(),
            Some(5),
            "the original v5 row must be untouched"
        );
        assert!(
            rows[0].get("hylla.version_end").is_none(),
            "the original v5 row must still be open"
        );

        // A subsequent FORWARD write still succeeds and closes v5 normally —
        // proving the rejection above did not corrupt state for later valid
        // writes.
        let report = storage
            .apply(changeset_with(vec![node_at(10)]))
            .await
            .expect("forward apply after a rejected backward write");
        assert_eq!(report.windows_closed, 1);
    }

    #[test]
    fn scope_mismatch_between_node_and_changeset_is_rejected_before_any_rpc() {
        let other = ArtifactRef::new("github.com/me/other", "main").unwrap();
        let mut node = node_at(1);
        node.core.scope = Scope::Artifact(other);
        let cs = changeset_with(vec![node]);

        let err = validate_changeset(&cs).unwrap_err();
        assert!(matches!(err, DgraphError::ScopeMismatch { .. }));
    }

    #[test]
    fn eviction_without_any_content_is_rejected_before_any_rpc() {
        let mut cs = changeset_with(vec![]);
        cs.evict_file_paths.push("src/old.rs".into());

        let err = validate_changeset(&cs).unwrap_err();
        assert!(matches!(err, DgraphError::EvictionRequiresVersion));
    }

    #[test]
    fn invalid_node_fails_validation_before_any_rpc() {
        let mut bad = node_at(1);
        bad.core.name = Default::default();

        let err = validate_changeset(&changeset_with(vec![bad])).unwrap_err();
        assert!(matches!(err, DgraphError::Validation(_)));
    }

    #[test]
    fn well_formed_changeset_reports_its_batch_version() {
        let cs = changeset_with(vec![node_at(3)]);
        let version = validate_changeset(&cs).unwrap();
        assert_eq!(version, Some(Version::new(3)));
    }
}
