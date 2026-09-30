//! The whole-ingest refusals raised on what a walk FOUND, before any write
//! (DL-383 item 3, SPEC INV-218): a file Hylla cannot parse, code in a
//! language the settings do not declare, and a kind the declared artifact type
//! does not cover.
//!
//! Each message is short and plain — one line per format or kind, naming a
//! file and the fix. The full file lists travel in the data, for a caller that
//! asks.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use camino::Utf8PathBuf;
use hylla_model::{Splitter, TypeSplit};

use crate::split::SplitSize;

/// Why a format cannot be parsed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UnparseableReason {
    /// Hylla has no parser for this format. Not user-configurable.
    NotSupported,
    /// Hylla parses this format only with a reader this ingest was not given.
    NeedsReader {
        /// The setting that supplies the reader.
        setting: String,
    },
}

/// Every file of one format this ingest cannot parse.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct UnparseableFormat {
    /// Lowercase extension, or `no extension`.
    pub format: String,
    /// Why it cannot be parsed.
    pub reason: UnparseableReason,
    /// Every such file, root-relative, in path order.
    pub files: Vec<Utf8PathBuf>,
}

/// The walk found files Hylla cannot parse, so the whole ingest refuses.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, serde::Serialize)]
pub struct Unparseable {
    /// One entry per format, in format order.
    pub formats: Vec<UnparseableFormat>,
    /// What the walk left out before routing, so the refusal hides nothing.
    pub not_read: crate::not_read::NotRead,
    /// The declaration that splits unsupported text files as plain text
    /// instead of refusing (DL-386 item 1); `None` when every file here needs
    /// a reader, which no text split can stand in for.
    pub plain_text_opt_in: Option<&'static str>,
}

/// The setting that binds the PDF reader.
pub const PDF_READER_SETTING: &str = "doc.pdfium_lib_path";

/// The per-ingest declaration that opts into the plain-text split, spelled as
/// every route declares it.
pub const PLAIN_TEXT_OPT_IN: &str = "plain_text";

/// Text-route files that cannot be built as their route, found by reading
/// them before any write. The whole ingest refuses.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub struct TextRouteRefusal {
    /// One failure per file, in path order.
    pub failures: Vec<crate::builder::plain::TextRouteError>,
}

impl fmt::Display for TextRouteRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Hylla cannot read {} as declared. Nothing was ingested.",
            files(self.failures.len())
        )?;
        for failure in &self.failures {
            write!(f, "\n- {failure}")?;
        }
        f.write_str("\nFix the file, or add it to this call's ignore list.")
    }
}

/// The ingest declared the plain-text split but no split size, so there is
/// nothing to cut at. The caller's to fix: declare a size, or drop the
/// opt-in. Raised before any write.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, serde::Serialize)]
#[error(
    "{} routed to the plain-text split, which cuts at the declared split size, and none is declared: declare `split_max_chars` for this ingest or `ingest.split.max_chars` globally. Nothing was ingested.",
    files_are(.files.len())
)]
pub struct PlainTextNeedsSplitSize {
    /// Every file the plain-text route reached, in path order.
    pub files: Vec<Utf8PathBuf>,
}

/// `1 file is` / `3 files are`.
fn files_are(n: usize) -> String {
    if n == 1 {
        "1 file is".to_owned()
    } else {
        format!("{n} files are")
    }
}

impl Unparseable {
    /// Groups `unsupported` and `need_reader` by format; `None` when both are
    /// empty.
    #[must_use]
    pub fn from_files(unsupported: &[Utf8PathBuf], need_reader: &[Utf8PathBuf]) -> Option<Self> {
        let mut by_format: BTreeMap<(String, bool), Vec<Utf8PathBuf>> = BTreeMap::new();
        for (paths, reader) in [(unsupported, false), (need_reader, true)] {
            for path in paths {
                by_format
                    .entry((crate::router::format_of(path), reader))
                    .or_default()
                    .push(path.clone());
            }
        }
        if by_format.is_empty() {
            return None;
        }
        let plain_text_opt_in = (!unsupported.is_empty()).then_some(PLAIN_TEXT_OPT_IN);
        let formats = by_format
            .into_iter()
            .map(|((format, reader), mut files)| {
                files.sort();
                UnparseableFormat {
                    format,
                    reason: if reader {
                        UnparseableReason::NeedsReader {
                            setting: PDF_READER_SETTING.to_owned(),
                        }
                    } else {
                        UnparseableReason::NotSupported
                    },
                    files,
                }
            })
            .collect();
        Some(Self {
            formats,
            not_read: crate::not_read::NotRead::default(),
            plain_text_opt_in,
        })
    }

    /// This refusal, naming what the walk also left out.
    #[must_use]
    pub fn with_not_read(mut self, not_read: crate::not_read::NotRead) -> Self {
        self.not_read = not_read;
        self
    }

    fn file_count(&self) -> usize {
        self.formats.iter().map(|f| f.files.len()).sum()
    }
}

/// `1 file` / `3 files`.
fn files(n: usize) -> String {
    if n == 1 {
        "1 file".to_owned()
    } else {
        format!("{n} files")
    }
}

/// The ignore pattern that removes every file of `format`.
fn ignore_pattern(format: &UnparseableFormat) -> String {
    if format.format == "no extension" {
        format.files[0]
            .file_name()
            .map_or_else(|| format.files[0].to_string(), str::to_owned)
    } else {
        format!("*.{}", format.format)
    }
}

impl fmt::Display for Unparseable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Hylla cannot parse {}. Nothing was ingested.",
            files(self.file_count())
        )?;
        for format in &self.formats {
            let label = if format.format == "no extension" {
                format.format.clone()
            } else {
                format!(".{}", format.format)
            };
            write!(
                f,
                "\n- {label}: {}, e.g. {}. ",
                files(format.files.len()),
                format.files[0]
            )?;
            match &format.reason {
                UnparseableReason::NotSupported => write!(
                    f,
                    "Not supported. Open an issue, or add `{}` to this call's ignore list.",
                    ignore_pattern(format)
                )?,
                UnparseableReason::NeedsReader { setting } => write!(
                    f,
                    "Needs a reader. Set `{setting}`, or add `{}` to this call's ignore list.",
                    ignore_pattern(format)
                )?,
            }
        }
        if let Some(flag) = self.plain_text_opt_in {
            write!(
                f,
                "\nOr split the unsupported text files as plain text, a weaker result: declare `{flag}` on this call."
            )?;
        }
        if !self.not_read.is_empty() {
            write!(f, "\n{}", self.not_read)?;
        }
        Ok(())
    }
}

/// Every walked file of one language the settings do not declare.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct UnsupportedLanguageFiles {
    /// Parser language name.
    pub language: String,
    /// The lowercase extensions those files carry, in order.
    pub formats: Vec<String>,
    /// Every such file, root-relative, in path order.
    pub files: Vec<Utf8PathBuf>,
}

/// The walk found code in a language the settings do not declare, so the
/// whole ingest refuses before any write: no unit rule says what its nodes
/// are and no server is declared to resolve its edges, so a graph of it would
/// be one Hylla cannot stand behind.
///
/// The supported set is the declaration itself, so a user who declares a
/// language's unit rules and server makes it ingest; nothing here names one.
///
/// An EMPTY declaration is not "no restriction": it cannot say which code is
/// supported, so every code file refuses and `supported` is empty. Documents
/// and config, which carry no cross-file edges, still pass it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, serde::Serialize)]
pub struct UnsupportedLanguage {
    /// One entry per undeclared language, in language order.
    pub languages: Vec<UnsupportedLanguageFiles>,
    /// The declared code languages, in name order. Empty when none is declared.
    pub supported: Vec<String>,
}

/// Whether bage's `language` is code rather than a document or config
/// format. An unknown name is code, so a doubt refuses.
fn is_code(language: &str) -> bool {
    use bage::parser::Lang;
    !matches!(
        Lang::from_name(&language.to_ascii_lowercase()),
        Some(
            Lang::Markdown
                | Lang::Text
                | Lang::Json
                | Lang::Yaml
                | Lang::Toml
                | Lang::Xml
                | Lang::Makefile
        )
    )
}

impl UnsupportedLanguage {
    /// The refusal for every `(language, path)` whose language `servers` does
    /// not declare — or, when `servers` declares no language at all, for every
    /// code file; `None` when there is none.
    #[must_use]
    pub fn from_files<'a>(
        found: impl IntoIterator<Item = (&'a str, &'a Utf8PathBuf)>,
        servers: &crate::lsp::detect::LanguageServers,
    ) -> Option<Self> {
        let declared = servers.declares_languages();
        let mut by_language: BTreeMap<String, Vec<Utf8PathBuf>> = BTreeMap::new();
        for (language, path) in found {
            let refused = if declared {
                !servers.is_declared(language)
            } else {
                is_code(language)
            };
            if refused {
                by_language
                    .entry(language.to_ascii_lowercase())
                    .or_default()
                    .push(path.clone());
            }
        }
        if by_language.is_empty() {
            return None;
        }
        let languages = by_language
            .into_iter()
            .map(|(language, mut files)| {
                files.sort();
                let formats: BTreeSet<String> =
                    files.iter().map(|f| crate::router::format_of(f)).collect();
                UnsupportedLanguageFiles {
                    language,
                    formats: formats.into_iter().collect(),
                    files,
                }
            })
            .collect();
        Some(Self {
            languages,
            supported: servers.code_languages(),
        })
    }
}

impl fmt::Display for UnsupportedLanguage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.languages.iter().map(|l| l.files.len()).sum();
        write!(
            f,
            "Hylla does not ingest {}: not a supported code language. Nothing was ingested.",
            files(count)
        )?;
        let mut patterns = Vec::new();
        for language in &self.languages {
            let labels: Vec<String> = language
                .formats
                .iter()
                .map(|x| {
                    if x == "no extension" {
                        x.clone()
                    } else {
                        format!(".{x}")
                    }
                })
                .collect();
            write!(
                f,
                "\n- {} ({}): {}, e.g. {}.",
                language.language,
                labels.join(", "),
                files(language.files.len()),
                language.files[0]
            )?;
            for format in &language.formats {
                let format = UnparseableFormat {
                    format: format.clone(),
                    reason: UnparseableReason::NotSupported,
                    files: language.files.clone(),
                };
                patterns.push(format!("`{}`", ignore_pattern(&format)));
            }
        }
        if self.supported.is_empty() {
            f.write_str(
                "\nNo code languages are declared in settings.db, so no code ingests.\
                 \nRestore a shipped one with `hylla settings reset \
                 unit_language_rules/<language>`, e.g. `unit_language_rules/rust`.",
            )?;
        } else {
            write!(
                f,
                "\nSupported code languages: {}.",
                self.supported.join(", ")
            )?;
        }
        write!(
            f,
            "\nAdd {} to this call's ignore list, or declare the language's unit rules and server.",
            patterns.join(", ")
        )
    }
}

/// The artifact type an ingest declared: the kinds it covers and the break
/// points it declares (DL-395 item 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactTypeCover {
    /// The type's name.
    pub name: String,
    /// Language and format names this type covers.
    pub covers: BTreeSet<String>,
    /// The splitter and size the type's content is cut under.
    pub split: TypeSplit,
}

/// The ingest would cut content at a size its declared type does not declare.
/// Raised before any write: the type and this ingest's split are checked
/// together, and neither silently wins.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, serde::Serialize)]
#[error(
    "Type \"{artifact_type}\" declares {splitter} at {type_chars} chars, and this ingest would split at {ingest_chars} chars. Nothing was ingested.\nDeclare {ingest_chars} on the type, or split this ingest at {type_chars}: `split_max_chars` for this ingest, or `ingest.split.max_chars` globally."
)]
pub struct TypeSplitMismatch {
    /// The declared type.
    pub artifact_type: String,
    /// The splitter the type declares.
    pub splitter: Splitter,
    /// The size the type declares.
    pub type_chars: usize,
    /// The size this ingest resolved.
    pub ingest_chars: usize,
}

impl ArtifactTypeCover {
    /// Refuses unless the size this ingest cuts at is the type's.
    ///
    /// `ingest` is `None` for an ingest that cuts nothing — one that embeds
    /// nothing, or whose declared fallback rejects over-size content — and
    /// there is then no size to disagree with.
    ///
    /// # Errors
    /// [`TypeSplitMismatch`] naming both sizes.
    pub fn check_split(&self, ingest: Option<SplitSize>) -> Result<(), TypeSplitMismatch> {
        match ingest {
            Some(size) if size.chars() != self.split.max_chars.get() => Err(TypeSplitMismatch {
                artifact_type: self.name.clone(),
                splitter: self.split.splitter,
                type_chars: self.split.max_chars.get(),
                ingest_chars: size.chars(),
            }),
            _ => Ok(()),
        }
    }
}

/// One kind the declared type does not cover.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct UncoveredKind {
    /// Language or format name.
    pub kind: String,
    /// Every file of that kind, in path order.
    pub files: Vec<Utf8PathBuf>,
}

/// The walk found kinds the declared artifact type does not cover.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, serde::Serialize)]
pub struct TypeDoesNotCover {
    /// The declared type.
    pub artifact_type: String,
    /// Every uncovered kind, in kind order.
    pub uncovered: Vec<UncoveredKind>,
}

impl ArtifactTypeCover {
    /// Refuses unless every `(path, kind)` is covered.
    ///
    /// # Errors
    /// [`TypeDoesNotCover`] naming every uncovered kind and its files.
    pub fn check<'a>(
        &self,
        found: impl IntoIterator<Item = (&'a Utf8PathBuf, String)>,
    ) -> Result<(), TypeDoesNotCover> {
        let mut uncovered: BTreeMap<String, Vec<Utf8PathBuf>> = BTreeMap::new();
        for (path, kind) in found {
            if !self.covers.contains(&kind) {
                uncovered.entry(kind).or_default().push(path.clone());
            }
        }
        if uncovered.is_empty() {
            return Ok(());
        }
        Err(TypeDoesNotCover {
            artifact_type: self.name.clone(),
            uncovered: uncovered
                .into_iter()
                .map(|(kind, mut files)| {
                    files.sort();
                    UncoveredKind { kind, files }
                })
                .collect(),
        })
    }
}

impl fmt::Display for TypeDoesNotCover {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Type \"{}\" does not cover what this ingest found. Nothing was ingested.",
            self.artifact_type
        )?;
        for kind in &self.uncovered {
            write!(
                f,
                "\n- {}: {}, e.g. {}.",
                kind.kind,
                files(kind.files.len()),
                kind.files[0]
            )?;
        }
        f.write_str("\nUse a type that covers them, or add them to this call's ignore list.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(raw: &[&str]) -> Vec<Utf8PathBuf> {
        raw.iter().map(Utf8PathBuf::from).collect()
    }

    #[test]
    fn the_refusal_names_what_the_walk_left_out() {
        let mut not_read = crate::not_read::NotRead::default();
        not_read.push(
            crate::not_read::NotReadReason::NeverIngested,
            Utf8PathBuf::from(".env"),
        );
        let refusal = Unparseable::from_files(&paths(&["a.jl"]), &[])
            .expect("refusal")
            .with_not_read(not_read);
        let text = refusal.to_string();
        assert!(
            text.ends_with(
                "\nNot read: 1 file.\n- Never ingested (may hold secrets): 1 file: `.env`."
            ),
            "{text}"
        );
        let json = serde_json::to_value(&refusal).expect("serializes");
        assert_eq!(
            json["not_read"]["groups"][0]["reason"], "never_ingested",
            "{json}"
        );
    }

    #[test]
    fn groups_by_format_and_names_a_file_and_the_fix() {
        let refusal = Unparseable::from_files(
            &paths(&["b/solver.jl", "a.jl", "LICENSE"]),
            &paths(&["paper.pdf"]),
        )
        .expect("refusal");
        assert_eq!(
            refusal.to_string(),
            "Hylla cannot parse 4 files. Nothing was ingested.\n\
             - .jl: 2 files, e.g. a.jl. Not supported. Open an issue, or add `*.jl` to this \
             call's ignore list.\n\
             - no extension: 1 file, e.g. LICENSE. Not supported. Open an issue, or add \
             `LICENSE` to this call's ignore list.\n\
             - .pdf: 1 file, e.g. paper.pdf. Needs a reader. Set `doc.pdfium_lib_path`, or add \
             `*.pdf` to this call's ignore list.\n\
             Or split the unsupported text files as plain text, a weaker result: declare \
             `plain_text` on this call."
        );
        assert_eq!(refusal.formats[0].files, paths(&["a.jl", "b/solver.jl"]));
        let json = serde_json::to_value(&refusal).expect("serializes");
        assert_eq!(json["plain_text_opt_in"], "plain_text", "{json}");
    }

    /// A refusal holding only documents that need a reader offers no text
    /// split: none can stand in for a reader.
    #[test]
    fn a_reader_only_refusal_names_no_plain_text_opt_in() {
        let refusal = Unparseable::from_files(&[], &paths(&["paper.pdf"])).expect("refusal");
        assert_eq!(refusal.plain_text_opt_in, None);
        assert!(!refusal.to_string().contains("plain_text"), "{refusal}");
    }

    fn declared_languages() -> crate::lsp::detect::LanguageServers {
        crate::lsp::detect::LanguageServers::new([]).with_language_requirements([
            ("rust".to_owned(), true),
            ("go".to_owned(), true),
            ("markdown".to_owned(), false),
        ])
    }

    /// Code in an undeclared language refuses, grouped by language, naming
    /// its extensions, a file, the declared code languages and the fix.
    #[test]
    fn an_undeclared_language_refuses_naming_the_supported_set() {
        let found = paths(&["src/b.h", "src/a.c", "App.cs", "lib.rs", "README.md"]);
        let languages = ["c", "c", "csharp", "rust", "markdown"];
        let refusal = UnsupportedLanguage::from_files(
            languages.iter().copied().zip(found.iter()),
            &declared_languages(),
        )
        .expect("c and csharp are undeclared");
        assert_eq!(
            refusal.to_string(),
            "Hylla does not ingest 3 files: not a supported code language. Nothing was ingested.\n\
             - c (.c, .h): 2 files, e.g. src/a.c.\n\
             - csharp (.cs): 1 file, e.g. App.cs.\n\
             Supported code languages: go, rust.\n\
             Add `*.c`, `*.h`, `*.cs` to this call's ignore list, or declare the language's \
             unit rules and server."
        );
        let json = serde_json::to_value(&refusal).expect("serializes");
        assert_eq!(json["languages"][0]["files"][1], "src/b.h", "{json}");
        assert_eq!(json["supported"][1], "rust", "{json}");
    }

    /// Declared languages pass.
    #[test]
    fn declared_languages_refuse_nothing() {
        let found = paths(&["lib.rs", "README.md"]);
        assert_eq!(
            UnsupportedLanguage::from_files(
                ["rust", "markdown"].into_iter().zip(found.iter()),
                &declared_languages()
            ),
            None
        );
    }

    /// An empty declaration cannot say which code is supported, so every code
    /// file refuses, naming the empty set and the way back; documents and
    /// config pass it.
    #[test]
    fn an_empty_declaration_refuses_every_code_file() {
        let found = paths(&["lib.rs", "a.c", "README.md", "cfg.yaml", "data.json"]);
        let languages = ["rust", "c", "markdown", "yaml", "json"];
        let refusal = UnsupportedLanguage::from_files(
            languages.iter().copied().zip(found.iter()),
            &crate::lsp::detect::LanguageServers::default(),
        )
        .expect("no code language is declared");
        let named: Vec<&str> = refusal
            .languages
            .iter()
            .map(|l| l.language.as_str())
            .collect();
        assert_eq!(named, ["c", "rust"]);
        assert!(refusal.supported.is_empty(), "{refusal:?}");
        let message = refusal.to_string();
        for part in [
            "No code languages are declared in settings.db",
            "hylla settings reset unit_language_rules/<language>",
        ] {
            assert!(message.contains(part), "{part:?} unnamed in {message}");
        }
        let docs = paths(&["README.md", "cfg.yaml"]);
        assert_eq!(
            UnsupportedLanguage::from_files(
                ["markdown", "yaml"].into_iter().zip(docs.iter()),
                &crate::lsp::detect::LanguageServers::default()
            ),
            None
        );
    }

    #[test]
    fn nothing_found_is_no_refusal() {
        assert_eq!(Unparseable::from_files(&[], &[]), None);
    }

    fn type_split(splitter: Splitter, chars: usize) -> TypeSplit {
        TypeSplit {
            splitter,
            max_chars: std::num::NonZeroUsize::new(chars).expect("positive"),
        }
    }

    fn split_size(chars: usize) -> SplitSize {
        SplitSize::checked_against_cap(
            std::num::NonZeroUsize::new(chars).expect("positive"),
            u64::MAX,
        )
        .expect("under any cap")
    }

    /// The type and the ingest's split are checked together: a size either
    /// side declares alone is refused, naming both and the fixes.
    #[test]
    fn a_split_size_the_type_does_not_declare_is_refused() {
        let cover = ArtifactTypeCover {
            name: "paper".into(),
            covers: BTreeSet::from(["pdf".to_owned()]),
            split: type_split(Splitter::Paragraphs, 2000),
        };
        assert_eq!(cover.check_split(Some(split_size(2000))), Ok(()));
        assert_eq!(
            cover.check_split(None),
            Ok(()),
            "an ingest that cuts nothing"
        );
        let err = cover
            .check_split(Some(split_size(4000)))
            .expect_err("4000 is not the type's size");
        assert_eq!((err.type_chars, err.ingest_chars), (2000, 4000));
        let text = err.to_string();
        for part in [
            "\"paper\"",
            "paragraphs at 2000",
            "4000",
            "split_max_chars",
            "ingest.split.max_chars",
            "Nothing was ingested",
        ] {
            assert!(text.contains(part), "{part:?} missing from {text}");
        }
    }

    #[test]
    fn a_type_refuses_every_uncovered_kind_by_name() {
        let cover = ArtifactTypeCover {
            name: "paper".into(),
            covers: BTreeSet::from(["pdf".to_owned()]),
            split: type_split(Splitter::Lines, 4000),
        };
        let readme = Utf8PathBuf::from("README.md");
        let pdf = Utf8PathBuf::from("p.pdf");
        let err = cover
            .check([(&readme, "markdown".to_owned()), (&pdf, "pdf".to_owned())])
            .expect_err("markdown is not a paper");
        assert_eq!(err.uncovered.len(), 1);
        assert_eq!(err.uncovered[0].kind, "markdown");
        let text = err.to_string();
        assert!(
            text.contains("\"paper\"") && text.contains("README.md"),
            "{text}"
        );
        assert!(cover.check([(&pdf, "pdf".to_owned())]).is_ok());
    }
}
