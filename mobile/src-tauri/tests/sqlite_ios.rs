//! Stock SQLite as the phone links it: a file database, FTS5 `MATCH` and a registered scalar
//! function, on the bundled library rather than the one iOS ships. The same binary runs on the
//! host and, cross-built for `aarch64-apple-ios-sim`, inside a simulator through
//! `xcrun simctl spawn <udid> <test binary>`; it prints what it measured so a simulator run is
//! read from its output, not inferred from exit status alone.

use std::path::PathBuf;

use rusqlite::functions::FunctionFlags;
use rusqlite::Connection;

/// A fresh database path under the process temp dir; a leftover from an earlier run would make
/// the persistence check below pass on stale rows.
fn fresh_db() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hylla-sqlite-ios-{}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clear a stale probe dir");
    }
    std::fs::create_dir_all(&dir).expect("create the probe dir");
    dir.join("probe.db")
}

#[test]
fn bundled_sqlite_opens_a_file_runs_fts5_match_and_a_scalar_function() {
    let path = fresh_db();
    let conn = Connection::open(&path).expect("open a file database");

    let runtime: String = conn
        .query_row("SELECT sqlite_version()", [], |r| r.get(0))
        .expect("sqlite_version()");
    let header = libsqlite3_sys::SQLITE_VERSION
        .to_str()
        .expect("header version is UTF-8");
    println!("sqlite_version() = {runtime}");
    // The system library answers with its own version; equality with the bundled header is what
    // shows the bundled copy is the one linked.
    assert_eq!(
        runtime, header,
        "linked SQLite is not the bundled one (header {header})"
    );

    conn.execute_batch(
        "CREATE VIRTUAL TABLE docs USING fts5(body);
         INSERT INTO docs(body) VALUES
           ('the phone keeps its settings in sqlite'),
           ('a desktop pairs over one socket'),
           ('nothing here names the search term');",
    )
    .expect("create and fill an FTS5 table");
    let hits: Vec<String> = conn
        .prepare("SELECT body FROM docs WHERE docs MATCH 'settings'")
        .expect("prepare MATCH")
        .query_map([], |r| r.get(0))
        .expect("run MATCH")
        .collect::<Result<_, _>>()
        .expect("read MATCH rows");
    println!("fts5 MATCH 'settings' hits = {}", hits.len());
    assert_eq!(hits, ["the phone keeps its settings in sqlite"]);

    conn.create_scalar_function(
        "hylla_probe_triple",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| Ok(ctx.get::<i64>(0)? * 3),
    )
    .expect("register a scalar function");
    let tripled: i64 = conn
        .query_row("SELECT hylla_probe_triple(14)", [], |r| r.get(0))
        .expect("call the scalar function");
    println!("hylla_probe_triple(14) = {tripled}");
    assert_eq!(tripled, 42);

    // Reopening proves the rows reached the file, not an in-memory database.
    drop(conn);
    assert!(path.is_file(), "no database file at {}", path.display());
    let reopened = Connection::open(&path).expect("reopen the file database");
    let rows: i64 = reopened
        .query_row("SELECT count(*) FROM docs", [], |r| r.get(0))
        .expect("count rows after reopen");
    println!("rows after reopen = {rows}");
    assert_eq!(rows, 3);
    drop(reopened);
    std::fs::remove_dir_all(path.parent().expect("probe dir")).expect("remove the probe dir");
}
