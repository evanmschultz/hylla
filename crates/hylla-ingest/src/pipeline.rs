//! `IngestPipeline` — the top-level ingest entry point (`docs/MVP_BUILD_PLAN.md`
//! U2.6): walks a repo root, routes+builds every surviving file, and lands the
//! whole batch through the storage port's sole [`Storage::apply`] primitive —
//! after first enforcing the forward-only re-ingest guard (SPEC §3.1.13/§3.7):
//! a version that is not strictly forward of the artifact's currently-recorded
//! `latest_version` is rejected with a structured [`IngestError::NotForward`]
//! BEFORE any walking/building/writing happens, so a rejected re-ingest is a
//! pure no-op rather than a partial side effect that needs cleaning up.
//!
//! # Parallelism (E2)
//! Building is a bounded-parallel fan-out, not a serial for-loop:
//! `Route::Bage` files (code/markdown, `Send`-safe) parse+build across a
//! `tokio::task::JoinSet` of at most [`default_concurrency`] workers that
//! share one [`FileParser`] and a read-only [`Storage`] handle; `Route::Doc`
//! files stay serial because their [`DocLoader`] is not `Send`. Workers only
//! PRODUCE nodes/edges — there is exactly ONE writer: the single
//! [`Storage::apply`] call that lands the whole `ChangeSet` after every worker
//! has finished. Per-file results are reassembled in walk order (never
//! completion order), so the emitted `ChangeSet` and [`IngestReport`] are
//! byte-identical to a serial run regardless of how tasks interleave.

use std::sync::Arc;

use camino::{Utf8Path, Utf8PathBuf};
use hylla_doc::DocLoader;
use hylla_model::{ArtifactRef, ChangeSet, Edge, Node, NodeId, Scope, Snapshot};
use hylla_storage::{ArtifactMeta, BlobStore, Storage, StorageError};
use thiserror::Error;
use tokio::task::JoinSet;

use crate::Route;
use crate::builder::registry::NodeLookup;
use crate::cancel::CancelToken;
use crate::parser::FileParser;
use crate::report::{IngestReport, SkippedFile};
use crate::runner::{
    self, BageBuildError, FileBuildOutput, FileOutcome, RunFileError, run_bage_file,
};
use crate::walker::{self, WalkError, WalkedFile};

/// Upper bound on concurrently-building `Route::Bage` files when a caller does
/// not override it: the host's available parallelism (falling back to `4` when
/// the platform cannot report it). Bounded — never an unlimited fan-out
/// (HYLLA.md §8) — and per-file work is CPU-bound bage parsing plus a handful
/// of storage reads, so matching core count is the sensible default absent a
/// tuned config key (no `hylla-config` dependency in this crate today).
pub fn default_concurrency() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
}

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
    /// Resolving git provenance for the snapshot↔commit mapping failed
    /// (SPEC §3.1.2.1): shallow clone, non-git dir, or the in-process git read
    /// (gix) failed. Surfaced as a typed cause so a git-provenance failure is
    /// never a silently-wrong ordinal; V6/V7 wire this variant when recording
    /// the mapping / enforcing the dirty-tree guard.
    #[error("resolve git provenance for {repo}: {source}")]
    Git {
        /// The repo root whose provenance could not be resolved.
        repo: Utf8PathBuf,
        #[source]
        source: crate::git::GitError,
    },
    /// The passed [`CancelToken`] was cancelled before the batch was applied.
    /// Cancellation is checked cooperatively (before the walk and between
    /// files), so a cancelled ingest never reaches [`Storage::apply`] — no
    /// partial batch is written, same no-op guarantee as
    /// [`IngestError::NotForward`].
    #[error("ingest cancelled before the batch was applied")]
    Cancelled,
}

/// Adapts any [`Storage`] to [`NodeLookup`] by turning
/// `StorageError::NodeNotFound` into `Ok(None)` — the same "missing state is
/// `None`, not an `Err`" contract every store-backed slot-registry caller in
/// this crate already hand-rolls per concrete backend (e.g.
/// `tests/builder_code.rs`'s `StoreReader`), expressed once here over the
/// storage PORT so a production ingest run never needs a backend-specific
/// bridge.
///
/// Owns an `Arc<S>` (not a borrow) so one handle can be cloned into every
/// parallel build worker's `Send + 'static` `JoinSet` task; the reads are
/// concurrent, the writes are not (single `apply` after the fan-out).
struct StorageNodeLookup<S: Storage>(Arc<S>);

#[async_trait::async_trait]
impl<S: Storage> NodeLookup for StorageNodeLookup<S> {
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
/// ingest entry point. `storage`/`blobs`/`parser` are held behind `Arc` so
/// the bage-file build fan-out can share them across `JoinSet` workers
/// without cloning the underlying backend.
pub struct IngestPipeline<S, L, B>
where
    S: Storage,
    L: DocLoader,
    B: BlobStore,
{
    storage: Arc<S>,
    doc_loader: Option<Arc<L>>,
    blobs: Arc<B>,
    parser: Arc<FileParser>,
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
            storage: Arc::new(storage),
            doc_loader: doc_loader.map(Arc::new),
            blobs: Arc::new(blobs),
            parser: Arc::new(FileParser::new()),
        }
    }

    /// Ingests `repo` at `artifact`/`version` with [`default_concurrency`]
    /// and no cancellation — the common entry point.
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
        version: Snapshot,
    ) -> Result<IngestReport, IngestError<L::Error>>
    where
        S: 'static,
    {
        self.ingest_with_cancel(repo, artifact, version, &CancelToken::new())
            .await
    }

    /// Ingests `repo` at `artifact`/`version`, aborting cooperatively if
    /// `cancel` is (or becomes) cancelled. A cancelled run never reaches
    /// [`Storage::apply`], so it is a pure no-op against storage
    /// ([`IngestError::Cancelled`]).
    ///
    /// # Errors
    /// See [`IngestError`] — adds [`IngestError::Cancelled`] on top of
    /// [`Self::ingest`]'s failure modes.
    pub async fn ingest_with_cancel(
        &self,
        repo: &Utf8Path,
        artifact: ArtifactRef,
        version: Snapshot,
        cancel: &CancelToken,
    ) -> Result<IngestReport, IngestError<L::Error>>
    where
        S: 'static,
    {
        self.ingest_inner(repo, artifact, version, cancel, default_concurrency())
            .await
    }

    /// The full ingest with an explicit bage-file build `concurrency` bound —
    /// the seam the parallel-vs-serial equivalence test drives (`concurrency`
    /// = 1 is a forced serial baseline; any higher value fans out). Clamped to
    /// at least 1.
    async fn ingest_inner(
        &self,
        repo: &Utf8Path,
        artifact: ArtifactRef,
        version: Snapshot,
        cancel: &CancelToken,
        concurrency: usize,
    ) -> Result<IngestReport, IngestError<L::Error>>
    where
        S: 'static,
    {
        if cancel.is_cancelled() {
            return Err(IngestError::Cancelled);
        }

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

        let reader = Arc::new(StorageNodeLookup(Arc::clone(&self.storage)));

        // One slot per walked file, keyed by walk index so results reassemble
        // in walk order regardless of task completion order — this is what
        // makes the parallel `ChangeSet`/report byte-identical to a serial run.
        let mut per_file: Vec<Option<FileWork>> = (0..walked.len()).map(|_| None).collect();

        // `Route::Doc` stays serial: its `DocLoader` is not `Send`, so it
        // cannot cross a `JoinSet` task boundary. These are the minority
        // (papers/PDFs) and pdfium is a process-global `OnceCell` anyway.
        for (idx, file) in walked
            .iter()
            .enumerate()
            .filter(|(_, f)| f.route == Route::Doc)
        {
            if cancel.is_cancelled() {
                return Err(IngestError::Cancelled);
            }
            let outcome = runner::run_file(
                &self.parser,
                reader.as_ref(),
                self.doc_loader.as_deref(),
                self.blobs.as_ref(),
                &artifact,
                version,
                file,
            )
            .await?;
            per_file[idx] = Some(FileWork::from_outcome(&file.path, outcome));
        }

        // `Route::Bage` (code/markdown) fans out over a bounded worker pool.
        // Workers pull from a shared index-tagged queue, PRODUCE nodes/edges
        // only, and never write — the single `apply` below is the sole writer.
        let bage: Vec<(usize, WalkedFile)> = walked
            .iter()
            .enumerate()
            .filter(|(_, f)| matches!(f.route, Route::Bage(_)))
            .map(|(idx, f)| (idx, f.clone()))
            .collect();

        if !bage.is_empty() {
            let workers = concurrency.max(1).min(bage.len());
            let queue = Arc::new(std::sync::Mutex::new(bage.into_iter()));
            let mut set: JoinSet<Vec<(usize, Utf8PathBuf, BageResult)>> = JoinSet::new();
            for _ in 0..workers {
                let queue = Arc::clone(&queue);
                let reader = Arc::clone(&reader);
                let parser = Arc::clone(&self.parser);
                let artifact = artifact.clone();
                let cancel = cancel.clone();
                set.spawn(async move {
                    let mut out = Vec::new();
                    loop {
                        if cancel.is_cancelled() {
                            break;
                        }
                        // Lock held only to pop the next unit — never across
                        // the `.await` below (std `Mutex`, no async guard).
                        let next = queue.lock().expect("ingest work queue poisoned").next();
                        let Some((idx, file)) = next else { break };
                        let res =
                            run_bage_file(&parser, reader.as_ref(), &artifact, version, &file)
                                .await;
                        out.push((idx, file.path, res));
                    }
                    out
                });
            }

            while let Some(joined) = set.join_next().await {
                // A worker panic is a real bug (parse/build invariant break),
                // not an ingest input error — surface it loudly rather than
                // masking it as a skipped file. Dropping `set` on this return
                // aborts any still-running siblings.
                let batch = joined.expect("ingest build worker panicked");
                for (idx, path, res) in batch {
                    let out = res.map_err(IngestError::from_bage)?;
                    per_file[idx] = Some(FileWork::Built { path, out });
                }
            }
        }

        // Cooperative cancellation may have left some slots unbuilt; do not
        // apply a partial batch.
        if cancel.is_cancelled() {
            return Err(IngestError::Cancelled);
        }

        // Fold per-file results in walk order — identical accumulation order
        // to the original serial for-loop.
        let scope = Scope::Artifact(artifact.clone());
        let mut nodes: Vec<Node> = Vec::new();
        let mut edges: Vec<Edge> = Vec::new();
        let mut evict_file_paths: Vec<Utf8PathBuf> = Vec::new();
        let mut files_ingested = 0u64;
        let mut blobs_stored = 0u64;
        let mut skipped: Vec<SkippedFile> = Vec::new();

        for slot in per_file {
            match slot.expect("every walked file was processed on a non-cancelled run") {
                FileWork::Built { path, out } => {
                    nodes.extend(out.nodes);
                    edges.extend(out.edges);
                    blobs_stored += out.blobs_stored;
                    evict_file_paths.push(path);
                    files_ingested += 1;
                }
                FileWork::Skipped(skip) => skipped.push(skip),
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

/// One walked file's fully-built outcome, tagged with the path the serial
/// accumulator needs for the `ChangeSet` eviction list.
enum FileWork {
    /// Built into graph content (path kept for `evict_file_paths`).
    Built {
        path: Utf8PathBuf,
        out: FileBuildOutput,
    },
    /// Reported skip (only `Route::Doc` with no `DocLoader` today).
    Skipped(SkippedFile),
}

impl FileWork {
    fn from_outcome(path: &Utf8Path, outcome: FileOutcome) -> Self {
        match outcome {
            FileOutcome::Built(out) => FileWork::Built {
                path: path.to_owned(),
                out,
            },
            FileOutcome::Skipped(skip) => FileWork::Skipped(skip),
        }
    }
}

/// The `Send`-safe result a bage build worker sends back across the task
/// boundary (concrete `StorageError`, no `DocLoader` type param).
type BageResult = Result<FileBuildOutput, BageBuildError<StorageError>>;

impl<LE> IngestError<LE>
where
    LE: std::error::Error + Send + Sync + 'static,
{
    /// Lifts a worker's [`BageBuildError`] into the pipeline's error type via
    /// the runner's `BageBuildError -> RunFileError` bridge.
    fn from_bage(err: BageBuildError<StorageError>) -> Self {
        IngestError::Build(RunFileError::from(err))
    }
}

#[cfg(test)]
mod tests {
    use hylla_blob_fs::FsBlobStore;
    use hylla_doc::PdfiumDocLoader;
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;
    use tempfile::TempDir;

    use super::*;

    async fn store() -> LibsqlStorage {
        let s = LibsqlStorage::open_in_memory().await.expect("open");
        s.ensure_schema().await.expect("ensure_schema");
        s
    }

    fn blob_store() -> (FsBlobStore, TempDir) {
        let dir = TempDir::new().expect("tempdir");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        (FsBlobStore::new(root), dir)
    }

    /// A multi-file, multi-language fixture: several bage-routed Rust files
    /// (enough to force genuine worker overlap), a markdown doc, and a JSON
    /// config — every file is `Route::Bage`, so all build on the parallel
    /// path.
    fn fixture_repo() -> TempDir {
        let dir = TempDir::new().expect("tempdir");
        let root = dir.path();
        for i in 0..8 {
            std::fs::write(
                root.join(format!("mod_{i}.rs")),
                format!("fn f{i}() -> i32 {{\n    {i}\n}}\n\nfn g{i}() -> i32 {{\n    {i}\n}}\n"),
            )
            .expect("write rs");
        }
        std::fs::write(
            root.join("README.md"),
            "# Fixture\n\nIntro.\n\n## Usage\n\nUse it.\n",
        )
        .expect("write md");
        std::fs::write(root.join("config.json"), "{\n  \"name\": \"fixture\"\n}\n")
            .expect("write json");
        dir
    }

    fn utf8_root(dir: &TempDir) -> Utf8PathBuf {
        Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 root")
    }

    fn pipeline(
        storage: LibsqlStorage,
        blobs: FsBlobStore,
    ) -> IngestPipeline<LibsqlStorage, PdfiumDocLoader, FsBlobStore> {
        IngestPipeline::new(storage, None, blobs)
    }

    /// E2 ACCEPTANCE: a parallel run (concurrency 8) produces a byte-identical
    /// [`IngestReport`] to a forced-serial baseline (concurrency 1) on the same
    /// multi-file fixture — proving the walk-order reassembly makes fan-out
    /// observationally equivalent to the serial for-loop.
    #[tokio::test]
    async fn parallel_run_report_is_identical_to_serial_baseline() {
        let repo = fixture_repo();
        let root = utf8_root(&repo);
        let artifact = ArtifactRef::new("github.com/me/par", "main").unwrap();
        let cancel = CancelToken::new();

        let (b1, _d1) = blob_store();
        let serial = pipeline(store().await, b1);
        let serial_report = serial
            .ingest_inner(&root, artifact.clone(), Snapshot::new(1), &cancel, 1)
            .await
            .expect("serial ingest");

        let (b8, _d8) = blob_store();
        let parallel = pipeline(store().await, b8);
        let parallel_report = parallel
            .ingest_inner(&root, artifact.clone(), Snapshot::new(1), &cancel, 8)
            .await
            .expect("parallel ingest");

        assert!(
            parallel_report.files_ingested >= 10,
            "sanity: multi-file fixture"
        );
        assert_eq!(
            serial_report, parallel_report,
            "parallel report must equal the serial baseline exactly"
        );
    }

    /// A pre-cancelled token short-circuits before [`Storage::apply`]: the run
    /// returns [`IngestError::Cancelled`] and leaves NO trace in storage (the
    /// artifact is never recorded).
    #[tokio::test]
    async fn cancelled_ingest_is_a_pure_no_op_against_storage() {
        let repo = fixture_repo();
        let root = utf8_root(&repo);
        let artifact = ArtifactRef::new("github.com/me/cancelled", "main").unwrap();

        let storage = store().await;
        let (blobs, _bd) = blob_store();
        let cancel = CancelToken::new();
        cancel.cancel();

        let p = pipeline(storage, blobs);
        let err = p
            .ingest_with_cancel(&root, artifact.clone(), Snapshot::new(1), &cancel)
            .await
            .expect_err("a pre-cancelled ingest must not succeed");
        assert!(matches!(err, IngestError::Cancelled), "got {err:?}");

        // Nothing was written: the artifact was never recorded. Go through the
        // `Storage` trait (not `LibsqlStorage`'s inherent method) so the error
        // is the port's `StorageError`.
        let read = Storage::get_artifact(p.storage.as_ref(), &artifact).await;
        assert!(
            matches!(read, Err(StorageError::ArtifactNotFound(_))),
            "cancelled ingest must leave storage untouched, got {read:?}"
        );
    }
}
