//! `IngestPipeline` — the top-level ingest entry point (`docs/MVP_BUILD_PLAN.md`
//! U2.6): walks a repo root, routes+builds every surviving file via
//! [`crate::runner::run_file`], and lands the whole batch through the
//! storage port's sole [`Storage::apply`] primitive — after first enforcing
//! the forward-only re-ingest guard (SPEC §3.1.13/§3.7): a version that is
//! not strictly forward of the artifact's currently-recorded
//! `latest_version` is rejected with a structured [`IngestError::NotForward`]
//! BEFORE any walking/building/writing happens, so a rejected re-ingest is a
//! pure no-op rather than a partial side effect that needs cleaning up.

use camino::{Utf8Path, Utf8PathBuf};
use hylla_blob_fs::BlobStore;
use hylla_doc::DocLoader;
use hylla_model::{ArtifactRef, ChangeSet, Node, NodeId, Scope, Version};
use hylla_storage::{ArtifactMeta, Storage, StorageError};
use thiserror::Error;

use crate::builder::registry::NodeLookup;
use crate::parser::FileParser;
use crate::report::IngestReport;
use crate::runner::{self, FileOutcome, RunFileError};
use crate::walker::{self, WalkError};

/// Errors from one [`IngestPipeline::ingest`] call. Generic over the
/// configured `DocLoader`'s error type `LE` — every other failure mode goes
/// through the storage port's own [`StorageError`], already a single
/// concrete type shared by every adapter.
#[derive(Debug, Error)]
pub enum IngestError<LE>
where
    LE: std::error::Error + Send + Sync + 'static,
{
    /// The repo walk itself failed (I/O, non-UTF-8 path).
    #[error("walk {repo}: {source}")]
    Walk {
        /// The repo root that failed to walk.
        repo: Utf8PathBuf,
        #[source]
        source: WalkError,
    },
    /// Reading the artifact's prior recorded version failed for a reason
    /// other than "no such artifact yet" — that expected first-ingest case
    /// is handled without erroring, see [`IngestPipeline::ingest`].
    #[error("read prior artifact state: {0}")]
    ReadArtifact(#[source] StorageError),
    /// Forward-only guard rejection (SPEC §3.1.13/§3.7): `attempted` is not
    /// strictly greater than the artifact's currently-recorded `current`
    /// version. Raised BEFORE any walking/building/writing, so a rejected
    /// re-ingest never has a partial side effect to clean up.
    #[error(
        "re-ingest rejected: version {attempted} is not forward of the artifact's current version {current} (forward-only ingest, SPEC §3.1.13/§3.7)"
    )]
    NotForward {
        /// The version this call attempted to ingest at.
        attempted: i64,
        /// The artifact's currently-recorded `latest_version`.
        current: i64,
    },
    /// A walked file failed to build (parse error, builder error).
    #[error(transparent)]
    Build(#[from] RunFileError<StorageError, LE>),
    /// The accumulated batch failed to apply to storage.
    #[error("apply changeset: {0}")]
    Apply(#[source] StorageError),
    /// Recording the artifact's new `latest_version` after a successful
    /// apply failed.
    #[error("record artifact metadata: {0}")]
    UpsertArtifact(#[source] StorageError),
}

/// Adapts any [`Storage`] to [`NodeLookup`] by turning
/// `StorageError::NodeNotFound` into `Ok(None)` — the same "missing state is
/// `None`, not an `Err`" contract every store-backed slot-registry caller in
/// this crate already hand-rolls per concrete backend (e.g.
/// `tests/builder_code.rs`'s `StoreReader`), expressed once here over the
/// storage PORT so a production ingest run never needs a backend-specific
/// bridge.
struct StorageNodeLookup<'s, S: Storage>(&'s S);

#[async_trait::async_trait]
impl<S: Storage> NodeLookup for StorageNodeLookup<'_, S> {
    type Error = StorageError;

    async fn lookup(&self, scope: &Scope, id: &NodeId) -> Result<Option<Node>, StorageError> {
        match self.0.get_node(scope, id).await {
            Ok(node) => Ok(Some(node)),
            Err(StorageError::NodeNotFound { .. }) => Ok(None),
            Err(other) => Err(other),
        }
    }
}

/// Walks a repo, routes+builds every surviving file, and lands the batch
/// atomically through `S`'s [`Storage::apply`] — the crate's top-level
/// ingest entry point.
pub struct IngestPipeline<S, L, B>
where
    S: Storage,
    L: DocLoader,
    B: BlobStore,
{
    storage: S,
    doc_loader: Option<L>,
    blobs: B,
    parser: FileParser,
}

impl<S, L, B> IngestPipeline<S, L, B>
where
    S: Storage,
    L: DocLoader,
    B: BlobStore,
{
    /// Builds a pipeline over `storage`, an optional `doc_loader` (`None`
    /// reports `Route::Doc` files as skipped rather than failing — see
    /// [`crate::runner::run_file`]'s doc), and `blobs` (used by the doc
    /// pipeline only; harmless to supply even for a code-only ingest).
    pub fn new(storage: S, doc_loader: Option<L>, blobs: B) -> Self {
        Self {
            storage,
            doc_loader,
            blobs,
            parser: FileParser::new(),
        }
    }

    /// Ingests `repo` at `artifact`/`version`.
    ///
    /// # Errors
    /// See [`IngestError`]'s variants — in particular
    /// [`IngestError::NotForward`], raised when `version` is not strictly
    /// forward of the artifact's currently-recorded version, checked BEFORE
    /// any walking/building/writing.
    pub async fn ingest(
        &self,
        repo: &Utf8Path,
        artifact: ArtifactRef,
        version: Version,
    ) -> Result<IngestReport, IngestError<L::Error>> {
        match self.storage.get_artifact(&artifact).await {
            Ok(meta) if !version.is_forward_from(meta.latest_version) => {
                return Err(IngestError::NotForward {
                    attempted: version.value(),
                    current: meta.latest_version.value(),
                });
            }
            Ok(_) | Err(StorageError::ArtifactNotFound(_)) => {}
            Err(other) => return Err(IngestError::ReadArtifact(other)),
        }

        let walked = walker::walk(repo).map_err(|source| IngestError::Walk {
            repo: repo.to_owned(),
            source,
        })?;

        let reader = StorageNodeLookup(&self.storage);
        let scope = Scope::Artifact(artifact.clone());

        let mut nodes: Vec<Node> = Vec::new();
        let mut edges = Vec::new();
        let mut evict_file_paths = Vec::new();
        let mut files_ingested = 0u64;
        let mut blobs_stored = 0u64;
        let mut skipped = Vec::new();

        for file in &walked {
            match runner::run_file(
                &self.parser,
                &reader,
                self.doc_loader.as_ref(),
                &self.blobs,
                &artifact,
                version,
                file,
            )
            .await?
            {
                FileOutcome::Built(out) => {
                    nodes.extend(out.nodes);
                    edges.extend(out.edges);
                    blobs_stored += out.blobs_stored;
                    evict_file_paths.push(file.path.clone());
                    files_ingested += 1;
                }
                FileOutcome::Skipped(skip) => skipped.push(skip),
            }
        }

        let cs = ChangeSet {
            scope,
            evict_file_paths,
            nodes,
            edges,
        };
        let apply_report = self.storage.apply(cs).await.map_err(IngestError::Apply)?;

        self.storage
            .upsert_artifact(
                &artifact,
                &ArtifactMeta {
                    display_name: artifact.artifact_id.to_string(),
                    latest_version: version,
                },
            )
            .await
            .map_err(IngestError::UpsertArtifact)?;

        Ok(IngestReport {
            files_walked: walked.len() as u64,
            files_ingested,
            files_skipped: skipped.len() as u64,
            skipped,
            nodes_written: apply_report.nodes_written,
            edges_written: apply_report.edges_written,
            blobs_stored,
            windows_closed: apply_report.windows_closed,
        })
    }
}
