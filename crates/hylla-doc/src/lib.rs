//! Lossless document ingestion (pdfium-backed) for Hylla.
//!
//! SPEC §6.6.6 / `docs/archive/RUST_REWRITE_EVALUATION.md` "doc" subsystem: a
//! document loads into three layers — Layer0 raw bytes, Layer1 per-page
//! rendered PNG, Layer2 per-page extracted text — behind the [`DocLoader`]
//! port, so downstream ingest code depends on that trait rather than on
//! `pdfium-render` directly. See [`loader`] for the full layer contract.

pub mod gate;
pub mod loader;
pub mod render;
mod screened;
pub mod split;
pub mod text;

pub use gate::{GateReport, PdfGateCaps, PdfGateCapsError, PdfGateError, PdfGateWarning, gate};
pub use loader::{
    DocLoadError, DocLoader, LoadedDoc, LoadedPage, PDFIUM_MAC_ARM64_DOWNLOAD_URL, PdfiumDocLoader,
};
pub use render::{
    RENDER_MAXIMUM_HEIGHT_PX, RENDER_TARGET_WIDTH_PX, render_config, render_page_to_png,
};
pub use split::{ProseSplit, split_prose};
pub use text::extract_page_text;
