// UNCOMPILED DRAFT — not a test target, and deliberately so.
//
// WHY it sits outside `tests/`: Cargo builds only `tests/*.rs` and
// `tests/*/main.rs`, so nothing here compiles, runs, or reaches the
// foundation ratchet. These three cases need `csharp-ls` (with a .NET SDK),
// `jdtls` and `ruby-lsp`, which neither this host nor hosted CI installs. In
// `tests/lsp.rs` each would fail its `require_server` precondition, and
// `KNOWN_RED.txt` only shrinks, so every push would read them as regressions.
// A feature gate would not hide them: `cargo xtask foundation` runs with
// `--all-features`.
//
// PENDING the developer's ruling (open question B15): whether those servers
// are installed here and in CI. Until then these cases are unproven — none has
// ever run, and `ruby-lsp` may not answer call hierarchy at all.
//
// To land them: move the three functions below into `tests/lsp.rs`, beside
// `calls_edge_cross_file_c`, which holds `assert_cross_file_call_alone`. The
// fixtures they read are already committed under `fixtures/lsp-edges/`.

#[tokio::test(flavor = "multi_thread")]
async fn calls_edge_cross_file_csharp() {
    assert_cross_file_call_alone(
        "csharp",
        &["*.csproj"],
        "code.method_declaration",
        ("Report.cs", "Describe"),
        ("Geometry.cs", "SquareArea"),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_edge_cross_file_java() {
    assert_cross_file_call_alone(
        "java",
        &[],
        "code.method_declaration",
        ("app/Report.java", "report"),
        ("geo/Geometry.java", "squareArea"),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_edge_cross_file_ruby() {
    assert_cross_file_call_alone(
        "ruby",
        &[],
        "code.singleton_method",
        ("lib/report.rb", "report"),
        ("lib/geometry.rb", "square_area"),
    )
    .await;
}
