//! The locator-less `doc.Doc` paper root reaches the kind read from a real
//! pipeline ingest.
//!
//! `doc.Doc` is minted `locator: None`, so a `file_path` query is structurally
//! blind to it and only the kind-filtered read can see it. The two roots real
//! bage can produce are covered in `evict_inventory`'s own tests; the paper
//! root is not, because it needs the doc route, and the doc route's only
//! shipped loader binds a native library this workspace does not vendor.
//!
//! So the ONE doubled seam is `hylla_doc::DocLoader`. Everything else is
//! production: real on-disk libsql, the real walker/router/runner, the real
//! `DocLoadBuilder`, the real `FsBlobStore`, the real apply path. No clause
//! here asserts anything about PDF extraction, which is the only thing the
//! double replaces.

use camino::Utf8PathBuf;
use futures::StreamExt;
use hylla_blob_fs::FsBlobStore;
use hylla_config::{Cascade, INGEST_DEFAULTS_TOML, Layer, resolve_file_root_kinds};
use hylla_doc::{DocLoader, LoadedDoc, LoadedPage};
use hylla_ingest::{FileRootInventory, IngestPipeline, KindRoots, file_root_inventory};
use hylla_model::{ArtifactRef, NodeQuery, Scope, Snapshot};
use hylla_storage::BlobStore;
use hylla_storage_libsql::LibsqlStorage;
use pretty_assertions::assert_eq;
use tempfile::TempDir;

/// Failure modes the double reproduces. Only the structural refusal matters to
/// the contract; the blob arm exists because Layer0 goes through a real store.
#[derive(Debug, thiserror::Error)]
enum TestDocLoadError {
    /// Mirrors `hylla_doc::DocLoadError::Gate`: bytes that are not a PDF never
    /// reach a parser, so the load FAILS rather than yielding an empty doc.
    #[error("pdf rejected by structural gate: missing %PDF- header")]
    Gate,
    #[error("failed to store blob: {0}")]
    Blob(#[from] hylla_storage::StorageError),
}

/// A `DocLoader` faithful to the shipped one on THREE axes and no others:
/// header accept/reject, Layer0 refs obtained from the caller's real
/// `BlobStore`, and at least one page carrying non-empty Layer2 text.
///
/// It does NOT screen hostile structure, and Layer1 render fidelity plus
/// pdfium text extraction are out of scope — the subject here is the inventory
/// read over committed rows, not PDF parsing. No shared contract suite locks
/// this port, so the faithfulness is exactly those three axes.
struct HeaderCheckedDocLoader;

impl DocLoader for HeaderCheckedDocLoader {
    type Error = TestDocLoadError;

    async fn load<B: BlobStore>(
        &self,
        bytes: Vec<u8>,
        blobs: &B,
    ) -> Result<LoadedDoc, TestDocLoadError> {
        if !bytes.starts_with(b"%PDF-") {
            return Err(TestDocLoadError::Gate);
        }
        let raw = blobs.put(&bytes, "application/pdf").await?;
        let text = content_stream_text(&bytes);
        // Layer1 stands in for a render: no pdfium here, and the ref still
        // comes from the real store so no BlobRef is ever fabricated.
        let image = blobs.put(&bytes, "image/png").await?;
        Ok(LoadedDoc {
            raw,
            pages: vec![LoadedPage {
                index: 0,
                image,
                text,
            }],
            gate_warnings: Vec::new(),
        })
    }
}

/// Layer2 derived from the bytes rather than invented: the parenthesized
/// literal the fixture's content stream shows.
fn content_stream_text(bytes: &[u8]) -> String {
    let doc = String::from_utf8_lossy(bytes);
    let Some(open) = doc.find("Td (") else {
        return String::new();
    };
    let rest = &doc[open + "Td (".len()..];
    let Some(close) = rest.find(") Tj") else {
        return String::new();
    };
    rest[..close].to_owned()
}

/// Minimal-but-valid single-page PDF with a correct byte-offset `xref` table,
/// carrying `body_text` as its page content stream — the in-tree hand-built
/// technique, so the bytes under test are visible in the diff and no fixture
/// file outside git is needed.
fn minimal_pdf_bytes(body_text: &str) -> Vec<u8> {
    let mut buf: Vec<u8> = Vec::new();
    buf.extend_from_slice(b"%PDF-1.4\n");

    let stream = format!("BT /F1 24 Tf 20 100 Td ({body_text}) Tj ET");
    let objects = [
        "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
        "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_string(),
        "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> >>\nendobj\n"
            .to_string(),
        format!(
            "4 0 obj\n<< /Length {} >>\nstream\n{stream}\nendstream\nendobj\n",
            stream.len()
        ),
        "5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_string(),
    ];

    let mut offsets = Vec::with_capacity(objects.len());
    for object in &objects {
        offsets.push(buf.len());
        buf.extend_from_slice(object.as_bytes());
    }

    let xref_offset = buf.len();
    let mut xref = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for offset in &offsets {
        xref.push_str(&format!("{offset:010} 00000 n \n"));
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

fn blob_store(dir: &TempDir) -> FsBlobStore {
    FsBlobStore::new(
        Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 blob tempdir"),
    )
}

/// The declaration the kind read is a consumer of — resolved, never spelled.
fn declared_kinds() -> Vec<String> {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(INGEST_DEFAULTS_TOML).expect("valid defaults toml"));
    resolve_file_root_kinds(&cascade)
        .expect("defaults resolve")
        .value
}

/// CONTRACT AXIS (i). Arbitrary bytes named `paper.pdf` are refused by every
/// real implementation; a double that accepts them inverts the axis and would
/// let the oracle pass over a pipeline the real loader fails.
#[tokio::test]
async fn double_refuses_bytes_without_the_pdf_header_as_the_real_loader_does() {
    let blob_dir = TempDir::new().expect("blob tempdir");
    let blobs = blob_store(&blob_dir);

    let err = HeaderCheckedDocLoader
        .load(b"not a pdf at all".to_vec(), &blobs)
        .await
        .expect_err("headerless bytes must not load");

    assert!(matches!(err, TestDocLoadError::Gate));
}

/// CONTRACT AXES (ii) and (iii). Layer0 is a ref the REAL store minted over the
/// real bytes, and the document fans out to at least one page whose Layer2 text
/// is non-empty, so the production page loop has something to mint from.
#[tokio::test]
async fn double_stores_layer0_in_the_real_store_and_yields_a_page_with_text() {
    let blob_dir = TempDir::new().expect("blob tempdir");
    let blobs = blob_store(&blob_dir);
    let bytes = minimal_pdf_bytes("Hello Hylla");

    let loaded = HeaderCheckedDocLoader
        .load(bytes.clone(), &blobs)
        .await
        .expect("header-carrying bytes load");

    assert_eq!(loaded.raw.content_type, "application/pdf");
    assert_eq!(
        blobs
            .get(&loaded.raw.hash)
            .await
            .expect("Layer0 round-trips"),
        bytes,
        "the Layer0 ref addresses the real bytes in the real store"
    );
    assert_eq!(loaded.pages.len(), 1);
    assert_eq!(loaded.pages[0].text, "Hello Hylla");
    assert!(
        blobs
            .has(&loaded.pages[0].image.hash)
            .await
            .expect("Layer1 presence"),
        "the Layer1 ref was minted by the real store, never fabricated"
    );
}

/// THE ORACLE. One real `IngestPipeline` run over a tempdir holding one Rust
/// file and one `paper.pdf`, into a real ON-DISK libsql corpus, compared as ONE
/// literal pair: the whole kind-read inventory, and the number of `doc.Page`
/// rows open at HEAD.
///
/// The pair is what makes a degenerate double impossible — a loader returning
/// zero pages still mints the `doc.Doc` root, so only the paired count catches
/// it.
#[tokio::test]
async fn locator_less_doc_doc_root_reaches_the_kind_read_from_a_real_pipeline_ingest() {
    let db_dir = TempDir::new().expect("db tempdir");
    let storage = LibsqlStorage::open_local(db_dir.path().join("hylla.db"))
        .await
        .expect("open on-disk libsql");
    // `open_local` yields a vector-LESS adapter, and an ingest carrying
    // eligible content is rejected before any write without a declaration.
    storage
        .configure_embedding_dim(hylla_ingest::testing::dimension())
        .expect("configure embedding dimension before schema");
    storage.ensure_schema().await.expect("ensure schema");

    let repo_dir = TempDir::new().expect("repo tempdir");
    let repo = Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).expect("utf8 repo");
    std::fs::write(
        repo_dir.path().join("lib.rs"),
        "/// The one code root.\npub fn answer() -> u32 { 42 }\n",
    )
    .expect("write rust root");
    std::fs::write(
        repo_dir.path().join("paper.pdf"),
        minimal_pdf_bytes("Hello Hylla"),
    )
    .expect("write paper root");

    let blob_dir = TempDir::new().expect("blob tempdir");
    let artifact = ArtifactRef::new("example/evict-inventory-doc", "main").expect("artifact");

    IngestPipeline::new(
        storage.clone(),
        Some(HeaderCheckedDocLoader),
        blob_store(&blob_dir),
    )
    .with_language_servers(hylla_ingest::testing::serverless_languages())
    .with_content_embedding(hylla_ingest::testing::content_embedding_runtime())
    .with_embedding_units(hylla_ingest::testing::shipped_embedding_units())
    .ingest(
        &repo,
        artifact.clone(),
        Snapshot::committed(1).expect("committed snapshot"),
    )
    .await
    .expect("real ingest through the production pipeline");

    let scope = Scope::Artifact(artifact);
    let inventory = file_root_inventory(&storage, &scope, &declared_kinds())
        .await
        .expect("kind read drains HEAD");

    let mut pages = storage.nodes(NodeQuery {
        scope: Some(scope.clone()),
        kinds: vec!["doc.Page".into()],
        file_path: None,
        snapshot: None,
    });
    let mut page_count = 0_usize;
    while let Some(row) = pages.next().await {
        row.expect("doc.Page row");
        page_count += 1;
    }

    assert_eq!(
        (inventory, page_count),
        (
            FileRootInventory {
                kinds: vec![
                    KindRoots {
                        kind: "file.Source".into(),
                        paths: vec![Utf8PathBuf::from("lib.rs")],
                    },
                    KindRoots {
                        kind: "doc.File".into(),
                        paths: Vec::new(),
                    },
                    KindRoots {
                        kind: "doc.Doc".into(),
                        paths: vec![Utf8PathBuf::from("paper.pdf")],
                    },
                    KindRoots {
                        kind: "plain-text.File".into(),
                        paths: Vec::new(),
                    },
                    KindRoots {
                        kind: "jsonl.File".into(),
                        paths: Vec::new(),
                    },
                    KindRoots {
                        kind: "dotenv.File".into(),
                        paths: Vec::new(),
                    },
                ],
            },
            1
        )
    );
}
