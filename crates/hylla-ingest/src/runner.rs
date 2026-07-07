//! Per-file ingest routing: dispatches one [`WalkedFile`] to its builder
//! (bage decl-tree, markdown §6.9 section-chain, or the non-byte-addressable
//! doc-load spine) and folds the result into one uniform [`FileOutcome`]
//! shape, so [`crate::pipeline::IngestPipeline::ingest`] only has to
//! accumulate per-file output instead of re-deriving the
//! bage-vs-markdown-vs-doc fork [`crate::router::route`] already decided.

use bage::parser::Lang;
use camino::Utf8PathBuf;
use hylla_doc::DocLoader;
use hylla_model::{ArtifactRef, Edge, Node, Version};
use hylla_storage::BlobStore;
use thiserror::Error;

use crate::builder::code::{BuildError, CodeBuilder};
use crate::builder::doc::{DocBuildError, DocBuilder};
use crate::builder::docload::{DocLoadBuildError, DocLoadBuilder};
use crate::builder::registry::NodeLookup;
use crate::parser::{FileParser, ParseFileError};
use crate::report::{SkipReason, SkippedFile};
use crate::router::Route;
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
}

/// One walked file's outcome: built into graph content, or explicitly
/// skipped with a reported reason — never silently dropped (SPEC §1.1.22 NO
/// SILENT CAPS).
#[derive(Debug)]
pub enum FileOutcome {
    /// The file was built into graph content.
    Built(FileBuildOutput),
    /// The file was skipped — see [`SkippedFile::reason`].
    Skipped(SkippedFile),
}

/// Routes and builds one walked file.
///
/// Markdown (`Route::Bage` with [`Lang::Markdown`]) uses [`DocBuilder`]'s
/// §6.9 section-chain builder rather than [`CodeBuilder`]'s decl-tree
/// builder — see `crate::builder::doc`'s module doc for why (bage's outline
/// is empty for markdown). Every other `Route::Bage` language goes through
/// [`FileParser`] + [`CodeBuilder`]. `Route::Doc` goes through
/// [`DocLoadBuilder`] when `doc_loader` is configured, or is reported as
/// [`FileOutcome::Skipped`] with [`SkipReason::NoDocLoaderConfigured`] when
/// it is not — so ingesting a code-only repo never needs the native pdfium
/// library bound.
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
    version: Version,
    walked: &WalkedFile,
) -> Result<FileOutcome, RunFileError<R::Error, L::Error>>
where
    R: NodeLookup,
    L: DocLoader,
    B: BlobStore,
{
    match walked.route {
        Route::Doc => {
            let Some(loader) = doc_loader else {
                return Ok(FileOutcome::Skipped(SkippedFile {
                    path: walked.path.clone(),
                    reason: SkipReason::NoDocLoaderConfigured,
                }));
            };
            let out = DocLoadBuilder::new(loader)
                .build_file(artifact, version, &walked.path, blobs)
                .await?;
            let blobs_stored = u64::from(out.raw.is_some()) + out.pages.len() as u64;
            Ok(FileOutcome::Built(FileBuildOutput {
                nodes: out.nodes,
                edges: out.edges,
                blobs_stored,
            }))
        }
        Route::Bage(Lang::Markdown) => {
            let out = DocBuilder::new(code_reader)
                .build_file(artifact, version, &walked.path)
                .await?;
            Ok(FileOutcome::Built(FileBuildOutput {
                nodes: out.nodes,
                edges: out.edges,
                blobs_stored: 0,
            }))
        }
        Route::Bage(_) => {
            let parsed = parser
                .parse_file(&walked.path)
                .map_err(|source| RunFileError::Parse {
                    path: walked.path.clone(),
                    source,
                })?;
            let out = CodeBuilder::new(code_reader)
                .build_file(artifact, version, &parsed)
                .await?;
            Ok(FileOutcome::Built(FileBuildOutput {
                nodes: out.nodes,
                edges: out.edges,
                blobs_stored: 0,
            }))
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

    fn blob_store() -> (FsBlobStore, TempDir) {
        let dir = TempDir::new().expect("tempdir");
        let root =
            camino::Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        (FsBlobStore::new(root), dir)
    }

    #[tokio::test]
    async fn bage_code_route_builds_via_code_builder() {
        let dir = TempDir::new().unwrap();
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("lib.rs")).expect("utf8 path");
        std::fs::write(&path, "fn foo() -> i32 {\n    1\n}\n").unwrap();

        let reader = SeededReader(Mutex::new(HashMap::new()));
        let parser = FileParser::new();
        let (blobs, _blob_dir) = blob_store();
        let walked = WalkedFile {
            path: path.clone(),
            route: router::route(&path),
        };

        let outcome = run_file::<_, UnusedDocLoader, _>(
            &parser,
            &reader,
            None,
            &blobs,
            &artifact(),
            Version::new(1),
            &walked,
        )
        .await
        .expect("run_file succeeds for a bage code route");

        let FileOutcome::Built(out) = outcome else {
            panic!("expected FileOutcome::Built for a code file");
        };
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
        let dir = TempDir::new().unwrap();
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("README.md")).expect("utf8 path");
        std::fs::write(&path, "# Title\n\nBody.\n").unwrap();

        let reader = SeededReader(Mutex::new(HashMap::new()));
        let parser = FileParser::new();
        let (blobs, _blob_dir) = blob_store();
        let walked = WalkedFile {
            path: path.clone(),
            route: router::route(&path),
        };

        let outcome = run_file::<_, UnusedDocLoader, _>(
            &parser,
            &reader,
            None,
            &blobs,
            &artifact(),
            Version::new(1),
            &walked,
        )
        .await
        .expect("run_file succeeds for a markdown route");

        let FileOutcome::Built(out) = outcome else {
            panic!("expected FileOutcome::Built for a markdown file");
        };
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
    async fn doc_route_without_a_configured_loader_is_skipped_not_errored() {
        let dir = TempDir::new().unwrap();
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("paper.pdf")).expect("utf8 path");
        std::fs::write(&path, b"%PDF-1.4\n%%EOF").unwrap();

        let reader = SeededReader(Mutex::new(HashMap::new()));
        let parser = FileParser::new();
        let (blobs, _blob_dir) = blob_store();
        let walked = WalkedFile {
            path: path.clone(),
            route: router::route(&path),
        };
        assert_eq!(walked.route, Route::Doc);

        let outcome = run_file::<_, UnusedDocLoader, _>(
            &parser,
            &reader,
            None,
            &blobs,
            &artifact(),
            Version::new(1),
            &walked,
        )
        .await
        .expect("a missing DocLoader is a reported skip, not an error");

        let FileOutcome::Skipped(skip) = outcome else {
            panic!("expected FileOutcome::Skipped when no DocLoader is configured");
        };
        assert_eq!(skip.path, path);
        assert_eq!(skip.reason, SkipReason::NoDocLoaderConfigured);
    }
}
