//! One guard, compiled into this crate's one test program, which opens the
//! storage adapter.

/// A pass in this binary is evidence about stock SQLite only if stock SQLite
/// is the engine linked into it. The forked engine exports the same C symbols,
/// so a binary that links both runs every driver on whichever one the linker
/// chose.
#[test]
fn this_binary_runs_on_stock_sqlite_and_no_other_engine() {
    let conn = rusqlite::Connection::open_in_memory().expect("open");
    let version: String = conn
        .query_row("SELECT sqlite_version()", [], |row| row.get(0))
        .expect("engine version");
    assert_eq!(version, "3.54.1");
    conn.query_row("SELECT libsql_version()", [], |row| row.get::<_, String>(0))
        .expect_err("stock SQLite defines no fork-only function");
}
