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
    /// A file Hylla has no parser for, split as plain text because THIS
    /// ingest declared the opt-in (DL-386). Never reached without it.
    PlainText,
    /// A `.jsonl` file: one JSON value per line, one record node per line.
    Jsonl,
    /// An env template, `.env.example`: one entry node per variable
    /// (DL-386 item 4).
    EnvTemplate,
}

impl Route {
    /// The kind name a type's `covers` list and a refusal use: the parser
    /// language, the document format, or the text route's own name.
    #[must_use]
    pub fn kind_name(self, path: &Utf8Path) -> String {
        match self {
            Self::Bage(lang) => lang.name().to_owned(),
            Self::Doc => format_of(path),
            Self::PlainText => crate::builder::plain::PLAIN_TEXT_LABEL.to_owned(),
            Self::Jsonl => JSONL_EXTENSION.to_owned(),
            Self::EnvTemplate => ENV_TEMPLATE_FORMAT.to_owned(),
        }
    }
}

/// The extension the one-record-per-line rule routes.
const JSONL_EXTENSION: &str = "jsonl";

/// The format name an env template is covered and refused under.
const ENV_TEMPLATE_FORMAT: &str = "dotenv";

/// Decides where `path`'s content should be ingested, or `None` when Hylla has
/// no parse route for it. `None` is never a fallback to plain text: the caller
/// refuses the whole ingest, unless the ingest declared the plain-text opt-in
/// ([`route_declared`]).
///
/// EPUB has no route: the only document loader reads PDF.
#[must_use]
pub fn route(path: &Utf8Path) -> Option<Route> {
    route_declared(path, false)
}

/// [`route`] under this ingest's declaration: with `plain_text`, a file Hylla
/// has no parser for is split as plain text instead of refusing.
///
/// Only the declaration decides: whether the bytes are really text is checked
/// when they are read, and a file that is not refuses by name.
#[must_use]
pub fn route_declared(path: &Utf8Path, plain_text: bool) -> Option<Route> {
    // The walk already leaves every env file out; refusing them here too
    // means no caller that routes a path itself, under any opt-in, can hand
    // their secrets to a builder.
    if hylla_model::is_never_ingested(path) {
        return None;
    }
    if path.file_name() == Some(crate::not_read::NotReadReason::ENV_TEMPLATE_NAME) {
        return Some(Route::EnvTemplate);
    }
    if let Some(ext) = path.extension() {
        if DOC_ONLY_EXTENSIONS
            .iter()
            .any(|doc_ext| doc_ext.eq_ignore_ascii_case(ext))
        {
            return Some(Route::Doc);
        }
        if ext.eq_ignore_ascii_case(JSONL_EXTENSION) {
            return Some(Route::Jsonl);
        }
    }
    match Lang::for_path(path.as_str()) {
        Lang::Text => plain_text.then_some(Route::PlainText),
        lang => Some(Route::Bage(lang)),
    }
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
        Route::Doc | Route::PlainText | Route::Jsonl | Route::EnvTemplate => None,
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

        /// The opt-in reaches exactly the files that would otherwise refuse:
        /// a parsed language, a document and a `.jsonl` keep their own route.
        #[test]
        fn the_opt_in_routes_only_files_with_no_parser() {
            let declared = |path: &str| route_declared(Utf8Path::new(path), true);
            for path in ["notes.txt", "NOTICE", "solver.jl", "page.mdx", "book.epub"] {
                assert_eq!(declared(path), Some(Route::PlainText), "{path}");
                assert_eq!(at(path), None, "{path} routes with no opt-in");
            }
            assert_eq!(declared("src/lib.rs"), Some(Route::Bage(Lang::Rust)));
            assert_eq!(declared("README.md"), Some(Route::Bage(Lang::Markdown)));
            assert_eq!(declared("paper.pdf"), Some(Route::Doc));
            assert_eq!(declared("rows.jsonl"), Some(Route::Jsonl));
        }

        /// No env file routes anywhere, with or without the opt-in: a
        /// `.env.<suffix>` name whose suffix is a parsed extension (`.json`,
        /// `.yml`, `.pdf`, `.jsonl`) would otherwise take that route.
        #[test]
        fn the_opt_in_never_reaches_an_env_file() {
            for path in [
                "prod.env",
                "config/app.ENV",
                ".env",
                ".env.local",
                "web/.ENV.Production",
                ".env.json",
                ".env.yml",
                ".env.ts",
                ".env.pdf",
                ".env.jsonl",
                ".env.Example",
            ] {
                for plain_text in [false, true] {
                    assert_eq!(
                        route_declared(Utf8Path::new(path), plain_text),
                        None,
                        "{path} plain_text={plain_text}"
                    );
                }
            }
        }
    }

    /// An env template is ingested by its own declared rule, with or without
    /// the opt-in; no other env file routes, and the template's name is exact.
    #[test]
    fn an_env_template_routes_by_name_and_env_never_does() {
        for plain_text in [false, true] {
            let declared = |path: &str| route_declared(Utf8Path::new(path), plain_text);
            assert_eq!(declared(".env.example"), Some(Route::EnvTemplate));
            assert_eq!(declared("svc/.env.example"), Some(Route::EnvTemplate));
            assert_eq!(declared(".env"), None, "plain_text={plain_text}");
            assert_eq!(declared("svc/.ENV"), None, "plain_text={plain_text}");
        }
        assert_eq!(
            Route::EnvTemplate.kind_name(Utf8Path::new(".env.example")),
            "dotenv"
        );
    }

    /// `.jsonl` is a declared file rule, on with or without any opt-in.
    #[test]
    fn jsonl_routes_one_record_per_line_without_an_opt_in() {
        assert_eq!(at("data/rows.jsonl"), Some(Route::Jsonl));
        assert_eq!(at("ROWS.JSONL"), Some(Route::Jsonl));
        assert_eq!(Route::Jsonl.kind_name(Utf8Path::new("rows.jsonl")), "jsonl");
        assert_eq!(
            Route::PlainText.kind_name(Utf8Path::new("notes.txt")),
            "plain-text"
        );
    }

    #[test]
    fn format_names_group_by_lowercase_extension() {
        assert_eq!(format_of(Utf8Path::new("a/solver.JL")), "jl");
        assert_eq!(format_of(Utf8Path::new("LICENSE")), "no extension");
        assert_eq!(format_of(Utf8Path::new(".envrc")), "no extension");
    }
}
