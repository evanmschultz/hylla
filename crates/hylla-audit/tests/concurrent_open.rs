//! Many handles opening and migrating ONE fresh audit.db at once all succeed
//! and leave it at the current schema: each process running `hylla serve`
//! opens audit.db itself, and a rival's migration must be waited on, never
//! refused and never replayed over a newer schema.

use camino::Utf8PathBuf;
use hylla_audit::AuditDb;

const OPENERS: usize = 16;

fn scalar(conn: &rusqlite::Connection, sql: &str) -> i64 {
    conn.query_row(sql, (), |row| row.get(0))
        .expect("one integer row")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn concurrent_opens_of_one_fresh_file_all_succeed_at_the_current_schema() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8");
    let openers: Vec<_> = (0..OPENERS)
        .map(|_| {
            let path = path.clone();
            tokio::spawn(async move {
                AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
                    .await
                    .map(|_| ())
            })
        })
        .collect();
    let mut failures = Vec::new();
    for opener in openers {
        if let Err(e) = opener.await.expect("task") {
            failures.push(e.to_string());
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");

    let conn = rusqlite::Connection::open(path.as_std_path()).expect("reopen");
    assert_eq!(
        scalar(&conn, "PRAGMA user_version"),
        hylla_audit::SCHEMA_VERSION
    );
    let with_uuid = scalar(
        &conn,
        "SELECT count(*) FROM sqlite_master m, pragma_table_info(m.name) p \
         WHERE m.type = 'table' AND p.name = 'uuid'",
    );
    assert_eq!(with_uuid, 6, "every table carries a uuid column");
}
