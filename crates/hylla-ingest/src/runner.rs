//! Per-file ingest routing: dispatches one [`WalkedFile`] to its builder
//! (bage decl-tree, markdown section-chain, or the non-byte-addressable
//! doc-load spine) and folds the result into one uniform [`FileOutcome`]
//! shape, so [`crate::pipeline::IngestPipeline::ingest`] only has to
//! accumulate per-file output instead of re-deriving the
//! bage-vs-markdown-vs-doc fork [`crate::router::route`] already decided.

use bage::inspect::OpenedFile;
use bage::markdown::{Link, extract_markdown_spans};
use bage::parser::Lang;
use camino::{Utf8Path, Utf8PathBuf};
use hylla_doc::DocLoader;
use hylla_model::{ArtifactRef, Edge, Node, NodeId, ReExportRule, Snapshot, Splitter};
use hylla_storage::BlobStore;
use thiserror::Error;

use crate::builder::code::{BuildError, CodeBuilder};
use crate::builder::doc::{DocBuildError, DocBuilder, HtmlAnchor, MarkdownSection};
use crate::builder::docload::{DocLoadBuildError, DocLoadBuilder};
use crate::builder::plain::{self, TextRouteError};
use crate::builder::registry::NodeLookup;
use crate::doc_links::DocLinks;
use crate::parser::{FileFacts, FileParser, ParseFileError, ParsedFile};
use crate::plan::MintedKinds;
use crate::router::Route;
use crate::source::SourceTree;
use crate::split::SplitSize;
use crate::walker::WalkedFile;

/// Errors running one walked file through its route's builder. Generic over
/// the store-backed slot registry's error type `RE` and the configured
/// `DocLoader`'s error type `LE` — both propagated verbatim from whichever
/// concrete builder produced them, never re-wrapped into a fresh string.
#[derive(Debug, Error)]
pub enum RunFileError<RE, LE>
where
    RE: std::error::Error + Send + Sync + 'static,
    LE: std::error::Error + Send + Sync + 'static,
{
    /// [`FileParser::parse_file`] failed for a bage-routed non-markdown file.
    #[error("parse {path}: {source}")]
    Parse {
        /// The file that failed to parse.
        path: Utf8PathBuf,
        #[source]
        source: ParseFileError,
    },
    /// [`CodeBuilder::build_file`] failed.
    #[error(transparent)]
    Code(#[from] BuildError<RE>),
    /// [`DocBuilder::build_file`] (markdown) failed.
    #[error(transparent)]
    Doc(#[from] DocBuildError<RE>),
    /// [`DocLoadBuilder::build_file`] (PDF/EPUB) failed.
    #[error(transparent)]
    DocLoad(#[from] DocLoadBuildError<LE>),
    /// A paged document reached the build with no reader bound. The pipeline
    /// refuses such a walk before any write; a direct caller meets this.
    #[error("{path} needs a reader and none is set: set `{setting}`, or leave the file out", setting = crate::unparseable::PDF_READER_SETTING)]
    NoReader {
        /// The document with no reader.
        path: Utf8PathBuf,
    },
    /// A text-route file could not be read or built.
    #[error(transparent)]
    TextRoute(#[from] TextRouteError),
    /// A text-route file could not be read from the tree.
    #[error("read {path}: {source}")]
    Read {
        /// The file.
        path: Utf8PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// Errors building one `Route::Bage` file (code decl-tree or markdown
/// section-chain) — the `DocLoader`-free subset of [`RunFileError`] that
/// [`run_bage_file`] can produce. Split out so the parallel ingest workers
/// (which never touch the non-`Send` `DocLoader`) carry a concrete,
/// `Send`-safe error across the task boundary; folds back into
/// [`RunFileError`] via [`From`] on the serial edge.
#[derive(Debug, Error)]
pub enum BageBuildError<RE>
where
    RE: std::error::Error + Send + Sync + 'static,
{
    /// [`FileParser::parse_file`] failed for a bage-routed non-markdown file.
    #[error("parse {path}: {source}")]
    Parse {
        /// The file that failed to parse.
        path: Utf8PathBuf,
        #[source]
        source: ParseFileError,
    },
    /// [`CodeBuilder::build_file`] failed.
    #[error(transparent)]
    Code(#[from] BuildError<RE>),
    /// [`DocBuilder::build_file`] (markdown) failed.
    #[error(transparent)]
    Doc(#[from] DocBuildError<RE>),
}

impl<RE, LE> From<BageBuildError<RE>> for RunFileError<RE, LE>
where
    RE: std::error::Error + Send + Sync + 'static,
    LE: std::error::Error + Send + Sync + 'static,
{
    fn from(err: BageBuildError<RE>) -> Self {
        match err {
            BageBuildError::Parse { path, source } => RunFileError::Parse { path, source },
            BageBuildError::Code(e) => RunFileError::Code(e),
            BageBuildError::Doc(e) => RunFileError::Doc(e),
        }
    }
}

/// The nodes/edges/blob-tally one walked file's build produced.
#[derive(Debug, Default)]
pub struct FileBuildOutput {
    /// Every node this file contributed (file node, decl/section nodes, or
    /// the `doc.Doc`/`doc.Page` spine).
    pub nodes: Vec<Node>,
    /// Every edge this file contributed (`contains`/`imports`/`renamed-to`).
    pub edges: Vec<Edge>,
    /// Content-addressed blobs stored while building this file — always `0`
    /// for `Route::Bage` files (code/markdown carry no blob content),
    /// `1 + page_count` for `Route::Doc` (Layer0 raw bytes + one Layer1
    /// image per page).
    pub blobs_stored: u64,
    /// Each declaration node's name start, where a language server is asked
    /// about it (code route only).
    pub name_starts: Vec<(NodeId, u64)>,
    /// A Markdown file's links, placed in its blocks; joined to their targets
    /// once every file is built (Markdown route only).
    pub doc_links: Option<DocLinks>,
}

/// One walked file's outcome. A file that cannot be built is an error, never
/// a skip.
#[derive(Debug)]
pub enum FileOutcome {
    /// The file was built into graph content.
    Built(FileBuildOutput),
}

/// Routes and builds one walked file.
///
/// Markdown (`Route::Bage` with [`Lang::Markdown`]) uses [`DocBuilder`]'s
/// section-chain builder rather than [`CodeBuilder`]'s decl-tree
/// builder — see `crate::builder::doc`'s module doc for why (bage's outline
/// is empty for markdown). Every other `Route::Bage` language goes through
/// [`FileParser`] + [`CodeBuilder`]. `Route::Doc` goes through
/// [`DocLoadBuilder`] when `doc_loader` is configured, and is
/// [`RunFileError::NoReader`] when it is not.
///
/// The file's bytes come from `source` (the checked-out branch's blob, or the
/// disk file for a non-git root) and are keyed on root-relative
/// `walked.path`, unless `held` carries them: a text-route file the caller
/// already read and checked is built from those bytes and not read again.
/// `split` is the size a paged document's text and a plain-text file are cut
/// at, under the type's `splitter` for pages.
///
/// # Errors
/// Propagates [`RunFileError`] from whichever builder this route dispatches
/// to.
#[allow(clippy::too_many_arguments)]
pub async fn run_file<R, L, B>(
    parser: &FileParser,
    code_reader: &R,
    doc_loader: Option<&L>,
    blobs: &B,
    artifact: &ArtifactRef,
    version: Snapshot,
    source: &SourceTree,
    walked: &WalkedFile,
    held: Option<Vec<u8>>,
    split: SplitSize,
    splitter: Splitter,
) -> Result<FileOutcome, RunFileError<R::Error, L::Error>>
where
    R: NodeLookup,
    L: DocLoader,
    B: BlobStore,
{
    match builder_for(walked.route) {
        FileBuilder::Page => {
            let Some(loader) = doc_loader else {
                return Err(RunFileError::NoReader {
                    path: walked.path.clone(),
                });
            };
            let bytes = source
                .read(&walked.path)
                .map_err(|source| DocLoadBuildError::Read {
                    path: walked.path.clone(),
                    source,
                })?;
            let out = DocLoadBuilder::new(loader)
                .with_split(Some(split), splitter)
                .build_bytes(artifact, version, &walked.path, bytes, blobs)
                .await?;
            let blobs_stored = u64::from(out.raw.is_some()) + out.pages.len() as u64;
            Ok(FileOutcome::Built(FileBuildOutput {
                nodes: out.nodes,
                edges: out.edges,
                blobs_stored,
                name_starts: Vec::new(),
                doc_links: None,
            }))
        }
        FileBuilder::Section | FileBuilder::Code => Ok(FileOutcome::Built(
            run_bage_file(parser, code_reader, artifact, version, source, walked).await?,
        )),
        text_route @ (FileBuilder::PlainText | FileBuilder::Jsonl | FileBuilder::Dotenv) => {
            let src = match held {
                Some(src) => src,
                None => source
                    .read(&walked.path)
                    .map_err(|source| RunFileError::Read {
                        path: walked.path.clone(),
                        source,
                    })?,
            };
            let out = match text_route {
                FileBuilder::Jsonl => plain::build_jsonl(artifact, version, &walked.path, &src)?,
                FileBuilder::Dotenv => plain::build_dotenv(artifact, version, &walked.path, &src)?,
                _ => plain::build_plain_text(artifact, version, &walked.path, &src, split)?,
            };
            Ok(FileOutcome::Built(FileBuildOutput {
                nodes: out.nodes,
                edges: out.edges,
                blobs_stored: 0,
                name_starts: Vec::new(),
                doc_links: None,
            }))
        }
    }
}

/// The builder a route's files go to. The one place that decides it, so the
/// build and the pre-write plan cannot send a file to two different builders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileBuilder {
    /// Markdown's section chain: bage's outline is empty for markdown.
    Section,
    /// Parsed declarations under the language's unit rules.
    Code,
    /// A paged document read through the configured `DocLoader`.
    Page,
    /// The declared plain-text split.
    PlainText,
    /// One record per `.jsonl` line.
    Jsonl,
    /// One entry per env template variable.
    Dotenv,
}

pub(crate) fn builder_for(route: Route) -> FileBuilder {
    match route {
        Route::Bage(Lang::Markdown) => FileBuilder::Section,
        Route::Bage(_) => FileBuilder::Code,
        Route::Doc => FileBuilder::Page,
        Route::PlainText => FileBuilder::PlainText,
        Route::Jsonl => FileBuilder::Jsonl,
        Route::EnvTemplate => FileBuilder::Dotenv,
    }
}

/// Every kind building `walked` would store, read by the same parse the build
/// runs and with nothing written. The error is the one the build raises for
/// the same file.
pub(crate) fn minted_kinds<RE>(
    parser: &FileParser,
    read: &dyn Fn(&Utf8Path) -> std::io::Result<Vec<u8>>,
    walked: &WalkedFile,
) -> Result<MintedKinds, BageBuildError<RE>>
where
    RE: std::error::Error + Send + Sync + 'static,
{
    match builder_for(walked.route) {
        FileBuilder::Section => {
            let src = read(&walked.path).map_err(|source| DocBuildError::Read {
                path: walked.path.clone(),
                source,
            })?;
            let sections = markdown_sections(parser, &walked.path, &src)?;
            Ok(crate::builder::doc::minted_kinds(&sections))
        }
        FileBuilder::Code => {
            let parse_failed = |source| BageBuildError::Parse {
                path: walked.path.clone(),
                source,
            };
            let src = read(&walked.path).map_err(|source| {
                parse_failed(ParseFileError::Read {
                    path: walked.path.clone(),
                    source,
                })
            })?;
            let parsed = parser
                .parse_bytes(&walked.path, &src)
                .map_err(parse_failed)?;
            Ok(crate::builder::code::minted_kinds(&parsed))
        }
        FileBuilder::Page => Ok(crate::builder::docload::planned_kinds()),
        FileBuilder::PlainText => Ok(plain::minted_kinds(
            plain::PLAIN_TEXT_FILE_KIND,
            plain::PLAIN_TEXT_CHUNK_KIND,
        )),
        FileBuilder::Jsonl => Ok(plain::minted_kinds(
            plain::JSONL_FILE_KIND,
            plain::JSONL_RECORD_KIND,
        )),
        FileBuilder::Dotenv => Ok(plain::minted_kinds(
            plain::DOTENV_FILE_KIND,
            plain::DOTENV_VARIABLE_KIND,
        )),
    }
}

/// Builds one `Route::Bage` file — markdown via [`DocBuilder`]'s
/// section-chain, every other bage language via [`FileParser`] +
/// [`CodeBuilder`] — the `DocLoader`-free core [`run_file`]'s bage arm
/// delegates to. Kept separate (no `DocLoader` type param, concrete
/// [`BageBuildError`]) so the parallel ingest workers can call it inside
/// `Send + 'static` `JoinSet` tasks; `run_file` folds its error back into
/// [`RunFileError`] via [`From`].
///
/// # Panics
/// [`Route::Doc`] is not a bage route and never reaches here — the ingest
/// pipeline partitions doc files onto the serial [`run_file`] path (the
/// `DocLoader` is not `Send`), so a `Route::Doc` argument is a caller bug.
///
/// # Errors
/// Propagates [`BageBuildError`] from whichever builder this file dispatches
/// to.
pub async fn run_bage_file<R>(
    parser: &FileParser,
    code_reader: &R,
    artifact: &ArtifactRef,
    version: Snapshot,
    source: &SourceTree,
    walked: &WalkedFile,
) -> Result<FileBuildOutput, BageBuildError<R::Error>>
where
    R: NodeLookup,
{
    let parsed = parse_bage_file(parser, source, walked, |_| None)?;
    build_bage_file(code_reader, artifact, version, walked, &parsed).await
}

/// One `Route::Bage` file read and parsed: the CPU half of
/// [`run_bage_file`], which awaits nothing and writes nothing, so it runs on
/// the blocking pool.
#[derive(Debug)]
pub(crate) enum ParsedBage {
    /// The file's one parse and the cross-file facts read off it.
    Code {
        parsed: Box<ParsedFile>,
        facts: Option<FileFacts>,
    },
    /// Markdown's bytes and the heading sections, links and HTML anchors
    /// read off its one parse.
    Section {
        src: Vec<u8>,
        sections: Vec<MarkdownSection>,
        links: Vec<Link>,
        html_anchors: Vec<HtmlAnchor>,
    },
}

impl ParsedBage {
    /// The cross-file facts of a code file.
    pub(crate) fn into_facts(self) -> Option<FileFacts> {
        match self {
            Self::Code { facts, .. } => facts,
            Self::Section { .. } => None,
        }
    }

    /// Every kind building this file stores, read from its one parse, so
    /// nothing is parsed again for the plan.
    pub(crate) fn minted_kinds(&self) -> MintedKinds {
        match self {
            Self::Code { parsed, .. } => crate::builder::code::minted_kinds(parsed),
            Self::Section { sections, .. } => crate::builder::doc::minted_kinds(sections),
        }
    }
}

/// The heading sections, the links and the HTML anchors of one Markdown file.
type MarkdownParts = (Vec<MarkdownSection>, Vec<Link>, Vec<HtmlAnchor>);

/// The [`MarkdownParts`] of the Markdown `src` at `path`, read off one tree
/// parsed through `parser`, so it is counted with every other the ingest
/// builds.
fn markdown_read<RE>(
    parser: &FileParser,
    path: &Utf8Path,
    src: &[u8],
) -> Result<MarkdownParts, DocBuildError<RE>>
where
    RE: std::error::Error + Send + Sync + 'static,
{
    let tree = parser
        .markdown_tree(src)
        .map_err(|source| DocBuildError::Parse {
            path: path.to_owned(),
            source,
        })?;
    let sections = crate::builder::doc::sections_of_tree(&tree, src);
    let html_anchors = crate::builder::doc::html_anchors_of_tree(&tree, src, &sections);
    let opened = OpenedFile {
        path: path.to_string(),
        lang: Lang::Markdown,
        tree,
    };
    let links = extract_markdown_spans(&opened)
        .map_err(|source| DocBuildError::Links {
            path: path.to_owned(),
            source,
        })?
        .links;
    Ok((sections, links, html_anchors))
}

/// The heading sections of the Markdown `src`, read through `parser` so the
/// tree is counted with every other the ingest builds.
fn markdown_sections<RE>(
    parser: &FileParser,
    path: &Utf8Path,
    src: &[u8],
) -> Result<Vec<MarkdownSection>, DocBuildError<RE>>
where
    RE: std::error::Error + Send + Sync + 'static,
{
    parser
        .markdown_sections(src)
        .map_err(|source| DocBuildError::Parse {
            path: path.to_owned(),
            source,
        })
}

/// Reads and parses one `Route::Bage` file. A code file is parsed once, and
/// its facts — with the re-exports `re_exports` declares — come off the same
/// tree.
///
/// # Errors
/// The read or parse failure, as [`run_bage_file`] raises it.
pub(crate) fn parse_bage_file<'r, RE>(
    parser: &FileParser,
    source: &SourceTree,
    walked: &WalkedFile,
    re_exports: impl FnOnce(&str) -> Option<&'r ReExportRule>,
) -> Result<ParsedBage, BageBuildError<RE>>
where
    RE: std::error::Error + Send + Sync + 'static,
{
    match builder_for(walked.route) {
        FileBuilder::Section => {
            let src = source
                .read(&walked.path)
                .map_err(|source| DocBuildError::Read {
                    path: walked.path.clone(),
                    source,
                })?;
            let (sections, links, html_anchors) = markdown_read(parser, &walked.path, &src)?;
            Ok(ParsedBage::Section {
                src,
                sections,
                links,
                html_anchors,
            })
        }
        FileBuilder::Code => {
            let parse_failed = |source| BageBuildError::Parse {
                path: walked.path.clone(),
                source,
            };
            let src = source.read(&walked.path).map_err(|source| {
                parse_failed(ParseFileError::Read {
                    path: walked.path.clone(),
                    source,
                })
            })?;
            let (parsed, facts) = parser
                .parse_with_facts(&walked.path, &src, re_exports)
                .map_err(parse_failed)?;
            Ok(ParsedBage::Code {
                parsed: Box::new(parsed),
                facts,
            })
        }
        FileBuilder::Page | FileBuilder::PlainText | FileBuilder::Jsonl | FileBuilder::Dotenv => {
            unreachable!(
                "parse_bage_file only handles Route::Bage; every other route goes to run_file's serial path"
            )
        }
    }
}

/// Builds one parsed `Route::Bage` file — markdown via [`DocBuilder`]'s
/// section-chain, every other bage language via [`CodeBuilder`].
///
/// # Errors
/// Propagates [`BageBuildError`] from whichever builder this file dispatches
/// to.
pub(crate) async fn build_bage_file<R>(
    code_reader: &R,
    artifact: &ArtifactRef,
    version: Snapshot,
    walked: &WalkedFile,
    parsed: &ParsedBage,
) -> Result<FileBuildOutput, BageBuildError<R::Error>>
where
    R: NodeLookup,
{
    match parsed {
        ParsedBage::Section {
            src,
            sections,
            links,
            html_anchors,
        } => {
            let out = DocBuilder::new(code_reader)
                .build_sections(artifact, version, &walked.path, src, sections)
                .await?;
            let file_id = crate::builder::code::file_node_id(artifact, walked.path.as_str());
            let doc_links = DocLinks::read(
                &walked.path,
                &file_id,
                sections,
                &out.section_ids,
                links,
                html_anchors,
            );
            Ok(FileBuildOutput {
                nodes: out.nodes,
                edges: out.edges,
                blobs_stored: 0,
                name_starts: Vec::new(),
                doc_links: Some(doc_links),
            })
        }
        ParsedBage::Code { parsed, .. } => {
            let out = CodeBuilder::new(code_reader)
                .build_file(artifact, version, parsed)
                .await?;
            Ok(FileBuildOutput {
                nodes: out.nodes,
                edges: out.edges,
                blobs_stored: 0,
                name_starts: out.name_starts,
                doc_links: None,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use hylla_blob_fs::FsBlobStore;
    use hylla_model::{ArtifactRef, Scope};
    use pretty_assertions::assert_eq;
    use tempfile::TempDir;

    use super::*;
    use crate::pipeline::StorageNodeLookup;
    use crate::router;

    /// A first ingest's base: a real store holding nothing.
    async fn fresh_store() -> StorageNodeLookup {
        StorageNodeLookup::holding(&Scope::Artifact(artifact()), Vec::new()).await
    }

    /// The shipped loader's type names `run_file`'s `L`; these tests pass no
    /// loader, so none is bound.
    use hylla_doc::PdfiumDocLoader as NoLoader;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    /// A walk root; tests key files on paths relative to it.
    fn root() -> (TempDir, camino::Utf8PathBuf) {
        let dir = TempDir::new().expect("tempdir");
        let root =
            camino::Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        (dir, root)
    }

    fn blob_store() -> (FsBlobStore, TempDir) {
        let dir = TempDir::new().expect("tempdir");
        let root =
            camino::Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        (FsBlobStore::new(root), dir)
    }

    #[tokio::test]
    async fn bage_code_route_builds_via_code_builder() {
        let (dir, root) = root();
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 {\n    1\n}\n").unwrap();
        let path = camino::Utf8PathBuf::from("lib.rs");

        let reader = fresh_store().await;
        let parser = FileParser::new();
        let (blobs, _blob_dir) = blob_store();
        let walked = WalkedFile {
            path: path.clone(),
            route: router::route(&path).expect("a parseable fixture"),
        };

        let outcome = run_file::<_, NoLoader, _>(
            &parser,
            &reader,
            None,
            &blobs,
            &artifact(),
            Snapshot::new(1),
            &SourceTree::dir(root.clone()),
            &walked,
            None,
            SplitSize::declared(std::num::NonZeroUsize::new(4000).expect("positive")),
            Splitter::Lines,
        )
        .await
        .expect("run_file succeeds for a bage code route");

        let FileOutcome::Built(out) = outcome;
        assert!(
            out.nodes
                .iter()
                .any(|n| n.core.kind.as_str() == "code.function_item"),
            "expected a decl node from CodeBuilder: {:?}",
            out.nodes
        );
        assert_eq!(out.blobs_stored, 0);
    }

    #[tokio::test]
    async fn markdown_route_builds_via_doc_builder_not_code_builder() {
        let (dir, root) = root();
        std::fs::write(dir.path().join("README.md"), "# Title\n\nBody.\n").unwrap();
        let path = camino::Utf8PathBuf::from("README.md");

        let reader = fresh_store().await;
        let parser = FileParser::new();
        let (blobs, _blob_dir) = blob_store();
        let walked = WalkedFile {
            path: path.clone(),
            route: router::route(&path).expect("a parseable fixture"),
        };

        let outcome = run_file::<_, NoLoader, _>(
            &parser,
            &reader,
            None,
            &blobs,
            &artifact(),
            Snapshot::new(1),
            &SourceTree::dir(root.clone()),
            &walked,
            None,
            SplitSize::declared(std::num::NonZeroUsize::new(4000).expect("positive")),
            Splitter::Lines,
        )
        .await
        .expect("run_file succeeds for a markdown route");

        let FileOutcome::Built(out) = outcome;
        assert!(
            out.nodes
                .iter()
                .any(|n| n.core.kind.as_str() == "doc.Section"),
            "expected a doc.Section from DocBuilder, not a code decl: {:?}",
            out.nodes
        );
        assert_eq!(out.blobs_stored, 0);
        assert_eq!(
            parser.parses(),
            1,
            "the Markdown tree is built by the ingest's parser, once"
        );
    }

    /// A plain-text file the caller already read is built from those bytes,
    /// with no read: the root holds no such file, so a read would fail.
    /// Without them the same call reads the file, and fails here.
    #[tokio::test]
    async fn held_plain_text_bytes_are_built_with_no_read() {
        let (_dir, root) = root();
        let path = camino::Utf8PathBuf::from("notes.txt");
        let reader = fresh_store().await;
        let parser = FileParser::new();
        let (blobs, _blob_dir) = blob_store();
        let walked = WalkedFile {
            path: path.clone(),
            route: router::route(&path).expect("plain text"),
        };
        assert_eq!(walked.route, Route::PlainText);
        let size = SplitSize::checked_against_cap(
            std::num::NonZeroUsize::new(40).expect("positive"),
            1_000,
        )
        .expect("under the cap");
        for (case, held) in [("held", Some(b"one\n\ntwo\n".to_vec())), ("not held", None)] {
            let outcome = run_file::<_, NoLoader, _>(
                &parser,
                &reader,
                None,
                &blobs,
                &artifact(),
                Snapshot::new(1),
                &SourceTree::dir(root.clone()),
                &walked,
                held.clone(),
                size,
                Splitter::Lines,
            )
            .await;
            match (held, outcome) {
                (Some(_), Ok(FileOutcome::Built(out))) => assert!(
                    out.nodes
                        .iter()
                        .any(|n| n.core.content.as_deref() == Some("one\n\ntwo\n")),
                    "{case}: {:?}",
                    out.nodes
                ),
                (None, Err(RunFileError::Read { path: named, .. })) => {
                    assert_eq!(named, path, "{case}");
                }
                (_, other) => panic!("{case}: {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn doc_route_without_a_configured_loader_is_a_typed_error_not_a_skip() {
        let (dir, root) = root();
        std::fs::write(dir.path().join("paper.pdf"), b"%PDF-1.4\n%%EOF").unwrap();
        let path = camino::Utf8PathBuf::from("paper.pdf");

        let reader = fresh_store().await;
        let parser = FileParser::new();
        let (blobs, _blob_dir) = blob_store();
        let walked = WalkedFile {
            path: path.clone(),
            route: router::route(&path).expect("a parseable fixture"),
        };
        assert_eq!(walked.route, Route::Doc);

        let error = run_file::<_, NoLoader, _>(
            &parser,
            &reader,
            None,
            &blobs,
            &artifact(),
            Snapshot::new(1),
            &SourceTree::dir(root.clone()),
            &walked,
            None,
            SplitSize::declared(std::num::NonZeroUsize::new(4000).expect("positive")),
            Splitter::Lines,
        )
        .await
        .expect_err("a document with no reader cannot be built");

        let RunFileError::NoReader { path: named } = &error else {
            panic!("expected RunFileError::NoReader, got {error:?}");
        };
        assert_eq!(named, &path);
        assert!(error.to_string().contains("doc.pdfium_lib_path"), "{error}");
    }
}
