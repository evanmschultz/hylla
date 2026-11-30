//! What the batched-pass tests share: a traced ingest of a small Rust crate
//! by a real rust-analyzer session, the edges a pass wrote, and the most
//! requests one session had outstanding during a phase.
//!
//! A pass that waits for each answer before the next ask never has more than
//! one request outstanding on a session. Grouping by session matters: two
//! sessions asking one at a time each would still overlap in a merged count.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

use camino::Utf8PathBuf;
use futures::TryStreamExt;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::PdfiumDocLoader;
use hylla_ingest::lsp::trace::TraceDeclaration;
use hylla_ingest::pipeline::IngestPipeline;
use hylla_ingest::testing;
use hylla_model::{ArtifactRef, EdgeQuery, NodeId, NodeQuery, Scope, Snapshot};
use hylla_storage_sqlite::SqliteStorage;
use tempfile::TempDir;

/// The graph one traced ingest wrote, and its request trace.
pub struct Traced {
    storage: SqliteStorage,
    artifact: ArtifactRef,
    /// The request trace, one JSON event per line.
    pub trace: String,
}

fn utf8(dir: &TempDir) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir")
}

/// Ingests one Rust crate made of `files` (root-relative path and text; its
/// `Cargo.toml` is written here) with one rust-analyzer session that keeps up
/// to four requests in flight, tracing every request.
pub async fn ingest_traced(name: &str, files: &[(&str, String)]) -> Traced {
    let repo = TempDir::new().expect("repo tempdir");
    let root = utf8(&repo);
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, text).expect("write fixture file");
    };
    write(
        "Cargo.toml",
        &format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
             [lib]\npath = \"src/lib.rs\"\n\n[workspace]\n"
        ),
    );
    for (path, text) in files {
        write(path, text);
    }
    let blobs = TempDir::new().expect("blob tempdir");
    let workspace = TempDir::new().expect("workspace tempdir");
    let traces = TempDir::new().expect("trace tempdir");
    let trace_path = utf8(&traces).join("requests.jsonl");

    let storage = SqliteStorage::open_in_memory().await.expect("open");
    storage
        .configure_embedding_dim(testing::dimension())
        .expect("configure embedding dimension before schema");
    storage.ensure_schema().await.expect("ensure_schema");
    let servers = testing::rust_analyzer()
        .in_workspace_root(utf8(&workspace))
        .with_session_bounds(hylla_ingest::SessionBounds {
            initialize_timeout: Duration::from_secs(60),
            call_timeout: Duration::from_secs(10),
            rename_deadline: Duration::from_secs(10),
            rename_retry: Duration::from_millis(50),
            query_deadline: Duration::from_secs(10),
            query_retry: Duration::from_millis(50),
            ready_deadline: Duration::from_secs(120),
            ready_retry: Duration::from_millis(50),
            shutdown_timeout: Duration::from_secs(2),
            exit_deadline: Duration::from_secs(2),
            exit_poll: Duration::from_millis(20),
            ..Default::default()
        })
        .with_session_pool_policy(hylla_ingest::SessionPoolPolicy {
            idle_timeout: Duration::ZERO,
            max_idle: 0,
            query_parallelism: std::num::NonZeroUsize::MIN,
            query_in_flight: std::num::NonZeroUsize::new(4).expect("nonzero"),
        });
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(
        storage.clone(),
        None,
        FsBlobStore::new(utf8(&blobs)),
    )
    .with_content_embedding(testing::content_embedding_runtime())
    .with_embedding_units(testing::shipped_embedding_units())
    .with_language_servers(servers);

    let artifact = ArtifactRef::new(format!("example/{name}"), "main").expect("artifact");
    pipeline
        .ingest_with_publication_and_trace(
            &root,
            artifact.clone(),
            Snapshot::committed(1).expect("snapshot"),
            None,
            Some(&TraceDeclaration {
                path: trace_path.clone(),
                capacity: std::num::NonZeroUsize::new(1 << 16).expect("nonzero"),
            }),
        )
        .await
        .expect("ingest");
    let trace = std::fs::read_to_string(&trace_path).expect("read trace");
    Traced {
        storage,
        artifact,
        trace,
    }
}

impl Traced {
    /// Every edge of `provenance` and `verb`, as (from, to) node names; a
    /// file's node is named by its root-relative path.
    pub async fn edges(&self, provenance: &str, verb: &str) -> BTreeSet<(String, String)> {
        let scope = Scope::Artifact(self.artifact.clone());
        let names: HashMap<NodeId, String> = self
            .storage
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            })
            .try_collect::<Vec<_>>()
            .await
            .expect("open nodes")
            .into_iter()
            .map(|node| (node.core.id, node.core.name.to_string()))
            .collect();
        let name = |id: &NodeId| names.get(id).cloned().unwrap_or_else(|| id.to_string());
        self.storage
            .edges(EdgeQuery {
                scope: Some(scope),
                ..Default::default()
            })
            .try_collect::<Vec<_>>()
            .await
            .expect("open edges")
            .into_iter()
            .filter(|e| {
                e.algo_provenance.as_str() == provenance && e.relation_kind.as_deref() == Some(verb)
            })
            .map(|e| (name(&e.from), name(&e.to)))
            .collect()
    }

    /// Fails unless some session of `phase` had more than one request
    /// outstanding at once.
    pub fn assert_overlap(&self, phase: &str) {
        let most = most_outstanding_by_session(&self.trace, phase);
        assert!(!most.is_empty(), "the {phase} phase traced no request");
        assert!(
            most.values().any(|&n| n > 1),
            "no session of {phase} had more than one request outstanding: {most:?}"
        );
    }
}

/// One request of the trace: where its send and its end sit in the file.
#[derive(Default)]
struct Span {
    sent: Option<usize>,
    ended: Option<usize>,
}

/// The most requests one session had sent and not yet seen answered during
/// `phase`, for each session the phase used.
pub fn most_outstanding_by_session(trace: &str, phase: &str) -> BTreeMap<String, usize> {
    let mut spans: BTreeMap<(String, u64), Span> = BTreeMap::new();
    for (at, line) in trace.lines().enumerate() {
        let event: serde_json::Value = serde_json::from_str(line).expect("trace line is JSON");
        if event["phase"] != phase {
            continue;
        }
        let Some(id) = event["request_id"].as_u64() else {
            continue;
        };
        let session = event["session"].as_str().expect("session").to_owned();
        let span = spans.entry((session, id)).or_default();
        match event["hop"].as_str().expect("hop") {
            "send" => {
                span.sent.get_or_insert(at);
            }
            "reply" | "timeout" | "discarded" => {
                span.ended.get_or_insert(at);
            }
            _ => {}
        }
    }
    let mut most: BTreeMap<String, usize> = BTreeMap::new();
    for ((session, _), span) in &spans {
        let Some(sent) = span.sent else { continue };
        // A request is outstanding at its own send: count every other request
        // of the session sent before it and not ended by then.
        let open = spans
            .iter()
            .filter(|((other, _), _)| other == session)
            .filter(|(_, s)| s.sent.is_some_and(|s| s <= sent) && s.ended.is_none_or(|e| e > sent))
            .count();
        let entry = most.entry(session.clone()).or_default();
        *entry = (*entry).max(open);
    }
    most
}
