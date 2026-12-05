//! rust-analyzer answers an ask inside a big macro call only once it has
//! expanded the call, and each document message it reads while it expands
//! (`didOpen`, `didChange`, `didClose`) makes it start the expansion over.
//! Under a stream of opens such an ask never ends, so the imports pass opens
//! every document it asks about before its first ask goes out.
//!
//! The scripted server stands in for rust-analyzer here: it holds the reply
//! to the first ask inside the call until it has read two more requests with
//! no document message between, and logs each start over.

use crate::common;

use camino::Utf8PathBuf;
use hylla_ingest::lsp::imports::LSP_IMPORTS_PROVENANCE;
use hylla_ingest::testing;
use tempfile::TempDir;

/// The line of `src/b.rs` holding the macro call.
const CALL_LINE: u64 = 4;

/// The files besides `src/b.rs` that use a function of `src/a.rs`: with
/// `src/b.rs` they fill every probe of the readiness gate.
const PROBED: [&str; 7] = [
    "src/d0.rs",
    "src/d1.rs",
    "src/d2.rs",
    "src/d3.rs",
    "src/d4.rs",
    "src/d5.rs",
    "src/d6.rs",
];

/// Three functions used inside one macro call in `src/b.rs`, one used before
/// it (every pass's gate probes at the first use, so no probe asks inside the
/// call), and a use of the standard library in `src/c.rs`, a file no pass
/// before imports opens: it declares no function, and the gate's probes are
/// all taken by uses that reach a project file (`src/d*.rs`). Its use is
/// asked beside the first ask inside the call.
fn fixture() -> Vec<(&'static str, String)> {
    let functions: String = (0..7)
        .map(|n| format!("pub fn t{n}() -> i32 {{\n    {n}\n}}\n"))
        .collect();
    let probed = PROBED.iter().enumerate().map(|(n, path)| {
        (
            *path,
            format!("use crate::a::t3;\n\npub static D{n}: fn() -> i32 = t3;\n"),
        )
    });
    let modules: String = ["src/a.rs", "src/b.rs", "src/c.rs"]
        .iter()
        .chain(&PROBED)
        .map(|path| format!("pub mod {};\n", &path[4..path.len() - 3]))
        .collect();
    let mut files = vec![
        ("src/lib.rs", modules),
        ("src/a.rs", functions),
        (
            "src/b.rs",
            "use crate::a::{t0, t1, t2, t6};\n\npub fn handlers() -> Vec<fn() -> i32> {\n    \
             let _ = t6;\n    vec![t0, t1, t2]\n}\n"
                .to_owned(),
        ),
        (
            "src/c.rs",
            "use std::mem::take;\n\npub static TAKE: fn(&mut Vec<i32>) -> Vec<i32> = take;\n"
                .to_owned(),
        ),
    ];
    files.extend(probed);
    files
}

/// The pass completes, every use reaches its function, and no document
/// message reaches the server while the first ask inside the call is out.
#[tokio::test(flavor = "multi_thread")]
async fn no_document_message_reaches_the_server_while_a_macro_call_expands() {
    let files = fixture();
    let dir = TempDir::new().expect("log dir");
    let log = Utf8PathBuf::from_path_buf(dir.path().join("requests.jsonl")).expect("UTF-8");
    let servers = testing::scripted_server_as(
        "rust",
        &[
            &testing::resolves(&[]),
            &testing::expand("textDocument/definition", "vec![t", 2),
            &testing::request_log(&log),
        ],
    );
    let ingest = common::ingest_traced("macro-expands", &files, &servers, common::WINDOW).await;

    let read = std::fs::read_to_string(&log).expect("the server's log");
    let entries: Vec<serde_json::Value> = read
        .lines()
        .map(|line| serde_json::from_str(line).expect("one JSON line"))
        .collect();
    let asked = entries
        .iter()
        .position(|entry| {
            entry["method"] == "textDocument/definition"
                && entry["uri"]
                    .as_str()
                    .is_some_and(|uri| uri.ends_with("/src/b.rs"))
                && entry["position"]["line"] == CALL_LINE
        })
        .unwrap_or_else(|| panic!("no ask inside the call: {read}"));
    let released = entries
        .iter()
        .position(|entry| entry.get("released").is_some())
        .unwrap_or_else(|| panic!("the ask inside the call was never held: {read}"));
    let changed = |entry: &serde_json::Value| {
        entry.get("restarted").is_some()
            || [
                "textDocument/didOpen",
                "textDocument/didChange",
                "textDocument/didClose",
            ]
            .iter()
            .any(|method| entry["method"] == *method)
    };
    assert!(
        asked < released && !entries[asked..released].iter().any(changed),
        "a document message reached the server while the ask inside the call was out: {read}"
    );
    assert!(
        !entries.iter().any(|entry| entry.get("restarted").is_some()),
        "the expansion started over: {read}"
    );
    let imports = ingest.edges(LSP_IMPORTS_PROVENANCE, "imports").await;
    for (from, to) in [
        ("handlers", "t0"),
        ("handlers", "t1"),
        ("handlers", "t2"),
        ("src/b.rs", "src/a.rs"),
        (PROBED[6], "src/a.rs"),
    ] {
        assert!(
            imports.contains(&(from.to_owned(), to.to_owned())),
            "{from} imports {to}: {imports:?}"
        );
    }
    let serial = testing::scripted_server_as("rust", &[&testing::resolves(&[])]);
    ingest
        .assert_same_edges_as_one_at_a_time(
            "macro-expands",
            &files,
            &serial,
            LSP_IMPORTS_PROVENANCE,
            "lsp.imports",
        )
        .await;
}
