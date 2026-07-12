//! `hylla ingest <repo>` — walks a repo, structurally parses it, and lands
//! it in the graph via [`hylla_ingest::IngestPipeline`].
//!
//! Binding the native pdfium library is opt-in and platform-specific: this
//! command resolves the `doc.pdfium_lib_path` config key (`hylla-config`'s
//! `HYLLA_DOC__PDFIUM_LIB_PATH` env convention) and, when set, binds
//! [`PdfiumDocLoader`] at that path so PDFs in the walk are actually loaded.
//! When the key is unset, `doc_loader` stays `None` and any PDF the walk
//! encounters is reported as a `SkipReason::NoDocLoaderConfigured` skip
//! rather than failing the whole ingest — the same behavior this command
//! had before the key existed.

use anyhow::Context;
use camino::{Utf8Path, Utf8PathBuf};
use clap::Args;
use hylla_blob_fs::FsBlobStore;
use hylla_config::Resolved;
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
    let dirs = common::resolve_dirs(config_path)?;
    let storage = common::open_corpus_storage(&dirs.corpus_db).await?;
    let artifact = ArtifactRef::new(args.artifact_id, args.branch)
        .context("construct ArtifactRef from --artifact-id/--branch")?;
    let version = Version::new(args.version.unwrap_or_else(default_version));
    // Blob root = the resolved data-dir `blobs/`, NOT a cwd-relative
    // `.hylla/blobs` (SPEC §14.3): a `data_dir`/`HYLLA_DATA_DIR` override or
    // the platform default owns it, so ingest never writes under `pwd`.
    let blobs = FsBlobStore::new(dirs.blobs.path.clone());

    let doc_loader = resolve_doc_loader(config_path)?;
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage, doc_loader, blobs);
    let report = pipeline
        .ingest(&args.repo, artifact, version)
        .await
        .with_context(|| format!("ingest {}", args.repo))?;
    Ok(report)
}

/// Resolves `doc.pdfium_lib_path` from `config_path`'s cascade and, when
/// set, binds [`PdfiumDocLoader`] at that path.
///
/// A binding failure (e.g. the configured path has no native pdfium
/// library) is a loud, typed error via `anyhow::Context` — never silently
/// falling back to "no doc loader" the way an unset key does, because the
/// operator explicitly asked for PDF support and got a broken path instead.
fn resolve_doc_loader(config_path: Option<&Utf8Path>) -> anyhow::Result<Option<PdfiumDocLoader>> {
    let cascade = common::build_cascade(config_path)?;
    let lib_path: Option<Resolved<String>> = cascade
        .resolve_optional("doc.pdfium_lib_path")
        .context("resolve doc.pdfium_lib_path")?;
    let Some(lib_path) = lib_path else {
        return Ok(None);
    };
    let loader = PdfiumDocLoader::bind_at(&pdfium_lib_dir(&lib_path.value)).with_context(|| {
        format!(
            "bind native pdfium library at doc.pdfium_lib_path={}",
            lib_path.value
        )
    })?;
    Ok(Some(loader))
}

/// [`PdfiumDocLoader::bind_at`] wants the DIRECTORY containing the native
/// library, but `doc.pdfium_lib_path` (matching the value operators
/// naturally have on hand — the full path to `libpdfium.dylib`/`.so`/`.dll`
/// itself) may name the library file directly. When the configured path is
/// an existing file, this resolves to its parent directory; otherwise the
/// configured path is assumed to already be a directory.
fn pdfium_lib_dir(configured: &str) -> Utf8PathBuf {
    let path = Utf8Path::new(configured);
    if path.is_file() {
        path.parent()
            .map(Utf8Path::to_owned)
            .unwrap_or_else(|| path.to_owned())
    } else {
        path.to_owned()
    }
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
        // `data_dir` roots blobs/settings under the temp dir (never the real
        // platform app_data_dir) while `:memory:` keeps the corpus off disk.
        std::fs::write(
            &config_path,
            format!(
                "data_dir = {:?}\n[storage]\ndb_path = \":memory:\"\n",
                config_dir.path().to_str().unwrap()
            ),
        )
        .unwrap();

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

    /// The load-bearing live-wiring proof: with `doc.pdfium_lib_path` set
    /// (via `HYLLA_DOC__PDFIUM_LIB_PATH`, `hylla-config`'s standard nesting
    /// convention) to the vendored native pdfium library, ingesting the
    /// real two-PDF fixture corpus at `fixtures/papers` actually loads and
    /// parses both PDFs — not skipped as `NoDocLoaderConfigured` — and
    /// writes real, non-trivial node counts.
    ///
    /// Skips LOUDLY (never a false pass) when the vendored library isn't on
    /// this machine, since this workspace does not check the native pdfium
    /// binary into git (see `PdfiumDocLoader::bind_at`'s doc) — CI without
    /// the vendored lib reports SKIP via `eprintln` + early return, not a
    /// silently-green test that never actually exercised PDF loading.
    #[tokio::test]
    async fn ingest_wires_the_configured_pdfium_lib_path_and_loads_real_pdfs() {
        let workspace_root = camino::Utf8PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let lib_path = workspace_root.join("vendor/pdfium/lib/libpdfium.dylib");
        if !lib_path.exists() {
            eprintln!(
                "SKIP: vendored pdfium library not present at {lib_path} \
                 (see PdfiumDocLoader::bind_at's doc for how to fetch it)"
            );
            return;
        }
        let papers_dir = workspace_root.join("fixtures/papers");

        let config_dir = tempfile::tempdir().unwrap();
        let config_path =
            camino::Utf8PathBuf::from_path_buf(config_dir.path().join("hylla.toml")).unwrap();
        // `data_dir` roots blobs/settings under the temp dir (never the real
        // platform app_data_dir) while `:memory:` keeps the corpus off disk.
        std::fs::write(
            &config_path,
            format!(
                "data_dir = {:?}\n[storage]\ndb_path = \":memory:\"\n",
                config_dir.path().to_str().unwrap()
            ),
        )
        .unwrap();

        // SAFETY: this test runs alone in its own `cargo nextest` process
        // (nextest's default process-per-test isolation), so no other test
        // in this binary races on the process environment while this one
        // sets/reads it — the same guarantee `hylla-config`'s own
        // `from_env`-reading tests document/rely on.
        unsafe {
            std::env::set_var("HYLLA_DOC__PDFIUM_LIB_PATH", lib_path.as_str());
        }
        let report = run(
            Some(&config_path),
            IngestArgs {
                repo: papers_dir,
                artifact_id: "github.com/hylla-io/pdf-wiring-fixture".to_string(),
                branch: "main".to_string(),
                version: Some(1),
            },
        )
        .await;
        // SAFETY: see above.
        unsafe {
            std::env::remove_var("HYLLA_DOC__PDFIUM_LIB_PATH");
        }
        let report = report.expect("ingest the real PDF fixture corpus with pdfium wired");

        assert_eq!(report.files_ingested, 2, "both real PDFs must be loaded");
        assert_eq!(
            report.files_skipped, 0,
            "no PDF should be skipped once doc.pdfium_lib_path is wired: {report:?}"
        );
        assert!(
            report.nodes_written > 100,
            "expected real non-trivial node count from two real papers, got: {report:?}"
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
        // `data_dir` roots blobs/settings under the temp dir (never the real
        // platform app_data_dir) while `:memory:` keeps the corpus off disk.
        std::fs::write(
            &config_path,
            format!(
                "data_dir = {:?}\n[storage]\ndb_path = \":memory:\"\n",
                config_dir.path().to_str().unwrap()
            ),
        )
        .unwrap();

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
