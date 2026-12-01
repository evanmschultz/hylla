//! The re-exports pass sends several definition requests to one server at
//! once, and still links the re-exporting file to every name it exposes.
//!
//! The fixture is one Rust crate whose root re-exports eight functions of one
//! module: four through one list and four through a statement each, so the
//! pass asks eight questions of one rust-analyzer session.
//!
//! The test needs `rust-analyzer` and `cargo` on the path.

use crate::common;

use std::collections::BTreeSet;

use hylla_ingest::lsp::re_exports::LSP_RE_EXPORTS_PROVENANCE;
use hylla_model::RE_EXPORTS_VERB;

const PHASE: &str = "lsp.re_exports";
const NAME: &str = "re-exports-in-flight";
const NAMES: usize = 8;

#[tokio::test(flavor = "multi_thread")]
async fn re_exports_keep_several_requests_in_flight_per_session() {
    let module: String = (0..NAMES)
        .map(|n| format!("pub fn t{n}() -> i32 {{\n    {n}\n}}\n"))
        .collect();
    let mut lib = "mod a;\npub use a::{t0, t1, t2, t3};\n".to_owned();
    for n in 4..NAMES {
        lib.push_str(&format!("pub use a::t{n};\n"));
    }
    let files = [("src/a.rs", module), ("src/lib.rs", lib)];
    let ingest = common::ingest_traced(NAME, &files, common::WINDOW).await;

    let edges = ingest
        .edges(LSP_RE_EXPORTS_PROVENANCE, RE_EXPORTS_VERB)
        .await;
    let want: BTreeSet<(String, String)> = (0..NAMES)
        .map(|n| ("src/lib.rs".to_owned(), format!("t{n}")))
        .collect();
    assert_eq!(edges, want, "the root re-exports every name it exposes");
    ingest.assert_overlap(PHASE);
    ingest.assert_within(PHASE, common::WINDOW);
    ingest
        .assert_same_edges_as_one_at_a_time(NAME, &files, LSP_RE_EXPORTS_PROVENANCE, PHASE)
        .await;
}
