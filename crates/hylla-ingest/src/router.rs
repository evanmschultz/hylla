//! Routes a walked file to its ingest pipeline by byte-addressability
//! (SPEC §6.6, dev decision 2026-06-01).
//!
//! Byte-addressable Tier-1 text/code formats share Båge's `ParserPort` (one
//! parser, round-trip editable — see [`crate::parser::FileParser`]).
//! Non-byte-addressable formats (PDF/EPUB today; docx/ipynb later) can't be
//! round-tripped by bage at all and stay on Hylla's own `DocLoader`
//! framework, landing read-only with `Position == nil` per §6.7.6.3. This
//! module is the single fork point between the two pipelines so neither
//! [`crate::walker`] nor a future ingest-pipeline unit has to re-derive the
//! byte-addressability rule.

use bage::parser::Lang;
use camino::Utf8Path;

/// Extensions that are non-byte-addressable and MUST be routed to the doc
/// pipeline before `Lang::for_path` ever sees them. `Lang::for_path` is
/// TOTAL (unrecognized extensions silently fall back to `Lang::Text`), so
/// without this early check a `.pdf`/`.epub` file would be misrouted into
/// bage's lossy line-per-block text fallback instead of the lossless
/// Layer0/1/2 `DocLoader` pipeline.
const DOC_ONLY_EXTENSIONS: &[&str] = &["pdf", "epub"];

/// Where a file's content should flow for structural ingest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Byte-addressable text/code — parses through bage's `ParserPort`
    /// ([`crate::parser::FileParser`]), carrying real locators usable by the
    /// GDD edit leg. Carries the [`Lang`] bage routed it to.
    Bage(Lang),
    /// Non-byte-addressable content bage cannot parse or round-trip —
    /// handled by `hylla-doc`'s `DocLoader` (Layer0 raw blob / Layer1 page
    /// images / Layer2 extracted text), landing with `Position == nil`.
    Doc,
}

/// Decides where `path`'s content should be ingested.
///
/// Never fails: `DOC_ONLY_EXTENSIONS` is checked first for the formats bage
/// can't handle at all, and everything else falls through to `Lang::for_path`,
/// which is itself total (worst case its `Text` fallback).
pub fn route(path: &Utf8Path) -> Route {
    if let Some(ext) = path.extension()
        && DOC_ONLY_EXTENSIONS
            .iter()
            .any(|doc_ext| doc_ext.eq_ignore_ascii_case(ext))
    {
        return Route::Doc;
    }
    Route::Bage(Lang::for_path(path.as_str()))
}

/// The parser language `node`'s source file was routed to at ingest — the key
/// its per-language unit rules are looked up under. `None` when the node has no
/// source file or its file belongs to the doc pipeline, which no parser
/// language declares.
pub fn node_language(node: &hylla_model::NodeCore) -> Option<&'static str> {
    match route(&node.locator.as_ref()?.file_path) {
        Route::Bage(lang) => Some(lang.name()),
        Route::Doc => None,
    }
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;

    use super::*;

    #[test]
    fn pdf_and_epub_route_to_doc_pipeline_not_bage_text_fallback() {
        assert_eq!(route(&Utf8PathBuf::from("paper.pdf")), Route::Doc);
        assert_eq!(route(&Utf8PathBuf::from("book.EPUB")), Route::Doc);
    }

    #[test]
    fn recognized_code_extension_routes_to_bage_with_correct_lang() {
        assert_eq!(
            route(&Utf8PathBuf::from("src/lib.rs")),
            Route::Bage(Lang::Rust)
        );
        assert_eq!(
            route(&Utf8PathBuf::from("config.json")),
            Route::Bage(Lang::Json)
        );
    }

    #[test]
    fn unrecognized_extension_falls_back_to_bage_text_lang() {
        assert_eq!(
            route(&Utf8PathBuf::from("notes.txt")),
            Route::Bage(Lang::Text)
        );
    }
}
