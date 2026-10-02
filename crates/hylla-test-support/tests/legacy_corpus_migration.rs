//! Each committed legacy corpus, migrated by the storage adapter, and the
//! committed legacy settings, audit and work databases, opened by their own
//! stores, then judged by the repository's own comparer.
//!
//! - A corpus migrates in this process, on stock SQLite, when the store
//!   serves its first read. The settings and audit databases run their version
//!   ladders when their stores open them; the work database is a store of the
//!   corpus adapter's shape with no vectors, opened the way the work graph
//!   opens it.
//! - The comparer runs as its own process (`compare_data_dirs`), the way it is
//!   run on real data, so its exit status is judged as well as what it prints.
//!   [`assert_stock_engine`] holds this binary to stock SQLite.
//! - Stock SQLite cannot integrity-check a corpus that still carries the
//!   replaced engine's vector index, and the comparer names that. So the old
//!   side of the indexed corpus always differs by that one line, and a case
//!   about another database takes the corpus without the index.
//!
//! Every test works on scratch copies and never opens a committed file.

use std::path::{Path, PathBuf};
use std::process::Command;

use camino::Utf8PathBuf;
use hylla_settings::SettingsDb;
use hylla_storage::Storage;
use hylla_storage_sqlite::SqliteStorage;
use rusqlite::Connection;
use serde_json::Value as Json;
use sha2::{Digest, Sha256};

/// The committed legacy corpora, and how many rows the migration removes with
/// the replaced engine's own tables: the index's shadow table holds one row
/// per stored vector, and the index registry one row per index.
const CORPORA: [(&str, u64); 2] = [("data", 17 + 1), ("corpus-exact", 0)];
/// Vectors each committed corpus holds.
const STORED_VECTORS: u64 = 17;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures/legacy")
        .join(name)
}

fn copy_of(dir: &Path) -> tempfile::TempDir {
    let scratch = tempfile::tempdir().expect("tempdir");
    for entry in std::fs::read_dir(dir).expect("fixture dir") {
        let entry = entry.expect("entry");
        std::fs::copy(entry.path(), scratch.path().join(entry.file_name())).expect("copy");
    }
    scratch
}

/// A scratch data directory of the four committed legacy databases, its corpus
/// the one without the replaced engine's vector index.
fn data_dir() -> tempfile::TempDir {
    let scratch = copy_of(&fixture("data"));
    std::fs::copy(
        fixture("corpus-exact").join("hylla.db"),
        scratch.path().join("hylla.db"),
    )
    .expect("the index-free corpus");
    scratch
}

/// This binary's SQLite is the stock one: it reports the bundled version and
/// does not know the function only the replaced engine defines. Either would
/// differ had the linker bound the driver to the other engine.
fn assert_stock_engine() {
    let conn = Connection::open_in_memory().expect("in-memory database");
    let version: String = conn
        .query_row("SELECT sqlite_version()", (), |row| row.get(0))
        .expect("version");
    assert_eq!(version, "3.53.2");
    let unknown = conn
        .query_row("SELECT libsql_version()", (), |row| row.get::<_, String>(0))
        .expect_err("stock SQLite has no such function");
    // A statement SQLite refuses to compile arrives as its own driver variant.
    let code = match &unknown {
        rusqlite::Error::SqliteFailure(code, _)
        | rusqlite::Error::SqlInputError { error: code, .. } => Some(code.extended_code),
        _ => None,
    };
    // SQLITE_ERROR: the statement names something the engine does not have.
    assert_eq!(code, Some(1), "{unknown}");
}

/// What the comparer said about `old` against `new`.
struct Verdict {
    exit: Option<i32>,
    /// Every difference it named, sorted.
    differences: Vec<String>,
    printed: String,
}

impl Verdict {
    /// `(rows old, rows new, vectors old, vectors new)` it read from `file`.
    fn tally(&self, file: &str) -> (u64, u64, u64, u64) {
        // "hylla.db: 14 tables, 80 rows old, 62 rows new, 17 vectors old, 17 vectors new, 9 FTS queries"
        let prefix = format!("{file}: ");
        let tallies: Vec<&str> = self
            .printed
            .lines()
            .filter_map(|line| line.strip_prefix(prefix.as_str()))
            .filter(|rest| rest.contains(" tables, "))
            .collect();
        let [tally] = tallies.as_slice() else {
            panic!("{file} is not tallied once: {}", self.printed);
        };
        let counted = |unit: &str| -> u64 {
            let found: Vec<&str> = tally
                .split(", ")
                .filter_map(|field| field.strip_suffix(unit))
                .collect();
            let [count] = found.as_slice() else {
                panic!("the tally does not count{unit} once: {tally}");
            };
            count
                .parse()
                .unwrap_or_else(|_| panic!("not a count: {tally}"))
        };
        (
            counted(" rows old"),
            counted(" rows new"),
            counted(" vectors old"),
            counted(" vectors new"),
        )
    }
}

/// Runs the comparer the way it is run on real data.
fn compare(old: &Path, new: &Path) -> Verdict {
    let out = Command::new(env!("CARGO_BIN_EXE_compare_data_dirs"))
        .arg(old)
        .arg(new)
        .output()
        .expect("run compare_data_dirs");
    let printed = String::from_utf8(out.stdout).expect("the comparer prints UTF-8");
    assert!(
        out.stderr.is_empty(),
        "the comparer could not read a side: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut differences: Vec<String> = printed
        .lines()
        .filter_map(|line| line.strip_prefix("  DIFFERENT "))
        .map(str::to_owned)
        .collect();
    differences.sort();
    Verdict {
        exit: out.status.code(),
        differences,
        printed,
    }
}

/// The `CREATE` text of the vector table, read from the schema table alone:
/// stock SQLite misreads a table the replaced engine's index still covers,
/// and the schema table is never covered by it.
fn vector_table_ddl(db: &Path) -> String {
    Connection::open(db)
        .expect("raw connection")
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'node_embeddings'",
            (),
            |row| row.get(0),
        )
        .expect("the vector table")
}

/// Whether the corpus carries the replaced engine's vector index.
fn is_indexed(db: &Path) -> bool {
    Connection::open(db)
        .expect("raw connection")
        .query_row(
            "SELECT count(name) FROM sqlite_master WHERE name = 'node_embeddings_vec_idx'",
            (),
            |row| row.get::<_, i64>(0),
        )
        .expect("schema")
        == 1
}

/// Every line the comparer must print for a migrated corpus, sorted: the
/// objects the migration removes, the rebuilt table's new definition, the
/// untouched copy, and the integrity check stock SQLite cannot run while the
/// replaced engine's index is there. A row, a count or a vector that moved
/// would add a line.
fn expected_differences(old: &Path, new: &Path, corpus: &str) -> Vec<String> {
    let mut expected = vec![
        format!(
            "hylla.db: table node_embeddings changed: old {:?} new {:?}",
            Some(vector_table_ddl(&old.join("hylla.db"))),
            Some(vector_table_ddl(&new.join("hylla.db")))
        ),
        "hylla.db: node_embeddings.embedding type \"F32_BLOB(1536)\" became \"BLOB\"".to_owned(),
        "hylla.db.pre-sqlite: only in new".to_owned(),
    ];
    if is_indexed(&old.join("hylla.db")) {
        expected.extend(
            [
                "hylla.db: index node_embeddings_vec_idx only in old",
                "hylla.db: index node_embeddings_vec_idx_shadow_idx only in old",
                "hylla.db: table libsql_vector_meta_shadow only in old",
                "hylla.db: table node_embeddings_vec_idx_shadow only in old",
            ]
            .map(str::to_owned),
        );
        expected.push(format!(
            "hylla.db: integrity_check on old answered: the check could not run: old {}: \
             integrity_check: unknown function: libsql_vector_idx()",
            old.join("hylla.db").display()
        ));
    }
    if corpus == "corpus-exact" {
        // That fixture is a corpus alone; the comparer names the three other
        // databases of a data directory as absent from both sides.
        expected.extend(
            ["settings.db", "audit.db", "work.db"]
                .map(|file| format!("{file}: missing from old and new")),
        );
    }
    expected.sort();
    expected
}

/// Opens the corpus in `dir` and reads from it. A store migrates a legacy
/// corpus before its first operation, so the read is what migrates it, and it
/// is answered by the migrated corpus: the fixture's one artifact.
async fn migrate(dir: &Path) {
    let storage = SqliteStorage::open_local(dir.join("hylla.db"))
        .await
        .expect("the legacy corpus opens");
    let artifacts = Storage::list_artifacts(&storage)
        .await
        .expect("the first read is served");
    let ids: Vec<&str> = artifacts
        .iter()
        .map(|(artifact, _)| artifact.artifact_id.as_str())
        .collect();
    assert_eq!(ids, ["github.com/hylla-fixture/legacy-inventory"]);
}

#[test]
fn this_binary_runs_stock_sqlite_and_no_other_engine() {
    assert_stock_engine();
}

#[tokio::test]
async fn each_migrated_corpus_compares_equal_row_for_row_and_differs_only_in_what_was_dropped() {
    assert_stock_engine();
    for (corpus, dropped_rows) in CORPORA {
        let old = copy_of(&fixture(corpus));
        let new = copy_of(&fixture(corpus));
        migrate(new.path()).await;

        let verdict = compare(old.path(), new.path());
        // Shown with `--no-capture`: the comparer's own report.
        println!("{corpus}:\n{}", verdict.printed);
        assert_eq!(
            verdict.differences,
            expected_differences(old.path(), new.path(), corpus),
            "{corpus}: {}",
            verdict.printed
        );
        // 1 = differences, and nothing on either side was unreadable.
        assert_eq!(verdict.exit, Some(1), "{corpus}: {}", verdict.printed);

        let (rows_old, rows_new, vectors_old, vectors_new) = verdict.tally("hylla.db");
        assert_eq!(
            (vectors_old, vectors_new),
            (STORED_VECTORS, STORED_VECTORS),
            "{corpus}: {}",
            verdict.printed
        );
        assert_eq!(
            rows_old,
            rows_new + dropped_rows,
            "{corpus}: {}",
            verdict.printed
        );
        assert!(rows_new > STORED_VECTORS, "{corpus}: {}", verdict.printed);
    }
}

/// The migrated vectors are the ones the replaced engine recorded: same
/// identity, same window, same bytes by digest.
#[tokio::test]
async fn each_migrated_vector_has_the_digest_the_replaced_engine_recorded() {
    assert_stock_engine();
    let baseline: Json = serde_json::from_str(
        &std::fs::read_to_string(fixture("baseline.json")).expect("baseline.json"),
    )
    .expect("baseline JSON");
    for (corpus, _) in CORPORA {
        let dir = copy_of(&fixture(corpus));
        migrate(dir.path()).await;

        let conn = Connection::open(dir.path().join("hylla.db")).expect("raw connection");
        let stored: Vec<Json> = conn
            .prepare(
                "SELECT node_id, facet, version_start, version_end, embedding
                   FROM node_embeddings ORDER BY node_id, facet, version_start",
            )
            .expect("prepare")
            .query_map((), |row| {
                let embedding: Vec<u8> = row.get(4)?;
                Ok(serde_json::json!({
                    "node_id": row.get::<_, String>(0)?,
                    "facet": row.get::<_, String>(1)?,
                    "version_start": row.get::<_, i64>(2)?,
                    "version_end": row.get::<_, Option<i64>>(3)?,
                    "bytes": embedding.len(),
                    "sha256": Sha256::digest(&embedding)
                        .iter()
                        .map(|byte| format!("{byte:02x}"))
                        .collect::<String>(),
                }))
            })
            .expect("stored vectors")
            .collect::<Result<_, _>>()
            .expect("rows");
        let recorded = baseline["corpora"][corpus]["stored_vectors"]
            .as_array()
            .expect("recorded vectors");
        assert_eq!(recorded.len() as u64, STORED_VECTORS, "{corpus}");
        assert_eq!(&stored, recorded, "{corpus}");
    }
}

/// The comparison can fail: one stored byte flipped after the migration is
/// named as a changed row, so the clean verdict above is the rows agreeing and
/// not the comparer missing them.
#[tokio::test]
async fn a_vector_changed_after_the_migration_is_named_by_the_comparer() {
    assert_stock_engine();
    let old = copy_of(&fixture("data"));
    let new = copy_of(&fixture("data"));
    migrate(new.path()).await;
    // Counted from the rows the statement itself returned, so a flip that
    // matched nothing cannot make the comparer look blind.
    let flipped: Vec<i64> = Connection::open(new.path().join("hylla.db"))
        .expect("raw connection")
        .prepare(
            "UPDATE node_embeddings
                SET embedding = CAST(substr(embedding, 1, 6143) || x'5a' AS BLOB)
              WHERE rowid = (SELECT min(rowid) FROM node_embeddings)
                AND substr(embedding, 6144, 1) != x'5a'
          RETURNING rowid",
        )
        .expect("prepare the flip")
        .query_map((), |row| row.get(0))
        .expect("flip the last byte of one vector")
        .collect::<Result<_, _>>()
        .expect("flipped rows");
    assert_eq!(flipped.len(), 1, "the flip must change one stored vector");

    let verdict = compare(old.path(), new.path());
    let expected = expected_differences(old.path(), new.path(), "data");
    let unexpected: Vec<&String> = verdict
        .differences
        .iter()
        .filter(|line| !expected.contains(line))
        .collect();
    let [named] = unexpected.as_slice() else {
        panic!("exactly the flipped row is named: {}", verdict.printed);
    };
    assert!(
        named.starts_with("hylla.db: node_embeddings row [")
            && named.ends_with("] changed in embedding"),
        "{named}"
    );
}

/// Opens the settings database in `dir` through the production opener, which
/// runs the version ladder, and closes it again.
async fn open_settings(dir: &Path) {
    let path = Utf8PathBuf::from_path_buf(dir.join("settings.db")).expect("a UTF-8 path");
    drop(
        SettingsDb::open(&path)
            .await
            .expect("the legacy settings database opens"),
    );
}

/// The schema version the settings database in `dir` records.
fn settings_version(dir: &Path) -> i64 {
    Connection::open(dir.join("settings.db"))
        .expect("raw connection")
        .query_row("PRAGMA user_version", (), |row| row.get(0))
        .expect("user_version")
}

/// The settings database the replaced engine wrote opens on stock SQLite at
/// the schema today's build writes, and every row, schema object and compared
/// pragma in it is what the replaced engine left.
#[tokio::test]
async fn the_legacy_settings_database_reaches_todays_schema_and_compares_equal() {
    assert_stock_engine();
    let old = data_dir();
    let new = data_dir();
    open_settings(new.path()).await;
    assert_eq!(settings_version(new.path()), hylla_settings::SCHEMA_VERSION);

    let verdict = compare(old.path(), new.path());
    println!("settings:\n{}", verdict.printed);
    assert_eq!(
        verdict.differences,
        Vec::<String>::new(),
        "{}",
        verdict.printed
    );
    // 0 = identical, and nothing on either side was unreadable.
    assert_eq!(verdict.exit, Some(0), "{}", verdict.printed);
    let (rows_old, rows_new, ..) = verdict.tally("settings.db");
    assert_eq!(rows_old, rows_new, "{}", verdict.printed);
    // The fixture carries the shipped seeds, so an empty read cannot pass.
    assert!(rows_new > 0, "{}", verdict.printed);
}

/// The comparison can fail on the settings database too: one stored value
/// changed after the open is named as a changed row.
#[tokio::test]
async fn a_setting_changed_after_the_open_is_named_by_the_comparer() {
    assert_stock_engine();
    let old = data_dir();
    let new = data_dir();
    open_settings(new.path()).await;
    // Counted from the rows the statement itself returned, so a change that
    // matched nothing cannot make the comparer look blind.
    let changed: Vec<String> = Connection::open(new.path().join("settings.db"))
        .expect("raw connection")
        .prepare(
            "UPDATE settings SET value = '{\"name\":\"changed\"}'
              WHERE key = 'fixture.theme' AND value != '{\"name\":\"changed\"}'
          RETURNING key",
        )
        .expect("prepare the change")
        .query_map((), |row| row.get(0))
        .expect("change one setting")
        .collect::<Result<_, _>>()
        .expect("changed rows");
    assert_eq!(changed, ["fixture.theme"]);

    let verdict = compare(old.path(), new.path());
    let [named] = verdict.differences.as_slice() else {
        panic!("exactly the changed row is named: {}", verdict.printed);
    };
    assert!(
        named.starts_with("settings.db: settings row [") && named.ends_with("] changed in value"),
        "{named}"
    );
    assert_eq!(verdict.exit, Some(1), "{}", verdict.printed);
}

/// The schema version the database `file` in `dir` records.
fn user_version(dir: &Path, file: &str) -> i64 {
    Connection::open(dir.join(file))
        .expect("raw connection")
        .query_row("PRAGMA user_version", (), |row| row.get(0))
        .expect("user_version")
}

/// Opens the audit database in `dir` through the production opener, which runs
/// the version ladder.
async fn open_audit(dir: &Path) -> hylla_audit::AuditDb {
    let path = Utf8PathBuf::from_path_buf(dir.join("audit.db")).expect("a UTF-8 path");
    hylla_audit::AuditDb::open(&path)
        .await
        .expect("the legacy audit database opens")
}

/// The audit database the replaced engine wrote opens on stock SQLite at the
/// schema today's build writes, serves the run it holds through today's reads,
/// and every row, schema object and compared pragma in it is what the replaced
/// engine left.
#[tokio::test]
async fn the_legacy_audit_database_reaches_todays_schema_serves_its_run_and_compares_equal() {
    assert_stock_engine();
    let old = data_dir();
    let new = data_dir();
    let db = open_audit(new.path()).await;
    assert_eq!(
        user_version(new.path(), "audit.db"),
        hylla_audit::SCHEMA_VERSION
    );

    // What the fixture's writer promoted, as today's reads serve it.
    let run = db
        .run("fixture-run")
        .await
        .expect("read")
        .expect("the fixture's run");
    assert_eq!(
        run,
        hylla_audit::RunMeta {
            run_id: "fixture-run".into(),
            workflow_id: Some("fixture-flow".into()),
            agent_id: "summarizer".into(),
            run_kind: "enrichment".into(),
            step_key: Some("summarize".into()),
            harness: "claude".into(),
            model: "fixture-model".into(),
            started_ms: 1_700_000_000_000,
            ended_ms: Some(1_700_000_004_000),
            outcome: "ok".into(),
            usage_json: r#"{"in":120,"out":48}"#.into(),
            transcript_xxh64: "0123456789abcdef".into(),
            applied_deny_json: None,
            failure_detail: None,
            workflow_run_id: None,
            output_bytes: None,
        }
    );
    let calls = db.tool_calls("fixture-run", None).await.expect("calls");
    assert!(!calls.truncated);
    let digests: Vec<(i64, &str, i64)> = calls
        .items
        .iter()
        .map(|call| (call.seq, call.result_digest.as_str(), call.result_bytes))
        .collect();
    assert_eq!(
        digests,
        [
            (0, "digest-0", 100),
            (1, "digest-1", 101),
            (2, "digest-2", 102)
        ]
    );
    assert_eq!(
        db.workflow_audit("fixture-workflow-run")
            .await
            .expect("read")
            .map(|audit| audit.report_json),
        Some(r#"{"findings":[]}"#.to_owned())
    );
    drop(db);

    let verdict = compare(old.path(), new.path());
    println!("audit:\n{}", verdict.printed);
    assert_eq!(
        verdict.differences,
        Vec::<String>::new(),
        "{}",
        verdict.printed
    );
    // 0 = identical, and nothing on either side was unreadable.
    assert_eq!(verdict.exit, Some(0), "{}", verdict.printed);
    let (rows_old, rows_new, ..) = verdict.tally("audit.db");
    assert_eq!(rows_old, rows_new, "{}", verdict.printed);
    // One run, three calls, one contribution, one report: an empty read cannot pass.
    assert_eq!(rows_new, 6, "{}", verdict.printed);
}

/// The comparison can fail on the audit database too: one stored value changed
/// after the open is named as a changed row.
#[tokio::test]
async fn an_audit_row_changed_after_the_open_is_named_by_the_comparer() {
    assert_stock_engine();
    let old = data_dir();
    let new = data_dir();
    drop(open_audit(new.path()).await);
    // Counted from the rows the statement itself returned, so a change that
    // matched nothing cannot make the comparer look blind.
    let changed: Vec<String> = Connection::open(new.path().join("audit.db"))
        .expect("raw connection")
        .prepare(
            "UPDATE runs SET outcome = 'changed'
              WHERE run_id = 'fixture-run' AND outcome != 'changed'
          RETURNING run_id",
        )
        .expect("prepare the change")
        .query_map((), |row| row.get(0))
        .expect("change one run")
        .collect::<Result<_, _>>()
        .expect("changed rows");
    assert_eq!(changed, ["fixture-run"]);

    let verdict = compare(old.path(), new.path());
    let [named] = verdict.differences.as_slice() else {
        panic!("exactly the changed row is named: {}", verdict.printed);
    };
    assert!(
        named.starts_with("audit.db: runs row [") && named.ends_with("] changed in outcome"),
        "{named}"
    );
    assert_eq!(verdict.exit, Some(1), "{}", verdict.printed);
}

/// One open board card as the file itself holds it: `(id, uuid, author, title,
/// column, body)`, read from the row's stored payload.
type StoredCard = (String, String, String, String, String, String);

/// Every open card in the work database of `dir`, read from the file's own
/// rows and never through the work graph, ordered by id.
fn stored_cards(dir: &Path) -> Vec<StoredCard> {
    let rows: Vec<(String, String)> = Connection::open(dir.join("work.db"))
        .expect("raw connection")
        .prepare(
            "SELECT node_id, content FROM nodes
              WHERE kind = 'work.card' AND version_end IS NULL ORDER BY node_id",
        )
        .expect("prepare")
        .query_map((), |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("stored cards")
        .collect::<Result<_, _>>()
        .expect("rows");
    rows.into_iter()
        .map(|(id, content)| {
            let payload: Json = serde_json::from_str(&content).expect("a card's payload is JSON");
            let field = |name: &str| {
                payload[name]
                    .as_str()
                    .unwrap_or_else(|| panic!("{id}: no {name} in {content}"))
                    .to_owned()
            };
            (
                id.clone(),
                field("uuid"),
                field("author"),
                field("title"),
                field("column"),
                field("body"),
            )
        })
        .collect()
}

/// Opens the work database in `dir` the way the work graph opens it: the
/// corpus adapter, then the graph over it.
async fn open_work(dir: &Path) -> hylla_work::WorkGraph {
    let storage: std::sync::Arc<dyn Storage> = std::sync::Arc::new(
        SqliteStorage::open_local(dir.join("work.db"))
            .await
            .expect("the legacy work database opens"),
    );
    hylla_work::WorkGraph::from_storage(storage)
        .await
        .expect("the work graph opens over it")
}

/// The work database the replaced engine wrote opens on stock SQLite and
/// serves every card it holds, equal by id to the file's own rows; a moved
/// card keeps both of its versions; and every row, schema object and compared
/// pragma in the file is what the replaced engine left.
#[tokio::test]
async fn the_legacy_work_database_serves_every_card_equal_by_id_and_compares_equal() {
    assert_stock_engine();
    let old = data_dir();
    let new = data_dir();
    let stored = stored_cards(old.path());
    let ids: Vec<&str> = stored.iter().map(|card| card.0.as_str()).collect();
    assert_eq!(
        ids,
        [
            "hylla.work@main/card/drop-ann-index",
            "hylla.work@main/card/keep-backups",
            "hylla.work@main/card/prove-sqlite",
        ]
    );

    let work = open_work(new.path()).await;
    let mut served: Vec<StoredCard> = work
        .nodes_of(hylla_work::WorkNodeKind::Card)
        .await
        .expect("the board's cards")
        .into_iter()
        .map(|card| {
            (
                card.id.as_str().to_owned(),
                card.uuid.to_string(),
                card.author.as_str().to_owned(),
                card.title.expect("a card has a title"),
                card.column.expect("a card has a column"),
                card.body,
            )
        })
        .collect();
    served.sort();
    assert_eq!(served, stored);

    // The moved card is served with the column it moved from and the one it
    // moved to, oldest first.
    let moved = work
        .id_for(hylla_work::WorkNodeKind::Card, "prove-sqlite")
        .expect("id");
    let columns: Vec<Option<String>> = work
        .history(&moved)
        .await
        .expect("history")
        .into_iter()
        .map(|version| version.node.column)
        .collect();
    assert_eq!(columns, [Some("doing".to_owned()), Some("done".to_owned())]);
    drop(work);

    let verdict = compare(old.path(), new.path());
    println!("work:\n{}", verdict.printed);
    assert_eq!(
        verdict.differences,
        Vec::<String>::new(),
        "{}",
        verdict.printed
    );
    // 0 = identical, and nothing on either side was unreadable.
    assert_eq!(verdict.exit, Some(0), "{}", verdict.printed);
    let (rows_old, rows_new, ..) = verdict.tally("work.db");
    assert_eq!(rows_old, rows_new, "{}", verdict.printed);
    assert!(rows_new > 0, "{}", verdict.printed);
}

/// The comparison can fail on the work database too: one card changed after
/// the open is named as a changed row.
#[tokio::test]
async fn a_card_changed_after_the_open_is_named_by_the_comparer() {
    assert_stock_engine();
    let old = data_dir();
    let new = data_dir();
    drop(open_work(new.path()).await);
    // Counted from the rows the statement itself returned, so a change that
    // matched nothing cannot make the comparer look blind.
    let changed: Vec<String> = Connection::open(new.path().join("work.db"))
        .expect("raw connection")
        .prepare(
            "UPDATE nodes SET content = replace(content, '\"todo\"', '\"lost\"')
              WHERE node_id = 'hylla.work@main/card/keep-backups'
                AND content LIKE '%\"todo\"%'
          RETURNING node_id",
        )
        .expect("prepare the change")
        .query_map((), |row| row.get(0))
        .expect("change one card")
        .collect::<Result<_, _>>()
        .expect("changed rows");
    assert_eq!(changed, ["hylla.work@main/card/keep-backups"]);

    let verdict = compare(old.path(), new.path());
    assert!(
        verdict.differences.iter().any(|line| {
            line.starts_with("work.db: nodes row [") && line.ends_with("] changed in content")
        }),
        "the changed card is named: {}",
        verdict.printed
    );
    assert_eq!(verdict.exit, Some(1), "{}", verdict.printed);
}
