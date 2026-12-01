//! The declared-bodies pass sends several definition requests to one server at
//! once, and still links each body-less `mod` to its file.
//!
//! The fixture is one Rust crate whose root declares eight modules by name
//! alone, so the pass asks eight questions of one rust-analyzer session.
//!
//! The test needs `rust-analyzer` and `cargo` on the path.

use crate::common;

use hylla_ingest::lsp::bodies::{DECLARED_BODY_VERB, LSP_DECLARED_BODY_PROVENANCE};

const PHASE: &str = "lsp.declared_bodies";
const NAME: &str = "bodies-in-flight";
const MODULES: usize = 8;

#[test]
fn the_overlap_count_is_per_session() {
    let line = |session: &str, id: u64, hop: &str| {
        format!(r#"{{"phase":"{PHASE}","session":"{session}","request_id":{id},"hop":"{hop}"}}"#)
    };
    let most = |trace: &[String]| common::most_outstanding_by_session(&trace.join("\n"), PHASE);
    // Two sessions asking one at a time, interleaved: one each.
    let serial = [
        line("a", 1, "send"),
        line("b", 1, "send"),
        line("a", 1, "reply"),
        line("b", 1, "reply"),
    ];
    assert!(
        most(&serial).values().all(|&n| n == 1),
        "{:?}",
        most(&serial)
    );
    // One session with two sent and unanswered.
    let batched = [
        line("a", 1, "send"),
        line("a", 2, "send"),
        line("a", 2, "reply"),
        line("a", 1, "reply"),
    ];
    assert_eq!(most(&batched)["a"], 2);
    // An answer traced before its send never inflates the count.
    let early = [
        line("a", 1, "reply"),
        line("a", 1, "send"),
        line("a", 2, "send"),
        line("a", 2, "reply"),
    ];
    assert_eq!(most(&early)["a"], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn declared_bodies_keep_several_requests_in_flight_per_session() {
    let mut files = Vec::new();
    let mut lib = String::new();
    for n in 0..MODULES {
        lib.push_str(&format!("pub mod m{n};\n"));
        files.push((
            format!("src/m{n}.rs"),
            format!("pub fn value_{n}() -> i32 {{\n    {n}\n}}\n"),
        ));
    }
    files.push(("src/lib.rs".to_owned(), lib));
    let files: Vec<(&str, String)> = files.iter().map(|(p, t)| (p.as_str(), t.clone())).collect();
    let ingest = common::ingest_traced(NAME, &files, common::WINDOW).await;

    let bodies = ingest
        .edges(LSP_DECLARED_BODY_PROVENANCE, DECLARED_BODY_VERB)
        .await;
    assert_eq!(
        bodies.len(),
        MODULES,
        "every `mod` is linked to its file: {bodies:?}"
    );
    ingest.assert_overlap(PHASE);
    ingest.assert_within(PHASE, common::WINDOW);
    ingest
        .assert_same_edges_as_one_at_a_time(NAME, &files, LSP_DECLARED_BODY_PROVENANCE, PHASE)
        .await;
}
