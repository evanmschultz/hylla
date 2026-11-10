//! `hylla_skill_run` / `hylla_skill_list` — the deterministic skill-def
//! layer (SPEC §6.13/§1.1.20).
//!
//! `hylla-skill` is pure domain logic with no filesystem skill-def loader yet
//! (`.hylla/skills/*.toml` config-cascade loading is a later build unit,
//! not this one). This module ships a small, fixed `BUILTIN_SKILLS`
//! table instead of inventing a loader outside this unit's file scope: every
//! entry is a real, valid [`hylla_skill::SkillDef`] TOML, `hylla_skill_list`
//! reflects it verbatim, and `hylla_skill_run` resolves a request's
//! `skill_name` against it before delegating to
//! [`hylla_skill::run_skill`] — the actual bounded-BFS engine this unit
//! wires up, unchanged.
//!
//! Every field [`hylla_skill::SkillResult`] carries maps straight onto
//! the wire output below (group + findings + suggested_next + unknowns) —
//! by construction there is no verdict/decision field to add (SPEC §1.1.20).

use async_trait::async_trait;
use futures::TryStreamExt;
use futures::stream::BoxStream;
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Cursor, DriftFinding, Edge, EdgeQuery, Node, NodeId,
    NodeQuery, Page, Scope, SearchHit, SearchQuery, Snapshot,
};
use hylla_storage::{
    ArtifactMeta, CasExpectation, GraphHead, IngestCandidateApply, IngestCandidateOutcome,
    IngestCheckpoint, IngestFinalize, IngestFinalizeOutcome, ReconcileReport, SnapshotVersion,
    Storage, StorageError, VectorIndex, WorkingBandState,
};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// Every tool method in this module ultimately fails with one of these — see
/// `tools::enrich::EnrichToolError`'s doc for why this is a local type
/// rather than a shared one.
#[derive(Debug, thiserror::Error)]
pub(crate) enum SkillToolError {
    /// The built-in skill def's TOML failed to parse/validate (should never
    /// happen for a skill def shipped in [`BUILTIN_SKILLS`] — surfaced as a
    /// typed error rather than a panic anyway, since a future skill def added
    /// to the table could still have a mistake in it).
    #[error(transparent)]
    SkillDef(#[from] hylla_skill::SkillDefError),
    /// The skill engine itself failed (a scope-resolution miss, or the
    /// underlying storage read).
    #[error(transparent)]
    Skill(#[from] hylla_skill::SkillError<hylla_storage::StorageError>),
    /// The call's authority tuple (`artifact_id`/`branch`/`version_pin`/
    /// `version_range`) was partial, unresolvable, or out of the spawn's bound
    /// — resolved through the shared [`HyllaServer::resolve_authority`] funnel
    /// BEFORE any traversal, exactly like every other read tool (INV-201).
    #[error(transparent)]
    Authority(#[from] super::search::ToolError),
    /// `skill_name` did not match any entry in [`BUILTIN_SKILLS`].
    #[error("no built-in skill named `{name}`")]
    SkillNotFound {
        /// The unresolved name.
        name: String,
    },
}

/// The method a [`StorageError::ReadOnlyView`] refused, when that is what this
/// skill run failed with.
///
/// Matched on the VARIANT at every hop the run can wrap it in — never on the
/// rendered sentence, which `hylla_storage`'s own module doc renounces as a
/// branch surface. The graph-source leg carries it typed
/// ([`hylla_skill::SkillError`] is generic over `StorageError` here); a check
/// leg boxes it behind `dyn Error` at [`hylla_skill::CheckRunError::Failed`],
/// so that leg recovers it by TYPE — a downcast, still not a string.
///
/// The check leg is ENUMERATED, never universal: recovery reaches only a box
/// whose concrete type is named here, and [`Tier2CheckRegistry::run_check`](hylla_skill::CheckRegistry::run_check)
/// mints that box at three sites. In CODE ORDER: the scope guard boxes a
/// `String` it formats itself, which carries no storage error to find; the
/// cross-surface JOIN boxes `hylla_deps::JoinError`; the `GraphCheck` pack
/// boxes `hylla_checks::CheckError`. Only the latter two are recovered, each
/// through its own `Storage` variant. A FOURTH concrete type boxed there
/// reaches the wire untagged. A BARE [`StorageError`] is not among them and is
/// deliberately not recovered — no site can mint that shape, so an arm for it
/// would be unreachable and untestable.
fn read_only_view_method(err: &SkillToolError) -> Option<&'static str> {
    let storage = match err {
        SkillToolError::Skill(hylla_skill::SkillError::Source(storage)) => storage,
        SkillToolError::Skill(hylla_skill::SkillError::Check(
            hylla_skill::CheckRunError::Failed { source, .. },
        )) => {
            // Two of the three boxes can carry a storage error: the
            // cross-surface JOIN's `JoinError::Storage` and the `GraphCheck`
            // pack's `CheckError::Storage`. Each arm matches variants
            // exhaustively, so a new variant carrying a storage error fails to
            // COMPILE rather than falling through to untagged.
            let via_join =
                source
                    .downcast_ref::<hylla_deps::JoinError>()
                    .and_then(|join| match join {
                        hylla_deps::JoinError::Storage(storage) => Some(storage),
                        hylla_deps::JoinError::InvalidFinding(_) => None,
                    });
            let via_check = source
                .downcast_ref::<hylla_checks::CheckError>()
                .and_then(|check| match check {
                    hylla_checks::CheckError::Storage(storage) => Some(storage),
                    hylla_checks::CheckError::UnitScope(_) => None,
                });
            via_join.or(via_check)?
        }
        // A check that resolved to no registry entry, a def/scope failure and a
        // miss in the built-in table all fail before any graph read, so none
        // carries a view refusal.
        SkillToolError::Skill(
            hylla_skill::SkillError::SkillDef(_)
            | hylla_skill::SkillError::Scope(_)
            | hylla_skill::SkillError::Check(hylla_skill::CheckRunError::UnknownCheck { .. }),
        )
        | SkillToolError::SkillDef(_)
        | SkillToolError::SkillNotFound { .. } => return None,
        // Authority resolves off the RAW store ahead of this pinned view, so it
        // cannot carry the view's refusal; and `ToolError` owns its own tagged
        // wire mapping, which the `From` impl reaches without this recovery.
        SkillToolError::Authority(_) => return None,
    };
    match storage {
        StorageError::ReadOnlyView { method } => Some(method),
        _ => None,
    }
}

impl From<SkillToolError> for rmcp::ErrorData {
    /// A pinned-view refusal is a POLICY refusal on a well-formed request, so
    /// it reaches the wire tagged and as `invalid_params` — the client can act
    /// on it (the read it asked for is not one this view answers), which
    /// `internal_error` with `data: None` denies it, leaving the sentence as
    /// the only branch surface. Same shape as the vector-mode refusal next
    /// door and the [`crate::McpError`] variant tags.
    fn from(err: SkillToolError) -> Self {
        match err {
            // Reuse `ToolError`'s own precise mapping so an authority refusal
            // keeps its SPEC-named `hylla_error` tag (authority-missing /
            // artifact-out-of-scope / branch-mismatch), not a flat internal.
            SkillToolError::Authority(inner) => inner.into(),
            other => match read_only_view_method(&other) {
                Some(method) => rmcp::ErrorData::invalid_params(
                    other.to_string(),
                    Some(serde_json::json!({
                        "hylla_error": "read-only-view",
                        "refused_method": method,
                    })),
                ),
                None => rmcp::ErrorData::internal_error(other.to_string(), None),
            },
        }
    }
}

/// Adapts `&dyn hylla_storage::Storage` to [`hylla_skill::GraphSource`] —
/// same one-line-forwarding rationale as `tools::enrich::StorageAdapter`.
struct StorageSource<'a>(&'a dyn hylla_storage::Storage);

impl hylla_skill::GraphSource for StorageSource<'_> {
    type Error = hylla_storage::StorageError;

    async fn outgoing_edges(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: Option<hylla_model::SnapshotPredicate>,
    ) -> Result<Vec<hylla_model::Edge>, Self::Error> {
        // Storage owns the band rule: a committed `At` pin already excludes the
        // scaled in-flight overlay in SQL while KEEPING legacy band-0 raw rows,
        // and a working pin resolves the overlay deliberately. A Rust-side band
        // test can only disagree with that — it drops legacy raw content the
        // committed read is answerable from.
        self.0
            .edges(EdgeQuery {
                scope: Some(scope.clone()),
                from: Some(id.clone()),
                snapshot: at,
                ..Default::default()
            })
            .try_collect()
            .await
    }

    async fn node_exists_at(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: Option<hylla_model::SnapshotPredicate>,
    ) -> Result<bool, Self::Error> {
        // Point-read via the snapshot-honoring `nodes` stream (the trait exposes
        // no id filter on it). Detects an endpoint whose window closed at the pin
        // even though the incident edge's window is still open. Storage owns the
        // band rule, so existence is exactly presence in the read at this pin.
        let mut nodes = self.0.nodes(NodeQuery {
            scope: Some(scope.clone()),
            snapshot: at,
            ..Default::default()
        });
        while let Some(node) = nodes.try_next().await? {
            if &node.core.id == id {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// A check-scoped [`Storage`] view that PINS the node/edge streams a tier-2
/// check drains to the caller's resolved read point. The S3a pairing checks are
/// snapshot-unaware — they build their queries with `snapshot: None`, i.e. HEAD
/// — so without this override their findings answer a different temporal
/// question than the bounded pull running beside them.
///
/// Pinning hands the band rule to STORAGE, which is the only layer that can get
/// it right: a committed `At` pin excludes the scaled in-flight overlay in SQL
/// while KEEPING legacy band-0 raw content, whereas a Rust-side `is_working`
/// test drops both — `Snapshot::is_working` is true for a legacy raw value too,
/// so it hides content the committed read is answerable from. A working pin
/// resolves its own overlay deliberately; WHO may pin one is the authority
/// gate's question, never this view's.
///
/// The policy is ENUMERATED, never universal: `GraphCheck::run` receives the
/// whole `&dyn Storage`, so a method a summary sentence quietly omits answers at
/// HEAD — or writes — inside a committed-pinned result, and no test of today's
/// checks can see it. The guard below machine-checks ONE set: the trait's
/// methods MINUS this impl's overrides must equal the INHERITED classification
/// table, so a default arriving unclassified from the foreign crate REDS it.
/// The PINNED, REFUSED and VERBATIM lists are prose the guard does not read —
/// they describe what the impl below overrides, checkable only by eye against
/// it. No set carries a count: a number here is a second claim that drifts
/// silently from the trait it describes.
///
/// PINNED — `nodes`, `edges`, `nodes_page`, `edges_page` and `search`
/// overwrite the query's `snapshot`; `get_node` and `graph_head` carry no query
/// type and are answered by draining this view's own pinned streams.
///
/// REFUSED with [`StorageError::ReadOnlyView`] — every write door
/// (`ensure_schema`, `upsert_artifact`, `delete_artifact`, `apply`, `apply_cas`,
/// `apply_ingest_candidate`, `finalize_ingest_candidate`,
/// `abandon_ingest_candidate`, `advance_artifact_latest_version`,
/// `record_snapshot_version`), because a read-only view that writes is the one
/// thing its callers may not have to check for; plus `working_band_state` and
/// `reconcile_working_band`, whose trait DEFAULTS fabricate the truthful answer
/// of a bandless adapter over an inner store that backs the band. `vector`
/// answers `None` for the same reason: `VectorIndex::top_k` takes no snapshot
/// and reads HEAD by its own contract, which is exactly the pairing the MCP
/// search boundary refuses — a view must not permit what the boundary rejects.
///
/// REFUSED temporal side reads — `summary_replacement_due`,
/// `summary_snapshot_sources` and `snapshot_source_git_hash` have no safe
/// artifact authority in this view. A source listing also has no point filter;
/// delegating could expose another scope or a publication after the pin.
///
/// VERBATIM — `get_artifact`, `list_artifacts`, `ingest_checkpoint`,
/// `artifact_mutation_epoch` and `snapshot_versions` carry no node/edge row, so
/// there is nothing to pin and a filtered answer would fabricate. `dep_drift`
/// delegates as the ONE named residual: it takes no snapshot, so this view
/// cannot pin it, and the shipped adapter returns an empty vec — the day it
/// returns rows it belongs in the pinned or the refused set.
///
/// INHERITED — no override, because the trait DEFAULT already gives the answer
/// this view would write by hand, and an override would only restate it. It
/// splits two ways. FAIL-LOUD: the side stores `record_external_facts`,
/// `list_external_facts`, `record_doi_binding` and `doi_bindings`
/// ([`StorageError::ExternalFactsUnsupported`]) plus `record_activation`,
/// `activations` and `total_retrievals`
/// ([`StorageError::ActivationUnsupported`]); the working-band
/// writes `advance_working`, `advance_working_set`, `promote_working` and
/// `abandon_working_band`, and the working-band READ `max_working_seq_in_band`
/// ([`StorageError::WorkingAdvanceUnsupported`]). PINNED BY PROJECTION:
/// `node_ids` and `open_nodes_with_id_prefix`, whose defaults map
/// `Storage::nodes` — i.e. THIS view's pin-forcing override — so what they
/// stream is already the pinned rows and an override would duplicate the pin at
/// a second site.
///
/// This set is the one whose safety lives in a FOREIGN crate: a default flipped
/// to a fabricating `Ok` — the shape overridden above for the two band reads —
/// or a NEW default arriving with no classification would open a door with no
/// edit to this file.
/// `the_inherited_defaults_are_classified_and_refuse_or_pin_through_the_view`
/// therefore RANGES over the trait's method set instead of counting it.
struct CommittedOnlyReads<'a>(&'a dyn Storage, hylla_model::SnapshotPredicate);

#[async_trait]
impl Storage for CommittedOnlyReads<'_> {
    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        self.0.nodes(NodeQuery {
            snapshot: Some(self.1),
            ..q
        })
    }

    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.0.edges(EdgeQuery {
            snapshot: Some(self.1),
            ..q
        })
    }

    async fn ensure_schema(&self) -> Result<(), StorageError> {
        Err(StorageError::ReadOnlyView {
            method: "ensure_schema",
        })
    }

    async fn upsert_artifact(
        &self,
        _r: &ArtifactRef,
        _m: &ArtifactMeta,
    ) -> Result<(), StorageError> {
        Err(StorageError::ReadOnlyView {
            method: "upsert_artifact",
        })
    }

    async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, StorageError> {
        self.0.get_artifact(r).await
    }

    async fn delete_artifact(&self, _r: &ArtifactRef) -> Result<(), StorageError> {
        Err(StorageError::ReadOnlyView {
            method: "delete_artifact",
        })
    }

    async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError> {
        self.0.list_artifacts().await
    }

    async fn ingest_checkpoint(
        &self,
        r: &ArtifactRef,
    ) -> Result<Option<IngestCheckpoint>, StorageError> {
        // Delegation is SAFE for this committed-only view, not merely convenient.
        // What this newtype suppresses is GDD WORKING-band rows (`N*SCALE+seq`) in
        // the node/edge streams. `IngestCheckpoint` carries no node/edge rows at
        // all, and its `candidate_snapshot` is by definition a COMMITTED band —
        // ingest never mints working bands, GDD does. So no working-band state can
        // reach a caller through this method, and filtering here would instead
        // fabricate a false `None`, which the port documents as unsafe (it would
        // falsely authorize a fresh apply).
        self.0.ingest_checkpoint(r).await
    }

    async fn artifact_mutation_epoch(&self, r: &ArtifactRef) -> Result<u64, StorageError> {
        // Opaque monotone counter — carries no band, no row, no content. Nothing to
        // filter, and a fabricated value would reopen the planning race.
        self.0.artifact_mutation_epoch(r).await
    }

    async fn candidate_placement(
        &self,
        _artifact: &ArtifactRef,
        _guard: &hylla_storage::CandidateGenerationGuard,
    ) -> Result<Option<hylla_storage::StoredPlacement>, StorageError> {
        // Candidate geometry requires a live generation, not this view's temporal pin.
        Err(StorageError::ReadOnlyView {
            method: "candidate_placement",
        })
    }

    async fn apply_ingest_candidate(
        &self,
        _request: IngestCandidateApply,
    ) -> Result<IngestCandidateOutcome, StorageError> {
        Err(StorageError::ReadOnlyView {
            method: "apply_ingest_candidate",
        })
    }

    async fn finalize_ingest_candidate(
        &self,
        _request: IngestFinalize,
    ) -> Result<IngestFinalizeOutcome, StorageError> {
        Err(StorageError::ReadOnlyView {
            method: "finalize_ingest_candidate",
        })
    }

    async fn abandon_ingest_candidate(
        &self,
        _r: &ArtifactRef,
        _candidate: hylla_model::Snapshot,
    ) -> Result<IngestCheckpoint, StorageError> {
        Err(StorageError::ReadOnlyView {
            method: "abandon_ingest_candidate",
        })
    }

    async fn advance_artifact_latest_version(
        &self,
        _r: &ArtifactRef,
        _candidate: hylla_model::Snapshot,
    ) -> Result<ArtifactMeta, StorageError> {
        Err(StorageError::ReadOnlyView {
            method: "advance_artifact_latest_version",
        })
    }

    async fn record_snapshot_version(
        &self,
        _r: &ArtifactRef,
        _mapping: &SnapshotVersion,
    ) -> Result<(), StorageError> {
        Err(StorageError::ReadOnlyView {
            method: "record_snapshot_version",
        })
    }

    async fn snapshot_versions(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<SnapshotVersion>, StorageError> {
        self.0.snapshot_versions(r).await
    }

    // These temporal side reads cannot be narrowed by the node/edge pin.
    // The view holds no artifact authority, and source listings have no point
    // predicate. Refuse rather than expose another scope or later publication.
    async fn summary_replacement_due(
        &self,
        _scope: &Scope,
        _id: &NodeId,
        _version: Snapshot,
        _at: Snapshot,
    ) -> Result<bool, StorageError> {
        Err(StorageError::ReadOnlyView {
            method: "summary_replacement_due",
        })
    }

    async fn summary_snapshot_sources(
        &self,
        _r: &ArtifactRef,
    ) -> Result<Vec<hylla_storage::SummarySnapshotSource>, StorageError> {
        Err(StorageError::ReadOnlyView {
            method: "summary_snapshot_sources",
        })
    }

    async fn snapshot_source_git_hash(
        &self,
        _r: &ArtifactRef,
        _snapshot: Snapshot,
    ) -> Result<Option<String>, StorageError> {
        Err(StorageError::ReadOnlyView {
            method: "snapshot_source_git_hash",
        })
    }

    async fn apply_work_embedding_forward(
        &self,
        _cs: ChangeSet,
        _expect: hylla_storage::CasExpectation,
        _routes: &[hylla_storage::WorkAddressedRoute],
        _declaration: &hylla_storage::WorkEmbeddingDeclarationId,
    ) -> Result<ApplyReport, StorageError> {
        Err(StorageError::ReadOnlyView {
            method: "apply_work_embedding_forward",
        })
    }

    async fn apply(&self, _cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        Err(StorageError::ReadOnlyView { method: "apply" })
    }

    async fn apply_cas(
        &self,
        _cs: ChangeSet,
        _expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        Err(StorageError::ReadOnlyView {
            method: "apply_cas",
        })
    }

    async fn reconcile_working_band(
        &self,
        _r: &ArtifactRef,
        _head_band: i64,
    ) -> Result<ReconcileReport, StorageError> {
        Err(StorageError::ReadOnlyView {
            method: "reconcile_working_band",
        })
    }

    async fn working_band_state(
        &self,
        _r: &ArtifactRef,
    ) -> Result<Option<WorkingBandState>, StorageError> {
        // The trait default's `Ok(None)` is TRUTHFUL only for an adapter that
        // backs no working band. The inner store here does back it, so inheriting
        // the default reports "no live session" over a store that may hold one —
        // a fabrication, and the shape that falsely authorizes a fresh apply.
        // Refusing is the only answer this view can give without inventing state.
        Err(StorageError::ReadOnlyView {
            method: "working_band_state",
        })
    }

    async fn get_mutation_node(&self, _scope: &Scope, _id: &NodeId) -> Result<Node, StorageError> {
        Err(StorageError::ReadOnlyView {
            method: "get_mutation_node",
        })
    }

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        // The trait's point read carries no query type, so the pin cannot ride on
        // it. Answered through this view's OWN pinned `nodes` stream instead of
        // the inner store's HEAD point read — the shape `StorageSource::
        // node_exists_at` above already uses. `NodeNotFound` is the trait's
        // documented miss, so an id with no row AT THE PIN reads as absent rather
        // than resolving to another session's open row.
        let mut rows = self.nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        let mut hit: Option<Node> = None;
        while let Some(node) = rows.try_next().await? {
            if &node.core.id == id {
                if hit.is_some() {
                    // The stream is DRAINED rather than short-circuited on the
                    // first match: two rows carrying one id at one pin means the
                    // pin does not identify a single node, so there is no answer
                    // to return and first-wins would pick one by row order.
                    // `ReadOnlyView` is the honest variant — its contract is a
                    // read this view cannot pin, which is exactly this — where
                    // `NodeNotFound` would deny rows that exist and
                    // `DuplicateBatchIdentity` names an apply batch, not a read.
                    return Err(StorageError::ReadOnlyView { method: "get_node" });
                }
                hit = Some(node);
            }
        }
        hit.ok_or_else(|| StorageError::NodeNotFound {
            scope: scope.clone(),
            id: id.clone(),
        })
    }

    async fn nodes_page(
        &self,
        q: NodeQuery,
        limit: std::num::NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Node>, StorageError> {
        // Same override as `nodes`: the bounded page is the API the NO-SILENT-CAPS
        // contract pushes a cursor-draining check author toward, so leaving it at
        // HEAD would put the whole leak one paging call away from the stream this
        // view exists to pin.
        self.0
            .nodes_page(
                NodeQuery {
                    snapshot: Some(self.1),
                    ..q
                },
                limit,
                after,
            )
            .await
    }

    async fn edges_page(
        &self,
        q: EdgeQuery,
        limit: std::num::NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Edge>, StorageError> {
        self.0
            .edges_page(
                EdgeQuery {
                    snapshot: Some(self.1),
                    ..q
                },
                limit,
                after,
            )
            .await
    }

    async fn dep_drift(&self, r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError> {
        self.0.dep_drift(r).await
    }

    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, StorageError> {
        // The adapter's aggregate is a `version_end IS NULL` COUNT/MAX with no
        // band or snapshot predicate, so delegating returns a HEAD marker inside
        // a committed-pinned result: counts that include another session's
        // overlay and a `max_snapshot` that surfaces a foreign scaled working
        // seq. Recomputed off this view's own pinned streams instead — trading
        // the trait's O(1) aggregate for O(rows in scope), which a check run
        // already pays, because a marker that answers a different temporal
        // question than the reads beside it is worse than a slower one.
        let mut node_count: u64 = 0;
        let mut max_snapshot: i64 = 0;
        let mut nodes = self.nodes(NodeQuery {
            scope: scope.clone(),
            ..Default::default()
        });
        while let Some(node) = nodes.try_next().await? {
            node_count += 1;
            max_snapshot = max_snapshot.max(node.version.version_start.value());
        }
        drop(nodes);

        let mut edge_count: u64 = 0;
        let mut edges = self.edges(EdgeQuery {
            scope,
            ..Default::default()
        });
        while let Some(edge) = edges.try_next().await? {
            edge_count += 1;
            max_snapshot = max_snapshot.max(edge.version.version_start.value());
        }

        Ok(GraphHead {
            node_count,
            edge_count,
            max_snapshot,
        })
    }

    async fn high_water(&self, _scope: &Scope) -> Result<Snapshot, StorageError> {
        // It places the next write, and this view takes none. Its inherited
        // default would drain the pinned rows and report their closes, which
        // lie past the pin.
        Err(StorageError::ReadOnlyView {
            method: "high_water",
        })
    }

    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
        // `SearchQuery` carries the same comparator, and the adapter pushes it
        // into SQL with the working-band exclusion the node/edge reads get, so a
        // check searching the graph is pinned like one traversing it.
        self.0
            .search(SearchQuery {
                snapshot: Some(self.1),
                ..q
            })
            .await
    }

    fn vector(&self) -> Option<&dyn VectorIndex> {
        // `None` is the capability probe's own honest answer here, not a
        // suppression: `VectorIndex::top_k` takes no snapshot and answers at
        // HEAD by contract, so THIS view backs no vector index a pinned caller
        // may use. Handing the inner index through would let a check read HEAD
        // by the one door that cannot carry a pin — the pairing the MCP search
        // boundary already refuses.
        None
    }
}

/// The `deps/ci-workflow-exposure` cross-surface JOIN check name — reads the
/// `hylla-deps` `flags`-edge JOIN (NOT a [`hylla_checks::GraphCheck`] impl) and
/// surfaces every finding that targets a CI (`gh_actions`) workflow node, so a
/// `trace-dependencies` skill run returns the dep group AND the workflow
/// exposure in one read (the S4 gh_actions-join deliverable, made reachable
/// through the ONE user-facing skill path).
const CI_WORKFLOW_EXPOSURE_CHECK: &str = "deps/ci-workflow-exposure";

/// The surface prefix (`kind` before the first `.`) a CI-workflow finding
/// target belongs to — the JOIN slice [`CI_WORKFLOW_EXPOSURE_CHECK`] keeps.
const CI_SURFACE: &str = "ci";

/// The concrete [`hylla_skill::CheckRegistry`] wiring the MCP check-pack names
/// to their producers (FORK-A: the port trait is provider-pure in
/// `hylla-skill`; the impls — which alone link `hylla-checks`/`hylla-deps`/
/// `hylla-findings` — live here in the MCP wiring): the three S3a
/// [`hylla_checks::GraphCheck`] pairing checks (DL-56) PLUS the S4
/// [`CI_WORKFLOW_EXPOSURE_CHECK`] cross-surface JOIN.
///
/// Borrows `&dyn Storage` because a check run is a scoped read within a single
/// `run_skill_run` call; the pack is fixed now, further packs planned (the
/// seam's justification). Carries the call's resolved read point alongside it
/// because the checks themselves take no pin — [`CommittedOnlyReads`] applies
/// it to their reads — and the server's declared units, which decide each
/// pairing check's scope.
struct Tier2CheckRegistry<'a>(
    &'a dyn hylla_storage::Storage,
    hylla_model::SnapshotPredicate,
    Option<&'a hylla_checks::DeclaredUnits>,
);

impl hylla_skill::CheckRegistry for Tier2CheckRegistry<'_> {
    fn contains(&self, name: &str) -> bool {
        name == CI_WORKFLOW_EXPOSURE_CHECK
            || matches!(
                name,
                "tier2.resource-acquire-without-release"
                    | "tier2.lock-acquire-without-release"
                    | "tier2.spawn-without-join"
            )
    }

    async fn run_check(
        &self,
        name: &str,
        scope: &Scope,
    ) -> Result<Vec<hylla_skill::Finding>, hylla_skill::CheckRunError> {
        use hylla_checks::GraphCheck;

        // Tier-2 pairing checks read a whole artifact subtree; a non-artifact
        // (corpus) scope has no artifact to load — fail loud rather than run an
        // empty check. Skill scope_keys resolve to `Scope::Artifact` via the
        // authority funnel, so this is a defensive typed guard, not a hot path.
        //
        // The box carries a `String` this branch formats itself, so it cannot
        // carry a storage refusal for `read_only_view_method` to recover. Box
        // an error type that can carry one here and that enumeration owes its
        // name.
        let artifact = match scope {
            Scope::Artifact(artifact) => artifact,
            other => {
                return Err(hylla_skill::CheckRunError::Failed {
                    name: name.to_string(),
                    source: format!("tier-2 checks require an artifact scope; got {other:?}")
                        .into(),
                });
            }
        };

        // The cross-surface JOIN check is NOT a `GraphCheck` — it reads every
        // `flags` edge (hylla-deps) over the SAME committed-only view and keeps
        // the ones targeting a CI workflow. Handled before the `GraphCheck`
        // dispatch so a trace-dependencies run folds workflow exposure in
        // alongside its bounded `depends_on` group.
        if name == CI_WORKFLOW_EXPOSURE_CHECK {
            let committed = CommittedOnlyReads(self.0, self.1);
            let findings = hylla_deps::cross_surface_findings(&committed, artifact)
                .await
                .map_err(|err| hylla_skill::CheckRunError::Failed {
                    name: name.to_string(),
                    source: Box::new(err),
                })?;
            return Ok(findings
                .into_iter()
                .filter(|f| f.surface == CI_SURFACE)
                .map(|f| ci_workflow_exposure_finding(name, &f))
                .collect());
        }

        let declared: fn(hylla_checks::DeclaredUnits) -> Box<dyn GraphCheck> = match name {
            "tier2.resource-acquire-without-release" => {
                |u| Box::new(hylla_checks::ResourceLeakCheck::declared(u))
            }
            "tier2.lock-acquire-without-release" => {
                |u| Box::new(hylla_checks::LockBalanceCheck::declared(u))
            }
            "tier2.spawn-without-join" => {
                |u| Box::new(hylla_checks::SpawnHygieneCheck::declared(u))
            }
            other => {
                return Err(hylla_skill::CheckRunError::UnknownCheck {
                    name: other.to_string(),
                });
            }
        };
        let units = self.2.ok_or_else(|| hylla_skill::CheckRunError::Failed {
            name: name.to_string(),
            source: Box::new(crate::PairingUnitsNotConfigured),
        })?;
        let check = declared(units.clone());

        // Run the check at the call's pin: the checks issue HEAD queries, so the
        // view supplies the read point and storage decides the band (§14.1).
        let committed = CommittedOnlyReads(self.0, self.1);
        let findings = check.run(&committed, artifact).await.map_err(|err| {
            hylla_skill::CheckRunError::Failed {
                name: name.to_string(),
                source: Box::new(err),
            }
        })?;

        Ok(findings
            .into_iter()
            .map(|f| skill_finding_from(name, f))
            .collect())
    }
}

/// Projects a `hylla-findings` [`hylla_findings::Finding`] onto the
/// provider-pure [`hylla_skill::Finding`] (which cannot name the richer type):
/// `message` = the falsifiable rule id headline, `check` = the composed check's
/// name, `reasons`/`source_location` carried through verbatim.
fn skill_finding_from(check: &str, f: hylla_findings::Finding) -> hylla_skill::Finding {
    hylla_skill::Finding {
        message: f.rule_id,
        check: check.to_string(),
        reasons: f.reasons,
        source_location: f.source_location.map(|loc| hylla_skill::SourceLocation {
            file_path: loc.file_path.to_string(),
            start_line: loc.start_line,
            start_column: loc.start_column,
        }),
    }
}

/// Projects a `hylla-deps` [`hylla_deps::CrossSurfaceFinding`] targeting a CI
/// workflow onto the provider-pure [`hylla_skill::Finding`]: `message`/`check`
/// = the JOIN check's rule id, `reasons` names WHICH finding flags WHICH
/// workflow node (falsifiable, never a verdict — §1.1.20), `source_location`
/// absent since the JOIN carries node ids, not file spans.
fn ci_workflow_exposure_finding(
    check: &str,
    finding: &hylla_deps::CrossSurfaceFinding,
) -> hylla_skill::Finding {
    hylla_skill::Finding {
        message: check.to_string(),
        check: check.to_string(),
        reasons: vec![format!(
            "finding {} ({}) flags CI workflow node {} ({})",
            finding.finding_id, finding.finding_kind, finding.target_id, finding.target_kind
        )],
        source_location: None,
    }
}

/// `(name, one-line summary, skill-def TOML)` for every built-in skill this
/// spawn exposes — see module doc for why this is fixed rather than loaded
/// from `.hylla/skills/`.
const BUILTIN_SKILLS: &[(&str, &str, &str)] = &[
    (
        "trace-imports",
        "Bounded BFS along imports edges from the given seeds.",
        r#"
        name = "trace-imports"
        scope_key = "target"
        edge_kinds = ["imports"]
        bound = 50
        "#,
    ),
    (
        "trace-calls",
        "Bounded BFS along calls edges from the given seeds.",
        r#"
        name = "trace-calls"
        scope_key = "target"
        edge_kinds = ["calls"]
        bound = 50
        "#,
    ),
    (
        "trace-dependencies",
        "Bounded BFS along depends_on edges from the given seeds (within-corpus dep graph, S4) PLUS the deps/ci-workflow-exposure cross-surface JOIN.",
        r#"
        name = "trace-dependencies"
        scope_key = "target"
        edge_kinds = ["depends_on"]
        bound = 50
        checks = [
            "deps/ci-workflow-exposure",
        ]
        "#,
    ),
    (
        "audit-resource-pairing",
        "Bounded imports pull PLUS the tier-2 resource/lock/spawn pairing checks (DL-56 check-pack).",
        r#"
        name = "audit-resource-pairing"
        scope_key = "target"
        edge_kinds = ["imports"]
        bound = 50
        checks = [
            "tier2.resource-acquire-without-release",
            "tier2.lock-acquire-without-release",
            "tier2.spawn-without-join",
        ]
        "#,
    ),
];

/// One built-in skill, wire-shaped.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SkillListEntry {
    /// The skill's name, the `skill_name` a `hylla_skill_run` call
    /// resolves.
    pub name: String,
    /// One-line purpose.
    pub summary: String,
    /// The graph-checks this skill runs alongside its bounded pull (DL-56
    /// check-pack composition), by name — empty for a pure pull. Surfaced here
    /// (schemars schema) so a caller sees WHICH checks a skill will evaluate
    /// before running it; the check names resolve against the spawn's
    /// [`Tier2CheckRegistry`] at run time.
    pub checks: Vec<String>,
}

/// `hylla_skill_list` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SkillListOutput {
    /// Every skill available to the current spawn.
    pub skills: Vec<SkillListEntry>,
}

/// Wire params for `hylla_skill_run`.
///
/// Carries the SAME authority every other read tool does (`artifact_id` +
/// `branch`, optional `version_pin` and `version_range`): the
/// traversal is artifact/branch/snapshot-pinned through the shared
/// [`HyllaServer::resolve_authority`] funnel BEFORE any storage touch, so a
/// bound spawn structurally cannot walk another branch or a later snapshot
/// (INV-201). `deny_unknown_fields`: a misspelled/extra param is a loud
/// deserialization error, never a silently-ignored no-op (SPEC §1.1.22).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SkillRunParams {
    /// The skill to run, by name (see `hylla_skill_list`).
    pub skill_name: String,
    /// The bound artifact the skill's `scope_key` resolves to — MANDATORY
    /// authority (SPEC §3.1.3).
    pub artifact_id: String,
    /// The bound artifact's branch — MANDATORY; branch is an identity key,
    /// never a wildcard.
    pub branch: String,
    /// The snapshot pin this traversal is fixed at, in canonical wire spelling
    /// (`@LATEST` | `snapshot:<i64>` | `release:<x.y.z>` | `git_hash:<hash>`) —
    /// resolved to a concrete committed snapshot BEFORE storage, then threaded
    /// into every edge read so the walk cannot cross it. Omit it to walk the
    /// latest.
    #[serde(default)]
    pub version_pin: Option<String>,
    /// Optional fixed diff window (`<lower>..<upper>` in `version_pin`
    /// spellings); its resolved upper may never exceed the pin.
    #[serde(default)]
    pub version_range: Option<String>,
    /// The BFS seed node ids (typically a prior `hylla_search` result).
    pub seeds: Vec<String>,
}

/// A bounded-BFS graph pull, wire-shaped — mirrors
/// [`hylla_skill::GraphGroup`] field-for-field.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GraphGroupDto {
    /// Nodes visited, in BFS discovery order.
    pub nodes: Vec<String>,
    /// The bound this walk was run with.
    pub bound: u32,
    /// True when more nodes were reachable than `bound` allowed in — the
    /// explicit, non-silent truncation signal (SPEC §1.1.22).
    pub truncated: bool,
}

/// One suggested follow-up, wire-shaped — never a verdict, just "this edge
/// leads somewhere the bounded walk didn't go" (SPEC §1.1.20).
#[derive(Debug, Serialize, JsonSchema)]
pub struct SuggestedNextDto {
    /// The node just outside the group's boundary.
    pub node: String,
    /// The kind of the edge that leads to it.
    pub via_edge_kind: String,
}

/// Where a finding points on disk, wire-shaped — mirrors
/// [`hylla_skill::SourceLocation`].
#[derive(Debug, Serialize, JsonSchema)]
pub struct SourceLocationDto {
    /// Repo-relative path the finding points into.
    pub file_path: String,
    /// 1-based start line, when the check resolved one.
    pub start_line: Option<u32>,
    /// 1-based start column, when the check resolved one.
    pub start_column: Option<u32>,
}

/// One finding from a skill's composed check-pack, wire-shaped — mirrors
/// [`hylla_skill::Finding`]. Carries `reasons` + `source_location` so it is
/// FALSIFIABLE (why + where), never a verdict (§1.1.20).
#[derive(Debug, Serialize, JsonSchema)]
pub struct FindingDto {
    /// One-line headline (the check's rule id, or a plain walk observation).
    pub message: String,
    /// The check that produced this finding; empty for a walk observation.
    pub check: String,
    /// Why the finding fired — falsifiable, one reason per entry.
    pub reasons: Vec<String>,
    /// Where the finding points, when the check resolved a location.
    pub source_location: Option<SourceLocationDto>,
}

/// `hylla_skill_run` output — group + findings + suggested_next +
/// unknowns, and by construction (this type has exactly these four public
/// fields) never a verdict or decision.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SkillRunOutput {
    /// The bounded graph pull this skill performed.
    pub group: GraphGroupDto,
    /// Findings from the skill's composed check-pack (empty for a pure pull —
    /// then byte-identical `[]` to a pre-DL-56 run).
    pub findings: Vec<FindingDto>,
    /// Deterministic follow-up candidates.
    pub suggested_next: Vec<SuggestedNextDto>,
    /// Free-text gaps the caller should know about.
    pub unknowns: Vec<String>,
}

#[tool_router(router = skill_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Lists the skills available to the current spawn.
    #[tool(
        name = "hylla_skill_list",
        description = "Lists the skills available to the current spawn."
    )]
    async fn hylla_skill_list_tool(&self) -> Result<Json<SkillListOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_skill_list")?;
        Ok(self.run_skill_list())
    }

    /// Runs a named skill: a bounded, scope-resolved graph pull
    /// returning a `GraphGroup` + findings + `suggested_next` + unknowns —
    /// never a verdict (SPEC §1.1.20/§6.13).
    #[tool(
        name = "hylla_skill_run",
        description = "Runs a named skill: a bounded graph pull plus its composed check-pack findings."
    )]
    async fn hylla_skill_run_tool(
        &self,
        Parameters(params): Parameters<SkillRunParams>,
    ) -> Result<Json<SkillRunOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_skill_run")?;
        self.run_skill_run(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl HyllaServer {
    fn run_skill_list(&self) -> Json<SkillListOutput> {
        Json(SkillListOutput {
            skills: BUILTIN_SKILLS
                .iter()
                .map(|(name, summary, toml)| SkillListEntry {
                    name: (*name).to_string(),
                    summary: (*summary).to_string(),
                    // `checks` is authored in the def's TOML; surface it so a
                    // caller sees a skill's check-pack before running it. The
                    // builtins are a compile-time-fixed const validated by
                    // `every_builtin_skill_def_parses` — a parse failure here
                    // would be a broken build, not a user error (same posture as
                    // the def parse in `run_skill_run`).
                    checks: hylla_skill::SkillDef::from_toml(toml)
                        .expect("BUILTIN_SKILLS TOML parses (every_builtin_skill_def_parses)")
                        .checks,
                })
                .collect(),
        })
    }

    async fn run_skill_run(
        &self,
        params: SkillRunParams,
    ) -> Result<SkillRunOutput, SkillToolError> {
        let (_, _, toml) = BUILTIN_SKILLS
            .iter()
            .find(|(name, _, _)| *name == params.skill_name)
            .ok_or_else(|| SkillToolError::SkillNotFound {
                name: params.skill_name.clone(),
            })?;
        let skill_def = hylla_skill::SkillDef::from_toml(toml)?;

        // Authority mandatory: resolve the call's artifact/branch/pin through the
        // shared funnel BEFORE any traversal — `bounded.artifact_ref` is the ONE
        // scope the walk may touch and `bounded.at` the snapshot every edge read
        // is fixed at. A partial/out-of-scope tuple fails loud here, pre-storage.
        let bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                params.version_pin.as_deref(),
                params.version_range.as_deref(),
            )
            .await?;
        let mut scopes = hylla_skill::ScopeRegistry::new();
        scopes.register(
            skill_def.scope_key.clone(),
            Scope::Artifact(bounded.artifact_ref.clone()),
        );

        let seeds: Vec<NodeId> = params
            .seeds
            .into_iter()
            .map(super::search::parse_node_id)
            .collect();

        let source = StorageSource(self.storage());
        // The composed check-pack runs against the SAME bound storage the pull
        // reads; `Tier2CheckRegistry` alone links `hylla-checks` (FORK-A). An
        // unknown/blank check name is fail-loud (`CheckRunError`), never a silent
        // skip (FORK-B); findings are token-bounded + truncation reported by
        // `run_skill_with_checks`.
        let checks = Tier2CheckRegistry(self.storage(), bounded.at, self.pairing_units());
        let result = hylla_skill::run_skill_with_checks(
            &source,
            &scopes,
            &skill_def,
            &seeds,
            Some(bounded.at),
            &checks,
        )
        .await?;

        // The check pack reads at the SAME pin the pull does, so a pinned run
        // has no second temporal question to disclose. A GDD WORKING pin — the
        // one read point whose rows would span both bands — never reaches here:
        // the authority funnel REFUSES it, because a session-less caller cannot
        // address another session's overlay at all. A refusal is what NO SILENT
        // CAPS owes here, and a disclosure beside it would describe a run the
        // gate makes unreachable.
        let unknowns = result.unknowns;

        Ok(SkillRunOutput {
            group: GraphGroupDto {
                nodes: result
                    .group
                    .nodes
                    .into_iter()
                    .map(|n| n.to_string())
                    .collect(),
                bound: result.group.bound.get(),
                truncated: result.group.truncated,
            },
            findings: result
                .findings
                .into_iter()
                .map(|f| FindingDto {
                    message: f.message,
                    check: f.check,
                    reasons: f.reasons,
                    source_location: f.source_location.map(|loc| SourceLocationDto {
                        file_path: loc.file_path,
                        start_line: loc.start_line,
                        start_column: loc.start_column,
                    }),
                })
                .collect(),
            suggested_next: result
                .suggested_next
                .into_iter()
                .map(|s| SuggestedNextDto {
                    node: s.node.to_string(),
                    via_edge_kind: s.via_edge_kind,
                })
                .collect(),
            unknowns,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, HashHex, Locator, Node, NodeCore,
        NodeIdBuilder, Snapshot, SnapshotWindow,
    };
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-skill-fixture", "main").unwrap()
    }

    /// A node opened at COMMITTED band 1 (scaled) — so `@LATEST` and an explicit
    /// `snapshot:` pin both resolve deterministically through the authority
    /// funnel (unscaled `Snapshot::new` would collapse to a working-band head).
    fn node(artifact: &ArtifactRef, segment: &str) -> Node {
        node_at(artifact, segment, 1)
    }

    /// A node opened at COMMITTED band `band`.
    fn node_at(artifact: &ArtifactRef, segment: &str, band: i64) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: "code.Function".into(),
                name: segment.into(),
                locator: None,
                content: None,
                veracity: None,
                own_content_fingerprint: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(band).unwrap()),
            enrichment: None,
        }
    }

    fn imports_edge(artifact: &ArtifactRef, from: &Node, to: &Node) -> Edge {
        imports_edge_at(artifact, from, to, 1)
    }

    /// A COMMITTED-band node whose locator's `file_path` is `file`, so
    /// `evict_file_paths:[file]` closes exactly this node's window. `node_at`
    /// leaves `locator: None` (unmatchable by eviction) — the endpoint-eviction
    /// leak test needs a file-addressable row to evict.
    fn located_node_at(artifact: &ArtifactRef, file: &str, band: i64) -> Node {
        let mut n = node_at(artifact, file, band);
        n.core.locator = Some(Locator {
            file_path: file.into(),
            start_byte: 0,
            end_byte: 10,
            start_line: 1,
            start_col: 0,
            end_line: 1,
            end_col: 10,
            region_hash: HashHex::parse("ea797be75ac87c05").expect("valid hex"),
            file_raw_hash: HashHex::parse("ea797be75ac87c05").expect("valid hex"),
            file_norm_hash: HashHex::parse("eff696b098387009").expect("valid hex"),
        });
        n
    }

    /// An `imports` edge opened at COMMITTED band `band`; `snap` may also be a
    /// raw working-band value via [`Snapshot::new`] for the is-working guard test.
    fn imports_edge_at(artifact: &ArtifactRef, from: &Node, to: &Node, band: i64) -> Edge {
        edge_with_snapshot(artifact, from, to, Snapshot::committed(band).unwrap())
    }

    fn edge_with_snapshot(
        artifact: &ArtifactRef,
        from: &Node,
        to: &Node,
        version_start: Snapshot,
    ) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(version_start),
        }
    }

    #[tokio::test]
    async fn hylla_skill_list_returns_every_builtin_skill() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let Json(out) = server.run_skill_list();
        assert_eq!(out.skills.len(), BUILTIN_SKILLS.len());
        assert!(out.skills.iter().any(|r| r.name == "trace-imports"));
        // S4: the within-corpus depends_on dep-nav skill is exposed.
        assert!(out.skills.iter().any(|r| r.name == "trace-dependencies"));
    }

    /// The load-bearing acceptance behavior: `hylla_skill_run` returns a
    /// real, bounded `GraphGroup` (with truncation reported) walked over a
    /// real SQLite-backed store.
    #[tokio::test]
    async fn hylla_skill_run_returns_a_bounded_graph_group() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let a = node(&artifact, "a.rs");
        let b = node(&artifact, "b.rs");
        let c = node(&artifact, "c.rs");
        let edges = vec![
            imports_edge(&artifact, &a, &b),
            imports_edge(&artifact, &b, &c),
        ];

        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), b.clone(), c.clone()],
                edges,
            })
            .await
            .expect("apply");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let out = server
            .run_skill_run(SkillRunParams {
                skill_name: "trace-imports".into(),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                version_pin: Some("@LATEST".into()),
                version_range: None,
                seeds: vec![a.core.id.to_string()],
            })
            .await
            .expect("skill_run");

        // `trace-imports`'s bound (50) comfortably fits this 3-node chain,
        // so the walk visits every reachable node and reports no
        // truncation.
        assert_eq!(
            out.group.nodes,
            vec![
                a.core.id.to_string(),
                b.core.id.to_string(),
                c.core.id.to_string()
            ]
        );
        assert!(!out.group.truncated);
        assert_eq!(out.unknowns.len(), 0);
    }

    #[tokio::test]
    async fn hylla_skill_run_rejects_an_unknown_skill_name() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));
        let artifact = artifact();

        let err = server
            .run_skill_run(SkillRunParams {
                skill_name: "does-not-exist".into(),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                version_pin: Some("@LATEST".into()),
                version_range: None,
                seeds: Vec::new(),
            })
            .await
            .expect_err("an unknown skill name must be a typed error");
        assert!(matches!(
            err,
            SkillToolError::SkillNotFound { name } if name == "does-not-exist"
        ));
    }

    /// Applies each `(nodes, edges)` band as its OWN changeset (forward-only per
    /// artifact+branch) so a fixture can span multiple committed bands and
    /// branches — a single changeset cannot mint band N then band N+1.
    async fn server_with_bands(bands: Vec<(Scope, Vec<Node>, Vec<Edge>)>) -> HyllaServer {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        for (scope, nodes, edges) in bands {
            storage
                .apply(ChangeSet {
                    scope,
                    evict_file_paths: Vec::new(),
                    nodes,
                    edges,
                })
                .await
                .expect("apply band");
        }
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
    }

    fn run_params(artifact: &ArtifactRef, pin: &str, seeds: Vec<String>) -> SkillRunParams {
        SkillRunParams {
            skill_name: "trace-imports".into(),
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            version_pin: Some(pin.into()),
            version_range: None,
            seeds,
        }
    }

    /// AC2: a band-1 pin excludes an edge (and its endpoint) minted at band 2 —
    /// the traversal read is snapshot-bounded, not a HEAD widening.
    #[tokio::test]
    async fn hylla_skill_run_pin_n_cannot_see_n_plus_1() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let a = node_at(&artifact, "a.rs", 1);
        let b = node_at(&artifact, "b.rs", 1);
        let c = node_at(&artifact, "c.rs", 2);
        let server = server_with_bands(vec![
            (
                scope.clone(),
                vec![a.clone(), b.clone()],
                vec![imports_edge_at(&artifact, &a, &b, 1)],
            ),
            (
                scope,
                vec![c.clone()],
                vec![imports_edge_at(&artifact, &a, &c, 2)],
            ),
        ])
        .await;

        let pin = format!("snapshot:{}", Snapshot::committed(1).unwrap().value());
        let at_1 = server
            .run_skill_run(run_params(&artifact, &pin, vec![a.core.id.to_string()]))
            .await
            .expect("skill at band 1");
        assert_eq!(
            at_1.group.nodes,
            vec![a.core.id.to_string(), b.core.id.to_string()],
            "band-1 pin sees a,b — never the band-2 endpoint c"
        );

        let head = server
            .run_skill_run(run_params(
                &artifact,
                "@LATEST",
                vec![a.core.id.to_string()],
            ))
            .await
            .expect("skill at HEAD");
        assert_eq!(head.group.nodes.len(), 3, "@LATEST (band 2) reaches c too");

        let unpinned = server
            .run_skill_run(SkillRunParams {
                version_pin: None,
                ..run_params(&artifact, &pin, vec![a.core.id.to_string()])
            })
            .await
            .expect("skill unpinned");
        assert_eq!(
            unpinned.group.nodes, head.group.nodes,
            "no pin walks the latest (DL-257)"
        );
    }

    /// AC: a main-bound skill never traverses a dev-branch edge/endpoint.
    #[tokio::test]
    async fn hylla_skill_run_branch_a_cannot_see_branch_b() {
        let main = artifact();
        let dev = ArtifactRef::new("github.com/hylla-io/mcp-skill-fixture", "dev").unwrap();
        let main_a = node(&main, "a.rs");
        let main_b = node(&main, "b.rs");
        let dev_a = node(&dev, "a.rs");
        let dev_b = node(&dev, "b.rs");
        let server = server_with_bands(vec![
            (
                Scope::Artifact(main.clone()),
                vec![main_a.clone(), main_b.clone()],
                vec![imports_edge(&main, &main_a, &main_b)],
            ),
            (
                Scope::Artifact(dev.clone()),
                vec![dev_a.clone(), dev_b.clone()],
                vec![imports_edge(&dev, &dev_a, &dev_b)],
            ),
        ])
        .await;

        let out = server
            .run_skill_run(run_params(
                &main,
                "@LATEST",
                vec![main_a.core.id.to_string()],
            ))
            .await
            .expect("skill on main");
        assert_eq!(
            out.group.nodes,
            vec![main_a.core.id.to_string(), main_b.core.id.to_string()],
            "a main-bound traversal never crosses into dev"
        );
    }

    /// A `region_hash` anchor for the located working-overlay row.
    const REGION_HEX: &str = "ea797be75ac87c05";

    /// The four-arm band fixture every band test here reads: legacy band-0 raw
    /// content (`Snapshot::new(1)`, applied first — `apply` is forward-only),
    /// committed band 1, a LATER committed band 2, and a SCALED in-flight
    /// overlay minted through the production `advance_working_set` leg. Returns
    /// the seed `a`, the committed endpoint `b`, the legacy endpoint, the band-2
    /// endpoint, the overlay node `w`, and the working snapshot it opened at.
    ///
    /// WHY a real overlay and not a raw sub-SCALE mint: `Snapshot::is_working` is
    /// true for a legacy raw value too, so a `Snapshot::new` "working" edge tests
    /// the LEGACY class while claiming to test the working band. Plain `apply`
    /// and the `VeracityWrite` CAS arm reject a scaled working row outright, so
    /// the row storage's committed-pin guard excludes reaches the store only
    /// through `advance_working_set` or the `Structural` CAS arm; this fixture
    /// takes the `advance_working_set` leg.
    ///
    /// WHY band 2 exists: at a `committed(1)` pin the overlay at `working(1,1)`
    /// is already excluded by the window's `version_start <= pin` arm, so that
    /// pin cannot tell the band guard apart from ordinary window ordering. Only
    /// a pin ABOVE the overlay's start leaves the band clause as the sole
    /// exclusion — that is the arm a deleted band guard reddens.
    async fn band_fixture(
        artifact: &ArtifactRef,
    ) -> (SqliteStorage, Node, Node, Node, Node, Node, Snapshot) {
        let scope = Scope::Artifact(artifact.clone());
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");

        let a = node_at(artifact, "a.rs", 1);
        let b = node_at(artifact, "b.rs", 1);
        let later = node_at(artifact, "later.rs", 2);
        let legacy = Node {
            version: SnapshotWindow::open(Snapshot::new(1)),
            ..node_at(artifact, "legacy.rs", 1)
        };
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![legacy.clone()],
                edges: vec![edge_with_snapshot(artifact, &a, &legacy, Snapshot::new(1))],
            })
            .await
            .expect("apply legacy raw band");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), b.clone()],
                edges: vec![imports_edge_at(artifact, &a, &b, 1)],
            })
            .await
            .expect("apply committed band 1");

        let working = Snapshot::working(1, 1).unwrap();
        let w = hylla_test_support::fixtures::make_located_node(
            artifact,
            "w.rs",
            working.value(),
            REGION_HEX,
        );
        storage
            .advance_working_set(vec![
                hylla_storage::WorkingSetOp::Open(hylla_storage::WorkingOpen { node: w.clone() }),
                hylla_storage::WorkingSetOp::EdgeOpen(hylla_storage::WorkingEdgeOpen {
                    edge: edge_with_snapshot(artifact, &a, &w, working),
                }),
            ])
            .await
            .expect("advance working set");

        // Band 2 lands AFTER the overlay opened: `advance_working_set` binds a
        // session to the CURRENT committed band, so within this two-band fixture
        // that is the ordering that leaves the overlay BELOW a committed pin.
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![later.clone()],
                edges: vec![imports_edge_at(artifact, &a, &later, 2)],
            })
            .await
            .expect("apply committed band 2");

        // The doc argument above holds while the STORED overlay start sits below
        // the band-2 pin, so pin the stored row rather than the value handed to
        // the write: a fixture that mints the overlay at the later band would let
        // the negative arm pass on the window bound instead of the band clause.
        // Read BELOW the last fixture write so this unpinned `get_node` is also a
        // head control over the state the tests actually receive — it resolves an
        // OPEN row in this scope, artifact and branch AFTER every write, so
        // neither a closed window nor a scope, artifact or branch mismatch is what
        // excludes the overlay at the band-2 pin.
        let stored = storage
            .get_node(&scope, &w.core.id)
            .await
            .expect("the stored overlay resolves at HEAD");
        assert!(
            stored.version.version_start.value() < Snapshot::committed(2).unwrap().value(),
            "the stored overlay must start BELOW the committed(2) pin, or the band clause is not what excludes it there: {:?}",
            stored.version.version_start
        );

        (storage, a, b, legacy, later, w, working)
    }

    /// AC (B3 hydration class): another session's in-flight edge — a SCALED
    /// working overlay opened through `advance_working_set` — never surfaces in a
    /// committed-pinned skill. The legacy arm is the other half of that same
    /// rule: a band-0 raw edge IS visible at a committed pin, so the traversal
    /// must yield its endpoint. WHICH storage clause does the excluding is not
    /// decided here (at this pin the window ordering alone suffices) — the
    /// band-2 arm of
    /// [`storage_source_answers_exactly_what_the_storage_read_yields_at_each_pin`]
    /// isolates it.
    #[tokio::test]
    async fn hylla_skill_run_working_band_edge_never_surfaces() {
        let artifact = artifact();
        let (storage, a, b, legacy, _later, w, _working) = band_fixture(&artifact).await;
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let pin = format!("snapshot:{}", Snapshot::committed(1).unwrap().value());
        let out = server
            .run_skill_run(run_params(&artifact, &pin, vec![a.core.id.to_string()]))
            .await
            .expect("committed-pinned skill");

        assert!(
            !out.group.nodes.contains(&w.core.id.to_string()),
            "another session's in-flight endpoint must never surface in a committed traversal"
        );
        assert!(
            out.group.nodes.contains(&b.core.id.to_string()),
            "the committed edge still traverses"
        );
        assert!(
            out.group.nodes.contains(&legacy.core.id.to_string()),
            "a legacy band-0 raw edge IS visible at a committed pin, so its endpoint traverses"
        );
    }

    /// A tier-2 check is handed the WHOLE `&dyn Storage`, so a read this view
    /// leaves delegating verbatim answers at HEAD inside a committed-pinned
    /// result. This drains `nodes_page` — the API the NO-SILENT-CAPS paging
    /// contract points a check author at — and point-reads `get_node` through a
    /// real [`hylla_checks::GraphCheck`], holding both to the reference answer
    /// the pinned `nodes` stream gives. The unpinned control proves the overlay
    /// is pageable, so its absence is the pin excluding it, not an inert row.
    #[tokio::test]
    async fn committed_only_reads_pins_the_page_and_point_reads_a_check_can_take() {
        struct PagingCheck {
            scope: Scope,
            overlay: NodeId,
            committed: NodeId,
            paged: std::sync::Mutex<Vec<String>>,
            overlay_point: std::sync::Mutex<Option<Result<Node, StorageError>>>,
            committed_point: std::sync::Mutex<Option<Result<Node, StorageError>>>,
        }

        #[async_trait]
        impl hylla_checks::GraphCheck for PagingCheck {
            fn name(&self) -> &str {
                "test.paging-reader"
            }

            fn doc(&self) -> &str {
                "drains nodes_page and point-reads get_node through whatever store it is handed"
            }

            async fn run(
                &self,
                store: &dyn Storage,
                _artifact: &ArtifactRef,
            ) -> Result<Vec<hylla_findings::Finding>, hylla_checks::CheckError> {
                let page = store
                    .nodes_page(
                        NodeQuery {
                            scope: Some(self.scope.clone()),
                            ..Default::default()
                        },
                        std::num::NonZeroU32::new(64).unwrap(),
                        None,
                    )
                    .await?;
                assert!(!page.truncated, "the fixture fits one page");
                *self.paged.lock().unwrap() =
                    page.items.iter().map(|n| n.core.id.to_string()).collect();
                *self.overlay_point.lock().unwrap() =
                    Some(store.get_node(&self.scope, &self.overlay).await);
                *self.committed_point.lock().unwrap() =
                    Some(store.get_node(&self.scope, &self.committed).await);
                Ok(Vec::new())
            }
        }

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let (storage, _a, b, legacy, later, w, _working) = band_fixture(&artifact).await;
        let pin = hylla_model::SnapshotPredicate::at(Snapshot::committed(1).unwrap());

        let check = |store_scope: &Scope| PagingCheck {
            scope: store_scope.clone(),
            overlay: w.core.id.clone(),
            committed: b.core.id.clone(),
            paged: std::sync::Mutex::new(Vec::new()),
            overlay_point: std::sync::Mutex::new(None),
            committed_point: std::sync::Mutex::new(None),
        };

        // The reference answer: what the PINNED node stream yields at this pin.
        let mut expected: Vec<String> = Vec::new();
        let mut rows = storage.nodes(NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(pin),
            ..Default::default()
        });
        while let Some(row) = rows.try_next().await.expect("node row") {
            expected.push(row.core.id.to_string());
        }
        expected.sort();
        assert!(
            expected.contains(&b.core.id.to_string())
                && expected.contains(&legacy.core.id.to_string()),
            "the pinned reference must be non-empty content, not an accidental empty set: {expected:?}"
        );
        assert!(
            !expected.contains(&w.core.id.to_string())
                && !expected.contains(&later.core.id.to_string()),
            "the pinned reference excludes the overlay and the later band: {expected:?}"
        );

        use hylla_checks::GraphCheck;

        let pinned = check(&scope);
        pinned
            .run(&CommittedOnlyReads(&storage, pin), &artifact)
            .await
            .expect("pinned check run");
        let mut paged = pinned.paged.lock().unwrap().clone();
        paged.sort();
        assert_eq!(
            paged, expected,
            "a page drained through the view must equal the pinned stream exactly"
        );
        assert!(
            matches!(
                pinned.overlay_point.lock().unwrap().as_ref(),
                Some(Err(StorageError::NodeNotFound { .. }))
            ),
            "the overlay node has no row at this pin, so the point read misses"
        );
        let hit_id = pinned
            .committed_point
            .lock()
            .unwrap()
            .as_ref()
            .expect("the point read ran")
            .as_ref()
            .expect("the committed node resolves at its own pin")
            .core
            .id
            .clone();
        assert_eq!(hit_id, b.core.id);

        // Control: the same check over the RAW store pages the overlay in, so the
        // exclusion above is the view's pin and not an unreachable fixture row.
        let unpinned = check(&scope);
        unpinned
            .run(&storage, &artifact)
            .await
            .expect("unpinned check run");
        assert!(
            unpinned
                .paged
                .lock()
                .unwrap()
                .contains(&w.core.id.to_string()),
            "the overlay row IS pageable at HEAD: {:?}",
            unpinned.paged.lock().unwrap()
        );
    }

    /// Erases a door's success type so a whole set of them compares in ONE
    /// loop: what is under test is the refusal, never the value the call would
    /// have returned.
    fn door<T>(
        name: &'static str,
        result: Result<T, StorageError>,
    ) -> (&'static str, Result<(), StorageError>) {
        (name, result.map(|_| ()))
    }

    /// Every open node id in `scope` at HEAD — the RAW row set a read-only view
    /// must leave untouched.
    async fn open_node_ids(storage: &SqliteStorage, scope: &Scope) -> Vec<String> {
        let mut ids: Vec<String> = storage
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            })
            .map_ok(|n| n.core.id.to_string())
            .try_collect()
            .await
            .expect("node rows");
        ids.sort();
        ids
    }

    /// ORACLE for the view's ONE policy: a method either answers AT THE PIN or
    /// fails loud, so nothing answers at HEAD and nothing writes. Driven through
    /// a real [`hylla_checks::GraphCheck`] because that is the only way the view
    /// is ever reached — a check holds the whole `&dyn Storage`, so every door
    /// below is one a check can actually open.
    ///
    /// The head marker is held to the view's OWN pinned streams (drained off the
    /// RAW store with an explicit pin, so the reference cannot share a bug with
    /// the view), and the write refusal is held to the raw row set, which a
    /// forwarded `apply` would move — with the same batch applied directly
    /// afterwards as the fixture's positive control.
    #[tokio::test]
    async fn committed_only_reads_refuses_every_write_and_pins_the_head_marker() {
        struct Observed {
            vector_is_none: bool,
            doors: Vec<(&'static str, Result<(), StorageError>)>,
            head: Result<GraphHead, StorageError>,
        }

        struct PolicyCheck {
            scope: Scope,
            probe: Node,
            seen: std::sync::Mutex<Option<Observed>>,
        }

        #[async_trait]
        impl hylla_checks::GraphCheck for PolicyCheck {
            fn name(&self) -> &str {
                "test.policy-reader"
            }

            fn doc(&self) -> &str {
                "opens every write door and reads the head marker through whatever store it is handed"
            }

            async fn run(
                &self,
                store: &dyn Storage,
                artifact: &ArtifactRef,
            ) -> Result<Vec<hylla_findings::Finding>, hylla_checks::CheckError> {
                let batch = ChangeSet {
                    scope: self.scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![self.probe.clone()],
                    edges: Vec::new(),
                };
                let expect = CasExpectation {
                    node_id: self.probe.core.id.clone(),
                    expected_version_start: self.probe.version.version_start,
                    intent: hylla_storage::CasIntent::InitializeContent {
                        expected: hylla_storage::traits::InitializeContentExpected::Missing,
                    },
                };
                let meta = ArtifactMeta {
                    display_name: "policy probe".into(),
                    latest_version: Snapshot::committed(9).unwrap(),
                    split_label: None,
                    structural_only: false,
                };
                let digest = hylla_storage::IngestDigest::new("ab".repeat(32))
                    .expect("a canonical lower-hex sha256");
                let mapping = SnapshotVersion {
                    snapshot: Snapshot::committed(9).unwrap(),
                    version: None,
                    label: None,
                    git_hash: None,
                };
                let candidate = Snapshot::committed(9).unwrap();

                // EVERY door the trait opens onto a write, in one list: a view
                // that refuses all but one of them is not a read-only view, and
                // a door named nowhere is one no test of today's checks can see.
                let doors = vec![
                    door("ensure_schema", store.ensure_schema().await),
                    door(
                        "upsert_artifact",
                        store.upsert_artifact(artifact, &meta).await,
                    ),
                    door("delete_artifact", store.delete_artifact(artifact).await),
                    door(
                        "apply_ingest_candidate",
                        store
                            .apply_ingest_candidate(IngestCandidateApply {
                                artifact: artifact.clone(),
                                expected_base: None,
                                expected_mutation_epoch: 0,
                                candidate,
                                publication_mapping: None,
                                request_digest: digest.clone(),
                                write_digest: digest.clone(),
                                changes: batch.clone(),
                                retained_nodes: Vec::new(),
                                geometry_effects: Vec::new(),
                                authoritative_outbound_sources: Vec::new(),
                                retained_summary_invalidations: Vec::new(),
                                embeddings: Vec::new(),
                                payload_version: 1,
                                receipt_seed: Vec::new(),
                            })
                            .await,
                    ),
                    door(
                        "finalize_ingest_candidate",
                        store
                            .finalize_ingest_candidate(IngestFinalize {
                                artifact: artifact.clone(),
                                candidate,
                                publication_mapping: None,
                                request_digest: digest,
                                payload_version: 1,
                                result_receipt: Vec::new(),
                                split_label: None,
                                structural_only: false,
                            })
                            .await,
                    ),
                    door(
                        "abandon_ingest_candidate",
                        store.abandon_ingest_candidate(artifact, candidate).await,
                    ),
                    door(
                        "advance_artifact_latest_version",
                        store
                            .advance_artifact_latest_version(artifact, candidate)
                            .await,
                    ),
                    door(
                        "record_snapshot_version",
                        store.record_snapshot_version(artifact, &mapping).await,
                    ),
                    door("apply", store.apply(batch.clone()).await),
                    door(
                        "apply_work_embedding_forward",
                        store
                            .apply_work_embedding_forward(
                                batch.clone(),
                                expect.clone(),
                                &[],
                                &hylla_storage::WorkEmbeddingDeclarationId::parse("b".repeat(64))
                                    .expect("declaration"),
                            )
                            .await,
                    ),
                    door("apply_cas", store.apply_cas(batch, expect).await),
                    door(
                        "working_band_state",
                        store.working_band_state(artifact).await,
                    ),
                    door(
                        "reconcile_working_band",
                        store.reconcile_working_band(artifact, 1).await,
                    ),
                ];

                let observed = Observed {
                    vector_is_none: store.vector().is_none(),
                    doors,
                    head: store.graph_head(Some(self.scope.clone())).await,
                };
                // The guard is taken only after every await has resolved.
                *self.seen.lock().unwrap() = Some(observed);
                Ok(Vec::new())
            }
        }

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let (storage, _a, _b, _legacy, _later, _w, _working) = band_fixture(&artifact).await;
        let pin = hylla_model::SnapshotPredicate::at(Snapshot::committed(1).unwrap());
        let probe = node_at(&artifact, "policy_probe.rs", 3);

        // The inner store must ACTUALLY back a vector index, or `None` through
        // the view is the adapter's own answer and the assertion below decides
        // nothing. `SqliteStorage::vector` activates on a configured width.
        storage
            .configure_embedding_dim(std::num::NonZeroU32::new(8).unwrap())
            .expect("configure the fixture's vector width");
        assert!(
            storage.vector().is_some(),
            "the inner store backs a vector index, so the view's `None` is a decision"
        );

        // Reference answers, drained off the RAW store at the SAME pin.
        let pinned_nodes: Vec<Node> = storage
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(pin),
                ..Default::default()
            })
            .try_collect()
            .await
            .expect("pinned node rows");
        let pinned_edges: Vec<Edge> = storage
            .edges(EdgeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(pin),
                ..Default::default()
            })
            .try_collect()
            .await
            .expect("pinned edge rows");
        let pinned_max = pinned_nodes
            .iter()
            .map(|n| n.version.version_start.value())
            .chain(pinned_edges.iter().map(|e| e.version.version_start.value()))
            .max()
            .expect("the fixture has pinned rows");
        let head_marker = storage
            .graph_head(Some(scope.clone()))
            .await
            .expect("the raw HEAD marker resolves");
        assert!(
            head_marker.node_count > pinned_nodes.len() as u64,
            "the fixture must hold rows OUTSIDE the pin, or the counts cannot disagree: \
             {head_marker:?} vs {} pinned",
            pinned_nodes.len()
        );

        let before = open_node_ids(&storage, &scope).await;
        let before_bookkeeping = artifact_and_mapping_rows(&storage, &artifact).await;

        let check = PolicyCheck {
            scope: scope.clone(),
            probe: probe.clone(),
            seen: std::sync::Mutex::new(None),
        };
        use hylla_checks::GraphCheck;
        check
            .run(&CommittedOnlyReads(&storage, pin), &artifact)
            .await
            .expect("the policy check run itself succeeds");
        let observed = check.seen.lock().unwrap().take().expect("the check ran");

        // FIRST, before any typed-refusal assertion: a refusal that still wrote
        // is the failure this whole view exists to prevent, and a `matches!`
        // guard placed above it would panic first and leave the row set
        // unexamined.
        assert_eq!(
            open_node_ids(&storage, &scope).await,
            before,
            "a read-only view left the raw row set exactly as it found it"
        );
        // An artifact upsert and a mapping write land NO node, so the id set
        // above is blind to both — the doors this view opens widest.
        assert_eq!(
            artifact_and_mapping_rows(&storage, &artifact).await,
            before_bookkeeping,
            "a read-only view left the artifact and snapshot_versions rows as it found them"
        );

        assert!(
            observed.vector_is_none,
            "top_k carries no snapshot, so a pinned view backs no vector index"
        );
        assert_eq!(
            observed.doors.len(),
            13,
            "every write door the trait opens is under this loop"
        );
        for (name, outcome) in &observed.doors {
            assert!(
                matches!(outcome, Err(StorageError::ReadOnlyView { method }) if method == name),
                "`{name}` must fail loud with its OWN read-only refusal, got {outcome:?}"
            );
        }

        let head = observed.head.expect("the pinned head marker resolves");
        assert_eq!(
            head.node_count,
            pinned_nodes.len() as u64,
            "the head marker counts the PINNED nodes — the overlay and the later band are out"
        );
        assert_eq!(
            head.edge_count,
            pinned_edges.len() as u64,
            "the head marker counts the PINNED edges"
        );
        assert_eq!(
            head.max_snapshot, pinned_max,
            "max_snapshot is the greatest PINNED start, never a foreign scaled working seq"
        );

        // Positive control: the batch the view refused is one the store accepts,
        // so the unchanged row set above is the refusal and not an inert batch.
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![probe.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("the refused batch applies directly to the raw store");
        assert!(
            open_node_ids(&storage, &scope)
                .await
                .contains(&probe.core.id.to_string()),
            "the probe row lands when the store is written directly"
        );

        // Positive control on the WIDENED guard: the artifact and mapping rows
        // are observables that MOVE when written directly, so the unchanged
        // comparison above is the refusal and not a pair of inert reads.
        storage
            .upsert_artifact(
                &artifact,
                &ArtifactMeta {
                    display_name: "policy probe".into(),
                    latest_version: Snapshot::committed(9).unwrap(),
                    split_label: None,
                    structural_only: false,
                },
            )
            .await
            .expect("the refused artifact upsert lands directly on the raw store");
        storage
            .record_snapshot_version(
                &artifact,
                &SnapshotVersion {
                    snapshot: Snapshot::committed(9).unwrap(),
                    version: None,
                    label: None,
                    git_hash: None,
                },
            )
            .await
            .expect("the refused mapping write lands directly on the raw store");
        assert_ne!(
            artifact_and_mapping_rows(&storage, &artifact).await,
            before_bookkeeping,
            "a direct write MOVES both bookkeeping row sets"
        );
    }

    /// The RAW artifact rows and snapshot↔version rows a read-only view must
    /// leave untouched. Separate from [`open_node_ids`] because an artifact
    /// upsert and a mapping write land NO node row: the node id set cannot see
    /// either, so a view forwarding those two doors would pass that guard.
    async fn artifact_and_mapping_rows(
        storage: &SqliteStorage,
        r: &ArtifactRef,
    ) -> (Vec<String>, Vec<SnapshotVersion>) {
        let mut artifacts: Vec<String> = storage
            .list_artifacts()
            .await
            .expect("artifact rows")
            .into_iter()
            .map(|(r, m)| format!("{r:?}={}", m.latest_version.value()))
            .collect();
        artifacts.sort();
        let mappings = storage.snapshot_versions(r).await.expect("mapping rows");
        (artifacts, mappings)
    }

    /// The fail-loud variants the INHERITED methods carry, named so a
    /// wrong-but-still-`Err` default is a mismatch rather than a pass.
    fn refusal_tag(err: &StorageError) -> &'static str {
        match err {
            StorageError::ExternalFactsUnsupported => "external-facts-unsupported",
            StorageError::ActivationUnsupported => "activation-unsupported",
            StorageError::WorkingAdvanceUnsupported => "working-advance-unsupported",
            StorageError::EnrichmentSubmitUnsupported => "enrichment-submit-unsupported",
            StorageError::ConceptRefineUnsupported => "concept-refine-unsupported",
            StorageError::ForwardWriteUnsupported => "forward-write-unsupported",
            StorageError::SnapshotTimesUnsupported => "snapshot-times-unsupported",
            StorageError::NodeIdentityReadUnsupported => "node-identity-read-unsupported",
            StorageError::WorkBoardReadUnsupported => "work-board-read-unsupported",
            StorageError::WorkEmbeddingJobUnsupported => "work-embedding-job-unsupported",
            StorageError::WorkReceiptProjectionUnsupported => {
                "validated work receipt projection is not supported"
            }
            _ => "some other variant",
        }
    }

    /// This file's own bytes: the override set is SCANNED from the impl block
    /// rather than hand-listed, so a DELETED override also reddens the guard.
    const VIEW_IMPL_SRC: &str = include_str!("skill.rs");

    /// What [`CommittedOnlyReads`] has DECIDED about each default it inherits.
    enum Inherited {
        /// The default is `Err`, spelled by [`refusal_tag`].
        Refuses(&'static str),
        /// The default PROJECTS a method this view overrides, so the pin is
        /// already forced one call down and an override would restate it.
        PinnedByProjection,
    }

    /// Every [`Storage`] method [`CommittedOnlyReads`] leaves to the trait
    /// default. Membership is not asserted here — the guard DERIVES it from the
    /// two scans and holds this table to it — so this decides only what each
    /// inherited default is allowed to do.
    const INHERITED_DEFAULTS: &[(&str, Inherited)] = &[
        // The board's store id: work-graph only, never a corpus read a skill
        // makes, so the pinned view refuses it rather than answer off-pin.
        (
            "first_opened_node_at",
            Inherited::Refuses("node-identity-read-unsupported"),
        ),
        // DOI-keyed veracity: a corpus-wide fact store keyed by DOI, carrying
        // NO artifact or branch, so the view's pin has nothing to bind it to.
        // The write could not be held inside the pin and the read could not be
        // narrowed to it — both refuse rather than answer off-pin.
        (
            "record_external_facts",
            Inherited::Refuses("external-facts-unsupported"),
        ),
        (
            "list_external_facts",
            Inherited::Refuses("external-facts-unsupported"),
        ),
        (
            "record_doi_binding",
            Inherited::Refuses("external-facts-unsupported"),
        ),
        (
            "doi_bindings",
            Inherited::Refuses("external-facts-unsupported"),
        ),
        // Activation is a NON-VERSIONED side table that never goes through
        // `apply()` (HYLLA.md §1 weighted graph), so it carries no window for a
        // snapshot pin to select. Reinforcement through a read-only view would
        // also let a pinned agent move live ranking for every other caller —
        // an effect that escapes the pin by construction.
        (
            "record_activation",
            Inherited::Refuses("activation-unsupported"),
        ),
        ("activations", Inherited::Refuses("activation-unsupported")),
        (
            "total_retrievals",
            Inherited::Refuses("activation-unsupported"),
        ),
        // GDD working band: scaled working snapshots live OFF the committed
        // ordinal the view pins, and `promote_working` is a PUBLICATION that
        // re-stamps committed history. A view whose authority is one committed
        // snapshot may neither edit that band nor publish out of it.
        (
            "advance_working",
            Inherited::Refuses("working-advance-unsupported"),
        ),
        (
            "advance_working_set",
            Inherited::Refuses("working-advance-unsupported"),
        ),
        (
            "max_working_seq_in_band",
            Inherited::Refuses("working-advance-unsupported"),
        ),
        (
            "promote_working",
            Inherited::Refuses("working-advance-unsupported"),
        ),
        (
            "abandon_working_band",
            Inherited::Refuses("working-advance-unsupported"),
        ),
        // A summary submit MINTS a new open window above the pin, so it is a
        // write the pin cannot contain.
        (
            "apply_enrichment_submit",
            Inherited::Refuses("enrichment-submit-unsupported"),
        ),
        // A refine lowering spans the CORPUS scope plus N artifact scopes in
        // one transaction — by definition wider than the single artifact the
        // view is pinned to, so honouring it would write outside the pin and
        // narrowing it to the pin would be the partial per-scope lowering the
        // concept substrate forbids (HYLLA.md §1 concept mapping).
        (
            "apply_concept_refine",
            Inherited::Refuses("concept-refine-unsupported"),
        ),
        // A forward write lands above everything recorded, which is above the
        // pin by definition.
        (
            "apply_cas_forward",
            Inherited::Refuses("forward-write-unsupported"),
        ),
        (
            "apply_forward",
            Inherited::Refuses("forward-write-unsupported"),
        ),
        (
            "apply_forward_at_epoch",
            Inherited::Refuses("forward-write-unsupported"),
        ),
        // Durable jobs mutate live Work state; recovery payloads carry no corpus pin.
        (
            "admit_work_embedding_job",
            Inherited::Refuses("work-embedding-job-unsupported"),
        ),
        (
            "claim_work_embedding_job",
            Inherited::Refuses("work-embedding-job-unsupported"),
        ),
        (
            "renew_work_embedding_job",
            Inherited::Refuses("work-embedding-job-unsupported"),
        ),
        (
            "validate_work_embedding_job_fence",
            Inherited::Refuses("work-embedding-job-unsupported"),
        ),
        (
            "checkpoint_work_embedding_result",
            Inherited::Refuses("work-embedding-job-unsupported"),
        ),
        (
            "publish_work_embedding_accepted_attempt",
            Inherited::Refuses("work-embedding-job-unsupported"),
        ),
        (
            "work_embedding_result",
            Inherited::Refuses("work-embedding-job-unsupported"),
        ),
        ("node_ids", Inherited::PinnedByProjection),
        ("open_nodes_with_id_prefix", Inherited::PinnedByProjection),
        (
            "work_recipient_removals",
            Inherited::Refuses("work-board-read-unsupported"),
        ),
        // An explicit caller pin cannot replace this view's authority pin;
        // work-board projections also lie outside this corpus-only view.
        (
            "get_node_at",
            Inherited::Refuses("node-identity-read-unsupported"),
        ),
        (
            "get_node_pairs",
            Inherited::Refuses("node-identity-read-unsupported"),
        ),
        (
            "work_card_facts_of",
            Inherited::Refuses("work-board-read-unsupported"),
        ),
        (
            "work_card_places_of",
            Inherited::Refuses("work-board-read-unsupported"),
        ),
        (
            "work_cards_files_latest",
            Inherited::Refuses("work-board-read-unsupported"),
        ),
        (
            "work_pending_request_ids",
            Inherited::Refuses("work-board-read-unsupported"),
        ),
        (
            "work_addressed_ids",
            Inherited::Refuses("work-board-read-unsupported"),
        ),
        (
            "nodes_by_ids_at",
            Inherited::Refuses("node-identity-read-unsupported"),
        ),
        (
            "node_versions_by_ids_at",
            Inherited::Refuses("node-identity-read-unsupported"),
        ),
        (
            "work_validation_nodes_at",
            Inherited::Refuses("node-identity-read-unsupported"),
        ),
        (
            "first_opened_node_at",
            Inherited::Refuses("node-identity-read-unsupported"),
        ),
        (
            "edges_by_ids_at",
            Inherited::Refuses("work-board-read-unsupported"),
        ),
        (
            "work_receipt_edges_at",
            Inherited::Refuses("work-board-read-unsupported"),
        ),
        // A caller's `at` cannot override this view's pin. The default refuses
        // rather than forwarding a row-derived read outside the pinned streams.
        (
            "work_board_receipt_members_at",
            Inherited::Refuses("validated work receipt projection is not supported"),
        ),
        // Current metadata has no historical pin, and the view grants no writes.
        (
            "work_receipts_metadata",
            Inherited::Refuses("validated work receipt projection is not supported"),
        ),
        (
            "work_receipts_metadata_at_current_pin",
            Inherited::Refuses("validated work receipt projection is not supported"),
        ),
        (
            "work_notices_metadata",
            Inherited::Refuses("validated work receipt projection is not supported"),
        ),
        (
            "work_metadata_revision",
            Inherited::Refuses("validated work receipt projection is not supported"),
        ),
        (
            "work_current_metadata",
            Inherited::Refuses("validated work receipt projection is not supported"),
        ),
        (
            "write_work_receipt_metadata",
            Inherited::Refuses("validated work receipt projection is not supported"),
        ),
        (
            "write_work_viewed_receipts",
            Inherited::Refuses("validated work receipt projection is not supported"),
        ),
        (
            "mutate_work_notice_metadata",
            Inherited::Refuses("validated work receipt projection is not supported"),
        ),
        (
            "ensure_work_receipt_schema",
            Inherited::Refuses("validated work receipt projection is not supported"),
        ),
        (
            "work_receipt_projection_state",
            Inherited::Refuses("validated work receipt projection is not supported"),
        ),
        (
            "publish_work_receipt_routes",
            Inherited::Refuses("validated work receipt projection is not supported"),
        ),
        (
            "apply_work_receipts_forward",
            Inherited::Refuses("validated work receipt projection is not supported"),
        ),
        (
            "work_addressed_projection_state",
            Inherited::Refuses("validated work receipt projection is not supported"),
        ),
        (
            "publish_work_addressed_routes",
            Inherited::Refuses("validated work receipt projection is not supported"),
        ),
        (
            "apply_work_addressed_forward",
            Inherited::Refuses("validated work receipt projection is not supported"),
        ),
        // A row's dated window names the snapshot that CLOSED it, which may lie
        // above the pin, and a uuid or node lookup is not narrowed to the
        // pin's artifact: answering would show history the pin excludes.
        (
            "snapshot_time",
            Inherited::Refuses("snapshot-times-unsupported"),
        ),
        (
            "row_window_times",
            Inherited::Refuses("snapshot-times-unsupported"),
        ),
        (
            "node_windows",
            Inherited::Refuses("snapshot-times-unsupported"),
        ),
    ];

    #[tokio::test]
    async fn candidate_planning_refuses_through_a_pinned_view() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let (storage, a, _b, _legacy, _later, _w, _working) = band_fixture(&artifact).await;
        let windows = Storage::node_windows(&storage, &scope, &a.core.id)
            .await
            .expect("real generation windows");
        let guard = hylla_storage::CandidateGenerationGuard {
            node_id: a.core.id.clone(),
            expected_uuid: windows[0].uuid.clone(),
            expected_version_start: a.version.version_start,
        };
        assert!(
            Storage::candidate_placement(&storage, &artifact, &guard)
                .await
                .expect("the live adapter accepts the exact generation")
                .is_none(),
            "legacy rows have no placement history"
        );
        let view = CommittedOnlyReads(
            &storage,
            hylla_model::SnapshotPredicate::at(Snapshot::committed(1).unwrap()),
        );
        assert!(matches!(
            view.candidate_placement(&artifact, &guard).await,
            Err(StorageError::ReadOnlyView {
                method: "candidate_placement"
            })
        ));
    }

    /// Every inherited default needs an explicit safety decision because a new
    /// trait default can otherwise change the view without changing this module.
    #[tokio::test]
    async fn receipt_membership_refuses_instead_of_bypassing_the_view_pin() {
        let storage = SqliteStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        crate::testing::assert_work_board_receipt_members_forwarded(&storage).await;
        let artifact = ArtifactRef::new("hylla.work", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let late = hylla_model::NodeIdBuilder::new(&artifact)
            .segment("membership-late")
            .build();
        let cards = [late.clone()];
        let held = [late.clone()];
        let later = Snapshot::committed(2).unwrap();
        assert_eq!(
            storage
                .work_board_receipt_members_at(&scope, &cards, &held, later)
                .await
                .unwrap(),
            vec![(late.clone(), late)],
        );
        let pin = Snapshot::committed(1).unwrap();
        let view = CommittedOnlyReads(&storage, hylla_model::SnapshotPredicate::at(pin));
        for at in [pin, later] {
            assert!(matches!(
                view.work_board_receipt_members_at(&scope, &cards, &held, at)
                    .await,
                Err(StorageError::WorkReceiptProjectionUnsupported),
            ));
        }
    }

    #[tokio::test]
    async fn the_inherited_defaults_are_classified_and_refuse_or_pin_through_the_view() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        // The BANDED fixture, not an empty store: the projection assertion below
        // can only discriminate a pinned answer from a HEAD one over rows that
        // straddle the pin.
        let (storage, _a, _b, _legacy, _later, _w, _working) = band_fixture(&artifact).await;
        let pin = hylla_model::SnapshotPredicate::at(Snapshot::committed(1).unwrap());
        let view = CommittedOnlyReads(&storage, pin);

        let trait_methods = crate::testing::storage_trait_methods();
        let overridden = crate::testing::method_names_in_block(
            VIEW_IMPL_SRC,
            "impl Storage for CommittedOnlyReads",
        );
        assert!(
            overridden.is_subset(&trait_methods),
            "the view overrides a name the trait does not declare, so one scan is wrong: {:?}",
            overridden.difference(&trait_methods).collect::<Vec<_>>()
        );
        let unclassified: std::collections::BTreeSet<String> =
            trait_methods.difference(&overridden).cloned().collect();
        let classified: std::collections::BTreeSet<String> = INHERITED_DEFAULTS
            .iter()
            .map(|(name, _)| (*name).to_string())
            .collect();
        assert_eq!(
            unclassified, classified,
            "a `Storage` method is neither overridden by the view nor classified in \
             INHERITED_DEFAULTS: decide what its inherited default does through a pinned view \
             before it ships"
        );
        let probe = node_at(&artifact, "inherited.rs", 1);
        let doi = "10.5555/inherited";
        let band = Snapshot::committed(1).unwrap();

        let pending: Result<Vec<_>, _> =
            futures::TryStreamExt::try_collect(view.work_pending_request_ids(scope.clone(), band))
                .await;
        let addressed: Result<Vec<_>, _> = futures::TryStreamExt::try_collect(
            view.work_addressed_ids(scope.clone(), band, vec!["reader".into()]),
        )
        .await;
        let bulk_nodes: Result<Vec<_>, _> = futures::TryStreamExt::try_collect(
            view.nodes_by_ids_at(&scope, std::slice::from_ref(&probe.core.id), band),
        )
        .await;
        let node_versions: Result<Vec<_>, _> = futures::TryStreamExt::try_collect(
            view.node_versions_by_ids_at(&scope, std::slice::from_ref(&probe.core.id), band),
        )
        .await;
        let validation_nodes: Result<Vec<_>, _> = futures::TryStreamExt::try_collect(
            view.work_validation_nodes_at(&scope, std::slice::from_ref(&probe.core.id), band),
        )
        .await;
        let bulk_edges: Result<Vec<_>, _> =
            futures::TryStreamExt::try_collect(view.edges_by_ids_at(
                &scope,
                std::slice::from_ref(&probe.core.id),
                false,
                &[],
                band,
            ))
            .await;
        let receipt_edges: Result<Vec<_>, _> =
            futures::TryStreamExt::try_collect(view.work_receipt_edges_at(
                &scope,
                std::slice::from_ref(&probe.core.id),
                &["reader".into()],
                band,
            ))
            .await;
        let work = SqliteStorage::open_in_memory().await.expect("work store");
        work.configure_embedding_dim(std::num::NonZeroU32::new(3).unwrap())
            .expect("declared width");
        work.ensure_schema().await.expect("schema");
        work.ensure_vector_schema().await.expect("vectors");
        work.ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let work_artifact = ArtifactRef::new("hylla.work", "main").unwrap();
        let work_scope = Scope::Artifact(work_artifact.clone());
        let mut work_node = node_at(&work_artifact, "embedding.md", 1);
        work_node.core.kind = "work.Card".into();
        work_node.core.content = Some("pinned durable job control".into());
        work.apply(ChangeSet {
            scope: work_scope.clone(),
            nodes: vec![work_node.clone()],
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .expect("real work node");
        let declaration = hylla_storage::WorkEmbeddingDeclarationId::parse("a".repeat(64)).unwrap();
        let job = work
            .admit_work_embedding_job(&work_artifact, &declaration)
            .await
            .expect("raw admission control");
        let fence = work
            .claim_work_embedding_job(
                &job.uuid,
                "11111111-1111-4111-8111-111111111111",
                hylla_storage::WorkEmbeddingJobLease {
                    now_ms: 10,
                    lease_until_ms: 100,
                },
            )
            .await
            .expect("raw claim control");
        let batch = hylla_storage::WorkEmbeddingAcceptedBatch {
            job_uuid: job.uuid.clone(),
            attempt_uuid: "33333333-3333-4333-8333-333333333333".into(),
            writes: vec![hylla_storage::EmbeddingWrite {
                node_id: work_node.core.id.clone(),
                facet: hylla_storage::EmbeddingFacet::Content,
                expected_version_start: work_node.version.version_start,
                expected_content_fingerprint: work_node.core.content_fingerprint(),
                outcome: hylla_storage::EmbeddingOutcome::Embedded(vec![0.25, 0.0, 0.75]),
            }],
        };
        let accepted = work
            .checkpoint_work_embedding_result(&fence, batch.clone(), 11)
            .await
            .expect("raw checkpoint control");
        let metadata_before = work
            .work_current_metadata(&work_scope)
            .await
            .expect("real current metadata control");
        let work_view = CommittedOnlyReads(&work, pin);
        let mut refused_batch = batch.clone();
        refused_batch.attempt_uuid = "44444444-4444-4444-8444-444444444444".into();
        assert!(
            work.first_opened_node_at(&work_scope, "work.Card", band)
                .await
                .expect("real first-opened control")
                .is_some()
        );
        let inherited = vec![
            (
                door(
                    "first_opened_node_at",
                    work_view
                        .first_opened_node_at(&work_scope, "work.Card", band)
                        .await,
                ),
                "node-identity-read-unsupported",
            ),
            (
                door(
                    "work_board_receipt_members_at",
                    work_view
                        .work_board_receipt_members_at(
                            &work_scope,
                            std::slice::from_ref(&work_node.core.id),
                            std::slice::from_ref(&work_node.core.id),
                            Snapshot::committed(2).unwrap(),
                        )
                        .await,
                ),
                "validated work receipt projection is not supported",
            ),
            (
                door(
                    "work_receipts_metadata",
                    work_view
                        .work_receipts_metadata(
                            &work_scope,
                            std::slice::from_ref(&work_node.core.id),
                            &["reader".into()],
                        )
                        .await,
                ),
                "validated work receipt projection is not supported",
            ),
            (
                door(
                    "work_receipts_metadata_at_current_pin",
                    work_view
                        .work_receipts_metadata_at_current_pin(
                            &work_scope,
                            Some(band),
                            Some(std::slice::from_ref(&work_node.core.id)),
                            &["reader".into()],
                        )
                        .await,
                ),
                "validated work receipt projection is not supported",
            ),
            (
                door(
                    "work_notices_metadata",
                    work_view.work_notices_metadata(&work_scope).await,
                ),
                "validated work receipt projection is not supported",
            ),
            (
                door(
                    "work_metadata_revision",
                    work_view.work_metadata_revision(&work_scope).await,
                ),
                "validated work receipt projection is not supported",
            ),
            (
                door(
                    "work_current_metadata",
                    work_view.work_current_metadata(&work_scope).await,
                ),
                "validated work receipt projection is not supported",
            ),
            (
                door(
                    "write_work_receipt_metadata",
                    work_view
                        .write_work_receipt_metadata(
                            &work_scope,
                            &[hylla_storage::WorkReceiptMetadata {
                                id: work_node.core.id.clone(),
                                uuid: "55555555-5555-4555-8555-555555555555".into(),
                                item: work_node.core.id.clone(),
                                recipient: "reader".into(),
                                stage: hylla_storage::WorkReceiptStage::Received,
                                author_id: None,
                                at: "2026-01-01T00:00:00Z".into(),
                            }],
                        )
                        .await,
                ),
                "validated work receipt projection is not supported",
            ),
            (
                door(
                    "write_work_viewed_receipts",
                    work_view
                        .write_work_viewed_receipts(
                            &work_scope,
                            &work_node.core.id,
                            &[hylla_storage::WorkReceiptMetadata {
                                id: work_node.core.id.clone(),
                                uuid: "66666666-6666-4666-8666-666666666666".into(),
                                item: work_node.core.id.clone(),
                                recipient: "reader".into(),
                                stage: hylla_storage::WorkReceiptStage::Received,
                                author_id: None,
                                at: "2026-01-01T00:00:00Z".into(),
                            }],
                            &["reader".into()],
                        )
                        .await,
                ),
                "validated work receipt projection is not supported",
            ),
            (
                door(
                    "mutate_work_notice_metadata",
                    work_view
                        .mutate_work_notice_metadata(
                            &work_scope,
                            hylla_storage::WorkNoticeMutation::Clear(vec!["probe".into()]),
                        )
                        .await,
                ),
                "validated work receipt projection is not supported",
            ),
            (
                door(
                    "get_node_pairs",
                    view.get_node_pairs(
                        &scope,
                        &[(probe.core.id.clone(), Snapshot::committed(9).unwrap())],
                    )
                    .await,
                ),
                "node-identity-read-unsupported",
            ),
            (
                door(
                    "first_opened_node_at",
                    view.first_opened_node_at(&scope, "work.card", Snapshot::committed(9).unwrap())
                        .await,
                ),
                "node-identity-read-unsupported",
            ),
            (
                door(
                    "admit_work_embedding_job",
                    work_view
                        .admit_work_embedding_job(&work_artifact, &declaration)
                        .await,
                ),
                "work-embedding-job-unsupported",
            ),
            (
                door(
                    "claim_work_embedding_job",
                    work_view
                        .claim_work_embedding_job(
                            &job.uuid,
                            "22222222-2222-4222-8222-222222222222",
                            hylla_storage::WorkEmbeddingJobLease {
                                now_ms: 101,
                                lease_until_ms: 200,
                            },
                        )
                        .await,
                ),
                "work-embedding-job-unsupported",
            ),
            (
                door(
                    "renew_work_embedding_job",
                    work_view
                        .renew_work_embedding_job(
                            &fence,
                            hylla_storage::WorkEmbeddingJobLease {
                                now_ms: 12,
                                lease_until_ms: 200,
                            },
                        )
                        .await,
                ),
                "work-embedding-job-unsupported",
            ),
            (
                door(
                    "validate_work_embedding_job_fence",
                    work_view
                        .validate_work_embedding_job_fence(&fence, 12)
                        .await,
                ),
                "work-embedding-job-unsupported",
            ),
            (
                door(
                    "checkpoint_work_embedding_result",
                    work_view
                        .checkpoint_work_embedding_result(&fence, refused_batch.clone(), 12)
                        .await,
                ),
                "work-embedding-job-unsupported",
            ),
            (
                door(
                    "publish_work_embedding_accepted_attempt",
                    work_view
                        .publish_work_embedding_accepted_attempt(
                            &fence,
                            &batch.attempt_uuid,
                            &work_artifact,
                            &declaration,
                            12,
                        )
                        .await,
                ),
                "work-embedding-job-unsupported",
            ),
            (
                door(
                    "work_embedding_result",
                    work_view
                        .work_embedding_result(&fence, &batch.attempt_uuid, 12)
                        .await,
                ),
                "work-embedding-job-unsupported",
            ),
            (
                door(
                    "work_addressed_projection_state",
                    view.work_addressed_projection_state(&scope).await,
                ),
                "validated work receipt projection is not supported",
            ),
            (
                door(
                    "publish_work_addressed_routes",
                    view.publish_work_addressed_routes(&scope, 0, &[]).await,
                ),
                "validated work receipt projection is not supported",
            ),
            (
                door(
                    "apply_work_addressed_forward",
                    view.apply_work_addressed_forward(
                        hylla_model::ChangeSet {
                            scope: scope.clone(),
                            evict_file_paths: vec![],
                            nodes: vec![probe.clone()],
                            edges: vec![],
                        },
                        hylla_storage::CasExpectation {
                            node_id: probe.core.id.clone(),
                            expected_version_start: band,
                            intent: hylla_storage::CasIntent::InitializeContent {
                                expected: hylla_storage::traits::InitializeContentExpected::Missing,
                            },
                        },
                        &[],
                    )
                    .await,
                ),
                "validated work receipt projection is not supported",
            ),
            (
                door(
                    "ensure_work_receipt_schema",
                    view.ensure_work_receipt_schema().await,
                ),
                "validated work receipt projection is not supported",
            ),
            (
                door(
                    "work_receipt_projection_state",
                    view.work_receipt_projection_state(&scope).await,
                ),
                "validated work receipt projection is not supported",
            ),
            (
                door(
                    "publish_work_receipt_routes",
                    view.publish_work_receipt_routes(&scope, 0, &[]).await,
                ),
                "validated work receipt projection is not supported",
            ),
            (
                door(
                    "apply_work_receipts_forward",
                    view.apply_work_receipts_forward(
                        hylla_model::ChangeSet {
                            scope: scope.clone(),
                            evict_file_paths: vec![],
                            nodes: vec![probe.clone()],
                            edges: vec![],
                        },
                        hylla_storage::CasExpectation {
                            node_id: probe.core.id.clone(),
                            expected_version_start: band,
                            intent: hylla_storage::CasIntent::InitializeContent {
                                expected: hylla_storage::traits::InitializeContentExpected::Missing,
                            },
                        },
                        &[],
                    )
                    .await,
                ),
                "validated work receipt projection is not supported",
            ),
            (
                door("work_receipt_edges_at", receipt_edges),
                "work-board-read-unsupported",
            ),
            (
                door("work_validation_nodes_at", validation_nodes),
                "node-identity-read-unsupported",
            ),
            (
                door("nodes_by_ids_at", bulk_nodes),
                "node-identity-read-unsupported",
            ),
            (
                door("node_versions_by_ids_at", node_versions),
                "node-identity-read-unsupported",
            ),
            (
                door("edges_by_ids_at", bulk_edges),
                "work-board-read-unsupported",
            ),
            (
                door("work_addressed_ids", addressed),
                "work-board-read-unsupported",
            ),
            (
                door(
                    "get_node_at",
                    view.get_node_at(&scope, &probe.core.id, Snapshot::committed(9).unwrap())
                        .await,
                ),
                "node-identity-read-unsupported",
            ),
            (
                door(
                    "work_recipient_removals",
                    view.work_recipient_removals(&scope, &probe.core.id, band)
                        .await,
                ),
                "work-board-read-unsupported",
            ),
            (
                door(
                    "work_card_facts_of",
                    view.work_card_facts_of(
                        &scope,
                        &hylla_storage::WorkCardSelection::Ids(Vec::new()),
                        band,
                    )
                    .await,
                ),
                "work-board-read-unsupported",
            ),
            (
                door(
                    "work_card_places_of",
                    view.work_card_places_of(
                        &scope,
                        &hylla_storage::WorkCardSelection::Ids(Vec::new()),
                        band,
                    )
                    .await,
                ),
                "work-board-read-unsupported",
            ),
            (
                door(
                    "work_cards_files_latest",
                    view.work_cards_files_latest(&scope, &[], band).await,
                ),
                "work-board-read-unsupported",
            ),
            (
                door("work_pending_request_ids", pending),
                "work-board-read-unsupported",
            ),
            (
                door(
                    "record_external_facts",
                    view.record_external_facts(&[]).await,
                ),
                "external-facts-unsupported",
            ),
            (
                door("list_external_facts", view.list_external_facts(doi).await),
                "external-facts-unsupported",
            ),
            (
                door(
                    "record_doi_binding",
                    view.record_doi_binding(doi, &scope, &probe.core.id).await,
                ),
                "external-facts-unsupported",
            ),
            (
                door("doi_bindings", view.doi_bindings(doi).await),
                "external-facts-unsupported",
            ),
            (
                door("record_activation", view.record_activation(&[], band).await),
                "activation-unsupported",
            ),
            (
                door("activations", view.activations(&[]).await),
                "activation-unsupported",
            ),
            (
                door("total_retrievals", view.total_retrievals().await),
                "activation-unsupported",
            ),
            (
                door(
                    "advance_working",
                    view.advance_working(hylla_storage::WorkingAdvance {
                        node: probe.clone(),
                        expected_snapshot: band,
                        expected_region_hash: HashHex::parse(REGION_HEX).expect("valid hex"),
                    })
                    .await,
                ),
                "working-advance-unsupported",
            ),
            (
                door(
                    "advance_working_set",
                    view.advance_working_set(Vec::new()).await,
                ),
                "working-advance-unsupported",
            ),
            (
                door(
                    "max_working_seq_in_band",
                    view.max_working_seq_in_band(&scope, &probe.core.id, 1)
                        .await,
                ),
                "working-advance-unsupported",
            ),
            (
                door(
                    "promote_working",
                    view.promote_working(hylla_storage::PromoteWorking {
                        artifact: artifact.clone(),
                        band: 1,
                        version: None,
                        label: None,
                        git_hash: None,
                    })
                    .await,
                ),
                "working-advance-unsupported",
            ),
            (
                door(
                    "abandon_working_band",
                    view.abandon_working_band(&artifact).await,
                ),
                "working-advance-unsupported",
            ),
            (
                door(
                    "apply_enrichment_submit",
                    view.apply_enrichment_submit(
                        hylla_model::ChangeSet {
                            scope: scope.clone(),
                            evict_file_paths: Vec::new(),
                            nodes: vec![probe.clone()],
                            edges: Vec::new(),
                        },
                        hylla_storage::CasExpectation {
                            node_id: probe.core.id.clone(),
                            expected_version_start: band,
                            intent: hylla_storage::CasIntent::EnrichmentSubmit {
                                expected_content_fingerprint: probe.core.content_fingerprint(),
                                expected_prior_enrichment: None,
                                children: std::collections::BTreeMap::new(),
                            },
                        },
                        Vec::new(),
                    )
                    .await,
                ),
                "enrichment-submit-unsupported",
            ),
            (
                door(
                    "apply_concept_refine",
                    view.apply_concept_refine(hylla_storage::ConceptRefineWrite {
                        corpus: None,
                        memberships: Vec::new(),
                        anchors: std::collections::BTreeMap::new(),
                        retirements: std::collections::BTreeSet::new(),
                        gated: probe.core.id.clone(),
                    })
                    .await,
                ),
                "concept-refine-unsupported",
            ),
            (
                door(
                    "apply_cas_forward",
                    view.apply_cas_forward(
                        hylla_model::ChangeSet {
                            scope: scope.clone(),
                            evict_file_paths: Vec::new(),
                            nodes: vec![probe.clone()],
                            edges: Vec::new(),
                        },
                        hylla_storage::CasExpectation {
                            node_id: probe.core.id.clone(),
                            expected_version_start: band,
                            intent: hylla_storage::CasIntent::InitializeContent {
                                expected: hylla_storage::traits::InitializeContentExpected::Missing,
                            },
                        },
                    )
                    .await,
                ),
                "forward-write-unsupported",
            ),
            (
                door(
                    "apply_forward",
                    view.apply_forward(hylla_model::ChangeSet {
                        scope: scope.clone(),
                        evict_file_paths: Vec::new(),
                        nodes: vec![probe.clone()],
                        edges: Vec::new(),
                    })
                    .await,
                ),
                "forward-write-unsupported",
            ),
            (
                door(
                    "apply_forward_at_epoch",
                    view.apply_forward_at_epoch(
                        hylla_model::ChangeSet {
                            scope: scope.clone(),
                            evict_file_paths: Vec::new(),
                            nodes: vec![probe.clone()],
                            edges: Vec::new(),
                        },
                        0,
                    )
                    .await,
                ),
                "forward-write-unsupported",
            ),
            (
                door("snapshot_time", view.snapshot_time(&scope, band).await),
                "snapshot-times-unsupported",
            ),
            (
                door("row_window_times", view.row_window_times("any").await),
                "snapshot-times-unsupported",
            ),
            (
                door(
                    "node_windows",
                    view.node_windows(&scope, &probe.core.id).await,
                ),
                "snapshot-times-unsupported",
            ),
        ];

        let opened: std::collections::BTreeMap<&str, &str> = inherited
            .iter()
            .map(|((name, _), expected)| (*name, *expected))
            .collect();
        let table_refusals: std::collections::BTreeMap<&str, &str> = INHERITED_DEFAULTS
            .iter()
            .filter_map(|(name, disposition)| match disposition {
                Inherited::Refuses(tag) => Some((*name, *tag)),
                Inherited::PinnedByProjection => None,
            })
            .collect();
        assert_eq!(
            opened, table_refusals,
            "every default classified as refusing is opened below, with the variant the table \
             names — a classification no call exercises guards nothing"
        );
        for ((name, outcome), expected) in &inherited {
            let err = outcome
                .as_ref()
                .err()
                .unwrap_or_else(|| panic!("`{name}` answered instead of refusing"));
            assert_eq!(
                refusal_tag(err),
                *expected,
                "`{name}` refused with the wrong variant: {err:?}"
            );
        }

        let metadata_after = work
            .work_current_metadata(&work_scope)
            .await
            .expect("metadata remains readable");
        assert_eq!(metadata_after.revision, metadata_before.revision);
        assert_eq!(metadata_after.receipts, metadata_before.receipts);
        assert_eq!(metadata_after.notices, metadata_before.notices);
        assert!(
            work.work_embedding_result(&fence, &batch.attempt_uuid, 12)
                .await
                .expect("raw recovery control")
                .is_some_and(|result| result == accepted),
            "the pinned calls must not change the accepted attempt",
        );
        assert!(
            work.work_embedding_result(&fence, &refused_batch.attempt_uuid, 12)
                .await
                .expect("refused checkpoint leaves no recovery payload")
                .is_none(),
        );
        work.validate_work_embedding_job_fence(&fence, 12)
            .await
            .expect("pinned claim and renewal leave ownership unchanged");
        let renewed = work
            .renew_work_embedding_job(
                &fence,
                hylla_storage::WorkEmbeddingJobLease {
                    now_ms: 12,
                    lease_until_ms: 200,
                },
            )
            .await
            .expect("raw renewal control");
        let published = work
            .publish_work_embedding_accepted_attempt(
                &renewed,
                &batch.attempt_uuid,
                &work_artifact,
                &declaration,
                13,
            )
            .await
            .expect("raw publication control");
        assert_eq!(
            published.state,
            hylla_storage::WorkEmbeddingResultState::Published
        );
        assert_eq!(
            work.admit_work_embedding_job(&work_artifact, &declaration)
                .await
                .expect("admission still coalesces")
                .uuid,
            job.uuid,
        );

        // `node_ids` is the inherited default classified PinnedByProjection: it
        // maps `self.nodes`, which IS this view's pin-forcing override, so the
        // ids it streams are the pinned rows' ids and refusing would deny a read
        // that already answers the caller's temporal question. Asserted against
        // the pinned set drained off the RAW store — and separately shown to
        // DISAGREE with HEAD, or `Ok` alone would say nothing about the pin.
        let mut pinned_ids: Vec<String> = storage
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(pin),
                ..Default::default()
            })
            .map_ok(|n| n.core.id.to_string())
            .try_collect()
            .await
            .expect("pinned node rows off the raw store");
        pinned_ids.sort();
        assert_ne!(
            pinned_ids,
            open_node_ids(&storage, &scope).await,
            "the fixture must hold rows OUTSIDE the pin, or the projection below decides nothing"
        );
        let mut via_view: Vec<String> = view
            .node_ids(NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            })
            .map_ok(|id| id.to_string())
            .try_collect()
            .await
            .expect("`node_ids` ANSWERS through the view rather than refusing");
        via_view.sort();
        assert_eq!(
            via_view, pinned_ids,
            "`node_ids` inherits the pin from the `nodes` override it projects"
        );
        // The same default read with no prefix narrowing: an empty prefix takes
        // every row, so the answer differs from HEAD only by the pin.
        let mut via_prefix: Vec<String> = view
            .open_nodes_with_id_prefix(&scope, "")
            .map_ok(|n| n.core.id.to_string())
            .try_collect()
            .await
            .expect("`open_nodes_with_id_prefix` ANSWERS through the view rather than refusing");
        via_prefix.sort();
        assert_eq!(
            via_prefix, pinned_ids,
            "`open_nodes_with_id_prefix` inherits the pin from the `nodes` override it filters"
        );

        // Control: the INNER store answers two of these, so the refusals above
        // are the view inheriting a fail-loud default and not a store that
        // cannot serve them at all.
        storage
            .activations(&[])
            .await
            .expect("the raw adapter answers activations");
        storage
            .max_working_seq_in_band(&scope, &probe.core.id, 1)
            .await
            .expect("the raw adapter answers max_working_seq_in_band");
    }

    /// ORACLE: a [`StorageError::ReadOnlyView`] raised inside a real skill run
    /// reaches an MCP client as a TAGGED `invalid_params` naming the refused
    /// method — never an untagged `internal_error`, whose only branch surface is
    /// the sentence `hylla-storage`'s own module doc renounces.
    ///
    /// The variant is matched across the crate boundary, which is the lock an
    /// in-crate test cannot supply: `#[non_exhaustive]` on the variant, or a
    /// rename, breaks THIS arm.
    #[tokio::test]
    async fn a_read_only_view_refusal_reaches_the_wire_as_a_tagged_invalid_params() {
        struct WriteAttempt {
            scope: Scope,
            probe: Node,
        }

        #[async_trait]
        impl hylla_checks::GraphCheck for WriteAttempt {
            fn name(&self) -> &str {
                "test.write-attempt"
            }

            fn doc(&self) -> &str {
                "applies a batch through whatever store it is handed"
            }

            async fn run(
                &self,
                store: &dyn Storage,
                _artifact: &ArtifactRef,
            ) -> Result<Vec<hylla_findings::Finding>, hylla_checks::CheckError> {
                store
                    .apply(ChangeSet {
                        scope: self.scope.clone(),
                        evict_file_paths: Vec::new(),
                        nodes: vec![self.probe.clone()],
                        edges: Vec::new(),
                    })
                    .await?;
                Ok(Vec::new())
            }
        }

        /// Registers a WRITING check, which the production registry cannot: its
        /// pack is fixed and every shipped check only reads. That is what this
        /// oracle locks and the production-registry sibling cannot — the
        /// refusal is minted by [`CommittedOnlyReads`] itself, so the whole
        /// leg from a real write attempt to the wire runs.
        ///
        /// It does NOT bind the production wrapping: nothing couples these two
        /// lines to `Tier2CheckRegistry::run_check`, so the sibling
        /// `the_production_check_registry_*` test is the one that reddens when
        /// that wrapping drifts.
        struct LocalRegistry<'a> {
            store: &'a dyn Storage,
            pin: hylla_model::SnapshotPredicate,
            artifact: ArtifactRef,
            check: WriteAttempt,
        }

        impl hylla_skill::CheckRegistry for LocalRegistry<'_> {
            fn contains(&self, name: &str) -> bool {
                name == "test.write-attempt"
            }

            async fn run_check(
                &self,
                name: &str,
                _scope: &Scope,
            ) -> Result<Vec<hylla_skill::Finding>, hylla_skill::CheckRunError> {
                use hylla_checks::GraphCheck;

                let committed = CommittedOnlyReads(self.store, self.pin);
                self.check
                    .run(&committed, &self.artifact)
                    .await
                    .map(|_| Vec::new())
                    .map_err(|err| hylla_skill::CheckRunError::Failed {
                        name: name.to_string(),
                        source: Box::new(err),
                    })
            }
        }

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let (storage, a, _b, _legacy, _later, _w, _working) = band_fixture(&artifact).await;
        let pin = hylla_model::SnapshotPredicate::at(Snapshot::committed(1).unwrap());

        let skill_def = hylla_skill::SkillDef::from_toml(
            r#"
            name = "test-write-attempt"
            scope_key = "target"
            edge_kinds = ["imports"]
            bound = 50
            checks = ["test.write-attempt"]
            "#,
        )
        .expect("the test def parses");
        let mut scopes = hylla_skill::ScopeRegistry::new();
        scopes.register(skill_def.scope_key.clone(), scope.clone());

        let source = StorageSource(&storage);
        let registry = LocalRegistry {
            store: &storage,
            pin,
            artifact: artifact.clone(),
            check: WriteAttempt {
                scope: scope.clone(),
                probe: node_at(&artifact, "wire_probe.rs", 1),
            },
        };
        let err: SkillToolError = hylla_skill::run_skill_with_checks(
            &source,
            &scopes,
            &skill_def,
            std::slice::from_ref(&a.core.id),
            Some(pin),
            &registry,
        )
        .await
        .expect_err("the check's apply is refused by the pinned view")
        .into();

        let wire: rmcp::ErrorData = err.into();
        assert_eq!(
            wire.code,
            rmcp::model::ErrorCode::INVALID_PARAMS,
            "a policy refusal on a well-formed request is not a server fault: {wire:?}"
        );
        let payload = wire
            .data
            .expect("a read-only refusal carries branch data an MCP client can key on");
        assert_eq!(payload["hylla_error"], "read-only-view", "{payload}");
        assert_eq!(payload["refused_method"], "apply", "{payload}");

        // Control: an unrelated skill failure keeps the untagged internal
        // mapping, so `invalid_params` above is this variant's own answer and
        // not what every skill error now gets.
        let control: rmcp::ErrorData = SkillToolError::SkillNotFound {
            name: "no-such-skill".into(),
        }
        .into();
        assert_eq!(
            control.code,
            rmcp::model::ErrorCode::INTERNAL_ERROR,
            "{control:?}"
        );
        assert!(control.data.is_none(), "{control:?}");
    }

    /// The real store under `storage`, its node read REFUSING with a
    /// [`StorageError::ReadOnlyView`] naming `method`.
    ///
    /// The refusal has to originate INSIDE the store the production registry
    /// hands its checks, because that is the only way the registry's own
    /// wrapping runs. A hand-built `CheckRunError` proves the wire mapping and
    /// nothing about the boxing that feeds it. The same registry over the
    /// unfaulted adapter runs in `overlay_site_lines` and
    /// `tier2_registry_unknown_check_is_typed_unknown_check`.
    fn refusing_reads(storage: &Arc<dyn Storage>, method: &'static str) -> crate::testing::Faulty {
        crate::testing::Faulty {
            nodes: Some(crate::testing::RowFault::Refuse(method)),
            ..crate::testing::Faulty::over(Arc::clone(storage))
        }
    }

    /// ORACLE: a refusal raised under the PRODUCTION
    /// [`Tier2CheckRegistry::run_check`] reaches the wire tagged, at BOTH of
    /// its error-boxing sites and for whatever door the refusal names.
    ///
    /// The pairs range the assertion over the two boxes AND over two method
    /// names, so a recovery covering one box, or a `refused_method` hardcoded
    /// to a single door, reddens. Its sibling above registers a writing check
    /// the production pack cannot hold; this one runs the production wrapping.
    ///
    /// Both door names are ones [`CommittedOnlyReads`] itself NEVER mints (its
    /// refused set is the write doors plus the two band reads plus `get_node`),
    /// so a passing assertion discriminates the injected store as the refusal's
    /// origin rather than matching the view's own vocabulary by coincidence.
    #[tokio::test]
    async fn the_production_check_registry_maps_a_refusal_to_a_tagged_invalid_params() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let (storage, a, ..) = band_fixture(&artifact).await;
        let storage: Arc<dyn Storage> = Arc::new(storage);
        let pin = hylla_model::SnapshotPredicate::at(Snapshot::committed(1).unwrap());

        for (check, method) in [
            ("tier2.resource-acquire-without-release", "nodes"),
            (CI_WORKFLOW_EXPOSURE_CHECK, "edges"),
        ] {
            let skill_def = hylla_skill::SkillDef::from_toml(&format!(
                r#"
                name = "test-production-registry"
                scope_key = "target"
                edge_kinds = ["imports"]
                bound = 50
                checks = ["{check}"]
                "#
            ))
            .expect("the test def parses");
            let mut scopes = hylla_skill::ScopeRegistry::new();
            scopes.register(skill_def.scope_key.clone(), scope.clone());

            let refusing = refusing_reads(&storage, method);
            let units = crate::testing::pairing_units();
            let registry = Tier2CheckRegistry(&refusing, pin, Some(&units));
            let source = StorageSource(&*storage);
            let err: SkillToolError = hylla_skill::run_skill_with_checks(
                &source,
                &scopes,
                &skill_def,
                std::slice::from_ref(&a.core.id),
                Some(pin),
                &registry,
            )
            .await
            .expect_err("the check's read is refused by the store under the view")
            .into();

            let wire: rmcp::ErrorData = err.into();
            assert_eq!(
                wire.code,
                rmcp::model::ErrorCode::INVALID_PARAMS,
                "{check}: {wire:?}"
            );
            let payload = wire
                .data
                .expect("a read-only refusal carries branch data an MCP client can key on");
            assert_eq!(
                payload["hylla_error"], "read-only-view",
                "{check}: {payload}"
            );
            assert_eq!(payload["refused_method"], method, "{check}: {payload}");
        }
    }

    /// GUARD: a [`StorageError::ReadOnlyView`] carried by the cross-surface
    /// JOIN's own error type is recovered, with a control that a box carrying
    /// no storage error still falls through untagged.
    #[test]
    fn a_read_only_view_inside_a_join_error_is_recovered() {
        let err = SkillToolError::Skill(hylla_skill::SkillError::Check(
            hylla_skill::CheckRunError::Failed {
                name: CI_WORKFLOW_EXPOSURE_CHECK.to_string(),
                source: Box::new(hylla_deps::JoinError::Storage(StorageError::ReadOnlyView {
                    method: "apply_cas",
                })),
            },
        ));
        assert_eq!(read_only_view_method(&err), Some("apply_cas"));

        let control = SkillToolError::Skill(hylla_skill::SkillError::Check(
            hylla_skill::CheckRunError::Failed {
                name: CI_WORKFLOW_EXPOSURE_CHECK.to_string(),
                source: "not an error type at all".to_string().into(),
            },
        ));
        assert_eq!(read_only_view_method(&control), None);
    }

    /// GUARD: a box carrying a BARE [`StorageError`] is deliberately NOT
    /// recovered.
    ///
    /// No `run_check` site can mint that shape — the boxes carry a `String`, a
    /// `hylla_deps::JoinError`, a `hylla_checks::CheckError` and a
    /// [`crate::PairingUnitsNotConfigured`] —
    /// so an arm for it would be unreachable from every production path and no
    /// test could red it. Reddens the day the enumeration grows that arm back.
    #[test]
    fn a_boxed_bare_storage_error_is_not_recovered() {
        let err = SkillToolError::Skill(hylla_skill::SkillError::Check(
            hylla_skill::CheckRunError::Failed {
                name: "tier2.resource-acquire-without-release".to_string(),
                source: Box::new(StorageError::ReadOnlyView { method: "apply" }),
            },
        ));
        assert_eq!(read_only_view_method(&err), None);
    }

    /// GUARD: the scope-mismatch site carries its own formatted sentence, so
    /// none of the three types the recovery downcasts is present and the
    /// enumeration owes this site nothing. Reddens the day it boxes one of
    /// them, or any error whose rendering is not that sentence.
    #[tokio::test]
    async fn the_scope_guard_site_carries_no_recoverable_error_type() {
        use hylla_skill::CheckRegistry;

        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let refusing = refusing_reads(&(Arc::new(storage) as Arc<dyn Storage>), "apply");
        let pin = hylla_model::SnapshotPredicate::at(Snapshot::committed(1).unwrap());
        let units = crate::testing::pairing_units();
        let registry = Tier2CheckRegistry(&refusing, pin, Some(&units));

        let err = registry
            .run_check("tier2.resource-acquire-without-release", &Scope::Corpus)
            .await
            .expect_err("a corpus scope has no artifact subtree to check");
        let hylla_skill::CheckRunError::Failed { source, .. } = &err else {
            panic!("the scope guard fails with Failed, not {err:?}");
        };
        assert_eq!(
            source.to_string(),
            format!(
                "tier-2 checks require an artifact scope; got {:?}",
                Scope::Corpus
            ),
            "the scope guard renders its own sentence, not an error type's"
        );
        assert!(source.downcast_ref::<StorageError>().is_none(), "{source}");
        assert!(
            source.downcast_ref::<hylla_checks::CheckError>().is_none(),
            "{source}"
        );
        assert!(
            source.downcast_ref::<hylla_deps::JoinError>().is_none(),
            "{source}"
        );
        assert_eq!(
            read_only_view_method(&SkillToolError::Skill(hylla_skill::SkillError::Check(err))),
            None
        );
    }

    #[tokio::test]
    async fn summary_side_reads_refuse_same_scope_wrong_scope_and_after_pin_without_mutation() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let (storage, a, _b, _legacy, _later, _w, _working) = band_fixture(&artifact).await;
        let at = Snapshot::committed(1).unwrap();
        let later = Snapshot::committed(9).unwrap();
        let view = CommittedOnlyReads(&storage, hylla_model::SnapshotPredicate::at(at));
        let foreign = ArtifactRef::new("example/foreign-summary", "other").unwrap();
        let before = storage.graph_head(None).await.unwrap();
        let epoch = storage.artifact_mutation_epoch(&artifact).await.unwrap();

        // Controls distinguish a view refusal from an unsupported inner port.
        storage
            .summary_replacement_due(&scope, &a.core.id, a.version.version_start, at)
            .await
            .expect("the real replacement read is supported");
        storage
            .summary_snapshot_sources(&artifact)
            .await
            .expect("the real source listing is supported");
        storage
            .snapshot_source_git_hash(&artifact, at)
            .await
            .expect("the real git source lookup is supported");

        for reference in [&artifact, &foreign] {
            for point in [at, later] {
                assert!(matches!(
                    view.summary_replacement_due(
                        &Scope::Artifact(reference.clone()),
                        &a.core.id,
                        a.version.version_start,
                        point,
                    )
                    .await,
                    Err(StorageError::ReadOnlyView {
                        method: "summary_replacement_due"
                    })
                ));
                assert!(matches!(
                    view.snapshot_source_git_hash(reference, point).await,
                    Err(StorageError::ReadOnlyView {
                        method: "snapshot_source_git_hash"
                    })
                ));
            }
            assert!(matches!(
                view.summary_snapshot_sources(reference).await,
                Err(StorageError::ReadOnlyView {
                    method: "summary_snapshot_sources"
                })
            ));
        }
        assert!(matches!(
            view.summary_replacement_due(&Scope::Corpus, &a.core.id, at, at)
                .await,
            Err(StorageError::ReadOnlyView {
                method: "summary_replacement_due"
            })
        ));
        let after = storage.graph_head(None).await.unwrap();
        assert_eq!(
            (after.node_count, after.edge_count, after.max_snapshot),
            (before.node_count, before.edge_count, before.max_snapshot)
        );
        assert_eq!(
            storage.artifact_mutation_epoch(&artifact).await.unwrap(),
            epoch
        );
    }

    /// GUARD: `get_node` DRAINS its pinned stream, so two rows carrying one id at
    /// one pin fail loud instead of resolving by row order. The real adapter
    /// cannot mint that shape through `apply` (the identity upsert and the
    /// window close forbid it), so the duplicate is injected into the view's
    /// INPUT — the production `get_node` body is what runs.
    #[tokio::test]
    async fn get_node_refuses_a_duplicate_identity_at_the_pin() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let target = node_at(&artifact, "twin.rs", 1);
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![target.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("the twin's one real row");
        let inner = crate::testing::Faulty {
            nodes: Some(crate::testing::RowFault::Double),
            ..crate::testing::Faulty::over(Arc::new(storage))
        };
        let pin = hylla_model::SnapshotPredicate::at(Snapshot::committed(1).unwrap());
        let view = CommittedOnlyReads(&inner, pin);

        assert!(
            matches!(
                view.get_node(&scope, &target.core.id).await,
                Err(StorageError::ReadOnlyView { method: "get_node" })
            ),
            "two rows for one id at one pin identify no node, so first-wins is not an answer"
        );

        // Control: the same read over the same store with nothing injected
        // resolves the twin's one row, so the duplicate, not the row, is what
        // the view refuses.
        let clean = CommittedOnlyReads(&*inner.inner, pin);
        assert_eq!(
            clean
                .get_node(&scope, &target.core.id)
                .await
                .expect("one row at the pin resolves")
                .core
                .id,
            target.core.id
        );

        // Control on the injector: an id the doubled stream does NOT carry reads
        // as the trait's documented MISS, so the refusal above is the duplicate
        // and not a stream the view fails to read at all.
        let single = CommittedOnlyReads(&inner, pin);
        assert!(
            matches!(
                single
                    .get_node(&scope, &node_at(&artifact, "absent.rs", 1).core.id)
                    .await,
                Err(StorageError::NodeNotFound { .. })
            ),
            "an id with no row at the pin is still the trait's documented miss"
        );
    }

    /// GUARD: a page smaller than the pinned set reports `truncated` and its
    /// cursor drains the rest — the NO-SILENT-CAPS contract held THROUGH the
    /// view, where a pin-losing override would silently change what page 2 sees.
    #[tokio::test]
    async fn committed_only_reads_pages_truncate_and_drain_to_the_pinned_set() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let (storage, _a, _b, _legacy, _later, _w, _working) = band_fixture(&artifact).await;
        let pin = hylla_model::SnapshotPredicate::at(Snapshot::committed(1).unwrap());
        let view = CommittedOnlyReads(&storage, pin);

        let mut expected: Vec<String> = storage
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(pin),
                ..Default::default()
            })
            .map_ok(|n| n.core.id.to_string())
            .try_collect()
            .await
            .expect("pinned node rows");
        expected.sort();
        assert!(
            expected.len() > 1,
            "a limit below the fixture needs at least two pinned rows: {expected:?}"
        );

        let query = || NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        };
        let limit = std::num::NonZeroU32::new(1).unwrap();
        let first = view
            .nodes_page(query(), limit, None)
            .await
            .expect("page 1 through the view");
        assert!(
            first.truncated,
            "a limit below the pinned set MUST report truncation"
        );
        let cursor = first
            .next_cursor
            .clone()
            .expect("a truncated page carries a cursor");

        let mut drained: Vec<String> = first.items.iter().map(|n| n.core.id.to_string()).collect();
        let mut next = Some(cursor);
        while let Some(after) = next {
            let page = view
                .nodes_page(query(), limit, Some(after))
                .await
                .expect("a further page through the view");
            drained.extend(page.items.iter().map(|n| n.core.id.to_string()));
            next = page.next_cursor.clone();
        }
        drained.sort();
        assert_eq!(
            drained, expected,
            "draining the cursor yields exactly the pinned set — no row added, none lost"
        );
    }

    /// GUARD: `edges_page` and `search` are pinned too — both equal the RAW
    /// store's answer AT the pin and exclude the in-flight overlay, so neither
    /// door reaches HEAD from inside a committed-pinned check.
    #[tokio::test]
    async fn committed_only_reads_pins_edges_page_and_search() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let (storage, _a, _b, _legacy, _later, w, _working) = band_fixture(&artifact).await;
        let pin = hylla_model::SnapshotPredicate::at(Snapshot::committed(1).unwrap());
        let view = CommittedOnlyReads(&storage, pin);
        let limit = std::num::NonZeroU32::new(64).unwrap();

        let edge_key = |e: &Edge| format!("{}->{}", e.from, e.to);
        let expected_edges: Vec<String> = storage
            .edges_page(
                EdgeQuery {
                    scope: Some(scope.clone()),
                    snapshot: Some(pin),
                    ..Default::default()
                },
                limit,
                None,
            )
            .await
            .expect("raw pinned edge page")
            .items
            .iter()
            .map(edge_key)
            .collect();
        let through_view: Vec<String> = view
            .edges_page(
                EdgeQuery {
                    scope: Some(scope.clone()),
                    ..Default::default()
                },
                limit,
                None,
            )
            .await
            .expect("edge page through the view")
            .items
            .iter()
            .map(edge_key)
            .collect();
        assert_eq!(
            through_view, expected_edges,
            "an edge page through the view equals the raw pinned page"
        );
        assert!(
            !expected_edges.is_empty()
                && !through_view
                    .iter()
                    .any(|k| k.contains(&w.core.id.to_string())),
            "the pinned edge page is non-empty and excludes the overlay: {through_view:?}"
        );

        // A term the fixture nodes actually index: every one is named `<x>.rs`
        // and `nodes_fts` tokenizes on the dot. `SearchQuery::default()`'s empty
        // query matches NOTHING, which would make the equality below true of two
        // empty sets and leave the pin untested.
        let query = |snapshot| SearchQuery {
            scope: Some(scope.clone()),
            snapshot,
            query: "rs".into(),
            ..Default::default()
        };
        let hits = |page: Page<SearchHit>| {
            let mut ids: Vec<String> = page.items.iter().map(|h| h.id.to_string()).collect();
            ids.sort();
            ids
        };
        let expected_hits = hits(
            storage
                .search(query(Some(pin)))
                .await
                .expect("raw pinned search"),
        );
        assert!(
            !expected_hits.is_empty(),
            "the pinned reference search must MATCH rows, or the equality below \
             holds of two empty sets: {expected_hits:?}"
        );
        let view_hits = hits(
            view.search(query(None))
                .await
                .expect("search through the view"),
        );
        assert_eq!(
            view_hits, expected_hits,
            "a search through the view equals the raw pinned search"
        );
        // Control on the pin itself: the SAME query at HEAD reaches the overlay,
        // so the exclusion below is the view's snapshot override and not a term
        // the overlay row never matched.
        let head_hits = hits(storage.search(query(None)).await.expect("raw HEAD search"));
        assert!(
            head_hits.contains(&w.core.id.to_string()),
            "the overlay IS reachable by this query at HEAD: {head_hits:?}"
        );
        assert!(
            !view_hits.contains(&w.core.id.to_string()),
            "the overlay never surfaces in a committed-pinned search: {view_hits:?}"
        );
    }

    /// Whether the storage node read at `at` yields `id` — the reference answer
    /// [`hylla_skill::GraphSource::node_exists_at`] must equal.
    async fn storage_has_node(
        storage: &SqliteStorage,
        scope: &Scope,
        id: &NodeId,
        at: Option<hylla_model::SnapshotPredicate>,
    ) -> bool {
        let mut rows = storage.nodes(NodeQuery {
            scope: Some(scope.clone()),
            snapshot: at,
            ..Default::default()
        });
        while let Some(row) = rows.try_next().await.expect("node row") {
            if &row.core.id == id {
                return true;
            }
        }
        false
    }

    /// The storage edge read at `at` — the reference answer
    /// [`hylla_skill::GraphSource::outgoing_edges`] must equal.
    async fn storage_edges_from(
        storage: &SqliteStorage,
        scope: &Scope,
        id: &NodeId,
        at: Option<hylla_model::SnapshotPredicate>,
    ) -> Vec<Edge> {
        storage
            .edges(EdgeQuery {
                scope: Some(scope.clone()),
                from: Some(id.clone()),
                snapshot: at,
                ..Default::default()
            })
            .try_collect()
            .await
            .expect("edge rows")
    }

    /// Storage owns the band rule, so both [`StorageSource`] answers must equal
    /// the storage read at the SAME pin — over the four fixture arms and all
    /// four pins, where that rule differs: the overlay resolves at its own
    /// working pin and at HEAD and is excluded at both committed pins, while
    /// legacy band-0 raw content is kept at every one of them.
    ///
    /// The band-2 pin is the DISCRIMINATING one: it sits ABOVE the overlay's
    /// `version_start`, so the window's `version_start <= pin` arm admits the
    /// overlay and only the committed-`At` band clause excludes it. At the band-1
    /// pin ordering alone would do it, which credits a guard the arm never
    /// exercises.
    #[tokio::test]
    async fn storage_source_answers_exactly_what_the_storage_read_yields_at_each_pin() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let (storage, a, _b, legacy, later, w, working) = band_fixture(&artifact).await;
        let source = StorageSource(&storage);

        let committed_pin = hylla_model::SnapshotPredicate::at(Snapshot::committed(1).unwrap());
        let later_pin = hylla_model::SnapshotPredicate::at(Snapshot::committed(2).unwrap());
        let working_pin = hylla_model::SnapshotPredicate::at(working);
        // Positive control on the fixture itself: without these the arms could
        // agree everywhere and the equality below would hold vacuously.
        assert!(
            storage_has_node(&storage, &scope, &w.core.id, Some(working_pin)).await,
            "the overlay must resolve at its own working pin"
        );
        assert!(
            !storage_has_node(&storage, &scope, &w.core.id, Some(committed_pin)).await,
            "the overlay must be excluded at the committed pin"
        );
        assert!(
            !storage_has_node(&storage, &scope, &w.core.id, Some(later_pin)).await,
            "the overlay must be excluded at a committed pin ABOVE its own start, \
             where only the band clause can exclude it"
        );
        assert!(
            storage_has_node(&storage, &scope, &later.core.id, Some(later_pin)).await,
            "the band-2 row must resolve at the band-2 pin, so that arm is not vacuous"
        );
        assert!(
            storage_has_node(&storage, &scope, &legacy.core.id, Some(committed_pin)).await,
            "legacy band-0 raw content must survive the committed pin"
        );

        for (label, at) in [
            ("working pin", Some(working_pin)),
            ("committed pin", Some(committed_pin)),
            ("band-2 committed pin", Some(later_pin)),
            ("HEAD", None),
        ] {
            for id in [&a.core.id, &w.core.id, &legacy.core.id, &later.core.id] {
                assert_eq!(
                    hylla_skill::GraphSource::node_exists_at(&source, &scope, id, at)
                        .await
                        .expect("node_exists_at"),
                    storage_has_node(&storage, &scope, id, at).await,
                    "at the {label}, node_exists_at must equal the storage node read for {id}"
                );
                assert_eq!(
                    hylla_skill::GraphSource::outgoing_edges(&source, &scope, id, at)
                        .await
                        .expect("outgoing_edges"),
                    storage_edges_from(&storage, &scope, id, at).await,
                    "at the {label}, outgoing_edges must equal the storage edge read for {id}"
                );
            }
        }
    }

    /// AC1/AC6: a partial authority tuple (empty `artifact_id`) fails loud as a
    /// typed `AuthorityMissing` BEFORE any traversal — the skill def is valid, so
    /// this reaches (and is rejected by) the authority funnel.
    #[tokio::test]
    async fn hylla_skill_run_partial_authority_is_authority_missing_pre_storage() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let err = server
            .run_skill_run(SkillRunParams {
                skill_name: "trace-imports".into(),
                artifact_id: String::new(),
                branch: "main".into(),
                version_pin: Some("@LATEST".into()),
                version_range: None,
                seeds: Vec::new(),
            })
            .await
            .expect_err("an empty artifact_id must fail loud pre-storage");
        assert!(matches!(
            err,
            SkillToolError::Authority(super::super::search::ToolError::Scope(
                crate::McpError::AuthorityMissing { .. }
            ))
        ));
    }

    /// Finding-1 regression (endpoint-eviction leak): band-2 eviction closes
    /// b's NODE window but leaves the a->b edge's window OPEN, so a naive walk
    /// would leak the evicted endpoint b (and the dangling edge) into a band-2
    /// group. The per-endpoint existence gate drops both — band-2 seed=a yields
    /// ONLY a; band-1 (pre-eviction) yields both a and b.
    #[tokio::test]
    async fn hylla_skill_run_evicted_endpoint_never_leaks_into_pinned_group() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let a = located_node_at(&artifact, "a.rs", 1);
        let b = located_node_at(&artifact, "b.rs", 1);

        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        // Band 1: a, b + edge a->b.
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), b.clone()],
                edges: vec![imports_edge_at(&artifact, &a, &b, 1)],
            })
            .await
            .expect("apply band 1");
        // Band 2: evict b.rs (closes b's node window at committed(2)); the a->b
        // edge window stays open. A committed node c.rs supplies the batch
        // version eviction closes at.
        let c = located_node_at(&artifact, "c.rs", 2);
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: vec!["b.rs".into()],
                nodes: vec![c],
                edges: Vec::new(),
            })
            .await
            .expect("apply band 2 eviction");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let pin1 = format!("snapshot:{}", Snapshot::committed(1).unwrap().value());
        let at_1 = server
            .run_skill_run(run_params(&artifact, &pin1, vec![a.core.id.to_string()]))
            .await
            .expect("skill at band 1");
        assert_eq!(
            at_1.group.nodes,
            vec![a.core.id.to_string(), b.core.id.to_string()],
            "band-1 (pre-eviction) sees both a and b"
        );

        let pin2 = format!("snapshot:{}", Snapshot::committed(2).unwrap().value());
        let at_2 = server
            .run_skill_run(run_params(&artifact, &pin2, vec![a.core.id.to_string()]))
            .await
            .expect("skill at band 2");
        assert_eq!(
            at_2.group.nodes,
            vec![a.core.id.to_string()],
            "band-2: b's window closed → group has a ONLY, no evicted endpoint, no dangling edge"
        );
    }

    /// Finding-3 regression: a seed that does not exist at the pin (here a
    /// foreign id never applied) is dropped from the group, never echoed back.
    #[tokio::test]
    async fn hylla_skill_run_nonexistent_seed_is_dropped_not_echoed() {
        let artifact = artifact();
        let a = node(&artifact, "a.rs");
        let server = server_with_bands(vec![(
            Scope::Artifact(artifact.clone()),
            vec![a],
            Vec::new(),
        )])
        .await;

        let ghost = NodeIdBuilder::new(&artifact).segment("ghost.rs").build();
        let out = server
            .run_skill_run(run_params(&artifact, "@LATEST", vec![ghost.to_string()]))
            .await
            .expect("skill with a ghost seed");
        assert!(
            out.group.nodes.is_empty(),
            "a nonexistent seed is dropped, never echoed into the group"
        );
    }

    /// A tier-2 site node of `kind` at COMMITTED band 1 with a byte locator, so
    /// the S3a pairing checks resolve a `source_location`. Distinct from
    /// `node_at` (kind `code.Function`, no locator).
    fn tier2_node(
        artifact: &ArtifactRef,
        segment: &str,
        kind: &str,
        file: &str,
        line: u32,
    ) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: segment.into(),
                locator: Some(Locator {
                    file_path: file.into(),
                    start_byte: 0,
                    end_byte: 10,
                    start_line: line,
                    start_col: 5,
                    end_line: line,
                    end_col: 15,
                    region_hash: HashHex::parse("ea797be75ac87c05").expect("valid hex"),
                    file_raw_hash: HashHex::parse("ea797be75ac87c05").expect("valid hex"),
                    file_norm_hash: HashHex::parse("eff696b098387009").expect("valid hex"),
                }),
                content: None,
                veracity: None,
                own_content_fingerprint: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
            enrichment: None,
        }
    }

    /// A `Contains` edge (parent -> child) at COMMITTED band 1 — the containment
    /// the pairing checks reason over.
    fn contains_edge(artifact: &ArtifactRef, parent: &Node, child: &Node) -> Edge {
        contains_edge_at(artifact, parent, child, Snapshot::committed(1).unwrap())
    }

    /// A `Contains` edge opened at an arbitrary snapshot — a legacy band-0 raw
    /// value or a scaled working overlay, which the band arms need and
    /// [`contains_edge`] cannot express.
    fn contains_edge_at(
        artifact: &ArtifactRef,
        parent: &Node,
        child: &Node,
        version_start: Snapshot,
    ) -> Edge {
        Edge {
            from: parent.core.id.clone(),
            to: child.core.id.clone(),
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(version_start),
        }
    }

    #[test]
    fn every_builtin_skill_def_parses() {
        // Locks the `run_skill_list`/`run_skill_run` `expect`s on the const table:
        // a broken builtin TOML is a build/test failure, never a runtime error.
        for (name, _, toml) in BUILTIN_SKILLS {
            hylla_skill::SkillDef::from_toml(toml)
                .unwrap_or_else(|e| panic!("builtin `{name}` must parse: {e}"));
        }
    }

    /// Acceptance #3 (list side): the check-pack skill surfaces its `checks`
    /// through `SkillListEntry`; a pure-pull skill lists none (back-compat).
    #[tokio::test]
    async fn hylla_skill_list_surfaces_the_check_pack() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let Json(out) = server.run_skill_list();
        let audit = out
            .skills
            .iter()
            .find(|s| s.name == "audit-resource-pairing")
            .expect("audit skill listed");
        assert_eq!(audit.checks.len(), 3);
        assert!(
            audit
                .checks
                .contains(&"tier2.spawn-without-join".to_string())
        );
        let trace = out
            .skills
            .iter()
            .find(|s| s.name == "trace-imports")
            .expect("trace-imports listed");
        assert!(trace.checks.is_empty(), "a pure-pull skill lists no checks");
    }

    /// Load-bearing acceptance: `audit-resource-pairing` over a REAL SQLite
    /// S2b-shaped corpus (a `code.ResourceAcquisition` in a function scope with
    /// no release sibling) returns findings carrying reasons + source_location
    /// ALONGSIDE group + suggested_next — `SkillRunOutput` has no verdict field.
    #[tokio::test]
    async fn hylla_skill_run_check_pack_emits_located_findings_alongside_group() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let func = tier2_node(&artifact, "open_reader", "code.function_item", "a.rs", 2);
        let acquire = tier2_node(
            &artifact,
            "File_open",
            "code.ResourceAcquisition",
            "a.rs",
            3,
        );

        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![func.clone(), acquire.clone()],
                edges: vec![contains_edge(&artifact, &func, &acquire)],
            })
            .await
            .expect("apply");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let pin = format!("snapshot:{}", Snapshot::committed(1).unwrap().value());
        let out = server
            .run_skill_run(SkillRunParams {
                skill_name: "audit-resource-pairing".into(),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                version_pin: Some(pin),
                version_range: None,
                seeds: vec![func.core.id.to_string()],
            })
            .await
            .expect("skill run");

        let leak = out
            .findings
            .iter()
            .find(|f| f.check == "tier2.resource-acquire-without-release")
            .expect("the unreleased acquire must flag a resource-leak finding");
        assert!(
            !leak.reasons.is_empty(),
            "a check finding carries falsifiable reasons"
        );
        let loc = leak
            .source_location
            .as_ref()
            .expect("the finding is located at the acquire site");
        assert_eq!(loc.file_path, "a.rs");
        assert_eq!(loc.start_line, Some(3));
        // The pull still happened alongside the checks.
        assert_eq!(out.group.nodes, vec![func.core.id.to_string()]);
    }

    /// A check-pack run at a COMMITTED pin answers exactly at that pin — the
    /// findings are the pinned read's, with no second band folded in.
    #[tokio::test]
    async fn check_pack_at_a_committed_pin_answers_only_at_that_pin() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let func = tier2_node(&artifact, "open_reader", "code.function_item", "a.rs", 2);
        let acquire = tier2_node(
            &artifact,
            "File_open",
            "code.ResourceAcquisition",
            "a.rs",
            3,
        );

        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![func.clone(), acquire.clone()],
                edges: vec![contains_edge(&artifact, &func, &acquire)],
            })
            .await
            .expect("apply");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let out = server
            .run_skill_run(SkillRunParams {
                skill_name: "audit-resource-pairing".into(),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                version_pin: Some(format!(
                    "snapshot:{}",
                    Snapshot::committed(1).unwrap().value()
                )),
                version_range: None,
                seeds: vec![func.core.id.to_string()],
            })
            .await
            .expect("committed-pinned skill run");

        assert_eq!(
            leak_lines(&out),
            vec![Some(3)],
            "the committed pin yields exactly the site its own read contains: {:?}",
            out.findings
        );
    }

    /// The located line of every resource-leak finding in a run — the axis the
    /// band and pin arms below discriminate on (each fixture site owns a line).
    fn leak_lines(out: &SkillRunOutput) -> Vec<Option<u32>> {
        out.findings
            .iter()
            .filter(|f| f.check == "tier2.resource-acquire-without-release")
            .map(|f| f.source_location.as_ref().and_then(|l| l.start_line))
            .collect()
    }

    /// The check pack answers the SAME temporal question as the graph pull
    /// beside it: a site minted at a LATER committed band is absent from a run
    /// pinned before it, and present at a pin that reaches it. The band arms
    /// cannot show this — a band guard would exclude the later site at every
    /// pin — so this is what proves the pin itself is applied.
    #[tokio::test]
    async fn hylla_skill_run_check_pack_findings_stop_at_the_pin() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let func = tier2_node(&artifact, "open_reader", "code.function_item", "a.rs", 2);
        let early = tier2_node(
            &artifact,
            "Early_open",
            "code.ResourceAcquisition",
            "a.rs",
            3,
        );
        let late = Node {
            version: SnapshotWindow::open(Snapshot::committed(2).unwrap()),
            ..tier2_node(
                &artifact,
                "Late_open",
                "code.ResourceAcquisition",
                "a.rs",
                7,
            )
        };

        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![func.clone(), early.clone()],
                edges: vec![contains_edge(&artifact, &func, &early)],
            })
            .await
            .expect("apply committed band 1");
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![late.clone()],
                edges: vec![contains_edge_at(
                    &artifact,
                    &func,
                    &late,
                    Snapshot::committed(2).unwrap(),
                )],
            })
            .await
            .expect("apply committed band 2");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let run_at = |band: i64| {
            let artifact = artifact.clone();
            let seed = func.core.id.to_string();
            let server = &server;
            async move {
                server
                    .run_skill_run(SkillRunParams {
                        skill_name: "audit-resource-pairing".into(),
                        artifact_id: artifact.artifact_id.to_string(),
                        branch: artifact.branch.to_string(),
                        version_pin: Some(format!(
                            "snapshot:{}",
                            Snapshot::committed(band).unwrap().value()
                        )),
                        version_range: None,
                        seeds: vec![seed],
                    })
                    .await
                    .expect("pinned skill run")
            }
        };

        let at_one = run_at(1).await;
        assert_eq!(
            leak_lines(&at_one),
            vec![Some(3)],
            "a band-2 site is beyond a band-1 pin, so its finding must not appear: {:?}",
            at_one.findings
        );
        let at_two = run_at(2).await;
        assert_eq!(
            leak_lines(&at_two),
            vec![Some(3), Some(7)],
            "the band-2 site joins the band-1 site once the pin reaches it, and nothing else \
             appears: {:?}",
            at_two.findings
        );
    }

    /// The three-band check-pack fixture: a seed `code.function_item`, a LEGACY
    /// band-0 raw `code.ResourceAcquisition` (`Snapshot::new(1)`, line 3) and a
    /// SCALED in-flight overlay acquisition (`working(1,1)`, line 9) minted
    /// through the production `advance_working_set` leg. Returns the bound
    /// server, the seed and the working snapshot.
    ///
    /// WHY the seed lands in BOTH bands: the pairing check is
    /// containment-presence, so an acquisition whose container is absent at the
    /// pin yields nothing — a legacy-pin run would then be silent for the wrong
    /// reason and could not witness the caveat's silence at all.
    ///
    /// WHY a real overlay rather than a raw sub-SCALE mint: `Snapshot::is_working`
    /// is true for a legacy raw value too, so only `advance_working_set` produces
    /// a genuinely in-flight row — and only the legacy arm separates a correct
    /// band rule from one that also hides committed-answerable content.
    ///
    /// WHAT THIS FIXTURE DOES AND DOES NOT ISOLATE: the caveat is decided by the
    /// PIN's seq alone, never by the rows, so the committed arm's silence is a
    /// property of the pin. On the READ side at `committed(1)` the overlay sits
    /// ABOVE the pin, so ordinary window ordering excludes it and the band clause
    /// is not the arm under test here — `band_fixture`'s band-2 pin is what
    /// isolates that clause.
    async fn check_band_fixture(artifact: &ArtifactRef) -> (HyllaServer, Node, Snapshot) {
        let scope = Scope::Artifact(artifact.clone());
        let func = tier2_node(artifact, "open_reader", "code.function_item", "a.rs", 2);
        let legacy = Node {
            version: SnapshotWindow::open(Snapshot::new(1)),
            ..tier2_node(
                artifact,
                "Legacy_open",
                "code.ResourceAcquisition",
                "a.rs",
                3,
            )
        };
        let working = Snapshot::working(1, 1).unwrap();
        let overlay = Node {
            version: SnapshotWindow::open(working),
            ..tier2_node(
                artifact,
                "Overlay_open",
                "code.ResourceAcquisition",
                "a.rs",
                9,
            )
        };

        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        // Forward-only: the legacy raw band lands before the committed band.
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![
                    Node {
                        version: SnapshotWindow::open(Snapshot::new(1)),
                        ..func.clone()
                    },
                    legacy.clone(),
                ],
                edges: vec![contains_edge_at(artifact, &func, &legacy, Snapshot::new(1))],
            })
            .await
            .expect("apply legacy raw band");
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![func.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply committed band 1");
        storage
            .advance_working_set(vec![
                hylla_storage::WorkingSetOp::Open(hylla_storage::WorkingOpen {
                    node: overlay.clone(),
                }),
                hylla_storage::WorkingSetOp::EdgeOpen(hylla_storage::WorkingEdgeOpen {
                    edge: contains_edge_at(artifact, &func, &overlay, working),
                }),
            ])
            .await
            .expect("advance working set");

        (
            HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage)),
            func,
            working,
        )
    }

    /// Runs the check-bearing pairing skill over [`check_band_fixture`] at `pin`.
    async fn run_pairing_at(
        server: &HyllaServer,
        artifact: &ArtifactRef,
        func: &Node,
        pin: &str,
    ) -> SkillRunOutput {
        server
            .run_skill_run(SkillRunParams {
                skill_name: "audit-resource-pairing".into(),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                version_pin: Some(pin.to_string()),
                version_range: None,
                seeds: vec![func.core.id.to_string()],
            })
            .await
            .expect("pinned check-pack skill run")
    }

    /// The same run, expecting the authority funnel to REFUSE the pin — rendered
    /// so an assertion can read the whole typed chain, not just its head.
    async fn pairing_refusal_at(
        server: &HyllaServer,
        artifact: &ArtifactRef,
        func: &Node,
        pin: &str,
    ) -> String {
        let err = server
            .run_skill_run(SkillRunParams {
                skill_name: "audit-resource-pairing".into(),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                version_pin: Some(pin.to_string()),
                version_range: None,
                seeds: vec![func.core.id.to_string()],
            })
            .await
            .expect_err("a session-less skill run must not address another session's overlay");
        format!("{err:?} {err}")
    }

    /// The overlay row really is a site this check flags — read through
    /// [`Tier2CheckRegistry`] directly at the working `At`, BELOW the authority
    /// funnel. That is the only place the control can live now that the funnel
    /// refuses the pin, and it is what makes the tool's silence about line 9 an
    /// exclusion rather than an inert fixture row.
    async fn overlay_site_lines(server: &HyllaServer, working: Snapshot) -> Vec<Option<u32>> {
        use hylla_skill::CheckRegistry;
        let reg = Tier2CheckRegistry(
            server.storage(),
            hylla_model::SnapshotPredicate::at(working),
            server.pairing_units(),
        );
        reg.run_check(
            "tier2.resource-acquire-without-release",
            &Scope::Artifact(artifact()),
        )
        .await
        .expect("the pairing check runs at the working pin")
        .iter()
        .map(|f| f.source_location.as_ref().and_then(|l| l.start_line))
        .collect()
    }

    /// ORACLE: the refusal tracks the READ POINT'S BAND, not `is_working`. A
    /// LEGACY RAW pin addresses committed band-0 content — the same content a
    /// committed pin answers from — so it RESOLVES and yields the same findings;
    /// only a SCALED working pin, which would resolve another session's in-flight
    /// overlay, is refused. Both halves matter: a bare `is_working` gate would
    /// refuse the legacy pin too and deny readable history.
    #[tokio::test]
    async fn check_pack_refusal_tracks_the_bands_not_is_working() {
        let artifact = artifact();
        let (server, func, working) = check_band_fixture(&artifact).await;

        let legacy_pin = run_pairing_at(&server, &artifact, &func, "snapshot:1").await;
        let committed_pin = run_pairing_at(
            &server,
            &artifact,
            &func,
            &format!("snapshot:{}", Snapshot::committed(1).unwrap().value()),
        )
        .await;

        // The pack really ran at the resolving pins, so their equality is a
        // decision about content rather than two empty runs.
        assert!(
            !leak_lines(&legacy_pin).is_empty(),
            "the legacy-pin run must produce findings for the comparison to mean anything: {:?}",
            legacy_pin.findings
        );
        assert_eq!(
            leak_lines(&legacy_pin),
            leak_lines(&committed_pin),
            "a legacy raw pin answers from the same committed content as a committed pin"
        );

        // The refusing half, on the SAME fixture and the SAME funnel — so the two
        // outcomes differ only in the pin's band.
        let refused = pairing_refusal_at(
            &server,
            &artifact,
            &func,
            &format!("snapshot:{}", working.value()),
        )
        .await;
        assert!(
            refused.contains(
                &crate::authority_gate::WorkingBandPinRefused {
                    arg: "version_pin",
                    pin: working.value(),
                    band: 1,
                    seq: 1,
                }
                .to_string()
            ),
            "the refusal carries the single-sourced working-band sentence naming the pin: {refused}"
        );
    }

    /// §14.1 hygiene, and the other half of the same rule: a check run reads AT
    /// the call's pin, so a `code.ResourceAcquisition` living in another
    /// session's SCALED working overlay yields NO finding at a committed pin,
    /// while a LEGACY band-0 raw site at the same pin DOES — exactly what the
    /// storage read yields there.
    ///
    /// WHY both arms: a Rust-side `is_working` filter passes the overlay half
    /// and fails the legacy half (`Snapshot::is_working` is true for a legacy raw
    /// value too), so the overlay assertion alone cannot tell a correct band rule
    /// from a filter that hides committed-answerable content.
    #[tokio::test]
    async fn hylla_skill_run_check_pack_ignores_working_band_sites() {
        let artifact = artifact();
        let (server, func, working) = check_band_fixture(&artifact).await;

        let committed = server
            .run_skill_run(SkillRunParams {
                skill_name: "audit-resource-pairing".into(),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                version_pin: Some(format!(
                    "snapshot:{}",
                    Snapshot::committed(1).unwrap().value()
                )),
                version_range: None,
                seeds: vec![func.core.id.to_string()],
            })
            .await
            .expect("committed-pinned skill run");
        assert_eq!(
            leak_lines(&committed),
            vec![Some(3)],
            "at a committed pin the legacy raw site IS checked and the overlay is not: {:?}",
            committed.findings
        );

        // Positive control, taken BELOW the funnel because the funnel no longer
        // lets a caller stand at that pin: the overlay really is a site this
        // check flags, so line 9's absence above is exclusion, not an inert row.
        assert_eq!(
            overlay_site_lines(&server, working).await,
            vec![Some(3), Some(9)],
            "at the working `At` the check itself sees the overlay site alongside the legacy one"
        );

        // And the session-less TOOL cannot reach that pin at all — the stronger
        // half: the overlay is excluded by refusal, not merely by a band clause.
        let refused = pairing_refusal_at(
            &server,
            &artifact,
            &func,
            &format!("snapshot:{}", working.value()),
        )
        .await;
        assert!(
            refused.contains("session-scoped"),
            "the skill tool's funnel refuses a session-less working-band pin: {refused}"
        );
        assert!(
            !refused.contains("Overlay_open"),
            "REFUTED: the refusal leaked the overlay row it was protecting: {refused}"
        );
    }

    /// Back-compat lock: a pure-pull skill (no checks) yields empty findings and
    /// none of the check-only unknowns — byte-identical to a pre-DL-56 run.
    #[tokio::test]
    async fn hylla_skill_run_without_checks_is_back_compat() {
        let artifact = artifact();
        let a = node(&artifact, "a.rs");
        let server = server_with_bands(vec![(
            Scope::Artifact(artifact.clone()),
            vec![a.clone()],
            Vec::new(),
        )])
        .await;

        let out = server
            .run_skill_run(run_params(
                &artifact,
                "@LATEST",
                vec![a.core.id.to_string()],
            ))
            .await
            .expect("skill run");
        assert!(out.findings.is_empty(), "no checks => empty findings ([])");
        assert!(
            out.unknowns.is_empty(),
            "no checks => no check-read caveat of any spelling: {:?}",
            out.unknowns
        );
    }

    /// E2E (S4 gh_actions-join, made reachable): a `trace-dependencies` skill
    /// run over a materialized `depends_on` chain returns the bounded dep group
    /// AND the `deps/ci-workflow-exposure` JOIN finding for a workflow a deps
    /// finding flags — the deliverable the S4 falsifier found stranded in dead
    /// code, now user-reachable through the ONE skill path. Elision honesty: the
    /// 3-node chain fits bound 50 → `truncated` reported false, not silent.
    #[tokio::test]
    async fn hylla_skill_run_trace_dependencies_folds_in_ci_workflow_exposure() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        // A real within-corpus depends_on chain root->a->b (hylla-deps producer).
        let packages = vec![
            hylla_deps::LockedDep {
                package: "root".into(),
                version: "1.0.0".into(),
            },
            hylla_deps::LockedDep {
                package: "a".into(),
                version: "1.0.0".into(),
            },
            hylla_deps::LockedDep {
                package: "b".into(),
                version: "1.0.0".into(),
            },
        ];
        let dep_edges = vec![
            hylla_deps::LockEdge {
                from_package: "root".into(),
                from_version: "1.0.0".into(),
                to_package: "a".into(),
                to_version: None,
            },
            hylla_deps::LockEdge {
                from_package: "a".into(),
                from_version: "1.0.0".into(),
                to_package: "b".into(),
                to_version: None,
            },
        ];
        let graph = hylla_deps::build_dependency_graph(
            &artifact,
            Snapshot::committed(1).unwrap(),
            "cargo",
            &packages,
            &dep_edges,
        );

        // A ci.Workflow node + a deps.Finding that flags it — the cross-surface
        // JOIN the deps/ci-workflow-exposure check reads back.
        let workflow_id = NodeIdBuilder::new(&artifact)
            .segment(".github/workflows/ci.yml")
            .build();
        let finding_id = NodeIdBuilder::new(&artifact)
            .segment("deps-findings")
            .segment("root")
            .build();
        let mut nodes = graph.nodes;
        nodes.push(Node {
            core: NodeCore {
                id: workflow_id.clone(),
                scope: scope.clone(),
                kind: "ci.Workflow".into(),
                name: "ci.yml".into(),
                locator: None,
                content: None,
                veracity: None,
                own_content_fingerprint: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
            enrichment: None,
        });
        nodes.push(Node {
            core: NodeCore {
                id: finding_id.clone(),
                scope: scope.clone(),
                kind: "deps.Finding".into(),
                name: "root: version-mismatch".into(),
                locator: None,
                content: None,
                veracity: None,
                own_content_fingerprint: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
            enrichment: None,
        });
        let mut edges = graph.edges;
        edges.push(Edge {
            from: finding_id.clone(),
            to: workflow_id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("flags".into()),
            scope: scope.clone(),
            algo_provenance: "hylla-deps@0.1.0".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        });

        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes,
                edges,
            })
            .await
            .expect("apply");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let seed = hylla_deps::dep_package_id(&artifact, "cargo", "root", "1.0.0");
        let pin = format!("snapshot:{}", Snapshot::committed(1).unwrap().value());
        let out = server
            .run_skill_run(SkillRunParams {
                skill_name: "trace-dependencies".into(),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                version_pin: Some(pin),
                version_range: None,
                seeds: vec![seed.to_string()],
            })
            .await
            .expect("skill run");

        // The bounded depends_on group: root, a, b — in BFS order.
        assert_eq!(
            out.group.nodes,
            vec![
                hylla_deps::dep_package_id(&artifact, "cargo", "root", "1.0.0").to_string(),
                hylla_deps::dep_package_id(&artifact, "cargo", "a", "1.0.0").to_string(),
                hylla_deps::dep_package_id(&artifact, "cargo", "b", "1.0.0").to_string(),
            ]
        );
        assert!(
            !out.group.truncated,
            "3-node chain fits bound 50 → truncation reported false, never silent"
        );

        // The gh_actions JOIN finding is folded in ALONGSIDE the group.
        let ci = out
            .findings
            .iter()
            .find(|f| f.check == "deps/ci-workflow-exposure")
            .expect("the flagged workflow surfaces a deps/ci-workflow-exposure finding");
        assert!(
            !ci.reasons.is_empty(),
            "the JOIN finding carries a falsifiable reason"
        );
        assert!(
            ci.reasons[0].contains("ci.Workflow"),
            "the reason names the flagged CI workflow node, got {:?}",
            ci.reasons
        );
    }

    /// FULL PRODUCTION E2E (S4 pipeline wiring — the falsifier counterexample
    /// INVERTED): drive the REAL [`hylla_ingest::IngestPipeline::ingest`] over a
    /// fixture repo carrying a `Cargo.lock` (root->a->b) + a
    /// `.github/workflows/ci.yml`, then run the `trace-dependencies` skill over
    /// that INGESTED corpus. Before the fix, ingest never dispatched any surface
    /// walker → the `depends_on` group came back EMPTY; now the pipeline folds
    /// the lockfile's `deps.Package`/`depends_on` graph + the `ci.Workflow` node
    /// into its ONE atomic apply, so the skill returns the bounded chain AND —
    /// once a finding flags the ingested workflow node — the
    /// `deps/ci-workflow-exposure` JOIN. Proves reachability through the real
    /// pipeline, not `walk_surface` called directly.
    #[tokio::test]
    async fn full_ingest_pipeline_feeds_trace_dependencies_and_ci_workflow_join() {
        use std::collections::HashMap;

        use camino::Utf8PathBuf;
        use futures::StreamExt;
        use hylla_deps::{DepDrift, DriftKind, dep_package_id, land_drift_findings};
        use hylla_ingest::IngestPipeline;
        use hylla_model::NodeQuery;
        use tempfile::TempDir;

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        // A real repo fixture: a Cargo.lock the main structural walk SKIPS
        // (derived noise) + a CI workflow — exactly the shape the falsifier
        // ingested to get an empty group.
        let repo = TempDir::new().expect("tempdir");
        std::fs::write(
            repo.path().join("Cargo.lock"),
            r#"
[[package]]
name = "root"
version = "1.0.0"
dependencies = ["a"]

[[package]]
name = "a"
version = "1.0.0"
dependencies = ["b"]

[[package]]
name = "b"
version = "1.0.0"
"#,
        )
        .expect("write Cargo.lock");
        std::fs::create_dir_all(repo.path().join(".github/workflows")).expect("mkdir workflows");
        std::fs::write(
            repo.path().join(".github/workflows/ci.yml"),
            "name: ci\non: push\n",
        )
        .expect("write ci.yml");
        // A Dockerfile too — the other surface the main walk WOULD otherwise
        // parse as text (ci.yml + Dockerfile are the exact dual-mint pair the
        // S4 seal fixes; lockfiles avoid it only because they are skiplisted).
        std::fs::write(repo.path().join("Dockerfile"), "FROM scratch\n").expect("write Dockerfile");
        // A source file so the structural walk itself has real work too.
        std::fs::write(
            repo.path().join("lib.rs"),
            "pub fn f() -> i32 {\n    1\n}\n",
        )
        .expect("write lib.rs");
        let root = Utf8PathBuf::from_path_buf(repo.path().to_path_buf()).expect("utf8 root");

        // ONE shared in-memory SQLite DB (clone shares the backing store) so the
        // ingest's atomic apply is visible to the skill server.
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        // Width BEFORE schema: the vector DDL renders its column from the
        // configured width, so configuring after leaves an unbuilt index.
        storage
            .configure_embedding_dim(crate::testing::dimension())
            .expect("configure the declared test vector width");
        storage.ensure_schema().await.expect("ensure_schema");

        let blob_dir = TempDir::new().expect("blob tempdir");
        let blobs = hylla_blob_fs::FsBlobStore::new(
            Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf()).expect("utf8 blob root"),
        );
        let pipeline =
            IngestPipeline::<_, hylla_doc::PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
                .with_language_servers(crate::testing::serverless_languages())
                .with_content_embedding(crate::testing::content_embedding_runtime())
                .with_embedding_units(crate::testing::shipped_embedding_units());

        // Drive the REAL production ingest entry point (non-git tempdir → the
        // dirty-tree gate admits it).
        let report = pipeline
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("full pipeline ingest");

        // The lockfile surface graph landed THROUGH the pipeline: report surfaces
        // the materialization counts (no silent drops).
        assert_eq!(
            report.lockfile_dependencies.len(),
            1,
            "one Cargo.lock materialized: {report:?}"
        );
        let dep = &report.lockfile_dependencies[0].graph;
        assert_eq!(dep.packages_written, 3);
        assert_eq!(dep.edges_written, 2, "root->a, a->b");
        assert_eq!(dep.edges_unresolved, 0);

        // The ci.Workflow node landed in the SAME ingest — read its real id back
        // (surface-walker ids key on the walked path) to flag it.
        let nodes: Vec<Node> = storage
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            })
            .map(|r| r.expect("node"))
            .collect()
            .await;
        let workflow = nodes
            .iter()
            .find(|n| n.core.kind.as_str() == "ci.Workflow")
            .expect("the pipeline minted a ci.Workflow node");
        assert!(
            nodes
                .iter()
                .any(|n| n.core.kind.as_str() == "build.Lockfile.Cargo"),
            "the build.Lockfile node landed via the pipeline"
        );

        // EXCLUSIVE routing (S4 seal): exactly ONE node per surface path, with
        // the surface kind — the main structural walk must NOT have minted a
        // colliding bage text node at the same id (which would last-wins
        // clobber the surface node + orphan its blob).
        let by_file = |leaf: &str| -> Vec<&str> {
            nodes
                .iter()
                .filter(|n| {
                    n.core
                        .locator
                        .as_ref()
                        .and_then(|l| l.file_path.file_name())
                        == Some(leaf)
                })
                .map(|n| n.core.kind.as_str())
                .collect()
        };
        assert_eq!(
            by_file("ci.yml"),
            vec!["ci.Workflow"],
            "exactly one ci.Workflow node at the workflow path, no colliding file node"
        );
        assert_eq!(
            by_file("Dockerfile"),
            vec!["build.Dockerfile"],
            "exactly one build.Dockerfile node at the Dockerfile path, no colliding file node"
        );

        // Land a real drift finding that FLAGS the ingested workflow node (the
        // cross-surface producer step SARIF/drift ingest would perform) so the
        // JOIN has a `flags` edge to surface.
        let mut target = HashMap::new();
        target.insert("root".to_string(), workflow.core.id.clone());
        land_drift_findings(
            &storage,
            &artifact,
            Snapshot::committed(1).unwrap(),
            &Utf8PathBuf::from("Cargo.toml"),
            &[DepDrift {
                package: "root".into(),
                ecosystem: "cargo".into(),
                kind: DriftKind::VersionMismatch,
                manifest_version: Some("2.0.0".into()),
                locked_version: Some("1.0.0".into()),
            }],
            &target,
        )
        .await
        .expect("land flags edge onto the ingested workflow");

        // Now run the skill over the INGESTED corpus.
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));
        let seed = dep_package_id(&artifact, "cargo", "root", "1.0.0");
        let pin = format!("snapshot:{}", Snapshot::committed(1).unwrap().value());
        let out = server
            .run_skill_run(SkillRunParams {
                skill_name: "trace-dependencies".into(),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                version_pin: Some(pin),
                version_range: None,
                seeds: vec![seed.to_string()],
            })
            .await
            .expect("skill run over ingested corpus");

        // The bounded depends_on chain — NON-EMPTY, sourced from the real ingest
        // (the exact defect the falsifier hit: it was empty).
        assert_eq!(
            out.group.nodes,
            vec![
                dep_package_id(&artifact, "cargo", "root", "1.0.0").to_string(),
                dep_package_id(&artifact, "cargo", "a", "1.0.0").to_string(),
                dep_package_id(&artifact, "cargo", "b", "1.0.0").to_string(),
            ],
            "the depends_on group traces the ingested lockfile chain"
        );
        assert!(!out.group.truncated, "3-node chain fits bound 50");

        // The ci-workflow-exposure JOIN folds in over the ingested workflow.
        let ci = out
            .findings
            .iter()
            .find(|f| f.check == "deps/ci-workflow-exposure")
            .expect("the flagged ingested workflow surfaces a ci-workflow-exposure finding");
        assert!(
            ci.reasons.iter().any(|r| r.contains("ci.Workflow")),
            "the JOIN reason names the ingested CI workflow, got {:?}",
            ci.reasons
        );

        // The SAME skill run at @LATEST resolves to a committed pin and folds in
        // the same JOIN — `@LATEST` collapses a working head to its committed
        // base, so it can never stand where the funnel refuses a spelled pin.
        let unpinned = server
            .run_skill_run(SkillRunParams {
                skill_name: "trace-dependencies".into(),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                version_pin: Some("@LATEST".into()),
                version_range: None,
                seeds: vec![dep_package_id(&artifact, "cargo", "root", "1.0.0").to_string()],
            })
            .await
            .expect("unpinned skill run");
        assert!(
            unpinned
                .findings
                .iter()
                .any(|f| f.check == "deps/ci-workflow-exposure"),
            "an @LATEST run reaches the same committed content: {:?}",
            unpinned.findings
        );
    }

    /// Acceptance #2 (exact wire error): an unknown check name resolved against
    /// the concrete `Tier2CheckRegistry` is a typed `UnknownCheck`, fail-loud at
    /// the run boundary (FORK-B) — never a silent skip.
    #[tokio::test]
    async fn tier2_registry_unknown_check_is_typed_unknown_check() {
        use hylla_skill::CheckRegistry;
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let reg = Tier2CheckRegistry(
            &storage,
            hylla_model::SnapshotPredicate::at(Snapshot::committed(1).unwrap()),
            None,
        );

        let err = reg
            .run_check("tier2.does-not-exist", &Scope::Artifact(artifact()))
            .await
            .expect_err("an unregistered check must be typed UnknownCheck");
        assert!(matches!(
            err,
            hylla_skill::CheckRunError::UnknownCheck { name } if name == "tier2.does-not-exist"
        ));
    }

    /// A pairing check on a server with no unit-rule declaration refuses by
    /// name rather than guessing a scope; the refusal fires for every pairing
    /// check, and the join check, which needs no units, still runs.
    #[tokio::test]
    async fn tier2_registry_without_declared_units_refuses_pairing_checks() {
        use hylla_skill::CheckRegistry;
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let reg = Tier2CheckRegistry(
            &storage,
            hylla_model::SnapshotPredicate::at(Snapshot::committed(1).unwrap()),
            None,
        );

        for name in [
            "tier2.resource-acquire-without-release",
            "tier2.lock-acquire-without-release",
            "tier2.spawn-without-join",
        ] {
            let err = reg
                .run_check(name, &Scope::Artifact(artifact()))
                .await
                .expect_err("no declared units: the pairing check must refuse");
            let hylla_skill::CheckRunError::Failed { source, .. } = &err else {
                panic!("{name}: expected Failed, got {err:?}");
            };
            assert!(
                source
                    .downcast_ref::<crate::PairingUnitsNotConfigured>()
                    .is_some(),
                "{name}: {source}"
            );
        }
        reg.run_check(CI_WORKFLOW_EXPOSURE_CHECK, &Scope::Artifact(artifact()))
            .await
            .expect("the join check takes no units");
    }
}
