//! bage-driven structural ingest for Hylla: the walk, the builders, the
//! language-server passes and the pipeline that applies their graph.

pub mod ask_again;
pub mod builder;
pub mod cancel;
pub mod carryover;
pub mod checkout_artifact;
pub mod code_only;
mod committed_ignore;
mod content_reuse;
pub mod content_runtime;
pub mod doc_links;
pub mod embedding;
pub mod evict_inventory;
pub mod git;
pub mod ignore_list;
pub mod not_read;
pub mod repository_id;
pub mod lsp {
    //! Language servers a code ingest builds its edges from.

    pub mod bodies;
    mod call_retention;
    pub mod calls;
    pub mod detect;
    pub mod documents;
    pub mod implements;
    pub mod imports;
    pub(crate) mod passes;
    #[cfg(any(test, feature = "test-doubles"))]
    pub(crate) mod peer;
    pub mod pool;
    pub mod re_exports;
    pub mod ready;
    pub mod session;
    pub mod symbols;
    pub mod trace;
    pub mod workspace;
}
pub mod parser;
pub mod pipeline;
pub mod plan;
pub mod refutation;
pub mod release;
pub mod report;
pub mod retraction;
pub mod router;
pub mod runner;
#[cfg(feature = "settings-translation")]
pub mod settings_translation;
pub mod skiplist;
pub mod source;
pub mod split;
pub mod unchanged;
pub mod surfaces {
    //! Build-surface walkers: `.github/workflows` CI and dependency
    //! lockfiles — flat, whole-file nodes for build artifacts the
    //! cross-surface vulnerability JOIN needs, independent of the main
    //! structural ingest walk. See [`gh_actions::SurfaceWalker`] for the
    //! shared contract.

    pub(crate) mod classify;
    pub mod gh_actions;
    mod locator;
    pub mod lockfile;
}
/// Shared fixture construction. Gated so a production build never compiles it.
#[cfg(feature = "test-doubles")]
pub mod testing;
pub mod unparseable;
pub mod walker;

pub use cancel::CancelToken;
pub use carryover::{CarryOverReport, carry_summaries};
pub use checkout_artifact::{
    CheckoutArtifactError, CheckoutReader, GitCheckout, NON_GIT_BRANCH, NoOriginCause,
    artifact_for_ingest, checkout_artifact,
};
pub use code_only::{
    CodeOnlyBlobStore, CodeOnlyDocLoadError, CodeOnlyDocLoader, CodeOnlyIngestPipeline,
    code_only_pipeline,
};
pub use content_runtime::{
    ContentRuntimeError, DeclaredEmbedder, EMBED_CONTENT_ALGO, declared_key_variable,
    resolve_content_embedding_runtime, resolve_declared_embedder, resolve_ingest_split_size,
};
pub use embedding::{EmbeddingUnits, EmbeddingUnitsError};
pub use evict_inventory::{FileRootInventory, KindRoots, file_root_inventory};
pub use git::{
    CheckedOut, CommitProvenance, CommittedBlob, GitError, HeadState, PinnedGitError, blob_at,
    blob_oid_at_branch_head, blob_oids_at_branch_heads, checked_out_branch, first_parent_ordinal,
    head_hash, head_provenance, head_state, is_dirty, is_lfs_pointer, uncommitted_edits,
};
pub use ignore_list::{CallIgnore, CallIgnoreError};
pub use lsp::detect::{
    DetectedServer, LanguageServerMissing, LanguageServers, MissingExecutablePattern, ProjectDirs,
    ProjectDiscovery, QueryBounds, ReadyFailure, ReadyMode, ReadySignal, ServerCandidate,
    UnrunnableServer,
};
pub use lsp::pool::{
    LspSessionPool, ServerWatch, SessionKey, SessionLease, SessionPoolPolicy, WarmServers,
};
pub use lsp::session::{
    LanguageServerSessionError, LspSessions, MissingServerExecutable, ServerNotReady,
    SessionBounds, SessionCloseFailure, SessionScope, UnlocatedDir,
};
pub use lsp::workspace::{LspWorkspace, WorkspaceError};
pub use not_read::{NotRead, NotReadGroup, NotReadReason};
pub use parser::{FileParser, ParseFileError, ParsedBlock, ParsedFile, ReExportSite};
pub use pipeline::{EditSessionOpen, IngestError, IngestPipeline};
pub use plan::{IngestPlan, KindSource, PlanGate, PlanRefusal, plan_kinds};
pub use refutation::{
    RefutationError, RefutationMarkReport, RefutationPolicy, SEED_CREDIBILITY_FACTOR,
    dependants_of, mark_refuted, review_due_nodes,
};
pub use report::{
    CallHierarchyGap, ContentSplitReport, DeclaredBodyGap, DeclaredBodyGapReason, DocLinkReport,
    ImplementsGap, ImplementsGapReason, IngestReport, NO_READY_SIGNAL_WARNING, PlainTextReport,
    ReExportGap, ReExportGapReason, STRUCTURAL_ONLY_WARNING, ServerWithoutReadySignal, SkipReason,
    SkippedFile, StructuralOnlyReport, UnchangedReport, UnservedLanguage,
};
pub use repository_id::{
    GitFolder, OriginSource, RepositoryId, RepositoryIdError, normalize_remote, repository_id,
};
pub use retraction::{
    RetractionError, RetractionEvent, RetractionKind, RetractionSource, normalize_doi,
};
pub use router::Route;
pub use runner::{
    BageBuildError, FileBuildOutput, FileOutcome, RunFileError, run_bage_file, run_file,
};
pub use source::{GitSource, SourceError, SourceTree};
pub use split::{
    ClusterOverSize, SplitError, SplitIdCollision, SplitReport, SplitSize, SplitSizeError,
    SplitUnit, split_oversized_content, split_oversized_units,
};
pub use surfaces::gh_actions::{GhActionsError, GhActionsWalker, SurfaceWalker};
pub use surfaces::lockfile::{
    LockfileDependencyReport, LockfileError, LockfileSurface, LockfileWalker,
};
pub use unparseable::{
    ArtifactTypeCover, Refused, TextRouteRefusal, TypeDoesNotCover, TypeSplitMismatch,
    UncoveredKind, Unparseable, UnparseableFormat, UnparseableReason, UnservedLayout,
    UnsupportedLanguage, UnsupportedLanguageFiles, paste_ignores,
};
pub use walker::{
    Walk, WalkError, WalkedFile, folder_files, project_files, walk, walk_declared, walk_source,
    walk_source_declared,
};
