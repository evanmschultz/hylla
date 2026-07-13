//! `hylla_ingest` — the privileged, `full`-tier-only ingest tool
//! (`docs/MVP_BUILD_PLAN.md` U4.7).
//!
//! This module is a thin wire-shape translation over
//! [`hylla_ingest::IngestPipeline`]: it walks `repo`, structurally parses it,
//! and lands the batch through the storage port's sole `Storage::apply`
//! primitive — unchanged from `hylla-cli`'s own `cmd::ingest::run` (see that
//! module for the sibling CLI wiring this mirrors). Like the CLI, this tool
//! resolves the `doc.pdfium_lib_path` config key (`hylla-config`'s
//! `HYLLA_DOC__PDFIUM_LIB_PATH` env convention) and binds
//! [`PdfiumDocLoader`] at that path when set; this crate has no `--config`
//! file of its own to thread through (unlike `hylla-cli`), so the cascade
//! here is env-only. When the key is unset, `doc_loader` stays `None` and a
//! PDF/EPUB the walk encounters is reported as a `SkipReason::
//! NoDocLoaderConfigured` skip rather than failing the whole ingest.
//!
//! [`StorageAdapter`] exists because [`hylla_ingest::IngestPipeline`] is
//! generic over an OWNED `S: Storage` (it stores the value directly, not
//! behind a `dyn`), while [`HyllaServer::storage`] only ever hands out a
//! borrowed `&dyn hylla_storage::Storage`. A thin borrowing newtype closes
//! that gap the same way `tools::enrich::StorageAdapter` and
//! `tools::debrief::StorageSource` already do for their own generic ports —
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
//! `lib.rs` wiring closes that gap the same way the enrich/concept/debrief
//! unit closed its own analogous one.

use async_trait::async_trait;
use camino::Utf8PathBuf;
use futures::stream::BoxStream;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::{DocLoadError, PdfiumDocLoader};
use hylla_ingest::{IngestError, IngestPipeline, SkipReason, SkippedFile};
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

/// Every `hylla_ingest` failure mode.
#[derive(Debug, thiserror::Error)]
pub(crate) enum IngestToolError {
    /// `ArtifactRef::new` rejected an empty `artifact_id`/`branch`.
    #[error(transparent)]
    InvalidArtifactRef(#[from] hylla_model::ModelError),
    /// The underlying `hylla-ingest` pipeline failed (walk, forward-only
    /// guard, per-file build, or the batch apply/artifact-upsert).
    #[error(transparent)]
    Ingest(#[from] IngestError<DocLoadError>),
    /// `doc.pdfium_lib_path` was set but binding the native pdfium library
    /// at that path failed.
    #[error(transparent)]
    DocLoaderBind(#[from] DocLoadError),
    /// Resolving `doc.pdfium_lib_path` from the config cascade failed for a
    /// reason OTHER than the key being unset (unset resolves to `Ok(None)`
    /// via `Cascade::resolve_optional` and is not an error at all).
    #[error(transparent)]
    Config(#[from] hylla_config::ConfigError),
}

impl From<IngestToolError> for rmcp::ErrorData {
    fn from(err: IngestToolError) -> Self {
        rmcp::ErrorData::internal_error(err.to_string(), None)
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

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        self.0.get_node(scope, id).await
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

    fn vector(&self) -> Option<&dyn VectorIndex> {
        self.0.vector()
    }
}

/// Wire params for `hylla_ingest`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct IngestParams {
    /// Filesystem path to the repo root to ingest.
    pub repo: String,
    /// Stable artifact identifier (e.g. a repo URL) — part of the
    /// identity-triple foundation key every node/edge is scoped to.
    pub artifact_id: String,
    /// The branch/edition/revision line this ingest pins to.
    pub branch: String,
    /// Forward-only version number for this ingest (SPEC §3.1.13
    /// forward-only re-ingest guard).
    pub version: i64,
    /// Root directory content-addressed doc blobs are stored under.
    /// Defaults to `.hylla/blobs` (the same convention `hylla-cli`'s
    /// `ingest` command uses) when omitted.
    #[serde(default)]
    pub blob_root: Option<String>,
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

/// The pre-ingest V7 working-band sweep result, wire-shaped — mirrors
/// [`hylla_storage::ReconcileReport`] field-for-field (that type carries no
/// `JsonSchema`, so this DTO gives the MCP surface its schema). A non-clean
/// value means this ingest found and cleaned crashed/abandoned GDD edit
/// residue BEFORE writing; surfacing it here (never folding it into the write
/// counts) keeps the destructive sweep visible to the MCP caller (SPEC
/// §1.1.22 NO SILENT CAPS).
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReconcileDto {
    /// Working rows DELETED (open working edits + closed mid-session residue).
    pub working_rows_removed: u64,
    /// Committed rows whose working-band close was UNDONE, restoring HEAD.
    pub committed_rows_reopened: u64,
    /// Working BANDS found strictly ahead of the artifact head — the
    /// non-atomicity fail-loud signal, reported distinctly.
    pub bands_ahead: Vec<i64>,
}

impl From<hylla_storage::ReconcileReport> for ReconcileDto {
    fn from(r: hylla_storage::ReconcileReport) -> Self {
        Self {
            working_rows_removed: r.working_rows_removed,
            committed_rows_reopened: r.committed_rows_reopened,
            bands_ahead: r.bands_ahead,
        }
    }
}

/// `hylla_ingest` output — real, non-zero counts of what this ingest call
/// actually did (SPEC §1.1.22 NO SILENT CAPS), mirroring
/// [`hylla_ingest::IngestReport`] field-for-field.
#[derive(Debug, Serialize, JsonSchema)]
pub struct IngestOutput {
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
}

impl From<hylla_ingest::IngestReport> for IngestOutput {
    fn from(r: hylla_ingest::IngestReport) -> Self {
        Self {
            files_walked: r.files_walked,
            files_ingested: r.files_ingested,
            files_skipped: r.files_skipped,
            skipped: r.skipped.into_iter().map(SkippedFileDto::from).collect(),
            nodes_written: r.nodes_written,
            edges_written: r.edges_written,
            blobs_stored: r.blobs_stored,
            windows_closed: r.windows_closed,
            reconcile: r.reconcile.into(),
        }
    }
}

#[tool_router(router = ingest_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Privileged: ingests an artifact into the graph (`full` tier only —
    /// gated the same as every other mutating tool in this crate via
    /// [`crate::ScopeBinding::check_tool`]).
    #[tool(
        name = "hylla_ingest",
        description = "Privileged: ingests an artifact into the graph (full tier only)."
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
    async fn run_ingest(&self, params: IngestParams) -> Result<IngestOutput, IngestToolError> {
        let artifact = ArtifactRef::new(&params.artifact_id, &params.branch)?;
        let version = Snapshot::new(params.version);
        let repo = Utf8PathBuf::from(params.repo);
        let blob_root = params.blob_root.unwrap_or_else(|| ".hylla/blobs".into());
        let blobs = FsBlobStore::new(Utf8PathBuf::from(blob_root));

        let storage = StorageAdapter(self.storage_arc());
        let doc_loader = resolve_doc_loader()?;
        let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage, doc_loader, blobs);

        let report = pipeline.ingest(&repo, artifact, version).await?;
        Ok(report.into())
    }
}

/// Resolves `doc.pdfium_lib_path` from an env-only cascade (see module doc
/// for why this tool has no config-file layer of its own) and, when set,
/// binds [`PdfiumDocLoader`] at that path.
///
/// A binding failure surfaces as [`IngestToolError::DocLoaderBind`] — never
/// a silent fall-back to "no doc loader" — because the caller explicitly
/// asked for PDF support via the env var and got a broken path instead.
fn resolve_doc_loader() -> Result<Option<PdfiumDocLoader>, IngestToolError> {
    let cascade = hylla_config::Cascade::standard("", None)?;
    let lib_path: Option<hylla_config::Resolved<String>> =
        cascade.resolve_optional("doc.pdfium_lib_path")?;
    let Some(lib_path) = lib_path else {
        return Ok(None);
    };
    let loader = PdfiumDocLoader::bind_at(&pdfium_lib_dir(&lib_path.value))?;
    Ok(Some(loader))
}

/// [`PdfiumDocLoader::bind_at`] wants the DIRECTORY containing the native
/// library, but `doc.pdfium_lib_path` (matching the value operators
/// naturally have on hand — the full path to `libpdfium.dylib`/`.so`/`.dll`
/// itself) may name the library file directly. When the configured path is
/// an existing file, this resolves to its parent directory; otherwise the
/// configured path is assumed to already be a directory. Mirrors
/// `hylla-cli`'s `cmd::ingest::pdfium_lib_dir` — see that sibling for the
/// full rationale.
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

    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;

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

    async fn server() -> (HyllaServer, tempfile::TempDir) {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let blob_dir = tempfile::tempdir().expect("blob tempdir");
        (
            HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage)),
            blob_dir,
        )
    }

    /// F2: the MCP `IngestOutput` must mirror the reconcile sweep the
    /// underlying `IngestReport` carries — a destructive working-band cleanup
    /// is never invisible to the MCP caller (SPEC §1.1.22 NO SILENT CAPS).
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
            },
            ..Default::default()
        };
        let out: IngestOutput = report.into();
        assert_eq!(out.reconcile.working_rows_removed, 2);
        assert_eq!(out.reconcile.committed_rows_reopened, 1);
        assert_eq!(out.reconcile.bands_ahead, vec![4]);
        // And it serializes onto the wire (JsonSchema-backed) with the field.
        let json = serde_json::to_value(&out).expect("serialize");
        assert_eq!(json["reconcile"]["working_rows_removed"], 2);
    }

    /// The load-bearing U4.7 acceptance behavior: ingesting a real fixture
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
                branch: "main".into(),
                version: 1,
                blob_root: Some(blob_root),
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

    /// The live-wiring proof for the MCP side: with `HYLLA_DOC__
    /// PDFIUM_LIB_PATH` set to the vendored native pdfium library, ingesting
    /// the real two-PDF fixture corpus at `fixtures/papers` actually loads
    /// both PDFs rather than skipping them.
    ///
    /// Skips LOUDLY (never a false pass) when the vendored library isn't on
    /// this machine — mirrors `hylla-cli`'s `cmd::ingest` test of the same
    /// name/shape.
    #[tokio::test]
    async fn tools_ingest_wires_the_configured_pdfium_lib_path_and_loads_real_pdfs() {
        let workspace_root = Utf8PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let lib_path = workspace_root.join("vendor/pdfium/lib/libpdfium.dylib");
        if !lib_path.exists() {
            eprintln!(
                "SKIP: vendored pdfium library not present at {lib_path} \
                 (see PdfiumDocLoader::bind_at's doc for how to fetch it)"
            );
            return;
        }
        let papers_dir = workspace_root.join("fixtures/papers").to_string();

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
                branch: "main".into(),
                version: 1,
                blob_root: Some(blob_root),
            })
            .await;
        // SAFETY: see above.
        unsafe {
            std::env::remove_var("HYLLA_DOC__PDFIUM_LIB_PATH");
        }
        let out = out.expect("ingest the real PDF fixture corpus with pdfium wired");

        assert_eq!(out.files_ingested, 2, "both real PDFs must be loaded");
        assert_eq!(
            out.files_skipped, 0,
            "no PDF should be skipped once doc.pdfium_lib_path is wired: {out:?}"
        );
        assert!(
            out.nodes_written > 100,
            "expected real non-trivial node count from two real papers, got: {out:?}"
        );
    }

    /// SPEC §3.1.13/§3.7 forward-only guard: a re-ingest at a non-forward
    /// version surfaces as a typed `IngestToolError::Ingest` wrapping
    /// `IngestError::NotForward`, not a silent no-op or a panic.
    #[tokio::test]
    async fn tools_ingest_rejects_a_non_forward_reingest() {
        let (server, blob_dir) = server().await;
        let repo = fixture_repo();
        let repo_path = Utf8PathBuf::from_path_buf(repo.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();
        let blob_root = Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf())
            .expect("utf8 tempdir")
            .to_string();

        server
            .run_ingest(IngestParams {
                repo: repo_path.clone(),
                artifact_id: "github.com/hylla-io/mcp-ingest-forward".into(),
                branch: "main".into(),
                version: 5,
                blob_root: Some(blob_root.clone()),
            })
            .await
            .expect("first ingest at version 5 succeeds");

        let err = server
            .run_ingest(IngestParams {
                repo: repo_path,
                artifact_id: "github.com/hylla-io/mcp-ingest-forward".into(),
                branch: "main".into(),
                version: 3,
                blob_root: Some(blob_root),
            })
            .await
            .expect_err("a non-forward re-ingest must be rejected");
        assert!(matches!(
            err,
            IngestToolError::Ingest(IngestError::NotForward {
                attempted: 3,
                current: 5
            })
        ));
    }

    /// SPEC §1.1.7: a denied wire name is rejected before the pipeline ever
    /// runs — proven the same way `tools::gdd`'s out-of-scope test proves
    /// the write-side gate, but for the tool-identity gate `hylla_ingest`
    /// (a privileged, `full`-tier-only tool) actually uses.
    #[tokio::test]
    async fn hylla_ingest_tool_rejects_a_denied_wire_name_before_running() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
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
}
