//! The data-directory comparison, held to what it is for: identical copies
//! pass, and one changed byte, one missing row, one extra row or one missing
//! file each fail NAMED — database, table, row key and column.
//!
//! Every case runs on scratch copies of the committed data directory, so the
//! schemas are the real ones and nothing here can write to a committed file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use hylla_test_support::data_compare::{
    COMPARED_PRAGMAS, Comparison, Difference, FileFacts, ROWID_COLUMN, Side, compare_data_dirs,
    compare_databases,
};

/// A scratch data directory of the four committed databases.
fn data_dir() -> tempfile::TempDir {
    let fixture =
        Path::new(hylla_config::source_root::test_package_dir_str()).join("fixtures/data");
    let scratch = tempfile::tempdir().expect("tempdir");
    for entry in std::fs::read_dir(fixture).expect("fixture dir") {
        let entry = entry.expect("entry");
        std::fs::copy(entry.path(), scratch.path().join(entry.file_name())).expect("copy");
    }
    scratch
}

/// Runs the write `sql` against `path` through a raw connection and asserts it
/// changed exactly one row, so a mutation that silently matched nothing cannot
/// make the comparison look blind. The write is given a `RETURNING`, so the
/// count is of the rows the statement itself wrote.
fn mutate_one_row(path: &Path, sql: &str, params: impl rusqlite::Params) {
    let conn = rusqlite::Connection::open(path).expect("raw connection");
    let mut statement = conn
        .prepare(&format!("{sql} RETURNING 1"))
        .expect("prepare the mutation");
    let mut rows = statement.query(params).expect("mutation");
    let mut changed = 0;
    while rows.next().expect("mutated row").is_some() {
        changed += 1;
    }
    assert_eq!(
        changed, 1,
        "the mutation must change exactly one row: {sql}"
    );
}

fn read_one<T: rusqlite::types::FromSql>(path: &Path, sql: &str) -> T {
    rusqlite::Connection::open(path)
        .expect("raw connection")
        .query_row(sql, (), |row| row.get(0))
        .expect("one row")
}

/// Runs `sql` — any number of statements — against `path` through a raw
/// read-write connection.
fn execute_batch(path: &Path, sql: &str) {
    rusqlite::Connection::open(path)
        .expect("raw connection")
        .execute_batch(sql)
        .expect(sql);
}

/// Every first-column value `sql` answers on `path`, as text.
fn read_names(path: &Path, sql: &str) -> BTreeSet<String> {
    rusqlite::Connection::open(path)
        .expect("raw connection")
        .prepare(sql)
        .expect("prepare")
        .query_map((), |row| row.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("text")
}

fn differences(comparison: &Comparison) -> Vec<Difference> {
    comparison.differences().cloned().collect()
}

/// Identical copies compare identical, and the comparison really read them:
/// every database, rows on both sides, every stored vector, and FTS queries
/// asked. A comparison that read nothing would also say identical.
///
/// The compared tables are EXACTLY the non-virtual tables `sqlite_master`
/// lists on each side, and the FTS-compared tables exactly its FTS5 ones: a
/// table the comparison skipped would otherwise pass unseen.
#[test]
fn identical_copies_compare_identical_after_reading_everything() {
    let old = data_dir();
    let new = data_dir();
    let comparison = compare_data_dirs(old.path(), new.path()).expect("compare");
    assert!(comparison.is_identical(), "{comparison}");
    assert_eq!(comparison.databases.len(), 4);
    for db in &comparison.databases {
        let rows: u64 = db.tables.iter().map(|t| t.old_rows).sum();
        assert!(rows > 0, "{}: no rows were read", db.file);
        assert_eq!(
            rows,
            db.tables.iter().map(|t| t.new_rows).sum::<u64>(),
            "{}",
            db.file
        );
        let compared: BTreeSet<String> = db.tables.iter().map(|t| t.table.clone()).collect();
        let searched: BTreeSet<String> = db.fts.iter().map(|t| t.table.clone()).collect();
        for side in [old.path(), new.path()] {
            let path = side.join(&db.file);
            let tables = read_names(
                &path,
                "SELECT name FROM sqlite_master WHERE type = 'table'
                  AND upper(sql) NOT LIKE 'CREATE VIRTUAL TABLE%'",
            );
            assert_eq!(compared, tables, "{}: every table compared", db.file);
            let fts = read_names(
                &path,
                "SELECT name FROM sqlite_master WHERE type = 'table'
                  AND upper(sql) LIKE 'CREATE VIRTUAL TABLE%USING FTS5%'",
            );
            assert_eq!(searched, fts, "{}: every FTS5 table searched", db.file);
            for tally in &db.tables {
                let mut declared: Vec<String> = read_names(
                    &path,
                    &format!(
                        "SELECT name FROM pragma_table_info('{}')",
                        tally.table.replace('\'', "''")
                    ),
                )
                .into_iter()
                .collect();
                let without_rowid = read_names(
                    &path,
                    &format!(
                        "SELECT name FROM sqlite_master WHERE name = '{}'
                          AND upper(sql) LIKE '%WITHOUT ROWID%'",
                        tally.table.replace('\'', "''")
                    ),
                );
                if without_rowid.is_empty() {
                    declared.push(ROWID_COLUMN.to_owned());
                }
                assert_eq!(
                    tally.columns, declared,
                    "{}.{}: every column compared",
                    db.file, tally.table
                );
            }
        }
        let pragmas: Vec<&str> = db.pragmas.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(pragmas, COMPARED_PRAGMAS, "{}", db.file);
    }
    assert_eq!(
        comparison.other_files,
        [],
        "the fixture holds only databases"
    );
    let corpus = &comparison.databases[0];
    assert_eq!(corpus.file, "hylla.db");
    let vectors = corpus
        .tables
        .iter()
        .find(|t| t.table == "node_embeddings")
        .expect("node_embeddings compared");
    assert_eq!((vectors.old_rows, vectors.new_rows), (17, 17));
    assert!(
        corpus
            .fts
            .iter()
            .any(|f| f.table == "nodes_fts" && f.queries > 0),
        "the corpus FTS index was queried: {:?}",
        corpus.fts
    );
    assert!(comparison.to_string().ends_with("IDENTICAL"));
}

/// One byte of one JSON value changed: exactly one difference, naming the
/// database, the table, the row's key and the column.
#[test]
fn one_changed_byte_in_a_value_is_named() {
    let old = data_dir();
    let new = data_dir();
    mutate_one_row(
        &new.path().join("settings.db"),
        r#"UPDATE settings SET value = '{"name":"legacx"}' WHERE key = 'fixture.theme'"#,
        (),
    );
    let comparison = compare_data_dirs(old.path(), new.path()).expect("compare");
    assert_eq!(
        differences(&comparison),
        vec![Difference::RowChanged {
            file: "settings.db".into(),
            table: "settings".into(),
            key: r#"key="fixture.theme""#.into(),
            columns: vec!["value".into()],
        }],
        "{comparison}"
    );
    assert!(comparison.to_string().ends_with("DIFFERENT: 1 differences"));
}

/// One byte of one stored vector flipped: that row's `embedding` is named,
/// and nothing else.
#[test]
fn one_flipped_byte_in_a_stored_vector_is_named() {
    let old = data_dir();
    let new = data_dir();
    let path = new.path().join("hylla.db");
    let mut blob: Vec<u8> = read_one(
        &path,
        "SELECT embedding FROM node_embeddings WHERE node_id LIKE '%/parse_sku'",
    );
    blob[100] ^= 0x01;
    mutate_one_row(
        &path,
        "UPDATE node_embeddings SET embedding = ?1 WHERE node_id LIKE '%/parse_sku'",
        [blob],
    );
    let report =
        compare_databases("hylla.db", &old.path().join("hylla.db"), &path).expect("compare");
    assert_eq!(report.differences.len(), 1, "{:#?}", report.differences);
    let Difference::RowChanged {
        file,
        table,
        key,
        columns,
    } = &report.differences[0]
    else {
        panic!("expected a changed row: {:#?}", report.differences);
    };
    assert_eq!(
        (file.as_str(), table.as_str()),
        ("hylla.db", "node_embeddings")
    );
    assert!(key.contains("/parse_sku"), "the key names the node: {key}");
    assert_eq!(columns, &["embedding"]);
}

/// One audit row deleted: the count and the row, by its full key.
#[test]
fn one_missing_row_is_named_by_its_key() {
    let old = data_dir();
    let new = data_dir();
    mutate_one_row(
        &new.path().join("audit.db"),
        "DELETE FROM tool_calls WHERE run_id = 'fixture-run' AND seq = 1",
        (),
    );
    let comparison = compare_data_dirs(old.path(), new.path()).expect("compare");
    assert_eq!(
        differences(&comparison),
        vec![
            Difference::RowCount {
                file: "audit.db".into(),
                table: "tool_calls".into(),
                old: 3,
                new: 2,
            },
            Difference::RowOnlyIn {
                file: "audit.db".into(),
                table: "tool_calls".into(),
                side: Side::Old,
                key: r#"run_id="fixture-run", seq=1"#.into(),
            },
        ],
        "{comparison}"
    );
}

/// One row added: the count and the new row, by its key.
#[test]
fn one_extra_row_is_named_by_its_key() {
    let old = data_dir();
    let new = data_dir();
    mutate_one_row(
        &new.path().join("settings.db"),
        "INSERT INTO settings (key, value, updated_at) VALUES ('fixture.extra', '1', '2026-01-01T00:00:00Z')",
        (),
    );
    let comparison = compare_data_dirs(old.path(), new.path()).expect("compare");
    let settings_rows = |c: &Comparison| {
        c.databases[1]
            .tables
            .iter()
            .find(|t| t.table == "settings")
            .map(|t| (t.old_rows, t.new_rows))
            .expect("settings compared")
    };
    let (before, after) = settings_rows(&comparison);
    assert_eq!(after, before + 1);
    assert_eq!(
        differences(&comparison),
        vec![
            Difference::RowCount {
                file: "settings.db".into(),
                table: "settings".into(),
                old: before,
                new: after,
            },
            Difference::RowOnlyIn {
                file: "settings.db".into(),
                table: "settings".into(),
                side: Side::New,
                key: r#"key="fixture.extra""#.into(),
            },
        ],
        "{comparison}"
    );
}

/// Changed node text changes what search answers, and the comparison says so
/// on top of naming the row: an FTS index whose answers moved is data that
/// did not survive, whatever its shadow tables hold.
#[test]
fn changed_indexed_text_is_named_and_so_is_every_answer_it_moved() {
    let old = data_dir();
    let new = data_dir();
    let path = new.path().join("hylla.db");
    mutate_one_row(
        &path,
        "UPDATE nodes SET content = replace(content, 'ledger', 'journal')
          WHERE node_id LIKE '%/write_ledger_entry' AND snapshot_end IS NULL",
        (),
    );
    let report =
        compare_databases("hylla.db", &old.path().join("hylla.db"), &path).expect("compare");
    assert!(
        report.differences.iter().any(|d| matches!(
            d,
            Difference::RowChanged { table, key, columns, .. }
                if table == "nodes" && key.contains("/write_ledger_entry") && columns == &["content"]
        )),
        "{:#?}",
        report.differences
    );
    for query in ["\"ledger\"", "\"journal\""] {
        assert!(
            report.differences.iter().any(|d| matches!(
                d,
                Difference::FtsAnswerChanged { table, query: q, .. }
                    if table == "nodes_fts" && q == query
            )),
            "{query} must be named: {:#?}",
            report.differences
        );
    }
}

/// A renumbered rowid is a difference even when every declared column still
/// matches: the external-content FTS index finds its rows by rowid.
#[test]
fn a_renumbered_rowid_is_named() {
    let old = data_dir();
    let new = data_dir();
    mutate_one_row(
        &new.path().join("settings.db"),
        "UPDATE settings SET rowid = 1000000 WHERE key = 'fixture.theme'",
        (),
    );
    let comparison = compare_data_dirs(old.path(), new.path()).expect("compare");
    assert_eq!(
        differences(&comparison),
        vec![Difference::RowChanged {
            file: "settings.db".into(),
            table: "settings".into(),
            key: r#"key="fixture.theme""#.into(),
            columns: vec![ROWID_COLUMN.into()],
        }],
        "{comparison}"
    );
}

/// A database missing from one side is named, and the others still compare.
#[test]
fn a_missing_database_is_named() {
    let old = data_dir();
    let new = data_dir();
    std::fs::remove_file(new.path().join("audit.db")).expect("remove the copy's audit.db");
    let comparison = compare_data_dirs(old.path(), new.path()).expect("compare");
    assert_eq!(
        differences(&comparison),
        vec![Difference::DatabaseMissing {
            file: "audit.db".into(),
            missing_from: vec![Side::New],
        }],
        "{comparison}"
    );
    assert!(
        comparison
            .databases
            .iter()
            .filter(|db| db.file != "audit.db")
            .all(|db| !db.tables.is_empty()),
        "the other databases were still compared"
    );
}

/// A table dropped from the new side, with its index, and a table the new
/// side gained: each is named, by kind and side, and nothing else differs.
#[test]
fn a_table_on_one_side_only_is_named() {
    let old = data_dir();
    let new = data_dir();
    execute_batch(&new.path().join("audit.db"), "DROP TABLE gc_log");
    execute_batch(&new.path().join("work.db"), "CREATE TABLE extra (x)");
    let comparison = compare_data_dirs(old.path(), new.path()).expect("compare");
    let only = |file: &str, kind: &str, name: &str, side| Difference::SchemaObjectOnlyIn {
        file: file.into(),
        kind: kind.into(),
        name: name.into(),
        side,
    };
    assert_eq!(
        differences(&comparison),
        vec![
            only("audit.db", "index", "sqlite_autoindex_gc_log_1", Side::Old),
            only("audit.db", "table", "gc_log", Side::Old),
            only("work.db", "table", "extra", Side::New),
        ],
        "{comparison}"
    );
}

/// A rebuild that loses a column — the shape a migration's table rebuild
/// takes — names the column, on the side that still has it. Every row still
/// matches on the columns both sides hold, so the column is the only way to
/// see the loss.
#[test]
fn a_column_lost_in_a_rebuild_is_named() {
    let old = data_dir();
    let new = data_dir();
    execute_batch(
        &new.path().join("audit.db"),
        "ALTER TABLE tool_calls DROP COLUMN result_bytes",
    );
    let comparison = compare_data_dirs(old.path(), new.path()).expect("compare");
    let found = differences(&comparison);
    assert!(
        matches!(
            found.as_slice(),
            [
                Difference::SchemaObjectChanged { file, kind, name, .. },
                Difference::ColumnOnlyIn { .. },
            ] if file == "audit.db" && kind == "table" && name == "tool_calls"
        ),
        "{comparison}"
    );
    assert_eq!(
        found[1],
        Difference::ColumnOnlyIn {
            file: "audit.db".into(),
            table: "tool_calls".into(),
            column: "result_bytes".into(),
            side: Side::Old,
        }
    );
}

/// A rebuild that keeps every value but re-declares a column's type names
/// the column and both types, and no row.
#[test]
fn a_changed_declared_type_is_named() {
    let old = data_dir();
    let new = data_dir();
    execute_batch(
        &new.path().join("audit.db"),
        r#"CREATE TABLE contributions_rebuilt (
               run_id              TEXT NOT NULL,
               step_key            TEXT,
               region_anchor_xxh64 TEXT NOT NULL,
               agent_id            VARCHAR(64) NOT NULL,
               pct                 REAL NOT NULL CHECK (pct >= 0 AND pct <= 1),
               uuid                TEXT NOT NULL UNIQUE
           );
           INSERT INTO contributions_rebuilt
               (rowid, run_id, step_key, region_anchor_xxh64, agent_id, pct, uuid)
               SELECT rowid, run_id, step_key, region_anchor_xxh64, agent_id, pct, uuid
                 FROM contributions;
           DROP TABLE contributions;
           ALTER TABLE contributions_rebuilt RENAME TO contributions;"#,
    );
    let comparison = compare_data_dirs(old.path(), new.path()).expect("compare");
    let found = differences(&comparison);
    assert!(
        found.contains(&Difference::ColumnTypeChanged {
            file: "audit.db".into(),
            table: "contributions".into(),
            column: "agent_id".into(),
            old_type: "TEXT".into(),
            new_type: "VARCHAR(64)".into(),
        }),
        "{comparison}"
    );
    assert!(
        found.iter().all(|d| matches!(
            d,
            Difference::ColumnTypeChanged { .. }
                | Difference::SchemaObjectChanged { .. }
                | Difference::SchemaObjectOnlyIn { .. }
        )),
        "only the declaration moved, never a row: {comparison}"
    );
}

/// Bytes flipped inside one index page make the file genuinely corrupt, and
/// `integrity_check`'s complaint is reported against that side — the rows
/// themselves still read (through the table, never the index), so nothing
/// else differs.
#[test]
fn a_corrupt_page_fails_the_integrity_check_and_is_named() {
    let old = data_dir();
    let new = data_dir();
    let path = new.path().join("settings.db");
    let root: i64 = read_one(
        &path,
        "SELECT rootpage FROM sqlite_master WHERE name = 'sqlite_autoindex_settings_1'",
    );
    let mut bytes = std::fs::read(&path).expect("read the copy");
    let page_size = usize::from(u16::from_be_bytes([bytes[16], bytes[17]]));
    let end = usize::try_from(root).expect("page number") * page_size;
    for byte in &mut bytes[end - 256..end] {
        *byte ^= 0xA5;
    }
    std::fs::write(&path, bytes).expect("write the corrupted copy");

    let comparison = compare_data_dirs(old.path(), new.path()).expect("compare");
    let found = differences(&comparison);
    let [Difference::IntegrityCheck { file, side, report }] = found.as_slice() else {
        panic!("exactly the integrity failure: {comparison}");
    };
    assert_eq!((file.as_str(), *side), ("settings.db", Side::New));
    assert!(
        !report.is_empty() && report.iter().all(|line| line != "ok"),
        "{report:?}"
    );
}

/// The pragmas that carry meaning are compared, and a moved one is named
/// with both answers.
#[test]
fn a_changed_pragma_is_named() {
    let old = data_dir();
    let new = data_dir();
    let held: i64 = read_one(&old.path().join("settings.db"), "PRAGMA user_version");
    let moved = held + 1;
    execute_batch(
        &new.path().join("settings.db"),
        &format!("PRAGMA user_version = {moved}; PRAGMA application_id = 7;"),
    );
    let comparison = compare_data_dirs(old.path(), new.path()).expect("compare");
    let pragma = |name: &str, old: &str, new: &str| Difference::PragmaChanged {
        file: "settings.db".into(),
        pragma: name.into(),
        old: old.into(),
        new: new.into(),
    };
    assert_eq!(
        differences(&comparison),
        vec![
            pragma("user_version", &held.to_string(), &moved.to_string()),
            pragma("application_id", "0", "7"),
        ],
        "{comparison}"
    );
}

/// A word list (`fts5vocab`) stores nothing and reads its FTS5 table, which
/// is compared under its own name: two sides holding the same list are equal,
/// and the list is never asked a search.
#[test]
fn a_word_list_of_an_fts5_table_is_no_difference() {
    let old = data_dir();
    let new = data_dir();
    for side in [old.path(), new.path()] {
        execute_batch(
            &side.join("work.db"),
            "CREATE VIRTUAL TABLE words USING fts5(body);
             INSERT INTO words(rowid, body) VALUES (1, 'heron egret');
             CREATE VIRTUAL TABLE words_vocab USING fts5vocab(words, instance);",
        );
    }
    let comparison = compare_data_dirs(old.path(), new.path()).expect("compare");
    assert_eq!(differences(&comparison), vec![], "{comparison}");
}

/// A virtual table that is not FTS5 cannot be read for what it answers, so
/// it is named even when both sides hold the same one — never skipped. Its
/// shadow tables are ordinary tables and are compared row by row.
#[test]
fn a_virtual_table_that_is_not_fts5_is_named_never_skipped() {
    let old = data_dir();
    let new = data_dir();
    for side in [old.path(), new.path()] {
        execute_batch(
            &side.join("work.db"),
            "CREATE VIRTUAL TABLE geo USING rtree(id, x0, x1);
             INSERT INTO geo VALUES (1, 0, 1);",
        );
    }
    let comparison = compare_data_dirs(old.path(), new.path()).expect("compare");
    assert_eq!(
        differences(&comparison),
        vec![Difference::VirtualTableNotCompared {
            file: "work.db".into(),
            table: "geo".into(),
        }],
        "{comparison}"
    );
    let work = &comparison.databases[3];
    for shadow in ["geo_node", "geo_parent", "geo_rowid"] {
        assert!(
            work.tables.iter().any(|t| t.table == shadow),
            "{shadow} compared: {:?}",
            work.tables
        );
    }
}

/// Every other path under the data directory is listed. One on a single
/// side, or with different bytes, is a difference; a database's own journal
/// file is listed and left to its database.
#[test]
fn every_other_file_is_listed_and_a_changed_one_named() {
    let old = data_dir();
    let new = data_dir();
    for (side, log) in [(old.path(), "run 1\n"), (new.path(), "run 2\n")] {
        std::fs::create_dir(side.join("logs")).expect("logs dir");
        std::fs::write(side.join("logs/run.log"), log).expect("log");
    }
    std::fs::write(new.path().join("notes.txt"), "kept").expect("notes");
    std::fs::write(new.path().join("work.db-journal"), "").expect("empty journal");
    let comparison = compare_data_dirs(old.path(), new.path()).expect("compare");

    let listed: Vec<(&str, bool, bool, bool)> = comparison
        .other_files
        .iter()
        .map(|f| {
            (
                f.path.as_str(),
                f.old.is_some(),
                f.new.is_some(),
                f.companion,
            )
        })
        .collect();
    assert_eq!(
        listed,
        [
            ("logs", true, true, false),
            ("logs/run.log", true, true, false),
            ("notes.txt", false, true, false),
            ("work.db-journal", false, true, true),
        ]
    );
    let found = differences(&comparison);
    let [
        Difference::FileChanged {
            path: changed,
            old: FileFacts::File { bytes: 6, .. },
            new: FileFacts::File { bytes: 6, .. },
        },
        Difference::FileOnlyIn {
            path: only,
            side: Side::New,
        },
    ] = found.as_slice()
    else {
        panic!("the changed log and the new note: {comparison}");
    };
    assert_eq!(
        (changed.as_str(), only.as_str()),
        ("logs/run.log", "notes.txt")
    );
}

/// Runs the `compare_data_dirs` binary the way it is run on real data, and
/// answers its exit code and what it printed.
fn run_binary(old: &Path, new: &Path) -> (Option<i32>, String, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_compare_data_dirs"))
        .arg(old)
        .arg(new)
        .output()
        .expect("run compare_data_dirs");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// The first work item, by rowid: the row the text cases rewrite.
const FIRST_WORK_NODE: &str = "WHERE rowid = (SELECT min(rowid) FROM nodes)";

/// Text whose bytes are not UTF-8 — what stock SQLite leaves behind when a
/// migration CASTs a blob to text — passes `integrity_check`, yet Hylla's
/// engine cannot hand it to Rust. The comparison names each such value by
/// database, table, column, side and row key, and the binary exits 2: part
/// of the data could not be read. `name` is indexed by `nodes_fts`, so the
/// FTS comparison reads the same bytes and must not fall over them either.
#[test]
fn text_that_is_not_utf8_is_named_by_row_and_column_and_exits_2() {
    let old = data_dir();
    let new = data_dir();
    mutate_one_row(
        &new.path().join("work.db"),
        &format!(
            "UPDATE nodes SET file_path = CAST(x'61ff62' AS TEXT),
                              name = CAST(x'70726f7665ff' AS TEXT) {FIRST_WORK_NODE}"
        ),
        (),
    );

    let (code, stdout, stderr) = run_binary(old.path(), new.path());
    assert_eq!(code, Some(2), "stdout:\n{stdout}\nstderr:\n{stderr}");
    for column in ["nodes.file_path", "nodes.name"] {
        assert!(
            stdout.contains(&format!("work.db: {column} row [")) && stdout.contains("not UTF-8"),
            "{column} must be named: {stdout}"
        );
    }

    let comparison = compare_data_dirs(old.path(), new.path()).expect("compare");
    let found = differences(&comparison);
    let not_utf8: Vec<(&str, &str, &str, Side, usize)> = found
        .iter()
        .filter_map(|d| match d {
            Difference::TextNotUtf8 {
                file,
                table,
                column,
                side,
                key,
                bytes,
            } => {
                assert!(key.contains("prove-sqlite"), "the key names the row: {key}");
                Some((
                    file.as_str(),
                    table.as_str(),
                    column.as_str(),
                    *side,
                    *bytes,
                ))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        not_utf8,
        [
            ("work.db", "nodes", "file_path", Side::New, 3),
            ("work.db", "nodes", "name", Side::New, 6),
        ],
        "{comparison}"
    );
    assert!(
        found.iter().any(|d| matches!(
            d,
            Difference::RowChanged { file, table, columns, .. }
                if file == "work.db" && table == "nodes" && columns == &["file_path", "name"]
        )),
        "the changed bytes are also a changed row: {comparison}"
    );
    // The update trigger re-indexed the row, so the FTS index's own tables
    // and answers moved with it; nothing outside `nodes` and its index did.
    assert!(
        found.iter().all(|d| match d {
            Difference::TextNotUtf8 { file, table, .. }
            | Difference::RowChanged { file, table, .. }
            | Difference::RowCount { file, table, .. }
            | Difference::RowOnlyIn { file, table, .. }
            | Difference::FtsAnswerChanged { file, table, .. } =>
                file == "work.db" && table.starts_with("nodes"),
            _ => false,
        }),
        "nothing else differs: {comparison}"
    );
    assert_eq!(comparison.unreadable().count(), 2, "{comparison}");
}

/// Text holding a NUL byte is compared on every stored byte: two values that
/// agree only up to the NUL are different values, never equal ones.
#[test]
fn text_holding_a_nul_is_compared_past_the_nul() {
    let old = data_dir();
    let new = data_dir();
    for (side, bytes) in [(old.path(), "610062"), (new.path(), "610063")] {
        mutate_one_row(
            &side.join("work.db"),
            &format!("UPDATE nodes SET file_path = CAST(x'{bytes}' AS TEXT) {FIRST_WORK_NODE}"),
            (),
        );
    }
    let comparison = compare_data_dirs(old.path(), new.path()).expect("compare");
    let found = differences(&comparison);
    let [
        Difference::RowChanged {
            file,
            table,
            key,
            columns,
        },
    ] = found.as_slice()
    else {
        panic!("exactly the changed row: {comparison}");
    };
    assert_eq!(
        (file.as_str(), table.as_str(), columns.as_slice()),
        ("work.db", "nodes", ["file_path".to_owned()].as_slice())
    );
    assert!(key.contains("prove-sqlite"), "{key}");
}

/// An external-content FTS5 index whose content table is gone — what a
/// migration that drops or renames the content table leaves — passes
/// `integrity_check` (the check reads only the index), yet cannot be read.
/// It is named unreadable, the rest of the database is still compared, and
/// the binary exits 2.
#[test]
fn an_fts_index_whose_content_table_is_gone_is_named_unreadable_and_exits_2() {
    let old = data_dir();
    let new = data_dir();
    for side in [old.path(), new.path()] {
        execute_batch(
            &side.join("work.db"),
            "CREATE VIRTUAL TABLE orphan_fts USING fts5(body, content='gone_content');",
        );
    }
    let comparison = compare_data_dirs(old.path(), new.path()).expect("compare");
    let found = differences(&comparison);
    let [Difference::TableUnreadable { file, table, error }] = found.as_slice() else {
        panic!("exactly the unreadable index: {comparison}");
    };
    assert_eq!((file.as_str(), table.as_str()), ("work.db", "orphan_fts"));
    assert!(
        error.contains("gone_content"),
        "the engine's reason: {error}"
    );
    assert!(
        comparison.databases[3]
            .tables
            .iter()
            .any(|t| t.table == "nodes"),
        "the rest of work.db was still compared: {comparison}"
    );
    assert_eq!(comparison.unreadable().count(), 1, "{comparison}");

    let (code, stdout, stderr) = run_binary(old.path(), new.path());
    assert_eq!(code, Some(2), "stdout:\n{stdout}\nstderr:\n{stderr}");
    assert!(stdout.contains("orphan_fts could not be read"), "{stdout}");
}

/// Every non-virtual table `sqlite_master` lists in `path`, with its rows
/// counted by the engine itself.
fn table_rows(path: &Path) -> BTreeMap<String, u64> {
    let tables = read_names(
        path,
        "SELECT name FROM sqlite_master WHERE type = 'table'
          AND upper(sql) NOT LIKE 'CREATE VIRTUAL TABLE%'",
    );
    let mut out = BTreeMap::new();
    for table in tables {
        let rows: i64 = read_one(
            path,
            &format!("SELECT count(*) FROM \"{}\"", table.replace('"', "\"\"")),
        );
        out.insert(table, u64::try_from(rows).expect("a count"));
    }
    out
}

/// A table on one side only takes its rows with it, and the per-database
/// totals say so: a dropped table's rows are counted on the side that still
/// holds them, a gained table's on the side that gained it, so the totals
/// match what each side's files really hold.
#[test]
fn a_dropped_or_gained_tables_rows_are_counted_in_the_totals() {
    let old = data_dir();
    let new = data_dir();
    execute_batch(&new.path().join("settings.db"), "DROP TABLE lsp_servers");
    execute_batch(
        &new.path().join("work.db"),
        "CREATE TABLE extra (x); INSERT INTO extra VALUES (1), (2);",
    );
    let comparison = compare_data_dirs(old.path(), new.path()).expect("compare");
    let printed = comparison.to_string();
    for (index, file) in [(1, "settings.db"), (3, "work.db")] {
        let db = &comparison.databases[index];
        assert_eq!(db.file, file);
        let old_rows: u64 = table_rows(&old.path().join(file)).values().sum();
        let new_rows: u64 = table_rows(&new.path().join(file)).values().sum();
        assert_eq!(
            (
                db.tables.iter().map(|t| t.old_rows).sum::<u64>(),
                db.tables.iter().map(|t| t.new_rows).sum::<u64>(),
            ),
            (old_rows, new_rows),
            "{file}: the totals are every row each side holds: {comparison}"
        );
        assert!(
            printed.contains(&format!("{old_rows} rows old, {new_rows} rows new")),
            "{file}: the printed totals too: {printed}"
        );
    }
    let tally = |index: usize, table: &str| {
        comparison.databases[index]
            .tables
            .iter()
            .find(|t| t.table == table)
            .map(|t| (t.old_rows, t.new_rows))
    };
    // Read from the fixture, not written down: the shipped server seed changes.
    let servers = table_rows(&old.path().join("settings.db"))["lsp_servers"];
    assert!(servers > 0, "control: the fixture ships language servers");
    assert_eq!(tally(1, "lsp_servers"), Some((servers, 0)), "{comparison}");
    assert_eq!(tally(3, "extra"), Some((0, 2)), "{comparison}");
}

/// Spells every snapshot window column of the corpus and board files under
/// `dir` by its old name, `version_start` and `version_end`, as an older
/// build wrote them.
fn spell_snapshot_columns_old(dir: &Path) {
    for file in ["hylla.db", "work.db"] {
        let path = dir.join(file);
        let columns = read_names(
            &path,
            "SELECT m.name || '.' || p.name FROM sqlite_master AS m, pragma_table_info(m.name) AS p
              WHERE m.type = 'table' AND p.name IN ('snapshot_start', 'snapshot_end')",
        );
        assert!(!columns.is_empty(), "control: {file} holds the new names");
        for column in columns {
            let (table, new) = column.split_once('.').expect("table.column");
            let old = new.replacen("snapshot_", "version_", 1);
            execute_batch(
                &path,
                &format!("ALTER TABLE {table} RENAME COLUMN {new} TO {old}"),
            );
        }
    }
}

/// Across the rename of the snapshot window columns, equal data compares
/// identical with the renamed columns' values compared, and one changed
/// value is named by the column's new name.
#[test]
fn a_renamed_snapshot_column_is_compared_under_its_new_name() {
    let old = data_dir();
    let new = data_dir();
    spell_snapshot_columns_old(old.path());
    let comparison = compare_data_dirs(old.path(), new.path()).expect("compare");
    assert!(comparison.is_identical(), "{comparison}");
    let nodes = comparison.databases[0]
        .tables
        .iter()
        .find(|t| t.table == "nodes")
        .expect("nodes compared");
    assert!(
        nodes.columns.iter().any(|c| c == "snapshot_start")
            && nodes.columns.iter().any(|c| c == "snapshot_end"),
        "the renamed columns are compared: {:?}",
        nodes.columns
    );

    let path = new.path().join("hylla.db");
    // Closed at a snapshot the store already dates, so its dating trigger
    // adds no `snapshots` row and the one change stays the only one.
    mutate_one_row(
        &path,
        "UPDATE node_embeddings SET snapshot_end = (SELECT max(snapshot) FROM snapshots)
          WHERE rowid = (SELECT min(rowid) FROM node_embeddings)",
        (),
    );
    let report =
        compare_databases("hylla.db", &old.path().join("hylla.db"), &path).expect("compare");
    assert_eq!(report.differences.len(), 1, "{:#?}", report.differences);
    let Difference::RowChanged { table, columns, .. } = &report.differences[0] else {
        panic!("expected a changed row: {:#?}", report.differences);
    };
    assert_eq!(table, "node_embeddings");
    assert_eq!(columns, &["snapshot_end"]);
}
