//! The prompt gate inside a real ingest (DL-378 items 7 and 8): a profile owes
//! a body only for the kinds THIS walk will summarize, and a miss refuses
//! after the walk and before the first write.
//!
//! Production everywhere but one seam: real libsql, real walker and builders,
//! real settings.db seeded by the production pass, the gate the hosts install.
//! The doubled seam is `hylla_doc::DocLoader`, because the shipped loader binds
//! a native library this workspace does not vendor; nothing here asserts PDF
//! extraction.

use std::collections::BTreeSet;
use std::sync::Arc;

use camino::Utf8PathBuf;
use futures::StreamExt;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::{DocLoader, LoadedDoc, LoadedPage};
use hylla_ingest::{EmbeddingUnits, IngestError, IngestPipeline, testing};
use hylla_model::{ArtifactRef, EdgeQuery, Node, NodeQuery, Scope, Snapshot};
use hylla_prompt::{ProfileResolveError, SUMMARIZE_ACTION, Taxonomy, resolve_ingest_declaration};
use hylla_settings::{ProfileName, SettingsDb};
use hylla_storage::BlobStore;
use hylla_storage_libsql::LibsqlStorage;
use pretty_assertions::assert_eq;
use tempfile::TempDir;

#[derive(Debug, thiserror::Error)]
enum TestDocLoadError {
    #[error("not a pdf")]
    NotPdf,
    #[error(transparent)]
    Blob(#[from] hylla_storage::StorageError),
}

/// One page of fixed text per `%PDF-` file, with Layer0 and Layer1 refs from
/// the caller's real blob store.
struct OnePageLoader;

impl DocLoader for OnePageLoader {
    type Error = TestDocLoadError;

    async fn load<B: BlobStore>(
        &self,
        bytes: Vec<u8>,
        blobs: &B,
    ) -> Result<LoadedDoc, TestDocLoadError> {
        if !bytes.starts_with(b"%PDF-") {
            return Err(TestDocLoadError::NotPdf);
        }
        let raw = blobs.put(&bytes, "application/pdf").await?;
        let image = blobs.put(&bytes, "image/png").await?;
        Ok(LoadedDoc {
            raw,
            pages: vec![LoadedPage {
                index: 0,
                image,
                text: "A paper about gates. It has one page of text.".to_owned(),
            }],
            gate_warnings: Vec::new(),
        })
    }
}

/// The coordinates a Markdown + PDF corpus reaches under the shipped
/// taxonomy. `code.project` is the ARTIFACT node's key: every ingest mints that
/// node and the shipped declaration files it under a `code.` key.
/// The artifact type every ingest here declares.
const FIXTURE_TYPE: &str = "notes-papers";

/// The break points [`FIXTURE_TYPE`] declares. The ingests here cut nothing,
/// so no size of theirs can disagree with it.
const FIXTURE_SPLIT: hylla_model::TypeSplit = hylla_model::TypeSplit {
    splitter: hylla_model::Splitter::Lines,
    max_chars: std::num::NonZeroUsize::new(4000).expect("positive"),
};

const DOCS_KEYS: [&str; 6] = [
    "code.project",
    "markdown.document",
    "markdown.section",
    "paper.chunk",
    "paper.page",
    "paper.paper",
];

struct Fixture {
    storage: Arc<LibsqlStorage>,
    /// A second connection to the corpus file: embedding rows are read by SQL,
    /// because no storage read enumerates every facet and window.
    corpus: libsql::Connection,
    _corpus_dir: TempDir,
    settings: SettingsDb,
    repo: TempDir,
    _blobs: TempDir,
    blob_root: Utf8PathBuf,
    artifact: ArtifactRef,
}

impl Fixture {
    async fn new() -> Self {
        let corpus_dir = TempDir::new().expect("corpus dir");
        let corpus_path = corpus_dir.path().join("hylla.db");
        let storage = LibsqlStorage::open_local(&corpus_path)
            .await
            .expect("open corpus");
        storage
            .configure_embedding_dim(testing::dimension())
            .expect("width before schema");
        storage.ensure_schema().await.expect("schema");
        let corpus = libsql::Builder::new_local(&corpus_path)
            .build()
            .await
            .expect("open corpus file")
            .connect()
            .expect("connect");
        let settings = SettingsDb::open_in_memory().await.expect("settings.db");
        settings
            .seed_default_ingest_declarations()
            .await
            .expect("seed the shipped unit declarations");

        let repo = TempDir::new().expect("repo");
        std::fs::write(
            repo.path().join("README.md"),
            "# Notes\n\nIntro.\n\n## Usage\n\nUse it.\n",
        )
        .expect("write markdown");
        std::fs::write(repo.path().join("paper.pdf"), b"%PDF-1.4\n%fixture\n").expect("pdf");

        let blobs = TempDir::new().expect("blobs");
        let blob_root = Utf8PathBuf::from_path_buf(blobs.path().to_path_buf()).expect("utf8");
        Self {
            storage: Arc::new(storage),
            corpus,
            _corpus_dir: corpus_dir,
            settings,
            repo,
            _blobs: blobs,
            blob_root,
            artifact: ArtifactRef::new("github.com/hylla-io/docs-gate", "main").expect("ref"),
        }
    }

    fn root(&self) -> Utf8PathBuf {
        Utf8PathBuf::from_path_buf(self.repo.path().to_path_buf()).expect("utf8")
    }

    /// A profile holding a body at exactly `keys`, serving [`FIXTURE_TYPE`].
    async fn profile(&self, group: &str, keys: &[&str]) {
        let name = ProfileName::parse(group).expect("name");
        self.settings.group_create(&name).await.expect("create");
        for key in keys {
            self.settings
                .prompt_upsert(
                    &[],
                    &name,
                    key,
                    SUMMARIZE_ACTION,
                    &format!("summarize {key}"),
                )
                .await
                .expect("seed body");
        }
        let fixture_type = ProfileName::parse(FIXTURE_TYPE).expect("type name");
        if self
            .settings
            .artifact_type_get(&fixture_type)
            .await
            .is_err()
        {
            self.settings
                .artifact_type_create(
                    &fixture_type,
                    &hylla_settings::Description::parse("Notes, papers and a little Rust.")
                        .expect("description"),
                    &["markdown".into(), "pdf".into(), "rust".into()],
                    FIXTURE_SPLIT,
                )
                .await
                .expect("declare the type");
        }
        self.settings
            .prompt_group_types_set(&name, &[fixture_type])
            .await
            .expect("serve the type");
    }

    /// One ingest the way every host runs it: the shared entry point resolves
    /// the gate, the pipeline runs it after the walk.
    async fn ingest(&self, profile: &str, snapshot: i64) -> Outcome {
        self.ingest_with(profile, snapshot, Some(OnePageLoader))
            .await
    }

    async fn ingest_with(
        &self,
        profile: &str,
        snapshot: i64,
        loader: Option<OnePageLoader>,
    ) -> Outcome {
        let declaration = resolve_ingest_declaration(
            &Taxonomy::resolve(None, Some(&self.settings))
                .await
                .expect("taxonomy"),
            &self.settings,
            FIXTURE_TYPE,
            profile,
            SUMMARIZE_ACTION,
        )
        .await
        .expect("the declaration resolves");
        let units = EmbeddingUnits::new(self.settings.unit_rules_all().await.expect("rules"))
            .expect("units");
        let containers = self
            .settings
            .unit_language_containers()
            .await
            .expect("containers");
        declaration
            .install(
                IngestPipeline::from_shared(
                    Arc::clone(&self.storage),
                    loader,
                    FsBlobStore::new(self.blob_root.clone()),
                )
                .with_language_servers(testing::serverless_languages())
                .with_content_embedding(testing::content_embedding_runtime())
                .with_embedding_units(units)
                .with_language_containers(containers),
            )
            .ingest(
                &self.root(),
                self.artifact.clone(),
                Snapshot::committed(snapshot).expect("band"),
            )
            .await
            .map_err(Box::new)
    }

    /// Everything a write could move: the mutation epoch, the head, the
    /// checkpoint, every open node and edge, and every embedding row in any
    /// facet or window.
    async fn graph_state(&self) -> GraphState {
        let epoch = self
            .storage
            .artifact_mutation_epoch(&self.artifact)
            .await
            .expect("epoch");
        let head = format!(
            "{:?}",
            self.storage
                .graph_head(Some(Scope::Artifact(self.artifact.clone())))
                .await
                .expect("head")
        );
        let checkpoint = format!(
            "{:?}",
            self.storage
                .ingest_checkpoint(&self.artifact)
                .await
                .expect("checkpoint")
        );
        let mut nodes = Vec::new();
        let mut stream = self.storage.nodes(NodeQuery {
            scope: Some(Scope::Artifact(self.artifact.clone())),
            ..Default::default()
        });
        while let Some(node) = stream.next().await {
            nodes.push(node.expect("node"));
        }
        nodes.sort_by(|a, b| a.core.id.cmp(&b.core.id));

        let mut edges = Vec::new();
        let mut stream = self.storage.edges(EdgeQuery {
            scope: Some(Scope::Artifact(self.artifact.clone())),
            ..Default::default()
        });
        while let Some(edge) = stream.next().await {
            edges.push(format!("{:?}", edge.expect("edge")));
        }
        edges.sort();

        // Keyed on `node_id`, never `count(*)`: the vector index misplans a
        // count over this table.
        let mut rows = self
            .corpus
            .query(
                "SELECT node_id, facet, version_start, version_end, hex(embedding) \
                 FROM node_embeddings WHERE artifact_id = ?1 \
                 ORDER BY node_id, facet, version_start",
                [self.artifact.artifact_id.as_str()],
            )
            .await
            .expect("embedding rows");
        let mut embeddings = Vec::new();
        while let Some(row) = rows.next().await.expect("row") {
            embeddings.push(format!(
                "{} {} {} {:?} {}",
                row.get::<String>(0).expect("node_id"),
                row.get::<String>(1).expect("facet"),
                row.get::<i64>(2).expect("version_start"),
                row.get::<Option<i64>>(3).expect("version_end"),
                row.get::<String>(4).expect("embedding"),
            ));
        }

        GraphState {
            epoch,
            head,
            checkpoint,
            nodes,
            edges,
            embeddings,
        }
    }
}

#[derive(Debug, PartialEq)]
struct GraphState {
    epoch: u64,
    head: String,
    checkpoint: String,
    nodes: Vec<Node>,
    edges: Vec<String>,
    embeddings: Vec<String>,
}

/// Boxed: the pipeline's error is wider than clippy allows an `Err` to be.
type Outcome = Result<hylla_ingest::IngestReport, Box<IngestError<TestDocLoadError>>>;

/// The prompt gate's refusal out of an ingest that must have refused.
fn refusal(outcome: Outcome, why: &str) -> ProfileResolveError {
    match *outcome.expect_err(why) {
        IngestError::PlanRefused(refused) => *refused
            .downcast::<ProfileResolveError>()
            .expect("the prompt gate's own refusal"),
        other => panic!("expected the prompt gate to refuse, got {other:?}"),
    }
}

fn missing_keys(err: &ProfileResolveError) -> BTreeSet<String> {
    match err {
        ProfileResolveError::MissingTemplate { missing, .. } => missing
            .as_slice()
            .iter()
            .map(|m| m.node_type.clone())
            .collect(),
        other => panic!("expected a missing-template refusal, got {other:?}"),
    }
}

/// A Markdown + PDF corpus ingests under a profile holding markdown bodies,
/// paper bodies and the artifact node's body — and no code body at all.
///
/// The control is an EMPTY profile over the same corpus, whose refusal lists
/// exactly what the walk needs: without it a gate that demanded nothing would
/// pass the accept half too.
#[tokio::test]
async fn a_markdown_and_pdf_corpus_ingests_under_a_docs_only_profile() {
    let fx = Fixture::new().await;
    fx.profile("empty", &[]).await;
    fx.profile("docs", &DOCS_KEYS).await;

    let need = missing_keys(&refusal(
        fx.ingest("empty", 1).await,
        "an empty profile cannot serve this corpus",
    ));
    assert_eq!(
        need,
        DOCS_KEYS.iter().map(|k| (*k).to_owned()).collect(),
        "the walk's needs are not exactly the docs coordinates"
    );

    let report = fx.ingest("docs", 1).await.expect("the docs profile serves");
    assert_eq!(report.files_ingested, 2, "{report:?}");
    let kinds: BTreeSet<String> = fx
        .graph_state()
        .await
        .nodes
        .iter()
        .map(|n| n.core.kind.to_string())
        .collect();
    for minted in [
        "doc.File",
        "doc.Section",
        "doc.Doc",
        "doc.Page",
        "doc.Chunk",
    ] {
        assert!(kinds.contains(minted), "{minted} not built: {kinds:?}");
    }
}

/// With no document loader the PDF cannot be parsed, so the whole ingest
/// refuses naming the reader setting — before the prompt gate, which would
/// otherwise have asked for paper bodies. The control is the same corpus WITH a
/// loader under the same profile, which reaches the gate and refuses naming the
/// paper keys.
#[tokio::test]
async fn a_pdf_no_loader_will_read_refuses_before_the_prompt_gate() {
    let fx = Fixture::new().await;
    let markdown_only = ["code.project", "markdown.document", "markdown.section"];
    fx.profile("notes", &markdown_only).await;

    let err = refusal(
        fx.ingest("notes", 1).await,
        "with a loader the PDF is built and needs paper bodies",
    );
    assert!(
        missing_keys(&err).iter().all(|k| k.starts_with("paper.")),
        "{err}"
    );

    let before = fx.graph_state().await;
    match *fx
        .ingest_with("notes", 1, None)
        .await
        .expect_err("an unreadable PDF refuses")
    {
        IngestError::Unparseable(refusal) => {
            assert!(
                refusal.to_string().contains("doc.pdfium_lib_path"),
                "{refusal}"
            );
        }
        other => panic!("expected Unparseable, got {other:?}"),
    }
    assert_eq!(fx.graph_state().await, before, "the refused ingest wrote");
}

/// Adding ONE Rust file to that corpus refuses, naming `code.function` and
/// the rust files that brought it in — and the graph is exactly as it was.
#[tokio::test]
async fn one_rust_file_refuses_naming_the_kind_and_language_with_the_graph_untouched() {
    let fx = Fixture::new().await;
    fx.profile("docs", &DOCS_KEYS).await;
    fx.ingest("docs", 1).await.expect("the docs corpus ingests");
    let before = fx.graph_state().await;
    // Each half must hold rows, or an equal empty half proves nothing.
    assert!(
        !before.nodes.is_empty() && !before.edges.is_empty() && !before.embeddings.is_empty(),
        "nothing published, so no write can be seen: {before:?}"
    );

    std::fs::write(
        fx.repo.path().join("lib.rs"),
        "fn answer() -> i32 {\n    42\n}\n",
    )
    .expect("write rust");
    let err = refusal(
        fx.ingest("docs", 2).await,
        "a rust file needs code bodies the profile lacks",
    );

    let rendered = err.to_string();
    for part in ["docs", "code.function", "code.function_item", "rust files"] {
        assert!(rendered.contains(part), "{part:?} unnamed in: {rendered}");
    }
    assert!(missing_keys(&err).contains("code.function"), "{rendered}");
    assert!(
        !missing_keys(&err)
            .iter()
            .any(|k| k.starts_with("markdown.") || k.starts_with("paper.")),
        "the refusal asked again for bodies the profile holds: {rendered}"
    );
    assert_eq!(fx.graph_state().await, before, "the refused ingest wrote");
}
