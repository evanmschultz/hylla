//! An import its server cannot resolve is a named gap, never a refusal
//! (DL-567): the ingest publishes and reports the use per file, whatever form
//! the server's "cannot resolve" takes — an empty answer, an answer inside the
//! file, or a JSON-RPC error.

mod support;

use support::*;

/// One file per tree imports `helper` from a package no project file or
/// installed dependency provides, and calls it. Returns every reported use as
/// (path, name, language).
async fn assert_reported_unresolved(
    language: &str,
    files: &[(&str, &str)],
    using: &str,
) -> Vec<(String, String, String)> {
    require_server(language);
    let world = Foundation::with_files(
        files
            .iter()
            .map(|(path, text)| ((*path).to_owned(), text.as_bytes().to_vec()))
            .collect(),
    );
    let report = world.ingest().await.unwrap_or_else(|e| {
        panic!("an import the {language} server cannot resolve refused the ingest: {e:#}")
    });
    let named: Vec<(String, String, String)> = report
        .ingest
        .unresolved_imports
        .iter()
        .map(|u| (u.path.to_string(), u.name.clone(), u.language.clone()))
        .collect();
    assert!(
        named.contains(&(using.to_owned(), "helper".to_owned(), language.to_owned())),
        "the unresolvable use of `helper` in {using} is not reported: {named:?}"
    );
    named
}

/// The positive control: a use the server CAN follow is never reported, so
/// a pass that read every answer as a refusal would fail here.
fn assert_not_reported(report: &[(String, String, String)], path: &str, name: &str) {
    assert!(
        !report.iter().any(|(p, n, _)| p == path && n == name),
        "the resolvable use of `{name}` in {path} was reported unresolved: {report:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unresolvable_go_import_is_reported_not_refused() {
    // gopls answers go-to-definition on a package it cannot find with a
    // JSON-RPC error ("failed to resolve import"), not an empty result.
    let named = assert_reported_unresolved(
        "go",
        &[
            ("go.mod", "module example.com/unresolved\n\ngo 1.22\n"),
            (
                "run/run.go",
                "package run\n\nimport \"thirdparty.example/helper\"\n\nfunc Run() string {\n\treturn helper.Name()\n}\n",
            ),
            (
                "own/own.go",
                "package own\n\nimport \"example.com/unresolved/run\"\n\nfunc Own() string {\n\treturn run.Run()\n}\n",
            ),
        ],
        "run/run.go",
    )
    .await;
    assert_not_reported(&named, "own/own.go", "run");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unresolvable_rust_import_is_reported_not_refused() {
    // The file's first named node is the `use` of a crate no manifest
    // provides. rust-analyzer answers nothing at a `use` path it cannot
    // resolve, so readiness must be judged at a declaration's own name.
    assert_reported_unresolved(
        "rust",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"unresolved\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\npath = \"src/lib.rs\"\n",
            ),
            (
                "src/lib.rs",
                "use missing_crate::helper;\n\npub fn run() -> u32 {\n    helper()\n}\n",
            ),
        ],
        "src/lib.rs",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unresolvable_python_import_is_reported_not_refused() {
    assert_reported_unresolved(
        "python",
        &[(
            "pkg/run.py",
            "from missing_package import helper\n\n\ndef run():\n    return helper()\n",
        )],
        "pkg/run.py",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unresolvable_typescript_import_is_reported_not_refused() {
    assert_reported_unresolved(
        "typescript",
        &[
            (
                "tsconfig.json",
                "{\n  \"compilerOptions\": { \"strict\": true, \"module\": \"esnext\", \"moduleResolution\": \"bundler\" }\n}\n",
            ),
            (
                "run.ts",
                "import { helper } from \"missing-package\";\n\nexport function run(): number {\n  return helper();\n}\n",
            ),
        ],
        "run.ts",
    )
    .await;
}
