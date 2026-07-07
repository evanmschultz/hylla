//! Layer1: render a PDF page to a lossless PNG image, ready for blob storage.
//!
//! Why PNG (matching the `set_target_width`/`set_maximum_height` config shape
//! verified live against `pdfium-render` 0.9.2 in `tech_apis.md`): rendered
//! page images are reference material the FE displays and a future re-OCR
//! pass may re-read, so lossless encoding avoids compounding artifacts
//! across repeated ingest runs of the same PDF.

use std::io::Cursor;

use image::ImageFormat;
use pdfium_render::prelude::{PdfPage, PdfRenderConfig};

use crate::loader::DocLoadError;

/// Target render width (pixels) every page is scaled to.
///
/// A fixed target keeps rendered page images comparably sized across a
/// corpus rather than proportional to each PDF's own page geometry (a
/// letter-size page and an A0 poster page both render at this width).
pub const RENDER_TARGET_WIDTH_PX: i32 = 2000;

/// Maximum render height (pixels) — bounds the scaled dimension pdfium
/// derives from `RENDER_TARGET_WIDTH_PX` plus the page's aspect ratio, so an
/// extreme aspect ratio can never produce an unbounded bitmap allocation.
pub const RENDER_MAXIMUM_HEIGHT_PX: i32 = 2000;

/// Builds the [`PdfRenderConfig`] every page in a document is rendered with.
///
/// Centralized so every page in a [`crate::loader::LoadedDoc`] is rendered
/// under the identical config — a prerequisite for the FE ever comparing
/// page image dimensions across a document.
pub fn render_config() -> PdfRenderConfig {
    PdfRenderConfig::new()
        .set_target_width(RENDER_TARGET_WIDTH_PX)
        .set_maximum_height(RENDER_MAXIMUM_HEIGHT_PX)
}

/// Renders `page` to PNG-encoded bytes using `config`.
///
/// Returns encoded bytes (not a file path) because the caller's very next
/// step is always a content-addressed `BlobStore::put`, which takes bytes
/// directly — writing to a temp file first would be a pointless extra I/O
/// round trip.
///
/// # Errors
/// Returns [`DocLoadError::Pdfium`] if pdfium fails to rasterize the page,
/// or [`DocLoadError::Image`] if PNG encoding of the resulting bitmap fails.
pub fn render_page_to_png(
    page: &PdfPage<'_>,
    config: &PdfRenderConfig,
) -> Result<Vec<u8>, DocLoadError> {
    let image = page.render_with_config(config)?.as_image()?;
    let mut buf = Cursor::new(Vec::new());
    image.write_to(&mut buf, ImageFormat::Png)?;
    Ok(buf.into_inner())
}
