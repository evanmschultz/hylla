//! Hylla does not validate `tsconfig.json`, and nothing surfaces when it is
//! malformed.
//!
//! The language server owns that file. Hylla reads it nowhere, calls no
//! diagnostics API, and therefore cannot relay the server's complaint — so an
//! ingest over a tree whose `tsconfig.json` does not parse SUCCEEDS and says
//! nothing about it. Locked here because it is documented on the ingest
//! surfaces as a stated limitation: a future path that starts surfacing the
//! complaint makes that documentation false, and this test is what says so.

use crate::support;

use support::*;

/// `tsc` rejects this file: unterminated array, bare identifier value, missing
/// comma. The positive control on the fixture is `tsc --noEmit -p .`.
const MALFORMED_TSCONFIG: &str = r#"{
  "compilerOptions": {
    "target": "ES2022"
    "moduleResolution": nonsense,,,
  },
  "include": [ "src/**/*"
"#;

fn typescript_tree() -> Files {
    let mut files = Files::new();
    files.insert(
        "tsconfig.json".to_owned(),
        MALFORMED_TSCONFIG.as_bytes().to_vec(),
    );
    files.insert(
        "src/geometry.ts".to_owned(),
        b"export function area(width: number, height: number): number {\n  return width * height;\n}\n".to_vec(),
    );
    files.insert(
        "src/report.ts".to_owned(),
        b"import { area } from \"./geometry\";\n\nexport function describe(w: number, h: number): string {\n  return `${area(w, h)}`;\n}\n".to_vec(),
    );
    files
}

#[tokio::test(flavor = "multi_thread")]
async fn malformed_tsconfig_neither_fails_the_ingest_nor_reaches_the_caller() {
    require_server("typescript");
    let world = Foundation::with_files(typescript_tree());
    let result = world.ingest().await;

    let rendered = match &result {
        Ok(report) => format!(
            "ok: files_ingested={} nodes_written={} edges_written={} unserved={:?}",
            report.ingest.files_ingested,
            report.ingest.nodes_written,
            report.ingest.edges_written,
            report.ingest.unserved_languages,
        ),
        Err(error) => format!("err: {error:#}"),
    };
    println!("PROBE ingest outcome: {rendered}");

    assert!(
        result.is_ok(),
        "a malformed tsconfig.json must not fail the ingest: {rendered}"
    );
    assert!(
        !rendered.to_ascii_lowercase().contains("tsconfig"),
        "nothing the caller receives names tsconfig.json: {rendered}"
    );
}

/// Control on the test above: without it, "no complaint surfaced" is equally
/// explained by a server that never ran over this tree.
#[tokio::test(flavor = "multi_thread")]
async fn control_the_same_tree_runs_a_typescript_server() {
    let world = Foundation::with_files(typescript_tree());
    world
        .declare_server("typescript", "hylla-foundation-absent-language-server", &[])
        .await;
    let result = world.ingest().await;
    let rendered = match &result {
        Ok(report) => format!("ok: nodes_written={}", report.ingest.nodes_written),
        Err(error) => format!("err: {error:#}"),
    };
    println!("CONTROL absent-server outcome: {rendered}");
    assert!(
        result.is_err(),
        "the typescript server is on this tree's ingest path: {rendered}"
    );
}
