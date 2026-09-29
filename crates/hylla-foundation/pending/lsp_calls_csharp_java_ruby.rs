// UNCOMPILED DRAFT — not a test target, and deliberately so.
//
// WHY it sits outside `tests/`: Cargo builds only `tests/*.rs` and
// `tests/*/main.rs`, so nothing here compiles, runs, or reaches the foundation
// ratchet, whose `KNOWN_RED.txt` only shrinks.
//
// BLOCKED on bage: its outline names a Java method by the FIRST identifier
// child, so `public static String report(int side)` is a method named `String`.
// Every call-hierarchy query is then prepared at the return type, and the
// readiness probe asks jdtls for the definition of `java.lang.String`, which it
// answers empty for as long as the deadline runs. The fix belongs in bage's
// `decl_name` (DL-307), not here.
//
// To land it once a bage release names the method `report`: move the function
// below into `tests/lsp.rs` beside `calls_edge_cross_file_csharp`, add jdtls to
// `.github/actions/language-servers/action.yml` and the `test` job's tools in
// `xtask/src/ci_job.rs`, and watch it fail on the old bage first.
//
// jdtls pins, verified: 1.61.0 (tag 2026-09-02), EPL-2.0,
// https://download.eclipse.org/jdtls/milestones/1.61.0/jdt-language-server-1.61.0-202609031315.tar.gz
// sha256 338e7e73d61836651ba2453919a0d34fa763eb4e7c03342092309bffb8934c64.
// It needs a Java 21+ runtime: Temurin 25.0.4.1+1 (the newest LTS, and the
// newest Java jdtls 1.61.0 lists), linux x64 tarball sha256
// dbb698396d478e7fa2b1e50f4103324b2a99b90569ee27c33f2261f9215cf41e.
//
// Also owed before Java ships: jdtls's launcher keeps its workspace data in
// `~/Library/Caches/jdtls/jdtls-<sha1 of the cwd's name>` (`~/.cache` on Linux),
// outside the ingest's workspace and never removed, and every server inherits
// Hylla's own cwd, so concurrent ingests from one directory share that dir.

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
