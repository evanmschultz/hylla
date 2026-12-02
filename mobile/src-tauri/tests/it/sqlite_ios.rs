//! Stock SQLite on iOS: the phone's databases need the bundled engine, a file on disk, FTS5 and a
//! Rust scalar function, and only a run on an iOS target shows the bundled build links and loads
//! there rather than the system library. Runs on the host too; on a simulator, build it with
//! `--target aarch64-apple-ios-sim --no-run` and `xcrun simctl spawn <udid> <test binary>`.

use std::path::PathBuf;

use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OpenFlags};

/// A fresh directory per process, so parallel runs and a simulator sharing the host `/tmp` never
/// open another run's file.
fn scratch_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hylla-sqlite-ios-{}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clear a stale probe dir");
    }
    std::fs::create_dir_all(&dir).expect("create probe dir");
    dir
}

/// Dot product of two little-endian f32 blobs, the shape a stored embedding takes; a length that
/// is not a whole number of f32s, or two different widths, is an error rather than a truncation.
fn dot(ctx: &rusqlite::functions::Context<'_>) -> rusqlite::Result<f64> {
    let a = ctx.get_raw(0).as_blob().map_err(rusqlite::Error::from)?;
    let b = ctx.get_raw(1).as_blob().map_err(rusqlite::Error::from)?;
    if a.len() != b.len() || a.len() % 4 != 0 {
        return Err(rusqlite::Error::UserFunctionError(
            format!("f32 blobs of {} and {} bytes", a.len(), b.len()).into(),
        ));
    }
    let f = |c: &[u8; 4]| f32::from_le_bytes(*c) as f64;
    Ok(a.as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .map(|(x, y)| f(x) * f(y))
        .sum())
}

fn blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

#[test]
fn bundled_sqlite_opens_a_file_runs_fts5_and_a_rust_function() {
    let dir = scratch_dir();
    let path = dir.join("probe.db");
    println!("target_os={}", std::env::consts::OS);
    println!("db_path={}", path.display());

    let conn = Connection::open(&path).expect("open a file database");
    assert!(path.is_file(), "no database file at {}", path.display());

    let version: String = conn
        .query_row("SELECT sqlite_version()", [], |r| r.get(0))
        .expect("sqlite_version()");
    let bundled = libsqlite3_sys::SQLITE_VERSION
        .to_str()
        .expect("utf-8 version");
    println!("sqlite_version={version}");
    // The linked engine must be the one compiled in; iOS also ships a system libsqlite3.
    assert_eq!(version, bundled, "linked SQLite is not the bundled build");
    let source: String = conn
        .query_row("SELECT sqlite_source_id()", [], |r| r.get(0))
        .expect("sqlite_source_id()");
    assert_eq!(
        source,
        libsqlite3_sys::SQLITE_SOURCE_ID
            .to_str()
            .expect("utf-8 source id"),
        "linked SQLite source id is not the bundled build's"
    );

    let journal: String = conn
        .query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))
        .expect("set WAL");
    println!("journal_mode={journal}");
    assert_eq!(journal, "wal", "WAL refused on this filesystem");

    conn.execute_batch(
        "CREATE VIRTUAL TABLE docs USING fts5(body);
         INSERT INTO docs(body) VALUES
           ('grounded summaries over a versioned graph'),
           ('an unrelated line about the weather'),
           ('the phone mirrors the desktop terminal');",
    )
    .expect("create and fill an FTS5 table");
    let hits: i64 = conn
        .query_row(
            "SELECT count(*) FROM docs WHERE docs MATCH 'grounded'",
            [],
            |r| r.get(0),
        )
        .expect("FTS5 MATCH");
    println!("fts5_hits={hits}");
    assert_eq!(hits, 1, "FTS5 MATCH 'grounded'");

    conn.create_scalar_function(
        "hylla_probe_dot",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        dot,
    )
    .expect("register a scalar function");
    let value: f64 = conn
        .query_row(
            "SELECT hylla_probe_dot(?1, ?2)",
            [blob(&[1.0, 2.0, 3.0]), blob(&[4.0, 5.0, 6.0])],
            |r| r.get(0),
        )
        .expect("call the scalar function");
    println!("function_value={value}");
    assert_eq!(value, 32.0, "dot([1,2,3],[4,5,6])");
    let mismatched = conn.query_row(
        "SELECT hylla_probe_dot(?1, ?2)",
        [blob(&[1.0, 2.0]), blob(&[1.0, 2.0, 3.0])],
        |r| r.get::<_, f64>(0),
    );
    assert!(
        mismatched.is_err(),
        "blobs of different widths returned {mismatched:?}"
    );
    drop(conn);

    // A second, read-only connection sees the rows only if they reached the file.
    let reopened = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("reopen the file read-only");
    let persisted: i64 = reopened
        .query_row(
            "SELECT count(*) FROM docs WHERE docs MATCH 'phone'",
            [],
            |r| r.get(0),
        )
        .expect("FTS5 MATCH after reopen");
    println!("fts5_hits_after_reopen={persisted}");
    assert_eq!(persisted, 1, "FTS5 rows did not persist to the file");
    drop(reopened);

    std::fs::remove_dir_all(&dir).expect("remove probe dir");
}
