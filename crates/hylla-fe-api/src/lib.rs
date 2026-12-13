//! FE contract for the Hylla desktop app.
//!
//! This crate is shared by two front ends over the same [`api::FeApi`] trait: the
//! `bin/devserver.rs` axum server (JSON, the Playwright e2e target,
//! since a "binding-less Vite dev server" was the exact v1 postmortem
//! failure this rebuild fixes) and, in a later wave, a thin
//! `#[tauri::command]` shim. Neither ever talks to `hylla-storage` through
//! a second, parallel path — both hold the same `Arc<dyn FeApi>`.

pub mod api;
/// A new file attached from the app, saved into the project's attachments
/// folder and attached by reference; feature-gated with the board it lands on.
#[cfg(feature = "work-board")]
pub mod attachment_save;
/// The person's board control: pins, edits, kinds and colours, history, and
/// the board's columns and declarations; feature-gated with the board.
#[cfg(feature = "work-board")]
pub mod board_control;
/// Person-facing board delivery declarations.
#[cfg(feature = "work-board")]
pub mod board_delivery;
/// One search over the board, and the setting that turns board embeddings on;
/// feature-gated with the board it searches.
#[cfg(feature = "work-board")]
pub mod board_search;
/// The board read lazily: a light list, then only what changed since a point,
/// for every board view that keeps its own copy, the phone's and the
/// desktop's. Feature-gated as `work_board`.
#[cfg(feature = "work-board")]
pub mod board_sync;
/// The developer answers a card's question and the run waiting on it resumes;
/// feature-gated because it binds the runtime that drives the run.
#[cfg(feature = "card-answer")]
pub mod card_answer;
/// The person makes a card or comments on one, with the files they added.
#[cfg(feature = "work-board")]
pub mod card_write;
/// The person's comment and answer drafts, kept on the board so every device
/// opens them.
#[cfg(feature = "work-board")]
pub mod drafts;
pub mod dto;
/// What the `[[` picker offers and what a card's links read as today.
#[cfg(feature = "work-board")]
pub mod links;
/// The `[[` picker's comments searched across every card.
#[cfg(feature = "work-board")]
mod links_comments;
/// A copy of a card's file for another app to mark up, where the desktop has
/// no markup tools of its own.
#[cfg(feature = "work-board")]
pub mod markup;
/// Board names the test dev server holds with no serve behind them; built only
/// with the `devserver` feature, so the shipped app holds no name's lock.
#[cfg(feature = "devserver")]
pub mod name_holds;
/// The HTTP route table over [`FeApi`], feature-gated so the default contract
/// build links no `hylla-settings`/`hylla-workflow`.
#[cfg(feature = "router")]
pub mod router;
/// Files saved for a send, settled once it lands or waits past its keep.
#[cfg(feature = "work-board")]
pub mod unsent_upload;
/// The kanban board read over `work.db`, feature-gated because `hylla-work`
/// binds the storage adapter.
#[cfg(feature = "work-board")]
pub mod work_board;
/// The developer starts a declared workflow; feature-gated because it binds the runtime that
/// drives the run.
#[cfg(feature = "run-control")]
pub mod workflow_start;
/// Re-exported so a host builds the runner's stores through the seam it
/// already holds, never a second dep edge.
#[cfg(feature = "run-control")]
pub use hylla_audit::AuditDb;
/// A host that runs agents names its own binary as their gate, and that binary answers the gate
/// argv before anything else: every spawned agent's MCP entry launches it.
#[cfg(feature = "run-control")]
pub use hylla_runtime::{
    GATE_SUBCOMMAND, GateInvocation, GateProgram, LagomGateError, gate_invocation, serve_gate,
};
#[cfg(feature = "run-control")]
pub use hylla_work::Author;
/// What a host needs to write a board card and its question into the
/// `work.db` it holds.
#[cfg(feature = "work-board")]
pub use hylla_work::{
    AttachPolicy, AttachmentFile, DEVELOPER, DeclaredColumns, LinkError, NewCard, NewWorkNode,
    WorkEdgeKind, WorkLimits, WorkNode, WorkNodeKind, plain_size, probe_all,
};
/// What a host needs to keep the bell's notices in the `work.db` it holds.
#[cfg(feature = "work-board")]
pub use hylla_work::{NewNotice, Notice, NoticeKind as BellKind, NoticeSource as BellSource};
/// Re-exported so a host opens `work.db` through the seam it already holds,
/// never a second dep edge that could resolve the path differently.
#[cfg(feature = "work-board")]
pub use hylla_work::{WorkError, WorkGraph};

#[cfg(feature = "work-board")]
pub use api::SettingsPromptGate;
pub use api::{
    ArtifactRootSource, FeApi, IngestDeclared, LanguageServerSource, LiveFeApi, PromptProfileGate,
};
pub use dto::{
    ArchivedLaneRequest, ArtifactSummary, ArtifactTypeChoice, BoardColumnRequest,
    BoardSessionRemoveRequest, BoardSyncDecl, BoardTagRequest, CardAnswerOutcome,
    CardAnswerRequest, CardArchiveRequest, CardChangeOutcome, CardCommentRequest,
    CardCreateRequest, CardDecision, CardDeleteOutcome, CardDeleteRequest, CardEditRequest,
    CardMoveOutcome, CardMoveRequest, CardPinRequest, CardReparentRequest, CardStyleRequest,
    CardWriteOutcome, DECL_LEVEL_EXCLUDED_KINDS, EnrichmentCoverage, FeError, FlowCappedHub,
    FlowEdge, FlowMode, FlowNode, FlowRequest, FlowSide, FlowTruncation, FlowView, FlowViewQuery,
    GraphExclusions, GraphNode, GraphStep, GraphStepQuery, GraphView, GraphViewQuery,
    IngestChoices, IngestRequest, IngestSummary, IngestTypeDefaultRequest, KanbanArchivedPage,
    KanbanArchivedRequest, KanbanAttachment, KanbanAttachmentPin, KanbanBoard, KanbanBoardChanges,
    KanbanBoardGraph, KanbanBoardHeld, KanbanBoardLooks, KanbanBoardMark, KanbanBoardPeople,
    KanbanBoardSinceRequest, KanbanCard, KanbanCardDuty, KanbanCardEdge, KanbanCardEdgeKind,
    KanbanCardGraph, KanbanCardGraphLeftOut, KanbanCardRead, KanbanCardVersion, KanbanColumn,
    KanbanCopyOf, KanbanEntry, KanbanFreeCard, KanbanGraphCard, KanbanHolderEnded, KanbanLink,
    KanbanLinkTarget, KanbanQuestion, KanbanReceipt, KanbanRun, KanbanSettingChange,
    KanbanSettingWords, KanbanSettingsDecision, KanbanSettingsRequest, KanbanTag,
    KanbanWaitsOnFocus, LinkLines, LinkProbeRequest, LinkRequest, LinkRequestTarget, MarkupCopy,
    MarkupOriginal, MissingEnd, NoSourceReason, NodeDetail, NodeSource, NodeSourceQuery,
    PromptSetChoice, SearchAnswer, SearchMode, SearchModeName, SearchRequest,
    ServerWithoutReadySignal, StepDirection, StepItem, StepRelation, StepRequest, SubCardsRequest,
    UnservedLanguage, VectorMode, VectorRefusal, WorkflowEvent, WorkflowEventPage,
    WorkflowStartOutcome, WorkflowStartRequest, parse_node_id, passes_decl_level_filter,
};
/// The ONE path by which `app/src-tauri` reaches the shared content-embedding
/// resolver.
///
/// WHY A RE-EXPORT, NEVER A SECOND DEP EDGE: Tauri must NOT gain a `hylla-ingest`
/// dependency (falsifier: `rg -n "hylla-ingest" app/src-tauri/Cargo.toml` stays
/// ZERO). This crate is already the single seam both front ends hold, so the
/// resolver arrives with it; a private dep would let Tauri resolve embeddings on
/// its own path and drift from the identical-resolution-everywhere rule —
/// exactly the copy-paste divergence `EMBED_CONTENT_ALGO` was centralized to kill.
pub use hylla_ingest::{
    ContentRuntimeError, EMBED_CONTENT_ALGO, content_runtime::read_keys_from_terminal,
    embedding::ContentEmbeddingRuntime, resolve_content_embedding_runtime,
};
/// Re-exported so a host names the refusal and builds declarations without a
/// private `hylla-ingest` edge.
pub use hylla_ingest::{
    LanguageServerMissing, LanguageServers, MissingServerExecutable, ServerCandidate,
};
/// The log seam both front ends install, re-exported so neither host needs its
/// own dep edge to it.
///
/// WHY A RE-EXPORT: the seam is a leaf crate because the CLI shares it and must
/// not link `axum` to reach a `RUST_LOG` parser, while `app/src-tauri` reaches
/// Hylla only through this crate. `LogBridge` and `init_logging` are what the
/// two hosts call; `LogInitError` rides along so a host can name the error type
/// without a second dep edge.
pub use hylla_log::{LogBridge, LogInitError, init_logging};

#[cfg(feature = "test-doubles")]
pub use hylla_ingest::testing;
