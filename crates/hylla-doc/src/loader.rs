//! `DocLoader`: the port for lossless multimodal document ingestion
//! (SPEC §6.6.6 / `docs/archive/RUST_REWRITE_EVALUATION.md` "doc" subsystem).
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
//! Hostile input dies before the native parser: [`crate::gate`] screens raw
//! bytes in pure Rust and rejected bytes are never parsed, which is what keeps
//! pdfium — the attack surface — from ever seeing an adversarial document. The
//! native library itself is already bound and its process-global initialised
//! when the loader is constructed, so residency is outside the gate's reach.

use std::future::Future;

use camino::Utf8Path;
use hylla_storage::BlobStore;
use pdfium_render::prelude::*;

use crate::gate::{PdfGateCaps, PdfGateError, PdfGateWarning, gate};
use crate::render::{render_config, render_page_to_png};
use crate::text::extract_page_text;

/// The bblanchon `pdfium-binaries` release this workspace targets
/// (`chromium/7934`, matching `docs/DEPENDENCIES.md`), mac-arm64 asset.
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
    /// surface, is never handed an adversarial document (SPEC §12.24). See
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

/// The pdfium-backed [`DocLoader`]: PDF pages rendered/extracted via
/// `pdfium-render` 0.9.2.
pub struct PdfiumDocLoader {
    pdfium: Pdfium,
}

impl PdfiumDocLoader {
    /// Binds to the native pdfium dynamic library located at `lib_dir` (the
    /// directory containing `libpdfium.dylib`/`libpdfium.so`/`pdfium.dll`),
    /// per the `Pdfium::bind_to_library` + `pdfium_platform_library_name_at_path`
    /// pattern verified live against `pdfium-render` 0.9.2 in `tech_apis.md`.
    ///
    /// Takes an explicit `lib_dir` rather than reading an environment
    /// variable itself — `hylla-config` is the sole reader of `std::env`
    /// in this workspace; a caller (or a test) resolves the directory and
    /// passes it in.
    ///
    /// `Pdfium::new` sets a process-global `OnceCell`, so this succeeds at most
    /// once per process: on a second call `Pdfium::bind_to_library` sees the
    /// global already set and returns
    /// `PdfiumError::PdfiumLibraryBindingsAlreadyInitialized`, which `?`
    /// propagates before `Pdfium::new` is reached — a typed error, not a
    /// silent rebind. Both the bind and that global therefore happen here, at
    /// construction, before any PDF byte is read; the structural gate runs
    /// later, per load, and governs only what reaches the parser.
    ///
    /// # Errors
    /// Returns [`DocLoadError::Pdfium`] if no native library is found at
    /// `lib_dir` (typically `PdfiumError::LoadLibraryError`), or if this
    /// process already bound the library. See
    /// [`PDFIUM_MAC_ARM64_DOWNLOAD_URL`] for where to fetch the library.
    pub fn bind_at(lib_dir: &Utf8Path) -> Result<Self, DocLoadError> {
        let library_path = Pdfium::pdfium_platform_library_name_at_path(lib_dir.as_std_path());
        let bindings = Pdfium::bind_to_library(library_path)?;
        Ok(Self {
            pdfium: Pdfium::new(bindings),
        })
    }
}

impl DocLoader for PdfiumDocLoader {
    type Error = DocLoadError;

    async fn load<B: BlobStore>(
        &self,
        bytes: Vec<u8>,
        blobs: &B,
    ) -> Result<LoadedDoc, DocLoadError> {
        // Structural gate FIRST, on the raw bytes, before the parse and before
        // even the Layer0 store: a hostile PDF is rejected by pure-Rust lopdf, so
        // rejected bytes are never parsed and no blob is written for a doc we
        // refuse (SPEC §12.24). The native library and its process-global are
        // already live — they are set up in `bind_at` — and that residency is not
        // the hazard; reaching pdfium's parser is. Non-fatal warnings ride along
        // on `GateReport`.
        let report = gate(&bytes, &PdfGateCaps::default())?;

        // Layer0 next, before rendering: stores the document's original
        // bytes unmodified. `put` only borrows `bytes`, so this happens
        // before `bytes` is moved into pdfium below — no defensive clone.
        let raw_ref = blobs.put(&bytes, "application/pdf").await?;

        // Parse + render + extract entirely synchronously: `PdfDocument`/
        // `PdfPage` are FFI-backed handles into pdfium's process-global
        // library state, so nothing here crosses an `.await` boundary while
        // holding one — every page's PNG bytes + text are collected as
        // plain owned `Vec<u8>`/`String` first, and only THEN (after the
        // document is dropped) do the per-page blob-store `.await`s run.
        let config = render_config();
        let document = self.pdfium.load_pdf_from_byte_vec(bytes, None)?;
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

    /// Builds a minimal-but-valid single-page PDF (correct byte-offset
    /// `xref` table, not a fixed-offset guess) containing `body_text` as
    /// its page content stream. Written by hand here rather than vendored
    /// as a binary fixture so the exact bytes under test are visible in
    /// the diff.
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

    #[test]
    fn minimal_pdf_fixture_starts_with_the_pdf_header() {
        let bytes = minimal_pdf_bytes("Hello Hylla");
        assert!(bytes.starts_with(b"%PDF-1.4\n"));
        assert!(bytes.ends_with(b"%%EOF"));
    }

    /// The real end-to-end proof: bind the native pdfium library, load the
    /// hand-built fixture PDF, and assert Layer0/Layer1/Layer2 all landed.
    ///
    /// `#[ignore]`d (not silently skipped as a pass) because it requires the
    /// native pdfium dynamic library on disk, which this workspace does not
    /// vendor (see [`PDFIUM_MAC_ARM64_DOWNLOAD_URL`]). Run explicitly via
    /// `cargo nextest run -p hylla-doc --run-ignored ignored-only` with
    /// `HYLLA_PDFIUM_LIB_DIR` set to the extracted library's directory.
    #[test]
    #[ignore = "requires the native pdfium dynamic library on disk; download \
                PDFIUM_MAC_ARM64_DOWNLOAD_URL (or your platform's sibling asset), \
                extract it, and set HYLLA_PDFIUM_LIB_DIR to the extracted directory \
                before running with --run-ignored ignored-only"]
    fn pdfium_loads_a_real_pdf_into_all_three_layers() {
        let lib_dir = std::env::var("HYLLA_PDFIUM_LIB_DIR")
            .expect("HYLLA_PDFIUM_LIB_DIR must be set to run this ignored test");
        let lib_dir = Utf8PathBuf::from(lib_dir);

        let loader = PdfiumDocLoader::bind_at(&lib_dir).expect("bind native pdfium library");

        let runtime = tokio::runtime::Runtime::new().expect("build tokio runtime");
        runtime.block_on(async {
            let store_dir = TempDir::new().expect("tempdir");
            let root =
                Utf8PathBuf::from_path_buf(store_dir.path().to_path_buf()).expect("utf8 tempdir");
            let blobs = FsBlobStore::new(root);

            let pdf_bytes = minimal_pdf_bytes("Hello Hylla");
            let loaded = loader
                .load(pdf_bytes, &blobs)
                .await
                .expect("load fixture pdf");

            assert_eq!(loaded.raw.content_type, "application/pdf");
            assert!(loaded.raw.byte_len > 0);

            assert_eq!(loaded.pages.len(), 1, "fixture has exactly one page");
            let page = &loaded.pages[0];
            assert_eq!(page.index, 0);
            assert_eq!(page.image.content_type, "image/png");
            assert!(page.image.byte_len > 0);
            assert!(
                page.text.contains("Hello Hylla"),
                "expected extracted text to contain the page's content stream text, got: {:?}",
                page.text
            );
        });
    }
}
