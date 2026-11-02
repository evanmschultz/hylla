//! The `FeApi` port: the trait the axum devserver (this crate's
//! `bin/devserver.rs`) and (later) the Tauri command shim both expose over
//! [`hylla_storage::Storage`].
//!
//! The surface is exactly: artifacts list, `graph_view` (decl-level
//! granularity, folding info, and concept groups), `search`, node detail,
//! `graph_stats`, synchronous ingest, enrichment coverage.

use std::sync::Arc;

use async_trait::async_trait;
use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use futures::StreamExt;
use hylla_ingest::embedding::ContentEmbeddingRuntime;
use hylla_ingest::{CodeOnlyDocLoadError, ContentRuntimeError, IngestError, code_only_pipeline};
use hylla_model::{
    ArtifactRef, EdgeFamily, EdgeQuery, NodeId, NodeQuery, Page, Scope, SearchHit, Snapshot,
    VectorSearchMode,
};
use hylla_search::analytics::GraphStats;
use hylla_storage::{GraphHead, IngestCheckpointState, SnapshotVersion, Storage, StorageError};

use crate::dto::{
    ArtifactSummary, DECL_LEVEL_EXCLUDED_KINDS, EnrichmentCoverage, FeError, GraphNode, GraphView,
    GraphViewEdge, GraphViewQuery, IngestRequest, IngestSummary, NodeDetail, SearchRequest,
    VectorMode,
};

/// Fallback blend tuning: `hylla-config`'s shipped defaults layer, used only
/// until a host calls [`LiveFeApi::with_blend_weights`]. Resolved once per
/// process, so a keystroke never re-parses a cascade.
static SEARCH_BLEND_WEIGHTS: std::sync::LazyLock<hylla_search::BlendWeights> =
    std::sync::LazyLock::new(|| {
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::WEIGHTS_DEFAULTS_TOML)
                .expect("WEIGHTS_DEFAULTS_TOML is a valid defaults layer (hylla-config)"),
        );
        let w = hylla_config::resolve_weights_config(&cascade)
            .expect("WEIGHTS_DEFAULTS_TOML resolves all five weights keys in-domain");
        hylla_search::BlendWeights {
            veracity_weight: w.veracity_weight.value,
            activation_weight: w.activation_weight.value,
            ucb_c: w.ucb_c.value,
            decay_half_life_snapshots: w.decay_half_life_snapshots.value,
            decay_floor: w.decay_floor.value,
            base_scale: w.base_scale.value,
            relevance_half_saturation: w.relevance_half_saturation.value,
            explore_tail_fraction: w.explore_tail_fraction.value,
            retrieve_depth: w.retrieve_depth.value,
        }
    });

/// The FE-facing capability surface: everything the axum devserver /
/// (later) Tauri shim exposes to the frontend.
///
/// `#[async_trait]` for the same object-safety reason
/// [`hylla_storage::Storage`] uses it — every real consumer holds this
/// behind `Arc<dyn FeApi>`, not a generic parameter.
#[async_trait]
pub trait FeApi: Send + Sync {
    /// Every artifact storage tracks, with its bookkeeping metadata.
    async fn list_artifacts(&self) -> Result<Vec<ArtifactSummary>, FeError>;

    /// A filtered, decl-level-by-default view of one scope's graph, with
    /// folding info and (optionally) concept groups.
    async fn graph_view(&self, q: GraphViewQuery) -> Result<GraphView, FeError>;

    async fn graph_view_with_context(
        &self,
        _q: GraphViewQuery,
        _context: hylla_storage::ReadContext,
    ) -> Result<GraphView, FeError> {
        Err(FeError::Storage(StorageError::Backend(Box::new(
            std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "this API does not support cancellable graph reads",
            ),
        ))))
    }

    async fn graph_window_with_context(
        &self,
        _query: crate::graph_window::Query,
        _policy: hylla_settings::GraphReads,
        _context: hylla_storage::ReadContext,
    ) -> Result<crate::graph_window::Reply, FeError> {
        Err(FeError::GraphWindow(
            hylla_storage::GraphWindowError::Unsupported,
        ))
    }

    /// Runs `q` at the retrieval mode `q.mode` DECLARES, or refuses naming what
    /// it cannot honour — never a different question answered `200`.
    ///
    /// Absent `mode`: `hylla_search::search_weighted` (imports facet +
    /// qualified-identifier ranking, then the weighted-graph blend), the leg
    /// the MCP search tool's keyword mode also serves. Present `mode`:
    /// `hylla_search::vector_search_weighted` over the host's declared
    /// embedding route, ranked through the same blend, with the same fail-loud contract
    /// `hylla_search` already promises — a vector request NEVER falls back to
    /// keyword.
    async fn search(&self, q: SearchRequest) -> Result<Page<SearchHit>, FeError>;

    /// One node's full detail: itself plus every incoming/outgoing edge.
    async fn node_detail(&self, scope: Scope, id: NodeId) -> Result<NodeDetail, FeError>;

    /// Whole-scope (or whole-store, if `scope` is `None`) graph counts.
    async fn graph_stats(&self, scope: Option<Scope>) -> Result<GraphStats, FeError>;

    /// Owner-cancellable aggregate; implementations must opt in explicitly.
    async fn graph_stats_with_context(
        &self,
        _scope: Option<Scope>,
        context: hylla_storage::ReadContext,
    ) -> Result<GraphStats, FeError> {
        context.check()?;
        Err(FeError::Storage(StorageError::Backend(Box::new(
            std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "this API does not support cancellable graph stats",
            ),
        ))))
    }

    /// Cheap O(1) live-head marker for `scope` (or whole store when `None`):
    /// [`GraphHead`] open node/edge counts + max open snapshot via a single
    /// aggregate, NOT a node drain. The FE live-growth seam (F1): poll this
    /// cheaply, refetch the expensive [`FeApi::graph_view`] only when it
    /// moves — and it moves for ANY writer sharing the db (out-of-process
    /// MCP/CLI ingest, GDD commit), which a process-lifetime `ingest_status`
    /// signal structurally cannot observe.
    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, FeError>;

    /// Runs a code-only ingest SYNCHRONOUSLY and returns its terminal
    /// [`IngestSummary`] — the call resolves only once the batch `apply`
    /// has landed (or the run has failed as `Err`). No background task, no
    /// run handle, no status polling: the returned summary IS the outcome,
    /// so a failure can never present as a silently-stuck run.
    async fn ingest_start(&self, req: IngestRequest) -> Result<IngestSummary, FeError>;

    /// Every artifact type and prompt set an ingest may declare, with the
    /// user's saved prompt set per type.
    async fn ingest_choices(&self) -> Result<crate::dto::IngestChoices, FeError>;

    /// Saves or clears the user's prompt set for one type.
    async fn ingest_type_default_set(
        &self,
        req: crate::dto::IngestTypeDefaultRequest,
    ) -> Result<(), FeError>;

    /// Bottom-up-summary coverage for one artifact's scope.
    async fn enrichment_coverage(
        &self,
        artifact: ArtifactRef,
    ) -> Result<EnrichmentCoverage, FeError>;

    /// Owner-cancellable coverage; implementations must opt in explicitly.
    async fn enrichment_coverage_with_context(
        &self,
        _artifact: ArtifactRef,
        _context: hylla_storage::ReadContext,
    ) -> Result<EnrichmentCoverage, FeError> {
        Err(FeError::Storage(StorageError::Backend(Box::new(
            std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "this API does not support cancellable coverage reads",
            ),
        ))))
    }
}

/// Maps a [`FeError`] to an HTTP response for the axum devserver:
/// `NotFound`-shaped variants become `404`, invalid FE input (a bad supplied
/// identity, a missing embedding declaration) becomes `400`, a wedged
/// retained ingest checkpoint becomes `409`, everything else `500`. The body
/// is always
/// `{"error": "<message>"}` so a Playwright assertion never has to parse a
/// bare string.
///
/// Defined here (in the lib crate that owns [`FeError`]) rather than in
/// `bin/devserver.rs`: `bin/devserver.rs` compiles as its own crate, and
/// Rust's orphan rule forbids implementing a foreign trait (`axum`'s
/// `IntoResponse`) for a foreign type (`FeError`, defined in this crate but
/// foreign from the bin crate's point of view) there.
impl IntoResponse for FeError {
    fn into_response(self) -> Response {
        let status = match &self {
            FeError::Storage(StorageError::ArtifactNotFound(_))
            | FeError::Storage(StorageError::NodeNotFound { .. })
            | FeError::IngestRunNotFound(_) => StatusCode::NOT_FOUND,
            FeError::InvalidInput(_) | FeError::BlankArtifactField { .. } => {
                StatusCode::BAD_REQUEST
            }
            // Missing declaration = CALLER omission; 500 would misreport a user
            // configuration error as a server fault.
            FeError::MissingEmbeddingDeclaration { .. }
            | FeError::UnresolvableContentEmbedding(_)
            | FeError::LanguageServerMissing(_)
            | FeError::MissingServerExecutable(_)
            | FeError::Unparseable(_)
            | FeError::UnsupportedLanguage(_)
            | FeError::Refused(_)
            | FeError::TypeDoesNotCover(_)
            | FeError::TypeSplitMismatch(_)
            | FeError::TextRoute(_)
            | FeError::PlainTextNeedsSplitSize(_)
            | FeError::Split(_)
            | FeError::CallIgnore(_)
            // Same class: a prompt body this corpus declares it wants and does
            // not hold is the OPERATOR's to write, and the message names the
            // profile and every coordinate that missed — the MCP ingest tool's
            // own refusal, verbatim. A 500 would send them to file a bug.
            | FeError::PromptProfile(_)
            | FeError::SkipListDeclaration(_)
            | FeError::IngestWaitDeclaration(_)
            | FeError::IngestRootMissing { .. } => StatusCode::BAD_REQUEST,
            // The REQUEST named something this surface cannot carry, and the
            // message names it: the caller fixes the request, so 400 — never a
            // 500 that sends an operator to file a bug about their own input.
            FeError::VectorModeUnsupported { .. }
            | FeError::ZeroBound { .. }
            | FeError::VectorModeUndeclaredEmbedding
            | FeError::StructuralOnlyArtifact { .. }
            | FeError::StructuralOnlyInCorpus { .. } => StatusCode::BAD_REQUEST,
            // Retained checkpoint this build cannot read: the REQUEST is
            // well-formed and the server is healthy, so neither 400 nor 500
            // names the fix. The conflict is with the artifact's persisted
            // state, and the message carries the pasteable `hylla ingest
            // abandon` door that resolves it — 409's exact contract.
            FeError::Storage(StorageError::IngestPayloadVersionUnsupported { .. }) => {
                StatusCode::CONFLICT
            }
            // The same contract: an open edit session is the artifact's state,
            // and the message names the two acts that end it.
            FeError::EditSessionOpen(_) => StatusCode::CONFLICT,
            FeError::GraphWindow(hylla_storage::GraphWindowError::StaleCursor) => StatusCode::CONFLICT,
            FeError::GraphWindow(hylla_storage::GraphWindowError::InvalidCursor | hylla_storage::GraphWindowError::ForeignCursor) => StatusCode::BAD_REQUEST,
            FeError::GraphWindow(hylla_storage::GraphWindowError::PositionNotFound(_) | hylla_storage::GraphWindowError::PositionExcluded(_) | hylla_storage::GraphWindowError::PositionOutsideScope(_)) => StatusCode::NOT_FOUND,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, Json(self.wire_body())).into_response()
    }
}

impl FeError {
    /// `{"error": "<message>"}`, plus the refusal as data beside the message
    /// so a client branches on it without parsing prose. One shape for the
    /// devserver's HTTP body and the desktop's IPC error.
    #[must_use]
    pub fn wire_body(&self) -> serde_json::Value {
        let mut body = serde_json::json!({ "error": self.to_string() });
        match self {
            FeError::MissingServerExecutable(missing) => {
                body["missing_server_executable"] =
                    serde_json::to_value(missing).expect("missing tool serializes");
            }
            FeError::LanguageServerMissing(missing) => {
                body["language_server_missing"] =
                    serde_json::to_value(missing).expect("LanguageServerMissing serializes");
            }
            // The ingest form has its own ignore box, where the CLI paste line
            // would be a wrong pattern, so these refusals reach it without one.
            FeError::Unparseable(refusal) => {
                body["error"] = refusal.without_paste_line().into();
                body["unparseable"] = serde_json::to_value(refusal).expect("refusal serializes");
            }
            FeError::UnsupportedLanguage(refusal) => {
                body["error"] = refusal.without_paste_line().into();
                body["unsupported_language"] =
                    serde_json::to_value(refusal).expect("refusal serializes");
            }
            // Each kind under the key a single refusal of it carries, so a
            // client branching on one finds it here too, plus the one list.
            FeError::Refused(refused) => {
                body["error"] = refused.without_paste_line().into();
                if let Some(refusal) = &refused.unparseable {
                    body["unparseable"] =
                        serde_json::to_value(refusal).expect("refusal serializes");
                }
                if let Some(refusal) = &refused.unsupported_language {
                    body["unsupported_language"] =
                        serde_json::to_value(refusal).expect("refusal serializes");
                }
                body["refused"] = serde_json::to_value(refused).expect("refusal serializes");
            }
            FeError::TypeDoesNotCover(refusal) => {
                body["type_does_not_cover"] =
                    serde_json::to_value(refusal).expect("refusal serializes");
            }
            FeError::TypeSplitMismatch(refusal) => {
                body["type_split_mismatch"] =
                    serde_json::to_value(refusal).expect("refusal serializes");
            }
            FeError::PlainTextNeedsSplitSize(refusal) => {
                body["plain_text_needs_split_size"] =
                    serde_json::to_value(refusal).expect("refusal serializes");
            }
            FeError::EditSessionOpen(refusal) => {
                body["edit_session_open"] =
                    serde_json::to_value(refusal).expect("refusal serializes");
            }
            _ => {}
        }
        body
    }
}

/// Refuses a FE-supplied [`ArtifactRef`] before it is used as a corpus scope.
///
/// FE input reaches this crate by DESERIALIZATION, and `ArtifactRef`'s fields
/// are `pub` with a derived `Deserialize`, so `ArtifactRef::new`'s guard is
/// never on the path. `(artifact_id, branch)` is the same-thing key: an
/// unchecked one silently reads a scope the caller did not name. Blankness is
/// refused on top of [`ArtifactRef::validate`] because a whitespace-only key is
/// equally unmintable and equally well-formed on the wire.
fn checked_artifact(artifact: &ArtifactRef) -> Result<(), FeError> {
    artifact.validate()?;
    for (field, value) in [
        ("artifact_id", &artifact.artifact_id),
        ("branch", &artifact.branch),
    ] {
        if value.trim().is_empty() {
            return Err(FeError::BlankArtifactField { field });
        }
    }
    Ok(())
}

/// [`checked_artifact`] over a whole [`Scope`]; `Corpus` carries no caller
/// input to check.
fn checked_scope(scope: &Scope) -> Result<(), FeError> {
    match scope {
        Scope::Artifact(artifact) => checked_artifact(artifact),
        Scope::Corpus => Ok(()),
    }
}

/// Next COMMITTED ingest snapshot for `artifact` — band `N+1` where `N` is the
/// current max committed band, or `committed(1)` for a first ingest. MIRRORS
/// `hylla-cli`'s `cmd::ingest::next_committed_snapshot` (V6 reference): ingest-
/// count semantics so no fe-api ingest writes the raw sub-`SCALE` band-0
/// snapshot a GDD edit / reconcile sweep would treat as working-band residue
/// (DL-18). Fail-loud on any storage read error or band overflow.
async fn next_committed_snapshot(
    storage: &dyn Storage,
    artifact: &ArtifactRef,
) -> Result<Snapshot, FeError> {
    let next_band = match storage.get_artifact(artifact).await {
        Ok(meta) => {
            let band = meta.latest_version.band();
            band.checked_add(1)
                .ok_or(hylla_model::ModelError::SnapshotBandOverflow { band })?
        }
        Err(StorageError::ArtifactNotFound(_)) => 1,
        Err(other) => return Err(FeError::Storage(other)),
    };
    Ok(Snapshot::committed(next_band)?)
}

fn exact_release_mapping(
    snapshot: Snapshot,
    release: hylla_model::ReleaseStamp,
) -> SnapshotVersion {
    SnapshotVersion {
        snapshot,
        version: Some(release),
        label: None,
        git_hash: None,
    }
}

fn release_matches(mapping: &SnapshotVersion, release: hylla_model::ReleaseStamp) -> bool {
    mapping.version == Some(release) && mapping.label.is_none() && mapping.git_hash.is_none()
}

fn mapping_conflict(artifact: &ArtifactRef, snapshot: Snapshot) -> FeError {
    StorageError::SnapshotVersionConflict {
        artifact: artifact.clone(),
        snapshot: snapshot.value(),
    }
    .into()
}

/// Chooses either an exact retained release retry or the next forward committed
/// snapshot. A release mapping is replayable only while the current retained
/// checkpoint is its finalized candidate; an older duplicate release fails
/// loudly instead of silently minting another mapping.
async fn select_release_candidate(
    storage: &dyn Storage,
    artifact: &ArtifactRef,
    release: hylla_model::ReleaseStamp,
) -> Result<Snapshot, FeError> {
    let mappings = storage.snapshot_versions(artifact).await?;
    let mut matching = mappings
        .iter()
        .filter(|mapping| release_matches(mapping, release));
    let exact = matching.next();
    if let Some(duplicate) = matching.next() {
        return Err(mapping_conflict(artifact, duplicate.snapshot));
    }

    let checkpoint = storage.ingest_checkpoint(artifact).await?;
    if let Some(mapping) = exact {
        return match checkpoint.as_ref() {
            Some(active)
                if active.state == IngestCheckpointState::Finalized
                    && active.candidate_snapshot == mapping.snapshot =>
            {
                Ok(mapping.snapshot)
            }
            _ => Err(mapping_conflict(artifact, mapping.snapshot)),
        };
    }

    if let Some(active) = checkpoint {
        let candidate_has_mapping = mappings
            .iter()
            .any(|mapping| mapping.snapshot == active.candidate_snapshot);
        match (active.state, candidate_has_mapping) {
            (IngestCheckpointState::Applied, false) => return Ok(active.candidate_snapshot),
            (IngestCheckpointState::Finalized, true) => {}
            (IngestCheckpointState::Applied, true) | (IngestCheckpointState::Finalized, false) => {
                return Err(mapping_conflict(artifact, active.candidate_snapshot));
            }
        }
    }

    next_committed_snapshot(storage, artifact).await
}

fn map_code_ingest_error(error: IngestError<CodeOnlyDocLoadError>) -> FeError {
    if let Some(missing) = error.missing_server_executable() {
        return FeError::MissingServerExecutable(Box::new(missing.clone()));
    }
    match error {
        IngestError::NonCommittedSnapshot { attempted, scale } => {
            FeError::NonCommittedSnapshot { attempted, scale }
        }
        IngestError::NonCommittedMeta { current, scale } => {
            FeError::NonCommittedMeta { current, scale }
        }
        IngestError::MissingEmbeddingDeclaration { eligible_nodes } => {
            FeError::MissingEmbeddingDeclaration { eligible_nodes }
        }
        IngestError::LanguageServerMissing(missing) => FeError::LanguageServerMissing(missing),
        IngestError::Unparseable(refusal) => FeError::Unparseable(refusal),
        IngestError::UnsupportedLanguage(refusal) => FeError::UnsupportedLanguage(refusal),
        IngestError::Refused(refusal) => FeError::Refused(refusal),
        IngestError::TypeDoesNotCover(refusal) => FeError::TypeDoesNotCover(refusal),
        IngestError::TypeSplitMismatch(refusal) => FeError::TypeSplitMismatch(refusal),
        IngestError::EditSessionOpen(refusal) => FeError::EditSessionOpen(refusal),
        IngestError::TextRoute(refusal) => FeError::TextRoute(refusal),
        IngestError::PlainTextNeedsSplitSize(refusal) => FeError::PlainTextNeedsSplitSize(refusal),
        IngestError::Split(refusal) => FeError::Split(refusal),
        // The only gate this host installs is [`PromptProfileGate`]'s, and it
        // runs on memory after the walk: every refusal it raises is about the
        // declaration, never a store fault.
        IngestError::PlanRefused(refusal) => FeError::PromptProfile(refusal),
        IngestError::ReadArtifact(source)
        | IngestError::Apply(source)
        | IngestError::UpsertArtifact(source)
        | IngestError::ReadCheckpoint(source)
        | IngestError::ReadCheckpointBase(source)
        | IngestError::CheckpointApply(source)
        | IngestError::CheckpointFinalize(source) => FeError::Storage(source),
        other => FeError::Storage(StorageError::Backend(Box::new(other))),
    }
}

/// Projects one completed `hylla_ingest::IngestReport` onto the FE wire.
///
/// `embedded` is the DL-161 vector-less receipt read straight off
/// `report.embedding.embedded()` — NO new report type, and the
/// `Vectorless`/`Unknown` → `None` collapse is the SOURCE's, not this
/// projection's. Three-state semantics: [`IngestSummary::embedded`].
fn ingest_summary(report: hylla_ingest::IngestReport) -> IngestSummary {
    IngestSummary {
        files_walked: report.files_walked,
        files_ingested: report.files_ingested,
        files_skipped: report.files_skipped,
        nodes_written: report.nodes_written,
        edges_written: report.edges_written,
        windows_closed: report.windows_closed,
        embedded: report.embedding.embedded(),
        unserved_languages: report
            .unserved_languages
            .into_iter()
            .map(|u| crate::dto::UnservedLanguage {
                language: u.language,
                files: u.files,
            })
            .collect(),
        servers_without_ready_signal: report
            .servers_without_ready_signal
            .into_iter()
            .map(|s| crate::dto::ServerWithoutReadySignal {
                language: s.language,
                command: s.command,
            })
            .collect(),
        ignore_patterns: report.ignore_patterns,
        files_ignored_by_call: report.files_ignored_by_call,
        not_read: report.not_read,
        skip_list: report.skip_list,
    }
}

/// What a host could make of its content-embedding declaration.
///
/// THREE states, never two: a declaration that is PRESENT but whose route does
/// not resolve is NOT the same as no declaration at all. Collapsing them makes
/// an ingest report `MissingEmbeddingDeclaration` while the declaration exists
/// and only the route failed — fail-loud with the wrong cause, which the
/// enforce-the-declaration rule forbids as squarely as a silent downgrade.
enum ContentEmbedding {
    /// No declaration reached this api; the pipeline guard refuses any ingest
    /// carrying eligible content.
    NotDeclared,
    /// Host resolved a runtime; ingests embed through it.
    Resolved(ContentEmbeddingRuntime),
    /// Declaration present, resolution failed. `Arc` because `&self` ingests
    /// must hand the SAME typed error to every caller and `ContentRuntimeError`
    /// is not `Clone`.
    Unresolvable(Arc<ContentRuntimeError>),
}

/// Where a host's ingest declarations come from: language servers and the
/// per-language units that decide what is embedded. Read on every ingest, so a
/// declaration edited while the host runs is honoured without a restart.
#[async_trait]
pub trait LanguageServerSource: Send + Sync {
    /// Every declared server, keyed by language, candidates in try order, plus
    /// the languages declared as requiring one.
    async fn language_servers(&self) -> Result<hylla_ingest::LanguageServers, FeError>;

    /// Every language's unit declaration.
    async fn embedding_units(&self) -> Result<hylla_ingest::EmbeddingUnits, FeError>;

    /// The container tier each language declares above the file — a Go package
    /// is a directory, a Rust crate a manifest root.
    ///
    /// Owed by this host for the same reason the units are: the prompt gate
    /// DEMANDS a body for every container an ingest will mint, so a host that
    /// declares none refuses nothing and mints nothing, and one corpus ends up
    /// with a package tier via CLI or MCP and a flat file list from the desktop.
    async fn language_containers(
        &self,
    ) -> Result<hylla_ingest::builder::LanguageContainers, FeError>;

    /// The skip list this host declares, so the desktop and devserver skip what
    /// CLI and MCP skip for the same stored row.
    async fn skip_list(&self) -> Result<hylla_ingest::skiplist::SkipList, FeError>;
}

/// Where a host records the checkout an ingested artifact's root-relative path
/// ids resolve against (DL-348 item 4).
///
/// A port rather than a direct settings edge, for the same reason
/// [`LanguageServerSource`] is one: this is the FE CONTRACT crate, and the host
/// owns which store the row lands in. Ingest is the writer because ingest is the
/// one moment the root is known as a fact; every GDD disk leg is the reader, and
/// an absent row makes it refuse.
#[async_trait]
pub trait ArtifactRootSink: Send + Sync {
    /// Records `root` — ABSOLUTE and canonical — as the checkout `artifact` was
    /// ingested from, replacing any earlier row for that pair.
    async fn record_artifact_root(
        &self,
        artifact: &hylla_model::ArtifactRef,
        root: &camino::Utf8Path,
    ) -> Result<(), FeError>;
}

/// The gate every ingest host owes: the profile this artifact is summarized
/// under must be able to serve it BEFORE a node is published (DL-253).
///
/// A port for the same reason [`LanguageServerSource`] is one — this is the FE
/// CONTRACT crate and the host owns the store. What it must NOT be is a second
/// copy of the rule: the implementation below calls `hylla-prompt`, the same
/// entry point the MCP tool and the CLI command call, so three ingest hosts
/// cannot drift into accepting three different profiles for one corpus.
#[async_trait]
pub trait PromptProfileGate: Send + Sync {
    /// The checks an ingest declaring `artifact_type` and `prompt_set`
    /// installs on its pipeline, each run after the walk and before the first
    /// write. Refuses an undeclared type or a set that does not serve it.
    async fn ingest_declaration(
        &self,
        artifact_type: &str,
        prompt_set: &str,
    ) -> Result<IngestDeclared, crate::FeError>;

    /// Records the prompt set a successful ingest of `artifact` declared, so
    /// enrichment is asked under it.
    async fn record_prompt_set(
        &self,
        artifact: &hylla_model::ArtifactRef,
        prompt_set: &str,
    ) -> Result<(), crate::FeError>;

    /// Every type and prompt set the app may offer.
    async fn ingest_choices(&self) -> Result<crate::dto::IngestChoices, crate::FeError>;

    /// Saves or clears the user's prompt set for one type.
    async fn set_type_default(
        &self,
        artifact_type: &str,
        prompt_set: Option<&str>,
    ) -> Result<(), crate::FeError>;
}

/// What one ingest declared, checked: the type's coverage and the prompt
/// gate, both installed on the pipeline.
pub struct IngestDeclared {
    /// The declared type and what it covers.
    pub artifact_type: hylla_ingest::ArtifactTypeCover,
    /// The prompt gate over the declared set.
    pub gate: Arc<dyn hylla_ingest::PlanGate>,
    /// The set, normalized.
    pub prompt_set: String,
}

/// Splits the gate's ONE error type onto the two statuses it owes.
///
/// [`hylla_prompt::ProfileResolveError`] carries the caller's refused
/// declaration AND a store, driver or declaration-read fault, so a single
/// variant here answers `400` to a locked `settings.db` and sends an operator
/// editing prompt bodies against a fault no edit reaches. Named rather than
/// inlined so the classification is drivable without a wedged store.
#[cfg(feature = "work-board")]
fn prompt_profile_error(err: hylla_prompt::ProfileResolveError) -> FeError {
    if err.is_declaration_refusal() {
        FeError::PromptProfile(Box::new(err))
    } else {
        FeError::PromptProfileFault(Box::new(err))
    }
}

/// The declared ingest wait: shipped < the `ingest.wait` row < `env`, the
/// order every host composes. Only that row is read, so an unrelated malformed
/// row cannot refuse the ingest form.
#[cfg(feature = "work-board")]
async fn declared_ingest_wait(
    settings: &hylla_settings::SettingsDb,
    env: hylla_config::Layer,
) -> Result<u64, FeError> {
    let refused = |e: hylla_config::ConfigError| FeError::IngestWaitDeclaration(Box::new(e));
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(
        hylla_config::Layer::defaults(hylla_config::INGEST_WAIT_DEFAULTS_TOML).map_err(refused)?,
    );
    let row = settings
        .setting_get(hylla_config::INGEST_WAIT_ROW)
        .await
        .map_err(|e| FeError::IngestWaitRead(Box::new(e)))?;
    cascade.push(
        hylla_config::component_layer(row.into_iter().map(|e| (e.key, e.value)))
            .map_err(refused)?,
    );
    cascade.push(env);
    Ok(hylla_config::resolve_ingest_wait(&cascade)
        .map_err(refused)?
        .value
        .get())
}

/// settings.db holds the bodies the request's declared prompt set carries,
/// which the gate checks, and the node-type rows the taxonomy layers.
///
/// The taxonomy resolves exactly as the MCP and CLI hosts resolve it: shipped
/// declaration, then the environment, then the stored rows.
///
/// The request names the type and prompt set every time; the per-type choice
/// this store holds is read only to pre-fill the app's visible field.
#[cfg(feature = "work-board")]
#[derive(Clone)]
pub struct SettingsPromptGate {
    settings: hylla_settings::SettingsDb,
}

#[cfg(feature = "work-board")]
impl SettingsPromptGate {
    /// The gate over `settings`.
    #[must_use]
    pub fn new(settings: hylla_settings::SettingsDb) -> Self {
        Self { settings }
    }
}

#[cfg(feature = "work-board")]
#[async_trait]
impl PromptProfileGate for SettingsPromptGate {
    async fn ingest_declaration(
        &self,
        artifact_type: &str,
        prompt_set: &str,
    ) -> Result<IngestDeclared, crate::FeError> {
        let taxonomy = hylla_prompt::Taxonomy::resolve(Some(&self.settings))
            .await
            .map_err(prompt_profile_error)?;
        let declaration = hylla_prompt::resolve_ingest_declaration(
            &taxonomy,
            &self.settings,
            artifact_type,
            prompt_set,
            hylla_prompt::SUMMARIZE_ACTION,
        )
        .await
        .map_err(prompt_profile_error)?;
        Ok(IngestDeclared {
            artifact_type: declaration.artifact_type().clone(),
            prompt_set: declaration.group().as_str().to_owned(),
            gate: Arc::new(declaration.gate().clone()),
        })
    }

    async fn record_prompt_set(
        &self,
        artifact: &hylla_model::ArtifactRef,
        prompt_set: &str,
    ) -> Result<(), crate::FeError> {
        let set = hylla_settings::ProfileName::parse(prompt_set)
            .map_err(|e| FeError::PromptProfileFault(Box::new(e)))?;
        self.settings
            .artifact_prompt_profile_set(
                artifact.artifact_id.as_str(),
                artifact.branch.as_str(),
                &set,
            )
            .await
            .map_err(|e| FeError::PromptProfileFault(Box::new(e)))
    }

    async fn ingest_choices(&self) -> Result<crate::dto::IngestChoices, crate::FeError> {
        let fault = |e: hylla_settings::SettingsError| FeError::PromptProfileFault(Box::new(e));
        let mut artifact_types = Vec::new();
        for t in self
            .settings
            .artifact_type_list(None)
            .await
            .map_err(fault)?
            .items
        {
            let default = self
                .settings
                .artifact_type_default_prompt(&t.name)
                .await
                .map_err(fault)?;
            artifact_types.push(crate::dto::ArtifactTypeChoice {
                name: t.name.as_str().to_owned(),
                description: t.description.as_str().to_owned(),
                covers: t.covers,
                default_prompt_set: default.map(|d| d.as_str().to_owned()),
            });
        }
        let mut prompt_sets = Vec::new();
        for g in self.settings.group_list(None).await.map_err(fault)?.items {
            let serves = self
                .settings
                .prompt_group_types(&g.name)
                .await
                .map_err(fault)?;
            prompt_sets.push(crate::dto::PromptSetChoice {
                name: g.name.as_str().to_owned(),
                description: g.description.map(|d| d.as_str().to_owned()),
                serves: serves.iter().map(|s| s.as_str().to_owned()).collect(),
            });
        }
        Ok(crate::dto::IngestChoices {
            artifact_types,
            prompt_sets,
            wait_timeout_ms: declared_ingest_wait(&self.settings, hylla_config::Layer::from_env())
                .await?,
        })
    }

    async fn set_type_default(
        &self,
        artifact_type: &str,
        prompt_set: Option<&str>,
    ) -> Result<(), crate::FeError> {
        let name = |raw: &str| {
            hylla_settings::ProfileName::parse(raw).map_err(|e| FeError::PromptProfile(Box::new(e)))
        };
        let artifact_type = name(artifact_type)?;
        match prompt_set {
            Some(set) => self
                .settings
                .artifact_type_default_prompt_set(&artifact_type, &name(set)?)
                .await
                .map_err(|e| match e {
                    hylla_settings::ArtifactTypeError::Settings(inner) => {
                        FeError::PromptProfileFault(Box::new(inner))
                    }
                    refused => FeError::PromptProfile(Box::new(refused)),
                }),
            None => self
                .settings
                .artifact_type_default_prompt_clear(&artifact_type)
                .await
                .map(|_| ())
                .map_err(|e| FeError::PromptProfileFault(Box::new(e))),
        }
    }
}

/// settings.db is where machine-local state lives, on both hosts.
#[cfg(feature = "work-board")]
#[async_trait]
impl ArtifactRootSink for hylla_settings::SettingsDb {
    async fn record_artifact_root(
        &self,
        artifact: &hylla_model::ArtifactRef,
        root: &camino::Utf8Path,
    ) -> Result<(), FeError> {
        self.artifact_root_set(
            artifact.artifact_id.as_str(),
            artifact.branch.as_str(),
            root,
        )
        .await
        .map_err(|e| FeError::ArtifactRoot(Box::new(e)))
    }
}

/// settings.db is the declaration both desktop and devserver hosts hold.
#[cfg(feature = "work-board")]
#[async_trait]
impl LanguageServerSource for hylla_settings::SettingsDb {
    async fn language_servers(&self) -> Result<hylla_ingest::LanguageServers, FeError> {
        let declarations = self
            .lsp_declarations(None)
            .await
            .map_err(|e| FeError::LanguageServerDeclarations(Box::new(e)))?;
        let requirements = self
            .unit_language_requirements()
            .await
            .map_err(|e| FeError::LanguageServerDeclarations(Box::new(e)))?;
        let root_markers: Vec<(String, Vec<String>)> = declarations
            .items
            .iter()
            .filter_map(|decl| Some((decl.language().to_owned(), decl.root_markers()?.to_vec())))
            .collect();
        let servers =
            hylla_ingest::LanguageServers::new(declarations.items.into_iter().map(|decl| {
                let candidates = decl.candidates().iter().map(server_candidate).collect();
                (decl.language().to_owned(), candidates)
            }))
            .with_language_requirements(requirements)
            .with_root_markers(root_markers);
        // Absent bounds and policy stay absent: ingest refuses only when a
        // session is needed.
        let bounds = self
            .lsp_session_bounds()
            .await
            .map_err(|e| FeError::LanguageServerDeclarations(Box::new(e)))?;
        let servers = match bounds {
            Some(b) => servers.with_session_bounds(session_bounds(&b)),
            None => servers,
        };
        let policy = self
            .lsp_session_pool()
            .await
            .map_err(|e| FeError::LanguageServerDeclarations(Box::new(e)))?;
        Ok(match policy {
            Some(hylla_settings::LspSessionPoolPolicy {
                idle_timeout_ms,
                max_idle_sessions,
                query_parallelism,
                query_in_flight,
            }) => servers.with_session_pool_policy(hylla_ingest::SessionPoolPolicy {
                idle_timeout: std::time::Duration::from_millis(idle_timeout_ms),
                max_idle: max_idle_sessions as usize,
                query_parallelism,
                query_in_flight,
            }),
            None => servers,
        })
    }

    async fn embedding_units(&self) -> Result<hylla_ingest::EmbeddingUnits, FeError> {
        let rules = self
            .unit_rules_all()
            .await
            .map_err(|e| FeError::UnitDeclarations(Box::new(e)))?;
        hylla_ingest::EmbeddingUnits::new(rules).map_err(|e| FeError::UnitDeclarations(Box::new(e)))
    }

    async fn language_containers(
        &self,
    ) -> Result<hylla_ingest::builder::LanguageContainers, FeError> {
        self.unit_language_containers()
            .await
            .map_err(|e| FeError::UnitDeclarations(Box::new(e)))
    }

    async fn skip_list(&self) -> Result<hylla_ingest::skiplist::SkipList, FeError> {
        self.ingest_skip_list()
            .await
            .map(hylla_ingest::skiplist::SkipList::from_declaration)
            .map_err(|e| match e {
                hylla_settings::SkipListReadError::Declaration(_) => {
                    FeError::SkipListDeclaration(Box::new(e))
                }
                hylla_settings::SkipListReadError::Settings(_) => {
                    FeError::SkipListRead(Box::new(e))
                }
            })
    }
}

#[cfg(feature = "work-board")]
use hylla_ingest::settings_translation::server_candidate;

#[cfg(feature = "work-board")]
use hylla_ingest::settings_translation::session_bounds;

/// The real [`FeApi`] implementation, backed by one shared [`Storage`]
/// adapter.
///
/// Holds `Arc<dyn Storage>` (not a generic `S: Storage`) so this type
/// itself stays object-safety-free to construct while still being usable
/// behind `Arc<dyn FeApi>` — the shape both the axum devserver and the
/// (future) Tauri command shim hold.
pub struct LiveFeApi {
    storage: Arc<dyn Storage>,
    content_embedding: ContentEmbedding,
    weights: hylla_search::BlendWeights,
    /// The host's declared vector-retrieval mode; absent declaration is EXACT
    /// (DL-345 item 6), never silently traded for speed.
    vector_search: VectorSearchMode,
    language_servers: Option<Arc<dyn LanguageServerSource>>,
    /// Where an ingest records the checkout its path ids are relative to. A host
    /// that supplies none serves no GDD leg either, so there is no reader to
    /// starve.
    artifact_roots: Option<Arc<dyn ArtifactRootSink>>,
    /// The profile gate an ingest passes before publishing. A host that supplies
    /// none holds no prompt store either, so there is no profile to check.
    prompt_profiles: Option<Arc<dyn PromptProfileGate>>,
    lsp_workspace_root: Option<camino::Utf8PathBuf>,
    /// Shared by every ingest this host starts, so a branch's servers stay
    /// warm between ingests for as long as the declared pool policy allows.
    lsp_session_pool: Arc<hylla_ingest::LspSessionPool>,
    /// The host's lock over its ONE `settings.db` connection, held only while
    /// an ingest records its settings rows, so an ingest never holds it for
    /// its whole length.
    settings_write: Option<Arc<tokio::sync::Mutex<()>>>,
}

impl LiveFeApi {
    /// Builds a `LiveFeApi` over `storage`. Callers are responsible for
    /// having already called `storage.ensure_schema()`.
    pub fn new(storage: Arc<dyn Storage>) -> Self {
        Self {
            storage,
            content_embedding: ContentEmbedding::NotDeclared,
            weights: *SEARCH_BLEND_WEIGHTS,
            vector_search: VectorSearchMode::Exact,
            language_servers: None,
            artifact_roots: None,
            prompt_profiles: None,
            lsp_workspace_root: None,
            lsp_session_pool: hylla_ingest::LspSessionPool::new(),
            settings_write: None,
        }
    }

    /// Takes the lock every other writer of the host's `settings.db`
    /// connection holds, so the rows an ingest records never interleave with
    /// another writer's transaction on that connection.
    #[must_use]
    pub fn with_settings_write_lock(mut self, lock: Arc<tokio::sync::Mutex<()>>) -> Self {
        self.settings_write = Some(lock);
        self
    }

    /// Takes the host's resolved base for the copy an ingest roots its
    /// language servers at.
    ///
    /// A server WRITES into the tree it is rooted at, so it is never rooted at
    /// the user's repository. Resolution stays with the HOST, which already
    /// resolved its data root: this contract crate owns no second reading of
    /// the cascade, exactly as with the blend weights. Without it an ingest
    /// that needs a session refuses rather than pick a directory.
    #[must_use]
    pub fn with_lsp_workspace_root(mut self, root: impl Into<camino::Utf8PathBuf>) -> Self {
        self.lsp_workspace_root = Some(root.into());
        self
    }

    /// Takes the host's language-server declarations. Every walked code
    /// language declared there must have a runnable server or the ingest
    /// refuses with [`FeError::LanguageServerMissing`] before any write;
    /// without a source no language declares a server.
    #[must_use]
    pub fn with_language_server_source(mut self, source: Arc<dyn LanguageServerSource>) -> Self {
        self.language_servers = Some(source);
        self
    }

    /// The source [`Self::with_language_server_source`] wired, if any.
    ///
    /// Public for the same reason [`Self::prompt_profile_gate`] is: a host's own
    /// wiring line lives in a `main` that opens four databases, and a line no
    /// test can reach is a line whose deletion leaves every suite green.
    #[must_use]
    pub fn language_server_source(&self) -> Option<&dyn LanguageServerSource> {
        self.language_servers.as_deref()
    }

    /// The sink [`Self::with_artifact_root_sink`] wired, if any.
    #[must_use]
    pub fn artifact_root_sink(&self) -> Option<&dyn ArtifactRootSink> {
        self.artifact_roots.as_deref()
    }

    /// Takes the gate an ingest passes before publishing: the profile this
    /// artifact is summarized under must still serve it.
    ///
    /// A host serving enrichment that omits this publishes graphs a later
    /// `hylla_enrichment_context` refuses node by node, with the corpus already
    /// written.
    #[must_use]
    pub fn with_prompt_profile_gate(mut self, gate: Arc<dyn PromptProfileGate>) -> Self {
        self.prompt_profiles = Some(gate);
        self
    }

    /// The gate [`Self::with_prompt_profile_gate`] wired, if any.
    ///
    /// Public so a HOST can prove its own wiring: the builder line lives in a
    /// `main` that opens four databases, and a line no test can reach is a line
    /// whose deletion leaves every suite green.
    #[must_use]
    pub fn prompt_profile_gate(&self) -> Option<&dyn PromptProfileGate> {
        self.prompt_profiles.as_deref()
    }

    /// Takes the store an ingest records its artifact root in — the checkout
    /// root-relative path ids resolve against on THIS machine (DL-348 item 4).
    ///
    /// Every GDD disk leg reads it and refuses without it, so a host serving GDD
    /// that omits this sink ingests artifacts nothing can then edit.
    #[must_use]
    pub fn with_artifact_root_sink(mut self, sink: Arc<dyn ArtifactRootSink>) -> Self {
        self.artifact_roots = Some(sink);
        self
    }

    /// Takes the host's OPERATOR-RESOLVED blend weights.
    ///
    /// Without this the FE ranks on the shipped defaults while an MCP server
    /// over the same corpus ranks on the operator's cascade — declared
    /// `veracity_weight = 0.0` would be honoured on one surface and ignored on
    /// the other, and one corpus would answer two ways. Resolution stays with
    /// the HOST (devserver bin, Tauri shim): this contract crate owns no second
    /// reading of the cascade.
    #[must_use]
    pub fn with_blend_weights(mut self, weights: hylla_search::BlendWeights) -> Self {
        self.weights = weights;
        self
    }

    /// Takes the host's content-embedding OUTCOME verbatim: whatever the ONE
    /// shared [`hylla_ingest::resolve_content_embedding_runtime`] returned
    /// against the host's own cascade and already-opened corpus width.
    ///
    /// The `Result` argument is the contract, not a convenience: a refusal a
    /// host reports through [`FeError::UnresolvableContentEmbedding`] can only
    /// be the cause the resolver actually produced, so no host can name an
    /// innocent env var while the real failure was the corpus width. Resolution
    /// stays with the HOST — this crate gains no second definition of the
    /// declaration.
    ///
    /// An `Err` is CARRIED, never fatal here: a long-lived shell (Tauri) whose
    /// other surfaces are unrelated to ingest must still launch, and a startup
    /// abort prints the cause only to stderr. The ingest that needs the route
    /// fails with THAT cause, never with the missing-declaration reject
    /// [`LiveFeApi::new`] alone produces.
    ///
    /// Undeclared, an ingest carrying eligible content is refused (DL-161) —
    /// this is how a host stops being refused, never how it suppresses the
    /// refusal.
    ///
    /// # Panics
    ///
    /// On a SECOND declaration: either order loses state the host believed it
    /// installed, and an ingest then refuses (or embeds) for a reason the host
    /// never chose.
    #[must_use]
    pub fn with_content_embedding(
        mut self,
        resolved: Result<ContentEmbeddingRuntime, ContentRuntimeError>,
    ) -> Self {
        // Explicit panic, not an assertion macro: no profile can compile the
        // refusal out and hand the host a silent overwrite in release.
        if !matches!(self.content_embedding, ContentEmbedding::NotDeclared) {
            panic!("content embedding already declared on this LiveFeApi");
        }
        self.content_embedding = match resolved {
            Ok(runtime) => ContentEmbedding::Resolved(runtime),
            Err(error) => ContentEmbedding::Unresolvable(Arc::new(error)),
        };
        self
    }

    /// Takes the host's DECLARED vector-retrieval mode, the same
    /// `hylla_config::resolve_vector_search` outcome the MCP server reads.
    ///
    /// Without it this host searches EXACT — the absent-declaration rule
    /// DL-345 item 6 fixes on the type itself, never a speed trade nobody
    /// asked for. Resolution stays with the HOST: this contract crate owns no
    /// second reading of the cascade, exactly as with the blend weights.
    #[must_use]
    pub fn with_vector_search(mut self, declared: hylla_config::VectorSearchDeclaration) -> Self {
        self.vector_search = match declared {
            hylla_config::VectorSearchDeclaration::Exact => VectorSearchMode::Exact,
            hylla_config::VectorSearchDeclaration::Approximate { candidates, .. } => {
                VectorSearchMode::Approximate { candidates }
            }
        };
        self
    }

    /// Keyword retrieval: the weighted-rank leg the MCP search tool's
    /// unset-`mode` arm also serves.
    ///
    /// Ranking unweighted would score a retracted node (veracity 0) on
    /// relevance alone; the veracity factor multiplies into the blended score
    /// instead (`rank::blend`), scaled by the declared `veracity_weight` —
    /// suppression by rank, not removal from the page. Recency is measured from
    /// the query's OWN upper bound wherever it has one: decaying a fixed
    /// historical read from live HEAD would re-rank it every time anyone
    /// ingests. Lower-bounded and unpinned reads have no bound to decay from and
    /// resolve at HEAD, never a fabricated constant.
    async fn keyword_leg(&self, q: SearchRequest) -> Result<Page<SearchHit>, FeError> {
        let now = match q.snapshot {
            Some(
                hylla_model::SnapshotPredicate::At(snap)
                | hylla_model::SnapshotPredicate::Before(snap)
                | hylla_model::SnapshotPredicate::AtOrBefore(snap),
            ) => snap,
            _ => Snapshot::new(self.storage.graph_head(q.scope.clone()).await?.max_snapshot),
        };
        let query = q.into_keyword_query();
        Ok(hylla_search::search_weighted(self.storage.as_ref(), query, &self.weights, now).await?)
    }

    /// Vector retrieval: nearest neighbours over persisted embeddings, and a
    /// LOUD refusal wherever it cannot carry what the caller declared.
    ///
    /// It NEVER falls back to keyword — the promise `hylla_search`'s own tool
    /// description already makes, kept here too, because a confident wrong
    /// answer is worse than an error. The refusals come FIRST, ahead of the
    /// query embed: that call costs the caller real work, and a refusal charged
    /// for is a refund rather than a refusal.
    async fn vector_leg(
        &self,
        q: SearchRequest,
        mode: VectorMode,
    ) -> Result<Page<SearchHit>, FeError> {
        if let Some(refusal) = q.refused_vector_input() {
            return Err(FeError::VectorModeUnsupported { refusal });
        }
        let k = std::num::NonZeroU32::new(mode.k).ok_or(FeError::ZeroBound { field: "mode.k" })?;
        // An artifact with no metadata row has had no ingest that could have
        // labelled it, so it passes.
        match &q.scope {
            Some(Scope::Artifact(artifact)) => match self.storage.get_artifact(artifact).await {
                Ok(meta) if meta.structural_only => {
                    return Err(FeError::StructuralOnlyArtifact {
                        artifact: artifact.to_string(),
                    });
                }
                Ok(_) | Err(StorageError::ArtifactNotFound(_)) => {}
                Err(other) => return Err(other.into()),
            },
            // The whole corpus: answering from the embedded artifacts alone
            // would leave every labelled one out with no sign of it.
            None | Some(Scope::Corpus) => {
                let artifacts: Vec<String> = self
                    .storage
                    .list_artifacts()
                    .await?
                    .into_iter()
                    .filter(|(_, meta)| meta.structural_only)
                    .map(|(artifact, _)| artifact.to_string())
                    .collect();
                if !artifacts.is_empty() {
                    return Err(FeError::StructuralOnlyInCorpus { artifacts });
                }
            }
        }
        let runtime = match &self.content_embedding {
            ContentEmbedding::Resolved(runtime) => runtime,
            ContentEmbedding::NotDeclared => return Err(FeError::VectorModeUndeclaredEmbedding),
            ContentEmbedding::Unresolvable(error) => {
                return Err(FeError::UnresolvableContentEmbedding(Arc::clone(error)));
            }
        };
        let embedding = runtime
            .embedder()
            .embed(&[q.query.as_str()])
            .await?
            .into_iter()
            .next()
            .ok_or(FeError::EmptyQueryEmbedding)?;
        // The index is HEAD-only, so recency decays from HEAD.
        let now = Snapshot::new(self.storage.graph_head(q.scope.clone()).await?.max_snapshot);
        Ok(hylla_search::vector_search_weighted(
            self.storage.as_ref(),
            &embedding,
            k,
            q.scope.as_ref(),
            self.vector_search,
            &self.weights,
            now,
        )
        .await?)
    }

    /// The whole refusal-producing body of [`FeApi::ingest_start`], split out so
    /// that method holds ONE emit point every `Err` must pass — a body with
    /// several `return Err` arms cannot log once without duplicating the emit
    /// per arm, which is how an arm added later ships silent.
    async fn ingest_start_inner(&self, req: &IngestRequest) -> Result<IngestSummary, FeError> {
        // The root is user-typed FE input. Reaching the walk turns a malformed
        // path into an opaque storage-backend error the mapper answers 500,
        // reporting a caller mistake as a server fault. Only kinds a caller
        // fixes by RETYPING the path are claimed — absence, wrong-type, a
        // non-directory component, an unusable name. PermissionDenied and every
        // other kind is a real environment fault and keeps its existing path.
        // ELOOP stays out: `io::ErrorKind::FilesystemLoop` is unstable
        // (`io_error_more`), so a symlink cycle keeps its 500 on stable.
        match std::fs::metadata(req.repo.as_std_path()) {
            Ok(meta) if !meta.is_dir() => {
                return Err(FeError::IngestRootMissing {
                    root: req.repo.clone(),
                    cause: "exists but is not a directory".to_owned(),
                });
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound
                        | std::io::ErrorKind::NotADirectory
                        | std::io::ErrorKind::InvalidFilename
                ) =>
            {
                return Err(FeError::IngestRootMissing {
                    root: req.repo.clone(),
                    cause: error.to_string(),
                });
            }
            _ => {}
        }
        // Deferred refusal, BEFORE any write: a declaration that failed to
        // resolve surfaces its OWN cause here. Falling through would run the
        // pipeline's no-declaration guard and name a missing declaration that is
        // in fact present.
        let runtime = match &self.content_embedding {
            ContentEmbedding::Resolved(runtime) => Some(runtime.clone()),
            ContentEmbedding::NotDeclared => None,
            ContentEmbedding::Unresolvable(error) => {
                return Err(FeError::UnresolvableContentEmbedding(Arc::clone(error)));
            }
        };
        let call_ignore = hylla_ingest::CallIgnore::new(&req.ignore)?;
        // Read BEFORE any write; the checks themselves run inside the pipeline,
        // after the walk and before the first write. THE SAME checks the MCP
        // tool and the CLI command install, through the same entry point. A
        // host with nowhere to read a declaration from refuses rather than
        // ingesting unchecked.
        let declarations = self
            .prompt_profiles
            .as_ref()
            .ok_or(FeError::IngestDeclarationUnavailable)?;
        let declared = declarations
            .ingest_declaration(&req.artifact_type, &req.prompt_profile)
            .await?;
        // Bit-pack the release identity FIRST — before ANY ingest write —
        // through the shared semver→`Version` encoding (the exact path CLI/MCP
        // use). A malformed string fails HERE, stranding no rows; a well-formed
        // one records byte-identically, so the `snapshot_versions.version` column
        // stays one encoding (else the V4 range resolver mis-orders).
        let version = hylla_model::release::Version::parse_semver(&req.version)?;

        let release = hylla_model::ReleaseStamp::semver(version);
        // A matching currently-retained finalized checkpoint selects its exact
        // candidate for acknowledgement recovery. Otherwise this chooses the next
        // committed ingest-count band. The full typed mapping is bound directly
        // into the pipeline request and atomically published with finalization, so
        // changed repo OR release bytes cannot replay a different winner and a
        // returned success can never precede mapping durability.
        let snapshot =
            select_release_candidate(self.storage.as_ref(), &req.artifact, release).await?;
        let mapping = exact_release_mapping(snapshot, release);
        // Without a source nothing is declared: an embedding ingest refuses any
        // parser node rather than guessing its class.
        let (language_servers, embedding_units, language_containers, skip_list) =
            match &self.language_servers {
                Some(source) => (
                    source.language_servers().await?,
                    source.embedding_units().await?,
                    source.language_containers().await?,
                    source.skip_list().await?,
                ),
                None => (
                    hylla_ingest::LanguageServers::default(),
                    hylla_ingest::EmbeddingUnits::default(),
                    hylla_ingest::builder::LanguageContainers::default(),
                    hylla_ingest::skiplist::SkipList::shipped(),
                ),
            };
        // The declarations say WHICH servers; the host says WHERE their copy
        // lives, so neither this crate nor the settings store resolves a path.
        let language_servers = match &self.lsp_workspace_root {
            Some(root) => language_servers.in_workspace_root(root.clone()),
            None => language_servers,
        };
        let pipeline = code_only_pipeline(self.storage.clone(), runtime)
            .with_language_servers(language_servers)
            .with_session_pool(self.lsp_session_pool.clone())
            // Without it this host drops every file into `ungrouped_files` while
            // CLI and MCP build a package tier over the same repo, and the gate
            // plans no container.
            .with_language_containers(language_containers)
            .with_embedding_units(embedding_units)
            .with_call_ignore(call_ignore)
            .with_skip_list(skip_list)
            .with_artifact_type(declared.artifact_type)
            .with_plan_gate(declared.gate);
        let report = pipeline
            .ingest_with_publication(&req.repo, req.artifact.clone(), snapshot, Some(mapping))
            .await
            .map_err(map_code_ingest_error)?;

        let _settings_write = match &self.settings_write {
            Some(lock) => Some(lock.lock().await),
            None => None,
        };
        // The checkout these path ids are relative to (DL-348 item 4). CANONICAL,
        // so it is the same string the GDD trust gate resolves a target to.
        // Nothing else on the machine can supply it: the corpus deliberately
        // holds no absolute path.
        if let Some(sink) = &self.artifact_roots {
            let root = std::fs::canonicalize(req.repo.as_std_path())
                .map_err(|e| FeError::ArtifactRoot(Box::new(e)))
                .and_then(|p| {
                    camino::Utf8PathBuf::from_path_buf(p).map_err(|bad| {
                        FeError::ArtifactRoot(
                            format!("ingested checkout is not UTF-8: {}", bad.display()).into(),
                        )
                    })
                })?;
            sink.record_artifact_root(&req.artifact, &root).await?;
        }
        // Recorded AFTER publication, as the CLI and MCP hosts do: the corpus
        // and settings are separate databases.
        declarations
            .record_prompt_set(&req.artifact, &declared.prompt_set)
            .await?;

        Ok(ingest_summary(report))
    }
}

#[async_trait]
impl FeApi for LiveFeApi {
    async fn list_artifacts(&self) -> Result<Vec<ArtifactSummary>, FeError> {
        let rows = self.storage.list_artifacts().await?;
        Ok(rows
            .into_iter()
            .map(|(artifact, meta)| ArtifactSummary { artifact, meta })
            .collect())
    }

    async fn graph_window_with_context(
        &self,
        query: crate::graph_window::Query,
        policy: hylla_settings::GraphReads,
        context: hylla_storage::ReadContext,
    ) -> Result<crate::graph_window::Reply, FeError> {
        crate::graph_window::read(self.storage.as_ref(), query, policy, context)
            .await
            .map_err(FeError::GraphWindow)
    }

    async fn graph_view(&self, q: GraphViewQuery) -> Result<GraphView, FeError> {
        self.graph_view_with_context(q, hylla_storage::ReadContext::default())
            .await
    }

    async fn graph_view_with_context(
        &self,
        q: GraphViewQuery,
        context: hylla_storage::ReadContext,
    ) -> Result<GraphView, FeError> {
        #[cfg(feature = "graph-diagnostics")]
        let diagnostic_started = std::time::Instant::now();
        checked_scope(&q.scope)?;
        context.check()?;
        #[cfg(feature = "graph-diagnostics")]
        crate::graph_diagnostics::record_elapsed("nodes_begin", 0, 0, 0, 0);
        let display_query = hylla_storage::DisplayQuery {
            scope: q.scope.clone(),
            include_kinds: q.kinds.clone(),
            exclude_kinds: if q.kinds.is_empty() {
                DECL_LEVEL_EXCLUDED_KINDS
                    .iter()
                    .map(|kind| (*kind).to_owned())
                    .collect()
            } else {
                Vec::new()
            },
        };
        let counts = self
            .storage
            .display_node_counts_with_context(display_query.clone(), context.clone())
            .await?;
        let mut excluded = crate::dto::GraphExclusions {
            nodes: counts.excluded_by_kind.values().copied().sum(),
            nodes_by_kind: counts.excluded_by_kind,
            ..Default::default()
        };
        let mut node_stream = self
            .storage
            .selected_display_nodes_with_context(display_query.clone(), context.clone());
        let mut nodes = Vec::new();
        #[cfg(feature = "graph-diagnostics")]
        let mut diagnostic_filter_elapsed = std::time::Duration::ZERO;
        #[cfg(feature = "graph-diagnostics")]
        let mut diagnostic_source_name_bytes = 0usize;
        while let Some(node) = node_stream.next().await {
            #[cfg(feature = "graph-diagnostics")]
            let diagnostic_filter_started = std::time::Instant::now();
            let node = node?;
            #[cfg(feature = "graph-diagnostics")]
            {
                diagnostic_source_name_bytes += node.name.len();
            }
            nodes.push(node);
            #[cfg(feature = "graph-diagnostics")]
            {
                diagnostic_filter_elapsed += diagnostic_filter_started.elapsed();
            }
        }
        #[cfg(feature = "graph-diagnostics")]
        {
            crate::graph_diagnostics::record(
                "nodes_consume_including_filter",
                diagnostic_started,
                nodes.len() + excluded.nodes as usize,
                0,
                diagnostic_source_name_bytes,
            );
            crate::graph_diagnostics::record_elapsed(
                "node_filter_and_bookkeeping_elapsed",
                diagnostic_filter_elapsed.as_micros(),
                nodes.len() + excluded.nodes as usize,
                0,
                0,
            );
        }
        #[cfg(feature = "graph-diagnostics")]
        let diagnostic_edges_started = std::time::Instant::now();
        #[cfg(feature = "graph-diagnostics")]
        crate::graph_diagnostics::record_elapsed("edges_begin", 0, 0, 0, 0);

        let mut edge_stream = self
            .storage
            .classified_display_edges_with_context(display_query, context.clone());
        let mut edges = Vec::new();
        while let Some(edge) = edge_stream.next().await {
            let classified = edge?;
            match classified.class {
                hylla_storage::DisplayEdgeClass::Drawn => {}
                hylla_storage::DisplayEdgeClass::Filtered => excluded.edges_dangling_filtered += 1,
                hylla_storage::DisplayEdgeClass::Unresolved => {
                    excluded.edges_dangling_unresolved += 1
                }
            }
            edges.push(classified.edge);
        }

        #[cfg(feature = "graph-diagnostics")]
        crate::graph_diagnostics::record(
            "edges_consume",
            diagnostic_edges_started,
            0,
            edges.len(),
            0,
        );
        #[cfg(feature = "graph-diagnostics")]
        let diagnostic_projection_started = std::time::Instant::now();
        #[cfg(feature = "graph-diagnostics")]
        crate::graph_diagnostics::record_elapsed("projection_begin", 0, 0, 0, 0);

        let node_total = nodes.len() as u64;
        let edge_total = edges.len() as u64;
        // Storage supplies only display fields; full bodies belong to node_detail.
        // The whole response still retains every drawn node and edge.
        let graph_nodes: Vec<GraphNode> = nodes
            .into_iter()
            .map(|node| GraphNode {
                has_children: node.has_children,
                enriched: node.enriched,
                id: node.id,
                name: node.name,
                kind: node.kind,
            })
            .collect();

        // SLIM projection: drop per-edge provenance; keep endpoints + relation
        // label. Full provenance rides `node_detail`'s incoming/outgoing sets.
        let graph_edges = edges
            .into_iter()
            .map(|edge| GraphViewEdge {
                from: edge.from,
                to: edge.to,
                edge_family: edge.edge_family,
                relation_kind: edge.relation_kind.map(|r| r.to_string()),
            })
            .collect();

        #[cfg(feature = "graph-diagnostics")]
        crate::graph_diagnostics::record(
            "projection_and_edge_exclusions",
            diagnostic_projection_started,
            graph_nodes.len(),
            edge_total as usize,
            graph_nodes.iter().map(|node| node.name.len()).sum(),
        );
        #[cfg(feature = "graph-diagnostics")]
        let diagnostic_concepts_started = std::time::Instant::now();
        #[cfg(feature = "graph-diagnostics")]
        crate::graph_diagnostics::record_elapsed("concepts_begin", 0, 0, 0, 0);

        let concept_groups = if q.include_concept_groups {
            hylla_search::analytics::get_concept_group_with_context(
                self.storage.as_ref(),
                context.clone(),
            )
            .await?
        } else {
            Vec::new()
        };

        #[cfg(feature = "graph-diagnostics")]
        {
            crate::graph_diagnostics::record(
                "concept_groups",
                diagnostic_concepts_started,
                concept_groups.len(),
                0,
                0,
            );
            crate::graph_diagnostics::record(
                "api_return",
                diagnostic_started,
                node_total as usize,
                edge_total as usize,
                0,
            );
        }

        context.check()?;
        Ok(GraphView {
            nodes: graph_nodes,
            edges: graph_edges,
            node_total,
            edge_total,
            truncated: false,
            excluded,
            concept_groups,
        })
    }

    async fn search(&self, q: SearchRequest) -> Result<Page<SearchHit>, FeError> {
        if let Some(scope) = &q.scope {
            checked_scope(scope)?;
        }
        match q.mode {
            Some(mode) => self.vector_leg(q, mode).await,
            None => self.keyword_leg(q).await,
        }
    }

    async fn node_detail(&self, scope: Scope, id: NodeId) -> Result<NodeDetail, FeError> {
        checked_scope(&scope)?;
        let node = self.storage.get_node(&scope, &id).await?;

        let mut incoming = Vec::new();
        let mut incoming_stream = self.storage.edges(EdgeQuery {
            scope: Some(scope.clone()),
            to: Some(id.clone()),
            ..Default::default()
        });
        while let Some(edge) = incoming_stream.next().await {
            incoming.push(edge?);
        }

        let mut outgoing = Vec::new();
        let mut outgoing_stream = self.storage.edges(EdgeQuery {
            scope: Some(scope),
            from: Some(id),
            ..Default::default()
        });
        while let Some(edge) = outgoing_stream.next().await {
            outgoing.push(edge?);
        }

        Ok(NodeDetail {
            node,
            incoming,
            outgoing,
        })
    }

    async fn graph_stats(&self, scope: Option<Scope>) -> Result<GraphStats, FeError> {
        self.graph_stats_with_context(scope, hylla_storage::ReadContext::default())
            .await
    }

    async fn graph_stats_with_context(
        &self,
        scope: Option<Scope>,
        context: hylla_storage::ReadContext,
    ) -> Result<GraphStats, FeError> {
        // The dashboard counts all open windows, including the working overlay.
        if let Some(scope) = &scope {
            checked_scope(scope)?;
        }
        let at = hylla_model::SnapshotPredicate::At(hylla_model::Snapshot::new(i64::MAX));
        Ok(hylla_search::analytics::graph_stats_with_context(
            self.storage.as_ref(),
            scope,
            at,
            context,
        )
        .await?)
    }

    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, FeError> {
        if let Some(scope) = &scope {
            checked_scope(scope)?;
        }
        Ok(self.storage.graph_head(scope).await?)
    }

    async fn ingest_start(&self, req: IngestRequest) -> Result<IngestSummary, FeError> {
        // ONE emit point for EVERY refusal this call can produce. Both hosts
        // answer the caller and drop the cause — the devserver's operator and
        // the desktop's log see nothing otherwise — and an emit per storage
        // call, or in `into_response` (which holds only the error), could
        // neither name the request nor stay singular. `IngestRequest` carries a
        // root, an artifact identity and a semver string: no env value, so no
        // field here can carry a secret.
        self.ingest_start_inner(&req).await.inspect_err(|error| {
            tracing::warn!(
                artifact_id = %req.artifact.artifact_id,
                branch = %req.artifact.branch,
                root = %req.repo,
                error = %error,
                "ingest refused"
            );
        })
    }

    async fn ingest_choices(&self) -> Result<crate::dto::IngestChoices, FeError> {
        self.prompt_profiles
            .as_ref()
            .ok_or(FeError::IngestDeclarationUnavailable)?
            .ingest_choices()
            .await
    }

    async fn ingest_type_default_set(
        &self,
        req: crate::dto::IngestTypeDefaultRequest,
    ) -> Result<(), FeError> {
        self.prompt_profiles
            .as_ref()
            .ok_or(FeError::IngestDeclarationUnavailable)?
            .set_type_default(&req.artifact_type, req.prompt_set.as_deref())
            .await
    }

    async fn enrichment_coverage(
        &self,
        artifact: ArtifactRef,
    ) -> Result<EnrichmentCoverage, FeError> {
        self.enrichment_coverage_with_context(artifact, hylla_storage::ReadContext::default())
            .await
    }

    async fn enrichment_coverage_with_context(
        &self,
        artifact: ArtifactRef,
        context: hylla_storage::ReadContext,
    ) -> Result<EnrichmentCoverage, FeError> {
        checked_artifact(&artifact)?;
        let hylla_storage::NodeCounts { total, summarized } = self
            .storage
            .node_counts_with_context(
                NodeQuery {
                    scope: Some(Scope::Artifact(artifact)),
                    ..Default::default()
                },
                context,
            )
            .await?;
        let coverage_ratio = if total == 0 {
            0.0
        } else {
            summarized as f32 / total as f32
        };
        Ok(EnrichmentCoverage {
            total_nodes: total,
            summarized_nodes: summarized,
            coverage_ratio,
        })
    }
}

// Every ingest here goes through the real prompt-declaration port, which the
// `work-board` feature builds; the gates run this crate with all features.
#[cfg(test)]
#[cfg(feature = "work-board")]
mod tests {
    use std::num::NonZeroU32;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use camino::Utf8PathBuf;
    use futures::stream::BoxStream;
    use hylla_model::{
        ApplyReport, ArtifactRef, ChangeSet, Cursor, DriftFinding, Edge, Node, NodeCore,
        NodeIdBuilder, SearchQuery, SnapshotWindow,
    };
    use hylla_storage::{
        ArtifactMeta, CasExpectation, PromoteReport, PromoteWorking, ReconcileReport, VectorIndex,
        WorkingAdvance, WorkingAdvanceReport, WorkingSetOp,
    };
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;
    use tempfile::TempDir;

    use super::*;

    /// HTTP and native IPC use the same structured missing-tool payload.
    #[test]
    fn missing_tool_ingest_error_keeps_wire_details() {
        let missing = hylla_ingest::MissingServerExecutable {
            language: "go".into(),
            command: "gopls".into(),
            executable: "go".into(),
            install_hint: Some("install-gopls".into()),
            remedy: "server hint".into(),
            message: "missing go".into(),
        };
        let error = map_code_ingest_error(IngestError::CallEdges(
            hylla_ingest::lsp::calls::CallEdgeError::MissingExecutable(Box::new(missing)),
        ));
        let body = error.wire_body();
        assert_eq!(body["missing_server_executable"]["command"], "gopls");
        assert_eq!(body["missing_server_executable"]["executable"], "go");
        assert_eq!(
            body["missing_server_executable"]["install_hint"],
            "install-gopls"
        );
    }

    /// Each declared ready signal reaches the server ingest launches with the
    /// mode it was declared with: gopls's shipped `once` signal read as
    /// `latest` holds every Go answer once gopls sends any other message.
    #[test]
    fn a_declared_ready_mode_reaches_the_launched_server() {
        let signal = |mode| hylla_settings::LspReadySignal {
            method: "window/showMessage".into(),
            when: serde_json::json!({}),
            mode,
        };
        let declared = hylla_settings::LspCandidate {
            ready_signals: vec![
                signal(hylla_settings::LspReadyMode::Latest),
                signal(hylla_settings::LspReadyMode::Once),
            ],
            ..hylla_settings::LspCandidate::new("gopls", vec![])
        };
        let modes: Vec<hylla_ingest::ReadyMode> = server_candidate(&declared)
            .ready_signals
            .iter()
            .map(|s| s.mode)
            .collect();
        assert_eq!(
            modes,
            [
                hylla_ingest::ReadyMode::Latest,
                hylla_ingest::ReadyMode::Once
            ]
        );
        let go = hylla_settings::shipped_lsp_declarations()
            .expect("shipped seed")
            .into_iter()
            .find(|d| d.language() == "go")
            .expect("go ships a server");
        assert_eq!(
            server_candidate(&go.candidates()[0]).ready_signals[0].mode,
            hylla_ingest::ReadyMode::Once
        );
    }

    #[test]
    fn declared_missing_tool_patterns_reach_the_launched_server() {
        let declared = hylla_settings::LspCandidate {
            missing_executable_patterns: vec![hylla_settings::LspMissingExecutablePattern {
                prefix: "needed [".into(),
                suffix: "] absent".into(),
            }],
            ..hylla_settings::LspCandidate::new("srv", vec![])
        };
        assert_eq!(
            server_candidate(&declared).missing_executable_patterns,
            [hylla_ingest::MissingExecutablePattern {
                prefix: "needed [".into(),
                suffix: "] absent".into(),
            }]
        );
        assert!(
            server_candidate(&hylla_settings::LspCandidate::new("plain", vec![]))
                .missing_executable_patterns
                .is_empty()
        );
    }

    /// Per-server limits must survive translation independently of shared bounds.
    #[test]
    fn declared_query_bounds_reach_the_launched_server() {
        let declared = hylla_settings::LspCandidate {
            query_bounds: Some(hylla_settings::LspQueryBounds {
                call_timeout_ms: 1_500,
                query_deadline_ms: 2_500,
                why: Some("slow macro".into()),
            }),
            ..hylla_settings::LspCandidate::new("srv", vec![])
        };
        assert_eq!(
            server_candidate(&declared).query_bounds,
            Some(hylla_ingest::QueryBounds {
                call_timeout: std::time::Duration::from_millis(1_500),
                query_deadline: std::time::Duration::from_millis(2_500),
            })
        );
        let none = hylla_settings::LspCandidate::new("srv", vec![]);
        assert_eq!(server_candidate(&none).query_bounds, None);
        let rust = hylla_settings::shipped_lsp_declarations()
            .expect("shipped seed")
            .into_iter()
            .find(|d| d.language() == "rust")
            .expect("rust ships a server");
        assert!(
            server_candidate(&rust.candidates()[0])
                .query_bounds
                .is_some()
        );
    }

    /// Observation spy over a REAL `Arc<dyn Storage>` (no behavioral mock — it
    /// delegates every call), counting how many times the DRAINING
    /// `nodes`/`edges` streams are opened. Used to prove the F1 poll marker
    /// `graph_head` stays O(1): it must route to `Storage::graph_head` and
    /// never open a node/edge drain.
    struct DrainSpy {
        inner: Arc<dyn Storage>,
        node_streams: AtomicUsize,
        edge_streams: AtomicUsize,
    }

    impl DrainSpy {
        fn new(inner: Arc<dyn Storage>) -> Self {
            Self {
                inner,
                node_streams: AtomicUsize::new(0),
                edge_streams: AtomicUsize::new(0),
            }
        }
        fn node_streams(&self) -> usize {
            self.node_streams.load(Ordering::SeqCst)
        }
        fn edge_streams(&self) -> usize {
            self.edge_streams.load(Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl Storage for DrainSpy {
        async fn ensure_schema(&self) -> Result<(), StorageError> {
            self.inner.ensure_schema().await
        }
        async fn upsert_artifact(
            &self,
            r: &ArtifactRef,
            m: &ArtifactMeta,
        ) -> Result<(), StorageError> {
            self.inner.upsert_artifact(r, m).await
        }
        async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, StorageError> {
            self.inner.get_artifact(r).await
        }
        // Explicit forward: the trait default is fail-loud. This spy delegates
        // to the real band-aware operation on the wrapped store.
        async fn advance_artifact_latest_version(
            &self,
            r: &ArtifactRef,
            candidate: Snapshot,
        ) -> Result<ArtifactMeta, StorageError> {
            self.inner
                .advance_artifact_latest_version(r, candidate)
                .await
        }
        async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), StorageError> {
            self.inner.delete_artifact(r).await
        }
        async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError> {
            self.inner.list_artifacts().await
        }
        async fn record_snapshot_version(
            &self,
            r: &ArtifactRef,
            mapping: &SnapshotVersion,
        ) -> Result<(), StorageError> {
            self.inner.record_snapshot_version(r, mapping).await
        }
        async fn snapshot_versions(
            &self,
            r: &ArtifactRef,
        ) -> Result<Vec<SnapshotVersion>, StorageError> {
            self.inner.snapshot_versions(r).await
        }
        async fn snapshot_time(
            &self,
            scope: &Scope,
            snapshot: Snapshot,
        ) -> Result<Option<hylla_storage::SnapshotTime>, StorageError> {
            self.inner.snapshot_time(scope, snapshot).await
        }
        async fn row_window_times(
            &self,
            uuid: &str,
        ) -> Result<Option<hylla_storage::RowWindowTimes>, StorageError> {
            self.inner.row_window_times(uuid).await
        }
        async fn node_windows(
            &self,
            scope: &Scope,
            id: &NodeId,
        ) -> Result<Vec<hylla_storage::RowWindowTimes>, StorageError> {
            self.inner.node_windows(scope, id).await
        }
        async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
            self.inner.apply(cs).await
        }
        async fn apply_cas(
            &self,
            cs: ChangeSet,
            expect: CasExpectation,
        ) -> Result<ApplyReport, StorageError> {
            self.inner.apply_cas(cs, expect).await
        }
        async fn advance_working(
            &self,
            req: WorkingAdvance,
        ) -> Result<WorkingAdvanceReport, StorageError> {
            self.inner.advance_working(req).await
        }
        async fn advance_working_set(
            &self,
            ops: Vec<WorkingSetOp>,
        ) -> Result<Vec<WorkingAdvanceReport>, StorageError> {
            self.inner.advance_working_set(ops).await
        }
        async fn max_working_seq_in_band(
            &self,
            scope: &Scope,
            id: &NodeId,
            band: i64,
        ) -> Result<Option<i64>, StorageError> {
            self.inner.max_working_seq_in_band(scope, id, band).await
        }
        async fn promote_working(
            &self,
            req: PromoteWorking,
        ) -> Result<PromoteReport, StorageError> {
            self.inner.promote_working(req).await
        }
        async fn reconcile_working_band(
            &self,
            r: &ArtifactRef,
            head_band: i64,
        ) -> Result<ReconcileReport, StorageError> {
            self.inner.reconcile_working_band(r, head_band).await
        }
        async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
            self.inner.get_node(scope, id).await
        }
        async fn get_node_at(
            &self,
            scope: &Scope,
            id: &NodeId,
            at: Snapshot,
        ) -> Result<Node, StorageError> {
            self.inner.get_node_at(scope, id, at).await
        }
        async fn work_recipient_removals(
            &self,
            scope: &Scope,
            card: &NodeId,
            at: Snapshot,
        ) -> Result<Vec<Vec<String>>, StorageError> {
            self.inner.work_recipient_removals(scope, card, at).await
        }
        async fn work_card_facts(
            &self,
            scope: &Scope,
            at: Snapshot,
        ) -> Result<Vec<hylla_storage::WorkCardFacts>, StorageError> {
            self.inner.work_card_facts(scope, at).await
        }
        fn work_pending_request_ids(
            &self,
            scope: Scope,
            at: Snapshot,
        ) -> BoxStream<'_, Result<NodeId, StorageError>> {
            self.inner.work_pending_request_ids(scope, at)
        }
        fn nodes_by_ids_at(
            &self,
            scope: &Scope,
            ids: &[NodeId],
            at: Snapshot,
        ) -> BoxStream<'_, Result<Node, StorageError>> {
            self.node_streams.fetch_add(1, Ordering::SeqCst);
            self.inner.nodes_by_ids_at(scope, ids, at)
        }
        fn edges_by_ids_at(
            &self,
            scope: &Scope,
            ids: &[NodeId],
            incoming: bool,
            kinds: &[String],
            at: Snapshot,
        ) -> BoxStream<'_, Result<Edge, StorageError>> {
            self.edge_streams.fetch_add(1, Ordering::SeqCst);
            self.inner.edges_by_ids_at(scope, ids, incoming, kinds, at)
        }
        fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
            self.node_streams.fetch_add(1, Ordering::SeqCst);
            self.inner.nodes(q)
        }
        async fn nodes_page(
            &self,
            q: NodeQuery,
            limit: NonZeroU32,
            after: Option<Cursor>,
        ) -> Result<Page<Node>, StorageError> {
            self.inner.nodes_page(q, limit, after).await
        }
        fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
            self.edge_streams.fetch_add(1, Ordering::SeqCst);
            self.inner.edges(q)
        }
        async fn edges_page(
            &self,
            q: EdgeQuery,
            limit: NonZeroU32,
            after: Option<Cursor>,
        ) -> Result<Page<Edge>, StorageError> {
            self.inner.edges_page(q, limit, after).await
        }
        async fn dep_drift(&self, r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError> {
            self.inner.dep_drift(r).await
        }
        async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, StorageError> {
            self.inner.graph_head(scope).await
        }
        async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
            self.inner.search(q).await
        }
        fn vector(&self) -> Option<&dyn VectorIndex> {
            self.inner.vector()
        }
    }

    async fn store() -> Arc<dyn Storage> {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        // Fully-qualified: `Storage::ensure_schema` chains the FTS5/vector
        // DDL on top of the inherent `SqliteStorage::ensure_schema`'s base
        // tables (see `hylla-storage-sqlite/src/lib.rs`'s trait-impl doc) —
        // calling `storage.ensure_schema()` here would silently resolve to
        // the inherent method by name resolution and leave search unusable.
        Storage::ensure_schema(&storage)
            .await
            .expect("ensure_schema");
        Arc::new(storage)
    }

    /// A corpus whose vector width is configured BEFORE `ensure_schema`: the
    /// vector DDL renders its column from the configured width, so the reverse
    /// order yields a store no embedding row can land in.
    async fn embedding_store() -> Arc<dyn Storage> {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(hylla_ingest::testing::dimension())
            .expect("configure width before schema");
        Storage::ensure_schema(&storage)
            .await
            .expect("ensure_schema");
        Arc::new(storage)
    }

    /// The FE api a host wires when it HAS a declaration — the shared
    /// `hylla-ingest` fixture runtime, so every fe-api site embeds at one
    /// declared width with one declared model — and the shipped unit
    /// declaration a seeded settings.db holds, because without one an
    /// embedding ingest refuses every parser node.
    async fn embedding_api(storage: Arc<dyn Storage>) -> LiveFeApi {
        LiveFeApi::new(storage)
            .with_content_embedding(Ok(hylla_ingest::testing::content_embedding_runtime()))
            .with_language_server_source(Arc::new(declared_languages().await))
            .with_prompt_profile_gate(real_declaration().await)
    }

    /// The prompt-declaration port every host wires, over its own
    /// `settings.db`: the shipped artifact types, and a `default` prompt set
    /// serving `code` that holds every body the shipped taxonomy requires, so
    /// an ingest here is type-checked and prompt-checked as a host's is.
    async fn real_declaration() -> Arc<SettingsPromptGate> {
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("open settings");
        settings
            .seed_default_artifact_types()
            .await
            .expect("seed types");
        let default = hylla_settings::ProfileName::parse("default").expect("set name");
        let code = hylla_settings::ProfileName::parse("code").expect("type name");
        if !settings
            .group_list(None)
            .await
            .expect("list sets")
            .items
            .iter()
            .any(|g| g.name == default)
        {
            settings.group_create(&default).await.expect("create set");
        }
        for (node_type, action) in hylla_prompt::Taxonomy::shipped()
            .expect("taxonomy")
            .required_coordinates()
        {
            settings
                .prompt_upsert(&[], &default, &node_type, &action, "Summarize this.")
                .await
                .expect("seed body");
        }
        settings
            .prompt_group_types_set(&default, std::slice::from_ref(&code))
            .await
            .expect("serve code");
        Arc::new(SettingsPromptGate::new(settings))
    }

    /// Persisted vectors, read back through the REAL index rather than a
    /// success report (which carries no row evidence). `k` exceeds the expected
    /// count so a full-count claim is never made from a saturated probe.
    async fn persisted_vector_rows(
        storage: &dyn Storage,
        artifact: &ArtifactRef,
        expected: u64,
    ) -> usize {
        let k = u32::try_from(expected).expect("expected count fits u32") + 8;
        storage
            .vector()
            .expect("configured vector capability")
            .top_k(
                &hylla_ingest::testing::expected_vector(),
                std::num::NonZeroU32::new(k).expect("nonzero probe k"),
                Some(&Scope::Artifact(artifact.clone())),
            )
            .await
            .expect("real vector query")
            .len()
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/fe-api-fixture", "main").unwrap()
    }

    /// The construction route FE input actually takes: derived `Deserialize`
    /// over `pub` fields, which never reaches `ArtifactRef::new`'s guard.
    fn deserialized_ref(json: &str) -> ArtifactRef {
        serde_json::from_str(json).expect("an invalid ref still parses")
    }

    /// Every `FeApi` READ path that accepts a caller-supplied scope, reduced to
    /// its outcome. RANGES over the call sites: a guard wired on some of them is
    /// not the invariant.
    async fn read_path_outcomes(
        api: &LiveFeApi,
        artifact: &ArtifactRef,
    ) -> Vec<(&'static str, Result<(), FeError>)> {
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(artifact).segment("probe").build();
        vec![
            (
                "graph_view",
                api.graph_view(GraphViewQuery {
                    scope: scope.clone(),
                    kinds: Vec::new(),
                    include_concept_groups: false,
                })
                .await
                .map(drop),
            ),
            (
                "search",
                api.search(SearchRequest {
                    query: "probe".into(),
                    scope: Some(scope.clone()),
                    ..Default::default()
                })
                .await
                .map(drop),
            ),
            (
                "node_detail",
                api.node_detail(scope.clone(), id).await.map(drop),
            ),
            (
                "graph_stats",
                api.graph_stats(Some(scope.clone())).await.map(drop),
            ),
            ("graph_head", api.graph_head(Some(scope)).await.map(drop)),
            (
                "enrichment_coverage",
                api.enrichment_coverage(artifact.clone()).await.map(drop),
            ),
        ]
    }

    #[tokio::test]
    async fn every_read_path_refuses_a_deserialized_empty_artifact_id() {
        let api = LiveFeApi::new(store().await);
        let bad = deserialized_ref(r#"{"artifact_id":"","branch":"main"}"#);
        for (path, outcome) in read_path_outcomes(&api, &bad).await {
            let err = outcome.expect_err(path);
            assert!(
                matches!(
                    err,
                    FeError::InvalidInput(hylla_model::ModelError::EmptyArtifactId)
                ),
                "{path} accepted an empty artifact_id: {err}"
            );
        }
    }

    #[tokio::test]
    async fn every_read_path_refuses_a_deserialized_empty_branch() {
        let api = LiveFeApi::new(store().await);
        let bad = deserialized_ref(r#"{"artifact_id":"github.com/me/foo","branch":""}"#);
        for (path, outcome) in read_path_outcomes(&api, &bad).await {
            let err = outcome.expect_err(path);
            assert!(
                matches!(
                    err,
                    FeError::InvalidInput(hylla_model::ModelError::EmptyBranch)
                ),
                "{path} accepted an empty branch: {err}"
            );
        }
    }

    #[tokio::test]
    async fn every_read_path_refuses_a_deserialized_blank_field_naming_it() {
        let api = LiveFeApi::new(store().await);
        for (json, field) in [
            (r#"{"artifact_id":"   ","branch":"main"}"#, "artifact_id"),
            (
                "{\"artifact_id\":\"github.com/me/foo\",\"branch\":\"\\u00a0\"}",
                "branch",
            ),
        ] {
            let bad = deserialized_ref(json);
            for (path, outcome) in read_path_outcomes(&api, &bad).await {
                let err = outcome.expect_err(path);
                match err {
                    FeError::BlankArtifactField { field: named } => {
                        assert_eq!(named, field, "{path} named the wrong field")
                    }
                    other => panic!("{path} accepted a blank {field}: {other}"),
                }
            }
        }
    }

    #[tokio::test]
    async fn a_refused_scope_never_reaches_a_storage_drain() {
        // The refusal is only worth anything if it lands BEFORE the scope is
        // read; a spy over the real store is the only thing that can say so.
        let spy = Arc::new(DrainSpy::new(store().await));
        let api = LiveFeApi::new(spy.clone());
        let bad = deserialized_ref(r#"{"artifact_id":"","branch":"main"}"#);
        for (path, outcome) in read_path_outcomes(&api, &bad).await {
            outcome.expect_err(path);
        }
        assert_eq!(spy.node_streams(), 0, "refused scope opened a node drain");
        assert_eq!(spy.edge_streams(), 0, "refused scope opened an edge drain");
    }

    /// The spy answers snapshot times from the real store it wraps, never with
    /// the trait's refusal.
    #[tokio::test]
    async fn the_drain_spy_forwards_snapshot_times() {
        use hylla_test_support::fixtures::{make_changeset, make_node};

        let spy = DrainSpy::new(store().await);
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let c1 = Snapshot::committed(1).expect("c1");
        let node = make_node(&artifact, "dated", c1.value());
        spy.apply(make_changeset(scope.clone(), vec![node.clone()]))
            .await
            .expect("apply");

        let made = spy
            .snapshot_time(&scope, c1)
            .await
            .expect("forwarded")
            .expect("the written snapshot is dated");
        let windows = spy
            .node_windows(&scope, &node.core.id)
            .await
            .expect("forwarded");
        assert_eq!(windows.len(), 1);
        let found = spy
            .row_window_times(&windows[0].uuid)
            .await
            .expect("forwarded")
            .expect("the row's uuid is found");
        assert_eq!(found.start, made);
    }

    #[tokio::test]
    async fn every_read_path_still_serves_a_valid_scope() {
        // Positive control: a guard that refused everything would satisfy every
        // assertion above.
        let api = LiveFeApi::new(store().await);
        for (path, outcome) in read_path_outcomes(&api, &artifact()).await {
            if let Err(err) = outcome {
                assert!(
                    !matches!(
                        err,
                        FeError::InvalidInput(_) | FeError::BlankArtifactField { .. }
                    ),
                    "{path} refused a valid scope: {err}"
                );
            }
        }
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
        }
    }

    async fn node_history(
        storage: &dyn Storage,
        artifact: &ArtifactRef,
    ) -> Vec<(String, i64, Option<i64>)> {
        let mut stream = storage.nodes(NodeQuery {
            scope: Some(Scope::Artifact(artifact.clone())),
            snapshot: Some(hylla_model::SnapshotPredicate::AtOrAfter(Snapshot::new(0))),
            ..Default::default()
        });
        let mut rows = Vec::new();
        while let Some(node) = stream.next().await {
            let node = node.expect("history row");
            rows.push((
                node.core.id.to_string(),
                node.version.version_start.value(),
                node.version.version_end.map(Snapshot::value),
            ));
        }
        rows.sort();
        rows
    }

    #[tokio::test]
    async fn graph_window_real_adapter_compact_navigation_and_stale_revision() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: vec![],
                nodes: vec![
                    node(&artifact, "a", "code.Function", "a"),
                    node(&artifact, "b", "code.Function", "b"),
                ],
                edges: vec![],
            })
            .await
            .expect("seed real adapter");
        let api = LiveFeApi::new(storage.clone());
        let policy = hylla_settings::GraphReads {
            registration_lease_ms: 1000,
            registration_max_inflight: 2,
            window_size: hylla_settings::GraphWindowSize::Nodes(
                std::num::NonZeroU32::new(1).expect("size"),
            ),
            edge_page_size: std::num::NonZeroU32::new(2000).expect("size"),
        };
        let mut query = crate::graph_window::Query {
            scope: scope.clone(),
            kinds: vec![],
            position: crate::graph_window::Position::First,
            edge_after: None,
            edge_class: hylla_storage::GraphWindowEdgeClass::Drawn,
        };
        let first = api
            .graph_window_with_context(query.clone(), policy.clone(), Default::default())
            .await
            .expect("first");
        assert_eq!(first.graph.0.nodes.len(), 1);
        assert_eq!(first.navigation.counts.raw_nodes, 2);
        assert_eq!(
            serde_json::to_value(&first).expect("compact")["graph"]["ids"][0],
            NodeIdBuilder::new(&artifact)
                .segment("a")
                .build()
                .to_string()
        );
        query.position =
            crate::graph_window::Position::Next(first.navigation.next.expect("continuation"));
        let next = api
            .graph_window_with_context(query.clone(), policy.clone(), Default::default())
            .await
            .expect("next");
        assert_eq!(next.graph.0.nodes[0].name, "b");
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: vec![],
                nodes: vec![node(&artifact, "c", "code.Function", "c")],
                edges: vec![],
            })
            .await
            .expect("mutation");
        let error = api
            .graph_window_with_context(query, policy, Default::default())
            .await
            .err()
            .expect("stale revision");
        assert!(matches!(
            error,
            FeError::GraphWindow(hylla_storage::GraphWindowError::StaleCursor)
        ));
    }

    #[tokio::test]
    async fn list_artifacts_reports_every_tracked_artifact() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        storage
            .upsert_artifact(
                &artifact,
                &ArtifactMeta {
                    display_name: "fixture".to_string(),
                    latest_version: Snapshot::new(1),
                    split_label: None,
                    structural_only: false,
                },
            )
            .await
            .expect("upsert_artifact");

        let rows = api.list_artifacts().await.expect("list_artifacts");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].artifact, artifact);
        assert_eq!(rows[0].meta.display_name, "fixture");
    }

    #[cfg(feature = "graph-diagnostics")]
    #[tokio::test]
    async fn graph_diagnostic_observes_real_filter_and_utf8_projection() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![
                    node(&artifact, "visible", "code.Function", "é"),
                    node(&artifact, "hidden", "registry.SlotAnchor", "隠"),
                ],
                edges: Vec::new(),
            })
            .await
            .expect("real adapter fixture");
        let api = LiveFeApi::new(storage);
        let query = GraphViewQuery {
            scope,
            kinds: Vec::new(),
            include_concept_groups: false,
        };
        let (result, phases) =
            crate::graph_diagnostics::collect(api.graph_view(query.clone())).await;
        let view = result.expect("instrumented view");
        let control = api.graph_view(query).await.expect("uncollected control");
        assert_eq!(
            serde_json::to_value(&view).expect("view"),
            serde_json::to_value(&control).expect("control")
        );
        assert_eq!(phases.len(), 10);
        let phase = |label| {
            phases
                .iter()
                .find(|phase| phase.phase == label)
                .expect("phase")
        };
        assert_eq!(phase("nodes_consume_including_filter").nodes, 2);
        assert_eq!(phase("nodes_consume_including_filter").name_utf8_bytes, 5);
        assert_eq!(phase("node_filter_and_bookkeeping_elapsed").nodes, 2);
        assert_eq!(phase("projection_and_edge_exclusions").name_utf8_bytes, 2);
        let labels: Vec<_> = phases.iter().map(|phase| phase.phase).collect();
        assert_eq!(
            labels,
            [
                "nodes_begin",
                "nodes_consume_including_filter",
                "node_filter_and_bookkeeping_elapsed",
                "edges_begin",
                "edges_consume",
                "projection_begin",
                "projection_and_edge_exclusions",
                "concepts_begin",
                "concept_groups",
                "api_return",
            ]
        );
        assert_eq!(view.nodes.len(), 1);
        assert_eq!(
            view.nodes[0].id,
            node(&artifact, "visible", "code.Function", "é").core.id
        );
        assert_eq!(view.node_total, 1);
        assert_eq!(view.edges.len(), 0);
        assert_eq!(view.edge_total, 0);
        assert!(!view.truncated);
        assert!(view.concept_groups.is_empty());
        assert_eq!(view.excluded.nodes, 1);
    }

    #[tokio::test]
    async fn graph_view_excludes_bookkeeping_kinds_by_default_and_reports_true_totals() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let visible = node(&artifact, "a.rs", "code.Function", "a");
        let bookkeeping = node(&artifact, "anchor-1", "registry.SlotAnchor", "a");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![visible.clone(), bookkeeping],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let view = api
            .graph_view(GraphViewQuery {
                scope,
                kinds: Vec::new(),
                include_concept_groups: false,
            })
            .await
            .expect("graph_view");

        assert_eq!(view.node_total, 1, "bookkeeping kind excluded by default");
        assert_eq!(view.nodes.len(), 1);
        assert_eq!(view.nodes[0].id, visible.core.id);
        assert!(!view.truncated, "graph_view never silently truncates");
    }

    /// The kind filter's own accounting must close against the node count the
    /// same scan sees — a viewer that cannot reconcile `node_total` with what
    /// the scope holds is being silently capped.
    ///
    /// Both sides carry no temporal predicate, so both are HEAD: closed
    /// windows are in neither, and this proves nothing about them.
    #[tokio::test]
    async fn graph_view_excluded_count_closes_against_the_head_node_count() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let visible = node(&artifact, "a.rs", "code.Function", "a");
        let anchor = node(&artifact, "anchor-1", "registry.SlotAnchor", "a");
        let import = node(&artifact, "import-1", "code.ImportTarget", "serde");
        // No node ever carries this id, so an edge touching it is undrawable
        // for a reason widening `kinds` cannot fix.
        let ghost = NodeIdBuilder::new(&artifact).segment("ghost").build();
        let depends = |from: NodeId, to: NodeId| hylla_model::Edge {
            from,
            to,
            edge_family: hylla_model::EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: scope.clone(),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 1.0,
            confidence_tier: hylla_model::ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        };
        // Both filter directions are present ON PURPOSE: with only the `to`
        // case the `from` half of the dangling check is unfalsifiable and can
        // be deleted with the suite still green.
        let dangling_to = depends(visible.core.id.clone(), import.core.id.clone());
        let dangling_from = depends(import.core.id.clone(), visible.core.id.clone());
        let dangling_unresolved = depends(visible.core.id.clone(), ghost);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![visible, anchor, import],
                edges: vec![dangling_to, dangling_from, dangling_unresolved],
            })
            .await
            .expect("apply");

        // No snapshot/version/git predicate, so this is the OPEN-window count.
        let mut head_rows = 0u64;
        let mut stream = storage.nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        while let Some(n) = stream.next().await {
            n.expect("node row");
            head_rows += 1;
        }
        drop(stream);

        let view = api
            .graph_view(GraphViewQuery {
                scope,
                kinds: Vec::new(),
                include_concept_groups: false,
            })
            .await
            .expect("graph_view");

        assert_eq!(
            head_rows, 3,
            "fixture holds one drawn node and two excluded"
        );
        assert_eq!(
            view.node_total + view.excluded.nodes,
            head_rows,
            "excluded count must close against the open-window node count"
        );
        assert_eq!(
            view.excluded.nodes_by_kind.get("registry.SlotAnchor"),
            Some(&1)
        );
        assert_eq!(
            view.excluded.nodes_by_kind.get("code.ImportTarget"),
            Some(&1)
        );
        assert_eq!(
            view.excluded.edges_dangling_filtered, 2,
            "both the `to`-side and the `from`-side filtered endpoint count"
        );
        assert_eq!(
            view.excluded.edges_dangling_unresolved, 1,
            "the edge into an id no node carries is not a filter effect"
        );
        assert_eq!(
            view.edge_total, 3,
            "an undrawable edge is still returned and still counted"
        );
    }

    /// RANGES over the classifier's whole input space instead of adding a
    /// fixture per cause. Each endpoint is in one of three states — drawn,
    /// dropped by this call's kind filter, or carried by no node the call
    /// scanned — so `from` × `to` is nine cells and there is no tenth.
    ///
    /// The common case is the one a per-cause fixture keeps missing: with
    /// every fixture dangling, `} else if filtered {` could be widened to a
    /// bare `} else {` and an edge joining two drawn nodes would be counted
    /// as undrawable with the suite still green. The both-drawn cell is what
    /// makes that mutation fatal.
    #[tokio::test]
    async fn graph_view_buckets_every_endpoint_state_combination() {
        /// What the classifier can see about one endpoint.
        #[derive(Clone, Copy, Debug)]
        enum End {
            Drawn,
            Filtered,
            Unresolved,
        }
        /// Which counter the edge must land in — `None` meaning neither.
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Bucket {
            None,
            Filtered,
            Unresolved,
        }
        use Bucket as B;
        use End as E;

        let table = [
            (E::Drawn, E::Drawn, B::None),
            (E::Drawn, E::Filtered, B::Filtered),
            (E::Drawn, E::Unresolved, B::Unresolved),
            (E::Filtered, E::Drawn, B::Filtered),
            (E::Filtered, E::Filtered, B::Filtered),
            (E::Filtered, E::Unresolved, B::Unresolved),
            (E::Unresolved, E::Drawn, B::Unresolved),
            (E::Unresolved, E::Filtered, B::Unresolved),
            (E::Unresolved, E::Unresolved, B::Unresolved),
        ];

        for (from_state, to_state, expected) in table {
            let cell = format!("from {from_state:?} / to {to_state:?}");
            let storage = store().await;
            let api = LiveFeApi::new(storage.clone());
            let artifact = artifact();
            let scope = Scope::Artifact(artifact.clone());

            // `code.Function` passes the decl-level default and
            // `code.ImportTarget` is dropped by it, so the node's KIND is what
            // puts an endpoint in the filtered state. An unresolved endpoint
            // mints no node at all — the id is well formed and nothing carries
            // it.
            let mut nodes = Vec::new();
            let mut endpoint = |state: End, segment: &str| {
                match state {
                    E::Drawn => nodes.push(node(&artifact, segment, "code.Function", segment)),
                    E::Filtered => {
                        nodes.push(node(&artifact, segment, "code.ImportTarget", segment))
                    }
                    E::Unresolved => {}
                }
                NodeIdBuilder::new(&artifact).segment(segment).build()
            };
            let from = endpoint(from_state, "from");
            let to = endpoint(to_state, "to");

            storage
                .apply(ChangeSet {
                    scope: scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes,
                    edges: vec![hylla_model::Edge {
                        from,
                        to,
                        edge_family: hylla_model::EdgeFamily::DependsOn,
                        relation_kind: Some("imports".into()),
                        scope: scope.clone(),
                        algo_provenance: "tree-sitter@0.1.0".into(),
                        confidence: 1.0,
                        confidence_tier: hylla_model::ConfidenceTier::Extracted,
                        veracity: None,
                        span: None,
                        version: SnapshotWindow::open(Snapshot::new(1)),
                    }],
                })
                .await
                .expect("apply");

            let view = api
                .graph_view(GraphViewQuery {
                    scope,
                    kinds: Vec::new(),
                    include_concept_groups: false,
                })
                .await
                .expect("graph_view");

            // Precondition before verdict: a cell whose edge never came back
            // would report `B::None` and read as a pass.
            assert_eq!(view.edge_total, 1, "{cell}: the one edge must be returned");
            assert_compact_graph_equivalent(&view);

            let counted = (
                view.excluded.edges_dangling_filtered,
                view.excluded.edges_dangling_unresolved,
            );
            // The match is exhaustive over PAIRS, so double-counting one edge
            // into both buckets is a panic rather than a silent reclassify.
            let got = match counted {
                (0, 0) => B::None,
                (1, 0) => B::Filtered,
                (0, 1) => B::Unresolved,
                other => panic!("{cell}: one edge produced counts {other:?}"),
            };
            assert_eq!(got, expected, "{cell}");
        }
    }

    #[tokio::test]
    async fn graph_view_real_sqlite_never_hydrates_payloads_or_decodes_full_edges() {
        let storage = Arc::new(SqliteStorage::open_in_memory().await.expect("open"));
        Storage::ensure_schema(storage.as_ref())
            .await
            .expect("schema");
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let payload = "payload not needed to draw a node\n".repeat(2048);
        let rows: Vec<_> = (0..301)
            .map(|index| {
                let mut row = node(
                    &artifact,
                    &format!("function-{index:04}"),
                    "code.Function",
                    &format!("function {index}"),
                );
                row.core.content = Some(payload.clone());
                row
            })
            .collect();
        let edges: Vec<_> = rows
            .windows(2)
            .map(|pair| hylla_model::Edge {
                from: pair[0].core.id.clone(),
                to: pair[1].core.id.clone(),
                edge_family: hylla_model::EdgeFamily::Contains,
                relation_kind: None,
                scope: scope.clone(),
                algo_provenance: "large-provenance".repeat(2048).into(),
                confidence: 1.0,
                confidence_tier: hylla_model::ConfidenceTier::Extracted,
                veracity: None,
                span: None,
                version: SnapshotWindow::open(Snapshot::new(1)),
            })
            .collect();
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: rows,
                edges,
            })
            .await
            .expect("seed large payloads across stream chunks");

        // Controls prevent disconnected hydration observers from passing this guard.
        let before = storage.reader_payload_row_count();
        let mut nodes = storage.nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        let mut count = 0;
        while let Some(row) = nodes.next().await {
            assert_eq!(
                row.expect("control node").core.content.as_deref(),
                Some(payload.as_str())
            );
            count += 1;
        }
        assert_eq!(count, 301);
        assert_eq!(storage.reader_payload_row_count() - before, 301);
        let before = storage.reader_edge_stream_decode_count();
        let mut edges = storage.edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        let mut count = 0;
        while let Some(row) = edges.next().await {
            assert!(!row.expect("control edge").algo_provenance.is_empty());
            count += 1;
        }
        assert_eq!(count, 300);
        assert_eq!(storage.reader_edge_stream_decode_count() - before, 300);

        let before = (
            storage.reader_payload_row_count(),
            storage.reader_edge_stream_decode_count(),
        );
        let view = api
            .graph_view(GraphViewQuery {
                scope,
                kinds: Vec::new(),
                include_concept_groups: false,
            })
            .await
            .expect("real adapter view");
        assert_eq!(view.node_total, 301);
        assert_eq!(view.edge_total, 300);
        assert_eq!(view.nodes.len(), 301);
        assert_eq!(view.edges.len(), 300);
        assert_eq!(
            view.nodes.iter().filter(|row| row.has_children).count(),
            300
        );
        assert!(view.nodes.iter().all(|row| !row.enriched));
        assert_eq!(
            (
                storage.reader_payload_row_count() - before.0,
                storage.reader_edge_stream_decode_count() - before.1,
            ),
            (0, 0),
            "drawing must select only drawn fields, not hydrate full node or edge rows",
        );
    }

    #[tokio::test]
    async fn graph_view_real_sqlite_transfers_only_drawn_display_nodes() {
        let storage = Arc::new(SqliteStorage::open_in_memory().await.expect("open"));
        Storage::ensure_schema(storage.as_ref())
            .await
            .expect("schema");
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let kinds = [
            "code.Function",
            "file.Source",
            "registry.SlotAnchor",
            "code.ImportTarget",
        ];
        let rows: Vec<_> = (0..101)
            .flat_map(|index| {
                kinds
                    .iter()
                    .enumerate()
                    .map(move |(kind_index, kind)| (index, kind_index, *kind))
            })
            .map(|(index, kind_index, kind)| {
                node(
                    &artifact,
                    &format!("mixed-{index:04}-{kind_index}"),
                    kind,
                    kind,
                )
            })
            .collect();
        let endpoint = |index: usize, state: usize| {
            let segment = match state {
                0 => format!("mixed-{index:04}-0"),
                1 => format!("mixed-{index:04}-2"),
                _ => format!("ghost-{index}"),
            };
            NodeIdBuilder::new(&artifact).segment(&segment).build()
        };
        let mut edges = Vec::new();
        for from in 0..3 {
            for to in 0..3 {
                edges.push(hylla_model::Edge {
                    from: endpoint(0, from),
                    to: endpoint(1, to),
                    edge_family: hylla_model::EdgeFamily::DependsOn,
                    relation_kind: Some("imports".into()),
                    scope: scope.clone(),
                    algo_provenance: "projection-transfer-fixture".into(),
                    confidence: 1.0,
                    confidence_tier: hylla_model::ConfidenceTier::Extracted,
                    veracity: None,
                    span: None,
                    version: SnapshotWindow::open(Snapshot::new(1)),
                });
            }
        }
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: rows,
                edges,
            })
            .await
            .expect("seed mixed kinds across stream chunks");

        // A drained control makes a disconnected observer fail before the consumer assertion.
        let before = storage.reader_display_node_decode_count();
        let mut control = storage
            .display_nodes_with_context(scope.clone(), hylla_storage::ReadContext::default());
        let mut returned = 0;
        while let Some(row) = control.next().await {
            row.expect("display control row");
            returned += 1;
        }
        assert_eq!(returned, 404);
        assert_eq!(storage.reader_display_node_decode_count() - before, 404);
        assert_eq!(
            storage.clone().reader_display_node_decode_count(),
            storage.reader_display_node_decode_count()
        );

        let cases = [
            (Vec::new(), vec!["code.Function", "file.Source"], 3),
            (vec!["code.Function"], vec!["code.Function"], 3),
            (vec!["registry.SlotAnchor"], vec!["registry.SlotAnchor"], 3),
            (
                vec!["code.Function", "registry.SlotAnchor"],
                vec!["code.Function", "registry.SlotAnchor"],
                0,
            ),
        ];
        let mut transfers = Vec::new();
        for (allow, drawn_kinds, filtered_edges) in cases {
            for include_concept_groups in [false, true] {
                let before = storage.reader_display_node_decode_count();
                let view = api
                    .graph_view(GraphViewQuery {
                        scope: scope.clone(),
                        kinds: allow.iter().map(|kind| (*kind).to_owned()).collect(),
                        include_concept_groups,
                    })
                    .await
                    .expect("real SQLite consumer");
                let transferred = storage.reader_display_node_decode_count() - before;
                let expected_drawn = (drawn_kinds.len() * 101) as u64;
                assert_eq!(view.node_total, expected_drawn);
                assert_eq!(view.nodes.len() as u64, expected_drawn);
                assert!(
                    view.nodes
                        .iter()
                        .all(|row| drawn_kinds.contains(&row.kind.as_str()))
                );
                for kind in &drawn_kinds {
                    assert_eq!(
                        view.nodes.iter().filter(|row| row.kind == *kind).count(),
                        101
                    );
                }
                let expected_excluded: std::collections::BTreeMap<String, u64> = kinds
                    .iter()
                    .filter(|kind| !drawn_kinds.contains(kind))
                    .map(|kind| ((*kind).to_owned(), 101))
                    .collect();
                assert_eq!(view.excluded.nodes_by_kind, expected_excluded);
                assert_eq!(view.excluded.nodes, 404 - expected_drawn);
                assert_eq!(view.node_total + view.excluded.nodes, 404);
                assert_eq!(view.edge_total, 9);
                assert_eq!(
                    view.edges.len(),
                    9,
                    "legacy response retains undrawable edges"
                );
                assert_eq!(view.excluded.edges_dangling_filtered, filtered_edges);
                assert_eq!(
                    view.excluded.edges_dangling_unresolved, 5,
                    "unresolved wins over filtered"
                );
                assert!(!view.truncated);
                assert!(view.concept_groups.is_empty(), "fixture has no concepts");
                transfers.push((
                    allow.clone(),
                    include_concept_groups,
                    transferred,
                    expected_drawn,
                ));
            }
        }
        // All count and classification controls must succeed before the transfer guard.
        for (allow, concepts, transferred, expected_drawn) in transfers {
            assert_eq!(
                transferred, expected_drawn,
                "excluded display projections crossed SQLite into Rust: kinds={allow:?}, concepts={concepts}"
            );
        }
    }

    #[tokio::test]
    async fn graph_view_marks_a_node_with_a_contains_edge_as_having_children() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let parent = node(&artifact, "file.rs", "file.Source", "file.rs");
        let child = node(&artifact, "file.rs#fn", "code.function_item", "fn");
        let contains = hylla_model::Edge {
            from: parent.core.id.clone(),
            to: child.core.id.clone(),
            edge_family: hylla_model::EdgeFamily::Contains,
            relation_kind: None,
            scope: scope.clone(),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 1.0,
            confidence_tier: hylla_model::ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        };
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![parent.clone(), child.clone()],
                edges: vec![contains],
            })
            .await
            .expect("apply");

        let view = api
            .graph_view(GraphViewQuery {
                scope,
                kinds: Vec::new(),
                include_concept_groups: false,
            })
            .await
            .expect("graph_view");

        let parent_view = view
            .nodes
            .iter()
            .find(|n| n.id == parent.core.id)
            .expect("parent present");
        assert!(parent_view.has_children);
        let child_view = view
            .nodes
            .iter()
            .find(|n| n.id == child.core.id)
            .expect("child present");
        assert!(!child_view.has_children);
    }

    /// FE2A serde-shape lock: the SLIM graph-view projection drops each node's
    /// heavy body and each edge's provenance from the wire, and `enriched` is a
    /// boolean presence flag set IFF the source node carries enrichment. Locks
    /// the fork-A contract so a future full-`Node`/`Edge` re-flatten regresses
    /// here, not silently on the FE.
    #[tokio::test]
    async fn compact_graph_preserves_real_api_parallel_self_and_undrawable_edges() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let a = node(&artifact, "a", "code.Function", "a");
        let b = node(&artifact, "b", "code.Function", "b");
        let filtered = node(&artifact, "filtered", "code.ImportTarget", "filtered");
        let missing = NodeIdBuilder::new(&artifact).segment("missing").build();
        let edges = [
            (a.core.id.clone(), b.core.id.clone(), "calls"),
            (a.core.id.clone(), b.core.id.clone(), "imports"),
            (a.core.id.clone(), a.core.id.clone(), "calls"),
            (a.core.id.clone(), filtered.core.id.clone(), "calls"),
            (missing, a.core.id.clone(), "imports"),
        ]
        .into_iter()
        .map(|(from, to, verb)| hylla_model::Edge {
            from,
            to,
            edge_family: hylla_model::EdgeFamily::DependsOn,
            relation_kind: Some(verb.into()),
            scope: scope.clone(),
            algo_provenance: "compact-test@1".into(),
            confidence: 1.0,
            confidence_tier: hylla_model::ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        })
        .collect();
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a, b, filtered],
                edges,
            })
            .await
            .expect("real SQLite apply");
        let mut concept = node(
            &hylla_concept::handlers::corpus_concept_namespace(),
            "sense",
            "concept.Concept",
            "sense",
        );
        concept.core.scope = Scope::Corpus;
        concept.core.content = Some("Grounded sense".into());
        storage
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![concept.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("concept apply");
        let view = api
            .graph_view(GraphViewQuery {
                scope,
                kinds: Vec::new(),
                include_concept_groups: true,
            })
            .await
            .expect("real graph API");
        assert_eq!(view.node_total, 2);
        assert_eq!(view.edge_total, 5);
        assert_eq!(view.excluded.edges_dangling_filtered, 1);
        assert_eq!(view.excluded.edges_dangling_unresolved, 1);
        assert!(
            view.concept_groups
                .iter()
                .any(|group| group.concept_id == concept.core.id)
        );
        assert_compact_graph_equivalent(&view);
    }

    fn assert_compact_graph_equivalent(view: &GraphView) {
        let compact = serde_json::to_value(crate::compact_graph::CompactGraphView(view.clone()))
            .expect("compact wire");
        let mut decoded = compact.clone();
        let ids = compact["ids"].as_array().expect("identity table");
        let relations = compact["relations"].as_array().expect("relation table");
        decoded["nodes"] = compact["nodes"]
            .as_array()
            .expect("node tuples")
            .iter()
            .map(|row| {
                assert_eq!(row.as_array().expect("node tuple").len(), 5);
                serde_json::json!({"id": ids[row[0].as_u64().unwrap() as usize], "name": row[1],
                "kind": row[2], "has_children": row[3], "enriched": row[4]})
            })
            .collect();
        decoded["edges"] = compact["edges"].as_array().expect("edge tuples").iter().map(|row| {
            assert_eq!(row.as_array().expect("edge tuple").len(), 3);
            let relation = &relations[row[2].as_u64().unwrap() as usize];
            serde_json::json!({"from": ids[row[0].as_u64().unwrap() as usize],
                "to": ids[row[1].as_u64().unwrap() as usize], "edge_family": relation[0], "relation_kind": relation[1]})
        }).collect();
        decoded.as_object_mut().unwrap().remove("ids");
        decoded.as_object_mut().unwrap().remove("relations");
        assert_eq!(decoded, serde_json::to_value(view).expect("legacy wire"));
    }

    #[tokio::test]
    async fn graph_view_wire_shape_is_slim_and_enriched_tracks_presence() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let plain = node(&artifact, "file.rs", "file.Source", "file.rs");
        let mut enriched = node(&artifact, "file.rs#fn", "code.function_item", "fn");
        enriched.enrichment = Some(hylla_model::Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: "fn summary".to_string(),
        });
        let contains = hylla_model::Edge {
            from: plain.core.id.clone(),
            to: enriched.core.id.clone(),
            edge_family: hylla_model::EdgeFamily::Contains,
            relation_kind: None,
            scope: scope.clone(),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 1.0,
            confidence_tier: hylla_model::ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        };
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![plain.clone(), enriched.clone()],
                edges: vec![contains],
            })
            .await
            .expect("apply");

        let view = api
            .graph_view(GraphViewQuery {
                scope,
                kinds: Vec::new(),
                include_concept_groups: false,
            })
            .await
            .expect("graph_view");

        assert_compact_graph_equivalent(&view);
        let v = serde_json::to_value(&view).expect("serialize");

        // Node wire: exactly the slim key set — NO heavy body keys.
        let node0 = &v["nodes"][0];
        for absent in [
            "content",
            "scope",
            "locator",
            "version",
            "enrichment",
            "core",
            "node",
        ] {
            assert!(
                node0.get(absent).is_none(),
                "slim node must NOT carry `{absent}` key, got {node0}"
            );
        }
        for present in ["id", "name", "kind", "has_children", "enriched"] {
            assert!(
                node0.get(present).is_some(),
                "slim node must carry `{present}` key, got {node0}"
            );
        }

        // Edge wire: endpoints + family + relation_kind only — NO provenance.
        let edge0 = &v["edges"][0];
        for absent in [
            "scope",
            "algo_provenance",
            "confidence",
            "confidence_tier",
            "veracity",
            "version",
        ] {
            assert!(
                edge0.get(absent).is_none(),
                "slim edge must NOT carry `{absent}` key, got {edge0}"
            );
        }
        for present in ["from", "to", "edge_family", "relation_kind"] {
            assert!(
                edge0.get(present).is_some(),
                "slim edge must carry `{present}` key, got {edge0}"
            );
        }

        // `enriched` tracks enrichment presence exactly.
        let enriched_view = view
            .nodes
            .iter()
            .find(|n| n.id == enriched.core.id)
            .expect("enriched node present");
        assert!(enriched_view.enriched, "enriched:true iff enrichment set");
        let plain_view = view
            .nodes
            .iter()
            .find(|n| n.id == plain.core.id)
            .expect("plain node present");
        assert!(!plain_view.enriched, "unenriched node ⇒ enriched:false");
    }

    #[tokio::test]
    async fn search_finds_a_node_by_exact_name() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let target = node(&artifact, "probe.rs", "code.Function", "feapisearchprobe");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![target.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let page = api
            .search(SearchRequest {
                query: "feapisearchprobe".to_string(),
                scope: Some(scope),
                ..Default::default()
            })
            .await
            .expect("search");
        assert!(page.items.iter().any(|hit| hit.id == target.core.id));
    }

    /// Retraction SUPPRESSES BY RANK — it never removes: a `veracity 0.0` node
    /// stays in the page and merely scores last, so a caller can still resolve
    /// it. An absence assertion would pass on removal too, and removal is a
    /// DIFFERENT contract.
    ///
    /// Graded against the declared blend re-derived in the test
    /// (`score · g(veracity) · r(activation) + ucb`), not against a second
    /// `search_weighted` call: this leg already calls that helper, so such a
    /// comparison cannot fail. Shared-helper check on the FE leg alone — the
    /// MCP leg is locked by its own tests and is not reachable from this crate.
    #[tokio::test]
    async fn search_suppresses_a_retracted_node_by_rank_without_removing_it() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        // Identical FTS text ⇒ identical bm25 relevance; veracity is the only
        // differentiator either path can key on.
        let mut retracted = node(&artifact, "retracted.rs", "code.Function", "feveracityterm");
        retracted.core.veracity = Some(0.0);
        let clean = node(&artifact, "clean.rs", "code.Function", "feveracityterm");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![retracted.clone(), clean.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let query = || SearchRequest {
            query: "feveracityterm".to_string(),
            scope: Some(scope.clone()),
            ..Default::default()
        };
        let fe = api.search(query()).await.expect("fe search");

        // The divergence the blend closes: unweighted, the retracted node keeps
        // the clean node's score and can be served ahead of it.
        let plain = hylla_search::search(storage.as_ref(), query().into_keyword_query())
            .await
            .expect("plain search");
        let plain_retracted = plain
            .items
            .iter()
            .find(|hit| hit.id == retracted.core.id)
            .expect("retracted hit");
        let plain_clean = plain
            .items
            .iter()
            .find(|hit| hit.id == clean.core.id)
            .expect("clean hit");
        assert_eq!(
            plain_retracted.score, plain_clean.score,
            "unweighted search cannot distinguish a retracted node from a clean one"
        );

        // Reading the usage signal must never write it: an FE keystroke is not
        // an agent deliberately pulling context. Zero rows also pins the blend's
        // other two factors: usage_count 0 ⇒ decay at its floor, Σusage 0 ⇒ no
        // UCB bonus, leaving veracity the sole differentiator below.
        let acts = storage
            .activations(&[retracted.core.id.clone(), clean.core.id.clone()])
            .await
            .expect("activations read");
        assert!(
            acts.is_empty(),
            "FE search must not reinforce — recorded {} rows",
            acts.len()
        );

        assert!(
            fe.items.iter().any(|hit| hit.id == retracted.core.id),
            "a retracted node is rank-suppressed, never dropped from the page"
        );
        assert_eq!(fe.items.len(), 2);
        assert_eq!(
            fe.items[0].id, clean.core.id,
            "the clean node must outrank the retracted (veracity 0) one"
        );
        assert_eq!(fe.items[1].id, retracted.core.id);

        let w = &*SEARCH_BLEND_WEIGHTS;
        let (activation_weight, veracity_weight) =
            (w.activation_weight.get(), w.veracity_weight.get());
        let r = (1.0 - activation_weight) + activation_weight * w.decay_floor.get();
        // The adapter's relevance is expressed on the shared range BEFORE the
        // gate multiplies, so the expectation must normalise too.
        let blended = |base: f32, veracity: Option<f32>| {
            let g = match veracity {
                None => 1.0,
                Some(v) => (1.0 - veracity_weight) + veracity_weight * v as f64,
            };
            let normalised =
                hylla_search::normalize_relevance(base, w.relevance_half_saturation, w.base_scale);
            normalised as f64 * g * r
        };
        let expected_clean = blended(plain_clean.score, None);
        assert!(
            (fe.items[0].score as f64 - expected_clean).abs() <= expected_clean * 1e-6,
            "clean hit must carry the declared blend: {} vs {expected_clean}",
            fe.items[0].score
        );
        assert!(
            expected_clean > 0.0,
            "a corpus scoring zero throughout would make the ordering vacuous"
        );
        assert_eq!(
            fe.items[1].score,
            blended(plain_retracted.score, Some(0.0)) as f32,
            "veracity 0 gates the score to zero, not merely reorders"
        );
        assert_eq!(fe.items[1].score, 0.0);
    }

    /// A fixed historical read is FIXED: its activation recency is measured
    /// from the query's own upper bound, so an unrelated ingest advancing HEAD
    /// cannot re-rank yesterday's answer. Locked with a real seeded activation
    /// row — with none, any origin scores alike and the assertions are vacuous.
    #[tokio::test]
    async fn upper_bounded_search_decays_from_the_query_bound_not_live_head() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        // Committed-band stamps: an inequality (history) read is committed-only,
        // so a working-band fixture would return nothing and assert vacuously.
        let mut hot = node(&artifact, "hot.rs", "code.Function", "fedecayterm");
        hot.version = SnapshotWindow::open(Snapshot::committed(1).unwrap());
        let mut cold = node(&artifact, "cold.rs", "code.Function", "fedecayterm");
        cold.version = SnapshotWindow::open(Snapshot::committed(1).unwrap());
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![hot.clone(), cold.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");
        for _ in 0..3 {
            storage
                .record_activation(&[hot.core.id.clone()], Snapshot::committed(1).unwrap())
                .await
                .expect("record_activation");
        }

        let bound = Snapshot::committed(2).unwrap();
        let query = || SearchRequest {
            query: "fedecayterm".to_string(),
            scope: Some(scope.clone()),
            snapshot: Some(hylla_model::SnapshotPredicate::AtOrBefore(bound)),
            ..Default::default()
        };
        let ranked = |page: &Page<SearchHit>| {
            page.items
                .iter()
                .map(|hit| (hit.id.clone(), hit.score))
                .collect::<Vec<_>>()
        };

        let before = api.search(query()).await.expect("historical search");
        assert_eq!(before.items.len(), 2);

        // Edge-only advance: HEAD moves without disturbing the FTS corpus
        // statistics that decide the pre-blend relevance.
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges: vec![hylla_model::Edge {
                    from: hot.core.id.clone(),
                    to: cold.core.id.clone(),
                    edge_family: hylla_model::EdgeFamily::DependsOn,
                    relation_kind: Some("calls".into()),
                    scope: scope.clone(),
                    algo_provenance: "tree-sitter@0.1.0".into(),
                    confidence: 0.9,
                    confidence_tier: hylla_model::ConfidenceTier::Extracted,
                    veracity: None,
                    span: None,
                    version: SnapshotWindow::open(Snapshot::committed(9).unwrap()),
                }],
            })
            .await
            .expect("apply edge");
        let head = storage
            .graph_head(Some(scope.clone()))
            .await
            .expect("graph_head");
        assert_eq!(head.max_snapshot, Snapshot::committed(9).unwrap().value());

        let after = api.search(query()).await.expect("historical search");
        assert_eq!(
            ranked(&before),
            ranked(&after),
            "a fixed historical query must not re-rank when HEAD advances"
        );

        let at_bound = hylla_search::search_weighted(
            storage.as_ref(),
            query().into_keyword_query(),
            &api.weights,
            bound,
        )
        .await
        .expect("bound-origin search");
        assert_eq!(
            ranked(&after),
            ranked(&at_bound),
            "the decay origin must be the query's bound"
        );

        // Control: the origin is observable at all. Without this, an arbitrary
        // constant origin would satisfy every assertion above.
        let at_head = hylla_search::search_weighted(
            storage.as_ref(),
            query().into_keyword_query(),
            &api.weights,
            Snapshot::new(head.max_snapshot),
        )
        .await
        .expect("head-origin search");
        assert_ne!(
            ranked(&at_bound),
            ranked(&at_head),
            "fixture must make the two origins score differently"
        );
    }

    /// Every upper-bounded arm — `At`, `Before`, `AtOrBefore` — decays from the
    /// snapshot the CALLER pinned, at more than one pin. One arm at one literal
    /// bound leaves the other two free to fall through to HEAD, and a constant
    /// origin free to pass, both of which re-rank a fixed historical read.
    #[tokio::test]
    async fn every_upper_bounded_arm_decays_from_its_own_query_bound() {
        async fn case(make: fn(Snapshot) -> hylla_model::SnapshotPredicate, bound_at: i64) {
            let storage = store().await;
            let api = LiveFeApi::new(storage.clone());
            let artifact = artifact();
            let scope = Scope::Artifact(artifact.clone());
            // Committed band + open windows: the inequality arms read
            // committed-only and select on `version_start`.
            let mut hot = node(&artifact, "hot.rs", "code.Function", "fearmterm");
            hot.version = SnapshotWindow::open(Snapshot::committed(1).unwrap());
            let mut cold = node(&artifact, "cold.rs", "code.Function", "fearmterm");
            cold.version = SnapshotWindow::open(Snapshot::committed(1).unwrap());
            storage
                .apply(ChangeSet {
                    scope: scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![hot.clone(), cold.clone()],
                    edges: Vec::new(),
                })
                .await
                .expect("apply");
            for _ in 0..3 {
                storage
                    .record_activation(&[hot.core.id.clone()], Snapshot::committed(1).unwrap())
                    .await
                    .expect("record_activation");
            }
            // Edge-only advance past every bound: HEAD moves without disturbing
            // the FTS corpus statistics that decide pre-blend relevance.
            storage
                .apply(ChangeSet {
                    scope: scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes: Vec::new(),
                    edges: vec![hylla_model::Edge {
                        from: hot.core.id.clone(),
                        to: cold.core.id.clone(),
                        edge_family: hylla_model::EdgeFamily::DependsOn,
                        relation_kind: Some("calls".into()),
                        scope: scope.clone(),
                        algo_provenance: "tree-sitter@0.1.0".into(),
                        confidence: 0.9,
                        confidence_tier: hylla_model::ConfidenceTier::Extracted,
                        veracity: None,
                        span: None,
                        version: SnapshotWindow::open(Snapshot::committed(20).unwrap()),
                    }],
                })
                .await
                .expect("apply edge");
            let head = storage
                .graph_head(Some(scope.clone()))
                .await
                .expect("graph_head");

            let bound = Snapshot::committed(bound_at).unwrap();
            let pred = make(bound);
            let query = || SearchRequest {
                query: "fearmterm".to_string(),
                scope: Some(scope.clone()),
                snapshot: Some(pred),
                ..Default::default()
            };
            let ranked = |page: &Page<SearchHit>| {
                page.items
                    .iter()
                    .map(|hit| (hit.id.clone(), hit.score))
                    .collect::<Vec<_>>()
            };

            let fe = api.search(query()).await.expect("fe search");
            assert_eq!(fe.items.len(), 2, "{pred:?} must select both fixture rows");

            let at_bound = hylla_search::search_weighted(
                storage.as_ref(),
                query().into_keyword_query(),
                &api.weights,
                bound,
            )
            .await
            .expect("bound-origin search");
            assert_eq!(
                ranked(&fe),
                ranked(&at_bound),
                "{pred:?} must decay from its own bound"
            );

            // Control: the origin is observable at all. Without it a constant
            // origin would satisfy the equality above.
            let at_head = hylla_search::search_weighted(
                storage.as_ref(),
                query().into_keyword_query(),
                &api.weights,
                Snapshot::new(head.max_snapshot),
            )
            .await
            .expect("head-origin search");
            assert_ne!(
                ranked(&at_bound),
                ranked(&at_head),
                "fixture must separate bound from HEAD origin for {pred:?}"
            );
        }

        let arms: [fn(Snapshot) -> hylla_model::SnapshotPredicate; 3] = [
            hylla_model::SnapshotPredicate::At,
            hylla_model::SnapshotPredicate::Before,
            hylla_model::SnapshotPredicate::AtOrBefore,
        ];
        for bound_at in [2, 7] {
            for make in arms {
                case(make, bound_at).await;
            }
        }
    }

    /// The FE ranks on the HOST's resolved weights, not only the shipped
    /// defaults: with `veracity_weight = 0.0` declared, veracity is ignored
    /// here exactly as it is on the MCP leg over the same corpus.
    #[tokio::test]
    async fn search_honours_host_injected_blend_weights() {
        let storage = store().await;
        let operator = hylla_search::BlendWeights {
            veracity_weight: hylla_model::UnitWeight::new(0.0).unwrap(),
            ..*SEARCH_BLEND_WEIGHTS
        };
        let api = LiveFeApi::new(storage.clone()).with_blend_weights(operator);
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut retracted = node(&artifact, "retracted.rs", "code.Function", "feweightsterm");
        retracted.core.veracity = Some(0.0);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![retracted.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let page = api
            .search(SearchRequest {
                query: "feweightsterm".to_string(),
                scope: Some(scope),
                ..Default::default()
            })
            .await
            .expect("search");
        assert_eq!(page.items.len(), 1);
        assert_ne!(
            page.items[0].score, 0.0,
            "declared veracity_weight = 0.0 must be honoured, not overridden by the defaults"
        );
    }

    /// Parity with the MCP leg on the retraction gate: the FE surface must not
    /// serve a retracted node above a live one on the strength of the
    /// exploration bonus a never-served node draws. The host injects a large
    /// declared `ucb_c` so exploration dominates bm25 relevance — the regime
    /// where an ungated additive term inverts the order.
    #[tokio::test]
    async fn search_keeps_a_retracted_node_under_a_served_one_despite_exploration() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone()).with_blend_weights(hylla_search::BlendWeights {
            ucb_c: hylla_model::NonNegativeWeight::new(100.0).unwrap(),
            ..*SEARCH_BLEND_WEIGHTS
        });
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let mut retracted = node(&artifact, "retracted.rs", "code.Function", "feucbgateterm");
        retracted.core.veracity = Some(0.0);
        let live = node(&artifact, "live.rs", "code.Function", "feucbgateterm");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![retracted.clone(), live.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");
        storage
            .record_activation(&vec![live.core.id.clone(); 50], Snapshot::new(1))
            .await
            .expect("record_activation");

        let page = api
            .search(SearchRequest {
                query: "feucbgateterm".to_string(),
                scope: Some(scope),
                ..Default::default()
            })
            .await
            .expect("search");
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.items[0].id, live.core.id);
        assert_eq!(page.items[1].id, retracted.core.id);
        assert!(
            page.items[1].score < page.items[0].score,
            "retracted {} must score strictly under live {}",
            page.items[1].score,
            page.items[0].score
        );
    }

    /// The mark must reach the FE, not just the ranker. `/search` serialises
    /// `Page<SearchHit>` with no DTO in between; a DTO introduced later that
    /// omits the field drops the mark silently, which is how a surface loses it.
    #[tokio::test]
    async fn an_exploration_pick_reaches_the_api_and_its_json_carrying_the_mark() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        // The name must NOT equal the query, or every hit lands a tier above
        // `Blended` and exploration correctly has no claim on any of them.
        let nodes: Vec<_> = (0..12)
            .map(|i| {
                node(
                    &artifact,
                    &format!("fe{i}.rs"),
                    "code.Function",
                    &format!("feexploreterm item{i}"),
                )
            })
            .collect();
        let coldest = nodes[11].core.id.clone();
        let warm: Vec<_> = nodes[..11].iter().map(|n| n.core.id.clone()).collect();
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: nodes.clone(),
                edges: Vec::new(),
            })
            .await
            .expect("apply");
        for _ in 0..60 {
            storage
                .record_activation(&warm, Snapshot::new(1))
                .await
                .expect("record_activation");
        }

        let page = api
            .search(SearchRequest {
                query: "feexploreterm".to_string(),
                scope: Some(scope),
                ..Default::default()
            })
            .await
            .expect("search");
        let lifted: Vec<_> = page
            .items
            .iter()
            .filter(|hit| hit.explored == Some(true))
            .collect();
        assert_eq!(
            lifted.len(),
            1,
            "control: exactly one pick: {:?}",
            page.items
        );
        assert_eq!(lifted[0].id, coldest);

        let wire = serde_json::to_value(&page).expect("serialize the page the route returns");
        let marked: Vec<_> = wire["items"]
            .as_array()
            .expect("items")
            .iter()
            .filter(|hit| hit["explored"] == serde_json::json!(true))
            .collect();
        assert_eq!(
            marked.len(),
            1,
            "the mark must survive to JSON, where the FE reads it: {wire}"
        );
    }

    #[tokio::test]
    async fn node_detail_reports_incoming_and_outgoing_edges() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let a = node(&artifact, "a.rs", "code.Function", "a");
        let b = node(&artifact, "b.rs", "code.Function", "b");
        let calls = hylla_model::Edge {
            from: a.core.id.clone(),
            to: b.core.id.clone(),
            edge_family: hylla_model::EdgeFamily::DependsOn,
            relation_kind: Some("calls".into()),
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
                nodes: vec![a.clone(), b.clone()],
                edges: vec![calls],
            })
            .await
            .expect("apply");

        let detail = api
            .node_detail(scope.clone(), b.core.id.clone())
            .await
            .expect("node_detail");
        assert_eq!(detail.node.core.id, b.core.id);
        assert_eq!(detail.incoming.len(), 1);
        assert_eq!(detail.outgoing.len(), 0);

        let detail_a = api
            .node_detail(scope, a.core.id.clone())
            .await
            .expect("node_detail");
        assert_eq!(detail_a.outgoing.len(), 1);
        assert_eq!(detail_a.incoming.len(), 0);
    }

    #[tokio::test]
    async fn graph_stats_matches_hylla_search_analytics() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let a = node(&artifact, "a.rs", "code.Function", "a");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let stats = api.graph_stats(Some(scope)).await.expect("graph_stats");
        assert_eq!(stats.node_count, 1);
    }

    #[tokio::test]
    async fn graph_stats_real_sqlite_counts_pinned_scope_without_payload_or_edge_decode() {
        use hylla_model::{ConfidenceTier, EdgeFamily, SnapshotPredicate};
        use hylla_search::analytics::{GraphStats, graph_stats};
        use std::collections::BTreeMap;

        let storage = Arc::new(SqliteStorage::open_in_memory().await.expect("open"));
        Storage::ensure_schema(storage.as_ref())
            .await
            .expect("schema");
        let api = LiveFeApi::new(storage.clone());
        let target = artifact();
        let other = ArtifactRef::new("stats-other", "main").unwrap();
        let branch = ArtifactRef::new(target.artifact_id.as_str(), "stats-other").unwrap();
        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        let working = Snapshot::working(2, 1).unwrap();
        let scope = Scope::Artifact(target.clone());
        let make_node = |artifact: &ArtifactRef, index: usize, kind: &str, at: Snapshot| {
            let mut row = node(artifact, &format!("stats-{index}"), kind, "stats");
            row.version = SnapshotWindow::open(at);
            row.core.content = Some("nonempty stats payload\n".repeat(512).into());
            row
        };
        let make_edge = |from: &Node, to: &Node, family, relation: Option<&str>, tier, at| Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: family,
            relation_kind: relation.map(Into::into),
            scope: from.core.scope.clone(),
            algo_provenance: "stats-fixture@1".into(),
            confidence: 0.9,
            confidence_tier: tier,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(at),
        };
        let mut rows = Vec::new();
        for index in 0..300 {
            let kind = if index < 150 {
                "code.Function"
            } else if index < 250 {
                "registry.SlotAnchor"
            } else {
                "code.ImportTarget"
            };
            rows.push(make_node(&target, index, kind, c1));
        }
        let mut edges = Vec::new();
        for index in 0..300 {
            let (family, relation) = if index < 180 {
                (EdgeFamily::DependsOn, Some("calls"))
            } else if index < 270 {
                (EdgeFamily::Contains, None)
            } else {
                (EdgeFamily::DependsOn, Some("imports"))
            };
            let tier = if index % 10 < 5 {
                ConfidenceTier::Extracted
            } else if index % 10 < 8 {
                ConfidenceTier::Inferred
            } else {
                ConfidenceTier::Ambiguous
            };
            edges.push(make_edge(
                &rows[index],
                &rows[(index + 1) % 300],
                family,
                relation,
                tier,
                c1,
            ));
        }
        let predecessor = make_node(&target, 300, "history.Old", c1);
        let absent = make_node(&target, 999, "never.Stored", c1);
        // Stats count edge rows, not the view's endpoint join or kind exclusions.
        let historical_edge = make_edge(
            &predecessor,
            &absent,
            EdgeFamily::DependsOn,
            Some("dangling"),
            ConfidenceTier::Extracted,
            c1,
        );
        rows.push(predecessor);
        edges.push(historical_edge.clone());
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: rows,
                edges,
            })
            .await
            .expect("seed more than one stream chunk");
        for (artifact, count) in [(&other, 3), (&branch, 5)] {
            storage
                .apply(ChangeSet {
                    scope: Scope::Artifact(artifact.clone()),
                    evict_file_paths: Vec::new(),
                    nodes: (0..count)
                        .map(|i| make_node(artifact, i, "foreign.Kind", c1))
                        .collect(),
                    edges: vec![make_edge(
                        &make_node(artifact, 0, "foreign.Kind", c1),
                        &make_node(artifact, 1, "foreign.Kind", c1),
                        EdgeFamily::DefinesValueOf,
                        None,
                        ConfidenceTier::Inferred,
                        c1,
                    )],
                })
                .await
                .expect("seed independent scope");
        }
        let successor = make_node(&target, 300, "history.New", c2);
        let mut successor_edge = historical_edge;
        successor_edge.version = SnapshotWindow::open(c2);
        successor_edge.confidence_tier = ConfidenceTier::Ambiguous;
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![successor.clone()],
                edges: vec![successor_edge],
            })
            .await
            .expect("close predecessor node and edge windows");
        let overlay = make_node(&target, 301, "working.Only", working);
        let overlay_edge = make_edge(
            &overlay,
            &successor,
            EdgeFamily::DependsOn,
            Some("working"),
            ConfidenceTier::Inferred,
            working,
        );
        let mut replacement = successor.clone();
        replacement.core.kind = "history.Working".into();
        storage
            .advance_working_set(vec![
                WorkingSetOp::Advance(hylla_storage::WorkingAdvance {
                    node: replacement,
                    expected_snapshot: c2,
                    expected_region_hash: successor.core.content_fingerprint(),
                }),
                WorkingSetOp::Open(hylla_storage::WorkingOpen { node: overlay }),
                WorkingSetOp::EdgeOpen(hylla_storage::WorkingEdgeOpen { edge: overlay_edge }),
            ])
            .await
            .expect("open working-only node and edge");

        let expected = |new: bool, overlay: bool| {
            let mut stats = GraphStats {
                node_count: 301,
                edge_count: 301,
                nodes_by_kind: BTreeMap::from([
                    ("code.Function".into(), 150),
                    ("registry.SlotAnchor".into(), 100),
                    ("code.ImportTarget".into(), 50),
                    (if new { "history.New" } else { "history.Old" }.into(), 1),
                ]),
                edges_by_kind: BTreeMap::from([
                    ("calls".into(), 180),
                    ("contains".into(), 90),
                    ("imports".into(), 30),
                    ("dangling".into(), 1),
                ]),
                edges_by_confidence_tier: BTreeMap::from([
                    ("EXTRACTED".into(), if new { 150 } else { 151 }),
                    ("INFERRED".into(), 90),
                    ("AMBIGUOUS".into(), if new { 61 } else { 60 }),
                ]),
            };
            if overlay {
                stats.node_count += 1;
                stats.edge_count += 1;
                stats.nodes_by_kind.remove("history.New");
                stats.nodes_by_kind.insert("history.Working".into(), 1);
                stats.nodes_by_kind.insert("working.Only".into(), 1);
                stats.edges_by_kind.insert("working".into(), 1);
                *stats.edges_by_confidence_tier.get_mut("INFERRED").unwrap() += 1;
            }
            stats
        };

        // Accepted controls prove both observers see the incumbent full streams.
        let node_before = storage.reader_payload_row_count();
        let mut nodes = storage.nodes(NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::At(c1)),
            ..Default::default()
        });
        let mut node_count = 0;
        while let Some(row) = nodes.next().await {
            assert!(!row.expect("control node").core.content.unwrap().is_empty());
            node_count += 1;
        }
        assert_eq!(node_count, 301);
        assert_eq!(storage.reader_payload_row_count() - node_before, 301);
        let edge_before = storage.reader_edge_stream_decode_count();
        let mut edges = storage.edges(EdgeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::At(c1)),
            ..Default::default()
        });
        let mut edge_count = 0;
        while let Some(row) = edges.next().await {
            row.expect("control edge");
            edge_count += 1;
        }
        assert_eq!(edge_count, 301);
        assert_eq!(storage.reader_edge_stream_decode_count() - edge_before, 301);
        assert_eq!(
            storage.clone().reader_edge_stream_decode_count(),
            storage.reader_edge_stream_decode_count()
        );

        let before = (
            storage.reader_payload_row_count(),
            storage.reader_edge_stream_decode_count(),
        );
        let statements_before = storage.reader_stats_statement_count();
        for (at, new, overlay) in [(c1, false, false), (c2, true, false), (working, true, true)] {
            assert_eq!(
                graph_stats(
                    storage.as_ref(),
                    Some(scope.clone()),
                    SnapshotPredicate::At(at)
                )
                .await
                .expect("explicit pinned stats"),
                expected(new, overlay)
            );
        }
        assert_eq!(
            api.graph_stats(Some(scope))
                .await
                .expect("LiveFeApi HEAD stats"),
            expected(true, true)
        );
        for (artifact, count) in [(other, 3), (branch, 5)] {
            assert_eq!(
                api.graph_stats(Some(Scope::Artifact(artifact)))
                    .await
                    .expect("foreign scope stats"),
                GraphStats {
                    node_count: count,
                    edge_count: 1,
                    nodes_by_kind: BTreeMap::from([("foreign.Kind".into(), count)]),
                    edges_by_kind: BTreeMap::from([("defines_value_of".into(), 1)]),
                    edges_by_confidence_tier: BTreeMap::from([("INFERRED".into(), 1)])
                }
            );
        }
        let mut whole = expected(true, true);
        whole.node_count += 8;
        whole.nodes_by_kind.insert("foreign.Kind".into(), 8);
        whole.edge_count += 2;
        whole.edges_by_kind.insert("defines_value_of".into(), 2);
        *whole.edges_by_confidence_tier.get_mut("INFERRED").unwrap() += 2;
        assert_eq!(
            api.graph_stats(None).await.expect("whole store HEAD stats"),
            whole
        );
        assert_eq!(
            storage.reader_stats_statement_count() - statements_before,
            14,
            "seven aggregate calls issue exactly two statements each"
        );
        assert_eq!(
            (
                storage.reader_payload_row_count() - before.0,
                storage.reader_edge_stream_decode_count() - before.1
            ),
            (0, 0),
            "stats must neither hydrate node payloads nor decode full edge rows"
        );
    }

    #[tokio::test]
    async fn enrichment_coverage_is_zero_for_an_unenriched_scope() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let a = node(&artifact, "a.rs", "code.Function", "a");
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![a],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let coverage = api
            .enrichment_coverage(artifact)
            .await
            .expect("enrichment_coverage");
        assert_eq!(coverage.total_nodes, 1);
        assert_eq!(coverage.summarized_nodes, 0);
        assert_eq!(coverage.coverage_ratio, 0.0);
    }

    #[tokio::test]
    async fn enrichment_coverage_counts_open_scope_without_hydrating_payloads() {
        let storage = Arc::new(SqliteStorage::open_in_memory().await.expect("open"));
        Storage::ensure_schema(storage.as_ref())
            .await
            .expect("ensure_schema");
        let api = LiveFeApi::new(storage.clone());
        let target = artifact();
        let other_artifact = ArtifactRef::new("coverage-other", "main").unwrap();
        let other_branch = ArtifactRef::new(target.artifact_id.as_str(), "coverage-other").unwrap();
        let fixture_node = |artifact: &ArtifactRef, index: usize, summarized: bool| {
            let kind = match index % 3 {
                0 => "code.Function",
                1 => "registry.SlotAnchor",
                _ => "code.ImportTarget",
            };
            let mut row = node(artifact, &format!("coverage-{index}"), kind, "coverage");
            row.version = SnapshotWindow::open(Snapshot::committed(1).unwrap());
            row.core.content = Some("nonempty coverage payload\n".repeat(128).into());
            if summarized {
                row.enrichment = Some(hylla_model::Enrichment {
                    algo_provenance: "summarize@0.1.0".into(),
                    algo_version: "v1".into(),
                    review_due: false,
                    last_reviewed_at: None,
                    review_pass: 1,
                    status: hylla_model::EnrichmentStatus::Enriched,
                    summary: "nonempty summary\n".repeat(128),
                });
            }
            row
        };
        for (artifact, count, all_summarized) in [
            (&target, 300, false),
            (&other_artifact, 5, false),
            (&other_branch, 7, true),
        ] {
            let rows = (0..count)
                .map(|index| {
                    fixture_node(
                        artifact,
                        index,
                        all_summarized || (artifact == &target && index % 3 == 0),
                    )
                })
                .collect();
            storage
                .apply(ChangeSet {
                    scope: Scope::Artifact(artifact.clone()),
                    evict_file_paths: Vec::new(),
                    nodes: rows,
                    edges: Vec::new(),
                })
                .await
                .expect("seed independent artifact/branch scope");
        }

        // A closed enriched predecessor must not inflate either HEAD count.
        let mut replacement = fixture_node(&target, 0, false);
        replacement.version = SnapshotWindow::open(Snapshot::committed(2).unwrap());
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(target.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![replacement],
                edges: Vec::new(),
            })
            .await
            .expect("close enriched predecessor with a plain successor");
        for (index, summarized) in [(300, true), (301, false)] {
            let mut row = fixture_node(&target, index, summarized);
            row.version = SnapshotWindow::open(Snapshot::working(2, 1).unwrap());
            storage
                .advance_working_set(vec![WorkingSetOp::Open(hylla_storage::WorkingOpen {
                    node: row,
                })])
                .await
                .expect("open working-only node");
        }

        let before = storage.reader_payload_row_count();
        let statements_before = storage.reader_node_count_statement_count();
        // These expectations come from the fixture, not another storage query.
        for (artifact, total, summarized) in [
            (target, 302, 100),
            (other_artifact, 5, 0),
            (other_branch, 7, 7),
        ] {
            let coverage = api
                .enrichment_coverage(artifact)
                .await
                .expect("coverage over real SQLite");
            assert_eq!(coverage.total_nodes, total);
            assert_eq!(coverage.summarized_nodes, summarized);
            assert_eq!(coverage.coverage_ratio, summarized as f32 / total as f32);
        }
        assert_eq!(
            storage.reader_payload_row_count(),
            before,
            "coverage must not hydrate node content or enrichment payloads"
        );
        assert_eq!(
            storage.reader_node_count_statement_count() - statements_before,
            3,
            "each coverage request submits exactly one real aggregate statement"
        );
    }

    #[tokio::test]
    async fn enrichment_coverage_preserves_typed_read_cancellation() {
        let storage = Arc::new(SqliteStorage::open_in_memory().await.expect("open"));
        Storage::ensure_schema(storage.as_ref())
            .await
            .expect("ensure_schema");
        let api = LiveFeApi::new(storage.clone());
        let context = hylla_storage::ReadContext::default();
        context.cancel();
        let before = storage.reader_node_count_statement_count();
        let error = api
            .enrichment_coverage_with_context(artifact(), context)
            .await
            .expect_err("cancelled coverage cannot report an empty success");
        assert!(matches!(
            error,
            FeError::Storage(StorageError::Backend(ref source))
                if matches!(
                    source.downcast_ref::<hylla_storage_sqlite::SqliteError>(),
                    Some(hylla_storage_sqlite::SqliteError::ReadCancelled)
                )
        ));
        assert_eq!(storage.reader_node_count_statement_count(), before);
    }

    #[tokio::test]
    async fn enrichment_coverage_on_an_empty_scope_never_divides_by_zero() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let coverage = api
            .enrichment_coverage(artifact())
            .await
            .expect("enrichment_coverage");
        assert_eq!(coverage.total_nodes, 0);
        assert_eq!(coverage.coverage_ratio, 0.0);
    }

    #[tokio::test]
    async fn ingest_start_walks_and_parses_a_real_small_rust_fixture() {
        let storage = embedding_store().await;
        let api = embedding_api(storage.clone()).await;

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(
            dir.path().join("lib.rs"),
            "fn foo() -> i32 {\n    1\n}\n\nfn bar() -> i32 {\n    2\n}\n",
        )
        .expect("write fixture");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");

        let artifact = ArtifactRef::new("github.com/hylla-io/ingest-fixture", "main").unwrap();
        let summary = api
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                repo,
                artifact: artifact.clone(),
                version: "0.0.1".into(),
            })
            .await
            .expect("ingest_start returns the terminal summary synchronously");
        assert_eq!(summary.files_ingested, 1);
        assert!(summary.nodes_written > 0);

        // DL-18: the snapshot is auto-derived at the COMMITTED band (never the
        // caller's raw `version`), so the artifact head + every node row land on
        // the committed(1) boundary (`% SCALE == 0`), not a sub-`SCALE` band-0
        // value a later GDD edit / reconcile sweep would destroy.
        assert_eq!(
            storage
                .get_artifact(&artifact)
                .await
                .unwrap()
                .latest_version,
            Snapshot::committed(1).unwrap(),
            "first ingest lands committed band 1"
        );
        let mut node_stream = storage.nodes(NodeQuery {
            scope: Some(Scope::Artifact(artifact.clone())),
            ..Default::default()
        });
        let mut saw_node = false;
        while let Some(node) = node_stream.next().await {
            saw_node = true;
            let vs = node.unwrap().version.version_start.value();
            assert!(
                Snapshot::new(vs).is_committed(),
                "node {vs} on a committed boundary"
            );
            assert_eq!(vs, Snapshot::committed(1).unwrap().value());
        }
        assert!(saw_node, "ingest wrote nodes");

        let stats = api
            .graph_stats(Some(Scope::Artifact(artifact)))
            .await
            .expect("graph_stats");
        assert!(stats.nodes_by_kind.contains_key("code.function_item"));
    }

    /// Records whether the host's settings lock was held at the moment ingest
    /// wrote its prompt-set row, then writes it through the real port.
    struct LockWitness {
        inner: Arc<SettingsPromptGate>,
        lock: Arc<tokio::sync::Mutex<()>>,
        held_at_record: Arc<std::sync::Mutex<Option<bool>>>,
    }

    #[async_trait]
    impl PromptProfileGate for LockWitness {
        async fn ingest_declaration(
            &self,
            artifact_type: &str,
            prompt_set: &str,
        ) -> Result<IngestDeclared, FeError> {
            self.inner
                .ingest_declaration(artifact_type, prompt_set)
                .await
        }
        async fn record_prompt_set(
            &self,
            artifact: &ArtifactRef,
            set: &str,
        ) -> Result<(), FeError> {
            let held = self.lock.try_lock().is_err();
            *self.held_at_record.lock().expect("witness") = Some(held);
            self.inner.record_prompt_set(artifact, set).await
        }
        async fn ingest_choices(&self) -> Result<crate::dto::IngestChoices, FeError> {
            self.inner.ingest_choices().await
        }
        async fn set_type_default(&self, kind: &str, set: Option<&str>) -> Result<(), FeError> {
            self.inner.set_type_default(kind, set).await
        }
    }

    /// The settings rows an ingest records share ONE connection with every
    /// other settings writer, so they must be written under the host's lock.
    #[tokio::test]
    async fn ingest_records_its_settings_rows_under_the_settings_lock() {
        let lock = Arc::new(tokio::sync::Mutex::new(()));
        let held_at_record = Arc::new(std::sync::Mutex::new(None));
        let api = embedding_api(embedding_store().await)
            .await
            .with_prompt_profile_gate(Arc::new(LockWitness {
                inner: real_declaration().await,
                lock: Arc::clone(&lock),
                held_at_record: Arc::clone(&held_at_record),
            }))
            .with_settings_write_lock(Arc::clone(&lock));

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 {\n    1\n}\n")
            .expect("write fixture");
        api.ingest_start(IngestRequest {
            artifact_type: "code".into(),
            prompt_profile: "default".into(),
            ignore: Vec::new(),
            repo: Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8"),
            artifact: ArtifactRef::new("hylla-fixture/lock-witness", "main").unwrap(),
            version: "0.0.1".into(),
        })
        .await
        .expect("ingest");

        assert_eq!(
            *held_at_record.lock().expect("witness"),
            Some(true),
            "the prompt-set row was written without the settings lock"
        );
        assert!(lock.try_lock().is_ok(), "ingest released the settings lock");
    }

    /// The mapper's final arm is a CATCH-ALL onto `StorageError::Backend`, so a
    /// missing embedding declaration compiles clean while being reclassified as a
    /// storage failure. Locks the explicit arm: same variant, same count, and NOT
    /// the backend arm.
    #[test]
    fn missing_embedding_declaration_maps_to_its_own_fe_variant_not_storage_backend() {
        let error: IngestError<CodeOnlyDocLoadError> =
            IngestError::MissingEmbeddingDeclaration { eligible_nodes: 7 };
        let mapped = map_code_ingest_error(error);
        match mapped {
            FeError::MissingEmbeddingDeclaration { eligible_nodes } => {
                assert_eq!(eligible_nodes, 7, "count survives the mapping");
            }
            other => panic!("expected FeError::MissingEmbeddingDeclaration, got {other:?}"),
        }
    }

    /// A concept with no grounded summary is bad stored data: the graph view's concept overlay
    /// refuses with a server fault, and its body names the concept so the page can say which.
    #[tokio::test]
    async fn graph_view_names_a_concept_with_no_grounded_summary() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut concept = node(
            &hylla_concept::handlers::corpus_concept_namespace(),
            "ungrounded",
            "concept.Concept",
            "ungrounded",
        );
        concept.core.scope = Scope::Corpus;
        storage
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![concept.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let error = api
            .graph_view(GraphViewQuery {
                scope,
                kinds: Vec::new(),
                include_concept_groups: true,
            })
            .await
            .expect_err("a concept with no grounded summary refuses the overlay");
        let response = error.into_response();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let json: serde_json::Value = serde_json::from_slice(&body).expect("json envelope");
        assert_eq!(
            json["error"],
            serde_json::json!(format!(
                "concept `{}` has no grounded summary",
                concept.core.id
            )),
            "{json}"
        );
    }

    /// Drives the REAL `IntoResponse` conversion: the status is the only
    /// wire-visible signal a client can branch on, and the impl's bare
    /// catch-all would silently class this caller omission as a `500`.
    /// Deleting the explicit arm turns this red.
    #[tokio::test]
    async fn missing_embedding_declaration_responds_400_not_500() {
        let response = FeError::MissingEmbeddingDeclaration { eligible_nodes: 3 }.into_response();
        assert_eq!(
            response.status(),
            StatusCode::BAD_REQUEST,
            "a missing caller declaration is invalid input, never a server fault"
        );

        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let json: serde_json::Value = serde_json::from_slice(&body).expect("json envelope");
        let message = json["error"].as_str().expect("error string");
        assert!(
            message.contains("content-embedding declaration"),
            "body names the missing declaration, got {message}"
        );
    }

    const ABSENT_SERVER: &str = "hylla-fe-api-absent-language-server";
    const INSTALL_HINT: &str = "cargo install hylla-fe-api-absent-language-server";

    /// The language-server port every host wires, over its own settings.db:
    /// the shipped unit rules, every shipped language declared as needing no
    /// server and forming no container, and no server declared, so an ingest
    /// here launches none. A test declares more on the db it gets back.
    async fn declared_languages() -> hylla_settings::SettingsDb {
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("open settings");
        settings
            .seed_default_unit_rules()
            .await
            .expect("seed unit rules");
        for language in hylla_settings::shipped_language_requirements()
            .expect("shipped seed")
            .keys()
        {
            settings
                .unit_language_set_requires_server(language, false)
                .await
                .expect("needs no server");
            settings
                .unit_language_set_container(language, None)
                .await
                .expect("forms no container");
        }
        settings
    }

    /// An FE api whose skip list is `row` in its settings.db.
    async fn api_with_skip_row(storage: Arc<dyn Storage>, row: serde_json::Value) -> LiveFeApi {
        let settings = declared_languages().await;
        settings
            .setting_set(hylla_config::SKIP_LIST_ROW, &row)
            .await
            .expect("write the skip-list row");
        embedding_api(storage)
            .await
            .with_language_server_source(Arc::new(settings))
    }

    /// A VALID row is applied, not only read: the declared directory drops out
    /// of the walk and the summary names the file and the layer that skipped it.
    #[cfg(feature = "work-board")]
    #[tokio::test]
    async fn ingest_start_applies_a_valid_settings_skip_row() {
        let storage = embedding_store().await;
        let api = api_with_skip_row(storage, serde_json::json!({"dirs": ["generated"]})).await;

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 {\n    1\n}\n")
            .expect("write fixture");
        std::fs::create_dir(dir.path().join("generated")).expect("generated dir");
        std::fs::write(
            dir.path().join("generated/out.rs"),
            "fn bar() -> i32 {\n    2\n}\n",
        )
        .expect("write generated fixture");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");

        let summary = api
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                repo,
                artifact: ArtifactRef::new("github.com/hylla-io/fe-skip-row", "main").unwrap(),
                version: "0.0.1".into(),
            })
            .await
            .expect("a valid skip row ingests");
        assert_eq!(summary.files_ingested, 1, "{:?}", summary.not_read);
        let declared = summary.skip_list.declared.expect("the applied list");
        assert_eq!(declared.dirs.literals, vec!["generated"]);
        assert_eq!(declared.dirs.provenance, "settings:ingest.skip");
        let skipped: Vec<_> = summary
            .not_read
            .groups
            .iter()
            .filter(|g| g.reason == hylla_ingest::NotReadReason::SkipList)
            .flat_map(|g| g.files.iter().map(|f| f.as_str()))
            .collect();
        assert_eq!(skipped, ["generated/out.rs"]);
    }

    /// A malformed row is the OPERATOR's to fix, and the message names the key:
    /// a 500 sends them to file a bug about their own declaration.
    #[cfg(feature = "work-board")]
    #[tokio::test]
    async fn a_malformed_skip_row_answers_400_before_the_walk() {
        let storage = embedding_store().await;
        let api = api_with_skip_row(storage, serde_json::json!({"dirs": ["a/b"]})).await;

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 {\n    1\n}\n")
            .expect("write fixture");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");

        let error = api
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                repo,
                artifact: ArtifactRef::new("github.com/hylla-io/fe-bad-skip-row", "main").unwrap(),
                version: "0.0.1".into(),
            })
            .await
            .expect_err("a separator in a dir name never matches");
        assert!(
            matches!(&error, FeError::SkipListDeclaration(_)),
            "expected FeError::SkipListDeclaration, got {error:?}"
        );
        assert!(
            error.to_string().contains("ingest.skip.dirs"),
            "the refusal names the key, got {error}"
        );
        assert_eq!(error.into_response().status(), StatusCode::BAD_REQUEST);
    }

    /// settings.db's declared root markers reach the desktop and devserver
    /// ingest declaration.
    #[cfg(feature = "work-board")]
    #[tokio::test]
    async fn settings_root_markers_reach_the_ingest_declaration() {
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("open settings");
        settings
            .seed_default_lsp_servers()
            .await
            .expect("seed servers");
        let declared = LanguageServerSource::language_servers(&settings)
            .await
            .expect("read");
        assert_eq!(
            declared.root_markers("rust"),
            ["Cargo.toml".to_owned(), "rust-project.json".to_owned()]
        );
        assert!(declared.root_markers("python").is_empty());
    }

    /// Rust's declared server is a command this machine does not have.
    async fn absent_rust_server() -> Arc<dyn LanguageServerSource> {
        let settings = declared_languages().await;
        let candidate = hylla_settings::LspCandidate {
            install_hint: Some(INSTALL_HINT.to_owned()),
            ..hylla_settings::LspCandidate::new(ABSENT_SERVER, vec![])
        };
        settings
            .lsp_declare(
                &hylla_settings::LspDeclaration::new("rust", vec![candidate], None)
                    .expect("a usable declaration"),
            )
            .await
            .expect("declare rust's server");
        Arc::new(settings)
    }

    /// The desktop and devserver ingest refuses code whose declared server
    /// cannot run with the typed FE error, before any write, and the HTTP wire
    /// carries it as a 400 whose body holds the install hint as text and data.
    #[tokio::test]
    async fn ingest_with_missing_server_is_a_typed_fe_error_with_install_hint() {
        let storage = embedding_store().await;
        let api = embedding_api(storage.clone())
            .await
            .with_language_server_source(absent_rust_server().await);
        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 {\n    1\n}\n")
            .expect("write fixture");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");

        let error = api
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                repo,
                artifact: ArtifactRef::new("github.com/hylla-io/no-server", "main").unwrap(),
                version: "0.0.1".into(),
            })
            .await
            .expect_err("ingest with rust's server absent must refuse");
        let FeError::LanguageServerMissing(missing) = &error else {
            panic!("expected FeError::LanguageServerMissing, got {error:?}");
        };
        assert_eq!(missing.language, "rust");
        assert_eq!(missing.expected[0].command, ABSENT_SERVER);
        assert_eq!(
            missing.expected[0].install_hint.as_deref(),
            Some(INSTALL_HINT)
        );
        // The desktop IPC flattens to Display, so the hint must live there too.
        assert!(error.to_string().contains(INSTALL_HINT), "{error}");
        assert!(
            storage.list_artifacts().await.expect("list").is_empty(),
            "a refused ingest wrote an artifact"
        );

        let response = error.into_response();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let json: serde_json::Value = serde_json::from_slice(&body).expect("json envelope");
        assert!(
            json["error"]
                .as_str()
                .is_some_and(|m| m.contains(INSTALL_HINT)),
            "{json}"
        );
        let refusal = &json["language_server_missing"];
        assert_eq!(refusal["language"], "rust", "{json}");
        assert_eq!(
            refusal["expected"][0]["install_hint"], INSTALL_HINT,
            "{json}"
        );
    }

    /// A body-only assertion passes under a 500 too, so the STATUS is the
    /// assertion that matters: an operator reading 500 files a bug instead of
    /// running the remedy the same response hands them.
    #[tokio::test]
    async fn wedged_ingest_checkpoint_is_a_conflict_carrying_its_remedy() {
        let artifact = ArtifactRef::new("github.com/hylla-io/wedged", "main").unwrap();
        let response = FeError::Storage(StorageError::IngestPayloadVersionUnsupported {
            artifact: artifact.clone(),
            candidate: 3 * hylla_model::Snapshot::SCALE,
            found: 9,
            expected: 1,
        })
        .into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let json: serde_json::Value = serde_json::from_slice(&body).expect("json envelope");
        let message = json["error"].as_str().expect("error string");
        assert!(
            message.contains(&hylla_storage::error::abandon_ingest_remedy(
                &artifact,
                3 * hylla_model::Snapshot::SCALE
            )),
            "body carries the pasteable remedy, got {message}"
        );
    }

    /// An open GDD edit session refuses the desktop and devserver ingest with
    /// the pipeline's own typed object, answered as a 409 whose body carries it
    /// as data, and the edit stays open (DL-234).
    #[tokio::test]
    async fn ingest_over_an_open_edit_session_is_a_conflict_carrying_the_session() {
        let storage = embedding_store().await;
        let api = embedding_api(storage.clone()).await;
        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("README.md"), "# Notes\n\nIntro.\n").expect("write");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        let artifact = ArtifactRef::new("github.com/hylla-io/fe-edit-session", "main").unwrap();
        let request = |version: &str| IngestRequest {
            artifact_type: "code".into(),
            prompt_profile: "default".into(),
            ignore: Vec::new(),
            repo: repo.clone(),
            artifact: artifact.clone(),
            version: version.into(),
        };
        api.ingest_start(request("0.0.1"))
            .await
            .expect("first ingest");

        let original = storage
            .nodes(NodeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                ..Default::default()
            })
            .map(|row| row.expect("node row"))
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .find(|n| n.core.locator.is_some())
            .expect("a located node to edit");
        let mut edited = original.clone();
        edited.core.content = Some("EDITED".into());
        storage
            .advance_working(WorkingAdvance {
                node: edited,
                expected_snapshot: original.version.version_start,
                expected_region_hash: original.core.locator.clone().unwrap().region_hash,
            })
            .await
            .expect("open an edit session");

        let error = api
            .ingest_start(request("0.0.2"))
            .await
            .expect_err("an open edit session must refuse the ingest");
        let FeError::EditSessionOpen(refusal) = &error else {
            panic!("expected FeError::EditSessionOpen, got {error:?}");
        };
        assert_eq!(
            refusal,
            &hylla_ingest::EditSessionOpen {
                artifact: artifact.clone(),
                band: 1,
                row_count: 2,
            }
        );
        let data = serde_json::to_value(refusal).expect("serializes");

        let response = error.into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let json: serde_json::Value = serde_json::from_slice(&body).expect("json envelope");
        assert_eq!(json["edit_session_open"], data, "{json}");
        assert!(
            json["error"]
                .as_str()
                .is_some_and(|m| m.contains("has unsaved edits")),
            "{json}"
        );

        let head = storage
            .get_node(&Scope::Artifact(artifact), &original.core.id)
            .await
            .expect("the edited row is open");
        assert_eq!(head.core.content.as_deref(), Some("EDITED"));
    }

    /// A text-route, missing-size or split refusal is fixed by the caller —
    /// the file, the ignore list or a declared size — so each maps to its own
    /// variant and answers 400, and the missing-size refusal carries its file
    /// list as data beside the message.
    #[tokio::test]
    async fn text_route_and_split_refusals_are_the_callers_to_fix() {
        let over = || hylla_ingest::ClusterOverSize {
            at_byte: 3,
            chars: 5,
            limit: 4,
        };
        let unit = NodeIdBuilder::new(&ArtifactRef::new("github.com/me/split", "main").unwrap())
            .segment("a.rs")
            .build();
        let cases: [(&str, IngestError<CodeOnlyDocLoadError>); 3] = [
            (
                "text route",
                IngestError::TextRoute(hylla_ingest::TextRouteRefusal {
                    failures: vec![hylla_ingest::builder::plain::TextRouteError::NotJsonLine {
                        path: "rows.jsonl".into(),
                        line: 2,
                        reason: "EOF".into(),
                    }],
                }),
            ),
            (
                "no split size",
                IngestError::PlainTextNeedsSplitSize(hylla_ingest::PlainTextNeedsSplitSize {
                    files: vec!["notes.txt".into()],
                }),
            ),
            (
                "split",
                IngestError::Split(hylla_ingest::SplitError::ClusterOverSize {
                    unit,
                    source: over(),
                }),
            ),
        ];
        for (case, ingest_error) in cases {
            let error = map_code_ingest_error(ingest_error);
            assert!(
                matches!(
                    (case, &error),
                    ("text route", FeError::TextRoute(_))
                        | ("no split size", FeError::PlainTextNeedsSplitSize(_))
                        | ("split", FeError::Split(_))
                ),
                "{case}: mapped to {error:?}"
            );
            let body = error.wire_body();
            assert_eq!(
                error.into_response().status(),
                StatusCode::BAD_REQUEST,
                "{case}"
            );
            if case == "no split size" {
                assert_eq!(
                    body["plain_text_needs_split_size"]["files"],
                    serde_json::json!(["notes.txt"]),
                    "{body}"
                );
            }
        }
    }

    /// The app's form has its own "Leave files out" box taking one pattern per
    /// line, so a CLI `--ignore '<p>'` line pasted there is a wrong pattern:
    /// the form's refusals name the patterns and carry no paste line, while
    /// the error's own text (CLI and MCP) keeps it.
    #[test]
    fn form_refusals_name_patterns_and_carry_no_paste_line() {
        let unparseable = hylla_ingest::Unparseable::from_files(&["src/solver.jl".into()], &[])
            .expect("one unparseable file");
        let unsupported = hylla_ingest::UnsupportedLanguage {
            languages: vec![hylla_ingest::UnsupportedLanguageFiles {
                language: "c".into(),
                formats: vec!["c".into()],
                files: vec!["src/vec.c".into()],
            }],
            supported: vec!["rust".into()],
        };
        let unserved = hylla_ingest::UnservedLayout {
            language: "rust".into(),
            files: vec!["loose/lib.rs".into()],
            root_markers: vec!["Cargo.toml".into()],
            committed_tree_only: false,
        };
        let refused = hylla_ingest::Refused::of(
            Some(unparseable.clone()),
            Some(unsupported.clone()),
            vec![unserved],
        )
        .expect("three refusals");
        let cases = [
            (
                "unparseable",
                FeError::Unparseable(unparseable),
                vec!["`*.jl`"],
            ),
            (
                "unsupported language",
                FeError::UnsupportedLanguage(unsupported),
                vec!["`*.c`"],
            ),
            (
                "refused",
                FeError::Refused(Box::new(refused)),
                vec!["`*.jl`", "`*.c`", "`loose/lib.rs`"],
            ),
        ];
        for (case, error, patterns) in cases {
            assert!(
                error.to_string().contains("Ready to paste: --ignore"),
                "{case}: the CLI and MCP text keeps its paste line: {error}"
            );
            let message = error.wire_body()["error"]
                .as_str()
                .expect("error is text")
                .to_owned();
            assert!(
                !message.contains("Ready to paste") && !message.contains("--ignore"),
                "{case}: the form's refusal carries a CLI paste line: {message}"
            );
            for pattern in patterns {
                assert!(
                    message.contains(pattern),
                    "{case}: the form's refusal does not name {pattern}: {message}"
                );
            }
        }
    }

    /// Every OTHER variant keeps the status it had before the explicit
    /// `MissingEmbeddingDeclaration` arm: one added arm must not reclassify a
    /// neighbour by widening the match.
    #[test]
    fn adding_the_bad_request_arm_leaves_every_other_status_unchanged() {
        let artifact = ArtifactRef::new("github.com/hylla-io/status", "main").unwrap();
        let node_id = NodeIdBuilder::new(&artifact).segment("f").build();
        let cases: Vec<(FeError, StatusCode)> = vec![
            (
                FeError::Storage(StorageError::ArtifactNotFound(artifact.clone())),
                StatusCode::NOT_FOUND,
            ),
            (
                FeError::Storage(StorageError::NodeNotFound {
                    scope: Scope::Artifact(artifact),
                    id: node_id,
                }),
                StatusCode::NOT_FOUND,
            ),
            (
                FeError::IngestRunNotFound("r".into()),
                StatusCode::NOT_FOUND,
            ),
            (
                FeError::InvalidInput(ArtifactRef::new("", "main").expect_err("empty id")),
                StatusCode::BAD_REQUEST,
            ),
            (
                FeError::NonCommittedSnapshot {
                    attempted: 1,
                    scale: hylla_model::Snapshot::SCALE,
                },
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
            (
                FeError::NonCommittedMeta {
                    current: 1,
                    scale: hylla_model::Snapshot::SCALE,
                },
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
        ];
        for (error, want) in cases {
            let label = error.to_string();
            assert_eq!(error.into_response().status(), want, "status for {label}");
        }
    }

    /// Drives the REAL `code_only_pipeline` leg over a fixture carrying
    /// embeddable content: the typed refusal must reach the FE caller intact
    /// instead of arriving as an opaque storage-backend error.
    #[tokio::test]
    async fn ingest_start_surfaces_the_typed_missing_embedding_declaration() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone())
            .with_language_server_source(Arc::new(declared_languages().await))
            .with_prompt_profile_gate(real_declaration().await);

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(
            dir.path().join("lib.rs"),
            "/// Doc.\nfn foo() -> i32 {\n    1\n}\n",
        )
        .expect("write fixture");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");

        let error = api
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                repo,
                artifact: ArtifactRef::new("github.com/hylla-io/embed-decl-fixture", "main")
                    .unwrap(),
                version: "0.0.1".into(),
            })
            .await
            .expect_err("eligible content without an embedding declaration is refused");
        match error {
            FeError::MissingEmbeddingDeclaration { eligible_nodes } => {
                assert!(
                    eligible_nodes > 0,
                    "real eligible count, got {eligible_nodes}"
                );
            }
            other => panic!("expected FeError::MissingEmbeddingDeclaration, got {other:?}"),
        }
    }

    /// THE THIRD INGEST HOST runs the same profile rule the MCP tool and the CLI
    /// command run: a declared prompt set that cannot serve the walk refuses
    /// BEFORE a node is published.
    ///
    /// The control is a second artifact through the SAME api declaring a set
    /// that holds every body, which must ingest — without it a gate that
    /// refused everything would look identical to one that read the bodies.
    #[cfg(feature = "work-board")]
    #[tokio::test]
    async fn a_pinned_profile_that_cannot_serve_refuses_before_any_node_is_published() {
        let storage = embedding_store().await;
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("open settings");
        settings
            .seed_default_artifact_types()
            .await
            .expect("seed types");
        let api = embedding_api(storage.clone())
            .await
            .with_prompt_profile_gate(Arc::new(SettingsPromptGate::new(settings.clone())));

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 {\n    1\n}\n")
            .expect("write fixture");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");

        // DECLARED but EMPTY: the profile exists and serves the type, so the
        // refusal is about the bodies it holds rather than about the name.
        let code = hylla_settings::ProfileName::parse("code").expect("type");
        let group = hylla_settings::ProfileName::parse("math-books").expect("usable name");
        settings.group_create(&group).await.expect("create profile");
        settings
            .prompt_group_types_set(&group, std::slice::from_ref(&code))
            .await
            .expect("serve code");
        let full = hylla_settings::ProfileName::parse("full").expect("usable name");
        settings.group_create(&full).await.expect("create profile");
        for (node_type, action) in hylla_prompt::Taxonomy::shipped()
            .expect("taxonomy")
            .required_coordinates()
        {
            settings
                .prompt_upsert(&[], &full, &node_type, &action, "body")
                .await
                .expect("seed body");
        }
        settings
            .prompt_group_types_set(&full, std::slice::from_ref(&code))
            .await
            .expect("serve code");
        let pinned = ArtifactRef::new("github.com/hylla-io/fe-pinned", "main").unwrap();

        let error = api
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "math-books".into(),
                ignore: Vec::new(),
                repo: repo.clone(),
                artifact: pinned.clone(),
                version: "0.0.1".into(),
            })
            .await
            .expect_err("a profile holding no body cannot serve an ingest");
        assert!(
            matches!(&error, FeError::PromptProfile(_)),
            "expected FeError::PromptProfile, got {error:?}"
        );
        assert!(
            error.to_string().contains("math-books"),
            "the refusal must name the profile, got {error}"
        );
        // A missing body is the OPERATOR's to write, and the message says which
        // one: a 500 sends them to file a bug about their own declaration.
        let refusal = error.to_string();
        let response = error.into_response();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert!(
            refusal.contains("code.") && refusal.contains("summarize"),
            "the body names no coordinate to fix: {refusal}"
        );
        assert_eq!(
            storage
                .graph_head(Some(Scope::Artifact(pinned.clone())))
                .await
                .expect("read the refused artifact's head")
                .node_count,
            0,
            "a refused profile published nodes"
        );

        let covered = ArtifactRef::new("github.com/hylla-io/fe-covered", "main").unwrap();
        let summary = api
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "full".into(),
                ignore: Vec::new(),
                repo,
                artifact: covered.clone(),
                version: "0.0.1".into(),
            })
            .await
            .expect("a set holding every body ingests");
        assert!(summary.nodes_written > 0, "the control published nothing");
        assert_eq!(
            settings
                .artifact_prompt_profile_get(covered.artifact_id.as_str(), "main")
                .await
                .expect("read the pin"),
            Some(full),
            "the host recorded no prompt set, so enrichment would run without one"
        );
    }

    /// The fault half of the test above, through the same host: a stored
    /// taxonomy row the store cannot read answers `500`, never the `400` that
    /// sends an operator editing prompt bodies. A row no reader admits is the
    /// store fault producible on demand.
    #[cfg(feature = "work-board")]
    #[tokio::test]
    async fn a_pin_row_the_store_cannot_read_answers_500_before_any_node_is_published() {
        let storage = embedding_store().await;
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("open settings");
        let api = embedding_api(storage.clone())
            .await
            .with_prompt_profile_gate(Arc::new(SettingsPromptGate::new(settings.clone())));
        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 {\n    1\n}\n")
            .expect("write fixture");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        let faulted = ArtifactRef::new("github.com/hylla-io/fe-corrupt-taxonomy", "main").unwrap();
        settings
            .setting_set(
                &hylla_settings::node_type_key("code.function_item"),
                &serde_json::json!({"not": "a node type"}),
            )
            .await
            .expect("plant a taxonomy row no reader admits");

        let error = api
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                repo,
                artifact: faulted.clone(),
                version: "0.0.1".into(),
            })
            .await
            .expect_err("an unreadable taxonomy row faults");
        assert!(
            matches!(&error, FeError::PromptProfileFault(_)),
            "expected FeError::PromptProfileFault, got {error:?}"
        );
        assert_eq!(
            error.into_response().status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(
            storage
                .graph_head(Some(Scope::Artifact(faulted)))
                .await
                .expect("read the faulted artifact's head")
                .node_count,
            0,
            "a faulted gate published nodes"
        );
    }

    /// The form's ingest wait is the declaration: shipped when no row, the row
    /// when one exists, env over both, and a zero row refused by name as the
    /// operator's `400`.
    #[cfg(feature = "work-board")]
    #[tokio::test]
    async fn the_ingest_wait_the_form_reads_is_the_declared_one() {
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("open settings");
        let no_env = hylla_config::Layer::default;
        assert_eq!(
            declared_ingest_wait(&settings, no_env()).await.unwrap(),
            1_800_000,
            "no row: the shipped wait"
        );
        let gate = SettingsPromptGate::new(settings.clone());
        assert_eq!(
            gate.ingest_choices()
                .await
                .expect("choices")
                .wait_timeout_ms,
            1_800_000,
            "the choices the form loads carry the wait"
        );

        settings
            .setting_set(
                hylla_config::INGEST_WAIT_ROW,
                &serde_json::json!({"timeout_ms": 2500}),
            )
            .await
            .expect("declare the wait");
        assert_eq!(
            gate.ingest_choices()
                .await
                .expect("choices")
                .wait_timeout_ms,
            2500
        );
        let env = hylla_config::Layer::from_pairs(std::iter::once((
            "HYLLA_INGEST__WAIT__TIMEOUT_MS".to_owned(),
            "700".to_owned(),
        )));
        assert_eq!(declared_ingest_wait(&settings, env).await.unwrap(), 700);

        settings
            .setting_set(
                hylla_config::INGEST_WAIT_ROW,
                &serde_json::json!({"timeout_ms": 0}),
            )
            .await
            .expect("declare a zero wait");
        let error = declared_ingest_wait(&settings, no_env())
            .await
            .expect_err("a zero wait is refused");
        assert!(
            matches!(&error, FeError::IngestWaitDeclaration(_)),
            "{error:?}"
        );
        assert!(
            error.to_string().contains("ingest.wait.timeout_ms"),
            "{error}"
        );
        assert_eq!(error.into_response().status(), StatusCode::BAD_REQUEST);

        for (ms, ok) in [(2_147_483_647_i64, true), (2_147_483_648, false)] {
            settings
                .setting_set(
                    hylla_config::INGEST_WAIT_ROW,
                    &serde_json::json!({"timeout_ms": ms}),
                )
                .await
                .expect("declare the wait");
            let got = gate.ingest_choices().await;
            if ok {
                assert_eq!(
                    got.expect("the ceiling is served").wait_timeout_ms,
                    2_147_483_647
                );
                continue;
            }
            let error = got.expect_err("above the ceiling is refused");
            assert!(
                matches!(&error, FeError::IngestWaitDeclaration(_)),
                "{error:?}"
            );
            let text = error.to_string();
            assert!(
                text.contains("ingest.wait.timeout_ms") && text.contains("2147483647"),
                "{text}"
            );
            assert_eq!(error.into_response().status(), StatusCode::BAD_REQUEST);
        }
    }

    /// The gate's two fault classes take two statuses. A locked store or an
    /// unreadable declaration answered `400 … cannot serve it` sends an operator
    /// editing prompt bodies against a fault no edit reaches — and the sibling
    /// `UnitDeclarations` raised by the SAME function already answers `500`.
    ///
    /// Driven through the production classifier rather than a wedged store,
    /// because both classes must be observable and only one of them is
    /// producible on demand.
    #[cfg(feature = "work-board")]
    #[test]
    fn the_prompt_profile_gate_answers_a_store_fault_and_a_refused_declaration_apart() {
        let refusal =
            prompt_profile_error(hylla_prompt::ProfileResolveError::UnpromptedUnitKinds {
                kinds: vec!["code.function_item".to_owned()],
            });
        assert!(
            matches!(refusal, FeError::PromptProfile(_)),
            "a refused declaration must stay the caller's: {refusal:?}"
        );
        assert_eq!(refusal.into_response().status(), StatusCode::BAD_REQUEST);

        let fault = prompt_profile_error(hylla_prompt::ProfileResolveError::Taxonomy(
            hylla_config::ConfigError::MissingKey("prompts.node_types".to_owned()),
        ));
        assert!(
            matches!(fault, FeError::PromptProfileFault(_)),
            "a declaration-read fault was classed as the caller's: {fault:?}"
        );
        assert_eq!(
            fault.into_response().status(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "a fault the caller cannot fix by editing a body must not read as their input"
        );
    }

    /// THE THIRD INGEST HOST builds the DECLARED container tier above the file,
    /// as the CLI and MCP hosts do. Without it every file hangs straight off the
    /// artifact with no package tier, while this host's own prompt gate DEMANDS a
    /// `code.package` body for a tier it never mints — and the only signal was a
    /// `tracing::info!` no desktop user sees.
    ///
    /// The control is the SAME repo through an api whose source declares NO
    /// container, which must mint none: without it a host hardcoding a tier would
    /// look identical to one reading the declaration.
    #[tokio::test]
    async fn the_fe_ingest_host_builds_the_declared_container_above_the_file() {
        use hylla_model::{ContainerScope, LanguageContainer};

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 {\n    1\n}\n")
            .expect("write fixture");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");

        let container_kinds = |storage: Arc<dyn Storage>, artifact: ArtifactRef| async move {
            let mut kinds = Vec::new();
            let mut nodes = storage.nodes(NodeQuery {
                scope: Some(Scope::Artifact(artifact)),
                ..Default::default()
            });
            while let Some(node) = nodes.next().await {
                let kind = node.expect("drain nodes").core.kind.to_string();
                if kind.starts_with("container.") && kind != "container.artifact" {
                    kinds.push(kind);
                }
            }
            kinds
        };

        let declared = declared_languages().await;
        assert!(
            declared
                .unit_language_set_container(
                    "rust",
                    Some(
                        &LanguageContainer::new("package", ContainerScope::Directory)
                            .expect("usable kind"),
                    ),
                )
                .await
                .expect("declare rust's container"),
            "rust has a unit row to declare it on"
        );

        let storage = embedding_store().await;
        let api = LiveFeApi::new(Arc::clone(&storage))
            .with_content_embedding(Ok(hylla_ingest::testing::content_embedding_runtime()))
            .with_language_server_source(Arc::new(declared))
            .with_prompt_profile_gate(real_declaration().await);
        let grouped =
            ArtifactRef::new("github.com/hylla-io/fe-container-declared", "main").unwrap();
        api.ingest_start(IngestRequest {
            artifact_type: "code".into(),
            prompt_profile: "default".into(),
            ignore: Vec::new(),
            repo: repo.clone(),
            artifact: grouped.clone(),
            version: "0.0.1".into(),
        })
        .await
        .expect("ingest under a declared container");
        assert_eq!(
            container_kinds(Arc::clone(&storage), grouped).await,
            ["container.package"],
            "this host ingests with no declared container tier"
        );

        let flat = ArtifactRef::new("github.com/hylla-io/fe-container-undeclared", "main").unwrap();
        embedding_api(Arc::clone(&storage))
            .await
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                repo,
                artifact: flat.clone(),
                version: "0.0.1".into(),
            })
            .await
            .expect("ingest with no declared container");
        assert!(
            container_kinds(storage, flat).await.is_empty(),
            "the control minted a container no declaration asked for"
        );
    }

    /// The root is user-typed FE input, so a 500 sends an operator to file a
    /// bug instead of fixing the path. The STATUS is the assertion that
    /// matters — the message alone reads the same under a catch-all 500. The OS
    /// cause is asserted because the desktop IPC boundary flattens the error to
    /// its `Display` and shows nothing else.
    #[tokio::test]
    async fn ingest_start_refuses_an_absent_root_as_caller_input() {
        let storage = store().await;
        let api = LiveFeApi::new(storage);

        let dir = TempDir::new().expect("tempdir");
        let missing = dir.path().join("never-created");
        assert!(!missing.exists(), "fixture root must not exist");
        let repo = Utf8PathBuf::from_path_buf(missing).expect("utf8 tempdir");

        let error = api
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                repo: repo.clone(),
                artifact: ArtifactRef::new("github.com/hylla-io/absent-root", "main").unwrap(),
                version: "0.0.1".into(),
            })
            .await
            .expect_err("an absent ingest root is refused");

        match &error {
            FeError::IngestRootMissing { root, .. } => {
                assert_eq!(root, &repo, "the refusal echoes the root it read");
            }
            other => panic!("expected FeError::IngestRootMissing, got {other:?}"),
        }
        let message = error.to_string();
        assert!(
            message.contains(repo.as_str()),
            "Display names the root, got {message}"
        );
        assert!(
            message.contains("No such file or directory"),
            "Display keeps the OS cause, got {message}"
        );
        assert_eq!(
            error.into_response().status(),
            StatusCode::BAD_REQUEST,
            "a user-typed path that does not exist is caller input, never a server fault"
        );
    }

    /// A path whose PARENT component is a regular file stats `ENOTDIR`, never
    /// `NotFound`: the FE user typed one path segment too many, which is caller
    /// input the operator fixes by retyping — not a server fault. Unix-gated:
    /// the `NotADirectory` kind and the `Not a directory` strerror text are the
    /// oracle, and neither is what Windows answers here.
    #[cfg(unix)]
    #[tokio::test]
    async fn ingest_start_refuses_a_root_under_a_file_as_caller_input() {
        let storage = store().await;
        let api = LiveFeApi::new(storage);

        let dir = TempDir::new().expect("tempdir");
        let file = dir.path().join("lib.rs");
        std::fs::write(&file, "fn foo() -> i32 {\n    1\n}\n").expect("write fixture");
        let under_file = file.join("child");
        // The fixture is worthless unless the OS really answers ENOTDIR here.
        assert_eq!(
            std::fs::metadata(&under_file)
                .expect_err("a path under a regular file cannot stat")
                .kind(),
            std::io::ErrorKind::NotADirectory,
            "fixture must provoke ENOTDIR, not absence"
        );
        let repo = Utf8PathBuf::from_path_buf(under_file).expect("utf8 tempdir");

        let error = api
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                repo: repo.clone(),
                artifact: ArtifactRef::new("github.com/hylla-io/root-under-file", "main").unwrap(),
                version: "0.0.1".into(),
            })
            .await
            .expect_err("a root under a regular file is refused");

        match &error {
            FeError::IngestRootMissing { root, .. } => {
                assert_eq!(root, &repo, "the refusal echoes the root it read");
            }
            other => panic!("expected FeError::IngestRootMissing, got {other:?}"),
        }
        let message = error.to_string();
        assert!(
            message.contains(repo.as_str()),
            "Display names the root, got {message}"
        );
        assert!(
            message.contains("Not a directory"),
            "Display keeps the ENOTDIR cause, got {message}"
        );
        assert_eq!(
            error.into_response().status(),
            StatusCode::BAD_REQUEST,
            "a path one segment too long is caller input, never a server fault"
        );
    }

    /// A component past `NAME_MAX` stats `ENAMETOOLONG`, which std maps to
    /// `InvalidFilename` — the third kind the 400 arm names, and the one no
    /// other test provokes, so without this the arm could lose it and stay
    /// green while two docstrings still promise it. A typed name is caller
    /// input the operator fixes by retyping, never a server fault. Unix-gated:
    /// the byte-length limit and the kind are the oracle, and neither is what
    /// Windows answers here.
    #[cfg(unix)]
    #[tokio::test]
    async fn ingest_start_refuses_an_over_long_path_component_as_caller_input() {
        let storage = store().await;
        let api = LiveFeApi::new(storage);

        let dir = TempDir::new().expect("tempdir");
        let root = dir.path().join("a".repeat(300));
        // The fixture is worthless unless the OS really answers ENAMETOOLONG.
        let observed = std::fs::metadata(&root)
            .expect_err("a 300-byte component cannot stat")
            .kind();
        assert_eq!(
            observed,
            std::io::ErrorKind::InvalidFilename,
            "fixture must provoke ENAMETOOLONG, got {observed:?}"
        );
        let repo = Utf8PathBuf::from_path_buf(root).expect("utf8 tempdir");

        let error = api
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                repo: repo.clone(),
                artifact: ArtifactRef::new("github.com/hylla-io/over-long-name", "main").unwrap(),
                version: "0.0.1".into(),
            })
            .await
            .expect_err("an unusable root name is refused");

        match &error {
            FeError::IngestRootMissing { root, .. } => {
                assert_eq!(root, &repo, "the refusal echoes the root it read");
            }
            other => panic!("expected FeError::IngestRootMissing, got {other:?}"),
        }
        let message = error.to_string();
        assert!(
            message.contains(repo.as_str()),
            "Display names the root, got {message}"
        );
        assert_eq!(
            error.into_response().status(),
            StatusCode::BAD_REQUEST,
            "an unusable file name is caller input, never a server fault"
        );
    }

    /// Collects formatted subscriber output so a test can count emitted lines.
    /// Hand-rolled rather than leaning on a blanket `MakeWriter` impl: the
    /// buffer must be readable AFTER the subscriber is done with it.
    #[derive(Clone, Default)]
    struct CaptureWriter(Arc<std::sync::Mutex<Vec<u8>>>);

    impl CaptureWriter {
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().expect("capture buffer").clone()).expect("utf8 log")
        }
    }

    impl std::io::Write for CaptureWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .expect("capture buffer")
                .extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl tracing_subscriber::fmt::MakeWriter<'_> for CaptureWriter {
        type Writer = Self;

        fn make_writer(&self) -> Self::Writer {
            self.clone()
        }
    }

    /// Both hosts answer the caller and drop the cause, so a refused ingest is
    /// invisible to an operator unless the boundary itself emits. ONE line, at
    /// that boundary — not per storage call, and not on success, where a WARN
    /// would train an operator to ignore the level.
    #[tokio::test]
    async fn a_failing_ingest_start_is_logged_once_at_the_boundary() {
        let storage = embedding_store().await;
        let api = embedding_api(storage.clone()).await;

        let dir = TempDir::new().expect("tempdir");
        let missing = dir.path().join("never-created");
        assert!(!missing.exists(), "fixture root must not exist");
        let missing_repo = Utf8PathBuf::from_path_buf(missing).expect("utf8 tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 {\n    1\n}\n")
            .expect("write fixture");
        let good_repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");

        let capture = CaptureWriter::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(capture.clone())
            // Plain bytes for the branch-token oracle below: under ANSI the
            // fmt visitor styles a field name and its `=` separately, so no
            // whitespace-delimited token is ever `branch=main`. The level
            // marker is contiguous either way and needs no help.
            .with_ansi(false)
            .with_max_level(tracing::Level::WARN)
            .finish();
        // THREAD-scoped, never global: `#[tokio::test]` runs a current-thread
        // runtime, so every future below polls on the thread this binds, and a
        // parallel test neither observes nor steals these events.
        let _default = tracing::subscriber::set_default(subscriber);

        api.ingest_start(IngestRequest {
            artifact_type: "code".into(),
            prompt_profile: "default".into(),
            ignore: Vec::new(),
            repo: missing_repo.clone(),
            artifact: ArtifactRef::new("github.com/hylla-io/logged-refusal", "main").unwrap(),
            version: "0.0.1".into(),
        })
        .await
        .expect_err("an absent ingest root is refused");

        let refused = capture.text();
        // Counted over EITHER level marker the `with_max_level(WARN)` filter
        // admits: counting the message is satisfied by one emit even when a
        // second event also reached the operator, and counting WARN alone is
        // blind to a second emit raised to ERROR.
        assert_eq!(
            refused
                .lines()
                .filter(|line| line.contains("WARN") || line.contains("ERROR"))
                .count(),
            1,
            "exactly one WARN-or-ERROR line per refusal, got {refused}"
        );
        assert!(
            refused.contains("ingest refused"),
            "the WARN line is the boundary emit, got {refused}"
        );
        assert!(
            refused.contains(missing_repo.as_str()),
            "the emit names the root, got {refused}"
        );
        assert!(
            refused.contains("github.com/hylla-io/logged-refusal"),
            "the emit names the artifact id, got {refused}"
        );
        // The branch half of the artifact identity: without it an operator
        // running parallel lines of development cannot tell WHICH one refused.
        // Whitespace-delimited, because tracing-fmt terminates a field value
        // with a space or the end of the line: a substring test passes on
        // `branch=main-2`, a DIFFERENT line of development.
        assert!(
            refused
                .split_whitespace()
                .any(|token| token == "branch=main"),
            "the emit names the branch as its own field value, got {refused}"
        );

        api.ingest_start(IngestRequest {
            artifact_type: "code".into(),
            prompt_profile: "default".into(),
            ignore: Vec::new(),
            repo: good_repo,
            artifact: ArtifactRef::new("github.com/hylla-io/logged-success", "main").unwrap(),
            version: "0.0.2".into(),
        })
        .await
        .expect("a real repo ingests");

        assert_eq!(
            capture.text(),
            refused,
            "a successful ingest_start emits no WARN-or-above event"
        );
    }

    /// The 400 arm claims a stat-able non-directory plus `NotFound`,
    /// `NotADirectory` and `InvalidFilename` — the kinds a caller fixes by
    /// retyping. `PermissionDenied` is a real environment fault, and widening
    /// the arm to it would hide a server problem behind a caller-input status.
    #[cfg(unix)]
    #[tokio::test]
    async fn ingest_start_still_answers_500_for_an_unreadable_root() {
        use std::os::unix::fs::PermissionsExt;

        let storage = store().await;
        let api = LiveFeApi::new(storage);

        let dir = TempDir::new().expect("tempdir");
        let root = dir.path().join("unreadable");
        std::fs::create_dir(&root).expect("mkdir");
        std::fs::write(root.join("lib.rs"), "fn foo() -> i32 {\n    1\n}\n")
            .expect("write fixture");
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o000)).expect("chmod 000");
        // A silent return here reports GREEN for a lock that never ran, so the
        // unmet precondition is the failure it actually is.
        if std::fs::read_dir(&root).is_ok() {
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755))
                .expect("restore");
            panic!(
                "precondition unmet: this process reads a mode-0o000 directory (running as \
                 root?), so PermissionDenied cannot be provoked and the 500 arm is unproven"
            );
        }
        let repo = Utf8PathBuf::from_path_buf(root.clone()).expect("utf8 tempdir");

        let outcome = api
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                repo,
                artifact: ArtifactRef::new("github.com/hylla-io/unreadable-root", "main").unwrap(),
                version: "0.0.1".into(),
            })
            .await;
        // Restored before any assertion can unwind, so TempDir cleanup works.
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).expect("restore");

        let error = outcome.expect_err("an unreadable root fails the walk");
        assert!(
            !matches!(error, FeError::IngestRootMissing { .. }),
            "PermissionDenied must not be reclassified as caller input, got {error:?}"
        );
        assert_eq!(
            error.into_response().status(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "an unreadable root is a real environment fault"
        );
    }

    /// A name nothing sets, so the unset-variable path is the one reached.
    const ABSENT: &str = "FE_API_TEST_ABSENT_EMBED_KEY";

    /// The refusal is produced by the SHARED resolver over a real cascade whose
    /// provider names an unset key variable — never hand-constructed, so a
    /// resolver that stopped refusing turns every consumer of this red.
    fn absent_key_resolve_error() -> ContentRuntimeError {
        assert!(std::env::var_os(ABSENT).is_none(), "{ABSENT} must be unset");
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(&format!(
                "[models.embed_content]\nmodel = \"openrouter/text-embedding-3-small\"\nembedding_dim = 8\nmax_input_tokens = 8192\ntokenizer = \"cl100k_base\"\nfallback_policy = \"split\"\n\n[providers.openrouter]\nbase_url = \"https://openrouter.ai/api/v1\"\nauth_mode = \"api_key\"\nkey_env_var = \"{ABSENT}\"\ntimeout_ms = 30000\nconnect_timeout_ms = 5000\n"
            ))
            .expect("valid fixture toml"),
        );
        let corpus_dim = hylla_config::Resolved {
            value: std::num::NonZeroU32::new(8).expect("nonzero width"),
            provenance: hylla_config::Provenance::Default,
        };
        hylla_ingest::resolve_content_embedding_runtime(&cascade, &corpus_dim)
            .expect_err("an unset key variable must not resolve a runtime")
    }

    /// A declaration that is PRESENT but unresolvable surfaces its REAL cause at
    /// ingest — never the missing-declaration reject, which would send an
    /// operator to add a declaration that is already there.
    #[tokio::test]
    async fn unresolvable_declaration_surfaces_its_real_cause_not_the_missing_reject() {
        let resolve_error = absent_key_resolve_error();

        let storage = embedding_store().await;

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 {\n    1\n}\n")
            .expect("write fixture");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        let artifact = ArtifactRef::new("github.com/hylla-io/fe-unresolvable", "main").unwrap();

        // A read on an empty store errs for the same reason it errs on a
        // refused publish, so absence alone separates nothing. The neighbour
        // published through a WORKING route is what makes the absence mean
        // "this ingest wrote nothing" rather than "nothing is here".
        let neighbour =
            ArtifactRef::new("github.com/hylla-io/fe-unresolvable-neighbour", "main").unwrap();
        embedding_api(storage.clone())
            .await
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                repo: repo.clone(),
                artifact: neighbour.clone(),
                version: "0.0.1".into(),
            })
            .await
            .expect("a declared route publishes the neighbour");
        let neighbour_head = storage
            .get_artifact(&neighbour)
            .await
            .expect("neighbour published")
            .latest_version;

        let api = LiveFeApi::new(storage.clone()).with_content_embedding(Err(resolve_error));
        let error = api
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                repo,
                artifact: artifact.clone(),
                version: "0.0.1".into(),
            })
            .await
            .expect_err("a broken route refuses the ingest");
        assert!(
            !matches!(error, FeError::MissingEmbeddingDeclaration { .. }),
            "the declaration is present; the missing-declaration cause is wrong, got {error:?}"
        );
        // The branch a consumer actually writes: match the purpose-named
        // variant, read the resolver's own error out of it. No `source()` walk,
        // no downcast, no knowledge of how this crate carries the cause.
        let carried: &ContentRuntimeError = match &error {
            FeError::UnresolvableContentEmbedding(cause) => cause,
            other => panic!("carried resolver error, got {other:?}"),
        };
        assert!(
            matches!(carried, ContentRuntimeError::ApiKeyEnvVarUnset { var, .. } if var == ABSENT),
            "exact cause, got {carried:?}"
        );
        let rendered = error.to_string();
        assert!(rendered.contains(ABSENT), "names the variable: {rendered}");
        assert!(
            !rendered.contains("no content-embedding declaration"),
            "must not read as an absent declaration: {rendered}"
        );
        assert!(
            storage.get_artifact(&artifact).await.is_err(),
            "a refused ingest publishes nothing"
        );
        assert_eq!(
            storage
                .get_artifact(&neighbour)
                .await
                .expect("neighbour survives the refusal")
                .latest_version,
            neighbour_head,
            "the refusal is scoped to its own artifact"
        );
    }

    /// Drives the REAL `IntoResponse` conversion: a broken embedding route is
    /// the host's configuration, so the wire status a client branches on must be
    /// `400`. Falling into the impl's catch-all reports it as a server fault and
    /// turns this red.
    #[tokio::test]
    async fn unresolvable_content_embedding_responds_400_not_500() {
        let error = FeError::UnresolvableContentEmbedding(Arc::new(absent_key_resolve_error()));
        let response = error.into_response();
        assert_eq!(
            response.status(),
            StatusCode::BAD_REQUEST,
            "an unresolvable declaration is caller configuration, never a server fault"
        );

        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let json: serde_json::Value = serde_json::from_slice(&body).expect("json envelope");
        let message = json["error"].as_str().expect("error string");
        // `400` alone reads the same on both embedding variants; the carried
        // variable NAME is the only wire-visible signal that sends an operator
        // to the broken route instead of to an absent declaration.
        assert!(
            message.contains(ABSENT),
            "body names the unresolvable cause, got {message}"
        );
    }

    /// ONE setter still admits TWO calls, so the guard still has work: a second
    /// declaration would discard the first with no signal, leaving a host
    /// embedding (or refusing) for a reason it never chose. Both orders locked;
    /// dropping the guard turns both of these red.
    #[tokio::test]
    #[should_panic(expected = "content embedding already declared")]
    async fn resolved_runtime_cannot_silently_overwrite_a_carried_refusal() {
        let storage = store().await;
        let _ = LiveFeApi::new(storage)
            .with_content_embedding(Err(absent_key_resolve_error()))
            .with_content_embedding(Ok(hylla_ingest::testing::content_embedding_runtime()));
    }

    #[tokio::test]
    #[should_panic(expected = "content embedding already declared")]
    async fn carried_refusal_cannot_silently_overwrite_a_resolved_runtime() {
        let storage = store().await;
        let _ = LiveFeApi::new(storage)
            .with_content_embedding(Ok(hylla_ingest::testing::content_embedding_runtime()))
            .with_content_embedding(Err(absent_key_resolve_error()));
    }

    /// The two `should_panic` locks above run with debug-assertions ON, so a
    /// debug-only guard passes them and vanishes from a release artifact. This
    /// EXECUTES the second declaration and observes the refusal, so under
    /// `--cargo-profile release` the observed artifact is the one with debug
    /// assertions compiled out. The exact message is asserted because the two
    /// locks above match on it.
    #[tokio::test]
    async fn the_overwrite_guard_survives_a_release_build() {
        let storage = store().await;
        let silent = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = LiveFeApi::new(storage)
                .with_content_embedding(Ok(hylla_ingest::testing::content_embedding_runtime()))
                .with_content_embedding(Err(absent_key_resolve_error()));
        }));
        std::panic::set_hook(silent);

        let Err(payload) = outcome else {
            panic!(
                "second declaration silently overwrote the first; debug_assertions = {}",
                cfg!(debug_assertions)
            );
        };
        let message = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .expect("string panic payload");
        assert_eq!(
            message,
            "content embedding already declared on this LiveFeApi",
            "debug_assertions = {}",
            cfg!(debug_assertions)
        );
    }

    /// G-encoding: a fe-api-recorded release version is bit-packed through the
    /// SAME shared encoding CLI/MCP use, so the stored `snapshot_versions.
    /// version` equals `Version::from_semver(..)` byte-for-byte. Pre-fix the raw
    /// caller `i64` was stored un-packed, mixing encodings in one column.
    #[tokio::test]
    async fn fe_api_release_version_bitpacks_identically_to_cli() {
        use hylla_model::ReleaseStamp;
        use hylla_model::release::Version;
        let storage = embedding_store().await;
        let api = embedding_api(storage.clone()).await;

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 { 1 }\n").expect("write");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        let artifact = ArtifactRef::new("github.com/hylla-io/fe-encoding", "main").unwrap();

        api.ingest_start(IngestRequest {
            artifact_type: "code".into(),
            prompt_profile: "default".into(),
            ignore: Vec::new(),
            repo,
            artifact: artifact.clone(),
            version: "1.2.3".into(),
        })
        .await
        .expect("ingest_start");

        let rows = storage
            .snapshot_versions(&artifact)
            .await
            .expect("snapshot_versions");
        let expected_mapping = exact_release_mapping(
            Snapshot::committed(1).unwrap(),
            ReleaseStamp::semver(Version::from_semver(1, 2, 3).unwrap()),
        );
        assert_eq!(
            rows,
            vec![expected_mapping.clone()],
            "return implies the exact mapping is already durable"
        );
        let checkpoint = storage
            .ingest_checkpoint(&artifact)
            .await
            .expect("checkpoint")
            .expect("finalized checkpoint");
        assert_eq!(checkpoint.state, IngestCheckpointState::Finalized);
        assert_eq!(
            checkpoint.publication_mapping,
            Some(expected_mapping),
            "finalized checkpoint retains the atomically published mapping"
        );
    }

    /// G-encoding: a malformed release string is rejected UP-FRONT — before any
    /// ingest write — leaving NO ingested artifact and NO mapping row. Locks the
    /// "disk/graph mutation must not precede a rejectable parse" ordering.
    #[tokio::test]
    async fn fe_api_malformed_release_version_records_no_mapping_row() {
        let storage = store().await;
        let api =
            LiveFeApi::new(storage.clone()).with_prompt_profile_gate(real_declaration().await);

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 { 1 }\n").expect("write");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        let artifact = ArtifactRef::new("github.com/hylla-io/fe-bad-encoding", "main").unwrap();

        let err = api
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                repo,
                artifact: artifact.clone(),
                version: "1.2".into(),
            })
            .await
            .expect_err("malformed release version must be a loud reject");
        assert!(
            matches!(err, FeError::ReleaseVersion(_)),
            "typed ReleaseVersion reject, got {err:?}"
        );
        assert!(
            matches!(
                storage.get_artifact(&artifact).await,
                Err(StorageError::ArtifactNotFound(_))
            ),
            "malformed version left no ingested artifact"
        );
        assert!(
            storage
                .snapshot_versions(&artifact)
                .await
                .expect("snapshot_versions")
                .is_empty(),
            "malformed version left no mapping row"
        );
    }

    /// F1 through the real FE path: `graph_head` before an ingest is the
    /// empty marker; after, its counts + `max_snapshot` have grown — the exact
    /// change signal the FE polls to decide whether to refetch `graph_view`.
    #[tokio::test]
    async fn graph_head_grows_across_a_real_ingest() {
        let storage = embedding_store().await;
        let api = embedding_api(storage.clone()).await;
        let artifact = ArtifactRef::new("github.com/hylla-io/head-fixture", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());

        let before = api.graph_head(Some(scope.clone())).await.expect("head");
        assert_eq!(before, GraphHead::default(), "empty store = zero marker");

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 { 1 }\n").expect("write");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        api.ingest_start(IngestRequest {
            artifact_type: "code".into(),
            prompt_profile: "default".into(),
            ignore: Vec::new(),
            repo,
            artifact,
            version: "0.0.1".into(),
        })
        .await
        .expect("ingest_start");

        let after = api.graph_head(Some(scope)).await.expect("head");
        assert!(after.node_count > 0, "ingest grew the node count");
        assert!(
            after.max_snapshot > before.max_snapshot,
            "ingest advanced max_snapshot"
        );
    }

    /// `graph_head` is the CHEAP poll target: locked by an observation spy
    /// (real-storage-backed, per the no-behavioral-mocks rule) proving
    /// `LiveFeApi::graph_head` routes to the O(1) `Storage::graph_head`
    /// aggregate and NEVER opens the draining `nodes`/`edges` streams
    /// `graph_view`/`graph_stats` use — the property that lets the FE poll it
    /// frequently.
    #[tokio::test]
    async fn graph_head_never_opens_a_node_or_edge_drain() {
        let real = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        real.apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![node(&artifact, "a.rs", "code.Function", "a")],
            edges: Vec::new(),
        })
        .await
        .expect("apply");

        let spy = Arc::new(DrainSpy::new(real));
        let api = LiveFeApi::new(spy.clone());
        let head = api.graph_head(Some(scope)).await.expect("graph_head");
        assert_eq!(head.node_count, 1);
        assert_eq!(
            spy.node_streams(),
            0,
            "graph_head must NOT open a node drain"
        );
        assert_eq!(
            spy.edge_streams(),
            0,
            "graph_head must NOT open an edge drain"
        );
    }

    /// An identical public release retry replays the finalized receipt without
    /// minting graph history or a second mapping row.
    #[tokio::test]
    async fn exact_release_retry_replays_one_mapping_and_unchanged_history() {
        use hylla_model::release::Version;

        let storage = embedding_store().await;
        let api = embedding_api(storage.clone()).await;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/release-retry-fixture", "main").unwrap();
        let dir = TempDir::new().expect("tempdir");
        std::fs::write(
            dir.path().join("lib.rs"),
            "fn retry_target() -> i32 { 7 }\n",
        )
        .expect("write fixture");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        let snapshot = Snapshot::committed(1).unwrap();
        let release = hylla_model::ReleaseStamp::semver(Version::from_semver(1, 2, 3).unwrap());
        let mapping = exact_release_mapping(snapshot, release);
        let request = IngestRequest {
            artifact_type: "code".into(),
            prompt_profile: "default".into(),
            ignore: Vec::new(),
            repo,
            artifact: artifact.clone(),
            version: "1.2.3".into(),
        };

        let expected_summary = api
            .ingest_start(request.clone())
            .await
            .expect("first atomic release ingest");
        let history_before = node_history(storage.as_ref(), &artifact).await;
        let checkpoint_before = storage
            .ingest_checkpoint(&artifact)
            .await
            .expect("checkpoint")
            .expect("finalized checkpoint");
        assert_eq!(checkpoint_before.publication_mapping, Some(mapping.clone()));

        let actual_summary = api
            .ingest_start(request)
            .await
            .expect("exact release retry replays");

        assert_eq!(
            actual_summary, expected_summary,
            "stored receipt is replayed"
        );
        assert_eq!(
            node_history(storage.as_ref(), &artifact).await,
            history_before,
            "retry creates no second graph history"
        );
        assert_eq!(
            storage
                .snapshot_versions(&artifact)
                .await
                .expect("mappings after retry"),
            vec![mapping],
            "retry retains exactly one mapping"
        );
        assert_eq!(
            storage
                .ingest_checkpoint(&artifact)
                .await
                .expect("checkpoint")
                .expect("retained finalized checkpoint"),
            checkpoint_before,
            "retry leaves the exact retained checkpoint unchanged"
        );
    }

    #[tokio::test]
    async fn changed_repo_cannot_replay_the_same_release() {
        let storage = embedding_store().await;
        let api = embedding_api(storage.clone()).await;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/release-digest-fixture", "main").unwrap();
        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn value() -> i32 { 1 }\n").expect("write");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        let request = IngestRequest {
            artifact_type: "code".into(),
            prompt_profile: "default".into(),
            ignore: Vec::new(),
            repo: repo.clone(),
            artifact: artifact.clone(),
            version: "2.0.0".into(),
        };
        api.ingest_start(request.clone())
            .await
            .expect("first release ingest");
        let history_before = node_history(storage.as_ref(), &artifact).await;
        let artifact_before = storage.get_artifact(&artifact).await.expect("artifact");
        let checkpoint_before = storage
            .ingest_checkpoint(&artifact)
            .await
            .expect("checkpoint")
            .expect("finalized checkpoint");
        let mappings_before = storage
            .snapshot_versions(&artifact)
            .await
            .expect("mappings");

        std::fs::write(dir.path().join("lib.rs"), "fn value() -> i32 { 2 }\n")
            .expect("change repo");
        let err = api
            .ingest_start(request)
            .await
            .expect_err("changed repo must not authenticate as the old release");
        assert!(
            matches!(
                err,
                FeError::Storage(StorageError::IngestDigestConflict { .. })
            ),
            "typed digest conflict, got {err:?}"
        );
        assert_eq!(
            node_history(storage.as_ref(), &artifact).await,
            history_before,
            "rejected retry leaves graph history unchanged"
        );
        assert_eq!(
            storage.get_artifact(&artifact).await.expect("artifact"),
            artifact_before,
            "rejected retry does not advance the artifact head"
        );
        assert_eq!(
            storage
                .ingest_checkpoint(&artifact)
                .await
                .expect("checkpoint")
                .expect("retained checkpoint"),
            checkpoint_before,
            "rejected retry leaves the checkpoint byte-for-byte unchanged"
        );
        assert_eq!(
            storage
                .snapshot_versions(&artifact)
                .await
                .expect("mappings"),
            mappings_before,
            "rejected retry leaves mapping history unchanged"
        );
    }

    #[tokio::test]
    async fn finalized_checkpoint_without_atomic_mapping_fails_and_blocks_next_candidate() {
        let storage = embedding_store().await;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/missing-atomic-mapping", "main").unwrap();
        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn value() -> i32 { 1 }\n").expect("write");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        let snapshot = Snapshot::committed(1).unwrap();

        code_only_pipeline(
            storage.clone(),
            Some(hylla_ingest::testing::content_embedding_runtime()),
        )
        .with_language_servers(hylla_ingest::testing::serverless_languages())
        .with_embedding_units(hylla_ingest::testing::shipped_embedding_units())
        .ingest(&repo, artifact.clone(), snapshot)
        .await
        .expect("legacy no-publication ingest finalizes");
        let checkpoint_before = storage
            .ingest_checkpoint(&artifact)
            .await
            .expect("checkpoint")
            .expect("finalized checkpoint");
        assert_eq!(checkpoint_before.state, IngestCheckpointState::Finalized);
        assert_eq!(checkpoint_before.publication_mapping, None);
        assert!(
            storage
                .snapshot_versions(&artifact)
                .await
                .expect("mappings")
                .is_empty()
        );
        let artifact_before = storage.get_artifact(&artifact).await.expect("artifact");
        let history_before = node_history(storage.as_ref(), &artifact).await;

        let error = embedding_api(storage.clone())
            .await
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                repo,
                artifact: artifact.clone(),
                version: "2.0.0".into(),
            })
            .await
            .expect_err("finalized-without-mapping state must fail closed");
        assert!(
            matches!(
                error,
                FeError::Storage(StorageError::SnapshotVersionConflict { .. })
            ),
            "typed publication conflict, got {error:?}"
        );
        assert_eq!(
            storage.get_artifact(&artifact).await.expect("artifact"),
            artifact_before,
            "missing prior mapping blocks head advancement"
        );
        assert_eq!(
            storage
                .ingest_checkpoint(&artifact)
                .await
                .expect("checkpoint")
                .expect("retained checkpoint"),
            checkpoint_before,
            "failed recovery cannot replace the finalized checkpoint"
        );
        assert_eq!(
            node_history(storage.as_ref(), &artifact).await,
            history_before,
            "failed recovery creates no next-candidate graph history"
        );
        assert!(
            storage
                .snapshot_versions(&artifact)
                .await
                .expect("mappings")
                .is_empty(),
            "a finalized checkpoint missing its required mapping is never repaired post hoc"
        );
    }

    #[tokio::test]
    async fn next_candidate_waits_for_durable_mapping_and_old_release_fails_loudly() {
        let storage = embedding_store().await;
        let api = embedding_api(storage.clone()).await;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/stale-release-fixture", "main").unwrap();
        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn value() -> i32 { 1 }\n").expect("write");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");

        api.ingest_start(IngestRequest {
            artifact_type: "code".into(),
            prompt_profile: "default".into(),
            ignore: Vec::new(),
            repo: repo.clone(),
            artifact: artifact.clone(),
            version: "1.0.0".into(),
        })
        .await
        .expect("first release ingest");
        let first_mappings = storage
            .snapshot_versions(&artifact)
            .await
            .expect("first mapping");
        assert_eq!(first_mappings.len(), 1);
        assert_eq!(first_mappings[0].snapshot, Snapshot::committed(1).unwrap());
        let first_checkpoint = storage
            .ingest_checkpoint(&artifact)
            .await
            .expect("checkpoint")
            .expect("first finalized checkpoint");
        assert_eq!(first_checkpoint.state, IngestCheckpointState::Finalized);
        assert_eq!(
            first_checkpoint.publication_mapping,
            Some(first_mappings[0].clone()),
            "candidate 1 mapping is durable before candidate 2 can be selected"
        );

        api.ingest_start(IngestRequest {
            artifact_type: "code".into(),
            prompt_profile: "default".into(),
            ignore: Vec::new(),
            repo: repo.clone(),
            artifact: artifact.clone(),
            version: "2.0.0".into(),
        })
        .await
        .expect("second forward release ingest");
        let mappings = storage
            .snapshot_versions(&artifact)
            .await
            .expect("mappings");
        assert_eq!(
            mappings
                .iter()
                .map(|mapping| mapping.snapshot)
                .collect::<Vec<_>>(),
            vec![
                Snapshot::committed(1).unwrap(),
                Snapshot::committed(2).unwrap()
            ],
            "candidate advances only after the prior mapping is durable"
        );

        let err = api
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                repo,
                artifact: artifact.clone(),
                version: "1.0.0".into(),
            })
            .await
            .expect_err("stale release mapping is not replayable");
        assert!(
            matches!(
                err,
                FeError::Storage(StorageError::SnapshotVersionConflict { .. })
            ),
            "typed mapping conflict, got {err:?}"
        );
        assert_eq!(
            storage
                .snapshot_versions(&artifact)
                .await
                .expect("mappings"),
            mappings,
            "stale retry leaves both durable mappings unchanged"
        );
    }

    /// This host binds no document reader, so a PDF refuses the whole ingest
    /// naming the setting, with nothing published and a 400 the user can act on.
    #[tokio::test]
    async fn code_only_ingest_refuses_a_document_it_cannot_read() {
        let storage = store().await;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/code-only-doc-fixture", "main").unwrap();
        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("manual.pdf"), b"%PDF-1.4\nnot parsed\n")
            .expect("write pdf");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");

        let error = LiveFeApi::new(storage.clone())
            .with_prompt_profile_gate(real_declaration().await)
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                repo,
                artifact: artifact.clone(),
                version: "1.0.0".into(),
            })
            .await
            .expect_err("a document with no reader refuses");
        let FeError::Unparseable(refusal) = &error else {
            panic!("expected FeError::Unparseable, got {error:?}");
        };
        assert!(
            refusal.to_string().contains("doc.pdfium_lib_path"),
            "{refusal}"
        );
        let response = error.into_response();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            storage
                .graph_head(Some(Scope::Artifact(artifact)))
                .await
                .expect("head")
                .node_count,
            0
        );
    }

    /// A host with nowhere to read a declaration from refuses rather than
    /// ingesting unchecked.
    #[tokio::test]
    async fn a_host_with_no_declaration_source_refuses_every_ingest() {
        let storage = store().await;
        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn f() {}\n").expect("write");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        let error = LiveFeApi::new(storage)
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                repo,
                artifact: artifact(),
                version: "1.0.0".into(),
            })
            .await
            .expect_err("refused");
        assert!(
            matches!(error, FeError::IngestDeclarationUnavailable),
            "{error:?}"
        );
    }

    /// The wired leg, proven by ROWS: an fe-api ingest of eligible content
    /// persists one queryable vector per prepared node. The success report is
    /// not evidence — it is compatible with a wholly vector-less publish — so
    /// the assertion reads the real index back. Dropping
    /// `with_content_embedding` turns this red as a typed refusal.
    #[tokio::test]
    async fn ingest_start_persists_a_vector_row_per_eligible_content_node() {
        let storage = embedding_store().await;
        let api = embedding_api(storage.clone()).await;
        let artifact = ArtifactRef::new("github.com/hylla-io/fe-embed-rows", "main").unwrap();

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(
            dir.path().join("lib.rs"),
            "fn alpha() -> i32 {\n    1\n}\n\nfn beta() -> i32 {\n    2\n}\n",
        )
        .expect("write fixture");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");

        let summary = api
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                repo,
                artifact: artifact.clone(),
                version: "0.0.1".into(),
            })
            .await
            .expect("eligible content with a declared runtime is published");
        let embedded = summary.embedded.expect("configured pass reports a count");
        assert!(embedded > 0, "fixture carries eligible content");
        assert_eq!(
            persisted_vector_rows(storage.as_ref(), &artifact, embedded).await,
            usize::try_from(embedded).expect("count fits usize"),
            "every reported embedding is a durable, queryable row"
        );
    }

    /// A DECLARED vector mode reaches the VECTOR index, proven by a
    /// discriminator keyword retrieval cannot produce: every hit carries
    /// `matched_facet`, which only the vector path sets. A keyword answer
    /// wearing a vector request's `200` fails here.
    #[tokio::test]
    async fn a_declared_vector_mode_is_answered_by_the_vector_index() {
        let storage = embedding_store().await;
        let api = embedding_api(storage.clone()).await;
        let artifact = ArtifactRef::new("github.com/hylla-io/fe-vector-leg", "main").unwrap();

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(
            dir.path().join("lib.rs"),
            "fn alpha() -> i32 {\n    1\n}\n\nfn beta() -> i32 {\n    2\n}\n",
        )
        .expect("write fixture");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        let summary = api
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                repo,
                artifact: artifact.clone(),
                version: "0.0.1".into(),
            })
            .await
            .expect("eligible content with a declared runtime is published");
        let embedded = summary.embedded.expect("configured pass reports a count");
        assert!(embedded > 0, "fixture must carry eligible content");

        // A term NO node contains: keyword retrieval returns nothing for it, so
        // a non-empty answer can only have come from nearest-neighbour scoring.
        let page = api
            .search(SearchRequest {
                query: "zzzznomatchinganykeyword".to_string(),
                scope: Some(Scope::Artifact(artifact.clone())),
                mode: Some(VectorMode { k: 4 }),
                ..Default::default()
            })
            .await
            .expect("a declared vector mode runs");
        assert!(
            !page.items.is_empty(),
            "vector retrieval scores every persisted embedding, matching term or not"
        );
        assert!(
            page.items.iter().all(|hit| hit.matched_facet.is_some()),
            "every hit must name the stored vector it matched — the keyword path sets none"
        );

        // Control: the SAME term through the keyword leg finds nothing, so the
        // hits above are attributable to the mode and not to the corpus.
        let keyword = api
            .search(SearchRequest {
                query: "zzzznomatchinganykeyword".to_string(),
                scope: Some(Scope::Artifact(artifact)),
                ..Default::default()
            })
            .await
            .expect("keyword search runs");
        assert!(
            keyword.items.is_empty(),
            "control: the keyword leg must find nothing for this term"
        );
    }

    /// The vector leg ranks through the same blend as the keyword leg: over
    /// real SQLite, a refuted node at the SAME distance as a clean one is
    /// served below it, though the index's own tie-break serves it first.
    #[tokio::test]
    async fn vector_mode_ranks_a_refuted_hit_below_an_equal_distance_clean_hit() {
        use hylla_test_support::fixtures::{make_changeset, make_node};

        let storage = embedding_store().await;
        let api = embedding_api(storage.clone()).await;
        let artifact = ArtifactRef::new("github.com/hylla-io/fe-vector-blend", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let mut refuted = make_node(&artifact, "a_refuted", 1);
        refuted.core.content = Some("refuted body".into());
        refuted.core.veracity = Some(0.0);
        let mut clean = make_node(&artifact, "b_clean", 1);
        clean.core.content = Some("clean body".into());
        // The fixture embedder answers every query with this vector, so both
        // nodes sit at the same distance from it.
        let writes = [&refuted, &clean]
            .iter()
            .map(|n| hylla_storage::EmbeddingWrite {
                node_id: n.core.id.clone(),
                facet: hylla_storage::EmbeddingFacet::Content,
                expected_version_start: n.version.version_start,
                expected_content_fingerprint: n.core.content_fingerprint(),
                outcome: hylla_storage::EmbeddingOutcome::Embedded(
                    hylla_ingest::testing::expected_vector(),
                ),
            })
            .collect();
        storage
            .apply(make_changeset(
                scope.clone(),
                vec![refuted.clone(), clean.clone()],
            ))
            .await
            .expect("seed nodes");
        hylla_search::vector::apply_embedding_outcomes(storage.as_ref(), &scope, writes)
            .await
            .expect("seed embeddings");

        let raw = hylla_search::vector_search(
            storage.as_ref(),
            &hylla_ingest::testing::expected_vector(),
            std::num::NonZeroU32::new(8).expect("non-zero"),
            Some(&scope),
            VectorSearchMode::Exact,
        )
        .await
        .expect("raw top-k");
        assert_eq!(
            raw.iter().map(|h| h.id.clone()).collect::<Vec<_>>(),
            vec![refuted.core.id.clone(), clean.core.id.clone()],
            "control: unblended, the index serves the refuted node first"
        );
        assert_eq!(raw[0].score, raw[1].score, "control: equal distance");

        let page = api
            .search(SearchRequest {
                query: "anything".to_string(),
                scope: Some(scope),
                mode: Some(VectorMode { k: 8 }),
                ..Default::default()
            })
            .await
            .expect("vector search");
        assert_eq!(
            page.items.iter().map(|h| h.id.clone()).collect::<Vec<_>>(),
            vec![clean.core.id, refuted.core.id],
            "the refuted node is demoted by rank and still served"
        );
        assert!(page.items[1].score < page.items[0].score);
    }

    /// DL-320 item 4: vector mode over an artifact labelled structural-only
    /// refuses as a 400 naming it, instead of answering empty as if nothing
    /// matched. The control is the SAME artifact answering before the label,
    /// and keyword search still serving it after.
    #[tokio::test]
    async fn vector_mode_refuses_an_artifact_ingested_structural_only() {
        use hylla_test_support::fixtures::{make_changeset, make_node};

        let storage = embedding_store().await;
        let api = embedding_api(storage.clone()).await;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/fe-vector-structural", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let mut node = make_node(&artifact, "labelled", 1);
        node.core.content = Some("labelled body".into());
        storage
            .apply(make_changeset(scope.clone(), vec![node.clone()]))
            .await
            .expect("seed node");
        hylla_search::vector::apply_embedding_outcomes(
            storage.as_ref(),
            &scope,
            vec![hylla_storage::EmbeddingWrite {
                node_id: node.core.id.clone(),
                facet: hylla_storage::EmbeddingFacet::Content,
                expected_version_start: node.version.version_start,
                expected_content_fingerprint: node.core.content_fingerprint(),
                outcome: hylla_storage::EmbeddingOutcome::Embedded(
                    hylla_ingest::testing::expected_vector(),
                ),
            }],
        )
        .await
        .expect("seed embedding");
        let vector = || SearchRequest {
            query: "labelled".to_string(),
            scope: Some(scope.clone()),
            mode: Some(VectorMode { k: 4 }),
            ..Default::default()
        };
        let control = api.search(vector()).await.expect("unlabelled answers");
        assert!(!control.items.is_empty(), "control: vectors answered");

        storage
            .upsert_artifact(
                &artifact,
                &hylla_storage::ArtifactMeta {
                    display_name: "structural".into(),
                    latest_version: Snapshot::new(1),
                    split_label: None,
                    structural_only: true,
                },
            )
            .await
            .expect("label the artifact");
        let err = api
            .search(vector())
            .await
            .expect_err("a structural-only artifact must refuse vector mode");
        assert!(
            matches!(&err, FeError::StructuralOnlyArtifact { artifact: named } if *named == artifact.to_string()),
            "{err:?}"
        );
        assert_eq!(err.into_response().status(), StatusCode::BAD_REQUEST);

        let keyword = api
            .search(SearchRequest {
                query: "labelled".to_string(),
                scope: Some(scope),
                ..Default::default()
            })
            .await
            .expect("keyword search serves a structural-only artifact");
        assert!(!keyword.items.is_empty(), "keyword found nothing");
    }

    /// DL-320 item 4, NO SILENT CAPS: an UNSCOPED vector search over a corpus
    /// holding a structural-only artifact would answer from the embedded ones
    /// and silently leave that artifact out. It refuses instead, naming only
    /// the labelled artifact. The control is the same unscoped request
    /// answering before the label lands.
    #[tokio::test]
    async fn unscoped_vector_mode_refuses_a_corpus_holding_a_structural_only_artifact() {
        use hylla_test_support::fixtures::{make_changeset, make_node};

        let storage = embedding_store().await;
        let api = embedding_api(storage.clone()).await;
        let embedded =
            ArtifactRef::new("github.com/hylla-io/fe-unscoped-embedded", "main").unwrap();
        let structural =
            ArtifactRef::new("github.com/hylla-io/fe-unscoped-structural", "main").unwrap();
        for artifact in [&embedded, &structural] {
            let scope = Scope::Artifact(artifact.clone());
            let mut node = make_node(artifact, "labelled", 1);
            node.core.content = Some("labelled body".into());
            storage
                .apply(make_changeset(scope.clone(), vec![node.clone()]))
                .await
                .expect("seed node");
            storage
                .upsert_artifact(
                    artifact,
                    &hylla_storage::ArtifactMeta {
                        display_name: "fixture".into(),
                        latest_version: Snapshot::new(1),
                        split_label: None,
                        structural_only: false,
                    },
                )
                .await
                .expect("artifact metadata");
        }
        let embedded_scope = Scope::Artifact(embedded.clone());
        let mut node = make_node(&embedded, "labelled", 1);
        node.core.content = Some("labelled body".into());
        hylla_search::vector::apply_embedding_outcomes(
            storage.as_ref(),
            &embedded_scope,
            vec![hylla_storage::EmbeddingWrite {
                node_id: node.core.id.clone(),
                facet: hylla_storage::EmbeddingFacet::Content,
                expected_version_start: node.version.version_start,
                expected_content_fingerprint: node.core.content_fingerprint(),
                outcome: hylla_storage::EmbeddingOutcome::Embedded(
                    hylla_ingest::testing::expected_vector(),
                ),
            }],
        )
        .await
        .expect("seed embedding");
        let unscoped = |scope: Option<Scope>| SearchRequest {
            query: "labelled".to_string(),
            scope,
            mode: Some(VectorMode { k: 4 }),
            ..Default::default()
        };
        let control = api
            .search(unscoped(None))
            .await
            .expect("an unlabelled corpus answers");
        assert!(!control.items.is_empty(), "control: vectors answered");

        storage
            .upsert_artifact(
                &structural,
                &hylla_storage::ArtifactMeta {
                    display_name: "structural".into(),
                    latest_version: Snapshot::new(1),
                    split_label: None,
                    structural_only: true,
                },
            )
            .await
            .expect("label the artifact");
        for scope in [None, Some(Scope::Corpus)] {
            let err = api
                .search(unscoped(scope.clone()))
                .await
                .expect_err("a corpus holding a structural-only artifact must refuse");
            assert!(
                matches!(&err, FeError::StructuralOnlyInCorpus { artifacts } if *artifacts == vec![structural.to_string()]),
                "{scope:?}: {err:?}"
            );
            assert_eq!(err.into_response().status(), StatusCode::BAD_REQUEST);
        }
        let scoped = api
            .search(unscoped(Some(embedded_scope)))
            .await
            .expect("the embedded artifact still answers when scoped");
        assert!(!scoped.items.is_empty(), "scoped search found nothing");
    }

    /// Vector mode with NO declared embedding route refuses LOUDLY. The keyword
    /// leg would happily answer the same request, which is exactly the silent
    /// fallback this refusal exists to make impossible.
    #[tokio::test]
    async fn vector_mode_refuses_when_the_host_declared_no_embedding_route() {
        let api = LiveFeApi::new(store().await);
        let err = api
            .search(SearchRequest {
                query: "probe".to_string(),
                mode: Some(VectorMode { k: 4 }),
                ..Default::default()
            })
            .await
            .expect_err("no declaration means no vector answer");
        assert!(
            matches!(err, FeError::VectorModeUndeclaredEmbedding),
            "an undeclared route must refuse, never degrade to keyword: {err}"
        );
    }

    /// DL-161 EXEMPTION, read from rows: a zero-eligible ingest SUCCEEDS with a
    /// declared runtime and mints no vector. Over-rejection breaks the invariant
    /// exactly as badly as under-rejection, and a phantom row would break the
    /// count.
    #[tokio::test]
    async fn zero_eligible_ingest_succeeds_and_mints_no_vector_row() {
        let storage = embedding_store().await;
        let api = embedding_api(storage.clone()).await;
        let artifact = ArtifactRef::new("github.com/hylla-io/fe-zero-eligible", "main").unwrap();

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("manual.pdf"), b"%PDF-1.4\nnot parsed\n")
            .expect("write pdf");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");

        // The PDF has no reader on this host, so the call leaves it out: an
        // empty walk is the zero-eligible case.
        let summary = api
            .ingest_start(IngestRequest {
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: vec!["*.pdf".into()],
                repo,
                artifact: artifact.clone(),
                version: "0.0.1".into(),
            })
            .await
            .expect("a zero-eligible ingest is never refused");
        assert_eq!(
            summary.nodes_written, 1,
            "the artifact node is minted even when nothing is eligible (DL-348 item 2)"
        );
        assert_eq!(
            summary.embedded,
            Some(0),
            "configured pass, nothing eligible"
        );
        assert_eq!(
            persisted_vector_rows(storage.as_ref(), &artifact, 0).await,
            0,
            "no eligible content mints no vector"
        );
    }

    /// RECEIPT + WIRE CONTRACT (DL-161): `IngestSummary.embedded` is exactly
    /// `IngestReport::embedding.embedded()`, all THREE states, and serializes
    /// under the key `embedded`. Both halves are load-bearing: `Some(0)` is the
    /// DL-161 zero-eligible EXEMPTION and must stay a PASS, and the FE mirrors
    /// this DTO (`app/src/lib/hylla/types.ts`) so a key rename breaks it
    /// silently.
    #[test]
    fn ingest_summary_carries_the_skip_list_and_every_skipped_file() {
        use hylla_ingest::skiplist::{SkipList, SkipListReport};
        let skip_list = SkipListReport {
            declared: Some(Box::new(SkipList::shipped())),
        };
        let mut not_read = hylla_ingest::NotRead::default();
        not_read.push(
            hylla_ingest::NotReadReason::SkipList,
            "node_modules/x.js".into(),
        );
        let report = hylla_ingest::IngestReport {
            skip_list: skip_list.clone(),
            not_read,
            ..Default::default()
        };
        let summary = ingest_summary(report);
        assert_eq!(summary.skip_list, skip_list);
        let wire = serde_json::to_value(&summary).expect("serialize");
        assert_eq!(
            wire["not_read"]["groups"][0]["files"][0], "node_modules/x.js",
            "{wire}"
        );
        assert_eq!(
            wire["not_read"]["groups"][0]["reason"], "skip_list",
            "{wire}"
        );
        assert!(wire["skip_list"].get("skipped").is_none(), "{wire}");
    }

    #[test]
    fn ingest_summary_receipt_is_the_reports_embedded_count() {
        // No configured pass (`Vectorless`/`Unknown` both collapse to `None`).
        assert_eq!(
            ingest_summary(hylla_ingest::IngestReport::default()).embedded,
            None
        );

        // Configured pass, eligible content embedded. Constructed through the
        // manual `Deserialize` — the ONLY route to a `Completed` value from
        // outside `hylla-ingest` — so `validate_completed` proves the fixture
        // counts are self-consistent rather than merely asserted.
        let report = hylla_ingest::IngestReport {
            embedding: serde_json::from_value(serde_json::json!({
                "type": "completed",
                "nodes_seen": 3,
                "eligible_count": 3,
                "prepared_count": 3,
                "ineligible": [],
                "invalid_utf8": [],
                "embedded": 3,
                "rejected_over_cap": 0,
                "fallback_events": []
            }))
            .expect("self-consistent completed wire"),
            ..Default::default()
        };
        assert_eq!(ingest_summary(report).embedded, Some(3));

        // DL-161 EXEMPTION: configured pass, ZERO eligible content => Some(0).
        let report = hylla_ingest::IngestReport {
            embedding: serde_json::from_value(serde_json::json!({
                "type": "completed",
                "nodes_seen": 0,
                "eligible_count": 0,
                "prepared_count": 0,
                "ineligible": [],
                "invalid_utf8": [],
                "embedded": 0,
                "rejected_over_cap": 0,
                "fallback_events": []
            }))
            .expect("zero-eligible completed wire"),
            ..Default::default()
        };
        assert_eq!(ingest_summary(report).embedded, Some(0));

        // Exact key SET, not containment: a rename or an added key fails.
        let v = serde_json::to_value(ingest_summary(hylla_ingest::IngestReport::default()))
            .expect("to_value");
        let keys: Vec<&str> = v
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            vec![
                "files_walked",
                "files_ingested",
                "files_skipped",
                "nodes_written",
                "edges_written",
                "windows_closed",
                "embedded",
                "unserved_languages",
                "servers_without_ready_signal",
                "ignore_patterns",
                "files_ignored_by_call",
                "not_read",
                "skip_list",
            ]
        );
    }

    /// The stated cross-file gap reaches the FE wire. A projection that drops
    /// it leaves the viewer showing a complete-looking graph over a language
    /// whose edges do not exist.
    #[test]
    fn ingest_summary_names_every_unserved_language() {
        let report = hylla_ingest::IngestReport {
            files_walked: 2,
            unserved_languages: vec![hylla_ingest::UnservedLanguage {
                language: "ruby".to_owned(),
                files: 2,
            }],
            ..Default::default()
        };
        let v = serde_json::to_value(ingest_summary(report)).expect("to_value");
        assert_eq!(v["unserved_languages"][0]["language"], "ruby");
        assert_eq!(v["unserved_languages"][0]["files"], 2);
    }

    /// A server queried without a ready signal reaches the FE wire by language
    /// and command. A projection that drops it leaves the viewer showing a
    /// graph whose missing edges nothing explains.
    #[test]
    fn ingest_summary_names_every_server_without_a_ready_signal() {
        let report = hylla_ingest::IngestReport {
            files_walked: 1,
            servers_without_ready_signal: vec![hylla_ingest::ServerWithoutReadySignal {
                language: "python".to_owned(),
                command: "pyright-langserver".to_owned(),
            }],
            ..Default::default()
        };
        let v = serde_json::to_value(ingest_summary(report)).expect("to_value");
        assert_eq!(
            v["servers_without_ready_signal"],
            serde_json::json!([{"language": "python", "command": "pyright-langserver"}])
        );
    }
}
