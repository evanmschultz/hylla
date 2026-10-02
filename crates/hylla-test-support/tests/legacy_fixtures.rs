//! The legacy fixtures: all four databases exactly as today's libsql build
//! writes them, committed under `fixtures/legacy/`, with the answers today's
//! code gives on them recorded beside them.
//!
//! They exist for the move to stock SQLite. The new build must open every one
//! of them, carry every row across, and answer the recorded queries the same:
//! exact vector search with the same ids in the same order, full-text search
//! with the same rows and scores. Nothing here can be rebuilt after the move,
//! because libsql will be gone; that is why the files are committed rather
//! than generated per run.
//!
//! - `fixtures/legacy/data/` — a whole data directory: `hylla.db` (nodes,
//!   edges, closed windows, FTS, embeddings AND the libsql ANN index),
//!   `settings.db`, `audit.db`, `work.db` (cards, a move, a comment).
//! - `fixtures/legacy/corpus-exact/hylla.db` — the same corpus, no ANN index.
//! - `fixtures/legacy/baseline.json` — the embeddings' source, the vector blob
//!   layout, every stored vector's digest, the query vectors, and the exact
//!   and full-text answers.
//!
//! Regenerate only on purpose, with `OPENROUTER_API_KEY` in the environment:
//! `cargo nextest run -p hylla-test-support --test legacy_fixtures --run-ignored only`.
//! Without the key the vectors are deterministic stand-ins, the baseline says
//! so, and the real-model baseline stays owed.

use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use camino::Utf8PathBuf;
use hylla_llm::{DeclaredWidth, OpenAiCompat};
use hylla_model::ConfidenceTier;
use hylla_model::{
    AnnIndexParams, ArtifactRef, ChangeSet, Edge, EdgeFamily, HashHex, Locator,
    NeighborCompression, Node, NodeCore, NodeId, NodeIdBuilder, Scope, SearchQuery, Snapshot,
    SnapshotWindow,
};
use hylla_storage::{
    ArtifactMeta, EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite, SnapshotVersion, Storage,
    VectorIndex,
};
use hylla_storage_libsql::{LibsqlStorage, VectorIndexDeclaration};
use hylla_test_support::data_compare::{compare_data_dirs, decode_f32_blob};
use hylla_test_support::dev_route::{DEV_CHAT_BASE_URL, DEV_CHAT_KEY_ENV_VAR};
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};

/// The canonical embedding model for Hylla's own evidence (HYLLA §8).
const EMBED_MODEL: &str = "openai/text-embedding-3-small";
/// That model's native width.
const DIM: u32 = 1536;
/// More than every stored vector, so an exact read returns them all.
const TOP_K: u32 = 64;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/legacy")
}

fn data_dir() -> PathBuf {
    fixtures().join("data")
}

fn exact_corpus_dir() -> PathBuf {
    fixtures().join("corpus-exact")
}

fn baseline_path() -> PathBuf {
    fixtures().join("baseline.json")
}

fn artifact() -> ArtifactRef {
    ArtifactRef::new("github.com/hylla-fixture/legacy-inventory", "main").expect("artifact")
}

/// The ANN index the indexed corpus declares; small neighbours and 8-bit
/// compression keep the committed file small while it is still a real index.
fn ann_params() -> AnnIndexParams {
    let n = |v: u32| NonZeroU32::new(v).expect("> 0");
    AnnIndexParams::new(n(64), n(8), n(8), 1.2, NeighborCompression::Float8)
        .expect("valid index parameters")
}

/// One node of the fixture corpus: `(segment, kind, content)`.
const UNITS: &[(&str, &str, &str)] = &[
    (
        "inventory",
        "code.Module",
        "mod inventory { pub mod stock; pub mod ledger; pub mod pricing; }",
    ),
    (
        "restock_item",
        "code.Function",
        "fn restock_item(stock: &mut Stock, sku: &str, quantity: u32) -> Result<u32, StockError> {\n    let level = stock.level_mut(sku)?;\n    *level += quantity;\n    write_ledger_entry(sku, i64::from(quantity))?;\n    Ok(*level)\n}",
    ),
    (
        "remove_item",
        "code.Function",
        "fn remove_item(stock: &mut Stock, sku: &str, quantity: u32) -> Result<u32, StockError> {\n    let level = stock.level_mut(sku)?;\n    if *level < quantity { return Err(StockError::Insufficient); }\n    *level -= quantity;\n    Ok(*level)\n}",
    ),
    (
        "reserve_for_order",
        "code.Function",
        "fn reserve_for_order(stock: &mut Stock, order: &Order) -> Result<Reservation, StockError> {\n    let sku = parse_sku(&order.product_code)?;\n    stock.hold(sku, order.quantity)\n}",
    ),
    (
        "release_reservation",
        "code.Function",
        "fn release_reservation(stock: &mut Stock, reservation: Reservation) {\n    stock.unhold(reservation.sku, reservation.quantity);\n}",
    ),
    (
        "low_stock_report",
        "code.Function",
        "fn low_stock_report(stock: &Stock, threshold: u32) -> Vec<(Sku, u32)> {\n    stock.levels().filter(|(_, level)| *level < threshold).collect()\n}",
    ),
    (
        "parse_sku",
        "code.Function",
        "fn parse_sku(code: &str) -> Result<Sku, StockError> {\n    let (family, number) = code.split_once('-').ok_or(StockError::BadSku)?;\n    Ok(Sku { family: family.to_owned(), number: number.parse()? })\n}",
    ),
    (
        "price_with_tax",
        "code.Function",
        "fn price_with_tax(net_cents: u64, rate_basis_points: u32) -> u64 {\n    let discounted = apply_discount(net_cents);\n    discounted + discounted * u64::from(rate_basis_points) / 10_000\n}",
    ),
    (
        "apply_discount",
        "code.Function",
        "fn apply_discount(cents: u64) -> u64 {\n    if cents > 100_000 { cents * 95 / 100 } else { cents }\n}",
    ),
    (
        "write_ledger_entry",
        "code.Function",
        "fn write_ledger_entry(sku: &str, delta: i64) -> io::Result<()> {\n    let mut ledger = OpenOptions::new().append(true).open(LEDGER_PATH)?;\n    writeln!(ledger, \"{sku}\\t{delta}\")\n}",
    ),
    (
        "read_ledger",
        "code.Function",
        "fn read_ledger() -> io::Result<Vec<(String, i64)>> {\n    let text = fs::read_to_string(LEDGER_PATH)?;\n    Ok(text.lines().filter_map(|line| line.split_once('\\t')).map(|(s, d)| (s.to_owned(), d.parse().unwrap_or(0))).collect())\n}",
    ),
    (
        "reconcile_counts",
        "code.Function",
        "fn reconcile_counts(stock: &Stock) -> io::Result<Vec<Sku>> {\n    let ledger = read_ledger()?;\n    Ok(stock.skus().filter(|sku| ledger_total(&ledger, sku) != stock.level(sku)).collect())\n}",
    ),
    (
        "load_warehouse_config",
        "code.Function",
        "fn load_warehouse_config(path: &Path) -> Result<WarehouseConfig, ConfigError> {\n    let text = fs::read_to_string(path)?;\n    toml::from_str(&text).map_err(ConfigError::Parse)\n}",
    ),
    (
        "restocking_policy",
        "doc.Section",
        "Restocking policy: a delivery is counted on arrival, every restock writes a ledger entry, and items below the low stock threshold appear in the weekly report.",
    ),
    (
        "returns_handling",
        "doc.Section",
        "Returns handling: a returned item is inspected, then either restocked at full value or written off; both outcomes are recorded in the ledger.",
    ),
];

/// Revisions committed at the second snapshot, so the fixture carries closed
/// windows of nodes AND of their vectors.
const REVISIONS: &[(&str, &str)] = &[
    (
        "apply_discount",
        "fn apply_discount(cents: u64) -> u64 {\n    match cents { 0..=100_000 => cents, _ => cents * 90 / 100 }\n}",
    ),
    (
        "low_stock_report",
        "fn low_stock_report(stock: &Stock, threshold: u32) -> Vec<(Sku, u32)> {\n    let mut low: Vec<_> = stock.levels().filter(|(_, level)| *level < threshold).collect();\n    low.sort_by_key(|(_, level)| *level);\n    low\n}",
    ),
];

/// The exact-search questions recorded in the baseline.
const QUERIES: &[&str] = &[
    "increase stock when a delivery arrives",
    "compute a price including sales tax",
    "record a change in the ledger",
    "how are returned items handled",
    "parse a product code",
];

/// The full-text questions recorded in the baseline.
const FTS_QUERIES: &[&str] = &["ledger", "stock", "sku", "tax", "\"low stock\""];

/// `(from, to, relation)` call edges; the module contains every function.
const CALLS: &[(&str, &str)] = &[
    ("restock_item", "write_ledger_entry"),
    ("reserve_for_order", "parse_sku"),
    ("price_with_tax", "apply_discount"),
    ("reconcile_counts", "read_ledger"),
];

fn node_id(segment: &str) -> NodeId {
    NodeIdBuilder::new(&artifact()).segment(segment).build()
}

fn node(segment: &str, kind: &str, content: &str, snapshot: Snapshot) -> Node {
    let digest = hex(&Sha256::digest(content.as_bytes()));
    let hash = |from: usize| HashHex::parse(&digest[from..from + 16]).expect("hash");
    let bytes = u64::try_from(content.len()).expect("fits");
    Node {
        core: NodeCore {
            id: node_id(segment),
            scope: Scope::Artifact(artifact()),
            kind: kind.into(),
            name: segment.into(),
            locator: Some(Locator {
                file_path: format!("src/{segment}.rs").into(),
                start_byte: 0,
                end_byte: bytes,
                start_line: 1,
                start_col: 0,
                end_line: u32::try_from(content.lines().count()).expect("fits"),
                end_col: 0,
                region_hash: hash(0),
                file_raw_hash: hash(16),
                file_norm_hash: hash(32),
            }),
            content: Some(content.to_owned()),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(snapshot),
        enrichment: None,
    }
}

fn edge(from: &str, to: &str, family: EdgeFamily, relation: Option<&str>) -> Edge {
    Edge {
        from: node_id(from),
        to: node_id(to),
        edge_family: family,
        relation_kind: relation.map(Into::into),
        scope: Scope::Artifact(artifact()),
        algo_provenance: "rust-analyzer@fixture".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::committed(1).expect("band")),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn f32_le_hex(vector: &[f32]) -> String {
    hex(&vector
        .iter()
        .flat_map(|f| f.to_le_bytes())
        .collect::<Vec<_>>())
}

fn f32_from_le_hex(text: &str) -> Vec<f32> {
    let bytes: Vec<u8> = (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex"))
        .collect();
    decode_f32_blob(&bytes).expect("whole floats")
}

/// Where the vectors came from; the baseline records it so a stand-in can
/// never pass for the real model.
enum Source {
    Model,
    Deterministic,
}

/// Every text's vector, from the real model when the key is present.
async fn embed_all(texts: &[&str]) -> (Vec<Vec<f32>>, Source) {
    if let Ok(key) = std::env::var(DEV_CHAT_KEY_ENV_VAR) {
        let client = OpenAiCompat::bounded(
            DEV_CHAT_BASE_URL,
            EMBED_MODEL,
            Some(key),
            std::time::Duration::from_secs(120),
            std::time::Duration::from_secs(15),
            DeclaredWidth {
                width: NonZeroU32::new(DIM).expect("dim"),
                request: false,
            },
        )
        .expect("embedding client");
        let vectors = client
            .as_arc()
            .embed(texts)
            .await
            .expect("embed through OpenRouter");
        return (vectors, Source::Model);
    }
    eprintln!(
        "!!! {DEV_CHAT_KEY_ENV_VAR} is NOT set: the fixture vectors are DETERMINISTIC STAND-INS, \
         not {EMBED_MODEL}. The real-model baseline is still OWED."
    );
    let vectors = texts
        .iter()
        .map(|text| {
            let mut state = u64::from_le_bytes(
                Sha256::digest(text.as_bytes())[..8]
                    .try_into()
                    .expect("eight bytes"),
            ) | 1;
            let raw: Vec<f32> = (0..DIM)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    (state >> 40) as f32 / (1u64 << 24) as f32 - 0.5
                })
                .collect();
            let norm = raw.iter().map(|v| v * v).sum::<f32>().sqrt();
            raw.iter().map(|v| v / norm).collect()
        })
        .collect();
    (vectors, Source::Deterministic)
}

async fn open_corpus(path: &Path, index: Option<VectorIndexDeclaration>) -> LibsqlStorage {
    let storage = LibsqlStorage::open_local(path).await.expect("open corpus");
    storage
        .configure_embedding_dim(NonZeroU32::new(DIM).expect("dim"))
        .expect("configure dim");
    if let Some(index) = index {
        storage
            .configure_vector_index(index)
            .expect("declare index");
    }
    storage.ensure_schema().await.expect("ensure_schema");
    storage
}

/// Writes the corpus: two committed snapshots, edges, and one content vector
/// per window.
async fn write_corpus(path: &Path, index: VectorIndexDeclaration, vectors: &[Vec<f32>]) {
    let storage = open_corpus(path, Some(index)).await;
    let a = artifact();
    let scope = Scope::Artifact(a.clone());
    let first = Snapshot::committed(1).expect("band");
    let second = Snapshot::committed(2).expect("band");

    let nodes: Vec<Node> = UNITS
        .iter()
        .map(|(segment, kind, content)| node(segment, kind, content, first))
        .collect();
    let mut edges: Vec<Edge> = UNITS[1..]
        .iter()
        .map(|(segment, _, _)| edge("inventory", segment, EdgeFamily::Contains, None))
        .collect();
    edges.extend(
        CALLS
            .iter()
            .map(|(from, to)| edge(from, to, EdgeFamily::DependsOn, Some("calls"))),
    );
    storage
        .upsert_artifact(
            &a,
            &ArtifactMeta {
                display_name: "legacy-inventory".into(),
                latest_version: first,
                split_label: None,
                structural_only: false,
            },
        )
        .await
        .expect("artifact");
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: nodes.clone(),
            edges,
        })
        .await
        .expect("first snapshot");
    storage
        .record_snapshot_version(
            &a,
            &SnapshotVersion {
                snapshot: first,
                version: None,
                label: Some("first".into()),
                git_hash: Some("1111111111111111111111111111111111111111".into()),
            },
        )
        .await
        .expect("first mapping");
    let writes = nodes
        .iter()
        .zip(vectors)
        .map(|(n, v)| content_write(n, v.clone()))
        .collect();
    VectorIndex::apply_embedding_outcomes(&storage, &scope, writes)
        .await
        .expect("first vectors");

    let revised: Vec<Node> = REVISIONS
        .iter()
        .map(|(segment, content)| {
            let kind = UNITS
                .iter()
                .find(|(s, _, _)| s == segment)
                .map(|(_, k, _)| *k)
                .expect("a revised unit exists");
            node(segment, kind, content, second)
        })
        .collect();
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: revised.clone(),
            edges: Vec::new(),
        })
        .await
        .expect("second snapshot");
    storage
        .record_snapshot_version(
            &a,
            &SnapshotVersion {
                snapshot: second,
                version: None,
                label: Some("second".into()),
                git_hash: Some("2222222222222222222222222222222222222222".into()),
            },
        )
        .await
        .expect("second mapping");
    let writes = revised
        .iter()
        .zip(&vectors[UNITS.len()..])
        .map(|(n, v)| content_write(n, v.clone()))
        .collect();
    VectorIndex::apply_embedding_outcomes(&storage, &scope, writes)
        .await
        .expect("second vectors");
}

fn content_write(node: &Node, vector: Vec<f32>) -> EmbeddingWrite {
    EmbeddingWrite {
        node_id: node.core.id.clone(),
        facet: EmbeddingFacet::Content,
        expected_version_start: node.version.version_start,
        expected_content_fingerprint: node.core.content_fingerprint(),
        outcome: EmbeddingOutcome::Embedded(vector),
    }
}

async fn write_settings(path: &Path) {
    let path = Utf8PathBuf::from_path_buf(path.to_path_buf()).expect("utf8");
    let db = hylla_settings::SettingsDb::open(&path)
        .await
        .expect("settings");
    // The shipped seeds a first run writes, so the seeded tables carry rows.
    db.seed_default_harness_profiles()
        .await
        .expect("harness seed");
    db.seed_default_agent_routes().await.expect("route seed");
    db.seed_default_lsp_servers().await.expect("lsp seed");
    db.seed_default_artifact_types()
        .await
        .expect("artifact type seed");
    db.seed_default_unit_rules().await.expect("unit rule seed");
    // A body is refused into a component that does not exist, and this writer
    // passes no shipped layer, so the component must stand as a row.
    db.group_create(&hylla_settings::DEFAULT_PROFILE)
        .await
        .expect("prompt group");
    db.prompt_upsert(
        &[],
        &hylla_settings::DEFAULT_PROFILE,
        "code.Function",
        "summarize",
        "Summarize this function. ⟪HYLLA_DATA⟫{{content}}⟪/HYLLA_DATA⟫",
    )
    .await
    .expect("prompt");
    db.skills_set("onboarding", "# Onboarding\nRead the board first.")
        .await
        .expect("skill");
    db.trust_request_record(
        "/tmp/legacy-fixture-request",
        hylla_settings::TrustKind::Dir,
    )
    .await
    .expect("trust request");
    db.setting_set("fixture.theme", &json!({"name": "legacy"}))
        .await
        .expect("setting");
    db.workflow_upsert("fixture-flow", "Fixture flow", 1, &json!({"nodes": []}))
        .await
        .expect("workflow");
    db.trust_set(
        "/tmp/legacy-fixture",
        hylla_settings::TrustKind::Dir,
        hylla_settings::TrustDecision::Trusted,
    )
    .await
    .expect("trust");
    db.vocab_column_declare("fixture-review", 90)
        .await
        .expect("column");
    db.event_append(&hylla_settings::EventRow {
        id: "fixture-event-1".into(),
        ts_ms: 1_700_000_000_000,
        scope: "run".into(),
        run_id: Some("fixture-run".into()),
        workflow: Some("fixture-flow".into()),
        step_key: None,
        name: "run_started".into(),
        payload: json!({"why": "legacy fixture"}),
        caused_by: None,
    })
    .await
    .expect("event");
}

async fn write_audit(path: &Path) {
    let path = Utf8PathBuf::from_path_buf(path.to_path_buf()).expect("utf8");
    let db = hylla_audit::AuditDb::open(&path).await.expect("audit");
    let run = hylla_audit::RunMeta {
        run_id: "fixture-run".into(),
        workflow_id: Some("fixture-flow".into()),
        agent_id: "summarizer".into(),
        run_kind: "enrichment".into(),
        step_key: Some("summarize".into()),
        harness: "claude".into(),
        model: "fixture-model".into(),
        started_ms: 1_700_000_000_000,
        ended_ms: Some(1_700_000_004_000),
        outcome: "ok".into(),
        usage_json: r#"{"in":120,"out":48}"#.into(),
        transcript_xxh64: "0123456789abcdef".into(),
        applied_deny_json: None,
        failure_detail: None,
        workflow_run_id: None,
        output_bytes: None,
    };
    let calls: Vec<hylla_audit::ToolCallRecord> = (0..3)
        .map(|seq| hylla_audit::ToolCallRecord {
            seq,
            ts_ms: 1_700_000_001_000 + seq,
            tool_name: "hylla_enrichment_context".into(),
            args_json: format!(r#"{{"node":"n{seq}"}}"#),
            result_digest: format!("digest-{seq}"),
            result_bytes: 100 + seq,
            is_error: false,
        })
        .collect();
    let contributions = [hylla_audit::Contribution {
        step_key: Some("summarize".into()),
        region_anchor_xxh64: "fedcba9876543210".into(),
        agent_id: "summarizer".into(),
        pct: 1.0,
    }];
    db.promote(&run, &calls, &contributions)
        .await
        .expect("promote");
    db.record_workflow_audit(&hylla_audit::WorkflowAudit {
        workflow_run_id: "fixture-workflow-run".into(),
        workflow_id: "fixture-flow".into(),
        created_ms: 1_700_000_005_000,
        report_json: r#"{"findings":[]}"#.into(),
    })
    .await
    .expect("workflow audit");
}

async fn write_work(path: &Path) {
    let storage: Arc<dyn Storage> =
        Arc::new(LibsqlStorage::open_local(path).await.expect("open work.db"));
    let work = hylla_work::WorkGraph::from_storage(storage)
        .await
        .expect("work graph");
    let columns = hylla_work::DeclaredColumns::new(["todo", "doing", "done"]).expect("columns");
    let author = || hylla_work::Author::new("dev").expect("author");
    let mut cards = Vec::new();
    for (key, title, column) in [
        ("prove-sqlite", "Prove the SQLite move", "doing"),
        ("drop-ann-index", "Drop the libsql ANN index", "todo"),
        ("keep-backups", "Keep .pre-sqlite backups", "todo"),
    ] {
        cards.push(
            work.create_card(
                hylla_work::NewCard {
                    key: key.into(),
                    author: author(),
                    title: title.into(),
                    column: column.into(),
                    body: format!("{title}: fixture card."),
                },
                &columns,
            )
            .await
            .expect("card"),
        );
    }
    work.move_card(&cards[0], author(), "done", &columns)
        .await
        .expect("move");
    work.create(
        hylla_work::NewWorkNode {
            kind: hylla_work::WorkNodeKind::Comment,
            key: "prove-sqlite-note".into(),
            author: author(),
            body: "Every row compared, nothing lost.".into(),
        },
        &[(hylla_work::WorkEdgeKind::On, cards[1].id.clone())],
    )
    .await
    .expect("comment");
}

/// A second, raw connection to `path`, beside whatever store has it open.
struct Raw {
    conn: libsql::Connection,
    _db: libsql::Database,
}

impl std::ops::Deref for Raw {
    type Target = libsql::Connection;

    fn deref(&self) -> &libsql::Connection {
        &self.conn
    }
}

async fn raw(path: &Path) -> Raw {
    let db = libsql::Builder::new_local(path)
        .build()
        .await
        .expect("raw handle");
    let conn = db.connect().expect("raw connection");
    Raw { conn, _db: db }
}

async fn query_rows(
    conn: &libsql::Connection,
    sql: &str,
    params: Vec<libsql::Value>,
) -> Vec<Vec<libsql::Value>> {
    let mut rows = conn.query(sql, params).await.expect("query");
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.expect("row") {
        out.push(
            (0..row.column_count())
                .map(|i| row.get_value(i).expect("value"))
                .collect(),
        );
    }
    out
}

fn text(value: &libsql::Value) -> String {
    match value {
        libsql::Value::Text(t) => t.clone(),
        other => panic!("expected text, got {other:?}"),
    }
}

/// A float as text Rust parses back to the same bits. A JSON number would not
/// survive: the JSON parser here is not correctly rounded, so a recorded
/// score read back could differ in its last bit from the one written.
fn exact_float(value: f64) -> Json {
    Json::String(value.to_string())
}

fn vector_literal(vector: &[f32]) -> String {
    let parts: Vec<String> = vector.iter().map(f32::to_string).collect();
    format!("[{}]", parts.join(","))
}

/// The answers today's code gives on `corpus`, in the baseline's shape.
async fn answers(corpus: &Path, queries: &[(String, Vec<f32>)]) -> (Json, Json) {
    let copy = tempfile::tempdir().expect("tempdir");
    let path = copy.path().join("hylla.db");
    std::fs::copy(corpus, &path).expect("copy corpus");
    let storage = open_corpus(&path, None).await;
    let scope = Scope::Artifact(artifact());
    let conn = raw(&path).await;

    let mut exact = Vec::new();
    for (text_query, vector) in queries {
        let hits = VectorIndex::top_k(
            &storage,
            vector,
            NonZeroU32::new(TOP_K).expect("k"),
            Some(&scope),
        )
        .await
        .expect("top_k");
        let distances = query_rows(
            &conn,
            "SELECT node_id, facet, vector_distance_cos(embedding, vector(?1))
               FROM node_embeddings WHERE version_end IS NULL
              ORDER BY 3 ASC, node_id ASC, facet ASC",
            vec![libsql::Value::Text(vector_literal(vector))],
        )
        .await;
        exact.push(json!({
            "text": text_query,
            "vector_f32_le_hex": f32_le_hex(vector),
            "top_k": hits.iter().map(|h| json!({
                "id": h.id.as_str(),
                "score": exact_float(f64::from(h.score)),
                "facet": h.matched_facet.map(|f| format!("{f:?}")),
                "approximate": h.approximate,
            })).collect::<Vec<_>>(),
            "sql_distances": distances.iter().map(|row| json!({
                "node_id": text(&row[0]),
                "facet": text(&row[1]),
                "distance": match row[2] { libsql::Value::Real(d) => exact_float(d), ref other => panic!("{other:?}") },
            })).collect::<Vec<_>>(),
        }));
    }

    let mut fts = Vec::new();
    for query in FTS_QUERIES {
        let bm25 = query_rows(
            &conn,
            "SELECT nodes_fts.rowid, n.node_id, n.version_start, bm25(nodes_fts)
               FROM nodes_fts JOIN nodes n ON n.rowid = nodes_fts.rowid
              WHERE nodes_fts MATCH ?1 ORDER BY rank, nodes_fts.rowid",
            vec![libsql::Value::Text((*query).to_owned())],
        )
        .await;
        let page = Storage::search(
            &storage,
            SearchQuery {
                query: (*query).to_owned(),
                scope: Some(scope.clone()),
                ..Default::default()
            },
        )
        .await
        .expect("search");
        fts.push(json!({
            "query": query,
            "bm25": bm25.iter().map(|row| json!({
                "rowid": match row[0] { libsql::Value::Integer(r) => r, ref other => panic!("{other:?}") },
                "node_id": text(&row[1]),
                "version_start": match row[2] { libsql::Value::Integer(v) => v, ref other => panic!("{other:?}") },
                "bm25": match row[3] { libsql::Value::Real(s) => exact_float(s), ref other => panic!("{other:?}") },
            })).collect::<Vec<_>>(),
            "search": page.items.iter().map(|h| json!({"id": h.id.as_str(), "score": exact_float(f64::from(h.score))})).collect::<Vec<_>>(),
            "search_truncated": page.truncated,
        }));
    }
    (Json::Array(exact), Json::Array(fts))
}

/// Every stored vector, by identity, with the digest of its bytes.
async fn stored_vectors(corpus: &Path) -> Json {
    let conn = raw(corpus).await;
    let rows = query_rows(
        &conn,
        "SELECT node_id, facet, version_start, version_end, embedding
           FROM node_embeddings ORDER BY node_id, facet, version_start",
        Vec::new(),
    )
    .await;
    Json::Array(
        rows.iter()
            .map(|row| {
                let libsql::Value::Blob(blob) = &row[4] else {
                    panic!("embedding is not a blob: {:?}", row[4]);
                };
                json!({
                    "node_id": text(&row[0]),
                    "facet": text(&row[1]),
                    "version_start": match row[2] { libsql::Value::Integer(v) => v, ref other => panic!("{other:?}") },
                    "version_end": match row[3] { libsql::Value::Integer(v) => Some(v), _ => None },
                    "bytes": blob.len(),
                    "sha256": hex(&Sha256::digest(blob)),
                })
            })
            .collect(),
    )
}

/// The first place two answers part, as a path into them, so a moved answer
/// names what moved instead of printing two whole baselines.
fn first_difference(recorded: &Json, fresh: &Json, path: &str) -> Option<String> {
    match (recorded, fresh) {
        (Json::Array(a), Json::Array(b)) => {
            if a.len() != b.len() {
                return Some(format!("{path}: {} recorded vs {} now", a.len(), b.len()));
            }
            a.iter()
                .zip(b)
                .enumerate()
                .find_map(|(i, (x, y))| first_difference(x, y, &format!("{path}[{i}]")))
        }
        (Json::Object(a), Json::Object(b)) => a
            .keys()
            .chain(b.keys().filter(|k| !a.contains_key(*k)))
            .find_map(|k| {
                first_difference(
                    a.get(k).unwrap_or(&Json::Null),
                    b.get(k).unwrap_or(&Json::Null),
                    &format!("{path}.{k}"),
                )
            }),
        (Json::String(a), Json::String(b)) if same_score(path, a, b) => None,
        _ if recorded == fresh => None,
        _ => Some(format!("{path}: recorded {recorded} vs now {fresh}")),
    }
}

/// The fields [`exact_float`] writes.
const SCORE_FIELDS: [&str; 3] = ["score", "distance", "bm25"];

/// A score field whose two values agree to within one part in 10^12. Scores
/// are floating point and each platform's maths library rounds the last bit
/// its own way: bm25 recorded on macOS as `-0.30712707119192845` reads
/// `-0.3071270711919285` on Linux. A real change to ranking moves far more.
fn same_score(path: &str, a: &str, b: &str) -> bool {
    let field = path.rsplit('.').next().unwrap_or_default();
    if !SCORE_FIELDS.contains(&field) {
        return false;
    }
    match (a.parse::<f64>(), b.parse::<f64>()) {
        (Ok(x), Ok(y)) => (x - y).abs() <= 1e-12 * x.abs().max(y.abs()).max(1.0),
        _ => false,
    }
}

/// The tolerance absorbs a last-digit rounding difference in a score field
/// and nothing larger: a score moved in its ninth digit, a text field, or a
/// number outside the score fields still reads as a moved answer.
#[test]
fn a_last_digit_rounding_is_the_same_score_and_a_real_move_is_not() {
    let s = |v: &str| Json::String(v.to_owned());
    let differs = |path: &str, a: &str, b: &str| first_difference(&s(a), &s(b), path).is_some();
    for field in SCORE_FIELDS {
        let path = format!("fts[0].bm25[6].{field}");
        assert!(!differs(
            &path,
            "-0.30712707119192845",
            "-0.3071270711919285"
        ));
        assert!(differs(
            &path,
            "-0.30712707119192845",
            "-0.3071270721919285"
        ));
        assert!(differs(&path, "0.5", "n/a"));
    }
    assert!(differs(
        "fts[0].bm25[6].id",
        "-0.30712707119192845",
        "-0.3071270711919285"
    ));
    assert!(differs("x", "-0.30712707119192845", "-0.3071270711919285"));
}

fn load_baseline() -> Json {
    serde_json::from_str(&std::fs::read_to_string(baseline_path()).expect("baseline.json"))
        .expect("baseline JSON")
}

fn baseline_queries(baseline: &Json) -> Vec<(String, Vec<f32>)> {
    baseline["corpora"]["data"]["exact"]
        .as_array()
        .expect("exact answers")
        .iter()
        .map(|q| {
            (
                q["text"].as_str().expect("text").to_owned(),
                f32_from_le_hex(q["vector_f32_le_hex"].as_str().expect("vector")),
            )
        })
        .collect()
}

/// Copies the committed data directory into a scratch dir, so nothing a test
/// opens can write to a committed file.
fn scratch_copy_of(dir: &Path) -> tempfile::TempDir {
    let scratch = tempfile::tempdir().expect("tempdir");
    for entry in std::fs::read_dir(dir).expect("fixture dir") {
        let entry = entry.expect("entry");
        std::fs::copy(entry.path(), scratch.path().join(entry.file_name())).expect("copy");
    }
    scratch
}

#[tokio::test]
#[ignore = "rewrites the committed legacy fixtures; run by hand, on purpose"]
async fn regenerate_legacy_fixtures() {
    let texts: Vec<&str> = UNITS
        .iter()
        .map(|(_, _, content)| *content)
        .chain(REVISIONS.iter().map(|(_, content)| *content))
        .chain(QUERIES.iter().copied())
        .collect();
    let (vectors, source) = embed_all(&texts).await;
    let stored = &vectors[..UNITS.len() + REVISIONS.len()];
    let queries: Vec<(String, Vec<f32>)> = QUERIES
        .iter()
        .zip(&vectors[UNITS.len() + REVISIONS.len()..])
        .map(|(q, v)| ((*q).to_owned(), v.clone()))
        .collect();

    let scratch = tempfile::tempdir().expect("tempdir");
    let data = scratch.path().join("data");
    let exact = scratch.path().join("corpus-exact");
    std::fs::create_dir_all(&data).expect("data dir");
    std::fs::create_dir_all(&exact).expect("exact dir");
    write_corpus(
        &data.join("hylla.db"),
        VectorIndexDeclaration::Approximate(ann_params()),
        stored,
    )
    .await;
    write_corpus(
        &exact.join("hylla.db"),
        VectorIndexDeclaration::Exact,
        stored,
    )
    .await;
    write_settings(&data.join("settings.db")).await;
    write_audit(&data.join("audit.db")).await;
    write_work(&data.join("work.db")).await;

    for dir in [&data, &exact] {
        for entry in std::fs::read_dir(dir).expect("dir") {
            let name = entry.expect("entry").file_name();
            let name = name.to_string_lossy();
            assert!(
                name.ends_with(".db"),
                "{name}: a journal outlived its database, so the file alone is not the state"
            );
        }
    }

    let sqlite_version = text(
        &query_rows(
            &raw(&data.join("hylla.db")).await.conn,
            "SELECT sqlite_version()",
            Vec::new(),
        )
        .await[0][0],
    );
    let (data_exact, data_fts) = answers(&data.join("hylla.db"), &queries).await;
    let (plain_exact, plain_fts) = answers(&exact.join("hylla.db"), &queries).await;
    let baseline = json!({
        "generated_by": "crates/hylla-test-support/tests/legacy_fixtures.rs regenerate_legacy_fixtures",
        "libsql_crate": "0.9.30",
        "sqlite_version": sqlite_version,
        "embeddings": {
            "source": match source { Source::Model => "model", Source::Deterministic => "deterministic stand-in: real-model baseline OWED" },
            "provider": DEV_CHAT_BASE_URL,
            "model": EMBED_MODEL,
            "dim": DIM,
        },
        "blob_layout": "F32_BLOB is the floats' little-endian bytes back to back: 4 bytes per dimension, no header, no trailer",
        "ann_index": {"search_l": 64, "max_neighbors": 8, "insert_l": 8, "alpha": 1.2, "compression": "Float8"},
        "corpora": {
            "data": {
                "stored_vectors": stored_vectors(&data.join("hylla.db")).await,
                "exact": data_exact,
                "fts": data_fts,
            },
            "corpus-exact": {
                "stored_vectors": stored_vectors(&exact.join("hylla.db")).await,
                "exact": plain_exact,
                "fts": plain_fts,
            },
        },
    });

    let target = fixtures();
    for (from, to) in [
        (&data, target.join("data")),
        (&exact, target.join("corpus-exact")),
    ] {
        std::fs::create_dir_all(&to).expect("fixture dir");
        for entry in std::fs::read_dir(from).expect("dir") {
            let entry = entry.expect("entry");
            std::fs::copy(entry.path(), to.join(entry.file_name())).expect("install fixture");
        }
    }
    std::fs::write(
        baseline_path(),
        serde_json::to_string_pretty(&baseline).expect("json") + "\n",
    )
    .expect("write baseline");
}

/// The settings writer the regeneration uses runs against today's settings
/// API. Regeneration is ignored and run by hand, so without this a change to
/// that API breaks it unseen until the day the fixtures must be rebuilt.
#[tokio::test]
async fn the_fixture_settings_writer_runs_on_a_fresh_database() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let path = scratch.path().join("settings.db");
    write_settings(&path).await;

    let db = hylla_settings::SettingsDb::open(&Utf8PathBuf::from_path_buf(path).expect("utf8"))
        .await
        .expect("settings");
    let group = db
        .group_get(&hylla_settings::DEFAULT_PROFILE)
        .await
        .expect("the fixture's prompt group");
    assert_eq!(group.name, *hylla_settings::DEFAULT_PROFILE);
    let prompt = db
        .prompt_get(
            &hylla_settings::DEFAULT_PROFILE,
            "code.Function",
            "summarize",
        )
        .await
        .expect("the fixture's prompt");
    assert!(
        prompt
            .template
            .contains("⟪HYLLA_DATA⟫{{content}}⟪/HYLLA_DATA⟫"),
        "{}",
        prompt.template
    );
}

/// The committed baseline was recorded from real model vectors; a stand-in
/// baseline would make every later parity check prove parity with noise.
#[test]
fn the_baseline_was_recorded_from_the_real_embedding_model() {
    let baseline = load_baseline();
    assert_eq!(baseline["embeddings"]["source"], "model");
    assert_eq!(baseline["embeddings"]["model"], EMBED_MODEL);
    assert_eq!(baseline["embeddings"]["dim"], DIM);
}

/// Today's code answers the recorded questions on both committed corpora
/// exactly as recorded: same ids in the same order, same scores, same
/// distances, same full-text rows and bm25 scores.
#[tokio::test]
async fn both_committed_corpora_answer_their_recorded_baseline() {
    let baseline = load_baseline();
    let queries = baseline_queries(&baseline);
    assert_eq!(queries.len(), QUERIES.len());
    for (name, dir) in [("data", data_dir()), ("corpus-exact", exact_corpus_dir())] {
        let (exact, fts) = answers(&dir.join("hylla.db"), &queries).await;
        let recorded = &baseline["corpora"][name];
        for (kind, fresh) in [("exact", &exact), ("fts", &fts)] {
            if let Some(moved) = first_difference(&recorded[kind], fresh, kind) {
                panic!("{name}: an answer moved at {moved}");
            }
        }
        assert!(
            exact
                .as_array()
                .expect("answers")
                .iter()
                .all(|q| q["top_k"].as_array().is_some_and(|hits| !hits.is_empty())),
            "{name}: an exact read that returns nothing proves nothing"
        );
    }
}

/// The stored vectors are the ones recorded, byte for byte, and the indexed
/// corpus really carries the libsql ANN index while the other does not.
#[tokio::test]
async fn the_committed_corpora_hold_the_recorded_vectors_and_index_shape() {
    let baseline = load_baseline();
    for (name, dir, indexed) in [
        ("data", data_dir(), true),
        ("corpus-exact", exact_corpus_dir(), false),
    ] {
        let scratch = scratch_copy_of(&dir);
        let corpus = scratch.path().join("hylla.db");
        assert_eq!(
            stored_vectors(&corpus).await,
            baseline["corpora"][name]["stored_vectors"],
            "{name}"
        );
        let conn = raw(&corpus).await;
        let index = query_rows(
            &conn,
            "SELECT sql FROM sqlite_master WHERE type = 'index' AND sql LIKE '%libsql_vector_idx%'",
            Vec::new(),
        )
        .await;
        assert_eq!(
            !index.is_empty(),
            indexed,
            "{name}: ANN index present = {indexed}"
        );
        let closed = query_rows(
            &conn,
            "SELECT count(node_id) FROM node_embeddings WHERE version_end IS NOT NULL",
            Vec::new(),
        )
        .await;
        assert_eq!(
            closed[0][0],
            libsql::Value::Integer(i64::try_from(REVISIONS.len()).expect("fits")),
            "{name}: every revision closed one vector window"
        );
    }
}

/// libsql stores a FLOAT32 vector as its floats' little-endian bytes back to
/// back — no header, no trailer. Measured two ways: on a literal, and on every
/// vector the committed corpus holds, against libsql's own `vector_extract`.
#[tokio::test]
async fn libsql_stores_a_float32_vector_as_raw_little_endian_floats() {
    let db = libsql::Builder::new_local(":memory:")
        .build()
        .await
        .expect("memory db");
    let conn = db.connect().expect("conn");
    let literal = [1.5_f32, -2.25, 0.0, 3.0e-7];
    let rows = query_rows(
        &conn,
        "SELECT vector32(?1)",
        vec![libsql::Value::Text(vector_literal(&literal))],
    )
    .await;
    let libsql::Value::Blob(blob) = &rows[0][0] else {
        panic!("vector32 answered {:?}", rows[0][0]);
    };
    assert_eq!(
        blob,
        &literal
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .collect::<Vec<_>>()
    );

    let scratch = scratch_copy_of(&data_dir());
    let conn = raw(&scratch.path().join("hylla.db")).await;
    let rows = query_rows(
        &conn,
        "SELECT embedding, vector_extract(embedding) FROM node_embeddings",
        Vec::new(),
    )
    .await;
    assert!(!rows.is_empty(), "the corpus holds vectors");
    for row in rows {
        let libsql::Value::Blob(blob) = &row[0] else {
            panic!("embedding is not a blob");
        };
        assert_eq!(blob.len(), DIM as usize * 4, "no header, no trailer");
        let decoded = decode_f32_blob(blob).expect("whole floats");
        let extracted: Vec<f32> = text(&row[1])
            .trim_matches(['[', ']'])
            .split(',')
            .map(|v| v.trim().parse().expect("float"))
            .collect();
        // `vector_extract` prints six significant digits, so its text agrees
        // with the exact bytes only to that precision.
        assert_eq!(decoded.len(), extracted.len());
        for (i, (d, e)) in decoded.iter().zip(&extracted).enumerate() {
            assert!(
                (d - e).abs() <= 1e-5 * d.abs().max(1e-3),
                "dimension {i}: bytes say {d}, libsql says {e}"
            );
        }
    }
}

/// The fixtures are the baseline the move to stock SQLite is proven against,
/// so they must hold the FINAL schema today's build writes. A migration step
/// added after the last regeneration would otherwise leave the move proven
/// against a database no user has; this names the gap and the fix.
#[tokio::test]
async fn the_committed_fixtures_hold_every_schema_step_todays_build_writes() {
    let scratch = scratch_copy_of(&data_dir());
    let mut behind = Vec::new();
    for (name, today) in [
        ("settings.db", hylla_settings::SCHEMA_VERSION),
        ("audit.db", hylla_audit::SCHEMA_VERSION),
    ] {
        let conn = raw(&scratch.path().join(name)).await;
        let held = match query_rows(&conn, "PRAGMA user_version", Vec::new()).await[0][0] {
            libsql::Value::Integer(v) => v,
            ref other => panic!("{name}: user_version answered {other:?}"),
        };
        if held != today {
            behind.push(format!(
                "{name} holds schema step {held}, today's build writes step {today}"
            ));
        }
    }
    assert!(
        behind.is_empty(),
        "the committed legacy fixtures are not at today's schema: {}. Regenerate them, with \
         OPENROUTER_API_KEY in the environment: cargo nextest run -p hylla-test-support \
         --test legacy_fixtures --run-ignored only",
        behind.join("; ")
    );
}

/// Every committed fixture is at the schema today's build writes: opening a
/// copy through each production opener changes nothing any table holds.
#[tokio::test]
async fn opening_the_committed_fixtures_with_todays_openers_changes_nothing() {
    let scratch = scratch_copy_of(&data_dir());
    let dir = scratch.path();
    drop(open_corpus(&dir.join("hylla.db"), None).await);
    let utf8 = |name: &str| Utf8PathBuf::from_path_buf(dir.join(name)).expect("utf8");
    drop(
        hylla_settings::SettingsDb::open(&utf8("settings.db"))
            .await
            .expect("settings"),
    );
    drop(
        hylla_audit::AuditDb::open(&utf8("audit.db"))
            .await
            .expect("audit"),
    );
    let storage: Arc<dyn Storage> = Arc::new(
        LibsqlStorage::open_local(dir.join("work.db"))
            .await
            .expect("work.db"),
    );
    drop(
        hylla_work::WorkGraph::from_storage(storage)
            .await
            .expect("work graph"),
    );

    let comparison = compare_data_dirs(&data_dir(), dir).await.expect("compare");
    assert!(comparison.is_identical(), "{comparison}");
    let user_version = |name: &'static str| async move {
        query_rows(
            &raw(&dir.join(name)).await.conn,
            "PRAGMA user_version",
            Vec::new(),
        )
        .await[0][0]
            .clone()
    };
    assert_eq!(
        user_version("settings.db").await,
        libsql::Value::Integer(hylla_settings::SCHEMA_VERSION)
    );
    assert_eq!(
        user_version("audit.db").await,
        libsql::Value::Integer(hylla_audit::SCHEMA_VERSION)
    );
}
