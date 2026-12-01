//! The imports pass sends several definition requests to one server at once,
//! and still links every use of an imported name to its definition.
//!
//! The fixture is one Rust crate whose module `b` imports eight functions of
//! module `a` and calls each, so the pass asks at least eight questions of
//! one rust-analyzer session.
//!
//! The test needs `rust-analyzer` and `cargo` on the path.

use crate::common;

use hylla_ingest::lsp::imports::LSP_IMPORTS_PROVENANCE;

const PHASE: &str = "lsp.imports";
const NAME: &str = "imports-in-flight";
const NAMES: usize = 8;

#[tokio::test(flavor = "multi_thread")]
async fn imports_keep_several_requests_in_flight_per_session() {
    let module: String = (0..NAMES)
        .map(|n| format!("pub fn t{n}() -> i32 {{\n    {n}\n}}\n"))
        .collect();
    let names: Vec<String> = (0..NAMES).map(|n| format!("t{n}")).collect();
    let calls: Vec<String> = names.iter().map(|n| format!("{n}()")).collect();
    let user = format!(
        "use crate::a::{{{}}};\n\npub fn user() -> i32 {{\n    {}\n}}\n",
        names.join(", "),
        calls.join(" + ")
    );
    let files = [
        ("src/lib.rs", "pub mod a;\npub mod b;\n".to_owned()),
        ("src/a.rs", module),
        ("src/b.rs", user),
    ];
    let ingest = common::ingest_traced(NAME, &files, common::WINDOW).await;

    let edges = ingest.edges(LSP_IMPORTS_PROVENANCE, "imports").await;
    assert!(
        edges.contains(&("src/b.rs".to_owned(), "src/a.rs".to_owned())),
        "the file using the names imports the file defining them: {edges:?}"
    );
    for name in &names {
        assert!(
            edges.contains(&("user".to_owned(), name.clone())),
            "`user` imports `{name}`: {edges:?}"
        );
    }
    ingest.assert_overlap(PHASE);
    ingest.assert_within(PHASE, common::WINDOW);
    ingest
        .assert_same_edges_as_one_at_a_time(NAME, &files, LSP_IMPORTS_PROVENANCE, PHASE)
        .await;
}
