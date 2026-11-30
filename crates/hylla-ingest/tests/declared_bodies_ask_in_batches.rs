//! The declared-bodies pass sends several definition requests to one server at
//! once, and still links each body-less `mod` to its file.
//!
//! The fixture is one Rust crate whose root declares eight modules by name
//! alone, so the pass asks eight questions of one rust-analyzer session. The
//! request trace of the pass's phase shows, per session, how many requests
//! were sent and not yet answered at each moment; a pass that waits for each
//! answer before the next ask never has more than one. Grouping by session
//! matters: two sessions asking one at a time each would still overlap in a
//! merged count.
//!
//! The test needs `rust-analyzer` and `cargo` on the path.

use std::collections::BTreeMap;
use std::time::Duration;

use camino::Utf8PathBuf;
use futures::TryStreamExt;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::PdfiumDocLoader;
use hylla_ingest::lsp::bodies::{DECLARED_BODY_VERB, LSP_DECLARED_BODY_PROVENANCE};
use hylla_ingest::lsp::trace::TraceDeclaration;
use hylla_ingest::pipeline::IngestPipeline;
use hylla_ingest::testing;
use hylla_model::{ArtifactRef, EdgeQuery, Scope, Snapshot};
use hylla_storage_sqlite::SqliteStorage;
use tempfile::TempDir;

const PHASE: &str = "lsp.declared_bodies";
const MODULES: usize = 8;

fn utf8(dir: &TempDir) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir")
}

/// One crate whose root declares `MODULES` modules by name alone.
fn write_fixture(root: &camino::Utf8Path) {
    let write = |path: &str, text: String| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, text).expect("write fixture file");
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"bodies_fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
         [lib]\npath = \"src/lib.rs\"\n\n[workspace]\n"
            .to_owned(),
    );
    let mut lib = String::new();
    for n in 0..MODULES {
        lib.push_str(&format!("pub mod m{n};\n"));
        write(
            &format!("src/m{n}.rs"),
            format!("pub fn value_{n}() -> i32 {{\n    {n}\n}}\n"),
        );
    }
    write("src/lib.rs", lib);
}

/// One request of the trace: where its send and its end sit in the file.
#[derive(Default)]
struct Span {
    sent: Option<usize>,
    ended: Option<usize>,
}

/// The most requests one session had sent and not yet seen answered, for
/// each session the phase used.
fn most_outstanding_by_session(trace: &str) -> BTreeMap<String, usize> {
    let mut spans: BTreeMap<(String, u64), Span> = BTreeMap::new();
    for (at, line) in trace.lines().enumerate() {
        let event: serde_json::Value = serde_json::from_str(line).expect("trace line is JSON");
        if event["phase"] != PHASE {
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

#[test]
fn the_overlap_count_is_per_session() {
    let line = |session: &str, id: u64, hop: &str| {
        format!(
            r#"{{"phase":"{PHASE}","session":"{session}","request_id":{id},"hop":"{hop}"}}"#
        )
    };
    // Two sessions asking one at a time, interleaved: one each.
    let serial = [
        line("a", 1, "send"),
        line("b", 1, "send"),
        line("a", 1, "reply"),
        line("b", 1, "reply"),
    ]
    .join("\n");
    assert!(
        most_outstanding_by_session(&serial).values().all(|&n| n == 1),
        "{:?}",
        most_outstanding_by_session(&serial)
    );
    // One session with two sent and unanswered.
    let batched = [
        line("a", 1, "send"),
        line("a", 2, "send"),
        line("a", 2, "reply"),
        line("a", 1, "reply"),
    ]
    .join("\n");
    assert_eq!(most_outstanding_by_session(&batched)["a"], 2);
    // An answer traced before its send never inflates the count.
    let early = [
        line("a", 1, "reply"),
        line("a", 1, "send"),
        line("a", 2, "send"),
        line("a", 2, "reply"),
    ]
    .join("\n");
    assert_eq!(most_outstanding_by_session(&early)["a"], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn declared_bodies_keep_several_requests_in_flight_per_session() {
    let repo = TempDir::new().expect("repo tempdir");
    let root = utf8(&repo);
    write_fixture(&root);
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

    let artifact = ArtifactRef::new("example/bodies-in-flight", "main").expect("artifact");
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

    let bodies = storage
        .edges(EdgeQuery {
            scope: Some(Scope::Artifact(artifact)),
            ..Default::default()
        })
        .try_collect::<Vec<_>>()
        .await
        .expect("open edges")
        .into_iter()
        .filter(|e| {
            e.algo_provenance.as_str() == LSP_DECLARED_BODY_PROVENANCE
                && e.relation_kind.as_deref() == Some(DECLARED_BODY_VERB)
        })
        .count();
    assert_eq!(bodies, MODULES, "every `mod` is linked to its file");

    let trace = std::fs::read_to_string(&trace_path).expect("read trace");
    let most = most_outstanding_by_session(&trace);
    assert!(!most.is_empty(), "the {PHASE} phase traced no request");
    assert!(
        most.values().any(|&n| n > 1),
        "no session of {PHASE} had more than one request outstanding: {most:?}"
    );
}
