//! Pairing checks group sites by their enclosing FUNCTION: a statement node
//! (a `let` binding) is graph-only structure, never a pairing scope, so an
//! acquisition bound by a `let` pairs with a release elsewhere in the same
//! function (DL-348 items 2 and 6).

mod support;

use hylla_checks::{GraphCheck, ResourceLeakCheck};
use hylla_model::Node;
use support::*;

/// `File::open` sits inside the `let file` statement; `drop(file)` sits
/// directly in the function body.
const PAIRED_IN_ONE_FUNCTION: &str = r#"use std::fs::File;

pub fn config_len(path: &str) -> u64 {
    let file = File::open(path).expect("config exists");
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    drop(file);
    len
}
"#;

const IO_FILE: &str = "rust/src/io.rs";

fn in_io(n: &Node) -> bool {
    file_of(n).is_some_and(|f| f.ends_with(IO_FILE))
}

#[tokio::test(flavor = "multi_thread")]
async fn pairing_not_false_positive_across_statement_node() {
    let mut files = fixture_files();
    files.insert(
        IO_FILE.to_owned(),
        PAIRED_IN_ONE_FUNCTION.as_bytes().to_vec(),
    );
    let lib = files
        .get_mut("rust/src/lib.rs")
        .expect("setup: fixture has lib.rs");
    let mut with_mod = b"mod io;\n".to_vec();
    with_mod.extend_from_slice(lib);
    *lib = with_mod;
    let world = Foundation::with_files(files);
    world.ingest_ok().await;

    let nodes = world.nodes().await;
    let kinds: Vec<&str> = nodes
        .iter()
        .filter(|n| in_io(n))
        .map(|n| n.core.kind.as_str())
        .collect();
    assert!(
        kinds.contains(&"code.ResourceAcquisition") && kinds.contains(&"code.ResourceRelease"),
        "precondition: ingest records both the `File::open` acquisition and the `drop` release \
         in {IO_FILE}; kinds there = {kinds:?}"
    );

    let findings = ResourceLeakCheck::declared(world.pairing_units().await)
        .run(&world.storage().await, &artifact())
        .await
        .expect("setup: resource-leak check runs");
    let false_positives: Vec<&Vec<String>> = findings
        .iter()
        .filter(|f| {
            f.source_location
                .as_ref()
                .is_some_and(|l| l.file_path.as_str().ends_with(IO_FILE))
        })
        .map(|f| &f.reasons)
        .collect();
    assert!(
        false_positives.is_empty(),
        "`config_len` opens and drops its file in one function, yet the pairing check flagged \
         it: it grouped by the enclosing statement node instead of the enclosing function; \
         reasons = {false_positives:#?}"
    );
}
