//! Layer2: per-page extracted text, via `PdfPage::text()?.all()`.

use pdfium_render::prelude::PdfPage;

use crate::loader::DocLoadError;

/// Extracts the full plain-text content of `page`.
///
/// `PdfPageText::all()` (verified live against `pdfium-render` 0.9.2 in
/// `tech_apis.md`) concatenates every text run on the page in document
/// order — the right default for lossless-but-linear per-page text;
/// layout-aware extraction (columns/tables) is out of scope for this port.
///
/// # Errors
/// Returns [`DocLoadError::Pdfium`] if pdfium cannot build a text object for
/// `page` (`PdfPage::text()` itself fails).
pub fn extract_page_text(page: &PdfPage<'_>) -> Result<String, DocLoadError> {
    Ok(page.text()?.all())
}
