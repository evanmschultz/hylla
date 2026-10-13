//! Shared test-only construction of a [`ContentEmbeddingRuntime`].
//!
//! Dozens of fixture sites across this crate's unit AND `tests/` targets must
//! attach a runtime; each minting its own would make every declared test value
//! a separate source of truth for what a content-embedding runtime looks like.
//!
//! Every runtime here embeds through Hylla's own client, `OpenAiCompat`,
//! against a loopback provider: the client is Hylla's code, so it is never
//! stood in for; only the provider is.
//!
//! Feature-gated rather than `#[cfg(test)]` because `tests/` cannot reach a
//! `cfg(test)` module, and dev-dependency-only so a shipped artifact cannot
//! contain it.

use std::num::{NonZeroU32, NonZeroUsize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use hylla_llm::{
    BatchLimits, CL100K_BASE, DeclaredWidth, FallbackPolicy, GuardConfig, OpenAiCompat,
    TokenCounter,
};
use hylla_test_support::fixture_server::{EmbeddingsReply, spawn_embeddings_server};

use crate::embedding::{ContentEmbeddingRuntime, EmbeddingUnits};

/// Test model identity. [`ContentEmbeddingRuntime::new`] demands byte-identity
/// with `Embedder::model_id`, so the same constant feeds both.
pub const MODEL: &str = "hylla-ingest-test-embedding-model";

/// Declared test vector width.
pub const DIMENSION: u32 = 8;

/// Value of every component of the fixture vector. One repeated component makes
/// a persisted row exactly predictable, so a probe can assert identity rather
/// than proximity.
const COMPONENT: f32 = 0.125;

/// Declared width in the form the SQLite vector index is configured with. A
/// store built at any other width rejects on the runtime/storage dimension
/// match before an embed is ever attempted, so a migrated site needs this
/// alongside the runtime.
#[must_use]
pub fn dimension() -> NonZeroU32 {
    NonZeroU32::new(DIMENSION).expect("nonzero test dimension")
}

/// Exact vector [`content_embedding_runtime`] produces, for probes that query
/// or assert on persisted rows.
#[must_use]
pub fn expected_vector() -> Vec<f32> {
    vec![COMPONENT; DIMENSION as usize]
}

/// Declared aggregate budget wide enough that a fixture's inputs ride ONE
/// request — these fixtures assert pipeline behaviour, never the partition.
#[must_use]
pub fn one_request_limits() -> BatchLimits {
    BatchLimits {
        max_batch_tokens: NonZeroUsize::new(usize::MAX).expect("non-zero"),
        max_batch_items: None,
        max_batch_bytes: None,
    }
}

/// The loopback provider answering every input with [`expected_vector`], one
/// per test process: it keeps no state, so every runtime may share it.
fn fixed_provider() -> &'static str {
    static PROVIDER: OnceLock<String> = OnceLock::new();
    PROVIDER.get_or_init(|| {
        spawn_embeddings_server(|call| {
            EmbeddingsReply::Vectors(call.inputs.iter().map(|_| expected_vector()).collect())
        })
        .0
    })
}

/// The loopback provider answering each input with its [`text_vector`].
fn text_provider() -> &'static str {
    static PROVIDER: OnceLock<String> = OnceLock::new();
    PROVIDER.get_or_init(|| {
        spawn_embeddings_server(|call| {
            EmbeddingsReply::Vectors(call.inputs.iter().map(|t| text_vector(t)).collect())
        })
        .0
    })
}

/// A runtime whose client is Hylla's own, dialling `base_url`.
fn runtime(
    base_url: &str,
    model: &str,
    max_input_tokens: usize,
    fallback: FallbackPolicy,
) -> ContentEmbeddingRuntime {
    let embedder = OpenAiCompat::new(
        format!("{base_url}/v1"),
        model,
        None,
        Duration::from_secs(10),
        Duration::from_secs(5),
    )
    .expect("a loopback client builds")
    .into_bounded(DeclaredWidth {
        width: dimension(),
        request: false,
    });
    ContentEmbeddingRuntime::new(
        embedder,
        GuardConfig {
            max_input_tokens,
            margin: 0,
            batch: one_request_limits(),
        },
        TokenCounter::resolve(CL100K_BASE).expect("wired tokenizer"),
        model,
        dimension(),
        fallback,
    )
    .expect("test runtime values are self-consistent")
}

/// [`content_embedding_runtime`] declaring `model` instead of [`MODEL`], at
/// the same width.
///
/// # Panics
/// On a defect in this file's own declared values.
#[must_use]
pub fn content_embedding_runtime_for_model(model: &str) -> ContentEmbeddingRuntime {
    runtime(fixed_provider(), model, 8_192, FallbackPolicy::Reject)
}

/// Deterministic vector of `text`: distinct texts get distinct vectors, so a
/// probe can prove WHICH text a persisted row embeds, not merely that one
/// exists.
#[must_use]
pub fn text_vector(text: &str) -> Vec<f32> {
    (0..DIMENSION)
        .map(|axis| {
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325 ^ u64::from(axis);
            for byte in text.bytes() {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
            // 1..=1024 in 1/1024 steps: exact in f32, never zero, so cosine
            // search stays defined on every row.
            f32::from(u16::try_from(hash % 1024).expect("below 1024") + 1) / 1024.0
        })
        .collect()
}

/// [`content_embedding_runtime`] whose vectors are [`text_vector`] of the
/// input.
#[must_use]
pub fn text_embedding_runtime() -> ContentEmbeddingRuntime {
    text_embedding_runtime_for_model(MODEL)
}

/// [`text_embedding_runtime`] declaring `model` instead of [`MODEL`], at the
/// same width, so a re-ingest can run under another embedding declaration.
#[must_use]
pub fn text_embedding_runtime_for_model(model: &str) -> ContentEmbeddingRuntime {
    runtime(text_provider(), model, 8_192, FallbackPolicy::Reject)
}

/// [`text_embedding_runtime`] with a declared token cap and fallback, for
/// capacity refusals.
#[must_use]
pub fn capped_text_embedding_runtime(
    max_input_tokens: usize,
    fallback: FallbackPolicy,
) -> ContentEmbeddingRuntime {
    runtime(text_provider(), MODEL, max_input_tokens, fallback)
}

/// [`capped_text_embedding_runtime`] under `model`, plus the count of requests
/// its own provider received, so a test can prove a refusal spent nothing.
#[must_use]
pub fn counting_text_embedding_runtime(
    model: &str,
    max_input_tokens: usize,
    fallback: FallbackPolicy,
) -> (ContentEmbeddingRuntime, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let (base_url, _) = spawn_embeddings_server(move |call| {
        counted.fetch_add(1, Ordering::SeqCst);
        EmbeddingsReply::Vectors(call.inputs.iter().map(|t| text_vector(t)).collect())
    });
    (runtime(&base_url, model, max_input_tokens, fallback), calls)
}

/// The shipped per-language unit declaration, as a host reading a freshly
/// seeded settings.db hands it to [`crate::IngestPipeline::with_embedding_units`].
///
/// # Panics
/// On a malformed shipped seed, which its own crate's tests already refuse.
#[must_use]
pub fn shipped_embedding_units() -> EmbeddingUnits {
    EmbeddingUnits::new(hylla_settings::shipped_unit_rules().expect("shipped seed parses"))
        .expect("the shipped seed declares each language once")
}

/// The shipped language set with every language declared as needing no
/// server: what a test that ingests code on a host with no server installed
/// needs, since an empty declaration refuses every code file.
///
/// # Panics
/// On a malformed shipped seed, which its own crate's tests already refuse.
#[must_use]
pub fn serverless_languages() -> crate::LanguageServers {
    crate::LanguageServers::default().with_language_requirements(serverless_requirements())
}

/// The requirements half of [`serverless_languages`], for a test that also
/// declares its own server candidates.
///
/// # Panics
/// On a malformed shipped seed, which its own crate's tests already refuse.
#[must_use]
pub fn serverless_requirements() -> Vec<(String, bool)> {
    hylla_settings::shipped_language_requirements()
        .expect("shipped seed parses")
        .into_keys()
        .map(|language| (language, false))
        .collect()
}

/// A resolved [`ContentEmbeddingRuntime`] carrying declared TEST values that
/// also EMBEDS: an ingest executes the embedder, so a runtime that only
/// constructs is not a usable fixture.
///
/// # Panics
/// On a failure that can only be a defect in this file's own declared values —
/// an unwired tokenizer, or a model/embedder mismatch.
#[must_use]
pub fn content_embedding_runtime() -> ContentEmbeddingRuntime {
    runtime(fixed_provider(), MODEL, 8_192, FallbackPolicy::Reject)
}

/// [`content_embedding_runtime`] under fallback `split`, carrying a declared
/// size — the only route a split size reaches ingest by.
///
/// # Panics
/// On a size this fixture's own cap cannot take, or a defect in its declared
/// values.
#[must_use]
pub fn split_content_embedding_runtime(chars: usize) -> ContentEmbeddingRuntime {
    runtime(fixed_provider(), MODEL, 8_192, FallbackPolicy::Split)
        .with_split_size(std::num::NonZeroUsize::new(chars).expect("positive"))
        .expect("the declared size fits this fixture's cap")
}

/// Names the directory holding the native pdfium library. A declared
/// directory that does not hold it FAILS rather than skips: a wrong
/// declaration is a defect, not an absent dependency.
pub const PDFIUM_LIB_DIR_ENV: &str = "HYLLA_PDFIUM_LIB_DIR";

/// Set by any tier that provisions pdfium, so an absent library FAILS there
/// instead of skipping: a provisioned tier must not go green on a skip.
pub const REQUIRE_PDFIUM_ENV: &str = "HYLLA_REQUIRE_PDFIUM";

fn holds_pdfium(dir: &camino::Utf8Path) -> bool {
    ["libpdfium.dylib", "libpdfium.so", "pdfium.dll"]
        .iter()
        .any(|name| dir.join(name).is_file())
}

/// The library directory: [`PDFIUM_LIB_DIR_ENV`], else the checkout's
/// gitignored `vendor/pdfium/lib`. `Err` names every place looked.
fn locate_pdfium() -> Result<camino::Utf8PathBuf, String> {
    if let Ok(declared) = std::env::var(PDFIUM_LIB_DIR_ENV) {
        let dir = camino::Utf8PathBuf::from(declared);
        assert!(
            holds_pdfium(&dir),
            "{PDFIUM_LIB_DIR_ENV}={dir} holds no native pdfium library for this platform"
        );
        return Ok(dir);
    }
    let vendored =
        camino::Utf8PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vendor/pdfium/lib");
    if holds_pdfium(&vendored) {
        return Ok(vendored);
    }
    Err(format!(
        "native pdfium library not found: {PDFIUM_LIB_DIR_ENV} unset and none at {vendored}; \
         fetch {} (or this platform's sibling asset)",
        hylla_doc::PDFIUM_MAC_ARM64_DOWNLOAD_URL
    ))
}

/// Hylla's own pdfium loader under the SHIPPED gate caps, or `None` after
/// printing a `SKIP <test>: <reason>` line when the native library is absent.
///
/// pdfium is the one thing outside Hylla here; the loader is Hylla's, so tests
/// that reach a paged document go through it rather than a stand-in.
///
/// # Panics
/// When [`REQUIRE_PDFIUM_ENV`] is set and the library is absent, when a
/// declared directory holds none, or when binding fails.
#[must_use]
pub fn pdfium_loader_or_skip(test: &str) -> Option<&'static hylla_doc::PdfiumDocLoader> {
    // One loader per process: pdfium's bindings are a process-global that
    // binds once, so tests sharing a process must share it.
    static LOADER: OnceLock<hylla_doc::PdfiumDocLoader> = OnceLock::new();
    let lib_dir = match locate_pdfium() {
        Ok(dir) => dir,
        Err(reason) => {
            assert!(
                std::env::var_os(REQUIRE_PDFIUM_ENV).is_none(),
                "{test}: {REQUIRE_PDFIUM_ENV} is set but {reason}"
            );
            eprintln!("SKIP {test}: {reason}");
            return None;
        }
    };
    Some(LOADER.get_or_init(|| {
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::PDF_GATE_DEFAULTS_TOML)
                .expect("shipped pdf gate definition parses"),
        );
        let caps = hylla_doc::PdfGateCaps::from_declared(
            &hylla_config::resolve_pdf_gate_caps(&cascade).expect("shipped caps resolve"),
        )
        .expect("caps fit usize");
        hylla_doc::PdfiumDocLoader::bind_at(&lib_dir, caps).expect("bind native pdfium library")
    }))
}

/// A minimal valid single-page PDF (byte-correct `xref`) whose page content
/// stream shows `body_text` in Helvetica.
#[must_use]
pub fn minimal_pdf_bytes(body_text: &str) -> Vec<u8> {
    use std::fmt::Write as _;

    let mut buf: Vec<u8> = b"%PDF-1.4\n".to_vec();
    let stream = format!("BT /F1 24 Tf 20 100 Td ({body_text}) Tj ET");
    let objects = [
        "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_owned(),
        "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_owned(),
        "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> >>\nendobj\n"
            .to_owned(),
        format!(
            "4 0 obj\n<< /Length {} >>\nstream\n{stream}\nendstream\nendobj\n",
            stream.len()
        ),
        "5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_owned(),
    ];
    let mut offsets = Vec::with_capacity(objects.len());
    for object in &objects {
        offsets.push(buf.len());
        buf.extend_from_slice(object.as_bytes());
    }
    let xref_offset = buf.len();
    let mut xref = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for offset in &offsets {
        writeln!(xref, "{offset:010} 00000 n ").expect("write to String");
    }
    buf.extend_from_slice(xref.as_bytes());
    buf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF",
            objects.len() + 1
        )
        .as_bytes(),
    );
    buf
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use hylla_blob_fs::FsBlobStore;
    use hylla_doc::PdfiumDocLoader;
    use hylla_model::{ArtifactRef, Scope, Snapshot};
    use hylla_storage::Storage;
    use hylla_storage_sqlite::SqliteStorage;
    use tempfile::TempDir;

    use super::*;
    use crate::IngestPipeline;
    use crate::embedding::ContentFallback;

    #[test]
    fn content_embedding_runtime_carries_declared_test_values() {
        let runtime = content_embedding_runtime();

        assert_eq!(runtime.model(), MODEL);
        assert_eq!(runtime.embedder().model_id(), MODEL);
        assert_eq!(runtime.dimension().get(), DIMENSION);
        assert_eq!(runtime.guard().effective_cap(), 8_192);
        assert_eq!(runtime.token_counter().tokenizer_name(), CL100K_BASE);
        assert_eq!(runtime.fallback(), ContentFallback::Reject);
    }

    #[tokio::test]
    async fn content_embedding_runtime_executes_an_embed_at_the_declared_width() {
        let runtime = content_embedding_runtime();

        let vectors = runtime
            .embedder()
            .embed(&["alpha", "beta"])
            .await
            .expect("the loopback provider answers");

        assert_eq!(vectors, vec![expected_vector(), expected_vector()]);
        assert_eq!(vectors[0].len(), DIMENSION as usize);
    }

    /// One real ingest through the shared runtime, yielding the store, the
    /// scope it wrote under, and the ingest's own reported prepared count.
    async fn ingest_with_shared_runtime() -> (SqliteStorage, ArtifactRef, u64) {
        let storage = SqliteStorage::open_in_memory().await.expect("open SQLite");
        storage
            .configure_embedding_dim(dimension())
            .expect("configure embedding dimension before schema");
        storage.ensure_schema().await.expect("ensure schema");

        let blob_dir = TempDir::new().expect("blob tempdir");
        let blobs = FsBlobStore::new(
            Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf()).expect("utf8 blob tempdir"),
        );
        let repo_dir = TempDir::new().expect("repo tempdir");
        std::fs::write(
            repo_dir.path().join("lib.rs"),
            "/// A tiny embeddable item.\npub fn answer() -> u32 { 42 }\n",
        )
        .expect("write fixture source");
        let repo =
            Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).expect("utf8 repo tempdir");

        let artifact = ArtifactRef::new("example/testing-runtime", "main").expect("artifact");
        let report = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(serverless_languages())
            .with_content_embedding(content_embedding_runtime())
            .with_embedding_units(shipped_embedding_units())
            .ingest(
                &repo,
                artifact.clone(),
                Snapshot::committed(1).expect("committed snapshot"),
            )
            .await
            .expect("ingest through the shared runtime succeeds");

        let prepared = report
            .embedding
            .prepared_count()
            .expect("configured runtime reports preparation");
        assert!(prepared > 0, "fixture must produce provider-ready content");
        assert_eq!(report.embedding.embedded(), Some(prepared));

        (storage, artifact, prepared)
    }

    /// Probe width: strictly above the expected row count, because a `k` equal
    /// to it cannot distinguish "all rows" from "truncated at k".
    fn probe_k(prepared: u64) -> NonZeroU32 {
        NonZeroU32::new(u32::try_from(prepared).expect("prepared count fits u32") + 8)
            .expect("nonzero probe k")
    }

    #[tokio::test]
    async fn content_embedding_runtime_ingest_persists_vectors_at_the_declared_width() {
        let (storage, artifact, prepared) = ingest_with_shared_runtime().await;

        let hits = storage
            .vector()
            .expect("configured vector capability")
            .top_k(
                &expected_vector(),
                probe_k(prepared),
                Some(&Scope::Artifact(artifact)),
            )
            .await
            .expect("real vector query");
        assert_eq!(
            u64::try_from(hits.len()).expect("hit count"),
            prepared,
            "every prepared node is queryable as a persisted row"
        );
    }

    /// Locks the COMPOSITION a count cannot: the components an ingest PERSISTED
    /// are the ones the runtime PRODUCED, so a path that zeroes or corrupts a
    /// vector between `Embedder::embed` and the write cannot stay green.
    ///
    /// Cosine similarity is the only production read of a stored vector —
    /// `SearchHit` carries no components — so a probe along each basis
    /// direction returns exactly that component of the NORMALIZED stored
    /// vector. Magnitude is unreachable through this surface: cosine is
    /// scale-invariant.
    #[tokio::test]
    async fn content_embedding_runtime_ingest_persists_the_produced_components() {
        let (storage, artifact, prepared) = ingest_with_shared_runtime().await;
        let produced = expected_vector();
        let norm = produced.iter().map(|c| c * c).sum::<f32>().sqrt();

        for axis in 0..DIMENSION as usize {
            let mut basis = vec![0.0_f32; DIMENSION as usize];
            basis[axis] = 1.0;
            let expected = produced[axis] / norm;

            let hits = storage
                .vector()
                .expect("configured vector capability")
                .top_k(
                    &basis,
                    probe_k(prepared),
                    Some(&Scope::Artifact(artifact.clone())),
                )
                .await
                .expect("real vector query");
            assert_eq!(u64::try_from(hits.len()).expect("hit count"), prepared);

            for hit in hits {
                assert!(
                    (hit.score - expected).abs() < 1e-6,
                    "node {} persisted component {axis} as {} normalized; runtime produced {expected}",
                    hit.id,
                    hit.score
                );
            }
        }
    }
}
