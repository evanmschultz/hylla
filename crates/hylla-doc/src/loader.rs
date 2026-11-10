//! `DocLoader`: the port for lossless multimodal document ingestion
//! (SPEC §6.6.6).
//!
//! A document loads into three layers, none of which ever put raw bytes
//! straight into the graph (the same "no bytes in the graph" prohibition
//! `hylla_model::BlobRef` documents):
//!
//! - **Layer0** — the document's original, unmodified bytes, content-addressed
//!   into a [`BlobStore`].
//! - **Layer1** — one rendered PNG per page, also content-addressed into the
//!   [`BlobStore`] — the FE's/agent's visual reference for a page.
//! - **Layer2** — one extracted plain-text string per page, returned inline
//!   (not blob-stored: it is small, human/agent-readable text destined for a
//!   graph node's own text predicate, not opaque binary content).
//!
//! Hostile input dies before the native parser: [`crate::gate()`] screens raw
//! bytes in pure Rust and rejected bytes are never parsed, which is what keeps
//! pdfium — the attack surface — from ever seeing an adversarial document. The
//! native library itself is already bound and its process-global initialised
//! when the loader is constructed, so residency is outside the gate's reach.

use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use camino::Utf8Path;
use hylla_storage::BlobStore;
use pdfium_render::prelude::*;

use crate::gate::{PdfGateCaps, PdfGateError, PdfGateWarning};
use crate::render::{render_config, render_page_to_png};
use crate::screened::screen_then_parse;
use crate::text::extract_page_text;

/// The bblanchon `pdfium-binaries` release this workspace targets
/// (`chromium/7934`), mac-arm64 asset.
///
/// There is no xtask target that downloads this automatically (pdfium's
/// native library is a large, platform-specific binary blob unsuited to a
/// vendored checked-in fixture) — a developer or CI image fetches this URL
/// by hand, extracts it, and points [`PdfiumDocLoader::bind_at`] at the
/// directory containing the extracted `libpdfium.dylib`. Other platforms use
/// the sibling asset at the same release tag (e.g. replace `mac-arm64` with
/// `linux-x64`, `win-x64`, …) — see the bblanchon/pdfium-binaries release
/// page for the full asset list.
pub const PDFIUM_MAC_ARM64_DOWNLOAD_URL: &str = "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium/7934/pdfium-mac-arm64.tgz";

/// Errors from loading a document through [`PdfiumDocLoader`].
#[derive(Debug, thiserror::Error)]
pub enum DocLoadError {
    /// The requested native library path could not be resolved.
    #[error("failed to resolve pdfium library path {path}: {source}")]
    LibraryPath { path: PathBuf, source: io::Error },

    /// A different native library is already bound in this process.
    #[error("pdfium library already bound at {bound}; requested {requested}")]
    LibraryAlreadyBound { bound: PathBuf, requested: PathBuf },

    /// The shared owner's state cannot be trusted after a construction panic.
    #[error("pdfium library owner mutex is poisoned")]
    LibraryOwnerPoisoned,

    /// Binding to (or calling into) the native pdfium library failed.
    ///
    /// This is the ONE failure mode this crate refuses to swallow into a
    /// silent pass: `PdfiumError::LoadLibraryError` specifically means "the
    /// native library documented at [`PDFIUM_MAC_ARM64_DOWNLOAD_URL`] (or
    /// its per-platform sibling) is missing or incompatible", and a caller
    /// that cannot render pages must never silently continue as if it
    /// could.
    #[error("pdfium error: {0}")]
    Pdfium(#[from] PdfiumError),

    /// Encoding a rendered page bitmap to PNG failed.
    #[error("failed to encode page image: {0}")]
    Image(#[from] image::ImageError),

    /// Storing a Layer0/Layer1 blob failed.
    #[error("failed to store blob: {0}")]
    Blob(#[from] hylla_storage::StorageError),

    /// The pure-Rust structural pre-parse gate rejected these bytes as a hostile
    /// PDF — rejected bytes are never parsed, so pdfium's parser, the attack
    /// surface, is never handed an adversarial document (DES-171). See
    /// [`crate::gate::PdfGateError`].
    #[error("pdf rejected by structural gate: {0}")]
    Gate(#[from] PdfGateError),
}

/// One page's Layer1 (rendered image) + Layer2 (extracted text) output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedPage {
    /// 0-based page index within the document.
    pub index: usize,
    /// Layer1: the content-addressed reference to this page's rendered PNG.
    pub image: hylla_model::BlobRef,
    /// Layer2: this page's extracted plain text (`PdfPageText::all()`).
    pub text: String,
}

/// The full lossless-load output of one document: Layer0 raw bytes plus
/// every page's Layer1/Layer2, in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedDoc {
    /// Layer0: the content-addressed reference to the document's original,
    /// unmodified bytes.
    pub raw: hylla_model::BlobRef,
    /// One entry per page, in document order.
    pub pages: Vec<LoadedPage>,
    /// Non-fatal phishing/exfil signals the structural gate observed
    /// (JavaScript, auto-actions, embedded files, …). Empty for a clean doc;
    /// NEVER blocks a load on its own — carried for the caller/agent to report.
    pub gate_warnings: Vec<PdfGateWarning>,
}

/// Port: loads a document's raw bytes into a [`LoadedDoc`], content-addressing
/// binary layers (Layer0 raw bytes, Layer1 page images) into a [`BlobStore`]
/// and returning Layer2 text inline.
///
/// A trait (rather than a bare fn on [`PdfiumDocLoader`]) because the
/// doc-ingestion subsystem names formats beyond PDF (e.g. epub) as
/// future format-specific loaders behind the same port; kept to a single
/// method since only the pdfium implementation exists today (no
/// speculative multi-method abstraction ahead of a second concrete need).
pub trait DocLoader {
    /// The error type this loader's [`Self::load`] can fail with.
    type Error: std::error::Error + Send + Sync + 'static;

    /// Loads `bytes` (a document's raw file content) as a [`LoadedDoc`],
    /// storing Layer0/Layer1 bytes in `blobs`.
    fn load<B: BlobStore>(
        &self,
        bytes: Vec<u8>,
        blobs: &B,
    ) -> impl Future<Output = Result<LoadedDoc, Self::Error>>;
}

/// A borrowed loader preserves the loader's declared gate caps.
impl<T: DocLoader + ?Sized> DocLoader for &T {
    type Error = T::Error;

    fn load<B: BlobStore>(
        &self,
        bytes: Vec<u8>,
        blobs: &B,
    ) -> impl Future<Output = Result<LoadedDoc, Self::Error>> {
        (**self).load(bytes, blobs)
    }
}

struct OwnedBinding {
    path: PathBuf,
    pdfium: Arc<Pdfium>,
}

// Pdfium's bindings are process-global. Retain our owner and serialize construction
// so only a verified matching library path can share it.
static PDFIUM_OWNER: Mutex<Option<OwnedBinding>> = Mutex::new(None);

/// The pdfium-backed [`DocLoader`], with a shared native owner and local gate caps.
pub struct PdfiumDocLoader {
    pdfium: Arc<Pdfium>,
    caps: PdfGateCaps,
}

impl PdfiumDocLoader {
    /// Binds to the native pdfium dynamic library located at `lib_dir` (the
    /// directory containing `libpdfium.dylib`/`libpdfium.so`/`pdfium.dll`),
    /// without falling back to a system library.
    ///
    /// Takes an explicit `lib_dir` rather than reading an environment
    /// variable itself — `hylla-config` is the sole reader of `std::env`
    /// in this workspace; a caller (or a test) resolves the directory and
    /// passes it in. `caps` are the operator's declared gate caps
    /// ([`PdfGateCaps::from_declared`]); every load is screened under them.
    ///
    /// Each call resolves the full native library path before sharing Hylla's
    /// owner. Matching canonical paths share that owner; gate caps remain local
    /// to each loader. The owner stays alive because Pdfium's bindings are
    /// process-global. Construction precedes PDF screening; the structural gate
    /// governs only what reaches the parser.
    ///
    /// External initialization is not adopted: its already-initialized error
    /// propagates. External code racing a bind or `Pdfium::new` against this
    /// constructor is unsupported; this mutex serializes Hylla constructors only.
    ///
    /// # Errors
    /// Returns [`DocLoadError::LibraryPath`] if the full path cannot be resolved,
    /// [`DocLoadError::LibraryAlreadyBound`] for a different canonical path, or
    /// [`DocLoadError::LibraryOwnerPoisoned`] if the owner's mutex is poisoned.
    /// Native binding errors propagate as [`DocLoadError::Pdfium`]. See
    /// [`PDFIUM_MAC_ARM64_DOWNLOAD_URL`] for where to fetch the library.
    pub fn bind_at(lib_dir: &Utf8Path, caps: PdfGateCaps) -> Result<Self, DocLoadError> {
        let library_path = Pdfium::pdfium_platform_library_name_at_path(lib_dir.as_std_path());
        let canonical_path =
            library_path
                .canonicalize()
                .map_err(|source| DocLoadError::LibraryPath {
                    path: library_path,
                    source,
                })?;
        let mut owner = PDFIUM_OWNER
            .lock()
            .map_err(|_| DocLoadError::LibraryOwnerPoisoned)?;
        if let Some(bound) = owner.as_ref() {
            if bound.path != canonical_path {
                return Err(DocLoadError::LibraryAlreadyBound {
                    bound: bound.path.clone(),
                    requested: canonical_path,
                });
            }
            return Ok(Self {
                pdfium: Arc::clone(&bound.pdfium),
                caps,
            });
        }

        let bindings = Pdfium::bind_to_library(&canonical_path)?;
        let pdfium = Arc::new(Pdfium::new(bindings));
        *owner = Some(OwnedBinding {
            path: canonical_path,
            pdfium: Arc::clone(&pdfium),
        });
        Ok(Self { pdfium, caps })
    }

    /// The gate caps every load is screened under.
    #[must_use]
    pub fn caps(&self) -> &PdfGateCaps {
        &self.caps
    }
}

impl DocLoader for PdfiumDocLoader {
    type Error = DocLoadError;

    async fn load<B: BlobStore>(
        &self,
        bytes: Vec<u8>,
        blobs: &B,
    ) -> Result<LoadedDoc, DocLoadError> {
        // Gate, Layer0 store and parse are ordered by `screen_then_parse` rather
        // than here, so the order is held by that function's own tests instead
        // of by this comment (DES-171). `bytes` moves in, so pdfium cannot be
        // handed them ahead of the gate without an explicit clone. The native
        // library and its process-global are already live — set up in `bind_at` —
        // and that residency is not the hazard; reaching pdfium's parser is.
        //
        // Render + extract stay synchronous: `PdfDocument`/`PdfPage` are
        // FFI-backed handles into pdfium's process-global library state, so
        // nothing crosses an `.await` while holding one — every page's PNG bytes
        // + text are collected as owned `Vec<u8>`/`String` first, and only THEN
        // (after the document is dropped) do the per-page blob-store `.await`s run.
        let config = render_config();
        let screened = screen_then_parse(bytes, &self.caps, blobs, |b| {
            self.pdfium.load_pdf_from_byte_vec(b, None)
        })
        .await?;
        let raw_ref = screened.raw;
        let report = screened.report;
        let document = screened.parsed;
        let mut rendered = Vec::new();
        for (index, page) in document.pages().iter().enumerate() {
            let png = render_page_to_png(&page, &config)?;
            let text = extract_page_text(&page)?;
            rendered.push((index, png, text));
        }
        drop(document);

        let mut pages = Vec::with_capacity(rendered.len());
        for (index, png, text) in rendered {
            let image_ref = blobs.put(&png, "image/png").await?;
            pages.push(LoadedPage {
                index,
                image: image_ref,
                text,
            });
        }

        Ok(LoadedDoc {
            raw: raw_ref,
            pages,
            gate_warnings: report.warnings,
        })
    }
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use hylla_blob_fs::FsBlobStore;
    use pretty_assertions::assert_eq;
    use tempfile::TempDir;

    use super::*;

    use hylla_test_support::pdf::minimal_pdf_bytes;

    /// One loader per process: pdfium's bindings are a process-global that
    /// binds once, so tests sharing a process (`cargo test`) must share it.
    static LOADER: std::sync::OnceLock<PdfiumDocLoader> = std::sync::OnceLock::new();

    /// The bound loader, or `None` after the shared finder printed a SKIP line.
    fn pdfium_loader_or_skip(test: &str) -> Option<&'static PdfiumDocLoader> {
        let lib_dir = hylla_test_support::pdfium::pdfium_lib_dir_or_skip(test)?;
        let lib_dir = Utf8PathBuf::from_path_buf(lib_dir).expect("utf8 pdfium dir");
        Some(LOADER.get_or_init(|| {
            PdfiumDocLoader::bind_at(&lib_dir, crate::gate::shipped_caps())
                .expect("bind native pdfium library")
        }))
    }

    fn blob_store() -> (TempDir, FsBlobStore) {
        let dir = TempDir::new().expect("tempdir");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        (dir, FsBlobStore::new(root))
    }

    fn stored_entries(dir: &TempDir) -> usize {
        std::fs::read_dir(dir.path())
            .expect("read blob root")
            .count()
    }

    fn run<T>(future: impl Future<Output = T>) -> T {
        tokio::runtime::Runtime::new()
            .expect("build tokio runtime")
            .block_on(future)
    }

    /// A multi-page PDF written by a real PDF library, not by hand: an
    /// object-numbered xref, FlateDecode-compressed content streams, one page
    /// per entry of `page_texts`, in order.
    fn library_written_pdf(page_texts: &[&str]) -> Vec<u8> {
        use lopdf::{Document, Object, Stream, dictionary};

        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        });
        let mut kids = Vec::with_capacity(page_texts.len());
        for text in page_texts {
            // lopdf keeps a stream raw when deflate would not shrink it; the
            // balanced save/restore run gives it something to shrink.
            let mut content = Stream::new(
                dictionary! {},
                format!(
                    "{}BT /F1 14 Tf 20 300 Td ({text}) Tj ET",
                    "q Q\n".repeat(64)
                )
                .into_bytes(),
            );
            content.compress().expect("compress content stream");
            assert!(
                content.dict.has(b"Filter"),
                "fixture must carry a compressed stream"
            );
            let content_id = doc.add_object(content);
            let page_id = doc.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "Contents" => content_id,
                "MediaBox" => vec![0.into(), 0.into(), 612.into(), 400.into()],
                "Resources" => dictionary! { "Font" => dictionary! { "F1" => font_id } },
            });
            kids.push(page_id.into());
        }
        let count = i64::try_from(kids.len()).expect("page count fits i64");
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => kids,
                "Count" => count,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).expect("serialize fixture pdf");
        bytes
    }

    /// A clean document yields Layer0 raw bytes plus one rendered PNG and one
    /// text string per page, each page's text on that page and no other.
    #[test]
    fn pdfium_loads_a_real_pdf_into_page_images_and_page_text() {
        let Some(loader) =
            pdfium_loader_or_skip("pdfium_loads_a_real_pdf_into_page_images_and_page_text")
        else {
            return;
        };
        let (_dir, blobs) = blob_store();
        let first = "Hylla page one lossless ingestion";
        let second = "Hylla page two per-page text layer";

        let loaded = run(loader.load(library_written_pdf(&[first, second]), &blobs))
            .expect("load fixture pdf");

        assert_eq!(loaded.raw.content_type, "application/pdf");
        assert!(loaded.raw.byte_len > 0);
        assert!(loaded.gate_warnings.is_empty());
        assert_eq!(loaded.pages.len(), 2, "fixture has exactly two pages");
        for (index, page) in loaded.pages.iter().enumerate() {
            assert_eq!(page.index, index);
            assert_eq!(page.image.content_type, "image/png");
            assert!(page.image.byte_len > 0);
        }
        let texts: Vec<&str> = loaded.pages.iter().map(|p| p.text.trim()).collect();
        assert_eq!(texts, vec![first, second]);
    }

    /// The hand-built single-page fixture shared with the gate-order tests
    /// also loads, so those tests' clean control is a document pdfium accepts.
    #[test]
    fn pdfium_loads_the_hand_built_fixture() {
        let Some(loader) = pdfium_loader_or_skip("pdfium_loads_the_hand_built_fixture") else {
            return;
        };
        let (_dir, blobs) = blob_store();

        let loaded =
            run(loader.load(minimal_pdf_bytes("Hello Hylla"), &blobs)).expect("load fixture pdf");

        assert_eq!(loaded.pages.len(), 1);
        assert!(
            loaded.pages[0].text.contains("Hello Hylla"),
            "got: {:?}",
            loaded.pages[0].text
        );
    }

    /// The shared paged fixture reads back through the real loader one page
    /// per entry, its lines joined by pdfium's own line break and nothing
    /// else: a blank fixture line leaves no blank line in the text layer, and
    /// a page with no lines has no text.
    #[test]
    fn pdfium_reads_the_paged_fixture_line_by_line() {
        let Some(loader) = pdfium_loader_or_skip("pdfium_reads_the_paged_fixture_line_by_line")
        else {
            return;
        };
        let (_dir, blobs) = blob_store();
        let bytes = hylla_test_support::pdf::paged_pdf_bytes(&[
            &["First line.", "", "Second (2) line."],
            &[],
            &["Last page."],
        ]);

        let loaded = run(loader.load(bytes, &blobs)).expect("load the paged fixture");

        let texts: Vec<&str> = loaded.pages.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(
            texts,
            vec!["First line.\r\nSecond (2) line.", "", "Last page."]
        );
    }

    /// Hostile and malformed bytes die at the pure-Rust gate on the REAL
    /// loader: the typed gate error, and no Layer0 blob — which the gate-first
    /// order writes only after the gate passes and before pdfium parses.
    #[test]
    fn pdfium_loader_refuses_hostile_and_malformed_pdfs_at_the_gate() {
        let Some(loader) =
            pdfium_loader_or_skip("pdfium_loader_refuses_hostile_and_malformed_pdfs_at_the_gate")
        else {
            return;
        };
        let malformed = b"%PDF-1.4\nthis is not a real pdf body and has no xref".to_vec();
        let mut bomb_doc =
            lopdf::Document::load_mem(&library_written_pdf(&["bomb"])).expect("reload fixture");
        let mut bomb = lopdf::Stream::new(lopdf::dictionary! {}, vec![b'0'; 2 * 1024 * 1024]);
        bomb.compress().expect("compress bomb stream");
        bomb_doc.add_object(bomb);
        let mut bomb_bytes = Vec::new();
        bomb_doc.save_to(&mut bomb_bytes).expect("serialize bomb");

        // Control: handed straight to pdfium, the malformed bytes fail as a
        // pdfium error and the bomb parses, so only the gate yields the
        // outcomes asserted below.
        assert!(
            loader
                .pdfium
                .load_pdf_from_byte_vec(malformed.clone(), None)
                .is_err()
        );
        assert!(
            loader
                .pdfium
                .load_pdf_from_byte_vec(bomb_bytes.clone(), None)
                .is_ok()
        );

        let (dir, blobs) = blob_store();
        match run(loader.load(malformed, &blobs)) {
            Err(DocLoadError::Gate(PdfGateError::StructureInvalid(_))) => {}
            other => panic!("malformed pdf: expected the gate's StructureInvalid, got {other:?}"),
        }
        match run(loader.load(bomb_bytes, &blobs)) {
            Err(DocLoadError::Gate(PdfGateError::DecompressionBomb { .. })) => {}
            other => panic!("bomb pdf: expected the gate's DecompressionBomb, got {other:?}"),
        }
        assert_eq!(
            stored_entries(&dir),
            0,
            "Layer0 was written for a refused document"
        );
    }
}
