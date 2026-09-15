//! SCRATCH-ONLY probe (NI-CORPUS-UPGRADE-PROBE). Opens a populated pre-UUID
//! corpus database through the production open path (`open_local` ->
//! `configure_embedding_dim` -> `Storage::ensure_schema`, the CLI order in
//! `hylla-cli/src/cmd/common.rs`) and checks that legacy logical rows gain a
//! valid UUID without any change to their contents or temporal windows.

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::Path;

use hylla_storage::Storage;
use hylla_storage_libsql::LibsqlStorage;

/// Frozen legacy DDL — byte copy of the four fixture tables as they stand at
/// HEAD `schema.rs` (pre-UUID). Frozen here so a later migration that adds
/// UUID columns to fresh databases cannot turn this fixture non-legacy.
const LEGACY_DDL: &str = r#"
CREATE TABLE artifacts (
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    display_name TEXT NOT NULL,
    latest_version INTEGER NOT NULL,
    PRIMARY KEY (artifact_id, branch)
);
CREATE TABLE nodes (
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    node_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    file_path TEXT,
    locator_json TEXT,
    version_start INTEGER NOT NULL,
    version_end INTEGER,
    enrichment_json TEXT,
    enrichment_status TEXT,
    review_due INTEGER,
    review_pass INTEGER,
    content TEXT,
    veracity REAL,
    embedding_rejected INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, version_start)
);
CREATE TABLE edges (
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    from_id TEXT NOT NULL,
    to_id TEXT NOT NULL,
    edge_family TEXT NOT NULL,
    relation_kind TEXT NOT NULL DEFAULT '',
    algo_provenance TEXT NOT NULL,
    confidence REAL NOT NULL,
    confidence_tier TEXT NOT NULL,
    veracity REAL,
    version_start INTEGER NOT NULL,
    version_end INTEGER,
    PRIMARY KEY (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind, version_start)
);
CREATE TABLE external_facts (
    rowid INTEGER PRIMARY KEY,
    doi TEXT NOT NULL,
    fact_kind TEXT NOT NULL,
    source TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    retrieved_at INTEGER NOT NULL
);
INSERT INTO artifacts VALUES ('art-a', 'main', 'Artifact A', 2);
INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, file_path, version_start, version_end, content)
    VALUES ('artifact', 'art-a', 'main', 'n1', 'function', 'alpha', 'src/a.rs', 1000000, 2000000, 'fn alpha() { 1 }');
INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, file_path, version_start, version_end, content)
    VALUES ('artifact', 'art-a', 'main', 'n1', 'function', 'alpha', 'src/a.rs', 2000000, NULL, 'fn alpha() { 2 }');
INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, file_path, version_start, version_end, content)
    VALUES ('artifact', 'art-a', 'main', 'n2', 'function', 'beta', 'src/b.rs', 1000000, NULL, 'fn beta() {}');
INSERT INTO edges (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind, algo_provenance, confidence, confidence_tier, version_start, version_end)
    VALUES ('artifact', 'art-a', 'main', 'n1', 'n2', 'calls', '', 'ast', 1.0, 'extracted', 1000000, 2000000);
INSERT INTO edges (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind, algo_provenance, confidence, confidence_tier, version_start, version_end)
    VALUES ('artifact', 'art-a', 'main', 'n1', 'n2', 'calls', '', 'ast', 0.5, 'inferred', 2000000, NULL);
INSERT INTO external_facts VALUES (7, '10.1000/xyz', 'crossref', 'crossref.org', '{"title":"t"}', 1700000000);
"#;

/// `(table, row key expression, logical content expression)`. Content is every
/// fixture-bearing column rendered with `quote()` so type and NULL survive.
const TABLES: &[(&str, &str, &str)] = &[
    (
        "artifacts",
        "artifact_id||'/'||branch",
        "quote(artifact_id)||'|'||quote(branch)||'|'||quote(display_name)||'|'||quote(latest_version)",
    ),
    (
        "nodes",
        "node_id||'@'||version_start",
        "quote(scope_kind)||'|'||quote(artifact_id)||'|'||quote(branch)||'|'||quote(node_id)||'|'||quote(kind)||'|'||quote(name)||'|'||quote(file_path)||'|'||quote(content)||'|'||quote(version_start)||'|'||quote(version_end)",
    ),
    (
        "edges",
        "from_id||'>'||to_id||'@'||version_start",
        "quote(from_id)||'|'||quote(to_id)||'|'||quote(edge_family)||'|'||quote(relation_kind)||'|'||quote(confidence)||'|'||quote(confidence_tier)||'|'||quote(version_start)||'|'||quote(version_end)",
    ),
    (
        "external_facts",
        "'fact'||rowid",
        "quote(rowid)||'|'||quote(doi)||'|'||quote(fact_kind)||'|'||quote(source)||'|'||quote(payload_json)||'|'||quote(retrieved_at)",
    ),
];

/// Expected logical rows, literal — never derived from a read.
fn fixture() -> BTreeMap<String, String> {
    [
        ("artifacts:art-a/main", "'art-a'|'main'|'Artifact A'|2"),
        ("nodes:n1@1000000", "'artifact'|'art-a'|'main'|'n1'|'function'|'alpha'|'src/a.rs'|'fn alpha() { 1 }'|1000000|2000000"),
        ("nodes:n1@2000000", "'artifact'|'art-a'|'main'|'n1'|'function'|'alpha'|'src/a.rs'|'fn alpha() { 2 }'|2000000|NULL"),
        ("nodes:n2@1000000", "'artifact'|'art-a'|'main'|'n2'|'function'|'beta'|'src/b.rs'|'fn beta() {}'|1000000|NULL"),
        ("edges:n1>n2@1000000", "'n1'|'n2'|'calls'|''|1.0|'extracted'|1000000|2000000"),
        ("edges:n1>n2@2000000", "'n1'|'n2'|'calls'|''|0.5|'inferred'|2000000|NULL"),
        ("external_facts:fact7", "7|'10.1000/xyz'|'crossref'|'crossref.org'|'{\"title\":\"t\"}'|1700000000"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect()
}

async fn raw(path: &Path) -> libsql::Connection {
    libsql::Builder::new_local(path)
        .build()
        .await
        .expect("raw libsql handle")
        .connect()
        .expect("raw connection")
}

async fn has_uuid_column(conn: &libsql::Connection, table: &str) -> bool {
    let mut rows = conn
        .query(&format!("SELECT name FROM pragma_table_info('{table}')"), ())
        .await
        .expect("table_info");
    while let Some(row) = rows.next().await.expect("table_info row") {
        if row.get::<String>(0).expect("column name") == "uuid" {
            return true;
        }
    }
    false
}

/// Logical rows plus each row's `uuid` cell (`None` when the column is absent
/// or NULL).
async fn snapshot(path: &Path) -> (BTreeMap<String, String>, BTreeMap<String, Option<String>>) {
    let conn = raw(path).await;
    let mut content = BTreeMap::new();
    let mut uuids = BTreeMap::new();
    for (table, key, body) in TABLES {
        let uuid_expr = if has_uuid_column(&conn, table).await {
            "uuid"
        } else {
            "NULL"
        };
        let mut rows = conn
            .query(
                &format!("SELECT {key}, {body}, {uuid_expr} FROM {table} ORDER BY 1"),
                (),
            )
            .await
            .expect("snapshot query");
        while let Some(row) = rows.next().await.expect("snapshot row") {
            let k = format!("{table}:{}", row.get::<String>(0).expect("key"));
            content.insert(k.clone(), row.get::<String>(1).expect("content"));
            uuids.insert(k, row.get::<Option<String>>(2).expect("uuid cell"));
        }
    }
    (content, uuids)
}

/// Canonical 8-4-4-4-12 lowercase-or-uppercase hex, RFC 9562 version 1..=8,
/// variant 10xx, not nil.
fn is_valid_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 36 {
        return false;
    }
    for (i, c) in b.iter().enumerate() {
        let dash = matches!(i, 8 | 13 | 18 | 23);
        if dash != (*c == b'-') || (!dash && !c.is_ascii_hexdigit()) {
            return false;
        }
    }
    let version = (b[14] as char).to_digit(16).unwrap_or(0);
    let variant = (b[19] as char).to_digit(16).unwrap_or(0);
    (1..=8).contains(&version) && (8..=11).contains(&variant)
}

/// The production corpus open path, in CLI order.
async fn production_open(path: &Path) {
    let storage = LibsqlStorage::open_local(path).await.expect("open_local");
    storage
        .configure_embedding_dim(NonZeroU32::new(8).expect("dim"))
        .expect("configure dim");
    Storage::ensure_schema(&storage)
        .await
        .expect("Storage::ensure_schema on legacy corpus");
}

#[tokio::test]
async fn legacy_corpus_uuid_upgrade() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("legacy.db");

    // Build the populated legacy corpus.
    raw(&path)
        .await
        .execute_batch(LEGACY_DDL)
        .await
        .expect("legacy fixture");
    let (before, before_uuids) = snapshot(&path).await;
    assert_eq!(before, fixture(), "legacy fixture did not write as declared");
    assert!(
        before_uuids.values().all(Option::is_none),
        "fixture is not pre-UUID: {before_uuids:?}"
    );

    // Reopen #1: upgrade.
    production_open(&path).await;
    let (after1, uuids1) = snapshot(&path).await;
    pretty_assertions::assert_eq!(
        after1,
        fixture(),
        "reopen #1 changed legacy content/window values"
    );
    for (row, uuid) in &uuids1 {
        assert!(
            uuid.as_deref().is_some_and(is_valid_uuid),
            "reopen #1: legacy row {row} lacks a valid UUID: {uuid:?}"
        );
    }

    // Reopen #2: backfill must be stable, not reminted.
    production_open(&path).await;
    let (after2, uuids2) = snapshot(&path).await;
    pretty_assertions::assert_eq!(
        after2,
        fixture(),
        "reopen #2 changed legacy content/window values"
    );
    assert_eq!(uuids2, uuids1, "reopen #2 reminted legacy row UUIDs");
    let distinct: std::collections::BTreeSet<_> = uuids2.values().collect();
    assert_eq!(distinct.len(), uuids2.len(), "legacy row UUIDs not unique");
}
