//! Runs `hylla_test_support::storage_contract_suite` against a real,
//! in-process (no Docker) [`LibsqlStorage`] — the executable proof that this
//! adapter honors the `Storage` port (SPEC: ONE trait, ONE adapter).
//!
//! This is an integration test (`tests/`, its own binary) rather than a
//! `#[cfg(test)]` unit test because the contract suite lives in a separate
//! crate (`hylla-test-support`, a dev-dependency) and exercises this
//! adapter purely through its public `Storage` trait impl — the same
//! surface any real consumer (FE API, MCP tool handlers, `GraphCheck::run`)
//! would use, not this crate's internal inherent methods.

use std::num::NonZeroU32;

use hylla_model::{ArtifactRef, NodeIdBuilder, NodeQuery, Scope};
use hylla_storage::{DoiBinding, ExternalFact, Storage};
use hylla_storage_libsql::LibsqlStorage;

#[tokio::test]
async fn libsql_storage_passes_the_full_storage_contract_suite() {
    hylla_test_support::storage_contract_suite(|| async {
        LibsqlStorage::open_in_memory()
            .await
            .expect("open_in_memory for a fresh contract-suite store")
    })
    .await;
}

/// Opens a schema-ready adapter behind the `Storage` port — the exact
/// `&dyn Storage` shape every real consumer holds, proving the external-fact
/// OVERRIDE fires through the trait, not just the inherent method.
async fn port() -> std::sync::Arc<dyn Storage> {
    let storage = LibsqlStorage::open_in_memory().await.expect("open");
    Storage::ensure_schema(&storage)
        .await
        .expect("ensure_schema");
    std::sync::Arc::new(storage)
}

/// SPEC §14.4 (Wt2a acceptance 1): the libsql adapter OVERRIDES the fail-loud
/// default — `record_external_facts` persists, `list_external_facts` reads them
/// back cursor-drained and DOI-isolated, through the `Storage` port.
#[tokio::test]
async fn external_facts_round_trip_through_the_storage_port() {
    let store = port().await;
    let facts = vec![
        ExternalFact {
            doi: "10.1/a".into(),
            fact_kind: "retracted".into(),
            source: "retraction-watch".into(),
            payload_json: r#"{"nature":"Retraction"}"#.into(),
            retrieved_at: 100,
        },
        ExternalFact {
            doi: "10.2/b".into(),
            fact_kind: "concern".into(),
            source: "crossref".into(),
            payload_json: "{}".into(),
            retrieved_at: 200,
        },
    ];
    store.record_external_facts(&facts).await.expect("record");

    let a = store.list_external_facts("10.1/a").await.expect("list a");
    assert_eq!(
        a,
        vec![facts[0].clone()],
        "DOI filter isolates + payload exact"
    );
    assert!(
        store
            .list_external_facts("10.9/none")
            .await
            .expect("absent doi is empty, never Unsupported after override")
            .is_empty()
    );
}

/// SPEC §14.4 (Wt2a acceptance 2): DOI binding round-trips through the port.
#[tokio::test]
async fn doi_binding_round_trips_through_the_storage_port() {
    let store = port().await;
    let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
    let node_id = NodeIdBuilder::new(&artifact).segment("paper").build();
    store
        .record_doi_binding("10.1/a", &Scope::Artifact(artifact.clone()), &node_id)
        .await
        .expect("bind");
    let bindings = store.doi_bindings("10.1/a").await.expect("read");
    assert_eq!(
        bindings,
        vec![DoiBinding {
            doi: "10.1/a".into(),
            scope: Scope::Artifact(artifact),
            node_id,
        }]
    );
}

/// SPEC §14.4 (Wt2a acceptance 4): a fact append + a `--doi` bind write ZERO
/// `nodes` rows — the side-store is provenance, never graph content — verified
/// through the port's own `nodes_page` reader.
#[tokio::test]
async fn side_store_writes_leave_the_graph_empty_through_the_port() {
    let store = port().await;
    let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
    let node_id = NodeIdBuilder::new(&artifact).segment("p").build();
    store
        .record_external_facts(&[ExternalFact {
            doi: "10.1/a".into(),
            fact_kind: "retracted".into(),
            source: "retraction-watch".into(),
            payload_json: "{}".into(),
            retrieved_at: 1,
        }])
        .await
        .expect("record fact");
    store
        .record_doi_binding("10.1/a", &Scope::Artifact(artifact.clone()), &node_id)
        .await
        .expect("bind");

    let page = store
        .nodes_page(
            NodeQuery {
                scope: Some(Scope::Artifact(artifact)),
                ..Default::default()
            },
            NonZeroU32::new(16).unwrap(),
            None,
        )
        .await
        .expect("read nodes");
    assert!(
        page.items.is_empty(),
        "side-store writes minted no graph nodes"
    );
}
