//! `hylla_ingest` — the privileged, `full`-tier-only ingest tool.
//!
//! This module is a thin wire-shape translation over
//! [`hylla_ingest::IngestPipeline`]: it walks `repo`, structurally parses it,
//! and lands the batch through the storage port's sole `Storage::apply`
//! primitive — unchanged from `hylla-cli`'s own `cmd::ingest::run` (see that
//! module for the sibling CLI wiring this mirrors). Like the CLI, this tool
//! resolves `doc.pdfium_lib_path` from the `doc` settings row and binds
//! [`PdfiumDocLoader`](hylla_doc::PdfiumDocLoader) at that path when set. When the key is unset,
//! `doc_loader` stays `None` and a PDF the walk finds refuses the whole
//! ingest before any write, naming the setting and the ignore fix.
//!
//! `StorageAdapter` exists because [`hylla_ingest::IngestPipeline`] is
//! generic over an OWNED `S: Storage` (it stores the value directly, not
//! behind a `dyn`), while [`HyllaServer::storage`](crate::HyllaServer::storage) only ever hands out a
//! borrowed `&dyn hylla_storage::Storage`. A thin borrowing newtype closes
//! that gap the same way `tools::enrich::StorageAdapter` and
//! `tools::skill::StorageSource` already do for their own generic ports —
//! this module's version implements the FULL `Storage` port (rather than a
//! narrower capability trait) because `IngestPipeline` itself needs the full
//! port, not just a projection of it.
//!
//! Registry↔router gap this build unit closes: `hylla_ingest` was already
//! named in `crate::registry::REGISTRY` (so `tools/list`'s generated docs
//! already described it), but no `#[tool]` method backed it and
//! `HyllaServer::combined_tool_router` never summed an `ingest_tool_router`
//! term in — a client could see the tool advertised and then get a "no such
//! method" on `tools/call`. This module's `#[tool_router]` block plus the
//! `lib.rs` wiring closes that gap the same way the enrich/concept/skill
//! unit closed its own analogous one.

use std::num::NonZeroUsize;

use async_trait::async_trait;
use camino::Utf8PathBuf;
use futures::stream::BoxStream;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::{DocLoadError, PdfiumDocLoader};
use hylla_ingest::embedding::EmbeddingLowerError;
use hylla_ingest::pipeline::EmbeddingExecutionError;
use hylla_ingest::release::{NextSnapshotError, exact_release_mapping};
use hylla_ingest::skiplist::{SkipList, SkipListReport};
use hylla_ingest::{
    CallIgnore, CallIgnoreError, EmbeddingUnits, IngestError, IngestPipeline,
    LanguageServerMissing, LanguageServers, SkipReason, SkippedFile,
};
use hylla_ingest_host::{
    UnitDeclarationError, declared_embedding_units, declared_language_servers, declared_skip_list,
    shipped_attaching,
};
use hylla_model::release::{ReleaseStamp, SemverParseError, Version};
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, DriftFinding, Edge, EdgeQuery, Node, NodeId, NodeQuery,
    Page, Scope, SearchHit, SearchQuery, Snapshot,
};
use hylla_storage::{ArtifactMeta, Storage, StorageError, VectorIndex};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;
use crate::prompt_profile::{ProfileResolveError, SUMMARIZE_ACTION};

/// Every `hylla_ingest` failure mode.
#[derive(Debug, thiserror::Error)]
pub(crate) enum IngestToolError {
    /// `ArtifactRef::new` rejected an empty `artifact_id`.
    #[error(transparent)]
    InvalidArtifactRef(#[from] hylla_model::ModelError),
    /// The checkout at `repo` named no branch (a detached `HEAD`, a `HEAD`
    /// on a tag), git would not open it, or the call sent another branch.
    #[error(transparent)]
    CheckoutArtifact(hylla_ingest::CheckoutArtifactError),
    /// The underlying `hylla-ingest` pipeline failed (walk, forward-only
    /// guard, per-file build, or the batch apply/artifact-upsert).
    ///
    /// BOXED: `IngestError<DocLoadError>` is this enum's size floor and alone
    /// pushes every `Result<_, IngestToolError>` over `clippy::result_large_err`
    /// — the cold error path pays one allocation instead of every `Ok` return
    /// paying the width. The hand-written [`From`] below replaces `#[from]`
    /// (which would derive `From<Box<_>>` and force every caller to box first),
    /// so `?` on a bare `IngestError` still converts unchanged.
    #[error(transparent)]
    Ingest(Box<IngestError<DocLoadError>>),
    /// `doc.pdfium_lib_path` was set but binding the native pdfium library
    /// at that path failed.
    #[error(transparent)]
    DocLoaderBind(#[from] DocLoadError),
    /// Resolving `doc.pdfium_lib_path` from the config cascade failed for a
    /// reason OTHER than the key being unset (unset resolves to `Ok(None)`
    /// via `Cascade::resolve_optional` and is not an error at all).
    #[error(transparent)]
    Config(#[from] hylla_config::ConfigError),
    /// A declared `doc.pdf_gate` cap does not fit this platform's widths.
    #[error(transparent)]
    PdfGateCaps(#[from] hylla_doc::PdfGateCapsError),
    /// The settings.db rows declaring the `doc.pdf_gate` caps could not be read.
    #[error("read the declared doc.pdf_gate caps from settings.db: {0}")]
    PdfGateDeclaration(#[source] hylla_settings::SettingsError),
    /// A storage read (`get_artifact`, for the auto ingest-count snapshot) or
    /// the write-once snapshot↔version mapping record failed.
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// Deriving the committed ingest snapshot overflowed the band (only at an
    /// astronomically large ingest count) — typed via the domain model, never a
    /// silent `i64` wrap.
    #[error(transparent)]
    SnapshotDerive(hylla_model::ModelError),
    /// The caller's `version` release string was not a decimal-encodable
    /// `major.minor.patch`. Parsed UP-FRONT (before any ingest write) via the
    /// shared [`Version::parse_semver`] — the exact encoding `hylla-cli` uses —
    /// so a malformed identity leaves NO committed band and NO mapping row, and
    /// a well-formed one records byte-identically to a CLI ingest (one encoding
    /// per `snapshot_versions.version` column; else the V4 range resolver
    /// mis-orders mixed encodings).
    #[error(transparent)]
    ReleaseVersion(#[from] SemverParseError),
    /// [`IngestMode::Full`] was asked for — including by OMITTING `mode`, which
    /// is what makes `full` the default rather than an opt-in. Summaries are
    /// generated by spawned harness agents, and this crate takes no harness or
    /// runtime edge (that edge is FORBIDDEN, not merely absent), so no
    /// enrichment route exists here to reach. The only alternative to refusing
    /// is running the structural tiers and reporting success, which is a
    /// summary-less graph a caller cannot distinguish on the wire from a
    /// summarized one. Refused BEFORE any snapshot is derived, so the corpus is
    /// untouched.
    #[error(
        "hylla_ingest cannot serve mode `full`: this MCP surface has no enrichment route, so \
         summaries cannot be produced here and nothing was ingested. Declare \
         `mode: \"embeddings\"` (structural + embeddings) or `mode: \"structural\"` to ingest \
         without summaries."
    )]
    EnrichmentUnavailable,
    #[error("request trace requires both request_trace_path and request_trace_capacity")]
    RequestTraceDeclaration,
    /// The declared language servers could not be read from settings.db.
    #[error("read the declared language servers ingest detects: {0}")]
    LanguageServerDeclarations(#[source] hylla_settings::SettingsError),
    /// The per-language unit declaration deciding what is embedded could not
    /// be read from settings.db.
    #[error("read the declared per-language embedding units: {0}")]
    UnitDeclarations(#[source] UnitDeclarationError),
    /// The declared skip list could not be read, or its row is malformed.
    /// Raised before any write.
    #[error("read the declared ingest skip list: {0}")]
    SkipList(#[source] hylla_settings::SkipListReadError),
    /// The declared prompt profile did not resolve. Raised before any write.
    #[error(transparent)]
    PromptProfile(#[from] ProfileResolveError),
    /// A declared ignore pattern is not gitignore syntax. Raised before any
    /// read.
    #[error(transparent)]
    CallIgnore(#[from] CallIgnoreError),
    /// The checkout this ingest's root-relative path ids resolve against could
    /// not be canonicalized or recorded. LOUD, not best-effort: without the row
    /// every later GDD leg on this artifact refuses with
    /// `ArtifactRootUnknown`, and a success returned here would tell the caller
    /// an artifact is editable when it is not.
    #[error("record the checkout this artifact's path ids are relative to: {0}")]
    ArtifactRoot(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The declared profile could not be recorded against the artifact. LOUD:
    /// enrichment reads the profile from that row, so a success returned here
    /// would summarize this corpus with no profile at all.
    #[error("record the prompt profile this artifact is summarized under: {0}")]
    ArtifactProfile(#[source] hylla_settings::SettingsError),
    /// A profile was declared to a server holding no settings.db, which is
    /// where profiles and their bodies live. Refused rather than ignored: a
    /// declaration nobody can read is not a declaration that was honoured.
    #[error(
        "prompt profile {profile:?} was declared, but this server holds no settings.db to \
         resolve it against, so nothing was ingested"
    )]
    PromptProfileUnresolvable {
        /// The raw declaration.
        profile: String,
    },
    /// The declared per-ingest size is one no piece could ever be embedded at.
    /// Raised before any snapshot is derived, so the corpus is untouched.
    #[error(transparent)]
    SplitSizeAboveModelCap(#[from] hylla_ingest::SplitSizeError),
    /// Neither the call nor the host named where blobs go. Refused rather than
    /// falling back to a path under the process's working directory, which is
    /// whatever checkout the server happens to run from.
    #[error(
        "hylla_ingest has nowhere to store blobs: pass `blob_root`, or run a server whose host \
         resolved its data dir. Nothing was ingested."
    )]
    BlobRootUndeclared,
    /// Mode `embeddings` reached a server that cannot embed. Raised before any
    /// read, so the corpus is untouched; mode `structural` still serves.
    #[error(transparent)]
    EmbeddingUnavailable(#[from] crate::EmbeddingUnavailable),
}

/// The typed refusal as JSON-RPC error `data`, so a client reads the install
/// hint as a field rather than parsing the message.
fn language_server_missing_data(missing: &LanguageServerMissing) -> serde_json::Value {
    let mut data = serde_json::to_value(missing).expect("LanguageServerMissing serializes");
    data["type"] = serde_json::Value::from("language_server_missing");
    data
}

/// A typed refusal as JSON-RPC error `data`, tagged with `kind`.
fn typed_data(kind: &str, refusal: &impl serde::Serialize) -> serde_json::Value {
    let mut data = serde_json::to_value(refusal).expect("a refusal serializes");
    data["type"] = serde_json::Value::from(kind);
    data
}

/// Boxes at the conversion boundary so `?` on a bare
/// `IngestError<DocLoadError>` still works after the size fix above.
impl From<IngestError<DocLoadError>> for IngestToolError {
    fn from(err: IngestError<DocLoadError>) -> Self {
        Self::Ingest(Box::new(err))
    }
}

/// Every ingest failure is a protocol error, but the CODE decides whose
/// problem the client reports. `internal_error` says the server broke and
/// clients render it opaquely, which would swallow the refusal's pasteable
/// `hylla ingest abandon` remedy — the one thing the operator needs. A
/// checkpoint this build cannot read is caller-resolvable state, so it
/// carries `invalid_params` instead. Checkpoint reads reach here wrapped by
/// the pipeline's stage variants, so the storage cause is unwrapped before
/// classification rather than matched at the top level.
impl From<IngestToolError> for rmcp::ErrorData {
    fn from(err: IngestToolError) -> Self {
        let err = match err {
            IngestToolError::Ingest(inner) => match *inner {
                IngestError::IngestAndRequestTrace { primary, trace } => {
                    let mut classified = Self::from(IngestToolError::Ingest(primary));
                    classified.message =
                        format!("{}; additionally, {trace}", classified.message).into();
                    return classified;
                }
                conflict @ IngestError::InterruptedConflict { .. } => {
                    return Self::invalid_request(conflict.to_string(), None);
                }
                other => IngestToolError::Ingest(Box::new(other)),
            },
            other => other,
        };
        let storage_cause = match &err {
            IngestToolError::Storage(source) => Some(source),
            IngestToolError::Ingest(inner) => match inner.as_ref() {
                IngestError::ReadCheckpoint(source)
                | IngestError::ReadCheckpointBase(source)
                | IngestError::CheckpointApply(source)
                | IngestError::CheckpointFinalize(source) => Some(source),
                _ => None,
            },
            _ => None,
        };
        if let IngestToolError::EmbeddingUnavailable(unavailable) = &err {
            return unavailable.error_data();
        }
        let message = err.to_string();
        // The mode refusal is caller-resolvable state for the same reason a
        // wedged checkpoint is: the message carries the exact declaration that
        // fixes it, and `internal_error` renders opaquely.
        if matches!(err, IngestToolError::EnrichmentUnavailable) {
            return rmcp::ErrorData::invalid_params(message, None);
        }
        // A refused profile is fixed by the caller — create the profile, write
        // the missing body, or correct the spelling — and the message already
        // names which. A store or taxonomy fault under the same gate is not.
        match &err {
            IngestToolError::PromptProfile(inner) if inner.is_declaration_refusal() => {
                return rmcp::ErrorData::invalid_params(message, None);
            }
            // The caller fixes these: check a branch out, or leave out a
            // branch an older agent sent. A git folder it cannot read is not.
            IngestToolError::CheckoutArtifact(
                hylla_ingest::CheckoutArtifactError::DetachedHead { .. }
                | hylla_ingest::CheckoutArtifactError::NotOnABranch { .. }
                | hylla_ingest::CheckoutArtifactError::SentBranchDiffers { .. },
            ) => {
                return rmcp::ErrorData::invalid_params(message, None);
            }
            IngestToolError::RequestTraceDeclaration
            | IngestToolError::PromptProfileUnresolvable { .. }
            | IngestToolError::CallIgnore(_)
            | IngestToolError::BlobRootUndeclared => {
                return rmcp::ErrorData::invalid_params(message, None);
            }
            // A malformed stored row is fixed by rewriting it, and the message
            // names the key; a failed read is not the caller's.
            IngestToolError::SkipList(hylla_settings::SkipListReadError::Declaration(_)) => {
                return rmcp::ErrorData::invalid_params(message, None);
            }
            // A per-call split size is the caller's declaration, and each
            // message names the declaration that makes it apply.
            IngestToolError::SplitSizeAboveModelCap(_) => {
                return rmcp::ErrorData::invalid_params(message, None);
            }
            _ => {}
        }
        if let IngestToolError::Ingest(inner) = &err
            && let IngestError::RequestTrace(trace) = inner.as_ref()
        {
            use hylla_ingest::lsp::trace::TraceFailureKind;
            return match trace.kind {
                TraceFailureKind::DestinationExists
                | TraceFailureKind::InvalidPath
                | TraceFailureKind::InvalidCapacity => {
                    rmcp::ErrorData::invalid_params(message, None)
                }
                TraceFailureKind::Open
                | TraceFailureKind::Write
                | TraceFailureKind::Sync
                | TraceFailureKind::ChannelFull
                | TraceFailureKind::ChannelClosed
                | TraceFailureKind::WriterTask => rmcp::ErrorData::internal_error(message, None),
            };
        }
        if let IngestToolError::Ingest(inner) = &err
            && let Some(missing) = inner.missing_server_executable()
        {
            return rmcp::ErrorData::invalid_params(
                message,
                Some(typed_data("missing_server_executable", missing)),
            );
        }
        // An absent server is fixed by installing it, which the caller does.
        if let IngestToolError::Ingest(inner) = &err
            && let IngestError::LanguageServerMissing(missing) = inner.as_ref()
        {
            return rmcp::ErrorData::invalid_params(
                message,
                Some(language_server_missing_data(missing)),
            );
        }
        // Fixed by the caller's ignore list or a different declaration; the
        // full file lists ride as data, the message stays short.
        if let IngestToolError::Ingest(inner) = &err {
            match inner.as_ref() {
                IngestError::Unparseable(refusal) => {
                    return rmcp::ErrorData::invalid_params(
                        message,
                        Some(typed_data("unparseable", refusal)),
                    );
                }
                IngestError::UnsupportedLanguage(refusal) => {
                    return rmcp::ErrorData::invalid_params(
                        message,
                        Some(typed_data("unsupported_language", refusal)),
                    );
                }
                IngestError::Refused(refusal) => {
                    return rmcp::ErrorData::invalid_params(
                        message,
                        Some(typed_data("refused", refusal.as_ref())),
                    );
                }
                IngestError::TypeDoesNotCover(refusal) => {
                    return rmcp::ErrorData::invalid_params(
                        message,
                        Some(typed_data("type_does_not_cover", refusal)),
                    );
                }
                IngestError::TypeSplitMismatch(refusal) => {
                    return rmcp::ErrorData::invalid_params(
                        message,
                        Some(typed_data("type_split_mismatch", refusal)),
                    );
                }
                // The caller ends the session (commit or abandon), and the
                // message names both; the band it holds rides as data.
                IngestError::EditSessionOpen(refusal) => {
                    return rmcp::ErrorData::invalid_params(
                        message,
                        Some(typed_data("edit_session_open", refusal)),
                    );
                }
                // The file, the ignore list or the declared size fixes each of
                // these, and every message names the file and the fix.
                IngestError::TextRoute(_)
                | IngestError::Split(_)
                | IngestError::Build(hylla_ingest::RunFileError::DocLoad(
                    hylla_ingest::builder::docload::DocLoadBuildError::Chunk { .. },
                )) => {
                    return rmcp::ErrorData::invalid_params(message, None);
                }
                _ => {}
            }
        }
        // Over-cap content is fixed by the caller — a larger declared cap or
        // smaller content — so the offending node list must reach them.
        if let IngestToolError::Ingest(inner) = &err
            && let IngestError::EmbeddingAfterReconcile {
                source:
                    EmbeddingExecutionError::Preflight(stage) | EmbeddingExecutionError::Lower(stage),
                ..
            } = inner.as_ref()
            && matches!(
                stage.as_ref(),
                EmbeddingLowerError::OverCapRefused { .. }
                    | EmbeddingLowerError::SplitDeferred { .. }
                    | EmbeddingLowerError::CarriedSummaryOverCap { .. }
            )
        {
            return rmcp::ErrorData::invalid_params(message, None);
        }
        match storage_cause {
            Some(StorageError::IngestPayloadVersionUnsupported { .. }) => {
                rmcp::ErrorData::invalid_params(message, None)
            }
            _ => rmcp::ErrorData::internal_error(message, None),
        }
    }
}

/// Wraps `Arc<dyn hylla_storage::Storage>` (what
/// [`HyllaServer::storage_arc`] clones out) as an OWNED, `'static` value
/// implementing the full [`Storage`] port — see the module doc for why
/// [`hylla_ingest::IngestPipeline`] needs this rather than a `dyn Storage`
/// directly, plus its E2 fan-out requires a `'static` storage handle it can
/// share across spawned build workers.
struct StorageAdapter(std::sync::Arc<dyn Storage>);

#[async_trait]
impl Storage for StorageAdapter {
    async fn ensure_schema(&self) -> Result<(), StorageError> {
        self.0.ensure_schema().await
    }

    fn board_format(&self) -> Option<hylla_storage::BoardFormat> {
        self.0.board_format()
    }

    async fn upsert_artifact(&self, r: &ArtifactRef, m: &ArtifactMeta) -> Result<(), StorageError> {
        self.0.upsert_artifact(r, m).await
    }

    async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, StorageError> {
        self.0.get_artifact(r).await
    }

    async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), StorageError> {
        self.0.delete_artifact(r).await
    }

    async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError> {
        self.0.list_artifacts().await
    }

    async fn ingest_checkpoint(
        &self,
        r: &ArtifactRef,
    ) -> Result<Option<hylla_storage::IngestCheckpoint>, StorageError> {
        // MUST forward: the whole checkpoint protocol is DEFAULTED fail-loud on the
        // trait, so this wrapper COMPILES while inheriting
        // `IngestCheckpointUnsupported` and detonates at RUNTIME on the very first
        // pipeline read. `IngestPipeline` reaches the real adapter only through this
        // newtype, so a missing forward here silently uninstalls durable ingest.
        self.0.ingest_checkpoint(r).await
    }

    async fn ingest_is_applied(&self, r: &ArtifactRef) -> Result<bool, StorageError> {
        self.0.ingest_is_applied(r).await
    }

    async fn artifact_mutation_epoch(&self, r: &ArtifactRef) -> Result<u64, StorageError> {
        // Forwarded for the same reason; the inner adapter owns the real durable
        // epoch. Inheriting the default (or fabricating a zero) would reopen the
        // pre-application planning race the epoch exists to close.
        self.0.artifact_mutation_epoch(r).await
    }

    async fn apply_ingest_candidate(
        &self,
        request: hylla_storage::IngestCandidateApply,
    ) -> Result<hylla_storage::IngestCandidateOutcome, StorageError> {
        self.0.apply_ingest_candidate(request).await
    }

    async fn finalize_ingest_candidate(
        &self,
        request: hylla_storage::IngestFinalize,
    ) -> Result<hylla_storage::IngestFinalizeOutcome, StorageError> {
        self.0.finalize_ingest_candidate(request).await
    }

    async fn abandon_ingest_candidate(
        &self,
        r: &ArtifactRef,
        candidate: Snapshot,
    ) -> Result<hylla_storage::IngestCheckpoint, StorageError> {
        // Forwarded to keep the OPERATOR ESCAPE reachable through the wrapper: a
        // crash between the two protocol transactions strands an `Applied` row that
        // blocks every ordinary artifact mutation, and this newtype is the only
        // handle the MCP ingest path holds.
        self.0.abandon_ingest_candidate(r, candidate).await
    }

    async fn advance_artifact_latest_version(
        &self,
        r: &ArtifactRef,
        candidate: hylla_model::Snapshot,
    ) -> Result<ArtifactMeta, StorageError> {
        // Explicit forward (F-D1 M2): the trait default is now fail-loud
        // `ArtifactAdvanceUnsupported`, so this wrapper MUST delegate to the inner
        // real adapter (which the D1b band-advance callers reach through it) — the
        // old inlined non-atomic default would otherwise be silently inherited.
        self.0.advance_artifact_latest_version(r, candidate).await
    }

    async fn record_snapshot_version(
        &self,
        r: &ArtifactRef,
        mapping: &hylla_storage::SnapshotVersion,
    ) -> Result<(), StorageError> {
        self.0.record_snapshot_version(r, mapping).await
    }

    async fn snapshot_versions(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<hylla_storage::SnapshotVersion>, StorageError> {
        self.0.snapshot_versions(r).await
    }

    async fn snapshot_time(
        &self,
        scope: &Scope,
        snapshot: Snapshot,
    ) -> Result<Option<hylla_storage::SnapshotTime>, StorageError> {
        self.0.snapshot_time(scope, snapshot).await
    }

    async fn row_window_times(
        &self,
        uuid: &str,
    ) -> Result<Option<hylla_storage::RowWindowTimes>, StorageError> {
        self.0.row_window_times(uuid).await
    }

    async fn node_windows(
        &self,
        scope: &Scope,
        id: &NodeId,
    ) -> Result<Vec<hylla_storage::RowWindowTimes>, StorageError> {
        self.0.node_windows(scope, id).await
    }

    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        self.0.apply(cs).await
    }

    async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: hylla_storage::CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        self.0.apply_cas(cs, expect).await
    }

    async fn apply_cas_forward(
        &self,
        cs: ChangeSet,
        expect: hylla_storage::CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        self.0.apply_cas_forward(cs, expect).await
    }

    async fn apply_forward(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        self.0.apply_forward(cs).await
    }

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        self.0.get_node(scope, id).await
    }

    async fn get_node_at(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: hylla_model::Snapshot,
    ) -> Result<Node, StorageError> {
        self.0.get_node_at(scope, id, at).await
    }

    async fn get_node_pairs(
        &self,
        scope: &Scope,
        pairs: &[(NodeId, hylla_model::Snapshot)],
    ) -> Result<Vec<Result<Node, StorageError>>, StorageError> {
        self.0.get_node_pairs(scope, pairs).await
    }

    async fn work_recipient_removals(
        &self,
        scope: &Scope,
        card: &NodeId,
        at: hylla_model::Snapshot,
    ) -> Result<Vec<Vec<String>>, StorageError> {
        self.0.work_recipient_removals(scope, card, at).await
    }

    async fn work_card_facts_of(
        &self,
        scope: &Scope,
        cards: &hylla_storage::WorkCardSelection,
        at: hylla_model::Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardFacts>, StorageError> {
        self.0.work_card_facts_of(scope, cards, at).await
    }

    async fn work_card_orders_in(
        &self,
        scope: &Scope,
        columns: &[String],
        at: hylla_model::Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardOrder>, StorageError> {
        self.0.work_card_orders_in(scope, columns, at).await
    }

    async fn work_card_places(
        &self,
        scope: &Scope,
        at: hylla_model::Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardPlace>, StorageError> {
        self.0.work_card_places(scope, at).await
    }

    fn work_addressed_ids(
        &self,
        scope: Scope,
        at: hylla_model::Snapshot,
        recipients: Vec<String>,
    ) -> BoxStream<'_, Result<NodeId, StorageError>> {
        self.0.work_addressed_ids(scope, at, recipients)
    }

    fn work_pending_request_ids(
        &self,
        scope: Scope,
        at: hylla_model::Snapshot,
    ) -> BoxStream<'_, Result<NodeId, StorageError>> {
        self.0.work_pending_request_ids(scope, at)
    }

    fn nodes_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: hylla_model::Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.0.nodes_by_ids_at(scope, ids, at)
    }

    fn node_versions_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: hylla_model::Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.0.node_versions_by_ids_at(scope, ids, at)
    }

    fn node_labels_by_ids(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        snapshot: Option<hylla_model::SnapshotPredicate>,
    ) -> BoxStream<'_, Result<hylla_storage::NodeLabelRow, StorageError>> {
        self.0.node_labels_by_ids(scope, ids, snapshot)
    }

    fn work_validation_nodes_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: hylla_model::Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.0.work_validation_nodes_at(scope, ids, at)
    }

    fn edges_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        incoming: bool,
        kinds: &[String],
        at: hylla_model::Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.0.edges_by_ids_at(scope, ids, incoming, kinds, at)
    }

    async fn admit_work_embedding_job(
        &self,
        scope: &ArtifactRef,
        declaration: &hylla_storage::WorkEmbeddingDeclarationId,
    ) -> Result<hylla_storage::WorkEmbeddingJob, StorageError> {
        self.0.admit_work_embedding_job(scope, declaration).await
    }

    async fn claim_work_embedding_job(
        &self,
        job_uuid: &str,
        owner_uuid: &str,
        lease: hylla_storage::WorkEmbeddingJobLease,
    ) -> Result<hylla_storage::WorkEmbeddingJobFence, StorageError> {
        self.0
            .claim_work_embedding_job(job_uuid, owner_uuid, lease)
            .await
    }

    async fn renew_work_embedding_job(
        &self,
        fence: &hylla_storage::WorkEmbeddingJobFence,
        lease: hylla_storage::WorkEmbeddingJobLease,
    ) -> Result<hylla_storage::WorkEmbeddingJobFence, StorageError> {
        self.0.renew_work_embedding_job(fence, lease).await
    }

    async fn validate_work_embedding_job_fence(
        &self,
        fence: &hylla_storage::WorkEmbeddingJobFence,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        self.0
            .validate_work_embedding_job_fence(fence, now_ms)
            .await
    }

    async fn checkpoint_work_embedding_result(
        &self,
        fence: &hylla_storage::WorkEmbeddingJobFence,
        batch: hylla_storage::WorkEmbeddingAcceptedBatch,
        now_ms: i64,
    ) -> Result<hylla_storage::WorkEmbeddingJobResult, StorageError> {
        self.0
            .checkpoint_work_embedding_result(fence, batch, now_ms)
            .await
    }

    async fn publish_work_embedding_accepted_attempt(
        &self,
        fence: &hylla_storage::WorkEmbeddingJobFence,
        attempt_uuid: &str,
        scope: &ArtifactRef,
        declaration: &hylla_storage::WorkEmbeddingDeclarationId,
        now_ms: i64,
    ) -> Result<hylla_storage::WorkEmbeddingJobResult, StorageError> {
        self.0
            .publish_work_embedding_accepted_attempt(
                fence,
                attempt_uuid,
                scope,
                declaration,
                now_ms,
            )
            .await
    }

    async fn work_embedding_result(
        &self,
        fence: &hylla_storage::WorkEmbeddingJobFence,
        attempt_uuid: &str,
        now_ms: i64,
    ) -> Result<Option<hylla_storage::WorkEmbeddingJobResult>, StorageError> {
        self.0
            .work_embedding_result(fence, attempt_uuid, now_ms)
            .await
    }

    async fn ensure_work_receipt_schema(&self) -> Result<(), StorageError> {
        self.0.ensure_work_receipt_schema().await
    }

    async fn work_receipt_projection_state(
        &self,
        scope: &Scope,
    ) -> Result<hylla_storage::WorkReceiptProjectionState, StorageError> {
        self.0.work_receipt_projection_state(scope).await
    }

    async fn work_addressed_projection_state(
        &self,
        scope: &Scope,
    ) -> Result<hylla_storage::WorkReceiptProjectionState, StorageError> {
        self.0.work_addressed_projection_state(scope).await
    }
    async fn publish_work_addressed_routes(
        &self,
        scope: &Scope,
        generation: i64,
        routes: &[hylla_storage::WorkAddressedRoute],
    ) -> Result<bool, StorageError> {
        self.0
            .publish_work_addressed_routes(scope, generation, routes)
            .await
    }
    async fn apply_work_addressed_forward(
        &self,
        cs: ChangeSet,
        expect: hylla_storage::CasExpectation,
        routes: &[hylla_storage::WorkAddressedRoute],
    ) -> Result<hylla_model::ApplyReport, StorageError> {
        self.0
            .apply_work_addressed_forward(cs, expect, routes)
            .await
    }

    async fn publish_work_receipt_routes(
        &self,
        scope: &Scope,
        generation: i64,
        routes: &[hylla_storage::WorkReceiptRoute],
    ) -> Result<bool, StorageError> {
        self.0
            .publish_work_receipt_routes(scope, generation, routes)
            .await
    }

    async fn apply_work_receipts_forward(
        &self,
        cs: ChangeSet,
        expect: hylla_storage::CasExpectation,
        routes: &[hylla_storage::WorkReceiptRoute],
    ) -> Result<hylla_model::ApplyReport, StorageError> {
        self.0.apply_work_receipts_forward(cs, expect, routes).await
    }

    fn work_receipt_edges_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        recipients: &[String],
        at: hylla_model::Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.0.work_receipt_edges_at(scope, ids, recipients, at)
    }

    async fn stamp_work_receipts(
        &self,
        scope: &Scope,
        stamps: &[hylla_storage::WorkReceiptStamp],
    ) -> Result<hylla_storage::WorkReceiptStamped, StorageError> {
        self.0.stamp_work_receipts(scope, stamps).await
    }

    fn work_receipts_of_items(
        &self,
        scope: &Scope,
        items: &[NodeId],
    ) -> BoxStream<'_, Result<hylla_storage::WorkReceiptRow, StorageError>> {
        self.0.work_receipts_of_items(scope, items)
    }

    fn work_receipts_of_recipients(
        &self,
        scope: &Scope,
        recipients: &[String],
    ) -> BoxStream<'_, Result<hylla_storage::WorkReceiptRow, StorageError>> {
        self.0.work_receipts_of_recipients(scope, recipients)
    }

    fn work_receipts_changed_since(
        &self,
        scope: &Scope,
        since: hylla_model::Snapshot,
    ) -> BoxStream<'_, Result<hylla_storage::WorkReceiptRow, StorageError>> {
        self.0.work_receipts_changed_since(scope, since)
    }

    async fn work_changes_since(
        &self,
        scope: &Scope,
        recipients: &[String],
        since: hylla_model::Snapshot,
        limit: std::num::NonZeroU32,
    ) -> Result<hylla_storage::WorkChanges, StorageError> {
        self.0
            .work_changes_since(scope, recipients, since, limit)
            .await
    }

    async fn lean_board_write(
        &self,
        scope: &Scope,
        write: &hylla_storage::LeanBoardWrite,
    ) -> Result<hylla_storage::LeanBoardWritten, StorageError> {
        self.0.lean_board_write(scope, write).await
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        self.0.nodes(q)
    }

    async fn nodes_page(
        &self,
        q: NodeQuery,
        limit: std::num::NonZeroU32,
        after: Option<hylla_model::Cursor>,
    ) -> Result<Page<Node>, StorageError> {
        self.0.nodes_page(q, limit, after).await
    }

    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.0.edges(q)
    }

    async fn edges_page(
        &self,
        q: EdgeQuery,
        limit: std::num::NonZeroU32,
        after: Option<hylla_model::Cursor>,
    ) -> Result<Page<Edge>, StorageError> {
        self.0.edges_page(q, limit, after).await
    }

    async fn dep_drift(&self, r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError> {
        self.0.dep_drift(r).await
    }

    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
        self.0.search(q).await
    }

    async fn keyword_prefix_ids(
        &self,
        scope: &Scope,
        prefix: &str,
        at: hylla_model::Snapshot,
    ) -> Result<Vec<hylla_model::NodeId>, StorageError> {
        self.0.keyword_prefix_ids(scope, prefix, at).await
    }

    async fn keyword_terms_at(
        &self,
        scope: &Scope,
        words: &[String],
        prefix: Option<&str>,
        at: hylla_model::Snapshot,
    ) -> Result<Option<Vec<hylla_storage::KeywordTerm>>, StorageError> {
        self.0.keyword_terms_at(scope, words, prefix, at).await
    }

    async fn keyword_hits_of(
        &self,
        q: SearchQuery,
        rows: &[hylla_model::NodeId],
    ) -> Result<Vec<SearchHit>, StorageError> {
        self.0.keyword_hits_of(q, rows).await
    }

    async fn keyword_terms_of(
        &self,
        scope: &Scope,
        words: &[String],
        rows: &[hylla_model::NodeId],
        at: hylla_model::Snapshot,
    ) -> Result<Option<Vec<hylla_storage::KeywordTerm>>, StorageError> {
        self.0.keyword_terms_of(scope, words, rows, at).await
    }

    async fn work_entry_hits(
        &self,
        scope: &Scope,
        whole: &[String],
        prefix: Option<&str>,
        at: hylla_model::Snapshot,
        offered: std::sync::Arc<std::collections::HashSet<hylla_model::NodeId>>,
        want: u32,
        skip: u64,
    ) -> Result<hylla_storage::WorkEntryWalk, StorageError> {
        self.0
            .work_entry_hits(scope, whole, prefix, at, offered, want, skip)
            .await
    }

    async fn latest_open_snapshot(&self, scope: &Scope) -> Result<i64, StorageError> {
        self.0.latest_open_snapshot(scope).await
    }

    async fn graph_head(
        &self,
        scope: Option<Scope>,
    ) -> Result<hylla_storage::GraphHead, StorageError> {
        self.0.graph_head(scope).await
    }

    async fn visit_graph(
        &self,
        artifact: &ArtifactRef,
        at: Snapshot,
        visitor: std::sync::Arc<dyn hylla_storage::GraphVisitor>,
    ) -> Result<(), StorageError> {
        self.0.visit_graph(artifact, at, visitor).await
    }

    async fn node_counts(
        &self,
        q: NodeQuery,
    ) -> Result<Vec<hylla_storage::NodeKindCount>, StorageError> {
        self.0.node_counts(q).await
    }

    async fn edge_counts(
        &self,
        q: EdgeQuery,
    ) -> Result<Vec<hylla_storage::EdgeLabelCount>, StorageError> {
        self.0.edge_counts(q).await
    }

    fn graph_nodes(
        &self,
        q: NodeQuery,
    ) -> BoxStream<'_, Result<hylla_storage::GraphNodeRow, StorageError>> {
        self.0.graph_nodes(q)
    }

    fn graph_edges(
        &self,
        q: EdgeQuery,
    ) -> BoxStream<'_, Result<hylla_storage::GraphEdgeRow, StorageError>> {
        self.0.graph_edges(q)
    }

    async fn high_water(&self, scope: &Scope) -> Result<hylla_model::Snapshot, StorageError> {
        self.0.high_water(scope).await
    }

    async fn record_external_facts(
        &self,
        facts: &[hylla_storage::ExternalFact],
    ) -> Result<(), StorageError> {
        self.0.record_external_facts(facts).await
    }

    async fn list_external_facts(
        &self,
        doi: &str,
    ) -> Result<Vec<hylla_storage::ExternalFact>, StorageError> {
        self.0.list_external_facts(doi).await
    }

    async fn record_doi_binding(
        &self,
        doi: &str,
        scope: &Scope,
        node_id: &NodeId,
    ) -> Result<(), StorageError> {
        self.0.record_doi_binding(doi, scope, node_id).await
    }

    async fn doi_bindings(
        &self,
        doi: &str,
    ) -> Result<Vec<hylla_storage::DoiBinding>, StorageError> {
        self.0.doi_bindings(doi).await
    }

    async fn record_activation(
        &self,
        ids: &[NodeId],
        snapshot: Snapshot,
    ) -> Result<(), StorageError> {
        self.0.record_activation(ids, snapshot).await
    }

    async fn activations(
        &self,
        ids: &[NodeId],
    ) -> Result<std::collections::HashMap<NodeId, hylla_storage::Activation>, StorageError> {
        self.0.activations(ids).await
    }

    async fn total_retrievals(&self) -> Result<u64, StorageError> {
        self.0.total_retrievals().await
    }

    async fn apply_enrichment_submit(
        &self,
        changes: ChangeSet,
        expect: hylla_storage::CasExpectation,
        summary_embedding: Vec<f32>,
    ) -> Result<ApplyReport, StorageError> {
        self.0
            .apply_enrichment_submit(changes, expect, summary_embedding)
            .await
    }

    async fn apply_concept_refine(
        &self,
        write: hylla_storage::ConceptRefineWrite,
    ) -> Result<ApplyReport, StorageError> {
        self.0.apply_concept_refine(write).await
    }

    async fn advance_working(
        &self,
        req: hylla_storage::WorkingAdvance,
    ) -> Result<hylla_storage::WorkingAdvanceReport, StorageError> {
        self.0.advance_working(req).await
    }

    async fn advance_working_set(
        &self,
        ops: Vec<hylla_storage::WorkingSetOp>,
    ) -> Result<Vec<hylla_storage::WorkingAdvanceReport>, StorageError> {
        self.0.advance_working_set(ops).await
    }

    async fn max_working_seq_in_band(
        &self,
        scope: &Scope,
        id: &NodeId,
        band: i64,
    ) -> Result<Option<i64>, StorageError> {
        self.0.max_working_seq_in_band(scope, id, band).await
    }

    async fn promote_working(
        &self,
        req: hylla_storage::PromoteWorking,
    ) -> Result<hylla_storage::PromoteReport, StorageError> {
        self.0.promote_working(req).await
    }

    async fn reconcile_working_band(
        &self,
        r: &ArtifactRef,
        head_band: i64,
    ) -> Result<hylla_storage::ReconcileReport, StorageError> {
        self.0.reconcile_working_band(r, head_band).await
    }

    async fn abandon_working_band(
        &self,
        r: &ArtifactRef,
    ) -> Result<hylla_storage::AbandonReport, StorageError> {
        self.0.abandon_working_band(r).await
    }

    async fn has_open_working_edge(
        &self,
        scope: &Scope,
        band: i64,
        baseline: Option<Snapshot>,
    ) -> Result<bool, StorageError> {
        self.0.has_open_working_edge(scope, band, baseline).await
    }

    async fn working_band_state(
        &self,
        r: &ArtifactRef,
    ) -> Result<Option<hylla_storage::WorkingBandState>, StorageError> {
        // The pipeline's open-edit-session refusal reads this; the trait's
        // default answers "no session", which would let ingest run over an
        // agent's live edit.
        self.0.working_band_state(r).await
    }

    fn node_ids(&self, q: NodeQuery) -> BoxStream<'_, Result<NodeId, StorageError>> {
        self.0.node_ids(q)
    }

    fn open_nodes_with_id_prefix(
        &self,
        scope: &hylla_model::Scope,
        prefix: &str,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.0.open_nodes_with_id_prefix(scope, prefix)
    }

    fn vector(&self) -> Option<&dyn VectorIndex> {
        self.0.vector()
    }
}

/// Which ingest tiers one `hylla_ingest` call performs. The narrow tiers are
/// OPT-IN: a caller that says nothing gets [`IngestMode::Full`], so a surface
/// offering the choice can never quietly hand back less than a summarized
/// graph. Summaries are the substrate concept mapping and grounded serving read,
/// so a structure-only default would make the degenerate graph the normal one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IngestMode {
    /// Structural + embeddings + summaries. The DEFAULT, and the only mode that
    /// yields a graph the rest of Hylla can work over. Unreachable on this
    /// surface today — see [`IngestToolError::EnrichmentUnavailable`].
    #[default]
    Full,
    /// Structural + embeddings, no summaries.
    Embeddings,
    /// Structural only: nodes and edges, NO embeddings and NO summaries.
    /// Vector search cannot find the result by meaning, so every node and the
    /// artifact carry `structural_only: true` and the output warns. Refused
    /// over a graph that already holds embeddings or summaries.
    Structural,
}

/// Wire params for `hylla_ingest`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct IngestParams {
    /// Filesystem path to the repo root to ingest.
    pub repo: String,
    /// Stable artifact identifier (e.g. a repo URL) — part of the
    /// identity-triple foundation key every node/edge is scoped to. The branch
    /// is always the one the checkout at `repo` has checked out, `main` for a
    /// folder outside git; no argument names it.
    pub artifact_id: String,
    /// The `branch` an older agent still sends. It never names the branch:
    /// [`hylla_ingest::artifact_for_ingest`] ignores it when it is the
    /// checkout's and refuses the ingest when it is not. Not in the schema.
    #[serde(default, rename = "branch")]
    #[schemars(skip)]
    pub sent_branch: Option<String>,
    /// Caller-supplied RELEASE identity for this ingest as a bare
    /// `major.minor.patch` semver STRING (matching the CLI's `--release-version`
    /// UX), encoded as a decimal number via the shared [`Version::parse_semver`] and recorded
    /// write-once in the snapshot↔version mapping (NOT the snapshot axis). The
    /// snapshot itself is auto-derived by ingest-count (next committed band), so
    /// this value never determines where the graph rows land. Taking
    /// the semver STRING here — rather than a raw `i64` — keeps the recorded
    /// encoding IDENTICAL to a CLI ingest (one encoding per
    /// `snapshot_versions.version` column). A re-ingest lands a fresh committed
    /// band, so its mapping key never collides.
    pub version: String,
    /// Root directory content-addressed doc blobs are stored under. Omitted =
    /// the `blobs` dir under the data dir this server's host resolved, the
    /// same root `hylla ingest` writes; never a path under the working dir.
    #[serde(default)]
    pub blob_root: Option<String>,
    /// Which ingest tiers to run. OMITTED means [`IngestMode::Full`] — a
    /// default that only applied when named would not be a default.
    #[serde(default)]
    pub mode: IngestMode,
    /// What this artifact IS: `code`, `docs`, `paper`, `ebook`, or a type the
    /// user declared (see `hylla_artifact_type_list`). REQUIRED. Every kind
    /// the walk finds must be one the type covers, or nothing is ingested.
    pub artifact_type: String,
    /// The prompt set this corpus is summarized under — `default`,
    /// `math-books`, whatever the user created — declared to serve
    /// `artifact_type`. REQUIRED on every call; nothing is filled in. Checked
    /// BEFORE any write against the kinds THIS ingest will summarize, and
    /// recorded against this artifact@branch so enrichment is asked under it.
    pub prompt_profile: String,
    /// Gitignore-style patterns to leave out of THIS ingest, beyond
    /// `.gitignore`. Not saved: pass them every call. This is how a file Hylla
    /// cannot parse, or a kind the type does not cover, is left out.
    #[serde(default)]
    pub ignore: Vec<String>,
    /// Content-split size in characters for THIS ingest, overriding the size
    /// this server's content-embedding declaration carries (settable
    /// globally AND per ingest).
    ///
    /// Checked against the declared model's cap on the SAME constructor the
    /// global value goes through, so a size no piece could ever be embedded at
    /// refuses before any write.
    ///
    /// Every mode cuts at this size, `mode: "structural"` too, so a graph's
    /// nodes are the same with and without embeddings.
    #[serde(default)]
    pub split_max_chars: Option<NonZeroUsize>,
    /// New JSONL destination for this call's LSP request events. Omitted disables the file.
    #[serde(default)]
    pub request_trace_path: Option<String>,
    /// Maximum queued events; required together with request_trace_path.
    #[serde(default)]
    pub request_trace_capacity: Option<NonZeroUsize>,
}

/// One skipped file, wire-shaped — mirrors [`SkippedFile`] field-for-field.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SkippedFileDto {
    /// The path (as yielded by the walk) that was skipped.
    pub path: String,
    /// Why this file was skipped rather than built, as a stable string tag
    /// (never a free-text message a caller would have to substring-match).
    pub reason: &'static str,
}

impl From<SkippedFile> for SkippedFileDto {
    fn from(skip: SkippedFile) -> Self {
        Self {
            path: skip.path.to_string(),
            reason: match skip.reason {
                SkipReason::NoDocLoaderConfigured => "no_doc_loader_configured",
            },
        }
    }
}

/// One lock file's dependency graph as the ingest read it — mirrors
/// [`hylla_ingest::surfaces::lockfile::LockfileDependencyReport`].
#[derive(Debug, Serialize, JsonSchema)]
pub struct LockfileDependencyDto {
    /// The lock file, root-relative.
    pub path: String,
    /// The package ecosystem its graph is read under (`cargo`, `npm`, ...).
    pub ecosystem: String,
    /// Set when the graph was not read: none of its packages is in the graph.
    pub not_read: Option<LockfileNotReadDto>,
    /// Dependency requests that gave no edge: the lock pins nothing for them.
    pub edges_unresolved: u64,
    /// Optional dependencies the lock names but does not pin; no fault.
    pub optional_not_locked: u64,
}

/// Why one lock file's graph was not read.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LockfileNotReadDto {
    /// The reader, by the lock kind's tag (`Pnpm`, `Bun`, ...).
    pub reader: String,
    /// The reader's refusal, or the file read in this one's place.
    pub reason: String,
    /// `true` when the package manager does not read this file either
    /// (`package-lock.json` beside `npm-shrinkwrap.json`): nothing is wrong.
    pub shadowed: bool,
}

impl From<hylla_ingest::surfaces::lockfile::LockfileDependencyReport> for LockfileDependencyDto {
    fn from(lock: hylla_ingest::surfaces::lockfile::LockfileDependencyReport) -> Self {
        Self {
            path: lock.path.into_string(),
            ecosystem: lock.ecosystem,
            not_read: lock.not_read.map(|why| LockfileNotReadDto {
                reader: why.reader,
                reason: why.reason,
                shadowed: why.shadowed,
            }),
            edges_unresolved: lock.graph.edges_unresolved,
            optional_not_locked: lock.graph.optional_not_locked,
        }
    }
}

/// Files named per group before the rest are only counted, so a committed
/// vendored tree of thousands of files cannot flood the tool result.
const NOT_READ_FILES_NAMED: usize = 20;

/// Files under one top-level entry the main walk left out for one reason —
/// mirrors [`hylla_ingest::NotReadGroup`], with the file list folded.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NotReadGroupDto {
    /// `never_ingested` (an env file), `key_or_certificate`, `skip_list`,
    /// `hidden`, `not_text` (not UTF-8), `build_surface` or `dependency_data`
    /// (a lockfile).
    pub reason: &'static str,
    /// `true` when another reader ingests these files (`build_surface`,
    /// `dependency_data`); `false` when nothing reads them.
    pub read_another_way: bool,
    /// The top-level entry: `vendor/` for a directory, the name for a file.
    pub group: String,
    /// How many files the group holds.
    pub file_count: usize,
    /// The first files, root-relative, in path order.
    pub files: Vec<String>,
    /// Files counted in `file_count` but not listed in `files`.
    pub files_not_named: usize,
}

/// Groups listed per reason before the rest are only counted: a root of
/// thousands of skip-listed files is thousands of one-file groups.
const NOT_READ_GROUPS_NAMED: usize = 20;

/// The groups of one reason past [`NOT_READ_GROUPS_NAMED`], counted, not listed.
#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct NotReadFoldedDto {
    /// As [`NotReadGroupDto::reason`].
    pub reason: &'static str,
    /// As [`NotReadGroupDto::read_another_way`].
    pub read_another_way: bool,
    /// Groups of this reason not listed in `not_read`.
    pub groups: usize,
    /// Files in those groups.
    pub files: usize,
}

fn not_read_reason_name(reason: hylla_ingest::NotReadReason) -> &'static str {
    match reason {
        hylla_ingest::NotReadReason::NeverIngested => "never_ingested",
        hylla_ingest::NotReadReason::KeyOrCertificate => "key_or_certificate",
        hylla_ingest::NotReadReason::SkipList => "skip_list",
        hylla_ingest::NotReadReason::Hidden => "hidden",
        hylla_ingest::NotReadReason::NotText => "not_text",
        hylla_ingest::NotReadReason::OverSizeLimit => "over_size_limit",
        hylla_ingest::NotReadReason::BuildSurface => "build_surface",
        hylla_ingest::NotReadReason::DependencyData => "dependency_data",
    }
}

/// Lists the first [`NOT_READ_GROUPS_NAMED`] groups of each reason and counts
/// the rest per reason. Groups arrive sorted by reason.
fn fold_not_read(
    groups: Vec<hylla_ingest::NotReadGroup>,
) -> (Vec<NotReadGroupDto>, Vec<NotReadFoldedDto>) {
    let mut listed = Vec::new();
    let mut folded: Vec<NotReadFoldedDto> = Vec::new();
    let mut run: Option<(hylla_ingest::NotReadReason, usize)> = None;
    for group in groups {
        let seen = match run {
            Some((reason, n)) if reason == group.reason => n,
            _ => 0,
        };
        run = Some((group.reason, seen + 1));
        if seen < NOT_READ_GROUPS_NAMED {
            listed.push(NotReadGroupDto::from(group));
            continue;
        }
        let reason = not_read_reason_name(group.reason);
        match folded.last_mut() {
            Some(last) if last.reason == reason => {
                last.groups += 1;
                last.files += group.files.len();
            }
            _ => folded.push(NotReadFoldedDto {
                reason,
                read_another_way: group.reason.is_read_another_way(),
                groups: 1,
                files: group.files.len(),
            }),
        }
    }
    (listed, folded)
}

impl From<hylla_ingest::NotReadGroup> for NotReadGroupDto {
    fn from(group: hylla_ingest::NotReadGroup) -> Self {
        let file_count = group.files.len();
        Self {
            reason: not_read_reason_name(group.reason),
            read_another_way: group.reason.is_read_another_way(),
            group: group.group,
            file_count,
            files: group
                .files
                .into_iter()
                .take(NOT_READ_FILES_NAMED)
                .map(|f| f.to_string())
                .collect(),
            files_not_named: file_count.saturating_sub(NOT_READ_FILES_NAMED),
        }
    }
}

/// The pre-ingest V7 working-band sweep result, wire-shaped — mirrors
/// [`hylla_storage::ReconcileReport`] field-for-field (that type carries no
/// `JsonSchema`, so this DTO gives the MCP surface its schema). A non-clean
/// value means this ingest found and cleaned crashed/abandoned GDD edit
/// residue BEFORE writing; surfacing it here (never folding it into the write
/// counts) keeps the destructive sweep visible to the MCP caller — NO SILENT
/// CAPS.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReconcileDto {
    /// Working rows DELETED (open working edits + closed mid-session residue).
    pub working_rows_removed: u64,
    /// Committed rows whose working-band close was UNDONE, restoring HEAD.
    pub committed_rows_reopened: u64,
    /// Working BANDS found strictly ahead of the artifact head — the
    /// non-atomicity fail-loud signal, reported distinctly.
    pub bands_ahead: Vec<i64>,
    /// Node identities the reopen guard REFUSED to reopen
    /// because a conflicting later committed truth exists — a blind reopen would
    /// resurrect a superseded / committed-deleted node. Fail-loud, never silently
    /// repaired; surfaced here so the anomaly can never be invisible to the MCP
    /// caller (W11-5c ruling 2 — the From previously DROPPED it, a NO SILENT CAPS
    /// breach that made this DTO's "mirrors field-for-field" doc false).
    pub reopen_anomalies: Vec<String>,
}

impl From<hylla_storage::ReconcileReport> for ReconcileDto {
    fn from(r: hylla_storage::ReconcileReport) -> Self {
        Self {
            working_rows_removed: r.working_rows_removed,
            committed_rows_reopened: r.committed_rows_reopened,
            bands_ahead: r.bands_ahead,
            reopen_anomalies: r.reopen_anomalies,
        }
    }
}

/// One eligible content node the embedding guard terminally rejected,
/// wire-shaped — mirrors [`hylla_ingest::report::EmbeddingFallback`] minus its
/// caller-supplied run correlation id and its single-valued phase discriminant.
/// EMBEDDINGS REQUIRED admits a persisted rejection only when it is REPORTED,
/// and a bare count reports THAT a rejection happened without reporting the
/// rejection: WHICH node and WHY are only observable here.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ContentRejectionDto {
    /// Canonical identity of the rejected node.
    pub node: String,
    /// Configured model whose cap decided the rejection — never credentials.
    pub model: String,
    /// Measured input tokens; absent when the provider isolated the offender
    /// without reporting a count.
    pub tokens: Option<u64>,
    /// Effective per-model input cap the node exceeded.
    pub cap: u64,
    /// Canonical configured fallback policy token.
    pub policy: String,
    /// Resolved action, as a stable tag rather than free text a caller would
    /// have to substring-match.
    pub outcome: &'static str,
}

impl From<&hylla_ingest::report::EmbeddingFallback> for ContentRejectionDto {
    fn from(event: &hylla_ingest::report::EmbeddingFallback) -> Self {
        Self {
            node: event.node().to_string(),
            model: event.model().to_string(),
            tokens: event.tokens(),
            cap: event.cap(),
            policy: event.policy().to_string(),
            outcome: match event.outcome() {
                hylla_ingest::report::EmbeddingFallbackOutcome::Split => "split",
                hylla_ingest::report::EmbeddingFallbackOutcome::Reject => "reject",
            },
        }
    }
}

/// One eligible content node whose anchored source bytes were not UTF-8,
/// wire-shaped — mirrors [`hylla_ingest::report::EmbeddingInvalidUtf8`].
/// The node PASSED eligibility and then yielded no embeddable text, so
/// EMBEDDINGS REQUIRED admits it only as a REPORTED rejection; without this
/// projection it is an eligible node exiting with neither an embedding nor a
/// receipt. The byte facts are the WHY: they locate the offending sequence
/// exactly, so a caller can fix the source rather than guess.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InvalidUtf8RejectionDto {
    /// Canonical identity of the omitted node.
    pub node: String,
    /// Source path of the anchored bytes — never the bytes themselves.
    pub path: String,
    /// Inclusive start byte of the anchored range.
    pub start_byte: u64,
    /// Exclusive end byte of the anchored range.
    pub end_byte: u64,
    /// First invalid byte offset, relative to the anchored range.
    pub valid_up_to: u64,
    /// Invalid sequence length when UTF-8 decoding can determine one.
    pub error_len: Option<u64>,
}

impl From<&hylla_ingest::report::EmbeddingInvalidUtf8> for InvalidUtf8RejectionDto {
    fn from(omission: &hylla_ingest::report::EmbeddingInvalidUtf8) -> Self {
        Self {
            node: omission.node().to_string(),
            path: omission.path().to_string(),
            start_byte: omission.start_byte(),
            end_byte: omission.end_byte(),
            valid_up_to: omission.valid_up_to(),
            error_len: omission.error_len(),
        }
    }
}

/// One content node the pipeline never admitted to the provider batch,
/// wire-shaped — mirrors [`hylla_ingest::report::EmbeddingOmission`].
/// EMBEDDINGS REQUIRED admits an unembedded node only as a REPORTED omission,
/// and a locator-less node (a whole-file `file.Source` over non-UTF-8 bytes) has
/// no byte range to appear in `content_invalid_utf8`: without this projection it
/// exits with neither an embedding nor a receipt.
#[derive(Debug, Serialize, JsonSchema)]
pub struct IneligibleOmissionDto {
    /// Canonical identity of the omitted node.
    pub node: String,
    /// Why it never entered the batch, as a stable tag rather than free text a
    /// caller would have to substring-match.
    pub reason: &'static str,
}

impl From<&hylla_ingest::report::EmbeddingOmission> for IneligibleOmissionDto {
    fn from(omission: &hylla_ingest::report::EmbeddingOmission) -> Self {
        Self {
            node: omission.node().to_string(),
            reason: match omission.reason() {
                hylla_ingest::report::EmbeddingOmissionReason::Bookkeeping => "bookkeeping",
                hylla_ingest::report::EmbeddingOmissionReason::NoContent => "no_content",
                hylla_ingest::report::EmbeddingOmissionReason::NonUtf8Source => "non_utf8_source",
                hylla_ingest::report::EmbeddingOmissionReason::DeclaredNotUnit => {
                    "declared_not_unit"
                }
                hylla_ingest::report::EmbeddingOmissionReason::LockFile => "lock_file",
            },
        }
    }
}

/// One walked code language this ingest built nodes for and no language server
/// served, wire-shaped — mirrors [`hylla_ingest::UnservedLanguage`].
///
/// Its files carry NO cross-file edges and none were guessed. An absent edge is
/// invisible in the graph, so an agent that cannot read the gap here reads a
/// partial dependency picture as a complete one.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UnservedLanguageDto {
    /// Parser language name, lowercase.
    pub language: String,
    /// Files of this language the walk yielded.
    pub files: u64,
}

impl From<hylla_ingest::UnservedLanguage> for UnservedLanguageDto {
    fn from(u: hylla_ingest::UnservedLanguage) -> Self {
        Self {
            language: u.language,
            files: u.files,
        }
    }
}

/// The Markdown links an ingest wrote no `links-to` edge for, by reason, and
/// the links whose heading it could not find — mirrors
/// [`hylla_ingest::DocLinkReport`].
#[derive(Debug, Serialize, JsonSchema)]
pub struct DocLinksDto {
    /// Links to a file that is not in the artifact.
    pub outside_artifact: u64,
    /// Links with a scheme (`https:`, `mailto:`): no file of the artifact.
    pub with_scheme: u64,
    /// Links to the very block that holds them.
    pub self_links: u64,
    /// Links whose fragment names no heading; each still links its file.
    pub anchor_misses: u64,
}

impl From<hylla_ingest::DocLinkReport> for DocLinksDto {
    fn from(d: hylla_ingest::DocLinkReport) -> Self {
        Self {
            outside_artifact: d.outside_artifact,
            with_scheme: d.with_scheme,
            self_links: d.self_links,
            anchor_misses: d.anchor_misses,
        }
    }
}

/// One language server this ingest queried whose declaration names no ready
/// signal, wire-shaped — mirrors [`hylla_ingest::ServerWithoutReadySignal`].
///
/// A server that answered while still loading answered empty, and an agent
/// reading the graph cannot tell that from code that calls nothing.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ServerWithoutReadySignalDto {
    /// Parser language name, lowercase.
    pub language: String,
    /// Server executable, as declared.
    pub command: String,
}

impl From<hylla_ingest::ServerWithoutReadySignal> for ServerWithoutReadySignalDto {
    fn from(s: hylla_ingest::ServerWithoutReadySignal) -> Self {
        Self {
            language: s.language,
            command: s.command,
        }
    }
}

/// One served language whose `implements` edges were never asked for. Zero such
/// edges reads the same as "nothing implements anything", so an agent is told
/// which languages it cannot read that way.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ImplementsGapDto {
    /// Parser language name, lowercase.
    pub language: String,
    /// `server_cannot_answer`: the server offers no implementation lookup.
    /// `nothing_declared_implementable`: the language's declared rules mark no
    /// type as implementable, so nothing was asked.
    pub reason: String,
}

impl From<hylla_ingest::ImplementsGap> for ImplementsGapDto {
    fn from(g: hylla_ingest::ImplementsGap) -> Self {
        let reason = match g.reason {
            hylla_ingest::ImplementsGapReason::ServerCannotAnswer => "server_cannot_answer",
            hylla_ingest::ImplementsGapReason::NothingDeclaredImplementable => {
                "nothing_declared_implementable"
            }
        };
        Self {
            language: g.language,
            reason: reason.into(),
        }
    }
}

/// One body-less container declaration with no edge to its body: its summary,
/// and every summary above it, is grounded in nothing the body says.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DeclaredBodyGapDto {
    /// The declaration's node id.
    pub node_id: String,
    /// `server_placed_nowhere`: the server named no body inside the ingested
    /// tree. `name_absent_from_span`: the declaration's name is not in its own
    /// bytes, so there was nowhere to ask.
    pub reason: String,
}

impl From<hylla_ingest::DeclaredBodyGap> for DeclaredBodyGapDto {
    fn from(g: hylla_ingest::DeclaredBodyGap) -> Self {
        let reason = match g.reason {
            hylla_ingest::DeclaredBodyGapReason::ServerPlacedNowhere => "server_placed_nowhere",
            hylla_ingest::DeclaredBodyGapReason::NameAbsentFromSpan => "name_absent_from_span",
        };
        Self {
            node_id: g.node_id,
            reason: reason.into(),
        }
    }
}

/// Keep a large set of missing answers from crowding out the ingest receipt.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GapSummaryDto {
    /// All affected functions or imported uses, including those not shown.
    pub total: usize,
    /// Counts per reason across every location.
    pub by_reason: std::collections::BTreeMap<String, usize>,
    /// Counts for the first ten paths in lexical order. Older receipts can use node ids.
    pub files: std::collections::BTreeMap<String, usize>,
    /// Number of affected locations not shown.
    pub more_files: usize,
    /// Up to ten functions with incomplete calls. Omitted for imports.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<CallGapExampleDto>,
}

/// A declaration with incomplete calls.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CallGapExampleDto {
    /// The declaration's node id.
    pub node_id: String,
    /// Why the calls may be incomplete.
    pub reason: String,
}

impl From<hylla_ingest::report::GapSummary<'_>> for GapSummaryDto {
    fn from(summary: hylla_ingest::report::GapSummary<'_>) -> Self {
        Self {
            total: summary.total,
            by_reason: summary
                .by_reason
                .into_iter()
                .map(|(reason, n)| (reason.to_owned(), n))
                .collect(),
            more_files: summary.more_files,
            files: summary
                .files
                .into_iter()
                .map(|(path, file)| (path.to_owned(), file.count))
                .collect(),
            examples: summary
                .examples
                .into_iter()
                .map(|(node_id, reason)| CallGapExampleDto {
                    node_id: node_id.to_owned(),
                    reason: reason.to_owned(),
                })
                .collect(),
        }
    }
}

/// One exposed name, or a statement with none, left with no edge to what it
/// exposes: the node holding it is summarised without what it forwards.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReExportGapDto {
    /// The re-exporting node's id.
    pub node_id: String,
    /// Root-relative path of the file holding the statement.
    pub path: String,
    /// One-based line of the name, or of the statement when it has none.
    pub line: u32,
    /// The name's source text; absent when the statement has no name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `server_placed_nowhere`: the server defined this name nowhere.
    /// `no_name_to_place`: the statement names only keywords.
    /// `re_exports_itself`: the server placed the name only at the
    /// re-exporting node.
    pub reason: String,
}

impl From<hylla_ingest::ReExportGap> for ReExportGapDto {
    fn from(g: hylla_ingest::ReExportGap) -> Self {
        let reason = match g.reason {
            hylla_ingest::ReExportGapReason::ServerPlacedNowhere => "server_placed_nowhere",
            hylla_ingest::ReExportGapReason::NoNameToPlace => "no_name_to_place",
            hylla_ingest::ReExportGapReason::ReExportsItself => "re_exports_itself",
        };
        Self {
            node_id: g.node_id,
            path: g.path,
            line: g.line,
            name: g.name,
            reason: reason.into(),
        }
    }
}

/// One declared skip-list list, wire-shaped.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DeclaredSkipListDto {
    /// The literals, as declared.
    pub literals: Vec<String>,
    /// The layer that set them: `built-in default` or `settings:ingest.skip`.
    pub provenance: String,
}

impl From<hylla_ingest::skiplist::DeclaredList> for DeclaredSkipListDto {
    fn from(d: hylla_ingest::skiplist::DeclaredList) -> Self {
        Self {
            literals: d.literals,
            provenance: d.provenance,
        }
    }
}

/// The skip list this ingest applied, list by list.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SkipListDeclaredDto {
    /// Exact file names.
    pub filenames: DeclaredSkipListDto,
    /// Directory names, matched at any depth.
    pub dirs: DeclaredSkipListDto,
    /// Extensions, matched ignoring ASCII case.
    pub extensions: DeclaredSkipListDto,
}

/// The skip list an ingest applied. The files it dropped are named once, in
/// `not_read` under reason `skip_list`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SkipListDto {
    /// The list as applied; `None` only on a report that predates it.
    pub declared: Option<SkipListDeclaredDto>,
}

impl From<SkipListReport> for SkipListDto {
    fn from(r: SkipListReport) -> Self {
        Self {
            declared: r.declared.map(|list| SkipListDeclaredDto {
                filenames: list.filenames.into(),
                dirs: list.dirs.into(),
                extensions: list.extensions.into(),
            }),
        }
    }
}

/// One unit the declared content split divided into `_N` pieces, wire-shaped.
///
/// Reported because the original id is GONE: an agent holding it finds nothing,
/// and must be told the pieces that replaced it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ContentSplitDto {
    /// The path id the pieces enumerate. No node carries it any more.
    pub node: String,
    /// Character length of the unit's content.
    pub chars: usize,
    /// The minted piece ids, in source order.
    pub pieces: Vec<String>,
}

impl From<hylla_ingest::SplitUnit> for ContentSplitDto {
    fn from(u: hylla_ingest::SplitUnit) -> Self {
        Self {
            node: u.original.to_string(),
            chars: u.chars,
            pieces: u.pieces.iter().map(ToString::to_string).collect(),
        }
    }
}

/// `hylla_ingest` output — real, non-zero counts of what this ingest call
/// actually did — NO SILENT CAPS.
///
/// A PROJECTION of [`hylla_ingest::IngestReport`], not a copy of it: the
/// report's per-language embedding-rule provenance has no MCP consumer and is
/// not carried here. Every field that
/// IS here is a field an agent acts on, and dropping one of those is a silent
/// cap however small it looks.
#[derive(Debug, Serialize, JsonSchema)]
pub struct IngestOutput {
    /// This run's trace destination; null means no file was requested.
    pub request_trace_path: Option<String>,
    /// Explicit trace status for a caller that did not declare a file.
    pub request_trace_status: String,
    /// Total files the repo walk yielded, before routing/skip decisions.
    pub files_walked: u64,
    /// Files actually built into nodes/edges and applied to storage.
    pub files_ingested: u64,
    /// Files the walk yielded but were NOT built.
    pub files_skipped: u64,
    /// Every skipped file with its reason.
    pub skipped: Vec<SkippedFileDto>,
    /// Nodes written by this ingest's `Storage::apply` call.
    pub nodes_written: u64,
    /// Edges written by this ingest's `Storage::apply` call.
    pub edges_written: u64,
    /// Content-addressed blobs stored while building doc-pipeline files.
    pub blobs_stored: u64,
    /// Previously-open version windows closed by this ingest.
    pub windows_closed: u64,
    /// The V7 pre-ingest working-band sweep result — clean on the steady-state
    /// path; a non-clean value reports crashed/abandoned GDD edit residue this
    /// ingest cleaned before writing (never silently discarded).
    pub reconcile: ReconcileDto,
    /// Eligible content nodes this ingest actually embedded — the receipt an
    /// MCP caller needs to OBSERVE a rejection (EMBEDDINGS REQUIRED admits a
    /// persisted rejection only when it is also reported). `Some(0)` over
    /// eligible content is a reported rejection, not silence; `None` means the
    /// run carried no vector capability, so no count exists to report.
    pub content_embedded: Option<u64>,
    /// Eligible content nodes this ingest persisted as terminal over-cap
    /// rejections — the other half of the receipt: EMBEDDINGS REQUIRED admits a
    /// rejection only when it is REPORTED, so an unprojected rejection is a
    /// silent one. `Some(0)` is a positive statement that nothing was rejected;
    /// `None` means the run carried no vector capability, so no count exists.
    /// Carries the COUNT only; `content_rejections` carries which node and why.
    pub content_rejected_over_cap: Option<u64>,
    /// Per-node reasons behind `content_rejected_over_cap`, one record per
    /// rejected node. Three states, distinct: `None` = no vector capability, so
    /// no rejection surface exists; `Some([])` = configured and nothing
    /// rejected; a non-empty list = the reported rejections themselves.
    pub content_rejections: Option<Vec<ContentRejectionDto>>,
    /// Eligible content nodes omitted because their anchored source bytes were
    /// not UTF-8 — a rejection distinct from the over-cap one, and separately
    /// counted by the pipeline. Three states, distinct: `None` = no vector
    /// capability, so no rejection surface exists; `Some([])` = configured and
    /// every eligible node yielded text; a non-empty list = the reported
    /// rejections themselves.
    pub content_invalid_utf8: Option<Vec<InvalidUtf8RejectionDto>>,
    /// Content nodes never admitted to the provider batch, with the typed reason
    /// each one was withheld. Three states, distinct: `None` = no vector
    /// capability, so no omission surface exists; `Some([])` = configured and
    /// every content node was admitted; a non-empty list = the reported
    /// omissions themselves.
    pub content_ineligible: Option<Vec<IneligibleOmissionDto>>,
    /// Languages this ingest walked whose nodes carry NO cross-file edges,
    /// because no language server served them and nothing guessed. Empty means
    /// every walked code language was served. A language that needs no server
    /// by declaration is absent: it lost nothing, and naming it would bury the
    /// language that did.
    pub unserved_languages: Vec<UnservedLanguageDto>,
    /// Language servers this ingest queried that declare NO ready signal. If
    /// one answered while it was still loading, `calls` and other cross-file
    /// edges of its language are missing, and nothing in the graph shows it.
    /// Empty means every queried server declared a signal and was waited for.
    pub servers_without_ready_signal: Vec<ServerWithoutReadySignalDto>,
    /// What `servers_without_ready_signal` means and how to declare a signal;
    /// `None` when that list is empty.
    pub ready_signal_warning: Option<String>,
    /// Served languages whose `implements` edges were never asked for, and why.
    /// Empty means every served language was asked.
    pub implements_gaps: Vec<ImplementsGapDto>,
    /// Body-less container declarations (Rust's `mod x;`) left with no edge to
    /// their body. Each is summarised from nothing, and so is every container
    /// above it. Empty means every such declaration was linked.
    pub declared_body_gaps: Vec<DeclaredBodyGapDto>,
    /// Missing call answers by reason and file. Ingest of a new commit asks again.
    pub call_hierarchy_gaps: GapSummaryDto,
    /// Re-exporting statements (`pub use`, `export … from`, `from m import`)
    /// left with no edge to what they expose. Empty means every one was linked.
    pub re_export_gaps: Vec<ReExportGapDto>,
    /// Imports with no target or an incomplete answer.
    pub unresolved_imports: GapSummaryDto,
    /// The skip list applied and every file it kept out of the walk.
    pub skip_list: SkipListDto,
    /// The declared character size units were split at; every ingest has one.
    pub split_max_chars: Option<usize>,
    /// Every unit the split divided. Empty means nothing exceeded the size.
    pub content_splits: Vec<ContentSplitDto>,
    /// Summary vectors written for summaries this ingest carried forward
    /// unchanged; not counted in `content_embedded`.
    pub carried_summary_vectors: u64,
    /// Markdown links that wrote no `links-to` edge, counted by reason, and
    /// links whose heading was not found.
    pub doc_links: DocLinksDto,
    /// The ignore patterns this call declared, beyond `.gitignore`.
    pub ignore_patterns: Vec<String>,
    /// Files those patterns left out; not counted in `files_walked`.
    pub files_ignored_by_call: u64,
    /// Files the main walk left out, by reason and top-level entry — some not
    /// read at all, some read another way; not counted in `files_walked`.
    pub not_read: Vec<NotReadGroupDto>,
    /// Per reason, how many groups and files `not_read` does not list. Empty
    /// means `not_read` lists every group.
    pub not_read_folded: Vec<NotReadFoldedDto>,
    /// One entry per lock file a reader exists for: whether its dependency
    /// graph was read, and what of it gave no edge. A lock not read keeps its
    /// node, but none of its packages is in the graph.
    pub lockfile_dependencies: Vec<LockfileDependencyDto>,
    /// The prompt profile this artifact is summarized under after this ingest —
    /// declared here or recorded by an earlier one — normalized to the key the
    /// registry compares on. `None` means neither exists; never a profile this
    /// surface picked.
    pub prompt_profile: Option<String>,
    /// Set only by a `structural` ingest: the warning that this graph has NO
    /// embeddings and NO summaries, so vector search cannot find its nodes by
    /// meaning. Every node it wrote, and the artifact, carry
    /// `structural_only: true`. `None` on every embedding ingest.
    pub structural_only: Option<String>,
    /// The plain-text split this ingest took: every text file Hylla has no
    /// parser for, named. `None` when no file went that way.
    pub plain_text: Option<PlainTextDto>,
}

/// The plain-text split one ingest took — mirrors
/// [`hylla_ingest::PlainTextReport`] field for field.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PlainTextDto {
    /// The warning, in words a reader acts on.
    pub warning: String,
    /// The label every such node, and the artifact, carries.
    pub label: String,
    /// Version of the splitting rule that cut them.
    pub splitter_version: u32,
    /// The size, in characters, they were cut at.
    pub size_chars: usize,
    /// Every file split this way, root-relative, in path order.
    pub files: Vec<String>,
}

impl From<hylla_ingest::PlainTextReport> for PlainTextDto {
    fn from(p: hylla_ingest::PlainTextReport) -> Self {
        Self {
            warning: p.warning,
            label: p.label,
            splitter_version: p.splitter_version,
            size_chars: p.size_chars,
            files: p.files.into_iter().map(|f| f.into_string()).collect(),
        }
    }
}

impl From<hylla_ingest::IngestReport> for IngestOutput {
    fn from(r: hylla_ingest::IngestReport) -> Self {
        let content_rejections = r
            .embedding
            .fallback_events()
            .map(|events| events.iter().map(ContentRejectionDto::from).collect());
        let content_invalid_utf8 = r.embedding.invalid_utf8().map(|omissions| {
            omissions
                .iter()
                .map(InvalidUtf8RejectionDto::from)
                .collect()
        });
        let content_ineligible = r
            .embedding
            .ineligible()
            .map(|omissions| omissions.iter().map(IneligibleOmissionDto::from).collect());
        let (not_read, not_read_folded) = fold_not_read(r.not_read.groups);
        Self {
            request_trace_status: if r.request_trace_path.is_some() {
                "written".to_owned()
            } else {
                "disabled: no path declared".to_owned()
            },
            request_trace_path: r.request_trace_path.map(|path| path.into_string()),
            files_walked: r.files_walked,
            files_ingested: r.files_ingested,
            files_skipped: r.files_skipped,
            skipped: r.skipped.into_iter().map(SkippedFileDto::from).collect(),
            nodes_written: r.nodes_written,
            edges_written: r.edges_written,
            blobs_stored: r.blobs_stored,
            windows_closed: r.windows_closed,
            reconcile: r.reconcile.into(),
            content_embedded: r.embedding.embedded(),
            content_rejected_over_cap: r.embedding.rejected_over_cap(),
            content_rejections,
            content_invalid_utf8,
            content_ineligible,
            unserved_languages: r
                .unserved_languages
                .into_iter()
                .map(UnservedLanguageDto::from)
                .collect(),
            ready_signal_warning: (!r.servers_without_ready_signal.is_empty())
                .then(|| hylla_ingest::NO_READY_SIGNAL_WARNING.to_owned()),
            servers_without_ready_signal: r
                .servers_without_ready_signal
                .into_iter()
                .map(ServerWithoutReadySignalDto::from)
                .collect(),
            implements_gaps: r
                .implements_gaps
                .into_iter()
                .map(ImplementsGapDto::from)
                .collect(),
            declared_body_gaps: r
                .declared_body_gaps
                .into_iter()
                .map(DeclaredBodyGapDto::from)
                .collect(),
            call_hierarchy_gaps: hylla_ingest::report::GapSummary::calls(&r.call_hierarchy_gaps)
                .into(),
            unresolved_imports: hylla_ingest::report::GapSummary::imports(&r.unresolved_imports)
                .into(),
            re_export_gaps: r
                .re_export_gaps
                .into_iter()
                .map(ReExportGapDto::from)
                .collect(),
            skip_list: r.skip_list.into(),
            split_max_chars: r.content_splits.limit_chars,
            content_splits: r
                .content_splits
                .units
                .into_iter()
                .map(ContentSplitDto::from)
                .collect(),
            carried_summary_vectors: r.carried_summary_vectors,
            doc_links: r.doc_links.into(),
            ignore_patterns: r.ignore_patterns,
            files_ignored_by_call: r.files_ignored_by_call,
            not_read,
            not_read_folded,
            lockfile_dependencies: r
                .lockfile_dependencies
                .into_iter()
                .map(LockfileDependencyDto::from)
                .collect(),
            // A report knows nothing about profiles; the tool sets this from
            // what the caller declared and this crate resolved.
            prompt_profile: None,
            structural_only: r.structural_only.map(|s| s.warning),
            plain_text: r.plain_text.map(PlainTextDto::from),
        }
    }
}

#[tool_router(router = ingest_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Privileged: ingests an artifact into the graph (`full` tier only —
    /// gated the same as every other mutating tool in this crate via
    /// [`crate::ScopeBinding::check_tool`]).
    ///
    /// The untrusted-code warning rides in the wire `description` because it is
    /// the only control on this path: nothing here gates trust, so the caller
    /// must carry the assumption. The project-config limit rides there for the
    /// same reason — an agent reads the tool description and nothing else.
    #[tool(
        name = "hylla_ingest",
        description = "Privileged: ingests an artifact into the graph (full tier only). \
                       WARNING: ingestion runs language servers, which EXECUTE code from the \
                       ingested source. Ingest only trusted code. \
                       Every call names artifact_type and prompt_profile. The branch is always \
                       the one the checkout at repo has checked out (main for a folder \
                       outside git); no argument names it. A text file Hylla has \
                       no parser for is split as plain text, at blank lines then line breaks, \
                       and named in plain_text. A file that is not UTF-8, a private key or a \
                       certificate is not read and is named in not_read. Any other file Hylla \
                       cannot parse refuses the whole ingest before any write; leave it out \
                       with ignore. \
                       Mode structural writes NO embeddings and NO summaries: vector search \
                       cannot find its nodes, and every node and the artifact say \
                       structural_only: true. Hylla does not check language project-config \
                       files such as tsconfig.json: a malformed one neither fails this call nor \
                       appears in its result, and the language server's own complaint about it \
                       is not relayed."
    )]
    async fn hylla_ingest_tool(
        &self,
        Parameters(params): Parameters<IngestParams>,
    ) -> Result<Json<IngestOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_ingest")?;
        self.run_ingest(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl HyllaServer {
    pub(crate) async fn run_ingest(
        &self,
        params: IngestParams,
    ) -> Result<IngestOutput, IngestToolError> {
        // FIRST, ahead of every read and every write: a mode this surface
        // cannot serve must leave the corpus byte-identical, or the refusal is
        // indistinguishable from the silent partial ingest it exists to prevent.
        // Matched exhaustively so a fourth tier fails to COMPILE rather than
        // silently inheriting whichever behaviour a wildcard named. The embedder
        // taken here is the one the server was BUILT with — never one resolved
        // per ingest, which would let two ingests on one server embed under
        // different declarations and surface a resolve failure only after the
        // structural write. Clone shares the declared embedder's `Arc`.
        let request_trace = match (&params.request_trace_path, params.request_trace_capacity) {
            (Some(path), Some(capacity)) => Some(hylla_ingest::lsp::trace::TraceDeclaration {
                path: path.into(),
                capacity,
            }),
            (None, None) => None,
            _ => return Err(IngestToolError::RequestTraceDeclaration),
        };
        let content_embedding = match params.mode {
            IngestMode::Full => return Err(IngestToolError::EnrichmentUnavailable),
            IngestMode::Embeddings => Some(self.content_embedding().await?.clone()),
            IngestMode::Structural => None,
        };
        // The per-ingest split size, rebound on the SAME cap-checking
        // constructor the server's own declaration went through, so one route
        // decides every split size and none of them can skip the check.
        let content_embedding = match (content_embedding, params.split_max_chars) {
            (Some(runtime), Some(chars)) => Some(runtime.with_split_size(chars)?),
            (runtime, _) => runtime,
        };

        // The core reads the branch from the checkout and checks a branch an
        // older agent still sends; nothing is decided here.
        let repo_root = camino::Utf8Path::new(&params.repo);
        let artifact = hylla_ingest::artifact_for_ingest(
            &hylla_ingest::GitCheckout,
            repo_root,
            Some(&params.artifact_id),
            params.sent_branch.as_deref(),
        )
        .map_err(|error| match error {
            hylla_ingest::CheckoutArtifactError::Invalid(invalid) => {
                IngestToolError::InvalidArtifactRef(invalid)
            }
            other => IngestToolError::CheckoutArtifact(other),
        })?;

        // Encode the release identity FIRST — before ANY ingest write —
        // through the shared semver→`Version` encoding (the exact path
        // `hylla-cli` uses). A malformed string fails HERE, leaving no committed
        // band and no mapping row (disk/graph mutation must never precede a
        // rejectable parse); a well-formed one records byte-identically to a CLI
        // ingest, so the `snapshot_versions.version` column stays one encoding.
        let version = Version::parse_semver(&params.version)?;
        let blob_root = blob_root_for(params.blob_root, self.blob_root.as_ref())?;

        // Read BEFORE the first corpus read; the gate itself runs inside the
        // pipeline, after the walk and before the first write, on the kinds
        // THIS ingest will summarize. The type and prompt set are required on
        // every call, so no earlier ingest's choice is carried over.
        let language_containers = match &self.settings {
            Some(settings) => settings
                .unit_language_containers()
                .await
                .map_err(|e| IngestToolError::UnitDeclarations(e.into()))?,
            None => Default::default(),
        };
        let call_ignore = CallIgnore::new(&params.ignore)?;
        let Some(settings) = &self.settings else {
            return Err(IngestToolError::PromptProfileUnresolvable {
                profile: params.prompt_profile.clone(),
            });
        };
        let taxonomy = self.prompt_taxonomy().await?;
        let declaration = hylla_prompt::resolve_ingest_declaration(
            &taxonomy,
            settings,
            &params.artifact_type,
            &params.prompt_profile,
            SUMMARIZE_ACTION,
        )
        .await?;

        let storage = self.storage_arc();

        // Snapshot = auto ingest-count committed band (next band after the
        // artifact's current max; first ingest = committed(1)), the same band
        // every host takes. The caller's `version` is a release identity,
        // recorded in the mapping below, never the snapshot: a raw sub-SCALE
        // band-0 snapshot is what a later GDD edit or reconcile sweep treats
        // as working-band residue and destroys.
        let snapshot = next_committed_snapshot(storage.as_ref(), &artifact).await?;

        let repo = Utf8PathBuf::from(params.repo);
        let blobs = FsBlobStore::new(blob_root);

        let adapter = StorageAdapter(storage.clone());
        let doc_loader = resolve_doc_loader(self.settings.as_ref()).await?;
        // Read per call, so a server declared after `serve` started is honoured.
        // A server built without settings.db holds no declarations to enforce.
        let language_servers = match &self.settings {
            Some(settings) => {
                declared_language_servers(settings, self.lsp_workspace_root.as_deref())
                    .await
                    .map_err(IngestToolError::LanguageServerDeclarations)?
            }
            None => LanguageServers::default(),
        };
        // Without settings.db nothing is declared, so any parser node an
        // embedding ingest meets refuses rather than being guessed a unit.
        let embedding_units = match &self.settings {
            Some(settings) => declared_embedding_units(settings)
                .await
                .map_err(IngestToolError::UnitDeclarations)?,
            None => EmbeddingUnits::default(),
        };
        // Items are cut by the unit declaration's attaching kinds. A server
        // built without settings.db declares no units but still cuts items by
        // the shipped kinds, as its GDD re-parse of the same store does.
        let attaching = match &self.settings {
            Some(_) => None,
            None => {
                Some(shipped_attaching().map_err(|e| IngestToolError::UnitDeclarations(e.into()))?)
            }
        };
        // A server built without settings.db holds no row, so the shipped
        // definition applies — the list every host applies to an absent row.
        let skip_list = match &self.settings {
            Some(settings) => declared_skip_list(settings)
                .await
                .map_err(IngestToolError::SkipList)?,
            None => SkipList::shipped(),
        };
        let mut pipeline = declaration.install(
            IngestPipeline::<_, PdfiumDocLoader, _>::new(adapter, doc_loader, blobs)
                .with_language_servers(language_servers)
                .with_session_pool(self.lsp_session_pool.clone())
                .with_language_containers(language_containers)
                .with_embedding_units(embedding_units)
                .with_call_ignore(call_ignore)
                .with_skip_list(skip_list),
        );
        if let Some(attaching) = attaching {
            pipeline = pipeline.with_attaching(attaching);
        }
        // Withholding the embedder AND declaring structural-only is what makes
        // `structural` structural: eligible content publishes vector-less under
        // a label on every node and the artifact, never unlabelled.
        // With no embedder the size comes from the same setting the server's
        // embedding declaration read, so the nodes match an enriched ingest's.
        match content_embedding {
            Some(runtime) => pipeline = pipeline.with_content_embedding(runtime),
            None => {
                pipeline = pipeline.with_split_size(hylla_ingest::resolve_ingest_split_size(
                    self.board_cascade(),
                    params.split_max_chars,
                )?);
                if params.mode == IngestMode::Structural {
                    pipeline = pipeline.with_structural_only();
                }
            }
        }
        // The caller's release identity publishes in the SAME transaction as
        // the graph head, so a refused mapping leaves no graph behind. Explicit
        // semver only (this surface has no auto-git path).
        let mapping = exact_release_mapping(snapshot, ReleaseStamp::semver(version));
        let report = pipeline
            .ingest_with_publication_and_trace(
                &repo,
                artifact.clone(),
                snapshot,
                Some(mapping),
                request_trace.as_ref(),
            )
            .await
            .map_err(|err| match err {
                IngestError::PlanRefused(refusal) => {
                    match refusal.downcast::<ProfileResolveError>() {
                        Ok(refused) => IngestToolError::PromptProfile(*refused),
                        Err(other) => IngestToolError::from(IngestError::PlanRefused(other)),
                    }
                }
                other => IngestToolError::from(other),
            })?;

        // The checkout these path ids are relative to. CANONICAL,
        // so it is the same string the GDD trust gate resolves a target to.
        // Nothing else on the machine can supply it: the corpus deliberately
        // holds no absolute path. A server built WITHOUT settings.db has nowhere
        // to put it and no GDD disk leg to read it — the trust gate rides the
        // same handle — so there is no consumer to starve.
        {
            let root = std::fs::canonicalize(repo.as_std_path())
                .map_err(|e| IngestToolError::ArtifactRoot(Box::new(e)))
                .and_then(|p| {
                    Utf8PathBuf::from_path_buf(p).map_err(|bad| {
                        IngestToolError::ArtifactRoot(
                            format!("ingested checkout is not UTF-8: {}", bad.display()).into(),
                        )
                    })
                })?;
            settings
                .artifact_root_set(
                    artifact.artifact_id.as_str(),
                    artifact.branch.as_str(),
                    &root,
                )
                .await
                .map_err(|e| IngestToolError::ArtifactRoot(Box::new(e)))?;
            // ACCEPTED RESIDUAL: the pin lands AFTER publication and cannot join
            // the corpus transaction, because the corpus and settings are
            // separate databases by ruling. A failure here is loud and a
            // re-ingest re-records it.
            settings
                .artifact_prompt_profile_set(
                    artifact.artifact_id.as_str(),
                    artifact.branch.as_str(),
                    declaration.group(),
                )
                .await
                .map_err(IngestToolError::ArtifactProfile)?;
        }

        let mut output: IngestOutput = report.into();
        // The NORMALIZED key, not the raw declaration: NFC is what the registry
        // compares on, so echoing the input would let a caller read back a
        // spelling no lookup would ever match.
        output.prompt_profile = Some(declaration.group().as_str().to_owned());
        Ok(output)
    }
}

/// Next COMMITTED ingest snapshot for `artifact`, from
/// [`hylla_ingest::release::next_committed_snapshot`], as an
/// [`IngestToolError`].
async fn next_committed_snapshot(
    storage: &dyn Storage,
    artifact: &ArtifactRef,
) -> Result<Snapshot, IngestToolError> {
    hylla_ingest::release::next_committed_snapshot(storage, artifact)
        .await
        .map_err(|err| match err {
            NextSnapshotError::Storage(other) => IngestToolError::Storage(other),
            NextSnapshotError::Snapshot(model) => IngestToolError::SnapshotDerive(model),
        })
}

/// The cascade the PDF loader is built from: shipped definition < the `rows`
/// named < `env`, the order every host composes, so a row reaches the loader
/// here exactly as it does on the CLI. Only the named rows are read: an
/// unrelated malformed row must not refuse a PDF ingest.
async fn doc_loader_cascade(
    settings: Option<&hylla_settings::SettingsDb>,
    rows: &[&str],
    env: hylla_config::Layer,
) -> Result<hylla_config::Cascade, IngestToolError> {
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(hylla_config::Layer::defaults(
        hylla_config::PDF_GATE_DEFAULTS_TOML,
    )?);
    if let Some(settings) = settings {
        let mut stored = Vec::new();
        for key in rows {
            let row = settings
                .setting_get(key)
                .await
                .map_err(IngestToolError::PdfGateDeclaration)?;
            stored.extend(row.map(|e| (e.key, e.value)));
        }
        cascade.push(hylla_config::component_layer(stored)?);
    }
    cascade.push(env);
    Ok(cascade)
}

/// Where one ingest stores its blobs: the root the call names, else the one
/// the host resolved from its data dir.
///
/// The call's own root wins: a caller who named a store meant that store. With
/// neither, the ingest is refused rather than served from a path under the
/// working dir, which is whatever checkout the server runs from.
fn blob_root_for(
    declared: Option<String>,
    host: Option<&Utf8PathBuf>,
) -> Result<Utf8PathBuf, IngestToolError> {
    match (declared, host) {
        (Some(declared), _) => Ok(Utf8PathBuf::from(declared)),
        (None, Some(host)) => Ok(host.clone()),
        (None, None) => Err(IngestToolError::BlobRootUndeclared),
    }
}

/// Resolves `doc.pdfium_lib_path` from the `doc` settings row (or the
/// environment above it) and, when set, binds [`PdfiumDocLoader`] at that path
/// under the declared gate caps.
///
/// A binding failure surfaces as [`IngestToolError::DocLoaderBind`] — never
/// a silent fall-back to "no doc loader" — because the caller explicitly
/// asked for PDF support and got a broken path instead.
async fn resolve_doc_loader(
    settings: Option<&hylla_settings::SettingsDb>,
) -> Result<Option<PdfiumDocLoader>, IngestToolError> {
    resolve_doc_loader_in(settings, hylla_config::Layer::from_env()).await
}

/// [`resolve_doc_loader`] over a given `env` layer, so a test declares the
/// library path without mutating the process environment.
///
/// The library path is resolved before the gate caps are read: an ingest with
/// no PDF support reads no `doc.pdf_gate` row it would not use.
async fn resolve_doc_loader_in(
    settings: Option<&hylla_settings::SettingsDb>,
    env: hylla_config::Layer,
) -> Result<Option<PdfiumDocLoader>, IngestToolError> {
    let located = doc_loader_cascade(settings, &[hylla_config::DOC_ROW], env.clone()).await?;
    let Some(lib_path) = hylla_config::resolve_pdfium_lib_path(&located)? else {
        return Ok(None);
    };
    let cascade = doc_loader_cascade(
        settings,
        &[hylla_config::DOC_ROW, hylla_config::PDF_GATE_ROW],
        env,
    )
    .await?;
    let caps =
        hylla_doc::PdfGateCaps::from_declared(&hylla_config::resolve_pdf_gate_caps(&cascade)?)?;
    let loader = PdfiumDocLoader::bind_at(&pdfium_lib_dir(&lib_path.value), caps)?;
    Ok(Some(loader))
}

/// [`PdfiumDocLoader::bind_at`] wants the DIRECTORY containing the native
/// library, but `doc.pdfium_lib_path` (matching the value operators
/// naturally have on hand — the full path to `libpdfium.dylib`/`.so`/`.dll`
/// itself) may name the library file directly. When the configured path is
/// an existing file, this resolves to its parent directory; otherwise the
/// configured path is assumed to already be a directory. The same rule as
/// [`hylla_ingest_host::pdfium_lib_dir`].
fn pdfium_lib_dir(configured: &str) -> camino::Utf8PathBuf {
    let path = camino::Utf8Path::new(configured);
    if path.is_file() {
        path.parent()
            .map(camino::Utf8Path::to_owned)
            .unwrap_or_else(|| path.to_owned())
    } else {
        path.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_ingest::settings_translation::server_candidate;
    use hylla_model::NodeIdBuilder;
    use hylla_model::node::EmbeddingEligibility;
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;

    #[test]
    fn silent_import_interrupted_conflict_keeps_the_exact_command_line() {
        use hylla_storage::IngestDigest;

        let command = "hylla ingest abandon --artifact-id github.com/me/foo \
                       --branch dev --candidate 3000000";
        let error: IngestError<DocLoadError> = IngestError::InterruptedConflict {
            source: StorageError::IngestDigestConflict {
                artifact: ArtifactRef::new("github.com/me/foo", "dev").unwrap(),
                candidate: 3 * Snapshot::SCALE,
                expected_digest: IngestDigest::new("a".repeat(64)).unwrap(),
                actual_digest: IngestDigest::new("b".repeat(64)).unwrap(),
            },
            remedy: command.into(),
        };
        let wire = rmcp::ErrorData::from(IngestToolError::from(error));
        assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_REQUEST);
        assert_eq!(wire.message.lines().last(), Some(command));
    }

    #[test]
    fn silent_import_output_counts_all_uses_but_limits_the_reply_to_ten_files() {
        use hylla_ingest::lsp::imports::UnresolvedImport;

        let reason = "This lookup was not sent after two deadlines.";
        let empty =
            serde_json::to_vec(&IngestOutput::from(hylla_ingest::IngestReport::default())).unwrap();
        let report = hylla_ingest::IngestReport {
            nodes_written: 42,
            unresolved_imports: (0..24_000)
                .map(|i| UnresolvedImport {
                    path: format!("src/{:02}.rs", i % 12).into(),
                    line: i + 1,
                    name: "take".into(),
                    language: "rust".into(),
                    reason: (i % 3 != 0).then(|| reason.to_owned()),
                })
                .collect(),
            ..Default::default()
        };
        let bytes = serde_json::to_vec(&IngestOutput::from(report)).unwrap();
        assert!(
            bytes.len() <= empty.len() + 1024,
            "{} extra bytes",
            bytes.len() - empty.len()
        );
        let wire: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(wire["nodes_written"], 42);
        let gaps = &wire["unresolved_imports"];
        assert_eq!(gaps["total"], 24_000);
        assert_eq!(gaps["by_reason"][reason], 16_000);
        assert_eq!(gaps["by_reason"]["no target found"], 8_000);
        assert_eq!(gaps["files"].as_object().unwrap().len(), 10);
        for i in 0..10 {
            assert_eq!(gaps["files"][format!("src/{i:02}.rs")], 2_000);
        }
        assert_eq!(gaps["more_files"], 2);
        assert!(gaps.get("details").is_none());
        assert!(gaps.get("examples").is_none());
    }

    /// Protocol consumers must branch on data, not the human error text.
    #[test]
    fn missing_tool_protocol_error_keeps_server_and_hint() {
        let missing = hylla_ingest::MissingServerExecutable {
            language: "go".into(),
            command: "gopls".into(),
            executable: "go".into(),
            install_hint: Some("install-gopls".into()),
            remedy: "server hint".into(),
            message: "missing go".into(),
        };
        let error: IngestError<DocLoadError> = IngestError::CallEdges(
            hylla_ingest::lsp::calls::CallEdgeError::MissingExecutable(Box::new(missing)),
        );
        let wire = rmcp::ErrorData::from(IngestToolError::from(error));
        let data = wire.data.expect("structured failure");
        assert_eq!(data["type"], "missing_server_executable");
        assert_eq!(data["command"], "gopls");
        assert_eq!(data["executable"], "go");
        assert_eq!(data["install_hint"], "install-gopls");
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
                ready_deadline_ms: None,
                why: Some("slow macro".into()),
            }),
            ..hylla_settings::LspCandidate::new("srv", vec![])
        };
        assert_eq!(
            server_candidate(&declared).query_bounds,
            Some(hylla_ingest::QueryBounds {
                call_timeout: std::time::Duration::from_millis(1_500),
                query_deadline: std::time::Duration::from_millis(2_500),
                ready_deadline: None,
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

    /// A `doc.pdf_gate` settings.db row reaches the caps the MCP ingest binds
    /// its loader under; with no row, the shipped definition answers.
    #[tokio::test]
    async fn a_pdf_gate_settings_row_reaches_the_mcp_loader_caps() {
        let db = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("open settings");
        let caps = |cascade: &hylla_config::Cascade| {
            hylla_config::resolve_pdf_gate_caps(cascade).expect("caps resolve")
        };
        let empty = || hylla_config::Layer::from_pairs(std::iter::empty());
        let rows = &[hylla_config::DOC_ROW, hylla_config::PDF_GATE_ROW];

        let shipped = doc_loader_cascade(Some(&db), rows, empty()).await.unwrap();
        assert_eq!(caps(&shipped).max_pages.value, 10_000);

        db.setting_set(
            hylla_config::PDF_GATE_ROW,
            &serde_json::json!({"max_pages": 2}),
        )
        .await
        .expect("store the row");
        let declared = doc_loader_cascade(Some(&db), rows, empty()).await.unwrap();
        let declared = caps(&declared);
        assert_eq!(declared.max_pages.value, 2);
        assert_eq!(
            declared.max_pages.provenance,
            hylla_config::Provenance::Settings(hylla_config::PDF_GATE_ROW.into())
        );
        let gate = hylla_doc::PdfGateCaps::from_declared(&declared).expect("fits usize");
        assert_eq!(gate.max_pages, 2);

        // An unrelated malformed row is not this cascade's to read.
        db.setting_set(
            hylla_config::NOTIFY_ROW,
            &serde_json::json!({"no_such_field": 1}),
        )
        .await
        .expect("store the row");
        let still = doc_loader_cascade(Some(&db), rows, empty()).await.unwrap();
        assert_eq!(caps(&still).max_pages.value, 2);
    }

    /// The pdfium library directory for a test that binds the real loader,
    /// from the shared finder; `None` after it printed a SKIP line.
    fn pdfium_lib_dir_for_test(test: &str) -> Option<Utf8PathBuf> {
        let dir = hylla_test_support::pdfium::pdfium_lib_dir_or_skip(test)?;
        Some(Utf8PathBuf::from_path_buf(dir).expect("utf8 pdfium dir"))
    }

    /// The loader the MCP ingest binds carries the caps the settings.db row
    /// declares — the real resolve path, not just the cascade under it.
    #[tokio::test]
    async fn the_mcp_loader_binds_under_the_declared_pdf_gate_row() {
        let Some(dir) =
            pdfium_lib_dir_for_test("the_mcp_loader_binds_under_the_declared_pdf_gate_row")
        else {
            return;
        };
        let db = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("open settings");
        db.setting_set(
            hylla_config::PDF_GATE_ROW,
            &serde_json::json!({"max_pages": 2, "max_file_bytes": 4096}),
        )
        .await
        .expect("store the row");
        db.setting_set(
            hylla_config::DOC_ROW,
            &serde_json::json!({"pdfium_lib_path": dir.to_string()}),
        )
        .await
        .expect("store the row");
        let empty = hylla_config::Layer::from_pairs(std::iter::empty());
        let loader = resolve_doc_loader_in(Some(&db), empty)
            .await
            .expect("resolve")
            .expect("a library path declared in a row binds a loader");
        assert_eq!(loader.caps().max_pages, 2);
        assert_eq!(loader.caps().max_file_bytes, 4096);
    }

    /// The library path a `doc` row declares is what the loader is located
    /// from: the control with no row binds nothing, and a blank declaration is
    /// refused by its key rather than read as "no PDF support".
    #[tokio::test]
    async fn the_doc_row_declares_the_pdfium_library() {
        let db = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("open settings");
        let empty = || hylla_config::Layer::from_pairs(std::iter::empty());
        assert!(
            resolve_doc_loader_in(Some(&db), empty())
                .await
                .expect("no row, no loader")
                .is_none()
        );
        db.setting_set(
            hylla_config::DOC_ROW,
            &serde_json::json!({"pdfium_lib_path": "/nonexistent/hylla-test/pdfium"}),
        )
        .await
        .expect("store the row");
        let Err(err) = resolve_doc_loader_in(Some(&db), empty()).await else {
            panic!("a declared path that does not bind is refused, never skipped");
        };
        assert!(matches!(err, IngestToolError::DocLoaderBind(_)), "{err:?}");
        db.setting_set(
            hylla_config::DOC_ROW,
            &serde_json::json!({"pdfium_lib_path": " "}),
        )
        .await
        .expect("store the row");
        let Err(err) = resolve_doc_loader_in(Some(&db), empty()).await else {
            panic!("a blank path is refused");
        };
        assert!(
            matches!(&err, IngestToolError::Config(hylla_config::ConfigError::EmptyPathValue { key })
                if key == hylla_config::PDFIUM_LIB_PATH_KEY),
            "{err:?}"
        );
    }

    /// With no library path the ingest has no PDF support, so it reads no
    /// settings row: a malformed `doc.pdf_gate` row cannot refuse it.
    #[tokio::test]
    async fn no_pdfium_path_reads_no_settings_row() {
        let db = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("open settings");
        db.setting_set(
            hylla_config::PDF_GATE_ROW,
            &serde_json::json!({"max_page": 3}),
        )
        .await
        .expect("store the row");
        let empty = || hylla_config::Layer::from_pairs(std::iter::empty());
        assert!(
            doc_loader_cascade(Some(&db), &[hylla_config::PDF_GATE_ROW], empty())
                .await
                .is_err(),
            "control: the row is malformed and refuses when read"
        );
        assert!(
            resolve_doc_loader_in(Some(&db), empty())
                .await
                .expect("no path, no read")
                .is_none()
        );
    }

    /// A large left-out group names its first files and counts the rest, so
    /// the tool result stays small and still says how many were left out.
    #[test]
    fn a_large_not_read_group_is_folded_and_counted() {
        let mut not_read = hylla_ingest::NotRead::default();
        for i in 0..NOT_READ_FILES_NAMED + 7 {
            not_read.push(
                hylla_ingest::NotReadReason::SkipList,
                camino::Utf8PathBuf::from(format!("vendor/f{i:03}.jl")),
            );
        }
        not_read.push(
            hylla_ingest::NotReadReason::DependencyData,
            camino::Utf8PathBuf::from("Cargo.lock"),
        );
        let dtos: Vec<NotReadGroupDto> = not_read
            .groups
            .into_iter()
            .map(NotReadGroupDto::from)
            .collect();
        let vendor = &dtos[0];
        assert_eq!(vendor.reason, "skip_list");
        assert!(!vendor.read_another_way);
        assert_eq!(vendor.file_count, NOT_READ_FILES_NAMED + 7);
        assert_eq!(vendor.files.len(), NOT_READ_FILES_NAMED);
        assert_eq!(vendor.files_not_named, 7);
        let lock = &dtos[1];
        assert_eq!(lock.reason, "dependency_data");
        assert!(lock.read_another_way);
        assert_eq!((lock.file_count, lock.files_not_named), (1, 0));
    }

    /// Thousands of one-file groups at the root list the first groups of each
    /// reason and count the rest, reason by reason.
    #[test]
    fn many_not_read_groups_are_folded_per_reason_and_counted() {
        let mut not_read = hylla_ingest::NotRead::default();
        for i in 0..NOT_READ_GROUPS_NAMED + 3000 {
            not_read.push(
                hylla_ingest::NotReadReason::SkipList,
                camino::Utf8PathBuf::from(format!("img{i:05}.png")),
            );
        }
        for i in 0..NOT_READ_GROUPS_NAMED + 2 {
            not_read.push(
                hylla_ingest::NotReadReason::Hidden,
                camino::Utf8PathBuf::from(format!(".d{i:03}/a")),
            );
            not_read.push(
                hylla_ingest::NotReadReason::Hidden,
                camino::Utf8PathBuf::from(format!(".d{i:03}/b")),
            );
        }
        not_read.push(
            hylla_ingest::NotReadReason::DependencyData,
            camino::Utf8PathBuf::from("Cargo.lock"),
        );

        let (listed, folded) = fold_not_read(not_read.groups);
        assert_eq!(listed.len(), 2 * NOT_READ_GROUPS_NAMED + 1);
        assert_eq!(listed.last().map(|g| g.reason), Some("dependency_data"));
        assert_eq!(
            folded,
            [
                NotReadFoldedDto {
                    reason: "skip_list",
                    read_another_way: false,
                    groups: 3000,
                    files: 3000,
                },
                NotReadFoldedDto {
                    reason: "hidden",
                    read_another_way: false,
                    groups: 2,
                    files: 4,
                },
            ]
        );
    }

    /// A small, real single-language fixture repo — enough to exercise the
    /// bage-routed code builder without needing the native pdfium library.
    fn fixture_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join("lib.rs"),
            "pub fn greet() -> &'static str {\n    \"hello\"\n}\n",
        )
        .expect("write lib.rs");
        dir
    }

    /// One function far longer than the split size a per-ingest declaration
    /// asks for, so a graph that carries it WHOLE is a visible failure.
    fn oversized_fixture_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        let body: String = (0..40)
            .map(|i| format!("    let value_{i} = {i} * 2 + 1;\n"))
            .collect();
        std::fs::write(
            dir.path().join("lib.rs"),
            format!("pub fn wide() -> u32 {{\n{body}    value_0\n}}\n"),
        )
        .expect("write lib.rs");
        dir
    }

    /// A server whose declaration SPLITS, capped below the unsplit fixture, so
    /// a green result cannot come from a cap nothing reaches.
    async fn splitting_server(
        max_input_tokens: usize,
    ) -> (HyllaServer, Arc<SqliteStorage>, tempfile::TempDir) {
        server_over(crate::testing::splitting_content_embedding_runtime(
            max_input_tokens,
        ))
        .await
    }

    /// A server whose declaration REJECTS a piece over `max_input_tokens`.
    async fn rejecting_server(
        max_input_tokens: usize,
    ) -> (HyllaServer, Arc<SqliteStorage>, tempfile::TempDir) {
        server_over(crate::testing::rejecting_content_embedding_runtime(
            max_input_tokens,
        ))
        .await
    }

    async fn server_over(
        runtime: hylla_ingest::embedding::ContentEmbeddingRuntime,
    ) -> (HyllaServer, Arc<SqliteStorage>, tempfile::TempDir) {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(crate::testing::dimension())
            .expect("configure the declared test vector width");
        storage.ensure_schema().await.expect("ensure_schema");
        let storage = Arc::new(storage);
        let blob_dir = tempfile::tempdir().expect("blob tempdir");
        let wal = std::env::temp_dir().join(format!("hylla-gdd-wal-{}", uuid::Uuid::new_v4()));
        let server = HyllaServer::with_gdd_wal(
            ScopeBinding::unrestricted(),
            storage.clone(),
            wal,
            Ok(runtime),
        )
        .with_eligibility(crate::testing::eligibility_policy())
        .with_pairing_units(crate::testing::pairing_units())
        .with_settings(crate::testing::unit_declared_settings().await);
        (server, storage, blob_dir)
    }

    fn split_params(repo: &tempfile::TempDir, blobs: &tempfile::TempDir) -> IngestParams {
        IngestParams {
            repo: Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
                .expect("utf8 tempdir")
                .to_string(),
            artifact_id: "github.com/hylla-io/mcp-split-per-ingest".into(),
            sent_branch: None,
            version: "0.0.1".into(),
            blob_root: Some(
                Utf8PathBuf::from_path_buf(blobs.path().to_path_buf())
                    .expect("utf8 tempdir")
                    .to_string(),
            ),
            mode: IngestMode::Embeddings,
            artifact_type: "code".into(),
            prompt_profile: "default".into(),
            ignore: Vec::new(),
            split_max_chars: None,
            request_trace_path: None,
            request_trace_capacity: None,
        }
    }

    /// Every open node id of `artifact`, read back through the store rather
    /// than taken from the ingest's own report.
    async fn open_node_ids(storage: &SqliteStorage, artifact: &ArtifactRef) -> Vec<String> {
        use futures::StreamExt;
        storage
            .nodes(hylla_model::NodeQuery {
                scope: Some(hylla_model::Scope::Artifact(artifact.clone())),
                ..Default::default()
            })
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .map(|node| node.expect("node row").core.id.to_string())
            .collect()
    }

    /// Declares `chars` as the `code` type's split size, so a
    /// per-ingest size of `chars` is the type's own.
    async fn declare_code_split(server: &HyllaServer, chars: usize) {
        let db = server.settings_db().expect("settings");
        let code = hylla_settings::ProfileName::parse("code").expect("type");
        let row = db.artifact_type_get(&code).await.expect("code");
        db.artifact_type_update(
            &code,
            &row.description,
            &row.covers,
            hylla_model::TypeSplit {
                splitter: hylla_model::Splitter::Lines,
                max_chars: NonZeroUsize::new(chars).expect("positive"),
            },
        )
        .await
        .expect("declare the split");
    }

    /// A per-ingest size the `code` type does not declare is refused before any
    /// write, naming both sizes; declared on the type, it publishes.
    #[tokio::test]
    async fn mcp_ingest_split_max_chars_the_type_does_not_declare_is_refused_unwritten() {
        let (server, storage, blob_dir) = splitting_server(4_096).await;
        let repo = oversized_fixture_repo();
        let artifact = ArtifactRef::new("github.com/hylla-io/mcp-split-per-ingest", "main")
            .expect("artifact ref");
        let params = || IngestParams {
            split_max_chars: Some(NonZeroUsize::new(60).expect("positive")),
            request_trace_path: None,
            request_trace_capacity: None,
            ..split_params(&repo, &blob_dir)
        };
        let err = server
            .run_ingest(params())
            .await
            .expect_err("the code type declares 4000");
        let data = rmcp::ErrorData::from(err);
        assert_eq!(data.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert!(
            data.message.contains("4000") && data.message.contains("60"),
            "{}",
            data.message
        );
        assert!(open_node_ids(&storage, &artifact).await.is_empty());

        declare_code_split(&server, 60).await;
        server
            .run_ingest(params())
            .await
            .expect("the type's own size publishes");
    }

    /// The "per ingest" split size on the MCP surface: the field reaches the
    /// walk and the oversized unit lands as `_N` pieces, read from the rows.
    #[tokio::test]
    async fn mcp_ingest_split_max_chars_splits_the_oversized_unit_into_pieces() {
        let (server, storage, blob_dir) = splitting_server(4_096).await;
        declare_code_split(&server, 60).await;
        let repo = oversized_fixture_repo();
        let artifact = ArtifactRef::new("github.com/hylla-io/mcp-split-per-ingest", "main")
            .expect("artifact ref");

        server
            .run_ingest(IngestParams {
                split_max_chars: Some(NonZeroUsize::new(60).expect("positive")),
                request_trace_path: None,
                request_trace_capacity: None,
                ..split_params(&repo, &blob_dir)
            })
            .await
            .expect("a per-ingest split size must publish");

        let ids = open_node_ids(&storage, &artifact).await;
        let whole = format!("{artifact}/lib.rs/wide");
        assert!(
            !ids.contains(&whole),
            "the oversized unit survived whole; ids = {ids:?}"
        );
        let pieces = ids.iter().filter(|id| id.starts_with(&whole)).count();
        assert!(
            pieces > 1,
            "the oversized unit must land as `_N` pieces; ids = {ids:?}"
        );
    }

    /// The split reaches the MCP caller: which unit, its size, and the ids that
    /// replaced it. An agent holding the original id finds nothing, so a report
    /// silent about the split hides where its node went.
    #[tokio::test]
    async fn mcp_ingest_output_reports_the_split_unit_and_its_piece_ids() {
        let (server, storage, blob_dir) = splitting_server(4_096).await;
        declare_code_split(&server, 60).await;
        let repo = oversized_fixture_repo();
        let artifact = ArtifactRef::new("github.com/hylla-io/mcp-split-per-ingest", "main")
            .expect("artifact ref");

        let output = server
            .run_ingest(IngestParams {
                split_max_chars: Some(NonZeroUsize::new(60).expect("positive")),
                request_trace_path: None,
                request_trace_capacity: None,
                ..split_params(&repo, &blob_dir)
            })
            .await
            .expect("a per-ingest split size must publish");

        assert_eq!(output.split_max_chars, Some(60));
        let whole = format!("{artifact}/lib.rs/wide");
        let [split] = output.content_splits.as_slice() else {
            panic!(
                "exactly one unit exceeds 60 chars; got {:?}",
                output.content_splits
            );
        };
        assert_eq!(split.node, whole);
        assert!(split.chars > 60, "reported {} chars", split.chars);
        let mut stored: Vec<String> = open_node_ids(&storage, &artifact)
            .await
            .into_iter()
            .filter(|id| {
                id.strip_prefix(&format!("{whole}_"))
                    .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
            })
            .collect();
        stored.sort();
        let mut reported = split.pieces.clone();
        reported.sort();
        assert!(reported.len() > 1, "pieces = {reported:?}");
        assert_eq!(
            reported, stored,
            "the reported piece ids must be the ids the store holds"
        );
    }

    /// The same field with NO per-ingest size leaves the unit whole: the
    /// positive control on the test above, without which a surface that always
    /// split would pass it.
    #[tokio::test]
    async fn mcp_ingest_without_split_max_chars_leaves_the_unit_whole() {
        let (server, storage, blob_dir) = splitting_server(4_096).await;
        let repo = oversized_fixture_repo();
        let artifact = ArtifactRef::new("github.com/hylla-io/mcp-split-per-ingest", "main")
            .expect("artifact ref");

        server
            .run_ingest(split_params(&repo, &blob_dir))
            .await
            .expect("an ingest declaring no size must publish unsplit");

        let ids = open_node_ids(&storage, &artifact).await;
        assert!(
            ids.contains(&format!("{artifact}/lib.rs/wide")),
            "without a declared size nothing splits; ids = {ids:?}"
        );
    }

    /// An ingest naming no blob root on a server whose host resolved none is
    /// refused before any write, never served from a path under the working
    /// dir, which would put a blob tree inside whatever checkout the server ran from.
    #[tokio::test]
    async fn mcp_ingest_with_no_blob_root_anywhere_is_refused_unwritten() {
        let (server, storage, blob_dir) = splitting_server(4_096).await;
        let repo = oversized_fixture_repo();
        let artifact = ArtifactRef::new("github.com/hylla-io/mcp-split-per-ingest", "main")
            .expect("artifact ref");

        let err = server
            .run_ingest(IngestParams {
                blob_root: None,
                ..split_params(&repo, &blob_dir)
            })
            .await
            .expect_err("no blob root was declared by the call or the host");
        assert!(
            matches!(err, IngestToolError::BlobRootUndeclared),
            "expected the blob-root refusal, got {err:?}"
        );
        assert_eq!(
            rmcp::ErrorData::from(err).code,
            rmcp::model::ErrorCode::INVALID_PARAMS,
            "the caller fixes this by passing blob_root"
        );
        assert!(
            open_node_ids(&storage, &artifact).await.is_empty(),
            "a refused ingest wrote graph rows"
        );
    }

    /// The call's own root beats the host's; the host's serves a call naming
    /// none; with neither the call is refused.
    ///
    /// This sees `blob_root_for` only. Whether `run_ingest` feeds it the right
    /// arguments is seen only by the PDF tests below, which SKIP without pdfium,
    /// as they do in hosted CI.
    #[test]
    fn a_declared_blob_root_wins_over_the_host_root() {
        let host = Utf8PathBuf::from("/data/blobs");
        assert_eq!(
            blob_root_for(Some("/declared".into()), Some(&host)).unwrap(),
            Utf8PathBuf::from("/declared")
        );
        assert_eq!(blob_root_for(None, Some(&host)).unwrap(), host);
        assert!(matches!(
            blob_root_for(None, None),
            Err(IngestToolError::BlobRootUndeclared)
        ));
    }

    /// Ingests one real PDF with pdfium wired, naming `blob_root` only when
    /// given. Only a PDF writes blobs, so this is what shows where they land.
    /// `None` = no pdfium library here, and the caller skips.
    async fn ingest_one_pdf(
        test: &str,
        server: &HyllaServer,
        blob_root: Option<String>,
    ) -> Option<IngestOutput> {
        const LIB_KEY: &str = "HYLLA_DOC__PDFIUM_LIB_PATH";
        let dir = pdfium_lib_dir_for_test(test)?;
        // SAFETY: nextest runs each test in its own process, so no sibling
        // reads the environment while it is set.
        unsafe { std::env::set_var(LIB_KEY, dir.as_str()) };
        let repo = tempfile::tempdir().expect("repo tempdir");
        std::fs::write(
            repo.path().join("paper.pdf"),
            hylla_test_support::pdf::minimal_pdf_bytes("where do blobs go"),
        )
        .expect("write the pdf");
        let out = server
            .run_ingest(IngestParams {
                repo: Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
                    .expect("utf8 tempdir")
                    .to_string(),
                artifact_id: "github.com/hylla-io/mcp-blob-root".into(),
                sent_branch: None,
                version: "0.0.1".into(),
                blob_root,
                mode: IngestMode::Embeddings,
                artifact_type: "paper".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
            })
            .await;
        // SAFETY: see above.
        unsafe { std::env::remove_var(LIB_KEY) };
        let out = out.expect("ingest one real PDF with pdfium wired");
        assert_eq!(out.files_ingested, 1, "the PDF was not loaded: {out:?}");
        Some(out)
    }

    /// Every file under `dir`, relative to it.
    fn files_under(dir: &std::path::Path) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(at) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&at) else {
                continue;
            };
            for entry in entries {
                let path = entry.expect("dir entry").path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    out.push(path.strip_prefix(dir).unwrap().display().to_string());
                }
            }
        }
        out.sort();
        out
    }

    /// An ingest naming no blob root stores its blobs under the root the host
    /// resolved, in the `blobs/` layout, and nowhere else.
    #[tokio::test]
    async fn a_pdf_ingest_naming_no_blob_root_stores_its_blobs_under_the_host_root() {
        let (server, _storage, host_root) = server_with_storage().await;
        let server = server.with_blob_root(
            Utf8PathBuf::from_path_buf(host_root.path().to_path_buf()).expect("utf8 tempdir"),
        );
        if ingest_one_pdf(
            "a_pdf_ingest_naming_no_blob_root_stores_its_blobs_under_the_host_root",
            &server,
            None,
        )
        .await
        .is_none()
        {
            return;
        }
        let stored = files_under(host_root.path());
        assert!(!stored.is_empty(), "no blob reached the host root");
        assert!(stored.iter().all(|f| f.starts_with("blobs/")), "{stored:?}");
    }

    /// A caller's own blob root wins over the host's: every blob lands there,
    /// and the host root stays empty.
    #[tokio::test]
    async fn a_pdf_ingest_naming_a_blob_root_writes_there_not_to_the_host_root() {
        let (server, _storage, host_root) = server_with_storage().await;
        let server = server.with_blob_root(
            Utf8PathBuf::from_path_buf(host_root.path().to_path_buf()).expect("utf8 tempdir"),
        );
        let declared = tempfile::tempdir().expect("declared tempdir");
        let named = Utf8PathBuf::from_path_buf(declared.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        if ingest_one_pdf(
            "a_pdf_ingest_naming_a_blob_root_writes_there_not_to_the_host_root",
            &server,
            Some(named),
        )
        .await
        .is_none()
        {
            return;
        }
        assert!(
            !files_under(declared.path()).is_empty(),
            "no blob reached the declared root"
        );
        assert_eq!(
            files_under(host_root.path()),
            Vec::<String>::new(),
            "the host root overrode the caller's"
        );
    }

    /// The positive control for
    /// `mcp_ingest_with_no_blob_root_anywhere_is_refused_unwritten`: the same
    /// call on a server whose host resolved a blob root publishes, so that
    /// refusal is about the missing root. A code-only fixture writes no blob,
    /// so where blobs land is the PDF tests' job.
    #[tokio::test]
    async fn mcp_ingest_with_no_blob_root_uses_the_host_resolved_root() {
        let (server, storage, blob_dir) = splitting_server(4_096).await;
        let server = server.with_blob_root(
            Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf()).expect("utf8 tempdir"),
        );
        let repo = oversized_fixture_repo();
        let artifact = ArtifactRef::new("github.com/hylla-io/mcp-split-per-ingest", "main")
            .expect("artifact ref");

        server
            .run_ingest(IngestParams {
                blob_root: None,
                ..split_params(&repo, &blob_dir)
            })
            .await
            .expect("the host-resolved blob root must serve an ingest naming none");
        assert!(
            !open_node_ids(&storage, &artifact).await.is_empty(),
            "the ingest published no rows"
        );
    }

    /// The per-ingest size goes through the SAME cap check the server's own
    /// declaration went through, and refuses before any write.
    #[tokio::test]
    async fn mcp_ingest_split_max_chars_above_the_model_cap_is_refused_unwritten() {
        let (server, storage, blob_dir) = splitting_server(200).await;
        let repo = oversized_fixture_repo();
        let artifact = ArtifactRef::new("github.com/hylla-io/mcp-split-per-ingest", "main")
            .expect("artifact ref");

        let err = server
            .run_ingest(IngestParams {
                split_max_chars: Some(NonZeroUsize::new(500).expect("positive")),
                request_trace_path: None,
                request_trace_capacity: None,
                ..split_params(&repo, &blob_dir)
            })
            .await
            .expect_err("500 chars can never fit a 200-token cap");
        assert!(
            matches!(err, IngestToolError::SplitSizeAboveModelCap(_)),
            "expected the cap refusal, got {err:?}"
        );
        assert_eq!(
            rmcp::ErrorData::from(err).code,
            rmcp::model::ErrorCode::INVALID_PARAMS,
            "a size the caller declared is the caller's to fix"
        );
        assert!(
            open_node_ids(&storage, &artifact).await.is_empty(),
            "a refused per-ingest size wrote graph rows"
        );
    }

    /// A per-ingest size applies in every mode: a structure-only ingest cuts
    /// the oversized unit into the same pieces an embedding one does, so the
    /// graph matches one enriched later.
    #[tokio::test]
    async fn mcp_ingest_split_max_chars_cuts_the_same_pieces_in_every_mode() {
        let repo = oversized_fixture_repo();
        let artifact = ArtifactRef::new("github.com/hylla-io/mcp-split-per-ingest", "main")
            .expect("artifact ref");
        let mut graphs = Vec::new();
        for mode in [IngestMode::Structural, IngestMode::Embeddings] {
            let (server, storage, blob_dir) = splitting_server(4_096).await;
            declare_code_split(&server, 60).await;
            server
                .run_ingest(IngestParams {
                    mode,
                    split_max_chars: Some(NonZeroUsize::new(60).expect("positive")),
                    request_trace_path: None,
                    request_trace_capacity: None,
                    ..split_params(&repo, &blob_dir)
                })
                .await
                .unwrap_or_else(|e| panic!("{mode:?}: a per-ingest size must publish: {e}"));
            let mut ids = open_node_ids(&storage, &artifact).await;
            ids.sort();
            graphs.push(ids);
        }
        let whole = format!("{artifact}/lib.rs/wide");
        assert!(
            !graphs[0].contains(&whole)
                && graphs[0].iter().filter(|id| id.starts_with(&whole)).count() > 1,
            "the structure-only ingest cut the unit; ids = {:?}",
            graphs[0]
        );
        assert_eq!(graphs[0], graphs[1], "both modes publish the same nodes");
    }

    /// A server over a corpus opened at the SAME declared width the test
    /// content-embedding runtime carries — a differently-configured index
    /// rejects on the runtime/storage width match before any embed runs.
    /// Hands the concrete store back so a probe can read persisted vector rows
    /// rather than trust the ingest's own report.
    async fn server_with_storage() -> (HyllaServer, Arc<SqliteStorage>, tempfile::TempDir) {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        // Width BEFORE schema: the vector DDL renders its column from the
        // configured width, so configuring after leaves an unbuilt index.
        storage
            .configure_embedding_dim(crate::testing::dimension())
            .expect("configure the declared test vector width");
        storage.ensure_schema().await.expect("ensure_schema");
        let storage = Arc::new(storage);
        let blob_dir = tempfile::tempdir().expect("blob tempdir");
        (
            HyllaServer::new(ScopeBinding::unrestricted(), storage.clone())
                .with_settings(crate::testing::unit_declared_settings().await),
            storage,
            blob_dir,
        )
    }

    async fn server() -> (HyllaServer, tempfile::TempDir) {
        let (server, _storage, blob_dir) = server_with_storage().await;
        (server, blob_dir)
    }

    /// The CODE, not the body: `internal_error` renders opaquely in MCP
    /// clients, so a message-only assertion passes while the operator never
    /// sees the remedy. The control case pins that unwedged failures stay
    /// server faults — the classification is narrow, not a blanket downgrade.
    #[test]
    fn wedged_ingest_checkpoint_is_caller_actionable_not_a_server_fault() {
        let artifact = ArtifactRef::new("github.com/hylla-io/wedged", "main").unwrap();
        let wedged = || StorageError::IngestPayloadVersionUnsupported {
            artifact: artifact.clone(),
            candidate: 3 * Snapshot::SCALE,
            found: 9,
            expected: 1,
        };

        let direct: rmcp::ErrorData = IngestToolError::Storage(wedged()).into();
        assert_eq!(direct.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert!(
            direct.message.contains("hylla ingest abandon"),
            "remedy survives the wire mapping, got {}",
            direct.message
        );

        let via_pipeline: rmcp::ErrorData =
            IngestToolError::from(IngestError::<DocLoadError>::ReadCheckpoint(wedged())).into();
        assert_eq!(via_pipeline.code, rmcp::model::ErrorCode::INVALID_PARAMS);

        let backend: rmcp::ErrorData =
            IngestToolError::Storage(StorageError::IngestCheckpointUnsupported).into();
        assert_eq!(backend.code, rmcp::model::ErrorCode::INTERNAL_ERROR);
    }

    #[test]
    fn request_trace_status_reaches_mcp_output() {
        for path in [None, Some(Utf8PathBuf::from("evidence/requests.jsonl"))] {
            let output = IngestOutput::from(hylla_ingest::IngestReport {
                request_trace_path: path.clone(),
                ..Default::default()
            });
            let wire = serde_json::to_value(output).expect("wire report");
            match path {
                Some(path) => {
                    assert_eq!(wire["request_trace_path"], path.as_str());
                    assert_eq!(wire["request_trace_status"], "written");
                }
                None => {
                    assert!(wire["request_trace_path"].is_null());
                    assert_eq!(wire["request_trace_status"], "disabled: no path declared");
                }
            }
        }
    }

    #[test]
    fn combined_request_trace_failure_keeps_mcp_primary_classification() {
        let primary = || {
            IngestError::<DocLoadError>::EditSessionOpen(hylla_ingest::EditSessionOpen {
                artifact: ArtifactRef::new("trace-primary", "main").unwrap(),
                band: 1,
                row_count: 1,
                edge_row_count: 0,
            })
        };
        let direct: rmcp::ErrorData = IngestToolError::from(primary()).into();
        let combined: rmcp::ErrorData = IngestToolError::from(IngestError::IngestAndRequestTrace {
            primary: Box::new(primary()),
            trace: hylla_ingest::lsp::trace::TraceError {
                path: "trace.jsonl".into(),
                kind: hylla_ingest::lsp::trace::TraceFailureKind::Write,
                cause: "disk write refused".into(),
            },
        })
        .into();
        assert_eq!(combined.code, direct.code);
        assert_eq!(combined.data, direct.data);
        assert!(combined.message.contains("disk write refused"));
    }

    #[test]
    fn request_trace_destination_failure_is_caller_actionable() {
        let error: rmcp::ErrorData = IngestToolError::from(
            IngestError::<DocLoadError>::RequestTrace(hylla_ingest::lsp::trace::TraceError {
                path: "/declared/evidence/existing.jsonl".into(),
                kind: hylla_ingest::lsp::trace::TraceFailureKind::DestinationExists,
                cause: "File exists".to_owned(),
            }),
        )
        .into();
        assert_eq!(error.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert!(error.message.contains("/declared/evidence/existing.jsonl"));
    }

    fn trace_failure_code(
        kind: hylla_ingest::lsp::trace::TraceFailureKind,
    ) -> rmcp::model::ErrorCode {
        let error: rmcp::ErrorData = IngestToolError::from(
            IngestError::<DocLoadError>::RequestTrace(hylla_ingest::lsp::trace::TraceError {
                path: "/declared/evidence/trace.jsonl".into(),
                kind,
                cause: "retained real cause".to_owned(),
            }),
        )
        .into();
        assert!(error.message.contains("retained real cause"));
        error.code
    }

    macro_rules! trace_failure_arm {
        ($test:ident, $kind:ident, $code:ident) => {
            #[test]
            fn $test() {
                assert_eq!(
                    trace_failure_code(hylla_ingest::lsp::trace::TraceFailureKind::$kind),
                    rmcp::model::ErrorCode::$code
                );
            }
        };
    }
    trace_failure_arm!(
        request_trace_bad_path_is_invalid_params,
        InvalidPath,
        INVALID_PARAMS
    );
    trace_failure_arm!(
        request_trace_invalid_capacity_is_invalid_params,
        InvalidCapacity,
        INVALID_PARAMS
    );
    trace_failure_arm!(request_trace_open_failure_is_internal, Open, INTERNAL_ERROR);
    trace_failure_arm!(
        request_trace_write_failure_is_internal,
        Write,
        INTERNAL_ERROR
    );
    trace_failure_arm!(request_trace_sync_failure_is_internal, Sync, INTERNAL_ERROR);
    trace_failure_arm!(
        request_trace_full_channel_is_internal,
        ChannelFull,
        INTERNAL_ERROR
    );
    trace_failure_arm!(
        request_trace_closed_channel_is_internal,
        ChannelClosed,
        INTERNAL_ERROR
    );
    trace_failure_arm!(
        request_trace_writer_task_failure_is_internal,
        WriterTask,
        INTERNAL_ERROR
    );

    #[test]
    fn incomplete_request_trace_declaration_is_caller_actionable() {
        let error: rmcp::ErrorData = IngestToolError::RequestTraceDeclaration.into();
        assert_eq!(error.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert!(error.message.contains("request_trace_path"));
        assert!(error.message.contains("request_trace_capacity"));
    }

    /// The MCP `IngestOutput` must mirror the reconcile sweep the underlying
    /// `IngestReport` carries — a destructive working-band cleanup is never
    /// invisible to the MCP caller (NO SILENT CAPS).
    #[test]
    fn ingest_output_carries_the_reconcile_report() {
        let report = hylla_ingest::IngestReport {
            files_walked: 1,
            files_ingested: 1,
            nodes_written: 3,
            reconcile: hylla_storage::ReconcileReport {
                working_rows_removed: 2,
                committed_rows_reopened: 1,
                bands_ahead: vec![4],
                reopen_anomalies: vec!["node:conflicting-later-truth".to_string()],
            },
            ..Default::default()
        };
        let out: IngestOutput = report.into();
        assert_eq!(out.reconcile.working_rows_removed, 2);
        assert_eq!(out.reconcile.committed_rows_reopened, 1);
        assert_eq!(out.reconcile.bands_ahead, vec![4]);
        // W11-5c ruling 2: the reopen-guard anomaly MUST survive the DTO From —
        // a From that drops it (the pre-fix breach) fails this assert.
        assert_eq!(
            out.reconcile.reopen_anomalies,
            vec!["node:conflicting-later-truth".to_string()],
        );
        // And it serializes onto the wire (JsonSchema-backed) with the fields.
        let json = serde_json::to_value(&out).expect("serialize");
        assert_eq!(json["reconcile"]["working_rows_removed"], 2);
        assert_eq!(
            json["reconcile"]["reopen_anomalies"][0],
            "node:conflicting-later-truth"
        );
    }

    /// An agent ingests through MCP, so the stated cross-file gap has to be
    /// HERE: a language that lost its edges and says nothing on this wire is
    /// exactly the invisible gap that trades a wrong edge for a silent one.
    #[test]
    fn ingest_output_names_every_unserved_language_on_the_wire() {
        let report = hylla_ingest::IngestReport {
            files_walked: 4,
            files_ingested: 4,
            unserved_languages: vec![
                hylla_ingest::UnservedLanguage {
                    language: "go".to_owned(),
                    files: 3,
                },
                hylla_ingest::UnservedLanguage {
                    language: "zig".to_owned(),
                    files: 1,
                },
            ],
            ..Default::default()
        };
        let out: IngestOutput = report.into();
        let json = serde_json::to_value(&out).expect("serialize");
        assert_eq!(json["unserved_languages"][0]["language"], "go");
        assert_eq!(json["unserved_languages"][0]["files"], 3);
        assert_eq!(json["unserved_languages"][1]["language"], "zig");
        assert_eq!(json["unserved_languages"][1]["files"], 1);
    }

    /// An agent reads only this wire, so a server queried without a ready
    /// signal is named HERE with what that means; an ingest with none says
    /// neither.
    #[test]
    fn ingest_output_names_every_server_without_a_ready_signal_on_the_wire() {
        let report = hylla_ingest::IngestReport {
            files_walked: 1,
            files_ingested: 1,
            servers_without_ready_signal: vec![hylla_ingest::ServerWithoutReadySignal {
                language: "python".to_owned(),
                command: "pyright-langserver".to_owned(),
            }],
            ..Default::default()
        };
        let json = serde_json::to_value(IngestOutput::from(report)).expect("serialize");
        assert_eq!(
            json["servers_without_ready_signal"],
            serde_json::json!([{"language": "python", "command": "pyright-langserver"}])
        );
        assert_eq!(
            json["ready_signal_warning"],
            hylla_ingest::NO_READY_SIGNAL_WARNING
        );
        let quiet = serde_json::to_value(IngestOutput::from(hylla_ingest::IngestReport::default()))
            .expect("serialize");
        assert_eq!(quiet["servers_without_ready_signal"], serde_json::json!([]));
        assert_eq!(quiet["ready_signal_warning"], serde_json::Value::Null);
    }

    /// Go's missing `implements` edges are named on the wire an agent reads,
    /// with the reason, so zero edges is never read as "nothing implements".
    #[test]
    fn ingest_output_names_every_implements_gap_on_the_wire() {
        let report = hylla_ingest::IngestReport {
            implements_gaps: vec![
                hylla_ingest::ImplementsGap {
                    language: "go".to_owned(),
                    reason: hylla_ingest::ImplementsGapReason::NothingDeclaredImplementable,
                },
                hylla_ingest::ImplementsGap {
                    language: "zig".to_owned(),
                    reason: hylla_ingest::ImplementsGapReason::ServerCannotAnswer,
                },
            ],
            ..Default::default()
        };
        let out: IngestOutput = report.into();
        let json = serde_json::to_value(&out).expect("serialize");
        assert_eq!(json["implements_gaps"][0]["language"], "go");
        assert_eq!(
            json["implements_gaps"][0]["reason"],
            "nothing_declared_implementable"
        );
        assert_eq!(json["implements_gaps"][1]["language"], "zig");
        assert_eq!(json["implements_gaps"][1]["reason"], "server_cannot_answer");
    }

    /// A body-less declaration left with no edge to its body is named on the
    /// wire with the reason, so its ungrounded summary is never read as complete.
    #[test]
    fn ingest_output_names_every_declared_body_gap_on_the_wire() {
        let report = hylla_ingest::IngestReport {
            declared_body_gaps: vec![
                hylla_ingest::DeclaredBodyGap {
                    node_id: "a".to_owned(),
                    reason: hylla_ingest::DeclaredBodyGapReason::NameAbsentFromSpan,
                },
                hylla_ingest::DeclaredBodyGap {
                    node_id: "b".to_owned(),
                    reason: hylla_ingest::DeclaredBodyGapReason::ServerPlacedNowhere,
                },
            ],
            ..Default::default()
        };
        let out: IngestOutput = report.into();
        let json = serde_json::to_value(&out).expect("serialize");
        assert_eq!(json["declared_body_gaps"][0]["node_id"], "a");
        assert_eq!(
            json["declared_body_gaps"][0]["reason"],
            "name_absent_from_span"
        );
        assert_eq!(json["declared_body_gaps"][1]["node_id"], "b");
        assert_eq!(
            json["declared_body_gaps"][1]["reason"],
            "server_placed_nowhere"
        );
    }

    #[test]
    fn ingest_output_bounds_call_hierarchy_files_but_counts_every_reason_on_the_wire() {
        let report = hylla_ingest::IngestReport {
            call_hierarchy_gaps: (0..24_000)
                .rev()
                .map(|i| hylla_ingest::CallHierarchyGap {
                    node_id: format!("caller{i}"),
                    path: Some(format!("src/{:02}.rs", i % 12)),
                    reason: (i % 12 == 11).then(|| "No answer before the deadline.".to_owned()),
                })
                .collect(),
            ..Default::default()
        };
        let wire = serde_json::to_value(IngestOutput::from(report)).unwrap();
        let files: std::collections::BTreeMap<_, _> =
            (0..10).map(|i| (format!("src/{i:02}.rs"), 2000)).collect();
        let examples: Vec<_> = (23_990..24_000)
            .rev()
            .map(|i| {
                let reason = if i == 23_999 {
                    "No answer before the deadline."
                } else {
                    "no callable placed"
                };
                serde_json::json!({"node_id": format!("caller{i}"), "reason": reason})
            })
            .collect();
        assert_eq!(
            wire["call_hierarchy_gaps"],
            serde_json::json!({
                "total": 24_000,
                "by_reason": {
                    "no callable placed": 22_000,
                    "No answer before the deadline.": 2000,
                },
                "files": files,
                "more_files": 2,
                "examples": examples,
            })
        );
        assert!(wire.get("call_hierarchy_gaps_total").is_none());
        assert!(wire.get("unanswered_calls").is_none());
    }

    /// A re-export left with no edge to what it exposes is named on the wire
    /// with where it is and why.
    #[test]
    fn ingest_output_names_every_re_export_gap_on_the_wire() {
        let gap = |line, name: Option<&str>, reason| hylla_ingest::ReExportGap {
            node_id: "a".to_owned(),
            path: "src/lib.rs".to_owned(),
            line,
            name: name.map(str::to_owned),
            reason,
        };
        let report = hylla_ingest::IngestReport {
            re_export_gaps: vec![
                gap(1, None, hylla_ingest::ReExportGapReason::NoNameToPlace),
                gap(
                    2,
                    Some("nothere"),
                    hylla_ingest::ReExportGapReason::ServerPlacedNowhere,
                ),
                gap(
                    3,
                    Some("./index"),
                    hylla_ingest::ReExportGapReason::ReExportsItself,
                ),
            ],
            ..Default::default()
        };
        let out: IngestOutput = report.into();
        let json = serde_json::to_value(&out).expect("serialize");
        let gaps = &json["re_export_gaps"];
        assert_eq!(gaps[0]["path"], "src/lib.rs");
        assert_eq!(gaps[0]["line"], 1);
        assert_eq!(gaps[0]["node_id"], "a");
        assert_eq!(gaps[0]["reason"], "no_name_to_place");
        assert!(gaps[0].get("name").is_none(), "{gaps}");
        assert_eq!(gaps[1]["reason"], "server_placed_nowhere");
        assert_eq!(gaps[1]["name"], "nothere");
        assert_eq!(gaps[2]["reason"], "re_exports_itself");
        assert_eq!(gaps[2]["name"], "./index");
    }

    /// The load-bearing acceptance behavior: ingesting a real fixture
    /// repo through the tool populates the graph with real, non-zero counts.
    #[tokio::test]
    async fn tools_ingest_ingests_a_real_fixture_repo_with_non_zero_counts() {
        let (server, blob_dir) = server().await;
        let repo = fixture_repo();
        let repo_path = Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();

        let out = server
            .run_ingest(IngestParams {
                repo: repo_path,
                artifact_id: "github.com/hylla-io/mcp-ingest-fixture".into(),
                sent_branch: None,
                version: "0.0.1".into(),
                blob_root: Some(blob_root),
                mode: IngestMode::Embeddings,
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
            })
            .await
            .expect("ingest a real fixture repo");

        assert_eq!(out.files_walked, 1);
        assert_eq!(out.files_ingested, 1);
        assert_eq!(out.files_skipped, 0);
        assert!(out.skipped.is_empty());
        assert!(out.nodes_written > 0, "expected non-zero nodes: {out:?}");
        assert_eq!(
            out.windows_closed, 0,
            "first-ever ingest has no prior window"
        );
    }

    /// EMBEDDINGS REQUIRED at the MCP ingest surface: the runtime the server
    /// was built with actually REACHES the pipeline, so an `hylla_ingest` of
    /// eligible content leaves persisted vector rows behind.
    ///
    /// Proven by reading the rows back through SQLite's own engine, never from
    /// the ingest's success report — a report can be green over a wholly
    /// vector-less publish, which is precisely the falsifier. `k` exceeds the
    /// node count the ingest wrote, so a full result set cannot be a truncation
    /// artifact, and every hit is cross-checked against a real graph node.
    ///
    /// What embeds is the language's DECLARED unit rule: the fixture's function
    /// carries a content vector, while the file that holds it is declared a
    /// container and carries none, its bytes already held by that function.
    #[tokio::test]
    async fn mcp_ingest_of_eligible_content_persists_queryable_embedding_rows() {
        let (server, storage, blob_dir) = server_with_storage().await;
        let repo = fixture_repo();
        let repo_path = Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let artifact = ArtifactRef::new("github.com/hylla-io/mcp-embedding-fixture", "main")
            .expect("artifact ref");

        let out = server
            .run_ingest(IngestParams {
                repo: repo_path,
                artifact_id: "github.com/hylla-io/mcp-embedding-fixture".into(),
                sent_branch: None,
                version: "0.0.1".into(),
                blob_root: Some(blob_root),
                mode: IngestMode::Embeddings,
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
            })
            .await
            .expect("ingest eligible content through the MCP surface");
        assert!(out.nodes_written > 0, "fixture must be eligible: {out:?}");

        let scope = hylla_model::Scope::Artifact(artifact.clone());
        let k = u32::try_from(out.nodes_written)
            .expect("fixture node count fits u32")
            .checked_add(1)
            .expect("k exceeds the written node count");
        let hits = storage
            .vector()
            .expect("corpus opened with vector capability")
            .top_k(
                &crate::testing::expected_vector(),
                std::num::NonZeroU32::new(k).expect("non-zero k"),
                Some(&scope),
            )
            .await
            .expect("query the persisted vectors");

        // EXACT IDENTITIES, not a count: a regression that embeds some other
        // content-bearing node while omitting the intended one keeps the count
        // and would pass. Identity is built from the ingest inputs, never read
        // back out of the result under test.
        let node_id = |segments: &[&str]| {
            segments
                .iter()
                .fold(NodeIdBuilder::new(&artifact), |b, s| {
                    b.segment((*s).to_string())
                })
                .build()
        };
        let file = node_id(&["lib.rs"]);
        let unit = node_id(&["lib.rs", "greet"]);
        let got: std::collections::BTreeSet<_> = hits.iter().map(|hit| hit.id.clone()).collect();
        assert_eq!(
            got,
            std::collections::BTreeSet::from([unit.clone()]),
            "only the declared content-unit carries a content vector"
        );

        // The file is EXCLUDED BY DECLARATION, not by accident: it is in the
        // graph and structurally eligible (its bytes are right there), and the
        // shipped rust rule still classes it a container whose bytes already
        // live in the units it holds. A structural regression that blanked its
        // content would otherwise reproduce this same empty result.
        let written: Vec<_> = futures::StreamExt::collect::<Vec<_>>(storage.nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        }))
        .await;
        let file_node = written
            .iter()
            .map(|n| n.as_ref().expect("node row"))
            .find(|n| n.core.id == file)
            .expect("the fixture's whole-file node");
        assert_eq!(file_node.core.kind, hylla_model::node::SOURCE_FILE_KIND);
        assert_eq!(
            file_node.core.embedding_eligibility(),
            EmbeddingEligibility::Eligible,
            "the container holds bytes, so its omission is the declaration's doing: {file_node:?}"
        );

        // And the omission is REPORTED, with the reason naming the declaration.
        // An unembedded node the caller cannot see is the silence the invariant
        // forbids.
        let ineligible = out
            .content_ineligible
            .as_ref()
            .expect("the configured arm reports its omissions");
        let file_omission = ineligible
            .iter()
            .find(|o| o.node == file.to_string())
            .unwrap_or_else(|| panic!("the container must be reported: {ineligible:?}"));
        assert_eq!(file_omission.reason, "declared_not_unit");

        // The persisted rows and the REPORTED receipt must agree: a rejection
        // that the caller cannot observe does not satisfy EMBEDDINGS REQUIRED.
        assert_eq!(
            out.content_embedded,
            Some(u64::try_from(hits.len()).expect("hit count fits u64")),
            "MCP output must report the embedding receipt: {out:?}"
        );
    }

    /// The exemption leg: a zero-eligible ingest is a legitimate PASS,
    /// and the caller still gets a receipt. The server always carries a runtime,
    /// so the run takes the configured arm and reports `Some(0)` — `None` would
    /// mean no vector capability at all and must not be produced here.
    #[tokio::test]
    async fn mcp_ingest_of_zero_eligible_content_reports_a_zero_receipt() {
        let (server, storage, blob_dir) = server_with_storage().await;
        let repo = tempfile::tempdir().expect("empty repo tempdir");
        let repo_path = Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let artifact = ArtifactRef::new("github.com/hylla-io/mcp-zero-eligible-fixture", "main")
            .expect("artifact ref");

        let out = server
            .run_ingest(IngestParams {
                repo: repo_path,
                artifact_id: "github.com/hylla-io/mcp-zero-eligible-fixture".into(),
                sent_branch: None,
                version: "0.0.1".into(),
                blob_root: Some(blob_root),
                mode: IngestMode::Embeddings,
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
            })
            .await
            .expect("a zero-eligible ingest is a pass, never a failure");

        let written: Vec<_> = futures::StreamExt::collect::<Vec<_>>(storage.nodes(NodeQuery {
            scope: Some(hylla_model::Scope::Artifact(artifact)),
            ..Default::default()
        }))
        .await;
        for node in &written {
            let node = node.as_ref().expect("node row");
            assert_ne!(
                node.core.embedding_eligibility(),
                EmbeddingEligibility::Eligible,
                "fixture must carry no eligible content: {node:?}"
            );
        }
        assert_eq!(
            out.content_embedded,
            Some(0),
            "configured-arm zero-eligible run reports a zero receipt: {out:?}"
        );
    }

    /// A repo pairing one under-cap file with one whose content genuinely
    /// exceeds the test runtime's declared 8192-token guard, so the pipeline
    /// itself decides the rejection. Distinct words defeat any token merging
    /// that could put the large file back under the cap.
    /// A cap a piece of `over_cap_repo`'s const at the shipped split size is
    /// over, and its small function is under: every ingest cuts at that size,
    /// so only a piece still over the model's cap meets `reject`.
    const OVER_CAP_TOKENS: usize = 256;

    fn over_cap_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join("small.rs"),
            "pub fn greet() -> &'static str {\n    \"hello\"\n}\n",
        )
        .expect("write small.rs");
        let corpus: String = (0..20_000).map(|i| format!("word{i} ")).collect();
        std::fs::write(
            dir.path().join("huge.rs"),
            format!("pub const CORPUS: &str = \"{corpus}\";\n"),
        )
        .expect("write huge.rs");
        dir
    }

    /// Under the declared `reject` policy, content the guard REALLY finds over
    /// the configured cap stops the ingest: a graph missing an eligible node's
    /// vector is invalid, so a parked rejection is never a success. Driven
    /// through the production pipeline rather than a constructed value.
    ///
    /// The refusal precedes apply, so not even the under-cap sibling lands.
    #[tokio::test]
    async fn mcp_ingest_refuses_real_over_cap_content_before_any_write() {
        let (server, storage, blob_dir) = rejecting_server(OVER_CAP_TOKENS).await;
        let repo = over_cap_repo();
        let repo_path = Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let artifact_id = "github.com/hylla-io/mcp-over-cap-fixture";

        let err = server
            .run_ingest(IngestParams {
                repo: repo_path,
                artifact_id: artifact_id.into(),
                sent_branch: None,
                version: "0.0.1".into(),
                blob_root: Some(blob_root),
                mode: IngestMode::Embeddings,
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
            })
            .await
            .expect_err("over-cap content under reject must refuse the ingest");

        let IngestToolError::Ingest(inner) = &err else {
            panic!("expected a pipeline refusal, got {err:?}");
        };
        let IngestError::EmbeddingAfterReconcile {
            source: EmbeddingExecutionError::Preflight(stage),
            ..
        } = inner.as_ref()
        else {
            panic!("expected a preflight refusal, got {inner:?}");
        };
        assert!(
            matches!(stage.as_ref(), EmbeddingLowerError::OverCapRefused { .. }),
            "expected OverCapRefused, got {stage:?}"
        );

        let artifact = ArtifactRef::new(artifact_id, "main").expect("artifact");
        let written: Vec<_> = futures::StreamExt::collect::<Vec<_>>(storage.nodes(NodeQuery {
            scope: Some(hylla_model::Scope::Artifact(artifact)),
            ..Default::default()
        }))
        .await;
        assert!(
            written.is_empty(),
            "refusal must write no node: {written:?}"
        );
    }

    /// The caller fixes an over-cap carried summary by declaring a larger
    /// model, so it renders as their input, never an opaque internal error.
    #[test]
    fn a_carried_summary_over_cap_refusal_is_invalid_params() {
        let err = IngestToolError::from(IngestError::<DocLoadError>::EmbeddingAfterReconcile {
            reconcile: Box::new(hylla_storage::ReconcileReport::empty()),
            source: EmbeddingExecutionError::Preflight(Box::new(
                EmbeddingLowerError::CarriedSummaryOverCap { events: Vec::new() },
            )),
        });
        assert_eq!(
            rmcp::ErrorData::from(err).code,
            rmcp::model::ErrorCode::INVALID_PARAMS
        );
    }

    /// Every split refusal is fixed by the caller — a declared size, the
    /// ignore list, or the file — so each renders as their input.
    #[test]
    fn split_refusals_are_invalid_params() {
        let over = || hylla_ingest::ClusterOverSize {
            at_byte: 3,
            chars: 5,
            limit: 4,
        };
        let unit =
            NodeIdBuilder::new(&ArtifactRef::new("github.com/me/split", "main").expect("artifact"))
                .segment("a.rs")
                .build();
        let cases = [
            (
                "a unit over the size",
                IngestError::<DocLoadError>::Split(hylla_ingest::SplitError::ClusterOverSize {
                    unit,
                    source: over(),
                }),
            ),
            (
                "a PDF page over the size",
                IngestError::<DocLoadError>::Build(hylla_ingest::RunFileError::DocLoad(
                    hylla_ingest::builder::docload::DocLoadBuildError::Chunk {
                        path: Utf8PathBuf::from("paper.pdf"),
                        page: 2,
                        source: over(),
                    },
                )),
            ),
        ];
        for (case, err) in cases {
            assert_eq!(
                rmcp::ErrorData::from(IngestToolError::from(err)).code,
                rmcp::model::ErrorCode::INVALID_PARAMS,
                "{case}"
            );
        }
    }

    /// A refusal the caller cannot act on is as bad as a silent one: it must
    /// say WHICH node and WHY, on the wire error the MCP caller actually sees.
    ///
    /// Identity is built from the ingest inputs rather than the output under
    /// test: one file yields SEVERAL nodes, so a record naming only the
    /// containing FILE leaves the real over-cap node unaccounted — and that
    /// file, being a declared container, is never an embed candidate at all.
    #[tokio::test]
    async fn mcp_ingest_refusal_names_which_node_was_over_cap_and_why() {
        let (server, _storage, blob_dir) = rejecting_server(OVER_CAP_TOKENS).await;
        let repo = over_cap_repo();
        let repo_path = Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let artifact_id = "github.com/hylla-io/mcp-rejection-reason-fixture";

        let err = server
            .run_ingest(IngestParams {
                repo: repo_path.clone(),
                artifact_id: artifact_id.into(),
                sent_branch: None,
                version: "0.0.1".into(),
                blob_root: Some(blob_root),
                mode: IngestMode::Embeddings,
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
            })
            .await
            .expect_err("over-cap content under reject must refuse the ingest");
        let events = match &err {
            IngestToolError::Ingest(inner) => match inner.as_ref() {
                IngestError::EmbeddingAfterReconcile {
                    source: EmbeddingExecutionError::Preflight(stage),
                    ..
                } => match stage.as_ref() {
                    EmbeddingLowerError::OverCapRefused { events } => events.clone(),
                    other => panic!("expected OverCapRefused, got {other:?}"),
                },
                other => panic!("expected a preflight refusal, got {other:?}"),
            },
            other => panic!("expected a pipeline refusal, got {other:?}"),
        };
        let wire = rmcp::ErrorData::from(err);
        assert_eq!(
            wire.code,
            rmcp::model::ErrorCode::INVALID_PARAMS,
            "the caller fixes an over-cap refusal, so it must not render opaquely"
        );

        let artifact = ArtifactRef::new(artifact_id, "main").expect("artifact");
        let huge = "huge.rs";
        let small = "small.rs";
        let node_id = |path: &str, decl: Option<&str>| {
            let builder = NodeIdBuilder::new(&artifact).segment(path.to_string());
            match decl {
                Some(decl) => builder.segment(decl).build(),
                None => builder.build(),
            }
            .to_string()
        };
        // Only the oversized const's pieces: a whole-file node is a declared
        // CONTAINER, so its bytes never reach the guard and it can never be
        // the offender. Its under-cap sibling's own unit embeds instead.
        let corpus = node_id(huge, Some("CORPUS"));
        // Nodes that must never be named: the const's whole id, which its
        // pieces replaced, the two containers, whose bytes the guard never
        // sees, and the under-cap unit that embeds fine.
        let innocent: std::collections::BTreeSet<String> = [
            corpus.clone(),
            node_id(huge, None),
            node_id(small, None),
            node_id(small, Some("greet")),
        ]
        .into();

        let reported: std::collections::BTreeSet<String> =
            events.iter().map(|event| event.node.clone()).collect();
        assert_eq!(
            reported.len(),
            events.len(),
            "one record per node, never a duplicate standing in for a missing one: {events:?}"
        );
        assert!(
            !reported.is_empty()
                && reported
                    .iter()
                    .all(|node| node.starts_with(&format!("{corpus}_"))),
            "the refused nodes are pieces of the over-cap const: {events:?}"
        );
        assert!(
            reported.is_disjoint(&innocent),
            "containers and under-cap units are never named offenders: {events:?}"
        );

        for event in &events {
            assert_eq!(event.policy, "reject");
            let tokens = event.tokens.expect("a preflight-measured size");
            assert!(
                tokens > u64::try_from(event.cap).expect("cap fits u64"),
                "the reported reason must be the real over-cap fact: {event:?}"
            );
            assert!(!event.model.is_empty(), "the deciding model must be named");
            let named = format!("{} ({tokens} tokens)", event.node);
            assert!(
                wire.message.contains(&named),
                "the wire message must carry each node and its size: {named} not in {}",
                wire.message
            );
        }
    }

    /// The live-wiring proof for the MCP side: with `HYLLA_DOC__
    /// PDFIUM_LIB_PATH` naming the native pdfium library FILE, ingesting a
    /// two-PDF corpus loads both PDFs, every page of each, rather than
    /// skipping them. Mirrors `hylla-cli`'s `cmd::ingest` test of the same
    /// name/shape.
    #[tokio::test]
    async fn tools_ingest_wires_the_configured_pdfium_lib_path_and_loads_real_pdfs() {
        let Some(dir) = pdfium_lib_dir_for_test(
            "tools_ingest_wires_the_configured_pdfium_lib_path_and_loads_real_pdfs",
        ) else {
            return;
        };
        let lib_path = dir.join(hylla_test_support::pdfium::LIBRARY_NAME);
        let papers = tempfile::tempdir().expect("papers tempdir");
        for (name, pages) in [
            (
                "one.pdf",
                &[&["Paper one, page one."][..], &["Page two."]][..],
            ),
            (
                "two.pdf",
                &[&["Paper two.", "", "Its second line."][..]][..],
            ),
        ] {
            std::fs::write(
                papers.path().join(name),
                hylla_test_support::pdf::paged_pdf_bytes(pages),
            )
            .expect("write a paper");
        }
        let papers_dir = Utf8PathBuf::from_path_buf(papers.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();

        let (server, blob_dir) = server().await;
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();

        // SAFETY: this test runs alone in its own `cargo nextest` process
        // (nextest's default process-per-test isolation) — see
        // `hylla-config`'s own `from_env`-reading tests for the same
        // rationale this crate's sibling CLI test also documents.
        unsafe {
            std::env::set_var("HYLLA_DOC__PDFIUM_LIB_PATH", lib_path.as_str());
        }
        let out = server
            .run_ingest(IngestParams {
                repo: papers_dir,
                artifact_id: "github.com/hylla-io/mcp-pdf-wiring-fixture".into(),
                sent_branch: None,
                version: "0.0.1".into(),
                blob_root: Some(blob_root),
                mode: IngestMode::Embeddings,
                artifact_type: "paper".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
            })
            .await;
        // SAFETY: see above.
        unsafe {
            std::env::remove_var("HYLLA_DOC__PDFIUM_LIB_PATH");
        }
        let out = out.expect("ingest the PDF corpus with pdfium wired");

        assert_eq!(out.files_ingested, 2, "both PDFs must be loaded");
        assert_eq!(
            out.files_skipped, 0,
            "no PDF should be skipped once doc.pdfium_lib_path is wired: {out:?}"
        );
        // Two `doc.Doc` + three `doc.Page` + at least one `doc.Chunk` per page:
        // only a loader that read every page reaches it.
        assert!(
            out.nodes_written >= 8,
            "expected a doc, its pages and their chunks for both PDFs, got: {out:?}"
        );
    }

    /// The snapshot is auto-derived by ingest-count at the COMMITTED band
    /// (never the caller's raw `version`), so graph rows land at
    /// `committed(1) = 1_000_000` (`snapshot_start % SCALE == 0`) on a first
    /// ingest and advance to `committed(2)` on a repeat — matching the CLI. The
    /// old raw `Snapshot::new(version)` (a sub-`SCALE` band-0 value a later GDD
    /// edit / reconcile sweep would destroy) is gone.
    #[tokio::test]
    async fn tools_ingest_mints_committed_bands_by_ingest_count() {
        use hylla_model::{NodeQuery, Scope};
        let (server, blob_dir) = server().await;
        let repo = fixture_repo();
        let repo_path = Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let artifact = ArtifactRef::new("github.com/hylla-io/mcp-ingest-band", "main").unwrap();

        let mk = |version: &str| IngestParams {
            repo: repo_path.clone(),
            artifact_id: "github.com/hylla-io/mcp-ingest-band".into(),
            sent_branch: None,
            version: version.into(),
            blob_root: Some(blob_root.clone()),
            mode: IngestMode::Embeddings,
            artifact_type: "code".into(),
            prompt_profile: "default".into(),
            ignore: Vec::new(),
            split_max_chars: None,
            request_trace_path: None,
            request_trace_capacity: None,
        };

        // Caller supplies release identity 0.0.5 — the SNAPSHOT ignores it,
        // minting committed(1) by ingest-count.
        server.run_ingest(mk("0.0.5")).await.expect("first ingest");
        assert_eq!(
            server
                .storage()
                .get_artifact(&artifact)
                .await
                .unwrap()
                .latest_version,
            Snapshot::committed(1).unwrap(),
            "first ingest lands committed band 1"
        );

        // Every ingested node's open row sits on the committed(1) boundary.
        let seen: Vec<_> =
            futures::StreamExt::collect::<Vec<_>>(server.storage().nodes(NodeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                ..Default::default()
            }))
            .await;
        assert!(!seen.is_empty(), "ingest wrote nodes");
        for node in &seen {
            let node = node.as_ref().expect("node row");
            let vs = node.version.snapshot_start.value();
            assert!(
                Snapshot::new(vs).is_committed(),
                "node {vs} on a committed boundary"
            );
            assert_eq!(vs, Snapshot::committed(1).unwrap().value());
        }

        // Repeat ingest advances to committed(2) — auto ingest-count is always
        // forward, so a caller can never drive a non-forward snapshot.
        server.run_ingest(mk("0.0.9")).await.expect("second ingest");
        assert_eq!(
            server
                .storage()
                .get_artifact(&artifact)
                .await
                .unwrap()
                .latest_version,
            Snapshot::committed(2).unwrap(),
            "repeat ingest advances by exactly one committed band"
        );
    }

    /// End-to-end: an MCP ingest lands at committed(1), and a subsequent
    /// GDD edit (`advance_working`) off that committed row is a clean FIRST EDIT
    /// (never a `SubScaleExpected` reject), with the pre-edit committed content
    /// still resolvable at `as_of committed(1)` — the reachable
    /// "GDD-edit-after-raw-ingest" data-loss path is closed. Pre-fix, ingest
    /// wrote a sub-`SCALE` band-0 snapshot the advance would misclassify and a
    /// reconcile sweep would destroy.
    #[tokio::test]
    async fn mcp_ingest_then_gdd_edit_preserves_content() {
        use hylla_model::{NodeQuery, Scope, SnapshotPredicate};
        use hylla_storage::WorkingAdvance;
        let (server, blob_dir) = server().await;
        let repo = fixture_repo();
        let repo_path = Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let artifact = ArtifactRef::new("github.com/hylla-io/mcp-gdd-e2e", "main").unwrap();

        server
            .run_ingest(IngestParams {
                repo: repo_path,
                artifact_id: "github.com/hylla-io/mcp-gdd-e2e".into(),
                sent_branch: None,
                version: "0.0.1".into(),
                blob_root: Some(blob_root),
                mode: IngestMode::Embeddings,
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
            })
            .await
            .expect("ingest");

        // A byte-addressable ingested decl (carries a locator ⇒ a region_hash).
        let nodes: Vec<_> =
            futures::StreamExt::collect::<Vec<_>>(server.storage().nodes(NodeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                ..Default::default()
            }))
            .await;
        let original = nodes
            .into_iter()
            .map(|r| r.expect("node row"))
            .find(|n| n.core.locator.is_some())
            .expect("a located ingested node");
        assert_eq!(
            original.version.snapshot_start,
            Snapshot::committed(1).unwrap(),
            "ingested at committed(1), not a sub-SCALE band-0 value"
        );
        let region = original.core.locator.as_ref().unwrap().region_hash.clone();

        // GDD first edit off the committed(1) row → working(1,1), edited content.
        let mut edited = original.clone();
        edited.core.content = Some("EDITED".to_string());
        let report = server
            .storage()
            .advance_working(WorkingAdvance {
                node: edited,
                expected_snapshot: Snapshot::committed(1).unwrap(),
                expected_region_hash: region,
            })
            .await
            .expect("gdd first edit on the committed-band ingest (no SubScaleExpected reject)");
        assert!(report.first_edit, "committed(1) ⇒ a first edit");
        assert_eq!(report.new_snapshot, Snapshot::working(1, 1).unwrap());

        // HEAD shows the edit; the pre-edit committed content is preserved.
        let head = server
            .storage()
            .get_node(&Scope::Artifact(artifact.clone()), &original.core.id)
            .await
            .expect("head node");
        assert_eq!(head.core.content.as_deref(), Some("EDITED"));

        let as_of: Vec<_> =
            futures::StreamExt::collect::<Vec<_>>(server.storage().nodes(NodeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                snapshot: Some(SnapshotPredicate::at(Snapshot::committed(1).unwrap())),
                ..Default::default()
            }))
            .await;
        let pre = as_of
            .into_iter()
            .map(|r| r.expect("node row"))
            .find(|n| n.core.id == original.core.id)
            .expect("committed(1) history still resolvable — no data loss");
        assert_eq!(
            pre.core.content, original.core.content,
            "pre-edit committed content preserved"
        );
    }

    /// GUARD: [`StorageAdapter`] overrides EVERY [`Storage`] method. It is the
    /// only handle the MCP ingest path holds, so an inherited default is the
    /// real adapter's behaviour silently replaced by the trait's — the method
    /// set is ranged over from the trait's own bytes, never counted, so a NEW
    /// trait method reddens this until it is forwarded.
    #[tokio::test]
    async fn the_ingest_adapter_forwards_durable_embedding_jobs() {
        let storage = SqliteStorage::open_in_memory_as(hylla_storage_sqlite::StoreRole::Work)
            .await
            .unwrap();
        storage
            .configure_embedding_dim(std::num::NonZeroU32::new(3).unwrap())
            .unwrap();
        storage.ensure_schema().await.unwrap();
        storage.ensure_vector_schema().await.unwrap();
        storage.ensure_work_receipt_schema().await.unwrap();
        let adapter = StorageAdapter(Arc::new(storage));
        crate::testing::assert_work_embedding_job_round_trip(&adapter).await;
    }

    #[test]
    fn the_ingest_adapter_forwards_every_storage_method() {
        let trait_methods = crate::testing::storage_trait_methods();
        assert!(
            !trait_methods.is_empty(),
            "the trait scan found no methods, so it read the wrong bytes"
        );
        let forwarded = crate::testing::method_names_in_block(
            include_str!("ingest.rs"),
            "impl Storage for StorageAdapter",
        );
        assert_eq!(
            trait_methods.difference(&forwarded).collect::<Vec<_>>(),
            Vec::<&String>::new(),
            "StorageAdapter inherits a Storage default instead of forwarding to the real adapter"
        );
        assert_eq!(
            forwarded.difference(&trait_methods).collect::<Vec<_>>(),
            Vec::<&String>::new(),
            "StorageAdapter overrides a name the trait does not declare, so one scan is wrong"
        );
    }

    /// An open GDD edit session refuses an MCP ingest before any write, exactly
    /// as it refuses a CLI ingest: the refusal reads the working band THROUGH
    /// [`StorageAdapter`].
    #[tokio::test]
    async fn mcp_ingest_refuses_over_an_open_edit_session() {
        use hylla_model::{NodeQuery, Scope};
        use hylla_storage::WorkingAdvance;
        let (server, blob_dir) = server().await;
        let repo = fixture_repo();
        let repo_path = Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let artifact = ArtifactRef::new("github.com/hylla-io/mcp-edit-session", "main").unwrap();
        let params = |version: &str| IngestParams {
            repo: repo_path.clone(),
            artifact_id: "github.com/hylla-io/mcp-edit-session".into(),
            sent_branch: None,
            version: version.into(),
            blob_root: Some(blob_root.clone()),
            mode: IngestMode::Embeddings,
            artifact_type: "code".into(),
            prompt_profile: "default".into(),
            ignore: Vec::new(),
            split_max_chars: None,
            request_trace_path: None,
            request_trace_capacity: None,
        };
        server.run_ingest(params("0.0.1")).await.expect("ingest");

        let nodes: Vec<_> =
            futures::StreamExt::collect::<Vec<_>>(server.storage().nodes(NodeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                ..Default::default()
            }))
            .await;
        let original = nodes
            .into_iter()
            .map(|r| r.expect("node row"))
            .find(|n| n.core.locator.is_some())
            .expect("a located ingested node");
        let region = original.core.locator.as_ref().unwrap().region_hash.clone();
        let mut edited = original.clone();
        edited.core.content = Some("EDITED".to_string());
        server
            .storage()
            .advance_working(WorkingAdvance {
                node: edited,
                expected_snapshot: Snapshot::committed(1).unwrap(),
                expected_region_hash: region,
            })
            .await
            .expect("open an edit session");

        // Through the tool's own wire: the refusal is the caller's to resolve
        // (commit or abandon), and its fields ride as typed data.
        let wire = server
            .hylla_ingest_tool(Parameters(params("0.0.2")))
            .await
            .map(|_| ())
            .expect_err("an open edit session must refuse the ingest");
        assert_eq!(
            wire.code,
            rmcp::model::ErrorCode::INVALID_PARAMS,
            "{wire:?}"
        );
        let data = wire.data.expect("the refusal rides as data");
        assert_eq!(data["type"], "edit_session_open", "{data}");
        assert_eq!(
            data["artifact"]["artifact_id"], "github.com/hylla-io/mcp-edit-session",
            "{data}"
        );
        assert_eq!(data["artifact"]["branch"], "main", "{data}");
        assert_eq!(data["band"], 1, "{data}");
        // The located Rust node and its three incident links each close and reopen.
        assert_eq!(data["row_count"], 8);
        assert_eq!(data["edge_row_count"], 6);
        assert!(wire.message.contains(
            "8 stored rows, including 6 link rows. Editing a node also carries its links."
        ));
        assert!(wire.message.contains("gdd commit"), "{}", wire.message);
        let head = server
            .storage()
            .get_node(&Scope::Artifact(artifact.clone()), &original.core.id)
            .await
            .expect("head node");
        assert_eq!(
            head.core.content.as_deref(),
            Some("EDITED"),
            "the agent's edit survives the refused ingest"
        );
    }

    /// A denied wire name is rejected before the pipeline ever
    /// runs — proven the same way `tools::gdd`'s out-of-scope test proves
    /// the write-side gate, but for the tool-identity gate `hylla_ingest`
    /// (a privileged, `full`-tier-only tool) actually uses.
    #[tokio::test]
    async fn hylla_ingest_tool_rejects_a_denied_wire_name_before_running() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let mut binding = ScopeBinding::unrestricted();
        binding.tools_deny = std::collections::HashSet::from([String::from("hylla_ingest")]);
        let server = HyllaServer::new(binding, Arc::new(storage));

        let err = server
            .scope()
            .check_tool("hylla_ingest")
            .expect_err("hylla_ingest must be denied by this binding");
        assert_eq!(
            err,
            crate::McpError::ToolNotEnabled {
                wire_name: "hylla_ingest".into()
            }
        );
    }

    /// G-encoding: an MCP-recorded release version is encoded as a decimal number through the
    /// SAME shared encoding the CLI uses, so the stored `snapshot_versions.
    /// version` equals `Version::from_semver(..)` byte-for-byte (round-trip vs
    /// CLI's decimal encoding). Pre-fix the raw caller `i64` was stored unencoded.
    #[tokio::test]
    async fn mcp_release_version_decimal_identically_to_cli() {
        let (server, blob_dir) = server().await;
        let repo = fixture_repo();
        let repo_path = Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let artifact = ArtifactRef::new("github.com/hylla-io/mcp-encoding", "main").unwrap();

        server
            .run_ingest(IngestParams {
                repo: repo_path,
                artifact_id: "github.com/hylla-io/mcp-encoding".into(),
                sent_branch: None,
                version: "1.2.3".into(),
                blob_root: Some(blob_root),
                mode: IngestMode::Embeddings,
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
            })
            .await
            .expect("ingest");

        let rows = server
            .storage()
            .snapshot_versions(&artifact)
            .await
            .expect("snapshot_versions");
        // CLI records `parse_release_version -> Version::from_semver(..).value()`
        // — the MCP surface must land the IDENTICAL decimal integer.
        assert_eq!(rows.len(), 1, "one mapping row recorded");
        assert_eq!(
            rows[0].version,
            Some(ReleaseStamp::semver(Version::from_semver(1, 2, 3).unwrap())),
            "MCP-recorded version == CLI SemverDecimal stamp"
        );
    }

    /// G-encoding: a malformed release string is rejected UP-FRONT — before any
    /// ingest write — so NO mapping row (and no nodes) are recorded. Locks the
    /// "disk/graph mutation must not precede a rejectable parse" ordering.
    #[tokio::test]
    async fn mcp_malformed_release_version_records_no_mapping_row() {
        let (server, blob_dir) = server().await;
        let repo = fixture_repo();
        let repo_path = Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let artifact = ArtifactRef::new("github.com/hylla-io/mcp-bad-encoding", "main").unwrap();

        let err = server
            .run_ingest(IngestParams {
                repo: repo_path,
                artifact_id: "github.com/hylla-io/mcp-bad-encoding".into(),
                sent_branch: None,
                version: "1.2.3-rc.1".into(),
                blob_root: Some(blob_root),
                mode: IngestMode::Embeddings,
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
            })
            .await
            .expect_err("malformed release version must be a loud reject");
        assert!(
            matches!(err, IngestToolError::ReleaseVersion(_)),
            "typed ReleaseVersion reject, got {err:?}"
        );

        // No committed band, no mapping row: the parse fails before any write.
        assert!(
            matches!(
                server.storage().get_artifact(&artifact).await,
                Err(StorageError::ArtifactNotFound(_))
            ),
            "malformed version left no ingested artifact"
        );
        assert!(
            server
                .storage()
                .snapshot_versions(&artifact)
                .await
                .expect("snapshot_versions")
                .is_empty(),
            "malformed version left no mapping row"
        );
    }

    /// G-encoding: versions recorded via the MCP surface and a value recorded
    /// exactly as the CLI does (`Version::from_semver(..).value()`) share ONE
    /// encoding, so the V4 range resolver's `i64` ordering is release order
    /// across a MIXED CLI+MCP corpus (the mis-ordering bug this unit closes).
    #[tokio::test]
    async fn mcp_and_cli_recorded_versions_order_consistently() {
        let (server, blob_dir) = server().await;
        let repo = fixture_repo();
        let repo_path = Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let artifact = ArtifactRef::new("github.com/hylla-io/mcp-mixed-order", "main").unwrap();

        // Two MCP ingests record 1.0.0 then 1.2.0 (advancing committed bands).
        for v in ["1.0.0", "1.2.0"] {
            server
                .run_ingest(IngestParams {
                    repo: repo_path.clone(),
                    artifact_id: "github.com/hylla-io/mcp-mixed-order".into(),
                    sent_branch: None,
                    version: v.into(),
                    blob_root: Some(blob_root.clone()),
                    mode: IngestMode::Embeddings,
                    artifact_type: "code".into(),
                    prompt_profile: "default".into(),
                    ignore: Vec::new(),
                    split_max_chars: None,
                    request_trace_path: None,
                    request_trace_capacity: None,
                })
                .await
                .expect("ingest");
        }

        let rows = server
            .storage()
            .snapshot_versions(&artifact)
            .await
            .expect("snapshot_versions");
        let recorded: Vec<i64> = rows
            .iter()
            .filter_map(|r| r.version.map(|s| s.value))
            .collect();
        // A CLI ingest of 1.1.0 would record this exact packed value; it sorts
        // strictly BETWEEN the two MCP-recorded values ⇒ one shared encoding.
        let cli_1_1_0 = Version::from_semver(1, 1, 0).unwrap().value();
        let mcp_1_0_0 = Version::from_semver(1, 0, 0).unwrap().value();
        let mcp_1_2_0 = Version::from_semver(1, 2, 0).unwrap().value();
        assert!(recorded.contains(&mcp_1_0_0) && recorded.contains(&mcp_1_2_0));
        assert!(
            mcp_1_0_0 < cli_1_1_0 && cli_1_1_0 < mcp_1_2_0,
            "mixed CLI+MCP encodings order by release: {mcp_1_0_0} < {cli_1_1_0} < {mcp_1_2_0}"
        );
    }

    /// A repo pairing one all-UTF-8 file with one carrying a raw `0xFF` byte —
    /// a byte no UTF-8 sequence may contain at any position — so the pipeline
    /// itself, not the test, decides the omission.
    fn invalid_utf8_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join("small.rs"),
            "pub fn greet() -> &'static str {\n    \"hello\"\n}\n",
        )
        .expect("write small.rs");
        let mut bytes = b"pub fn tag() -> &'static str {\n    \"".to_vec();
        bytes.extend_from_slice(&[0xFF, 0xFE]);
        bytes.extend_from_slice(b"\"\n}\n");
        std::fs::write(dir.path().join("broken.rs"), &bytes).expect("write broken.rs");
        dir
    }

    /// The invalid-UTF-8 half of EMBEDDINGS REQUIRED: `prepared_count`
    /// subtracts these SEPARATELY from the ineligible ones, so such a node
    /// PASSED eligibility and still exits with no embedding. Unreported, it is
    /// exactly the silence the invariant forbids.
    ///
    /// Identity and offsets are derived from the ingest inputs and the
    /// fixture's own bytes, never read back out of the record under test: a
    /// self-consistent record naming the containing FILE instead of the decl,
    /// or carrying a shifted-but-decodable range, leaves the real eligible node
    /// unaccounted while the report still looks complete. Asserted on the
    /// SERIALIZED wire, since a field existing only in Rust is unobservable to
    /// the MCP caller.
    #[tokio::test]
    async fn mcp_ingest_reports_a_real_invalid_utf8_rejection() {
        let (server, _storage, blob_dir) = server_with_storage().await;
        let repo = invalid_utf8_repo();
        let repo_path = Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let artifact_id = "github.com/hylla-io/mcp-invalid-utf8-fixture";

        let out = server
            .run_ingest(IngestParams {
                repo: repo_path.clone(),
                artifact_id: artifact_id.into(),
                sent_branch: None,
                version: "0.0.1".into(),
                blob_root: Some(blob_root),
                mode: IngestMode::Embeddings,
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
            })
            .await
            .expect("an invalid-UTF-8 omission is a reported outcome, never a failure");

        let broken = "broken.rs";
        let artifact = ArtifactRef::new(artifact_id, "main").expect("artifact");
        let expected_node = NodeIdBuilder::new(&artifact)
            .segment(broken)
            .segment("tag")
            .build();
        let source = std::fs::read(format!("{repo_path}/{broken}"))
            .expect("the fixture the test itself wrote");
        let decl_start = source
            .windows(3)
            .position(|w| w == b"pub")
            .expect("the fixture's own decl opener");
        let decl_end = source
            .iter()
            .rposition(|b| *b == b'}')
            .expect("the fixture's own decl close")
            + 1;
        let invalid_at = source
            .iter()
            .position(|b| *b == 0xFF)
            .expect("the fixture's own invalid byte");

        let json = serde_json::to_value(&out).expect("serialize");
        let omissions = json["content_invalid_utf8"]
            .as_array()
            .expect("the configured arm reports a list, never null");
        assert_eq!(
            omissions.len(),
            1,
            "the fixture holds exactly one non-UTF-8 decl: {json}"
        );

        let omission = &omissions[0];
        assert_eq!(
            omission["node"].as_str(),
            Some(expected_node.as_str()),
            "the omitted node is the decl, not merely something under broken.rs: {omission}"
        );
        assert_eq!(
            omission["path"].as_str(),
            Some(broken),
            "the reported path names the fixture file: {omission}"
        );
        let start = usize::try_from(omission["start_byte"].as_u64().expect("a start byte"))
            .expect("offset fits usize");
        let end = usize::try_from(omission["end_byte"].as_u64().expect("an end byte"))
            .expect("offset fits usize");
        assert_eq!(
            (start, end),
            (decl_start, decl_end),
            "the anchored range is the decl's, measured from the fixture bytes: {omission}"
        );
        let valid_up_to = omission["valid_up_to"].as_u64().expect("a valid_up_to");
        assert_eq!(
            start + usize::try_from(valid_up_to).expect("offset fits usize"),
            invalid_at,
            "valid_up_to must land on the fixture's own invalid byte: {omission}"
        );

        let error = std::str::from_utf8(&source[start..end])
            .expect_err("the reported range must be the really-undecodable one");
        assert_eq!(
            valid_up_to,
            u64::try_from(error.valid_up_to()).expect("offset fits u64"),
            "the reported reason must be the real decode failure: {omission}"
        );
        assert_eq!(
            omission["error_len"].as_u64(),
            error
                .error_len()
                .map(|len| u64::try_from(len).expect("length fits u64")),
            "the reported sequence length must be the real one: {omission}"
        );

        // One non-UTF-8 FILE yields TWO unembedded content nodes, and the decl
        // above accounts for only one. The whole-file node carries no locator,
        // so it can never appear in `content_invalid_utf8`; counting only the
        // decl leaves it unaccounted while the report still looks complete.
        let expected_file_node = NodeIdBuilder::new(&artifact).segment(broken).build();
        let ineligible = json["content_ineligible"]
            .as_array()
            .expect("the configured arm reports a list, never null");
        let non_utf8: Vec<&serde_json::Value> = ineligible
            .iter()
            .filter(|record| record["reason"].as_str() == Some("non_utf8_source"))
            .collect();
        assert_eq!(
            non_utf8.len(),
            1,
            "the fixture holds exactly one non-UTF-8 file node: {json}"
        );
        assert_eq!(
            non_utf8[0]["node"].as_str(),
            Some(expected_file_node.as_str()),
            "the omitted node is broken.rs's whole-file node: {json}"
        );
        assert_ne!(
            expected_file_node.as_str(),
            expected_node.as_str(),
            "file node and decl node must be distinct identities: {json}"
        );

        // Exact count, not "> 0": small.rs contributes only its DECL, its own
        // whole-file node being a declared container, and nothing from
        // broken.rs may embed. A regression that embeds or omits a different
        // set would survive a loose bound.
        assert_eq!(
            out.content_embedded,
            Some(1),
            "the UTF-8 sibling's declared unit embeds alongside the omissions: {out:?}"
        );

        // The two files are omitted for DIFFERENT, separately reported reasons,
        // and collapsing them would hide a real decode failure behind a routine
        // container omission: broken.rs has bytes that will not decode, while
        // small.rs decodes fine and is simply not a content-embedding unit.
        let small_file_node = NodeIdBuilder::new(&artifact).segment("small.rs").build();
        let small_omission = ineligible
            .iter()
            .find(|record| record["node"].as_str() == Some(small_file_node.as_str()))
            .unwrap_or_else(|| panic!("the sibling's container must be reported: {json}"));
        assert_eq!(
            small_omission["reason"].as_str(),
            Some("declared_not_unit"),
            "a decodable file is omitted by declaration, never as a decode failure: {json}"
        );
    }

    /// The skip list reaches the agent: the lists as applied, with provenance,
    /// and every skipped file with the literal that dropped it.
    #[test]
    fn the_skip_list_and_every_skipped_file_reach_the_output() {
        let mut declared = SkipList::from_literals(&["drop.txt"], &["vendor"], &[]);
        declared.filenames.provenance = "settings:ingest.skip".to_owned();
        let mut not_read = hylla_ingest::NotRead::default();
        not_read.push(hylla_ingest::NotReadReason::SkipList, "vendor/a.go".into());
        let report = hylla_ingest::IngestReport {
            skip_list: SkipListReport {
                declared: Some(Box::new(declared)),
            },
            not_read,
            ..Default::default()
        };
        let out = serde_json::to_value(IngestOutput::from(report)).expect("serialize");
        assert_eq!(
            out["skip_list"],
            serde_json::json!({
                "declared": {
                    "filenames": {"literals": ["drop.txt"], "provenance": "settings:ingest.skip"},
                    "dirs": {"literals": ["vendor"], "provenance": "built-in default"},
                    "extensions": {"literals": [], "provenance": "built-in default"},
                },
            })
        );
        assert_eq!(out["not_read"][0]["reason"], "skip_list");
        assert_eq!(
            out["not_read"][0]["files"],
            serde_json::json!(["vendor/a.go"])
        );
    }

    /// A lock not read reaches the agent with its reader and reason, and a
    /// read one with what of it gave no edge.
    #[test]
    fn the_ingest_output_names_each_lock_file_and_why_one_was_not_read() {
        let report = hylla_ingest::IngestReport {
            lockfile_dependencies: serde_json::from_value(serde_json::json!([
                {
                    "path": "old/pnpm-lock.yaml",
                    "ecosystem": "npm",
                    "graph": {"packages_written": 0, "edges_written": 0,
                              "edges_unresolved": 0, "edges_self_referential": 0},
                    "not_read": {"reader": "Pnpm", "reason": "lockfileVersion 5.4 is not read"}
                },
                {
                    "path": "poetry.lock",
                    "ecosystem": "pypi",
                    "graph": {"packages_written": 9, "edges_written": 7,
                              "edges_unresolved": 2, "edges_self_referential": 0,
                              "optional_not_locked": 3}
                }
            ]))
            .expect("lock reports"),
            ..Default::default()
        };
        let out = serde_json::to_value(IngestOutput::from(report)).expect("serialize");
        assert_eq!(
            out["lockfile_dependencies"],
            serde_json::json!([
                {
                    "path": "old/pnpm-lock.yaml",
                    "ecosystem": "npm",
                    "not_read": {
                        "reader": "Pnpm",
                        "reason": "lockfileVersion 5.4 is not read",
                        "shadowed": false
                    },
                    "edges_unresolved": 0,
                    "optional_not_locked": 0
                },
                {
                    "path": "poetry.lock",
                    "ecosystem": "pypi",
                    "not_read": null,
                    "edges_unresolved": 2,
                    "optional_not_locked": 3
                }
            ])
        );
    }

    /// Vectorless runs must stay distinguishable from configured-and-empty ones:
    /// `null` is "no omission surface exists", `[]` is "nothing was omitted".
    /// Collapsing them would make an unreported omission indistinguishable from
    /// an absent capability.
    #[test]
    fn ineligible_projection_keeps_null_and_empty_distinct() {
        let mut out = IngestOutput::from(hylla_ingest::IngestReport::default());
        assert!(
            serde_json::to_value(&out).expect("serialize")["content_ineligible"].is_null(),
            "a run with no vector capability reports no omission surface"
        );

        out.content_ineligible = Some(Vec::new());
        assert_eq!(
            serde_json::to_value(&out).expect("serialize")["content_ineligible"]
                .as_array()
                .map(Vec::len),
            Some(0),
            "configured-and-nothing-omitted must not serialize as null"
        );

        out.content_ineligible = Some(vec![IneligibleOmissionDto {
            node: "node".into(),
            reason: "no_content",
        }]);
        assert_eq!(
            serde_json::to_value(&out).expect("serialize")["content_ineligible"]
                .as_array()
                .map(Vec::len),
            Some(1)
        );
    }

    async fn published_nodes(
        storage: &Arc<SqliteStorage>,
        artifact: &ArtifactRef,
    ) -> Vec<hylla_model::Node> {
        futures::StreamExt::collect::<Vec<_>>(storage.nodes(NodeQuery {
            scope: Some(hylla_model::Scope::Artifact(artifact.clone())),
            ..Default::default()
        }))
        .await
        .into_iter()
        .map(|row| row.expect("node row"))
        .collect()
    }

    /// The default is FULL, and FULL refuses here rather than degrading.
    ///
    /// Params are DESERIALIZED from a wire payload that OMITS `mode` — a Rust
    /// struct literal would exercise the `Default` impl, not the wire default,
    /// and a default that only applies when named is not a default.
    ///
    /// The zero-nodes half is what separates REFUSED from SILENTLY DEGRADED: an
    /// `Err` alone is also what a tool returns after publishing a structural
    /// graph and reporting a problem, and that graph is indistinguishable on the
    /// wire from a summarized one.
    #[tokio::test]
    async fn an_omitted_mode_is_full_and_refuses_leaving_the_corpus_empty() {
        let (server, storage, blob_dir) = server_with_storage().await;
        let repo = fixture_repo();
        let repo_path = Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let artifact_id = "github.com/hylla-io/mcp-default-mode-fixture";
        let artifact = ArtifactRef::new(artifact_id, "main").expect("artifact ref");

        let params: IngestParams = serde_json::from_value(serde_json::json!({
            "repo": repo_path,
            "artifact_id": artifact_id,
            "version": "0.0.1",
            "blob_root": blob_root,
            "artifact_type": "code",
            "prompt_profile": "default",
        }))
        .expect("a wire payload carrying no mode still parses");
        assert_eq!(params.mode, IngestMode::Full, "omission means full");

        let err = server
            .run_ingest(params)
            .await
            .expect_err("full has no enrichment route on this surface");
        assert!(
            matches!(err, IngestToolError::EnrichmentUnavailable),
            "the refusal must be the typed mode refusal, not an incidental \
             failure: {err:?}"
        );
        let wire: rmcp::ErrorData = err.into();
        assert!(
            wire.message.contains("no enrichment route"),
            "the refusal must NAME what it cannot do: {}",
            wire.message
        );
        assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);

        let nodes = published_nodes(&storage, &artifact).await;
        assert!(
            nodes.is_empty(),
            "a refused ingest must publish NOTHING; found {} node(s)",
            nodes.len()
        );
    }

    /// An older agent may still send `branch`. The one the checkout has is
    /// ignored; any other is refused as the caller's to fix, and nothing is
    /// stored under it.
    #[tokio::test]
    async fn a_sent_branch_the_checkout_has_is_ignored_and_another_is_refused() {
        let (server, storage, blob_dir) = server_with_storage().await;
        let repo = fixture_repo();
        let repo_path = Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let artifact_id = "github.com/hylla-io/mcp-sent-branch-fixture";
        // (the branch sent, whether it is stored); a folder outside git is on `main`.
        for (sent, stored) in [("dev", false), ("main", true)] {
            let params: IngestParams = serde_json::from_value(serde_json::json!({
                "repo": repo_path,
                "artifact_id": artifact_id,
                "branch": sent,
                "version": "0.0.1",
                "blob_root": blob_root,
                "mode": "structural",
                "artifact_type": "code",
                "prompt_profile": "default",
            }))
            .expect("an old payload with a branch still parses");
            let artifact = ArtifactRef::new(artifact_id, sent).expect("artifact ref");
            let got = server.run_ingest(params).await;
            if stored {
                got.unwrap_or_else(|e| panic!("{sent}: {e}"));
                assert!(
                    !published_nodes(&storage, &artifact).await.is_empty(),
                    "{sent}"
                );
                continue;
            }
            let wire: rmcp::ErrorData = got.expect_err(sent).into();
            for want in [sent, "leave the branch out"] {
                assert!(
                    wire.message.contains(want),
                    "{want:?} not in {}",
                    wire.message
                );
            }
            assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS, "{sent}");
            assert!(
                published_nodes(&storage, &artifact).await.is_empty(),
                "{sent}"
            );
        }
    }

    /// The guard: the refusal is scoped to `full` alone, so the tiers that
    /// legitimately do less still run.
    ///
    /// Both narrow tiers are driven, because each fails differently under a
    /// refusal widened to every mode. `embeddings` COMPLETES and lands rows
    /// over real content. `structural` withholds the embedder and declares the
    /// ingest structural-only, so over the same eligible content
    /// it also completes: every node it published and the artifact carry the
    /// label, and the output carries the warning.
    #[tokio::test]
    async fn an_explicit_narrow_mode_is_not_refused_and_still_publishes_nodes() {
        let (server, storage, blob_dir) = server_with_storage().await;
        let repo = fixture_repo();
        let repo_path = Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let artifact_id = "github.com/hylla-io/mcp-narrow-mode-fixture";
        let artifact = ArtifactRef::new(artifact_id, "main").expect("artifact ref");

        let out = server
            .run_ingest(IngestParams {
                repo: repo_path.clone(),
                artifact_id: artifact_id.into(),
                sent_branch: None,
                version: "0.0.1".into(),
                blob_root: Some(blob_root.clone()),
                mode: IngestMode::Embeddings,
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
            })
            .await
            .expect("an explicitly declared narrow ingest is not refused");

        assert!(out.nodes_written > 0, "the narrow tier publishes: {out:?}");
        let nodes = published_nodes(&storage, &artifact).await;
        assert!(
            !nodes.is_empty(),
            "the report's count must be backed by real rows"
        );

        assert_eq!(out.structural_only, None, "{out:?}");

        let structural_id = "github.com/hylla-io/mcp-structural-mode-fixture";
        let structural = server
            .run_ingest(IngestParams {
                repo: repo_path,
                artifact_id: structural_id.into(),
                sent_branch: None,
                version: "0.0.1".into(),
                blob_root: Some(blob_root),
                mode: IngestMode::Structural,
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
            })
            .await
            .expect("structural publishes eligible content under a label");
        assert_eq!(
            structural.structural_only.as_deref(),
            Some(hylla_ingest::STRUCTURAL_ONLY_WARNING),
            "{structural:?}"
        );
        assert_eq!(structural.content_embedded, None, "{structural:?}");
        let structural_artifact = ArtifactRef::new(structural_id, "main").expect("artifact ref");
        let nodes = published_nodes(&storage, &structural_artifact).await;
        assert!(!nodes.is_empty(), "structural published nothing");
        assert!(
            nodes.iter().all(|n| n.core.structural_only),
            "an unlabelled structural node"
        );
        assert!(
            Storage::get_artifact(storage.as_ref(), &structural_artifact)
                .await
                .expect("artifact metadata")
                .structural_only
        );
    }

    /// The selector is DECLARED on the wire, so a client can discover it from
    /// `tools/list` rather than guessing. Says nothing about any mode ever
    /// enriching here.
    ///
    /// The accepted spellings are checked by round-tripping the wire tokens
    /// themselves, never by substring-matching the rendered schema — a longer
    /// neighbouring token would satisfy a `contains`.
    #[tokio::test]
    async fn the_generated_tool_schema_declares_the_mode_selector() {
        let (server, _storage, _blob_dir) = server_with_storage().await;
        let tool = server
            .visible_router_tools()
            .into_iter()
            .find(|t| t.name == "hylla_ingest")
            .expect("hylla_ingest is advertised");
        let properties = tool
            .input_schema
            .get("properties")
            .and_then(serde_json::Value::as_object)
            .unwrap_or_else(|| {
                panic!(
                    "generated schema has no properties: {:?}",
                    tool.input_schema
                )
            });
        assert!(
            properties.contains_key("mode"),
            "mode missing from the generated hylla_ingest schema: {properties:?}"
        );

        for (wire, expected) in [
            ("full", IngestMode::Full),
            ("embeddings", IngestMode::Embeddings),
            ("structural", IngestMode::Structural),
        ] {
            assert_eq!(
                serde_json::from_value::<IngestMode>(serde_json::Value::String(wire.into()))
                    .expect("declared spelling"),
                expected
            );
        }
    }

    /// A server over `settings`, so a test can seed prompt rows through the
    /// production write API and still hold the handle afterwards.
    async fn server_over_settings(
        settings: hylla_settings::SettingsDb,
    ) -> (HyllaServer, Arc<SqliteStorage>, tempfile::TempDir) {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(crate::testing::dimension())
            .expect("configure the declared test vector width");
        storage.ensure_schema().await.expect("ensure_schema");
        let storage = Arc::new(storage);
        let blob_dir = tempfile::tempdir().expect("blob tempdir");
        (
            HyllaServer::new(ScopeBinding::unrestricted(), storage.clone()).with_settings(settings),
            storage,
            blob_dir,
        )
    }

    /// Wire params declaring `profile`, built from JSON rather than a struct
    /// literal: an undeclared field is DROPPED by serde, so JSON is the only
    /// shape that can tell a read declaration from an ignored one.
    fn declared_profile_params(
        repo: &str,
        artifact_id: &str,
        blob_root: &str,
        profile: &str,
    ) -> IngestParams {
        serde_json::from_value(serde_json::json!({
            "repo": repo,
            "artifact_id": artifact_id,
            "version": "0.0.1",
            "blob_root": blob_root,
            "mode": "embeddings",
            "artifact_type": "code",
            "prompt_profile": profile,
        }))
        .expect("declared profile params")
    }

    /// `group` serves the `code` type, so a declaration of it type-checks.
    async fn serve_code(
        settings: &hylla_settings::SettingsDb,
        group: &hylla_settings::ProfileName,
    ) {
        settings
            .prompt_group_types_set(
                group,
                &[hylla_settings::ProfileName::parse("code").unwrap()],
            )
            .await
            .expect("serve code");
    }

    /// Declares `group` and gives every coordinate the taxonomy requires a
    /// body, so an ingest declaring it resolves rather than refusing.
    async fn seed_covered_profile(
        settings: &hylla_settings::SettingsDb,
        group: &hylla_settings::ProfileName,
    ) {
        settings.group_create(group).await.expect("create profile");
        for (node_type, action) in crate::prompt_profile::Taxonomy::shipped()
            .expect("the shipped taxonomy reads")
            .required_coordinates()
        {
            settings
                .prompt_upsert(&[], group, &node_type, &action, "declared body")
                .await
                .expect("seed body");
        }
        serve_code(settings, group).await;
    }

    /// An ingest declaring a COVERED profile runs and echoes the normalized
    /// profile key back. The positive control on the refusal below: without it,
    /// a surface that refused every declared profile would pass that test.
    #[tokio::test]
    async fn ingest_declaring_a_covered_profile_runs_and_echoes_the_normalized_key() {
        let settings = crate::testing::unit_declared_settings().await;
        let group = hylla_settings::ProfileName::parse("math-books").expect("profile name");
        seed_covered_profile(&settings, &group).await;
        let (server, _storage, blob_dir) = server_over_settings(settings).await;
        let repo = fixture_repo();
        let repo_path = Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();

        let out = server
            .run_ingest(declared_profile_params(
                &repo_path,
                "github.com/hylla-io/mcp-profile-covered",
                &blob_root,
                "math-books",
            ))
            .await
            .expect("a covered profile ingests");

        assert_eq!(out.prompt_profile.as_deref(), Some("math-books"));
        assert!(out.nodes_written > 0, "the ingest still publishes: {out:?}");
    }

    /// A kind the fixture HOLDS, redeclared summarized, that the taxonomy maps
    /// to no prompt — absorbed by the `code.*` fallback — refuses before any
    /// write, naming the kind. It must be a kind the file produces: the plan
    /// holds only those. The control is the covered-profile test above: the
    /// same profile and repo ingest under the shipped class.
    #[tokio::test]
    async fn ingest_refuses_a_summarized_unit_kind_the_taxonomy_leaves_unprompted() {
        let settings = crate::testing::unit_declared_settings().await;
        settings
            .unit_rule_set("rust", "interstitial", hylla_model::UnitClass::Unit)
            .await
            .expect("redeclare a held kind as a unit");
        let group = hylla_settings::ProfileName::parse("math-books").expect("profile name");
        seed_covered_profile(&settings, &group).await;
        let (server, storage, blob_dir) = server_over_settings(settings.clone()).await;
        let repo = fixture_repo();
        let repo_path = Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let artifact_id = "github.com/hylla-io/mcp-profile-unprompted";
        let artifact = ArtifactRef::new(artifact_id, "main").expect("artifact ref");

        let err = server
            .run_ingest(declared_profile_params(
                &repo_path,
                artifact_id,
                &blob_root,
                "math-books",
            ))
            .await
            .expect_err("a summarized kind with no prompt must refuse");

        assert!(
            matches!(
                &err,
                IngestToolError::PromptProfile(ProfileResolveError::UnpromptedUnitKinds { kinds })
                    if kinds == &vec!["code.interstitial".to_owned()]
            ),
            "{err:?}"
        );
        assert!(
            published_nodes(&storage, &artifact).await.is_empty(),
            "a refused ingest writes nothing"
        );
        assert_eq!(
            settings
                .artifact_prompt_profile_get(artifact_id, "main")
                .await
                .expect("read"),
            None,
            "a refused ingest records no profile"
        );
    }

    /// Neither the type nor the prompt set is ever filled in: a call missing
    /// either is refused at the wire, before the tool runs.
    #[test]
    fn a_call_missing_the_type_or_prompt_set_is_refused() {
        let base = serde_json::json!({
            "repo": "/r", "artifact_id": "a", "version": "0.0.1",
            "artifact_type": "code", "prompt_profile": "default",
        });
        serde_json::from_value::<IngestParams>(base.clone()).expect("both declared");
        for missing in ["artifact_type", "prompt_profile"] {
            let mut params = base.clone();
            params.as_object_mut().unwrap().remove(missing);
            let err = serde_json::from_value::<IngestParams>(params).expect_err("refused");
            assert!(err.to_string().contains(missing), "{err}");
        }
    }

    /// A declared profile missing a body this walk needs REFUSES, names
    /// the profile AND the node type, and leaves the corpus byte-identical.
    ///
    /// Borrowing another profile's body would produce summaries the user never
    /// declared, and nothing downstream could tell which body ran.
    #[tokio::test]
    async fn ingest_declaring_a_profile_with_no_template_refuses_naming_profile_and_node_type() {
        let settings = crate::testing::unit_declared_settings().await;
        let group = hylla_settings::ProfileName::parse("math-books").expect("profile name");
        settings.group_create(&group).await.expect("create group");
        serve_code(&settings, &group).await;
        let (server, storage, blob_dir) = server_over_settings(settings).await;
        let repo = fixture_repo();
        let repo_path = Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let artifact_id = "github.com/hylla-io/mcp-profile-missing";
        let artifact = ArtifactRef::new(artifact_id, "main").expect("artifact ref");

        let err = server
            .run_ingest(declared_profile_params(
                &repo_path,
                artifact_id,
                &blob_root,
                "math-books",
            ))
            .await
            .expect_err("a declared profile with no body must refuse");

        let rendered = err.to_string();
        assert!(
            rendered.contains("math-books"),
            "the refusal must name the profile: {rendered}"
        );
        assert!(
            rendered.contains("function"),
            "the refusal must name the node type: {rendered}"
        );
        assert!(
            published_nodes(&storage, &artifact).await.is_empty(),
            "a refused ingest writes nothing"
        );
    }

    /// THE TOOL'S WIRE CODE splits the profile gate's two classes. A profile
    /// holding no body is the caller's to fix (-32602); a stored taxonomy row
    /// the store cannot read is not, and -32602 there sends them editing bodies
    /// against a fault no edit reaches (-32603). Both through the tool entry
    /// point, so the conversion is the one a client meets.
    #[tokio::test]
    async fn the_ingest_tool_answers_a_refused_profile_and_a_store_fault_apart() {
        let settings = crate::testing::unit_declared_settings().await;
        let group = hylla_settings::ProfileName::parse("math-books").expect("profile name");
        settings.group_create(&group).await.expect("create group");
        serve_code(&settings, &group).await;
        let faulted = "github.com/hylla-io/mcp-profile-corrupt-taxonomy";
        let (server, storage, blob_dir) = server_over_settings(settings.clone()).await;
        let repo = fixture_repo();
        let repo_path = Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();

        let refused = "github.com/hylla-io/mcp-profile-refused";
        let wire = server
            .hylla_ingest_tool(Parameters(declared_profile_params(
                &repo_path,
                refused,
                &blob_root,
                "math-books",
            )))
            .await
            .map(|_| ())
            .expect_err("a profile holding no body refuses");
        assert_eq!(
            wire.code,
            rmcp::model::ErrorCode::INVALID_PARAMS,
            "{}",
            wire.message
        );

        settings
            .setting_set(
                &hylla_settings::node_type_key("code.function_item"),
                &serde_json::json!({"not": "a node type"}),
            )
            .await
            .expect("plant a taxonomy row no reader admits");
        let wire = server
            .hylla_ingest_tool(Parameters(declared_profile_params(
                &repo_path,
                faulted,
                &blob_root,
                "math-books",
            )))
            .await
            .map(|_| ())
            .expect_err("an unreadable taxonomy row faults");
        assert!(wire.message.contains("settings"), "{}", wire.message);
        assert_eq!(
            wire.code,
            rmcp::model::ErrorCode::INTERNAL_ERROR,
            "{}",
            wire.message
        );

        for artifact_id in [refused, faulted] {
            let artifact = ArtifactRef::new(artifact_id, "main").expect("artifact ref");
            assert!(
                published_nodes(&storage, &artifact).await.is_empty(),
                "{artifact_id}: a gated ingest writes nothing"
            );
        }
    }
}
