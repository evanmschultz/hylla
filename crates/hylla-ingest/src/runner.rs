//! Per-file ingest routing: dispatches one [`WalkedFile`] to its builder
//! (bage decl-tree, markdown §6.9 section-chain, or the non-byte-addressable
//! doc-load spine) and folds the result into one uniform [`FileOutcome`]
//! shape, so [`crate::pipeline::IngestPipeline::ingest`] only has to
//! accumulate per-file output instead of re-deriving the
//! bage-vs-markdown-vs-doc fork [`crate::router::route`] already decided.

use bage::parser::Lang;
use camino::{Utf8Path, Utf8PathBuf};
use hylla_doc::DocLoader;
use hylla_model::{ArtifactRef, Edge, HashHex, Node, Snapshot, Splitter};
use hylla_storage::BlobStore;
use thiserror::Error;

use crate::builder::code::{BuildError, CodeBuilder};
use crate::builder::doc::{DocBuildError, DocBuilder};
use crate::builder::docload::{DocLoadBuildError, DocLoadBuilder};
use crate::builder::plain::{self, TextRouteError};
use crate::builder::registry::NodeLookup;
use crate::parser::{FileParser, ParseFileError};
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
    /// A plain-text file reached the build with no declared split size. The
    /// pipeline refuses such a walk before any write; a direct caller meets
    /// this.
    #[error(
        "{path} is routed to the plain-text split, which needs a declared split size and none is set"
    )]
    NoSplitSize {
        /// The plain-text file.
        path: Utf8PathBuf,
    },
}

/// Errors building one `Route::Bage` file (code decl-tree or markdown
/// §6.9 section-chain) — the `DocLoader`-free subset of [`RunFileError`] that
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
    /// Raw-byte hash of the file as the FIRST parse read it (code route only;
    /// `None` for markdown/doc, which produce no cross-file linkage). Threaded
    /// to `extract_linkage` so its independent re-read is cross-checked against
    /// these bytes — a mismatch (mid-ingest editor save) is fail-loud, closing
    /// the TOCTOU divergence window between the two reads.
    pub file_raw_hash: Option<HashHex>,
}

/// One walked file's outcome. A file that cannot be built is an error, never
/// a skip (SPEC INV-218).
#[derive(Debug)]
pub enum FileOutcome {
    /// The file was built into graph content.
    Built(FileBuildOutput),
}

/// Routes and builds one walked file.
///
/// Markdown (`Route::Bage` with [`Lang::Markdown`]) uses [`DocBuilder`]'s
/// §6.9 section-chain builder rather than [`CodeBuilder`]'s decl-tree
/// builder — see `crate::builder::doc`'s module doc for why (bage's outline
/// is empty for markdown). Every other `Route::Bage` language goes through
/// [`FileParser`] + [`CodeBuilder`]. `Route::Doc` goes through
/// [`DocLoadBuilder`] when `doc_loader` is configured, and is
/// [`RunFileError::NoReader`] when it is not.
///
/// The file's bytes come from `source` (the declared branch's blob, or the
/// disk file for a non-git root) and are keyed on root-relative
/// `walked.path`. `split` is the declared size a paged document's text is
/// chunked at, under the type's `splitter`; `None` keeps each page one chunk.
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
    split: Option<SplitSize>,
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
                .with_split(split, splitter)
                .build_bytes(artifact, version, &walked.path, bytes, blobs)
                .await?;
            let blobs_stored = u64::from(out.raw.is_some()) + out.pages.len() as u64;
            Ok(FileOutcome::Built(FileBuildOutput {
                nodes: out.nodes,
                edges: out.edges,
                blobs_stored,
                // Doc route produces no cross-file linkage → no re-read to guard.
                file_raw_hash: None,
            }))
        }
        FileBuilder::Section | FileBuilder::Code => Ok(FileOutcome::Built(
            run_bage_file(parser, code_reader, artifact, version, source, walked).await?,
        )),
        text_route @ (FileBuilder::PlainText | FileBuilder::Jsonl | FileBuilder::Dotenv) => {
            let src = source
                .read(&walked.path)
                .map_err(|source| RunFileError::Read {
                    path: walked.path.clone(),
                    source,
                })?;
            let out = match text_route {
                FileBuilder::Jsonl => plain::build_jsonl(artifact, version, &walked.path, &src)?,
                FileBuilder::Dotenv => plain::build_dotenv(artifact, version, &walked.path, &src)?,
                _ => {
                    let size = split.ok_or_else(|| RunFileError::NoSplitSize {
                        path: walked.path.clone(),
                    })?;
                    plain::build_plain_text(artifact, version, &walked.path, &src, size)?
                }
            };
            Ok(FileOutcome::Built(FileBuildOutput {
                nodes: out.nodes,
                edges: out.edges,
                blobs_stored: 0,
                // No cross-file linkage is read from a text route.
                file_raw_hash: None,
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
            Ok(crate::builder::doc::minted_kinds(&walked.path, &src)?)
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

/// Builds one `Route::Bage` file — markdown via [`DocBuilder`]'s §6.9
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
    match builder_for(walked.route) {
        FileBuilder::Section => {
            let src = source
                .read(&walked.path)
                .map_err(|source| DocBuildError::Read {
                    path: walked.path.clone(),
                    source,
                })?;
            let out = DocBuilder::new(code_reader)
                .build_bytes(artifact, version, &walked.path, &src)
                .await?;
            Ok(FileBuildOutput {
                nodes: out.nodes,
                edges: out.edges,
                blobs_stored: 0,
                // Markdown produces no cross-file linkage → no re-read to guard.
                file_raw_hash: None,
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
            let parsed = parser
                .parse_bytes(&walked.path, &src)
                .map_err(parse_failed)?;
            // Captured BEFORE `parsed` is consumed — the linkage re-read is
            // cross-checked against these first-read bytes (TOCTOU guard).
            let file_raw_hash = Some(parsed.file_raw_hash.clone());
            let out = CodeBuilder::new(code_reader)
                .build_file(artifact, version, &parsed)
                .await?;
            Ok(FileBuildOutput {
                nodes: out.nodes,
                edges: out.edges,
                blobs_stored: 0,
                file_raw_hash,
            })
        }
        FileBuilder::Page | FileBuilder::PlainText | FileBuilder::Jsonl | FileBuilder::Dotenv => {
            unreachable!(
                "run_bage_file only handles Route::Bage; every other route goes to run_file's serial path"
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::convert::Infallible;
    use std::sync::Mutex;

    use hylla_blob_fs::FsBlobStore;
    use hylla_model::{ArtifactRef, NodeId, Scope};
    use pretty_assertions::assert_eq;
    use tempfile::TempDir;

    use super::*;
    use crate::router;

    /// An observation-only, in-memory spy over [`NodeLookup`] — mirrors
    /// `crate::builder::registry::tests::SeededReader`. Kept local (not
    /// shared) since it is a handful of lines and each module in this crate
    /// already keeps its own copy per its existing convention.
    struct SeededReader(Mutex<HashMap<String, Node>>);

    #[async_trait::async_trait]
    impl NodeLookup for SeededReader {
        type Error = Infallible;
        async fn lookup(&self, _scope: &Scope, id: &NodeId) -> Result<Option<Node>, Infallible> {
            Ok(self.0.lock().unwrap().get(id.as_str()).cloned())
        }
    }

    /// A `DocLoader` whose `Error` type participates in `RunFileError`'s
    /// generic bound but is never actually invoked by these tests (no
    /// `Route::Doc` fixture here) — only its `type Error` needs to exist so
    /// `run_file`'s `L` type parameter can be instantiated concretely
    /// without requiring the native pdfium library at all.
    struct UnusedDocLoader;

    #[derive(Debug, thiserror::Error)]
    #[error("unused doc loader was invoked")]
    struct UnusedDocLoaderError;

    impl DocLoader for UnusedDocLoader {
        type Error = UnusedDocLoaderError;
        async fn load<B: BlobStore>(
            &self,
            _bytes: Vec<u8>,
            _blobs: &B,
        ) -> Result<hylla_doc::LoadedDoc, Self::Error> {
            Err(UnusedDocLoaderError)
        }
    }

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

        let reader = SeededReader(Mutex::new(HashMap::new()));
        let parser = FileParser::new();
        let (blobs, _blob_dir) = blob_store();
        let walked = WalkedFile {
            path: path.clone(),
            route: router::route(&path).expect("a parseable fixture"),
        };

        let outcome = run_file::<_, UnusedDocLoader, _>(
            &parser,
            &reader,
            None,
            &blobs,
            &artifact(),
            Snapshot::new(1),
            &SourceTree::dir(root.clone()),
            &walked,
            None,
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

        let reader = SeededReader(Mutex::new(HashMap::new()));
        let parser = FileParser::new();
        let (blobs, _blob_dir) = blob_store();
        let walked = WalkedFile {
            path: path.clone(),
            route: router::route(&path).expect("a parseable fixture"),
        };

        let outcome = run_file::<_, UnusedDocLoader, _>(
            &parser,
            &reader,
            None,
            &blobs,
            &artifact(),
            Snapshot::new(1),
            &SourceTree::dir(root.clone()),
            &walked,
            None,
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
    }

    #[tokio::test]
    async fn doc_route_without_a_configured_loader_is_a_typed_error_not_a_skip() {
        let (dir, root) = root();
        std::fs::write(dir.path().join("paper.pdf"), b"%PDF-1.4\n%%EOF").unwrap();
        let path = camino::Utf8PathBuf::from("paper.pdf");

        let reader = SeededReader(Mutex::new(HashMap::new()));
        let parser = FileParser::new();
        let (blobs, _blob_dir) = blob_store();
        let walked = WalkedFile {
            path: path.clone(),
            route: router::route(&path).expect("a parseable fixture"),
        };
        assert_eq!(walked.route, Route::Doc);

        let error = run_file::<_, UnusedDocLoader, _>(
            &parser,
            &reader,
            None,
            &blobs,
            &artifact(),
            Snapshot::new(1),
            &SourceTree::dir(root.clone()),
            &walked,
            None,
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
