//! Runs `hylla_test_support::storage_contract_suite` against a real
//! `dgraph/standalone:v25.3.5`-backed [`DgraphStorage`] — the executable
//! proof that this adapter honors the `Storage` port (SPEC: ONE trait, BOTH
//! adapters), the second backend passing the exact same suite
//! `hylla-storage-turso/tests/contract.rs` already does.
//!
//! Env-gated (`#[ignore]`) per the workspace's dgraph tier convention. Run
//! with `cargo nextest run -p hylla-storage-dgraph --run-ignored ignored-only`
//! (Docker must be up).
//!
//! # One real container, wiped between each "fresh store"
//!
//! `storage_contract_suite`'s `mk_fresh_store` factory is called once per
//! assertion group and must hand back a genuinely EMPTY store each time (see
//! that function's own doc comment) — `hylla-storage-turso`'s equivalent test
//! satisfies this trivially by opening a brand-new `:memory:` database per
//! call. Starting a brand-new `dgraph/standalone` CONTAINER per call would
//! work too, but the contract suite's `Fut: Future<Output = S>` shape only
//! lets a closure return the storage value, not a `(storage, container)`
//! pair — and dropping a `testcontainers::ContainerAsync` stops the
//! container, which would kill the very DGraph process `storage` is still
//! connected to. Rather than leaking N containers (`std::mem::forget`, never
//! cleaned up), this test starts ONE container up front and wipes every row
//! DGraph is currently holding (via the real `Query`+`Mutate` RPCs, not a
//! schema reset) before handing back a `DgraphStorage` for each fresh-store
//! request — a real, full data wipe against a real DGraph, just reusing one
//! container's connection instead of paying a fresh container's startup cost
//! six times over.
use hylla_storage_dgraph::pb::Mutation;
use hylla_storage_dgraph::{DgraphClient, DgraphStorage};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct UidRow {
    uid: String,
}

#[derive(Debug, Deserialize, Default)]
struct UidRowsResponse {
    #[serde(default)]
    q: Vec<UidRow>,
}

/// Deletes every triple/type for every `dgraph.type`-tagged node currently
/// stored — a real, whole-database wipe issued through the same public
/// `Query`/`Mutate` RPCs any consumer uses, not a schema-level reset.
async fn wipe_all(client: &mut DgraphClient) {
    let resp = client
        .query("{ q(func: has(dgraph.type)) { uid } }")
        .await
        .expect("query every stored uid");
    let parsed: UidRowsResponse = if resp.json.is_empty() {
        UidRowsResponse::default()
    } else {
        serde_json::from_slice(&resp.json).expect("parse uid list")
    };
    if parsed.q.is_empty() {
        return;
    }

    let mut del_nquads = String::new();
    for row in parsed.q {
        del_nquads.push_str(&format!("<{}> * * .\n", row.uid));
    }
    client
        .mutate(
            Mutation {
                del_nquads: del_nquads.into_bytes(),
                ..Default::default()
            },
            0,
            true,
        )
        .await
        .expect("wipe mutation");
}

/// Cross-process advisory lock serializing every real `dgraph/standalone`
/// container this crate's `#[ignore]`-gated dgraph-tier tests start.
/// `cargo nextest` schedules each `#[test]` as its own OS process with (by
/// default) num-CPU-wide parallelism, so multiple dgraph-tier tests across
/// this crate's files can otherwise start containers concurrently;
/// reproduced live — enough concurrent DGraph Alpha instances starve each
/// other and a `Query`/`Mutate` RPC fails mid-call with a transport-level
/// `BrokenPipe`, not a real product bug. A single well-known lock file under
/// the OS temp dir, held via `std::fs::File::lock` (stable in `std` since
/// Rust 1.89, no new dependency) for this test's whole body, makes this
/// test serialize against `src/reads.rs`'s and `src/search.rs`'s identically
/// named copy of this same helper (duplicated per-file rather than shared,
/// since those live in a different compilation unit than this integration
/// test binary) regardless of which process nextest schedules concurrently.
/// The lock releases automatically when the returned `File` drops at the
/// end of the test function.
///
/// This only covers the real-dgraph tests in files this unit owns
/// (`reads.rs`, `search.rs`, this file); `apply.rs`/`artifact.rs` own their
/// own real-container tests out of this unit's file scope and are not
/// covered — a fully crate-wide guarantee needs those files (or a
/// workspace-level nextest test-group) to adopt the identical lock-file
/// path/mechanism.
fn dgraph_tier_lock() -> std::fs::File {
    let path = std::env::temp_dir().join("hylla-dgraph-tier.lock");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .expect("open (or create) the shared dgraph-tier lock file");
    file.lock().expect("acquire the shared dgraph-tier lock");
    file
}

#[tokio::test]
#[ignore = "needs Docker: starts a real dgraph/standalone:v25.3.5 container"]
async fn dgraph_storage_passes_the_full_storage_contract_suite() {
    let _dgraph_tier_guard = dgraph_tier_lock();
    let container = hylla_test_support::containers::start_dgraph()
        .await
        .expect("start dgraph/standalone container");
    let port = container
        .get_host_port_ipv4(hylla_test_support::containers::DGRAPH_GRPC_PORT)
        .await
        .expect("mapped grpc port");
    let endpoint = format!("http://127.0.0.1:{port}");

    let template_client = DgraphClient::connect(&endpoint)
        .await
        .expect("connect to dgraph");
    // Schema (predicates/types) is idempotent and independent of DATA, so it
    // is applied once up front rather than per fresh-store request — only
    // the DATA needs wiping between checks.
    DgraphStorage::new(template_client.clone())
        .ensure_schema()
        .await
        .expect("ensure_schema");

    hylla_test_support::storage_contract_suite(|| {
        let mut client = template_client.clone();
        async move {
            wipe_all(&mut client).await;
            DgraphStorage::new(client)
        }
    })
    .await;
}
