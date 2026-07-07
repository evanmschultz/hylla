//! `hylla ingest <repo>` — walks a repo, structurally parses it, and lands
//! it in the graph via [`hylla_ingest::IngestPipeline`].
//!
//! This CLI wires the pipeline with `doc_loader: None` (see
//! [`hylla_ingest::IngestPipeline::new`]'s doc): binding the native pdfium
//! library is an opt-in, platform-specific step (`docs/MVP_BUILD_PLAN.md`'s
//! `HYLLA_PDFIUM_LIB_DIR` convention) this command does not attempt itself,
//! so any PDF the walk encounters is reported as a `SkipReason::
//! NoDocLoaderConfigured` skip rather than failing the whole ingest — this
//! command is for code-first ingestion, and a doc-ingest-capable entry point
//! is a later build unit's job.

use anyhow::Context;
use camino::{Utf8Path, Utf8PathBuf};
use clap::Args;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::PdfiumDocLoader;
use hylla_ingest::{IngestPipeline, IngestReport};
use hylla_model::{ArtifactRef, Version};

use crate::cmd::common;

/// CLI arguments for `hylla ingest`.
#[derive(Debug, Args)]
pub struct IngestArgs {
    /// Path to the repo root to ingest.
    pub repo: Utf8PathBuf,
    /// Stable artifact identifier (e.g. a repo URL) — part of the
    /// identity-triple foundation key every node/edge is scoped to.
    #[arg(long)]
    pub artifact_id: String,
    /// The branch/edition/revision line this ingest pins to.
    #[arg(long, default_value = "main")]
    pub branch: String,
    /// Forward-only version number for this ingest (SPEC §3.1.13
    /// forward-only re-ingest guard). Defaults to the current Unix
    /// timestamp in seconds, which is monotonically forward across
    /// successive real-world invocations without the caller having to track
    /// a counter by hand.
    #[arg(long)]
    pub version: Option<i64>,
}

/// Ingests `args.repo` at `args.artifact_id`/`args.branch`/`args.version`
/// through the storage backend `config_path`'s cascade resolves.
pub async fn run(config_path: Option<&Utf8Path>, args: IngestArgs) -> anyhow::Result<IngestReport> {
    let storage = common::open_storage(config_path).await?;
    let artifact = ArtifactRef::new(args.artifact_id, args.branch)
        .context("construct ArtifactRef from --artifact-id/--branch")?;
    let version = Version::new(args.version.unwrap_or_else(default_version));
    let blobs = FsBlobStore::new(Utf8PathBuf::from(".hylla/blobs"));

    // `doc_loader: None` — see module doc. The type parameter still needs a
    // concrete `DocLoader` impl to satisfy `IngestPipeline`'s bound even
    // though no value of it is ever constructed here.
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage, None, blobs);
    let report = pipeline
        .ingest(&args.repo, artifact, version)
        .await
        .with_context(|| format!("ingest {}", args.repo))?;
    Ok(report)
}

fn default_version() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock is not before the Unix epoch")
        .as_secs() as i64
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// Real, no-Docker fast-tier smoke test: ingests a tiny real fixture
    /// repo (one Rust source file, real bage parsing — no mocks) into an
    /// in-memory libsql-backed store and asserts real, non-zero counts
    /// (SPEC §1.1.22 — the whole point of `IngestReport` existing is to
    /// never report a placeholder zero on a successful ingest).
    #[tokio::test]
    async fn ingest_smoke_on_a_real_fixture_repo_reports_non_zero_counts() {
        let repo_dir = tempfile::tempdir().unwrap();
        std::fs::write(
            repo_dir.path().join("lib.rs"),
            "pub fn greet() -> &'static str {\n    \"hello\"\n}\n",
        )
        .unwrap();

        let config_dir = tempfile::tempdir().unwrap();
        let config_path =
            camino::Utf8PathBuf::from_path_buf(config_dir.path().join("hylla.toml")).unwrap();
        std::fs::write(&config_path, "[storage]\ndb_path = \":memory:\"\n").unwrap();

        let repo = camino::Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).unwrap();
        let report = run(
            Some(&config_path),
            IngestArgs {
                repo,
                artifact_id: "github.com/hylla-io/cli-ingest-fixture".to_string(),
                branch: "main".to_string(),
                version: Some(1),
            },
        )
        .await
        .expect("ingest a real fixture repo");

        assert_eq!(report.files_walked, 1);
        assert_eq!(report.files_ingested, 1);
        assert_eq!(report.files_skipped, 0);
        assert!(
            report.nodes_written > 0,
            "expected real non-zero node count"
        );
    }

    /// An invalid `--artifact-id` surfaces as an error whose ROOT CAUSE is
    /// still the concrete typed `hylla_model::ModelError` (reachable via
    /// `anyhow::Error::downcast_ref`, never lost behind a flattened
    /// string) — the pipeline's own `IngestError::NotForward`
    /// forward-only-guard coverage lives in `hylla-ingest`'s own test suite
    /// (it needs a shared store across two `apply` calls, which is that
    /// crate's fixture, not this CLI wiring's concern).
    #[tokio::test]
    async fn invalid_artifact_id_error_downcasts_to_the_typed_model_error() {
        let repo_dir = tempfile::tempdir().unwrap();
        std::fs::write(repo_dir.path().join("lib.rs"), "pub fn f() {}\n").unwrap();
        let repo = camino::Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).unwrap();

        let config_dir = tempfile::tempdir().unwrap();
        let config_path =
            camino::Utf8PathBuf::from_path_buf(config_dir.path().join("hylla.toml")).unwrap();
        std::fs::write(&config_path, "[storage]\ndb_path = \":memory:\"\n").unwrap();

        let err = run(
            Some(&config_path),
            IngestArgs {
                repo,
                artifact_id: String::new(),
                branch: "main".to_string(),
                version: Some(1),
            },
        )
        .await
        .expect_err("empty artifact_id must be rejected");
        assert_eq!(
            err.downcast_ref::<hylla_model::ModelError>(),
            Some(&hylla_model::ModelError::EmptyArtifactId)
        );
    }
}
