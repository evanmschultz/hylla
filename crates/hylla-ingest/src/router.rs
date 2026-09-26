//! Routes a walked file to its ingest pipeline by byte-addressability
//! (SPEC §6.6), or to NO pipeline when Hylla cannot parse it (SPEC INV-218).
//!
//! Byte-addressable Tier-1 text/code formats share Båge's `ParserPort` (one
//! parser, round-trip editable — see [`crate::parser::FileParser`]).
//! Non-byte-addressable formats (PDF today) can't be round-tripped by bage at
//! all and stay on Hylla's own `DocLoader` framework, landing read-only with
//! `Position == nil` per §6.7.6.3. This module is the single fork point
//! between the pipelines AND the single place a format is declared
//! unparseable, so no caller re-derives either rule.

use bage::parser::Lang;
use camino::Utf8Path;

/// Extensions that are non-byte-addressable and MUST be routed to the doc
/// pipeline before `Lang::for_path` ever sees them: `Lang::for_path` is total,
/// so a `.pdf` would otherwise read as its plain-text catch-all.
const DOC_ONLY_EXTENSIONS: &[&str] = &["pdf"];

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

impl Route {
    /// The kind name a type's `covers` list and a refusal use: the parser
    /// language, or the document format.
    #[must_use]
    pub fn kind_name(self, path: &Utf8Path) -> String {
        match self {
            Self::Bage(lang) => lang.name().to_owned(),
            Self::Doc => format_of(path),
        }
    }
}

/// Decides where `path`'s content should be ingested, or `None` when Hylla has
/// no parse route for it. `None` is never a fallback to plain text: the caller
/// refuses the whole ingest.
///
/// EPUB has no route: the only document loader reads PDF.
#[must_use]
pub fn route(path: &Utf8Path) -> Option<Route> {
    if let Some(ext) = path.extension()
        && DOC_ONLY_EXTENSIONS
            .iter()
            .any(|doc_ext| doc_ext.eq_ignore_ascii_case(ext))
    {
        return Some(Route::Doc);
    }
    match Lang::for_path(path.as_str()) {
        Lang::Text => plain_text_route(path),
        lang => Some(Route::Bage(lang)),
    }
}

/// THE PLAIN-TEXT DECISION, in one place so it can be replaced whole.
///
/// bage sends every file it has no grammar for to `Lang::Text` — a `.txt`, a
/// `.jl`, a `LICENSE` alike — so Hylla cannot tell a real text file from an
/// unsupported format without restating bage's table. Until that is ruled,
/// every `Lang::Text` file is unsupported and refuses the ingest (INV-218: no
/// plain-text fallback for an unsupported format).
fn plain_text_route(_path: &Utf8Path) -> Option<Route> {
    None
}

/// The format name a refusal groups an unparseable file under: its lowercase
/// extension, or `no extension` for a file without one.
#[must_use]
pub fn format_of(path: &Utf8Path) -> String {
    match path.file_name().and_then(|name| {
        let dot = name.rfind('.')?;
        (dot > 0).then(|| name[dot + 1..].to_ascii_lowercase())
    }) {
        Some(ext) if !ext.is_empty() => ext,
        _ => "no extension".to_owned(),
    }
}

/// The parser language `node`'s source file was routed to at ingest — the key
/// its per-language unit rules are looked up under. `None` when the node has no
/// source file, or its file belongs to the doc pipeline or to no pipeline.
pub fn node_language(node: &hylla_model::NodeCore) -> Option<&'static str> {
    match route(&node.locator.as_ref()?.file_path)? {
        Route::Bage(lang) => Some(lang.name()),
        Route::Doc => None,
    }
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;

    use super::*;

    fn at(path: &str) -> Option<Route> {
        route(&Utf8PathBuf::from(path))
    }

    #[test]
    fn pdf_routes_to_doc_pipeline_not_bage_text_fallback() {
        assert_eq!(at("paper.pdf"), Some(Route::Doc));
        assert_eq!(at("paper.PDF"), Some(Route::Doc));
    }

    #[test]
    fn recognized_code_extension_routes_to_bage_with_correct_lang() {
        assert_eq!(at("src/lib.rs"), Some(Route::Bage(Lang::Rust)));
        assert_eq!(at("config.json"), Some(Route::Bage(Lang::Json)));
        assert_eq!(at("README.md"), Some(Route::Bage(Lang::Markdown)));
        assert_eq!(at("Makefile"), Some(Route::Bage(Lang::Makefile)));
    }

    #[test]
    fn unrecognized_extension_has_no_route() {
        for path in [
            "solver.jl",
            "page.mdx",
            "styles.scss",
            "LICENSE",
            "Justfile",
        ] {
            assert_eq!(at(path), None, "{path} was given a route");
        }
    }

    #[test]
    fn epub_has_no_route_until_books_land() {
        assert_eq!(at("book.epub"), None);
        assert_eq!(at("book.EPUB"), None);
    }

    /// The plain-text fork's pins, grouped so a ruling flips them together.
    mod plain_text {
        use super::*;

        #[test]
        fn a_txt_file_has_no_route() {
            assert_eq!(at("notes.txt"), None);
        }

        #[test]
        fn an_extensionless_file_has_no_route() {
            assert_eq!(at("NOTICE"), None);
        }
    }

    #[test]
    fn format_names_group_by_lowercase_extension() {
        assert_eq!(format_of(Utf8Path::new("a/solver.JL")), "jl");
        assert_eq!(format_of(Utf8Path::new("LICENSE")), "no extension");
        assert_eq!(format_of(Utf8Path::new(".envrc")), "no extension");
    }
}
