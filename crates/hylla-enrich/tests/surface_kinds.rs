//! A repo carrying lockfiles of several kinds, a CI workflow and a Dockerfile enriches to an
//! empty frontier: the kinds ingest's surface builders mint are classed by the
//! shipped enrichment kind rules, never refused, and never offered to an agent.
//! Without those rules the same corpus stops the frontier naming the kind.

use std::collections::BTreeSet;
use std::sync::Arc;

use async_trait::async_trait;
use camino::Utf8PathBuf;
use futures::StreamExt;
use futures::stream::BoxStream;
use hylla_enrich::handlers::ready::enrichment_ready_snapshot;
use hylla_enrich::handlers::submit::EnrichmentSubmitStore;
use hylla_enrich::{
    DeclaredEligibilityPolicy, EligibilityError, EnrichmentStore, HandlerError, SubmitOutcome,
    SummarySubmission, submit_summaries,
};
use hylla_ingest::code_only_pipeline;
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Edge, EdgeQuery, Enrichment, EnrichmentStatus, Node,
    NodeId, NodeQuery, Scope, Snapshot, SnapshotPredicate,
};
use hylla_settings::SettingsDb;
use hylla_storage::{CasExpectation, Storage, StorageError};
use hylla_storage_sqlite::SqliteStorage;
use tempfile::TempDir;

struct RealStore(Arc<SqliteStorage>);

#[async_trait]
impl EnrichmentStore for RealStore {
    type Error = StorageError;

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, Self::Error> {
        <SqliteStorage as Storage>::get_node(&self.0, scope, id).await
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, Self::Error>> {
        <SqliteStorage as Storage>::nodes(&self.0, q)
    }

    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, Self::Error>> {
        <SqliteStorage as Storage>::edges(&self.0, q)
    }

    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, Self::Error> {
        <SqliteStorage as Storage>::apply(&self.0, cs).await
    }
}

#[async_trait]
impl EnrichmentSubmitStore for RealStore {
    async fn apply_enrichment_cas(
        &self,
        changes: ChangeSet,
        expectation: CasExpectation,
        summary_embedding: Vec<f32>,
    ) -> Result<ApplyReport, Self::Error> {
        <SqliteStorage as Storage>::apply_enrichment_submit(
            &self.0,
            changes,
            expectation,
            summary_embedding,
        )
        .await
    }
}

const LIB_RS: &str = "pub fn area(side: f64) -> f64 {\n    side * side\n}\n";

const CARGO_LOCK: &str = "version = 4\n\n\
[[package]]\nname = \"fixture\"\nversion = \"0.1.0\"\ndependencies = [\n \"itoa\",\n]\n\n\
[[package]]\nname = \"itoa\"\nversion = \"1.0.11\"\n\
source = \"registry+https://github.com/rust-lang/crates.io-index\"\n";

const WORKFLOW: &str = "name: ci\non: push\njobs:\n  test:\n    runs-on: ubuntu-latest\n    \
steps:\n      - uses: actions/checkout@v4\n      - run: cargo test\n";

const DOCKERFILE: &str = "FROM rust:1.80\nRUN cargo build\n";

/// The other lock kinds, each in the smallest form its reader reads.
const OTHER_LOCKS: [(&str, &str); 4] = [
    (
        "web/bun.lock",
        "{\"lockfileVersion\": 1, \"workspaces\": {\"\": {\"name\": \"web\", \"version\": \"1.0.0\"}}, \"packages\": {}}\n",
    ),
    ("py/uv.lock", "version = 1\n"),
    ("pdm/pdm.lock", "[metadata]\nlock_version = \"4.5.0\"\n"),
    (
        "pipenv/Pipfile.lock",
        "{\"_meta\": {\"pipfile-spec\": 6}, \"default\": {}, \"develop\": {}}\n",
    ),
];

/// Kinds the surface builders mint over the fixture above.
const SURFACE_KINDS: [&str; 9] = [
    "build.Lockfile.Cargo",
    "deps.Package.cargo",
    "deps.Package.npm",
    "ci.Workflow",
    "build.Dockerfile",
    "build.Lockfile.Bun",
    "build.Lockfile.Uv",
    "build.Lockfile.Pdm",
    "build.Lockfile.Pipenv",
];

fn artifact() -> ArtifactRef {
    ArtifactRef::new("github.com/hylla-io/enrich-surface-kinds", "main").expect("artifact ref")
}

fn at() -> SnapshotPredicate {
    SnapshotPredicate::at(Snapshot::committed(1).expect("committed"))
}

fn embedder() -> hylla_enrich::SummaryEmbeddingRuntime {
    let content = hylla_ingest::testing::content_embedding_runtime();
    hylla_enrich::SummaryEmbeddingRuntime::new(
        content.bounded(),
        *content.guard(),
        *content.token_counter(),
        content.model(),
        content.dimension(),
    )
    .expect("the shared test declaration is self-consistent")
}

/// The production pipeline over a repo holding code and all three surfaces.
async fn ingested() -> (RealStore, TempDir) {
    let storage = SqliteStorage::open_in_memory().await.expect("open");
    storage
        .configure_embedding_dim(hylla_ingest::testing::dimension())
        .expect("declare the vector width before schema");
    Storage::ensure_schema(&storage)
        .await
        .expect("ensure_schema");
    let storage = Arc::new(storage);
    let repo = TempDir::new().expect("tempdir");
    let write = |rel: &str, body: &str| {
        let path = repo.path().join(rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, body).expect("write fixture file");
    };
    write("lib.rs", LIB_RS);
    write("Cargo.lock", CARGO_LOCK);
    write(".github/workflows/ci.yml", WORKFLOW);
    write("Dockerfile", DOCKERFILE);
    for (at, body) in OTHER_LOCKS {
        write(at, body);
    }
    let root = Utf8PathBuf::from_path_buf(repo.path().to_path_buf()).expect("utf8");
    code_only_pipeline(
        storage.clone(),
        Some(hylla_ingest::testing::content_embedding_runtime()),
    )
    .with_language_servers(hylla_ingest::testing::serverless_languages())
    .with_embedding_units(hylla_ingest::testing::shipped_embedding_units())
    .ingest(
        &root,
        artifact(),
        Snapshot::committed(1).expect("committed"),
    )
    .await
    .expect("real ingest of the fixture");
    (RealStore(storage), repo)
}

async fn shipped_settings() -> SettingsDb {
    let db = SettingsDb::open_in_memory().await.expect("open settings");
    db.seed_default_ingest_declarations()
        .await
        .expect("seed shipped declarations");
    db
}

async fn policy(db: &SettingsDb) -> DeclaredEligibilityPolicy {
    let base = DeclaredEligibilityPolicy::new(
        db.unit_rules_all().await.expect("load unit rules"),
        hylla_ingest::router::node_language,
    )
    .expect("one declaration per language");
    match db.enrichment_kind_rules().await.expect("read kind rules") {
        Some(rules) => base
            .with_kind_rules(rules.declared().expect("valid rules"))
            .expect("no shadowing rule"),
        None => base,
    }
}

async fn all_nodes(store: &RealStore) -> Vec<Node> {
    <SqliteStorage as Storage>::nodes(
        &store.0,
        NodeQuery {
            scope: Some(Scope::Artifact(artifact())),
            snapshot: Some(at()),
            ..Default::default()
        },
    )
    .map(|n| n.expect("read node"))
    .collect()
    .await
}

fn submission(node_id: NodeId) -> SummarySubmission {
    SummarySubmission {
        node_id,
        enrichment: Enrichment {
            algo_provenance: "surface-kinds-test".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 0,
            status: EnrichmentStatus::Enriched,
            summary: "summary".into(),
        },
    }
}

/// Summarises every offer until the frontier is empty; returns what it offered.
async fn drain(store: &RealStore, policy: &DeclaredEligibilityPolicy) -> BTreeSet<NodeId> {
    let scope = Scope::Artifact(artifact());
    let mut offered = BTreeSet::new();
    loop {
        let ready = enrichment_ready_snapshot(store, policy, &scope, at())
            .await
            .expect("the frontier classifies every node the ingest built");
        let batch: Vec<NodeId> = ready
            .candidates
            .iter()
            .flat_map(|c| c.dispatch.node_ids.iter().cloned())
            .collect();
        if batch.is_empty() {
            return offered;
        }
        assert!(
            batch.iter().all(|id| offered.insert(id.clone())),
            "a node was offered twice: the frontier is not advancing"
        );
        let outcomes = submit_summaries(
            store,
            policy,
            &embedder(),
            &scope,
            batch.into_iter().map(submission).collect(),
        )
        .await;
        if let Some(rejected) = outcomes
            .iter()
            .find(|o| matches!(o, SubmitOutcome::Rejected { .. }))
        {
            panic!("an offered node was refused: {rejected:?}");
        }
    }
}

#[tokio::test]
async fn surface_kinds_complete_the_frontier_under_the_shipped_rules() {
    let (store, _repo) = ingested().await;
    let nodes = all_nodes(&store).await;
    let kinds: BTreeSet<&str> = nodes.iter().map(|n| n.core.kind.as_str()).collect();
    for kind in SURFACE_KINDS {
        assert!(
            kinds.contains(kind),
            "precondition: ingest mints `{kind}`; kinds = {kinds:?}"
        );
    }
    let surface: BTreeSet<NodeId> = nodes
        .iter()
        .filter(|n| SURFACE_KINDS.contains(&n.core.kind.as_str()))
        .map(|n| n.core.id.clone())
        .collect();
    let function = nodes
        .iter()
        .find(|n| n.core.kind == "code.function_item")
        .expect("precondition: ingest mints `area`")
        .core
        .id
        .clone();

    let offered = drain(&store, &policy(&shipped_settings().await).await).await;
    assert!(offered.contains(&function), "the code unit is summarised");
    let offered_surface: Vec<&NodeId> = surface.intersection(&offered).collect();
    assert!(
        offered_surface.is_empty(),
        "surface nodes are declared not summarised: {offered_surface:?}"
    );
}

/// Every kind the lockfile surface can mint, whatever lock kind made it, is
/// declared by the shipped rules: a lock kind added to ingest without a rule
/// would stop the frontier on every repo that holds one.
#[test]
fn every_kind_the_lockfile_surface_mints_is_declared_by_the_shipped_rules() {
    let declared = hylla_settings::shipped_enrichment_kind_rules()
        .expect("shipped rules")
        .declared()
        .expect("valid rules");
    let missing: Vec<String> = hylla_ingest::surfaces::lockfile::minted_kinds()
        .into_iter()
        .filter(|kind| !declared.contains_key(kind))
        .collect();
    assert!(
        missing.is_empty(),
        "no enrichment kind rule for {missing:?}"
    );
}

#[tokio::test]
async fn without_the_kind_rules_a_surface_kind_stops_the_frontier_by_name() {
    let (store, _repo) = ingested().await;
    let db = shipped_settings().await;
    assert!(
        db.setting_delete(hylla_settings::ENRICHMENT_KIND_RULES_KEY)
            .await
            .expect("remove the rules row"),
        "precondition: the shipped rules were seeded"
    );
    let refused = enrichment_ready_snapshot(
        &store,
        &policy(&db).await,
        &Scope::Artifact(artifact()),
        at(),
    )
    .await
    .expect_err("an undeclared surface kind must stop the frontier");
    match &refused {
        HandlerError::Eligibility(EligibilityError::UnknownKind { kind, .. }) => {
            assert!(
                SURFACE_KINDS.contains(&kind.as_str()),
                "the refusal names a surface kind: {refused}"
            );
            assert!(
                refused.to_string().contains("hylla settings review"),
                "the refusal names the command that fixes it: {refused}"
            );
        }
        other => panic!("expected a typed unknown-kind refusal, got {other:?}"),
    }
}
