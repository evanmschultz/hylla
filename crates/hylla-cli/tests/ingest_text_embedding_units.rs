//! `hylla ingest --mode embeddings` over plain text embeds exactly the units the
//! per-language declaration in settings.db names: the shipped `text` rules make
//! `line` graph-only, so the file node alone carries a content vector — resolved
//! from its whole-file region, because the bytes themselves are stored once, in
//! the line pieces (DL-348 item 7) — and a user who redeclares `line` as a unit
//! gets line vectors on the next ingest.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use hylla_model::UnitClass;
use hylla_settings::SettingsDb;

const TEXT: &str =
    "first line of notes\nsecond line, longer than the first\n\nthird after a blank\n";

fn ingest(data_dir: &Path, repo: &Path, embed_base_url: &str, artifact: &str) {
    let dim = hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM.to_string();
    let cap = hylla_test_support::fixtures::FIXTURE_MAX_INPUT_TOKENS.to_string();
    let out = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .current_dir(repo)
        .env("HOME", data_dir.with_file_name("home"))
        .env("HYLLA_DATA_DIR", data_dir)
        .env(
            "HYLLA_MODELS__EMBED_CONTENT__MODEL",
            "fixture/text-embedding-fixture",
        )
        .env("HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM", &dim)
        .env("HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS", &cap)
        .env("HYLLA_MODELS__EMBED_CONTENT__MARGIN", "0")
        .env("HYLLA_MODELS__EMBED_CONTENT__TOKENIZER", "cl100k_base")
        .env("HYLLA_MODELS__EMBED_CONTENT__FALLBACK_POLICY", "reject")
        .env("HYLLA_PROVIDERS__FIXTURE__BASE_URL", embed_base_url)
        .env("HYLLA_PROVIDERS__FIXTURE__AUTH_MODE", "none")
        .env("HYLLA_PROVIDERS__FIXTURE__TIMEOUT_MS", "30000")
        .env("HYLLA_PROVIDERS__FIXTURE__CONNECT_TIMEOUT_MS", "5000")
        .args([
            "--json",
            "ingest",
            "repo",
            repo.to_str().expect("utf8 repo"),
            "--mode",
            "embeddings",
            "--artifact-id",
            artifact,
            "--branch",
            "main",
            "--type",
            "docs",
            "--prompt-profile",
            "default",
        ])
        .output()
        .expect("spawn hylla");
    assert!(
        out.status.success(),
        "`hylla ingest` failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

async fn corpus(data_dir: &Path) -> libsql::Connection {
    let path = data_dir.join("hylla.db");
    assert!(
        path.is_file(),
        "ingest wrote no corpus at {}",
        path.display()
    );
    libsql::Builder::new_local(path)
        .build()
        .await
        .expect("open corpus")
        .connect()
        .expect("connect corpus")
}

/// Open nodes of `artifact` per kind, counted by `node_id`.
async fn node_kinds(conn: &libsql::Connection, artifact: &str) -> BTreeMap<String, i64> {
    let mut rows = conn
        .query(
            "SELECT kind, count(node_id) FROM nodes \
             WHERE artifact_id = ?1 AND version_end IS NULL GROUP BY kind",
            [artifact],
        )
        .await
        .expect("node kinds");
    let mut out = BTreeMap::new();
    while let Some(row) = rows.next().await.expect("row") {
        out.insert(
            row.get::<String>(0).expect("kind"),
            row.get::<i64>(1).expect("n"),
        );
    }
    out
}

/// Open content vectors of `artifact` per node kind, counted by `node_id`
/// (never `count(*)`: the vector index misplans it).
async fn embedded_kinds(conn: &libsql::Connection, artifact: &str) -> BTreeMap<String, i64> {
    let mut rows = conn
        .query(
            "SELECT n.kind, count(e.node_id) FROM node_embeddings e \
             JOIN nodes n ON n.scope_kind = e.scope_kind AND n.artifact_id = e.artifact_id \
               AND n.branch = e.branch AND n.node_id = e.node_id AND n.version_end IS NULL \
             WHERE e.artifact_id = ?1 AND e.version_end IS NULL AND e.facet = 'content' \
             GROUP BY n.kind",
            [artifact],
        )
        .await
        .expect("embedded kinds");
    let mut out = BTreeMap::new();
    while let Some(row) = rows.next().await.expect("row") {
        out.insert(
            row.get::<String>(0).expect("kind"),
            row.get::<i64>(1).expect("n"),
        );
    }
    out
}

/// The stored content of every open node of `artifact`, in offset order:
/// `None` for a node whose bytes live in its pieces (DL-348 item 7).
async fn stored_contents(
    conn: &libsql::Connection,
    artifact: &str,
) -> Vec<(String, Option<String>)> {
    let mut rows = conn
        .query(
            "SELECT kind, content FROM nodes WHERE artifact_id = ?1 AND version_end IS NULL \
             ORDER BY json_extract(locator_json, '$.start_byte')",
            [artifact],
        )
        .await
        .expect("stored contents");
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.expect("row") {
        out.push((
            row.get::<String>(0).expect("kind"),
            row.get::<Option<String>>(1).expect("content"),
        ));
    }
    out
}

fn text_repo(root: &Path) -> std::path::PathBuf {
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    std::fs::write(repo.join("notes.txt"), TEXT).expect("write text");
    repo
}

fn echo_server() -> String {
    format!(
        "{}/v1",
        hylla_test_support::fixture_server::spawn_echo_embeddings_server(
            hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM
        )
    )
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "plain-text route awaits developer ruling: every Lang::Text file refuses today; flipping it also needs a type covering `text`"]
async fn text_lines_are_graph_only_and_the_file_carries_every_byte() {
    let root = tempfile::tempdir().expect("tempdir");
    let data_dir = root.path().join("state");
    let repo = text_repo(root.path());
    let artifact = "github.com/hylla-io/text-units";
    ingest(&data_dir, &repo, &echo_server(), artifact);
    let conn = corpus(&data_dir).await;

    let nodes = node_kinds(&conn, artifact).await;
    assert!(
        nodes.get("code.line").is_some_and(|n| *n > 0),
        "precondition: the text route built no `code.line` nodes; kinds = {nodes:?}"
    );
    let embedded = embedded_kinds(&conn, artifact).await;
    assert_eq!(
        embedded,
        BTreeMap::from([("file.Source".to_owned(), 1)]),
        "the declared text rules make `line` graph-only: only the file node may hold a \
         content vector"
    );
    // Every byte is stored once: the holder keeps none of them and its pieces —
    // the lines plus the separators between them — read in offset order are the
    // file (DL-348 item 7). The vector above is the holder's, resolved from its
    // whole-file region.
    let stored = stored_contents(&conn, artifact).await;
    let holder: Vec<&Option<String>> = stored
        .iter()
        .filter(|(kind, _)| kind == "file.Source")
        .map(|(_, content)| content)
        .collect();
    assert_eq!(
        holder,
        vec![&None],
        "the text holder keeps a second copy of its lines' bytes; stored = {stored:?}"
    );
    let rebuilt: String = stored
        .iter()
        .filter_map(|(_, content)| content.as_deref())
        .collect();
    assert_eq!(
        rebuilt, TEXT,
        "the pieces do not rebuild the file; stored = {stored:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "plain-text route awaits developer ruling: every Lang::Text file refuses today; flipping it also needs a type covering `text`"]
async fn redeclaring_line_as_a_unit_embeds_lines() {
    let root = tempfile::tempdir().expect("tempdir");
    let data_dir = root.path().join("state");
    let repo = text_repo(root.path());
    let server = echo_server();
    ingest(
        &data_dir,
        &repo,
        &server,
        "github.com/hylla-io/text-units-seed",
    );

    let settings = camino::Utf8PathBuf::from_path_buf(data_dir.join("settings.db"))
        .expect("utf8 settings path");
    let db = SettingsDb::open(&settings).await.expect("open settings.db");
    db.unit_rule_set("text", "line", UnitClass::Unit)
        .await
        .expect("redeclare line");
    drop(db);

    let artifact = "github.com/hylla-io/text-units-redeclared";
    ingest(&data_dir, &repo, &server, artifact);
    let conn = corpus(&data_dir).await;
    // A blank line has no text to embed whatever its class.
    let mut rows = conn
        .query(
            "SELECT count(node_id) FROM nodes WHERE artifact_id = ?1 AND kind = 'code.line' \
             AND version_end IS NULL AND trim(content) != ''",
            [artifact],
        )
        .await
        .expect("non-blank lines");
    let lines: i64 = rows
        .next()
        .await
        .expect("row")
        .expect("one row")
        .get(0)
        .expect("count");
    let embedded = embedded_kinds(&conn, artifact).await;
    assert!(
        lines > 0 && embedded.get("code.line") == Some(&lines),
        "with `line` declared a unit every non-blank line node holds a content vector; \
         lines = {lines}, embedded = {embedded:?}"
    );
}
