//! The implements pass sends several implementation requests, and several
//! definition requests, to one server at once, and still links every
//! implementor to what it implements.
//!
//! The fixture is one Rust crate that declares a trait and eight structs that
//! implement it, so the pass asks nine questions of one rust-analyzer session
//! and follows eight implementor sites.
//!
//! The test needs `rust-analyzer` and `cargo` on the path.

use crate::common;

use std::collections::BTreeSet;

use hylla_ingest::lsp::implements::LSP_IMPLEMENTS_PROVENANCE;

const PHASE: &str = "lsp.implements";
const NAME: &str = "implements-in-flight";
const IMPLEMENTORS: usize = 8;

#[tokio::test(flavor = "multi_thread")]
async fn implements_keep_several_requests_in_flight_per_session() {
    let mut lib = "pub trait Shape {}\n".to_owned();
    for n in 0..IMPLEMENTORS {
        lib.push_str(&format!("\npub struct S{n};\n\nimpl Shape for S{n} {{}}\n"));
    }
    let files = [("src/lib.rs", lib)];
    let ingest = common::ingest_traced(NAME, &files, common::WINDOW).await;

    let edges = ingest.edges(LSP_IMPLEMENTS_PROVENANCE, "implements").await;
    let want: BTreeSet<(String, String)> = (0..IMPLEMENTORS)
        .map(|n| (format!("S{n}"), "Shape".to_owned()))
        .collect();
    assert_eq!(
        edges, want,
        "every struct implements `Shape`, and only that"
    );
    ingest.assert_overlap(PHASE);
    ingest.assert_within(PHASE, common::WINDOW);
    ingest
        .assert_same_edges_as_one_at_a_time(NAME, &files, LSP_IMPLEMENTS_PROVENANCE, PHASE)
        .await;
}
