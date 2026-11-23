//! Every node row, edge row and embedding row carries three pairs of integer
//! columns: version, git and snapshot. Each start and end is NOT NULL, and an
//! open end is the largest 64-bit integer, so a search by `>=`, `<=` and `=`
//! works on the row alone.
//!
//! Reads the columns of a fresh on-disk store through a second connection.

use std::num::NonZeroU32;

use hylla_storage_sqlite::SqliteStorage;

/// The tables whose rows carry the pairs.
const TABLES: [&str; 3] = ["nodes", "edges", "node_embeddings"];

/// Each pair's start and end column.
const PAIRS: [(&str, &str); 3] = [
    ("version_start", "version_end"),
    ("git_start", "git_end"),
    ("snapshot_start", "snapshot_end"),
];

/// One column as `pragma_table_info` gives it.
#[derive(Debug)]
struct Column {
    name: String,
    declared_type: String,
    not_null: bool,
    default: Option<String>,
}

fn columns(conn: &rusqlite::Connection, table: &str) -> Vec<Column> {
    let mut stmt = conn
        .prepare(&format!(
            "SELECT name, type, \"notnull\", dflt_value FROM pragma_table_info('{table}')"
        ))
        .expect("table_info query");
    stmt.query_map((), |row| {
        Ok(Column {
            name: row.get(0)?,
            declared_type: row.get(1)?,
            not_null: row.get::<_, i64>(2)? != 0,
            default: row.get(3)?,
        })
    })
    .expect("table_info rows")
    .collect::<Result<Vec<_>, _>>()
    .expect("table_info row")
}

/// The pairs are core, not a rare edge: the first commit of the fresh build
/// turns this test on.
#[tokio::test]
#[ignore = "turn back on and fix once the feature is built; card skip-three-pairs-schema-test-turned-off-until-piece-5-2026-11-18"]
async fn every_row_table_carries_three_not_null_pairs_with_an_open_end_default() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("three-pairs.db");
    let storage = SqliteStorage::open_local(&path).await.expect("open_local");
    storage
        .configure_embedding_dim(NonZeroU32::new(8).expect("dim"))
        .expect("configure dim");
    storage.ensure_schema().await.expect("ensure_schema");

    let conn = rusqlite::Connection::open(&path).expect("second connection");
    let open_end = i64::MAX.to_string();
    let mut faults: Vec<String> = Vec::new();
    for table in TABLES {
        let found = columns(&conn, table);
        assert!(!found.is_empty(), "{table} exists in a fresh store");
        for (start, end) in PAIRS {
            for (name, is_end) in [(start, false), (end, true)] {
                let Some(column) = found.iter().find(|c| c.name == name) else {
                    faults.push(format!("{table}.{name} is missing"));
                    continue;
                };
                if !column.declared_type.eq_ignore_ascii_case("INTEGER") {
                    faults.push(format!(
                        "{table}.{name} is {}, not INTEGER",
                        column.declared_type
                    ));
                }
                if !column.not_null {
                    faults.push(format!("{table}.{name} may be NULL"));
                }
                if is_end && column.default.as_deref() != Some(open_end.as_str()) {
                    faults.push(format!(
                        "{table}.{name} defaults to {:?}, not the open end {open_end}",
                        column.default
                    ));
                }
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}
