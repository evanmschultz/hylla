//! The whole-ingest refusals raised on what a walk FOUND, before any write:
//! a file Hylla cannot parse, code in a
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
    /// The switch to drop so unsupported text files are split as plain text
    /// instead of refusing; `None` when every file here needs a reader or is
    /// a paged document, which no text split can stand in for.
    pub plain_text_opt_in: Option<&'static str>,
}

/// The setting that binds the PDF reader.
pub const PDF_READER_SETTING: &str = "doc.pdfium_lib_path";

/// The per-ingest switch that refuses a text file Hylla has no parser for
/// instead of splitting it as plain text, spelled as every route declares it.
pub const REFUSE_PLAIN_TEXT: &str = "refuse_plain_text";

/// Text-route files that cannot be built as their route, found by reading
/// them before any write. The whole ingest refuses.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub struct TextRouteRefusal {
    /// One failure per file, in path order.
    pub failures: Vec<crate::builder::plain::TextRouteError>,
    /// What the walk and the text screen left out, so the refusal hides
    /// nothing.
    pub not_read: crate::not_read::NotRead,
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
        f.write_str("\nFix the file, or add it to this call's ignore list.")?;
        if !self.not_read.is_empty() {
            write!(f, "\n{}", self.not_read)?;
        }
        Ok(())
    }
}

/// Files took the plain-text split, the default for a text file with no
/// parser, but the ingest has no split size, so there is nothing to cut at.
/// The caller's to fix: leave the files out, or reach a size the way [`why`]
/// allows. Raised before any write.
///
/// [`why`]: PlainTextNeedsSplitSize::why
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, serde::Serialize)]
pub struct PlainTextNeedsSplitSize {
    /// Every file the plain-text route reached, in path order.
    pub files: Vec<Utf8PathBuf>,
    /// Why the ingest has no split size, which decides what the refusal
    /// offers: `split_max_chars` is named only where it can be set.
    pub why: NoSplitSize,
    /// What the walk and the text screen left out, so the refusal hides
    /// nothing.
    pub not_read: crate::not_read::NotRead,
}

/// Why an ingest has no plain-text split size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoSplitSize {
    /// The ingest writes no embeddings: no split size applies, and
    /// `split_max_chars` is refused in that mode.
    NoEmbeddings,
    /// The content model's declared fallback is `reject`, which never splits,
    /// and `split_max_chars` is refused under it.
    FallbackRejects,
    /// The ingest splits, but no size reached it.
    Undeclared,
}

impl fmt::Display for PlainTextNeedsSplitSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let files = files_are(self.files.len());
        match self.why {
            NoSplitSize::NoEmbeddings => write!(
                f,
                "{files} text with no parser, which the plain-text split cuts for embedding, and this ingest writes no embeddings: add them to this call's ignore list, or ingest with embeddings. Nothing was ingested."
            ),
            NoSplitSize::FallbackRejects => write!(
                f,
                "{files} text with no parser, which the plain-text split cuts, and the declared content fallback is `reject`, which never splits: add them to this call's ignore list, or declare models.embed_content.fallback_policy = \"split\". Nothing was ingested."
            ),
            NoSplitSize::Undeclared => write!(
                f,
                "{files} routed to the plain-text split, which cuts at the declared split size, and none is declared: add them to this call's ignore list, or declare `split_max_chars` for this ingest or `ingest.split.max_chars` globally. Nothing was ingested."
            ),
        }?;
        if !self.not_read.is_empty() {
            write!(f, "\n{}", self.not_read)?;
        }
        Ok(())
    }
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
        let plain_text_opt_in = unsupported
            .iter()
            .any(|path| !crate::router::is_paged_without_reader(path))
            .then_some(REFUSE_PLAIN_TEXT);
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

/// `patterns` as one line to paste after `hylla ingest repo`: each as
/// `--ignore '<pattern>'`, quoted for a POSIX shell, once each, in the order
/// given. A pattern carries a glob, which an unquoted shell would expand.
#[must_use]
pub fn paste_ignores(patterns: impl IntoIterator<Item = String>) -> String {
    let mut seen = BTreeSet::new();
    let mut line = Vec::new();
    for pattern in patterns {
        if seen.insert(pattern.clone()) {
            line.push(format!("--ignore '{}'", pattern.replace('\'', r"'\''")));
        }
    }
    line.join(" ")
}

/// A refusal's `write` as `Display`, so each refusal renders one way per
/// surface from one writer.
struct Written<F>(F);

impl<F: Fn(&mut fmt::Formatter<'_>) -> fmt::Result> fmt::Display for Written<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        (self.0)(f)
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

/// The ignore patterns that remove every file of `format`, in path order: one
/// glob per extension, and each distinct name of a file with none, which no
/// glob of an extension can reach.
fn ignore_patterns_of(format: &UnparseableFormat) -> Vec<String> {
    if format.format == "no extension" {
        let names: BTreeSet<String> = format
            .files
            .iter()
            .map(|f| f.file_name().map_or_else(|| f.to_string(), str::to_owned))
            .collect();
        names.into_iter().collect()
    } else {
        vec![format!("*.{}", format.format)]
    }
}

/// `patterns` as the list a sentence names, each in backticks.
fn named(patterns: &[String]) -> String {
    patterns
        .iter()
        .map(|p| format!("`{p}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

impl Unparseable {
    /// Every pattern that leaves these files out of the call, in format order.
    #[must_use]
    pub fn ignore_patterns(&self) -> Vec<String> {
        self.formats.iter().flat_map(ignore_patterns_of).collect()
    }

    /// The refusal for a form with its own ignore box: the patterns are named,
    /// and the shell line for `hylla ingest repo`, a wrong pattern there, is
    /// left out.
    #[must_use]
    pub fn without_paste_line(&self) -> String {
        Written(|f: &mut fmt::Formatter<'_>| self.write(f, false)).to_string()
    }

    /// The refusal, with the paste line after the formats when `paste` holds.
    fn write(&self, f: &mut fmt::Formatter<'_>, paste: bool) -> fmt::Result {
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
            let patterns = named(&ignore_patterns_of(format));
            match &format.reason {
                UnparseableReason::NotSupported => write!(
                    f,
                    "Not supported. Open an issue, or add {patterns} to this call's ignore list."
                )?,
                UnparseableReason::NeedsReader { setting } => write!(
                    f,
                    "Needs a reader. Set `{setting}`, or add {patterns} to this call's ignore list."
                )?,
            }
        }
        if paste {
            write!(
                f,
                "\nReady to paste: {}",
                paste_ignores(self.ignore_patterns())
            )?;
        }
        if let Some(flag) = self.plain_text_opt_in {
            write!(
                f,
                "\nOr split the unsupported text files as plain text, a weaker result: drop `{flag}` from this call."
            )?;
        }
        if !self.not_read.is_empty() {
            write!(f, "\n{}", self.not_read)?;
        }
        Ok(())
    }
}

impl fmt::Display for Unparseable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.write(f, true)
    }
}

/// Files of a served language under no project root its server can load:
/// none of the language's declared root markers is in their directory or any
/// directory above it, so every answer about them would be empty.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct UnservedLayout {
    /// Parser language name.
    pub language: String,
    /// Every such file, root-relative, in path order; never empty.
    pub files: Vec<Utf8PathBuf>,
    /// The markers declared for the language.
    pub root_markers: Vec<String>,
    /// Whether the source is a committed tree, whose UNTRACKED files the
    /// server never sees. A marker that is generated or ignored makes a
    /// checkout look served when the branch is not, and only the message can
    /// say so.
    pub committed_tree_only: bool,
}

impl UnservedLayout {
    /// Each file, exactly: a marker added above some of them, not a glob,
    /// is the other fix, so nothing wider is left out.
    #[must_use]
    pub fn ignore_patterns(&self) -> Vec<String> {
        self.files.iter().map(ToString::to_string).collect()
    }

    fn write(&self, f: &mut fmt::Formatter<'_>, paste: bool) -> fmt::Result {
        write!(
            f,
            "`{}` file {} is under no project root its server can load: none of the declared \
             root markers {:?} is in its directory or any directory above it up to the ingest \
             root ({} such file(s)); add the project file or declare the markers (settings \
             `lsp_servers.root_markers`)",
            self.language,
            self.files[0],
            self.root_markers,
            self.files.len()
        )?;
        if self.committed_tree_only {
            f.write_str(
                ". This ingest reads the declared branch, so an UNCOMMITTED or ignored marker \
                 does not count, and neither does one a build generates. Commit a marker, or \
                 ingest the directory instead of the branch",
            )?;
        }
        if paste {
            write!(
                f,
                ". Ready to paste: {}",
                paste_ignores(self.ignore_patterns())
            )?;
        }
        Ok(())
    }
}

impl fmt::Display for UnservedLayout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.write(f, true)
    }
}

/// Everything a walk refused, found in ONE pass, with one line that leaves
/// all of it out of the call: fixing one refusal never reveals the next.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, serde::Serialize)]
pub struct Refused {
    /// Files Hylla cannot parse.
    pub unparseable: Option<Unparseable>,
    /// Code in a language the settings do not declare.
    pub unsupported_language: Option<UnsupportedLanguage>,
    /// Files of a served language under no root its server can load, one
    /// entry per language.
    pub unserved: Vec<UnservedLayout>,
    /// Every pattern, ready to paste, that leaves all of it out.
    pub ignore: Vec<String>,
}

impl Refused {
    /// The refusals found, or `None` when there are none.
    #[must_use]
    pub fn of(
        unparseable: Option<Unparseable>,
        unsupported_language: Option<UnsupportedLanguage>,
        unserved: Vec<UnservedLayout>,
    ) -> Option<Self> {
        let mut ignore: Vec<String> = Vec::new();
        let mut add = |patterns: Vec<String>| {
            for p in patterns {
                if !ignore.contains(&p) {
                    ignore.push(p);
                }
            }
        };
        if let Some(u) = &unparseable {
            add(u.ignore_patterns());
        }
        if let Some(u) = &unsupported_language {
            add(u.ignore_patterns());
        }
        for u in &unserved {
            add(u.ignore_patterns());
        }
        (!ignore.is_empty()).then_some(Self {
            unparseable,
            unsupported_language,
            unserved,
            ignore,
        })
    }

    /// How many kinds of refusal this holds; one is reported as itself.
    #[must_use]
    pub fn kinds(&self) -> usize {
        usize::from(self.unparseable.is_some())
            + usize::from(self.unsupported_language.is_some())
            + self.unserved.len()
    }
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.write(f, true)
    }
}

impl Refused {
    /// The refusal for a form with its own ignore box: every pattern is
    /// named, and the shell line for `hylla ingest repo`, a wrong pattern
    /// there, is left out.
    #[must_use]
    pub fn without_paste_line(&self) -> String {
        Written(|f: &mut fmt::Formatter<'_>| self.write(f, false)).to_string()
    }

    fn write(&self, f: &mut fmt::Formatter<'_>, paste: bool) -> fmt::Result {
        f.write_str("Hylla refused this ingest for every reason below. Nothing was ingested.")?;
        if let Some(u) = &self.unparseable {
            f.write_str("\n\n")?;
            u.write(f, false)?;
        }
        if let Some(u) = &self.unsupported_language {
            f.write_str("\n\n")?;
            u.write(f, false)?;
        }
        for u in &self.unserved {
            f.write_str("\n\n")?;
            u.write(f, false)?;
            f.write_str(".")?;
        }
        if paste {
            write!(
                f,
                "\n\nTo leave every refused file out of this call: Ready to paste: {}",
                paste_ignores(self.ignore.iter().cloned())
            )
        } else {
            write!(
                f,
                "\n\nTo leave every refused file out of this call, add {} to its ignore list.",
                named(&self.ignore)
            )
        }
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

/// Whether `servers` refuses files of bage's `language`: a language the
/// declaration does not name, or, under an empty declaration, any code.
///
/// Ingest refuses the walk on it and GDD refuses a write on it, so both read
/// one rule. Whether an accepted language then needs a server is
/// [`LanguageServers::requires_server`](crate::lsp::detect::LanguageServers::requires_server).
#[must_use]
pub fn refuses_language(language: &str, servers: &crate::lsp::detect::LanguageServers) -> bool {
    if servers.declares_languages() {
        !servers.is_declared(language)
    } else {
        is_code(language)
    }
}

/// Whether bage's `language` is code rather than a document or config
/// format. An unknown name is code, so a doubt refuses. It decides only under
/// an empty declaration; `Sql` and `Proto` count as code here, so an empty
/// declaration refuses them, while the shipped declaration lets them in with
/// no server.
fn is_code(language: &str) -> bool {
    use bage::parser::Lang;
    !matches!(
        Lang::from_name(&language.to_ascii_lowercase()),
        Some(
            Lang::Markdown
                | Lang::Rst
                | Lang::Text
                | Lang::Json
                | Lang::Yaml
                | Lang::Toml
                | Lang::Xml
                | Lang::Ini
                | Lang::Requirements
                | Lang::GoMod
                | Lang::Makefile
                | Lang::Just
                | Lang::Dockerfile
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
        let mut by_language: BTreeMap<String, Vec<Utf8PathBuf>> = BTreeMap::new();
        for (language, path) in found {
            if refuses_language(language, servers) {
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

impl UnsupportedLanguage {
    /// Every pattern that leaves these files out of the call, in language
    /// order.
    #[must_use]
    pub fn ignore_patterns(&self) -> Vec<String> {
        let mut patterns: Vec<String> = Vec::new();
        for language in &self.languages {
            for format in &language.formats {
                let files: Vec<Utf8PathBuf> = language
                    .files
                    .iter()
                    .filter(|f| &crate::router::format_of(f) == format)
                    .cloned()
                    .collect();
                for p in ignore_patterns_of(&UnparseableFormat {
                    format: format.clone(),
                    reason: UnparseableReason::NotSupported,
                    files,
                }) {
                    if !patterns.contains(&p) {
                        patterns.push(p);
                    }
                }
            }
        }
        patterns
    }
}

impl fmt::Display for UnsupportedLanguage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.write(f, true)
    }
}

impl UnsupportedLanguage {
    /// The refusal for a form with its own ignore box: the patterns are named,
    /// and the shell line for `hylla ingest repo`, a wrong pattern there, is
    /// left out.
    #[must_use]
    pub fn without_paste_line(&self) -> String {
        Written(|f: &mut fmt::Formatter<'_>| self.write(f, false)).to_string()
    }

    fn write(&self, f: &mut fmt::Formatter<'_>, paste: bool) -> fmt::Result {
        let count = self.languages.iter().map(|l| l.files.len()).sum();
        write!(
            f,
            "Hylla does not ingest {}: not a supported code language. Nothing was ingested.",
            files(count)
        )?;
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
        let patterns = self.ignore_patterns();
        write!(
            f,
            "\nAdd {} to this call's ignore list, or declare the language's unit rules and server.",
            named(&patterns)
        )?;
        if paste {
            write!(f, "\nReady to paste: {}", paste_ignores(patterns))?;
        }
        Ok(())
    }
}

/// The artifact type an ingest declared: the kinds it covers and the break
/// points it declares.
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

    /// The two refusals raised after the text screen name what the walk and
    /// the screen left out, as the parse refusal does, in their text and
    /// their data.
    #[test]
    fn the_text_screen_refusals_name_what_was_left_out() {
        let mut not_read = crate::not_read::NotRead::default();
        not_read.push(
            crate::not_read::NotReadReason::KeyOrCertificate,
            Utf8PathBuf::from("deploy_key"),
        );
        not_read.push(
            crate::not_read::NotReadReason::NotText,
            Utf8PathBuf::from("blob.bin"),
        );
        let no_size = |not_read| PlainTextNeedsSplitSize {
            files: paths(&["notes.txt"]),
            why: NoSplitSize::Undeclared,
            not_read,
        };
        let text_route = |not_read| TextRouteRefusal {
            failures: vec![crate::builder::plain::TextRouteError::NotJsonLine {
                path: "rows.jsonl".into(),
                line: 2,
                reason: "EOF".into(),
            }],
            not_read,
        };
        let cases = [
            (
                "no split size",
                no_size(not_read.clone()).to_string(),
                no_size(crate::not_read::NotRead::default()).to_string(),
            ),
            (
                "text route",
                text_route(not_read.clone()).to_string(),
                text_route(crate::not_read::NotRead::default()).to_string(),
            ),
        ];
        for (case, named, bare) in cases {
            for part in ["\nNot read: 2 files.", "`deploy_key`", "`blob.bin`"] {
                assert!(
                    named.contains(part),
                    "{case}: {part:?} missing from {named}"
                );
            }
            assert!(!bare.contains("Not read"), "{case}: {bare}");
        }
        let json = serde_json::to_value(no_size(not_read)).expect("serializes");
        let reasons: Vec<&serde_json::Value> = json["not_read"]["groups"]
            .as_array()
            .expect("groups")
            .iter()
            .map(|g| &g["reason"])
            .collect();
        assert!(
            reasons.contains(&&serde_json::json!("key_or_certificate")),
            "{json}"
        );
    }

    /// The no-size refusal leads with the ignore list, which works in every
    /// mode, and names `split_max_chars` only where that field can be set:
    /// never with no embeddings, nor under the `reject` fallback.
    #[test]
    fn the_no_size_refusal_names_split_max_chars_only_where_it_can_be_set() {
        let cases = [
            (NoSplitSize::NoEmbeddings, "ingest with embeddings", false),
            (
                NoSplitSize::FallbackRejects,
                "fallback_policy = \"split\"",
                false,
            ),
            (
                NoSplitSize::Undeclared,
                "`ingest.split.max_chars` globally",
                true,
            ),
        ];
        for (why, fix, names_the_field) in cases {
            let text = PlainTextNeedsSplitSize {
                files: paths(&["notes.txt"]),
                why,
                not_read: crate::not_read::NotRead::default(),
            }
            .to_string();
            let (_, offer) = text.split_once(": ").expect("the refusal offers a fix");
            assert!(
                offer.starts_with("add them to this call's ignore list"),
                "{why:?}: {text}"
            );
            assert!(text.contains(fix), "{why:?}: {text}");
            assert_eq!(
                text.contains("split_max_chars"),
                names_the_field,
                "{why:?}: {text}"
            );
            assert!(text.contains("Nothing was ingested."), "{why:?}: {text}");
        }
        let json = serde_json::to_value(PlainTextNeedsSplitSize {
            files: paths(&["notes.txt"]),
            why: NoSplitSize::NoEmbeddings,
            not_read: crate::not_read::NotRead::default(),
        })
        .expect("serializes");
        assert_eq!(json["why"], "no_embeddings", "{json}");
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
             Ready to paste: --ignore '*.jl' --ignore 'LICENSE' --ignore '*.pdf'\n\
             Or split the unsupported text files as plain text, a weaker result: drop \
             `refuse_plain_text` from this call."
        );
        assert_eq!(refusal.formats[0].files, paths(&["a.jl", "b/solver.jl"]));
        let json = serde_json::to_value(&refusal).expect("serializes");
        assert_eq!(json["plain_text_opt_in"], "refuse_plain_text", "{json}");
    }

    /// A refusal holding only documents that need a reader, or paged documents
    /// with none, offers no text split: none can stand in for a reader.
    #[test]
    fn a_reader_only_refusal_names_no_plain_text_opt_in() {
        for (unsupported, need_reader) in [
            (paths(&[]), paths(&["paper.pdf"])),
            (paths(&["book.epub"]), paths(&[])),
        ] {
            let refusal = Unparseable::from_files(&unsupported, &need_reader).expect("refusal");
            assert_eq!(refusal.plain_text_opt_in, None);
            assert!(!refusal.to_string().contains("plain_text"), "{refusal}");
        }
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
        let found = paths(&["src/b.pyi", "src/a.py", "app.ts", "lib.rs", "README.md"]);
        let languages = ["python", "python", "typescript", "rust", "markdown"];
        let refusal = UnsupportedLanguage::from_files(
            languages.iter().copied().zip(found.iter()),
            &declared_languages(),
        )
        .expect("python and typescript are undeclared");
        assert_eq!(
            refusal.to_string(),
            "Hylla does not ingest 3 files: not a supported code language. Nothing was ingested.\n\
             - python (.py, .pyi): 2 files, e.g. src/a.py.\n\
             - typescript (.ts): 1 file, e.g. app.ts.\n\
             Supported code languages: go, rust.\n\
             Add `*.py`, `*.pyi`, `*.ts` to this call's ignore list, or declare the language's \
             unit rules and server.\n\
             Ready to paste: --ignore '*.py' --ignore '*.pyi' --ignore '*.ts'"
        );
        let json = serde_json::to_value(&refusal).expect("serializes");
        assert_eq!(json["languages"][0]["files"][1], "src/b.pyi", "{json}");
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
        let found = paths(&["lib.rs", "a.go", "README.md", "cfg.yaml", "data.json"]);
        let languages = ["rust", "go", "markdown", "yaml", "json"];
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
        assert_eq!(named, ["go", "rust"]);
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

    /// Every file with no extension is a pattern of its own: one pattern for
    /// the group would leave the rest to refuse on the next run.
    #[test]
    fn every_extensionless_file_is_its_own_pattern_in_one_paste_line() {
        let refusal = Unparseable::from_files(
            &paths(&["LICENSE", "a/NOTICE", "m/Podfile", "q.jl", "b/LICENSE"]),
            &[],
        )
        .expect("refusal");
        assert_eq!(
            refusal.ignore_patterns(),
            ["*.jl", "LICENSE", "NOTICE", "Podfile"]
        );
        let text = refusal.to_string();
        assert!(
            text.contains(
                "Ready to paste: --ignore '*.jl' --ignore 'LICENSE' --ignore 'NOTICE' \
                 --ignore 'Podfile'"
            ),
            "{text}"
        );
    }

    /// Everything a walk refuses is reported at once, each refusal in its own
    /// words and ONE line that leaves all of it out: fixing one refusal never
    /// reveals the next.
    #[test]
    fn every_refusal_of_a_walk_is_reported_with_one_paste_line() {
        let unparseable = Unparseable::from_files(&paths(&["a.jl", "LICENSE"]), &[]);
        let py_file = Utf8PathBuf::from("src/a.py");
        let unsupported =
            UnsupportedLanguage::from_files([("python", &py_file)], &declared_languages());
        let unserved = vec![UnservedLayout {
            language: "rust".into(),
            files: paths(&["tools/y.rs", "tools/z.rs"]),
            root_markers: vec!["Cargo.toml".into()],
            committed_tree_only: false,
        }];
        let refused = Refused::of(unparseable, unsupported, unserved).expect("three refusals");
        let text = refused.to_string();
        for section in [
            "Hylla cannot parse 2 files",
            "not a supported code language",
            "`rust` file tools/y.rs is under no project root",
        ] {
            assert!(text.contains(section), "{section:?} missing from {text}");
        }
        assert_eq!(text.matches("Ready to paste:").count(), 1, "{text}");
        assert!(
            text.ends_with(
                "Ready to paste: --ignore '*.jl' --ignore 'LICENSE' --ignore '*.py' --ignore \
                 'tools/y.rs' --ignore 'tools/z.rs'"
            ),
            "{text}"
        );
        assert!(
            Refused::of(None, None, Vec::new()).is_none(),
            "nothing refused is no refusal"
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
