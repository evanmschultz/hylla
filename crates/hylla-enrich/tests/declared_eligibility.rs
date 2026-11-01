//! Summary eligibility comes from the shipped per-language unit rules: a
//! statement is graph-only and never offered, a function is, and a kind the
//! declaration does not name stops the frontier naming language and kind.

use std::collections::BTreeSet;

use async_trait::async_trait;
use camino::Utf8PathBuf;
use futures::stream::BoxStream;
use hylla_enrich::handlers::ready::enrichment_ready_snapshot;
use hylla_enrich::handlers::submit::EnrichmentSubmitStore;
use hylla_enrich::{
    DeclaredEligibilityPolicy, EligibilityError, EnrichmentStore, HandlerError, SubmitOutcome,
    SummarySubmission, submit_summaries,
};
use hylla_ingest::builder::code::CodeBuilder;
use hylla_ingest::builder::registry::NodeLookup;
use hylla_ingest::parser::FileParser;
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Edge, EdgeQuery, Enrichment, EnrichmentStatus, Node,
    NodeId, NodeQuery, Scope, Snapshot, SnapshotPredicate, UnitRuleError,
};
use hylla_settings::SettingsDb;
use hylla_storage::{CasExpectation, Storage, StorageError};
use hylla_storage_sqlite::SqliteStorage;
use tempfile::TempDir;

const LIB_RS: &str = "pub fn total_area(sides: &[f64]) -> f64 {\n    \
                      let count = sides.len();\n    \
                      let doubled = count * 2;\n    \
                      doubled as f64\n}\n";

struct Reader<'a>(&'a SqliteStorage);

#[async_trait]
impl NodeLookup for Reader<'_> {
    type Error = StorageError;

    async fn lookup(&self, scope: &Scope, id: &NodeId) -> Result<Option<Node>, StorageError> {
        match Storage::get_node(self.0, scope, id).await {
            Ok(node) => Ok(Some(node)),
            Err(StorageError::NodeNotFound { .. }) => Ok(None),
            Err(other) => Err(other),
        }
    }
}

struct RealStore(SqliteStorage);

#[async_trait]
impl EnrichmentStore for RealStore {
    type Error = StorageError;

    async fn summary_replacement_due(
        &self,
        scope: &Scope,
        id: &NodeId,
        version: hylla_model::Snapshot,
        at: hylla_model::Snapshot,
    ) -> Result<bool, Self::Error> {
        Storage::summary_replacement_due(&self.0, scope, id, version, at).await
    }

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        Storage::get_node(&self.0, scope, id).await
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        Storage::nodes(&self.0, q)
    }

    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        Storage::edges(&self.0, q)
    }

    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        Storage::apply(&self.0, cs).await
    }
}

#[async_trait]
impl EnrichmentSubmitStore for RealStore {
    async fn apply_enrichment_cas(
        &self,
        changes: ChangeSet,
        expectation: CasExpectation,
        summary_embedding: Vec<f32>,
    ) -> Result<ApplyReport, StorageError> {
        Ok(
            SqliteStorage::apply_enrichment_submit(
                &self.0,
                changes,
                expectation,
                summary_embedding,
            )
            .await?,
        )
    }
}

/// The declared summary route: the shared test content declaration, so one
/// model identity and one width govern both facets.
fn embedder() -> hylla_enrich::SummaryEmbeddingRuntime {
    let content = hylla_ingest::testing::content_embedding_runtime();
    hylla_enrich::SummaryEmbeddingRuntime::new(
        content.bounded(),
        content.guard().clone(),
        *content.token_counter(),
        content.model(),
        content.dimension(),
    )
    .expect("setup: the shared test declaration is self-consistent")
}

fn artifact() -> ArtifactRef {
    ArtifactRef::new("github.com/hylla-io/enrich-declared-eligibility", "main")
        .expect("setup: artifact ref")
}

fn at() -> SnapshotPredicate {
    SnapshotPredicate::at(Snapshot::committed(1).expect("setup: committed band"))
}

/// Real bage parse + real code builder over [`LIB_RS`], applied to a real
/// SQLite corpus.
async fn ingested() -> (RealStore, Vec<Node>) {
    let storage = SqliteStorage::open_in_memory()
        .await
        .expect("setup: open corpus");
    storage
        .configure_embedding_dim(hylla_ingest::testing::dimension())
        .expect("setup: declare the vector width before schema");
    Storage::ensure_schema(&storage)
        .await
        .expect("setup: schema");
    let dir = TempDir::new().expect("setup: tempdir");
    std::fs::write(dir.path().join("lib.rs"), LIB_RS).expect("setup: write lib.rs");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("setup: utf8 path");
    let parsed = FileParser::new()
        .parse_file(&root.join("lib.rs"))
        .expect("setup: bage parse");
    let build = CodeBuilder::new(
        &Reader(&storage),
        &hylla_settings::shipped_unit_rules()
            .unwrap()
            .into_iter()
            .find(|r| r.language() == "rust")
            .unwrap(),
    )
    .build_file(
        &artifact(),
        Snapshot::committed(1).expect("setup: committed band"),
        &parsed,
    )
    .await
    .expect("setup: code builder");
    let nodes = build.nodes.clone();
    Storage::apply(
        &storage,
        ChangeSet {
            scope: Scope::Artifact(artifact()),
            evict_file_paths: Vec::new(),
            nodes: build.nodes,
            edges: build.edges,
        },
    )
    .await
    .expect("setup: apply build");
    Storage::upsert_artifact(
        &storage,
        &artifact(),
        &hylla_storage::ArtifactMeta {
            display_name: "declared eligibility fixture".into(),
            latest_version: Snapshot::committed(1).expect("setup: committed artifact head"),
            split_label: None,
            structural_only: false,
        },
    )
    .await
    .expect("setup: publish artifact head");
    (RealStore(storage), nodes)
}

/// The shipped declaration, read back from a seeded settings.db.
async fn shipped_declaration() -> SettingsDb {
    let db = SettingsDb::open_in_memory()
        .await
        .expect("setup: open settings");
    db.seed_default_unit_rules()
        .await
        .expect("setup: seed shipped unit rules");
    db
}

async fn policy(db: &SettingsDb) -> DeclaredEligibilityPolicy {
    DeclaredEligibilityPolicy::new(
        db.unit_rules_all().await.expect("setup: load declaration"),
        hylla_ingest::router::node_language,
    )
    .expect("setup: one declaration per language")
}

fn submission(node_id: NodeId) -> SummarySubmission {
    SummarySubmission {
        node_id,
        enrichment: Enrichment {
            algo_provenance: "declared-eligibility-test".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 0,
            status: EnrichmentStatus::Enriched,
            summary: "summary".into(),
        },
    }
}

/// Every node the production frontier offers, summarising each offer until
/// the frontier is empty.
async fn drain(store: &RealStore, policy: &DeclaredEligibilityPolicy) -> BTreeSet<NodeId> {
    let scope = Scope::Artifact(artifact());
    let mut offered = BTreeSet::new();
    loop {
        let ready = enrichment_ready_snapshot(store, policy, &scope, at())
            .await
            .expect("setup: ready frontier");
        let batch: Vec<NodeId> = ready
            .candidates
            .iter()
            .flat_map(|c| c.dispatch.node_ids.iter().cloned())
            .collect();
        if batch.is_empty() {
            return offered;
        }
        offered.extend(batch.iter().cloned());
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
            panic!("setup: an offered node was refused: {rejected:?}");
        }
    }
}

fn ids_of_kind(nodes: &[Node], kind: &str) -> Vec<NodeId> {
    nodes
        .iter()
        .filter(|n| n.core.kind == kind)
        .map(|n| n.core.id.clone())
        .collect()
}

#[tokio::test]
async fn statement_node_is_never_summarized() {
    let (store, nodes) = ingested().await;
    let statements = ids_of_kind(&nodes, "code.let_declaration");
    let functions = ids_of_kind(&nodes, "code.function_item");
    assert_eq!(
        (statements.len(), functions.len()),
        (2, 1),
        "precondition: ingest mints both `let` statements and `total_area`; kinds = {:?}",
        nodes
            .iter()
            .map(|n| n.core.kind.as_str())
            .collect::<Vec<_>>()
    );

    let db = shipped_declaration().await;
    let offered = drain(&store, &policy(&db).await).await;
    let offered_statements: Vec<&NodeId> = statements
        .iter()
        .filter(|id| offered.contains(id))
        .collect();
    assert!(
        offered_statements.is_empty() && offered.contains(&functions[0]),
        "the shipped rust declaration makes `let_declaration` graph-only and `function_item` a \
         unit: statements offered = {offered_statements:?}, function offered = {}",
        offered.contains(&functions[0])
    );

    assert!(
        db.unit_rule_remove("rust", "let_declaration")
            .await
            .expect("setup: remove declaration"),
        "setup: the shipped rust declaration names `let_declaration`"
    );
    let (fresh, _) = ingested().await;
    let refused = enrichment_ready_snapshot(
        &fresh,
        &policy(&db).await,
        &Scope::Artifact(artifact()),
        at(),
    )
    .await
    .expect_err("an undeclared kind must stop the frontier, never default to a class");
    let named = match &refused {
        HandlerError::Eligibility(EligibilityError::Undeclared { source, .. }) => source,
        other => panic!("expected a typed undeclared-kind refusal, got {other:?}"),
    };
    assert_eq!(
        named,
        &UnitRuleError::UndeclaredKind {
            language: "rust".into(),
            kind: "let_declaration".into(),
        },
        "the refusal names the language and the kind to declare: {refused}"
    );
}
