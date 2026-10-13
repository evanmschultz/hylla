//! The gate-before-parse chokepoint.
//!
//! The guarantee worth stating about the structural gate is an ORDER claim —
//! rejected bytes are never parsed — and an order cannot be held by prose, nor
//! by testing [`gate`] in isolation. This module owns the whole ordered
//! sequence so that one function carries it, and takes the parse step as a
//! caller-supplied closure so the order is observable by an executing test on a
//! machine with no native pdfium library: a recorder closure witnesses whether
//! the parser was reached at all.
//!
//! Bytes move IN by value, so a caller cannot hand the same bytes to a parser
//! ahead of this call without an explicit clone.

use hylla_storage::BlobStore;
use pdfium_render::prelude::PdfiumError;

use crate::gate::{GateReport, PdfGateCaps, gate};
use crate::loader::DocLoadError;

/// One screened load's output: Layer0 reference, whatever the parse step
/// produced, and the gate's non-fatal signals.
pub(crate) struct ScreenedLoad<T> {
    /// Layer0: content-addressed reference to the original bytes.
    pub(crate) raw: hylla_model::BlobRef,
    /// Whatever `parse` returned for these bytes.
    pub(crate) parsed: T,
    /// The gate's non-fatal signals for these bytes.
    pub(crate) report: GateReport,
}

/// Gate `bytes`, store Layer0, then parse — in that order, which is the whole
/// point of the function existing.
///
/// `parse` receives the bytes only after the gate returned `Ok`, so a rejection
/// short-circuits before the native parser — the attack surface — and before
/// any blob is written for a document we refuse.
///
/// # Errors
/// [`DocLoadError::Gate`] if the gate rejects, [`DocLoadError::Blob`] if Layer0
/// storage fails, [`DocLoadError::Pdfium`] if `parse` fails.
pub(crate) async fn screen_then_parse<B, F, T>(
    bytes: Vec<u8>,
    caps: &PdfGateCaps,
    blobs: &B,
    parse: F,
) -> Result<ScreenedLoad<T>, DocLoadError>
where
    B: BlobStore,
    F: FnOnce(Vec<u8>) -> Result<T, PdfiumError>,
{
    let report = gate(&bytes, caps)?;
    // `put` borrows, so the bytes still move into `parse` with no defensive clone.
    let raw = blobs.put(&bytes, "application/pdf").await?;
    let parsed = parse(bytes)?;
    Ok(ScreenedLoad {
        raw,
        parsed,
        report,
    })
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use camino::Utf8PathBuf;
    use hylla_blob_fs::FsBlobStore;
    use pretty_assertions::assert_eq;
    use tempfile::TempDir;

    use super::*;
    use crate::gate::PdfGateError;
    use hylla_test_support::pdf::minimal_pdf_bytes;

    /// Observation-only stand-in for pdfium's parser: counts entries so a test
    /// can assert the parser was, or was not, reached. Never used in
    /// production — the real parse is `Pdfium::load_pdf_from_byte_vec`.
    struct ParseRecorder {
        entries: Cell<usize>,
    }

    impl ParseRecorder {
        fn new() -> Self {
            Self {
                entries: Cell::new(0),
            }
        }

        fn record(&self, bytes: Vec<u8>) -> Result<usize, PdfiumError> {
            self.entries.set(self.entries.get() + 1);
            Ok(bytes.len())
        }

        fn entries(&self) -> usize {
            self.entries.get()
        }
    }

    fn blob_store() -> (TempDir, FsBlobStore) {
        let dir = TempDir::new().expect("tempdir");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        let store = FsBlobStore::new(root);
        (dir, store)
    }

    fn stored_entries(dir: &TempDir) -> usize {
        std::fs::read_dir(dir.path())
            .expect("read blob root")
            .count()
    }

    /// The ordering oracle: bytes the gate refuses must not reach the parser.
    /// A parse-then-gate ordering reds here on `entries`, whatever the prose says.
    #[tokio::test]
    async fn parser_is_never_entered_for_bytes_the_gate_rejects() {
        let (dir, blobs) = blob_store();
        let recorder = ParseRecorder::new();
        let bytes = minimal_pdf_bytes("Hostile");
        let caps = PdfGateCaps {
            max_file_bytes: 1,
            ..crate::gate::shipped_caps()
        };

        let result = screen_then_parse(bytes, &caps, &blobs, |b| recorder.record(b)).await;

        assert!(
            matches!(
                result,
                Err(DocLoadError::Gate(PdfGateError::TooLarge { .. }))
            ),
            "expected the gate's typed rejection, got a different outcome"
        );
        assert_eq!(
            recorder.entries(),
            0,
            "the parser was entered for bytes the gate rejects"
        );
        assert_eq!(
            stored_entries(&dir),
            0,
            "Layer0 was written for a document we refuse"
        );
    }

    /// Control for the oracle above: without it, zero entries would also be
    /// satisfied by a parse step that is never reachable at all.
    #[tokio::test]
    async fn parser_is_entered_once_for_bytes_the_gate_accepts() {
        let (dir, blobs) = blob_store();
        let recorder = ParseRecorder::new();
        let bytes = minimal_pdf_bytes("Hello Hylla");
        let expected_len = bytes.len();

        let screened = screen_then_parse(bytes, &crate::gate::shipped_caps(), &blobs, |b| {
            recorder.record(b)
        })
        .await
        .expect("clean pdf loads");

        assert_eq!(recorder.entries(), 1);
        assert_eq!(screened.parsed, expected_len);
        assert_eq!(screened.raw.content_type, "application/pdf");
        assert!(screened.report.warnings.is_empty());
        assert_eq!(stored_entries(&dir), 1, "Layer0 was not written");
    }
}
