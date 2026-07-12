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
