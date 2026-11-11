//! `--seed-concepts` is only real if `main` calls it and the groups reach the
//! wire. The in-bin unit suite calls the seeding function directly and stays
//! green with the call site deleted, so this drives the REAL binary.
//!
//! No `--seed-fixture` here: that path needs a language server, and the
//! property under test is the concept write, not the ingest. The corpus is
//! pre-populated with the member nodes a declaration names, which is also what
//! makes this run in the ordinary cargo suite with no browser and no port
//! conflict (HYLLA.md §9 — narrowest instrument that can see the property).

#![cfg(feature = "devserver")]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use hylla_model::{
    ArtifactRef, ChangeSet, HashHex, Locator, Node, NodeCore, NodeIdBuilder, Scope, Snapshot,
    SnapshotWindow,
};
use hylla_storage::Storage;
use hylla_storage_sqlite::SqliteStorage;

/// Kills the devserver on scope exit; a leaked child holds the port and the
/// next run reads as a bind failure rather than the real defect.
struct ServerGuard(Child);

impl Drop for ServerGuard {
    fn drop(&mut self) {
        let _ = self.0.kill(); // best-effort reap: nothing useful to do if it already exited
        let _ = self.0.wait();
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("loopback bind for port selection")
        .local_addr()
        .expect("bound listener has an address")
        .port()
}

/// One request, one connection, whole response body out.
fn post(addr: SocketAddr, target: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(addr).expect("devserver accepts connections");
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .expect("read timeout is settable");
    let req = format!(
        "POST {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\
         Content-Type: application/json\r\nContent-Length: {len}\r\n\r\n{body}",
        len = body.len(),
    );
    stream
        .write_all(req.as_bytes())
        .expect("request writes to an open socket");
    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .expect("devserver responds and closes");
    String::from_utf8_lossy(&raw).into_owned()
}

fn position() -> hylla_model::IngestPosition {
    hylla_model::IngestPosition {
        release: hylla_model::ReleasePosition {
            scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
            value: 1 << 42,
            draft: false,
        },
        git: Some(37),
        snapshot: hylla_model::IngestCount::try_from(1).expect("first ingest"),
    }
}

fn artifact() -> ArtifactRef {
    ArtifactRef::new("hylla-fixture/e2e-seed", "main").expect("literal artifact")
}

/// A located declaration node — the locator is what fills the indexed
/// `file_path` column the member resolution filters on.
fn decl_node(file: &str, name: &str) -> Node {
    let artifact = artifact();
    let hash = HashHex::parse("0123456789abcdef").expect("literal digest");
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(&artifact)
                .segment(file)
                .segment(name)
                .build(),
            scope: Scope::Artifact(artifact),
            kind: "code.function_item".into(),
            name: name.into(),
            locator: Some(Locator {
                file_path: Utf8PathBuf::from(file),
                start_byte: 0,
                end_byte: 1,
                start_line: 1,
                start_col: 0,
                end_line: 1,
                end_col: 1,
                region_hash: hash.clone(),
                file_raw_hash: hash.clone(),
                file_norm_hash: hash,
            }),
            content: Some(format!("fn {name}() {{}}")),
            ..Default::default()
        },
        axes: hylla_model::AxisWindows::open(position()).expect("fixture axes"),
        version: SnapshotWindow::open(Snapshot::committed(1).expect("band 1")),
        enrichment: None,
    }
}

async fn write_corpus(db: &Utf8PathBuf) {
    let storage = SqliteStorage::open_local(db.as_std_path(), hylla_model::GraphRole::Corpus, None)
        .await
        .expect("corpus opens");
    storage
        .configure_embedding_dim(8.try_into().expect("dim"))
        .expect("dim configures");
    Storage::ensure_schema(&storage).await.expect("schema");
    let candidate = Snapshot::committed(1).expect("first publication");
    let request_digest = hylla_storage::IngestDigest::new("a".repeat(64)).expect("digest");
    storage
        .apply_ingest_candidate(hylla_storage::IngestCandidateApply {
            position_request: hylla_storage::IngestPositionRequest {
                scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
                release: Some(position().release.value),
                git: hylla_storage::IngestGit::Tip {
                    hash: "c".repeat(40),
                    ordinal: 37,
                },
            },
            artifact: artifact(),
            expected_base: None,
            expected_mutation_epoch: storage
                .artifact_mutation_epoch(&artifact())
                .await
                .expect("epoch"),
            candidate,
            publication_mapping: None,
            request_digest: request_digest.clone(),
            write_digest: hylla_storage::IngestDigest::new("b".repeat(64)).expect("digest"),
            changes: ChangeSet {
                position: position(),
                scope: Scope::Artifact(artifact()),
                evict_file_paths: Vec::new(),
                nodes: vec![
                    decl_node("src/pricing.rs", "line_cents"),
                    decl_node("src/inventory.rs", "total_cents"),
                    decl_node("src/report.rs", "format_cents"),
                ],
                edges: Vec::new(),
            },
            retained_summary_invalidations: Vec::new(),
            embeddings: Vec::new(),
            payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
            receipt_seed: vec![1],
        })
        .await
        .expect("members apply");
    storage
        .finalize_ingest_candidate(hylla_storage::IngestFinalize {
            artifact: artifact(),
            candidate,
            publication_mapping: None,
            request_digest,
            payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
            result_receipt: vec![1],
            split_label: None,
            structural_only: false,
        })
        .await
        .expect("members publish");
}

fn start_devserver(db: &Utf8PathBuf, decl: &Utf8PathBuf) -> (ServerGuard, SocketAddr) {
    let port = free_port();
    let addr: SocketAddr = format!("127.0.0.1:{port}").parse().expect("literal addr");
    let child = Command::new(env!("CARGO_BIN_EXE_devserver"))
        .arg("--db")
        .arg(db.as_str())
        .arg("--seed-concepts")
        .arg(decl.as_str())
        .env("HYLLA_FE_API_ADDR", addr.to_string())
        .env("HYLLA_MODELS__EMBED_CONTENT__MODEL", "fixture/embed")
        .env("HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM", "8")
        .env("HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS", "32768")
        .env("HYLLA_MODELS__EMBED_CONTENT__MARGIN", "0")
        .env("HYLLA_MODELS__EMBED_CONTENT__TOKENIZER", "cl100k_base")
        .env("HYLLA_MODELS__EMBED_CONTENT__FALLBACK_POLICY", "split")
        .env(
            "HYLLA_PROVIDERS__FIXTURE__BASE_URL",
            "http://127.0.0.1:1/v1",
        )
        .env("HYLLA_PROVIDERS__FIXTURE__AUTH_MODE", "none")
        .env("HYLLA_PROVIDERS__FIXTURE__TIMEOUT_MS", "30000")
        .env("HYLLA_PROVIDERS__FIXTURE__CONNECT_TIMEOUT_MS", "5000")
        .stdout(Stdio::null())
        .spawn()
        .expect("devserver binary spawns");
    let mut guard = ServerGuard(child);

    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        if let Ok(Some(st)) = guard.0.try_wait() {
            panic!("devserver exited before binding: {st}");
        }
        if TcpStream::connect(addr).is_ok() {
            return (guard, addr);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("devserver never bound {addr}");
}

const DECL: &str = r#"{
  "artifact_id": "hylla-fixture/e2e-seed",
  "branch": "main",
  "corpus_position": {
    "release": { "scheme": "release_draft", "value": 1, "draft": true },
    "git": null,
    "snapshot": 1
  },
  "honesty": "declared verdicts, not model-derived",
  "concepts": [{
    "name": "Money in minor units",
    "domain": "commerce",
    "summary": "money carried as whole minor units",
    "members": [
      {"file_path": "src/pricing.rs", "name": "line_cents", "kind": "code.function_item"},
      {"file_path": "src/inventory.rs", "name": "total_cents", "kind": "code.function_item"},
      {"file_path": "src/report.rs", "name": "format_cents", "kind": "code.function_item"}
    ]
  }]
}"#;

/// A declared concept group is served by `/graph_view` after `--seed-concepts`.
///
/// The members span three files and share no edge with one another — the
/// property that distinguishes a concept group from topological detection,
/// which this workspace does not implement.
#[test]
fn seeded_concept_groups_reach_the_graph_view_wire() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
    let db = root.join("corpus.db");
    let decl = root.join("concepts.json");
    std::fs::write(decl.as_std_path(), DECL).expect("declaration writes");

    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(write_corpus(&db));

    let (_server, addr) = start_devserver(&db, &decl);
    let response = post(
        addr,
        "/graph_view",
        r#"{"scope":{"Artifact":{"artifact_id":"hylla-fixture/e2e-seed","branch":"main"}},
            "kinds":[],"include_concept_groups":true}"#,
    );

    // Parsed, never substring-matched: every member id ALSO appears in the
    // response's `nodes` array, so `contains` would pass with `concept_groups`
    // empty — the exact state this test exists to catch.
    let body = response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body)
        .unwrap_or_else(|| panic!("no header/body split in {response}"));
    let view: serde_json::Value = serde_json::from_str(body)
        .unwrap_or_else(|e| panic!("graph_view body is not JSON ({e}): {response}"));
    let groups = view["concept_groups"]
        .as_array()
        .unwrap_or_else(|| panic!("no concept_groups array in {body}"));

    assert_eq!(groups.len(), 1, "one declared concept = one group: {body}");
    assert_eq!(groups[0]["slug"], "money-in-minor-units");
    let members: Vec<&str> = groups[0]["members"]
        .as_array()
        .expect("members array")
        .iter()
        .map(|m| m.as_str().expect("member id is a string"))
        .collect();
    for member in [
        "src/pricing.rs/line_cents",
        "src/inventory.rs/total_cents",
        "src/report.rs/format_cents",
    ] {
        assert!(
            members.iter().any(|id| id.ends_with(member)),
            "member {member} missing from the served group: {members:?}"
        );
    }
}
