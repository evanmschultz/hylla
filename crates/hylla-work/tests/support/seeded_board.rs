//! A file-backed board of a chosen size, made in seconds, and the counts that say
//! what a `work.db` holds.
//!
//! Each real call costs more as a board grows, so a board of thousands of cards
//! made through them would not fit in a test's time. [`seed_in_bulk`] writes the
//! same rows in one SQLite transaction instead: every row is a copy of one a real
//! call wrote on a small template board, and each write keeps its own snapshot, in
//! the order [`seed_through_real_calls`] makes them. The `nodes` triggers then fill
//! the full-text index and the `snapshots` table as they do for a real write, and the
//! production read that settles the board rebuilds the receipt and recipient routes.
//! `seeded_board_matches_the_real_calls` holds the two builders to the same rows.
//! Each row's version uuid and times are fixed ([`seeded_uuid`], [`SEED_TIME`]), so
//! a seeded board holds the same words in its keyword index on every run.

use std::collections::{BTreeMap, BTreeSet};

use camino::{Utf8Path, Utf8PathBuf};
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{NodeId, Snapshot};
use hylla_settings::SettingsDb;
use hylla_test_support::board_format::{BoardFormat, DEFAULT_BOARD_FORMAT, prepare_board_file};
use hylla_test_support::rows::open_sql;
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewWorkNode, ReceiptStage, WorkEdgeKind, WorkGraph,
    WorkNodeKind, board_columns,
};
use rusqlite::types::Value;

/// Who writes every seeded card and comment, and so who may edit them.
pub const WRITER: &str = "writer";
/// Whom every addressed comment names, and who receipts it.
pub const RECIPIENT: &str = "orch";
pub const CARD_BODY: &str = "a card body of ordinary length, a sentence or two about the work.";
pub const COMMENT_BODY: &str = "a remark of ordinary length on the card.";

/// What a seeded board holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardShape {
    /// Each column and how many cards it holds. Cards are written one column after
    /// another in turn, so every column's history is spread over the whole board.
    pub columns: Vec<(String, usize)>,
    /// Comments on each card that name no one.
    pub plain_comments: usize,
    /// Comments on each card that name [`RECIPIENT`], each with a Delivered and a
    /// Received receipt, as the channel and `hylla_card_ack` write them.
    pub addressed_comments: usize,
}

impl BoardShape {
    pub fn cards(&self) -> usize {
        self.columns.iter().map(|(_, n)| n).sum()
    }

    /// The column of each card, in the order the cards are written.
    fn card_columns(&self) -> Vec<&str> {
        let mut left: Vec<(&str, usize)> = self
            .columns
            .iter()
            .map(|(name, n)| (name.as_str(), *n))
            .collect();
        let mut order = Vec::with_capacity(self.cards());
        while order.len() < self.cards() {
            for (name, n) in &mut left {
                if *n > 0 {
                    *n -= 1;
                    order.push(*name);
                }
            }
        }
        order
    }
}

pub fn card_key(index: usize) -> String {
    format!("seed-{index:05}")
}

pub fn card_title(index: usize) -> String {
    format!("Seeded card {index:05}")
}

pub fn plain_key(card: usize, n: usize) -> String {
    format!("seed-{card:05}-p{n}")
}

fn addressed_key(card: usize, n: usize) -> String {
    format!("seed-{card:05}-a{n}")
}

pub fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

pub fn author(name: &str) -> Author {
    Author::new(name).expect("author")
}

/// A board on its own files, opened the way the app opens it.
pub struct SeededBoard {
    pub dir: tempfile::TempDir,
    pub path: Utf8PathBuf,
    pub work: WorkGraph,
    pub settings: SettingsDb,
    /// Every card's id, in the order the cards were written.
    pub cards: Vec<NodeId>,
}

async fn open(dir: tempfile::TempDir) -> SeededBoard {
    open_as(dir, DEFAULT_BOARD_FORMAT).await
}

/// The board in `dir`, made in `format` when it is not there yet.
async fn open_as(dir: tempfile::TempDir, format: BoardFormat) -> SeededBoard {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    if !path.exists() {
        prepare_board_file(path.as_std_path(), format).expect("board file");
    }
    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work.db");
    assert_eq!(work.format(), format, "the board's format");
    let settings = SettingsDb::open(path.with_file_name("settings.db"))
        .await
        .expect("open settings.db");
    SeededBoard {
        dir,
        path,
        work,
        settings,
        cards: Vec::new(),
    }
}

/// The read every serve makes first, which brings the receipt and recipient
/// routes up to date, so a measured read or write never pays for that backfill.
pub async fn settle(work: &WorkGraph) {
    let at = work.high_water().await.expect("high water");
    work.recipient_ids_at(&[RECIPIENT.to_owned()], at)
        .await
        .expect("settling read");
}

async fn declared(settings: &SettingsDb) -> DeclaredColumns {
    board_columns(settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared columns")
}

/// `shape`, written one real call at a time. Slow past a few dozen cards.
pub async fn seed_through_real_calls(shape: &BoardShape) -> SeededBoard {
    let mut board = open(tempfile::tempdir().expect("tempdir")).await;
    board.cards = write_through_real_calls(&board.work, &board.settings, shape).await;
    settle(&board.work).await;
    board
}

async fn write_through_real_calls(
    work: &WorkGraph,
    settings: &SettingsDb,
    shape: &BoardShape,
) -> Vec<NodeId> {
    let declared = declared(settings).await;
    let writer = author(WRITER);
    let recipient = author(RECIPIENT);
    let mut cards = Vec::with_capacity(shape.cards());
    for (index, column) in shape.card_columns().into_iter().enumerate() {
        let card = work
            .create_card(
                NewCard {
                    key: card_key(index),
                    author: writer.clone(),
                    title: card_title(index),
                    column: column.to_owned(),
                    body: CARD_BODY.to_owned(),
                    to: Vec::new(),
                },
                &declared,
            )
            .await
            .expect("card");
        let comment = |key: String, to: Vec<String>| NewWorkNode {
            kind: WorkNodeKind::Comment,
            key,
            author: writer.clone(),
            body: COMMENT_BODY.to_owned(),
            to,
        };
        for n in 0..shape.plain_comments {
            work.create(
                comment(plain_key(index, n), Vec::new()),
                &[(WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .expect("plain comment");
        }
        for n in 0..shape.addressed_comments {
            let item = work
                .create(
                    comment(addressed_key(index, n), vec![RECIPIENT.to_owned()]),
                    &[(WorkEdgeKind::On, card.id.clone())],
                )
                .await
                .expect("addressed comment");
            work.record_receipts(
                std::slice::from_ref(&item.id),
                &recipient,
                ReceiptStage::Delivered,
            )
            .await
            .expect("delivered");
            work.record_receipt(&item.id, &recipient, ReceiptStage::Received)
                .await
                .expect("received");
        }
        cards.push(card.id);
    }
    cards
}

/// Every time a seeded row keeps. A clock time would put a different word in
/// the Legacy keyword index on every run, and a word that begins like a typed
/// search term would make that search read every row holding it. No word of it
/// begins with `0`.
pub const SEED_TIME: &str = "2026-11-12T09:30:15.123456789Z";

/// A version uuid for the seeded row `ordinal`, the same on every run, so the
/// rows a keyword search reads are the same on every run.
///
/// The Legacy keyword index splits a uuid into five words at its dashes. Each
/// word here begins with a digit from 1 to f: the third with the version `4`,
/// the fourth with the variant `8` to `b`, and the other three with a digit the
/// mix below never lets be `0`. Every seeded key, title and number begins its
/// digits with `0` (`seed-00042`), so no uuid word begins like one.
///
/// `ordinal` goes through a bijective mix whose 64 bits are all written, after
/// the leading digits, in the first four words, so distinct ordinals get
/// distinct uuids; a second mix fills the leading digits and the last word, so
/// the words begin as a random uuid's do, apart from never with `0`.
pub fn seeded_uuid(ordinal: u64) -> String {
    fn mix(mut z: u64) -> u64 {
        z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    // A hex digit from 1 to f.
    let lead = |bits: u64| (bits % 15) + 1;
    let unique = mix(ordinal);
    let filler = mix(unique);
    let uuid = format!(
        "{:x}{:07x}-{:x}{:03x}-4{:03x}-{:x}{:03x}-{:x}{:011x}",
        lead(filler >> 60),
        unique & 0x0fff_ffff,
        lead((filler >> 56) & 0xf),
        (unique >> 28) & 0xfff,
        (unique >> 40) & 0xfff,
        8 + ((filler >> 54) & 0x3),
        (unique >> 52) & 0xfff,
        lead((filler >> 44) & 0xf),
        filler & 0xfff_ffff_ffff,
    );
    debug_assert!(uuid::Uuid::parse_str(&uuid).is_ok_and(|u| u.get_version_num() == 4));
    uuid
}

/// One stored row: every column but its own `uuid`, which the table mints.
#[derive(Clone)]
struct Row(Vec<(String, Value)>);

impl Row {
    fn get(&self, column: &str) -> &Value {
        &self
            .0
            .iter()
            .find(|(name, _)| name == column)
            .unwrap_or_else(|| panic!("no column {column}"))
            .1
    }

    fn text(&self, column: &str) -> &str {
        match self.get(column) {
            Value::Text(text) => text,
            other => panic!("{column} is {other:?}"),
        }
    }

    fn set(&mut self, column: &str, value: Value) {
        self.0
            .iter_mut()
            .find(|(name, _)| name == column)
            .unwrap_or_else(|| panic!("no column {column}"))
            .1 = value;
    }

    /// This row with its JSON `content` changed by `edit`, the version uuid
    /// [`seeded_uuid`] gives `ordinal` in it, and [`SEED_TIME`] for every time
    /// it keeps.
    fn with_content(&self, ordinal: u64, edit: impl FnOnce(&mut serde_json::Value)) -> Row {
        let mut row = self.clone();
        let mut content: serde_json::Value =
            serde_json::from_str(self.text("content")).expect("content json");
        content["uuid"] = serde_json::json!(seeded_uuid(ordinal));
        // The times `without_times` leaves out are the only ones a row keeps:
        // the oracle test compares every other field with a real write's.
        if content
            .get("sent_at")
            .is_some_and(serde_json::Value::is_string)
        {
            content["sent_at"] = serde_json::json!(SEED_TIME);
        }
        if let Some(receipt) = content.get_mut("receipt").and_then(|r| r.as_object_mut())
            && receipt.contains_key("at")
        {
            receipt.insert("at".to_owned(), serde_json::json!(SEED_TIME));
        }
        edit(&mut content);
        row.set("content", Value::Text(content.to_string()));
        row
    }
}

fn read_rows(conn: &rusqlite::Connection, sql: &str, params: &[&str]) -> Vec<Row> {
    let mut statement = conn.prepare(sql).expect("template read");
    let names: Vec<String> = statement.column_names().map(str::to_owned).collect();
    statement
        .query_map(rusqlite::params_from_iter(params), |r| {
            let mut row = Vec::new();
            for (i, name) in names.iter().enumerate() {
                if name != "uuid" {
                    row.push((name.clone(), r.get::<_, Value>(i)?));
                }
            }
            Ok(Row(row))
        })
        .expect("template rows")
        .map(|row| row.expect("template row"))
        .collect()
}

fn one_row(conn: &rusqlite::Connection, sql: &str, params: &[&str]) -> Row {
    let mut rows = read_rows(conn, sql, params);
    assert_eq!(rows.len(), 1, "one template row for {sql} {params:?}");
    rows.remove(0)
}

fn insert(tx: &rusqlite::Transaction<'_>, table: &str, row: &Row) {
    let columns: Vec<&str> = row.0.iter().map(|(name, _)| name.as_str()).collect();
    let (names, marks) = (columns.join(","), vec!["?"; columns.len()].join(","));
    let sql = format!("INSERT INTO {table} ({names}) VALUES ({marks})");
    tx.prepare_cached(&sql)
        .expect("insert statement")
        .execute(rusqlite::params_from_iter(row.0.iter().map(|(_, v)| v)))
        .unwrap_or_else(|error| panic!("insert into {table}: {error}"));
}

/// The rows one real write of each kind leaves, read off a one-card board.
struct Templates {
    card: Row,
    column: Row,
    plain: Row,
    addressed: Row,
    delivered: Row,
    received: Row,
    on: Row,
    receipt_of: Row,
    /// The id rule of [`WorkGraph::id_for`], on the template's own graph.
    ids: WorkGraph,
    _dir: tempfile::TempDir,
}

async fn templates() -> Templates {
    let shape = BoardShape {
        columns: vec![("backlog".to_owned(), 1)],
        plain_comments: 1,
        addressed_comments: 1,
    };
    let board = seed_through_real_calls(&shape).await;
    let ids = board.work;
    let id = |kind, key: &str| ids.id_for(kind, key).expect("id").as_str().to_owned();
    let card_id = id(WorkNodeKind::Card, &card_key(0));
    let addressed_id = id(WorkNodeKind::Comment, &addressed_key(0, 0));
    let conn = rusqlite::Connection::open(board.path.as_std_path()).expect("template file");
    let node = |id: &str| one_row(&conn, "SELECT * FROM nodes WHERE node_id = ?1", &[id]);
    let edge = |from: &str| one_row(&conn, "SELECT * FROM edges WHERE from_id = ?1", &[from]);
    let delivered_id = id(
        WorkNodeKind::Receipt,
        &receipt_key(&addressed_id, ReceiptStage::Delivered),
    );
    let received_id = id(
        WorkNodeKind::Receipt,
        &receipt_key(&addressed_id, ReceiptStage::Received),
    );
    let templates = Templates {
        card: node(&card_id),
        column: node(&id(WorkNodeKind::Column, "column-backlog")),
        plain: node(&id(WorkNodeKind::Comment, &plain_key(0, 0))),
        addressed: node(&addressed_id),
        delivered: node(&delivered_id),
        received: node(&received_id),
        on: edge(&addressed_id),
        receipt_of: edge(&delivered_id),
        ids,
        _dir: board.dir,
    };
    // Every row this copies is named by its key, so a template whose name were
    // something else would copy the wrong name onto every seeded row.
    assert_eq!(templates.card.text("name"), card_key(0));
    assert_eq!(templates.plain.text("name"), plain_key(0, 0));
    assert_eq!(templates.column.text("name"), "column-backlog");
    templates
}

/// The key [`WorkGraph::record_receipt`] gives `item`'s receipt from [`RECIPIENT`].
/// The template board holds this rule to the real one: a key built otherwise names
/// no template row.
fn receipt_key(item: &str, stage: ReceiptStage) -> String {
    let part = |s: &str| {
        s.replace('%', "%25")
            .replace('/', "%2F")
            .replace('.', "%2E")
    };
    format!(
        "{}.{}.{}",
        part(item),
        part(RECIPIENT),
        part(stage.as_str())
    )
}

/// Writes `shape` in one transaction, as [`seed_through_real_calls`] would have.
/// The board is empty and closed while this writes, and opened after.
fn write_in_bulk(path: &Utf8Path, shape: &BoardShape, t: &Templates) -> Vec<NodeId> {
    let mut conn = rusqlite::Connection::open(path.as_std_path()).expect("work.db");
    // A cache that holds the whole board keeps its pages off the log until commit.
    conn.execute_batch("PRAGMA cache_size = -262144; PRAGMA temp_store = MEMORY")
        .expect("seeding cache");
    let tx = conn.transaction().expect("bulk transaction");
    // Each real write lands one committed snapshot past the last.
    let mut writes: i64 = 0;
    let next = |writes: &mut i64| {
        *writes += 1;
        Snapshot::committed(*writes).expect("snapshot").value()
    };
    let id = |kind, key: &str| t.ids.id_for(kind, key).expect("id");
    let at = |row: &mut Row, start: i64| row.set("snapshot_start", Value::Integer(start));
    // Each write's snapshot is its own, and a card write's column row is its
    // second row, so each row's ordinal is its own.
    let ordinal =
        |start: i64, second: bool| u64::try_from(start).expect("snapshot") * 2 + u64::from(second);
    let mut column_opened: BTreeMap<&str, i64> = BTreeMap::new();
    let mut cards = Vec::with_capacity(shape.cards());
    for (index, column) in shape.card_columns().into_iter().enumerate() {
        let s = next(&mut writes);
        let card_id = id(WorkNodeKind::Card, &card_key(index));
        let mut card = t.card.with_content(ordinal(s, false), |c| {
            c["title"] = serde_json::json!(card_title(index));
            c["column"] = serde_json::json!(column);
        });
        card.set("node_id", Value::Text(card_id.as_str().to_owned()));
        card.set("name", Value::Text(card_key(index)));
        at(&mut card, s);
        insert(&tx, "nodes", &card);
        // A card write closes its column's open version and opens the next.
        let column_key = format!("column-{column}");
        let column_id = id(WorkNodeKind::Column, &column_key);
        // The scope columns lead the primary key, so naming them makes this one
        // probe; without them each close scans every row written so far.
        if let Some(opened) = column_opened.insert(column, s) {
            let closed = tx
                .prepare_cached(
                    "UPDATE nodes SET snapshot_end = ?1 WHERE scope_kind = ?2 AND artifact_id = ?3 \
                     AND branch = ?4 AND node_id = ?5 AND snapshot_start = ?6",
                )
                .expect("close statement")
                .execute(rusqlite::params![
                    s,
                    t.column.get("scope_kind"),
                    t.column.get("artifact_id"),
                    t.column.get("branch"),
                    column_id.as_str(),
                    opened
                ])
                .expect("close the column version");
            assert_eq!(closed, 1, "one open column version to close");
        }
        let mut column_row = t.column.with_content(ordinal(s, true), |c| {
            c["body"] = serde_json::json!(column);
        });
        column_row.set("node_id", Value::Text(column_id.as_str().to_owned()));
        column_row.set("name", Value::Text(column_key));
        at(&mut column_row, s);
        insert(&tx, "nodes", &column_row);

        let on_card = |writes: &mut i64, template: &Row, key: String| {
            let s = next(writes);
            let comment_id = id(WorkNodeKind::Comment, &key);
            let mut comment = template.with_content(ordinal(s, false), |_| {});
            comment.set("node_id", Value::Text(comment_id.as_str().to_owned()));
            comment.set("name", Value::Text(key));
            at(&mut comment, s);
            insert(&tx, "nodes", &comment);
            let mut edge = t.on.clone();
            edge.set("from_id", Value::Text(comment_id.as_str().to_owned()));
            edge.set("to_id", Value::Text(card_id.as_str().to_owned()));
            at(&mut edge, s);
            insert(&tx, "edges", &edge);
            comment_id
        };
        for n in 0..shape.plain_comments {
            on_card(&mut writes, &t.plain, plain_key(index, n));
        }
        for n in 0..shape.addressed_comments {
            let item = on_card(&mut writes, &t.addressed, addressed_key(index, n));
            for (stage, template) in [
                (ReceiptStage::Delivered, &t.delivered),
                (ReceiptStage::Received, &t.received),
            ] {
                let s = next(&mut writes);
                let key = receipt_key(item.as_str(), stage);
                let receipt = id(WorkNodeKind::Receipt, &key).as_str().to_owned();
                let mut row = template.with_content(ordinal(s, false), |_| {});
                row.set("node_id", Value::Text(receipt.clone()));
                row.set("name", Value::Text(key));
                at(&mut row, s);
                insert(&tx, "nodes", &row);
                let mut edge = t.receipt_of.clone();
                edge.set("from_id", Value::Text(receipt));
                edge.set("to_id", Value::Text(item.as_str().to_owned()));
                at(&mut edge, s);
                insert(&tx, "edges", &edge);
            }
        }
        cards.push(card_id);
    }
    // Every write moves the artifact's mutation epoch on by one.
    tx.execute(
        "INSERT INTO artifact_mutation_epochs (artifact_id, branch, epoch) VALUES ('hylla.work', 'main', ?1)
         ON CONFLICT (artifact_id, branch) DO UPDATE SET epoch = excluded.epoch",
        [writes],
    )
    .expect("mutation epoch");
    tx.commit().expect("bulk commit");
    cards
}

/// `shape` on a new board in one transaction, opened and settled the way the app
/// opens one, so the first measured call pays only for itself.
pub async fn seed_in_bulk(shape: &BoardShape) -> SeededBoard {
    seed_in_bulk_as(shape, DEFAULT_BOARD_FORMAT).await
}

/// [`seed_in_bulk`] on a board file of `format`. The rows are the same in
/// either; the `nodes` triggers fill each format's own keyword index.
pub async fn seed_in_bulk_as(shape: &BoardShape, format: BoardFormat) -> SeededBoard {
    let templates = templates().await;
    let dir = tempfile::tempdir().expect("tempdir");
    // The production open makes the schema; the bulk write then lands on a closed file.
    let schema = open_as(dir, format).await;
    let (dir, path) = (schema.dir, schema.path);
    drop(schema.work);
    drop(schema.settings);
    let cards = write_in_bulk(&path, shape, &templates);
    let mut board = open_as(dir, format).await;
    board.cards = cards;
    settle(&board.work).await;
    board
}

/// `board` closed, changed by `edit` on a plain connection, and opened and
/// settled again as the app opens it, so no read the graph kept sees the old rows.
pub async fn edited(board: SeededBoard, edit: impl FnOnce(&rusqlite::Connection)) -> SeededBoard {
    let format = board.work.format();
    let SeededBoard {
        dir,
        path,
        work,
        settings,
        cards,
    } = board;
    drop(work);
    drop(settings);
    let conn = rusqlite::Connection::open(path.as_std_path()).expect("work.db");
    edit(&conn);
    drop(conn);
    let mut board = open_as(dir, format).await;
    board.cards = cards;
    settle(&board.work).await;
    board
}

/// What a `work.db` holds, read with a plain connection after a full checkpoint.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BoardStats {
    pub file_bytes: u64,
    pub page_size: i64,
    pub page_count: i64,
    pub freelist_count: i64,
    /// Rows in each table, by name.
    pub table_rows: BTreeMap<String, i64>,
    /// `(page bytes, payload bytes)` of each table and index, from `dbstat`.
    pub object_bytes: BTreeMap<String, (i64, i64)>,
    /// `(page bytes, payload bytes)` of each table with its indexes, and of each
    /// virtual table with its shadow tables.
    pub table_bytes: BTreeMap<String, (i64, i64)>,
    /// `(rows, open rows, content bytes)` of each node kind.
    pub kinds: BTreeMap<String, (i64, i64, i64)>,
    /// `(rows, open rows)` of each edge relation.
    pub relations: BTreeMap<String, (i64, i64)>,
}

impl BoardStats {
    pub fn read(path: &Utf8Path) -> Self {
        let conn = rusqlite::Connection::open(path.as_std_path()).expect("plain connection");
        let (busy, _, _): (i64, i64, i64) = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .expect("checkpoint");
        assert_eq!(busy, 0, "a full checkpoint, so the file holds every write");
        let pragma = |name: &str| -> i64 {
            conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
                .expect("pragma")
        };
        // The Compact word list is a view of `board_text` and holds no row of
        // its own, so it is not counted twice.
        let tables: Vec<String> = conn
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = 'table' \
                 AND name <> 'board_text_vocab' ORDER BY name",
            )
            .expect("tables")
            .query_map([], |r| r.get(0))
            .expect("tables")
            .map(|name| name.expect("table name"))
            .collect();
        let table_rows = tables
            .into_iter()
            .map(|name| {
                let rows = conn
                    .query_row(&format!("SELECT count(*) FROM \"{name}\""), [], |r| {
                        r.get(0)
                    })
                    .expect("row count");
                (name, rows)
            })
            .collect();
        let grouped = |sql: &str| -> Vec<(String, i64, i64, i64)> {
            conn.prepare(sql)
                .expect("grouped read")
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, Option<i64>>(2)?.unwrap_or(0),
                        r.get::<_, Option<i64>>(3)?.unwrap_or(0),
                    ))
                })
                .expect("grouped rows")
                .map(|row| row.expect("grouped row"))
                .collect()
        };
        let object_bytes: BTreeMap<String, (i64, i64)> =
            grouped("SELECT name, sum(pgsize), sum(payload), 0 FROM dbstat GROUP BY name")
                .into_iter()
                .map(|(name, pages, payload, _)| (name, (pages, payload)))
                .collect();
        let owners: BTreeMap<String, String> = conn
            .prepare("SELECT name, tbl_name FROM sqlite_master WHERE type IN ('table', 'index')")
            .expect("owners")
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .expect("owners")
            .map(|row| row.expect("owner"))
            .collect();
        let virtual_tables: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND sql LIKE 'CREATE VIRTUAL TABLE%'")
            .expect("virtual tables")
            .query_map([], |r| r.get(0))
            .expect("virtual tables")
            .map(|name| name.expect("virtual table"))
            .collect();
        let mut table_bytes: BTreeMap<String, (i64, i64)> = BTreeMap::new();
        for (name, (pages, payload)) in &object_bytes {
            let owner = owners.get(name).unwrap_or(name);
            let owner = virtual_tables
                .iter()
                .find(|v| owner.starts_with(&format!("{v}_")))
                .unwrap_or(owner);
            let entry = table_bytes.entry(owner.clone()).or_default();
            entry.0 += pages;
            entry.1 += payload;
        }
        let kinds = grouped(&format!(
            "SELECT kind, count(*), sum({open}), sum(length(content)) \
             FROM nodes GROUP BY kind",
            open = open_sql("")
        ))
        .into_iter()
        .map(|(kind, rows, open, content)| (kind, (rows, open, content)))
        .collect();
        let relations = grouped(&format!(
            "SELECT relation_kind, count(*), sum({open}), 0 \
             FROM edges GROUP BY relation_kind",
            open = open_sql("")
        ))
        .into_iter()
        .map(|(relation, rows, open, _)| (relation, (rows, open)))
        .collect();
        Self {
            file_bytes: std::fs::metadata(path).expect("work.db size").len(),
            page_size: pragma("page_size"),
            page_count: pragma("page_count"),
            freelist_count: pragma("freelist_count"),
            table_rows,
            object_bytes,
            table_bytes,
            kinds,
            relations,
        }
    }

    /// What a `work.db` holds with its full-text index merged into one segment,
    /// read from a copy so the board itself keeps the segments its writes left.
    /// FTS5 merges segments when their count crosses a threshold, so the bytes an
    /// unmerged index holds depend on which batch the merge lands in; a merged
    /// index holds what was written to it. `file_bytes` is the board's own file.
    pub fn read_merged(path: &Utf8Path) -> Self {
        let file_bytes = Self::read(path).file_bytes;
        let copy = path.with_extension("merged.db");
        for stale in ["", "-wal", "-shm"] {
            match std::fs::remove_file(format!("{copy}{stale}")) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    panic!("remove the last merged copy: {error}")
                }
                _ => {}
            }
        }
        // The read above checkpointed the whole log into the file, so the file alone
        // is the board.
        std::fs::copy(path, &copy).expect("copy work.db");
        let conn = rusqlite::Connection::open(copy.as_std_path()).expect("merged copy");
        // Each format keeps its own keyword index; merge whichever it holds.
        for index in KEYWORD_INDEXES {
            let present: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
                    [index],
                    |r| r.get(0),
                )
                .expect("index present");
            if present {
                conn.execute_batch(&format!("INSERT INTO {index}({index}) VALUES ('optimize')"))
                    .expect("merge the full-text index");
            }
        }
        drop(conn);
        Self {
            file_bytes,
            ..Self::read(&copy)
        }
    }
}

/// Every stored row a board's identity is made of, apart from the uuids, times
/// and segment layout no two writes of the same board share.
#[derive(Debug, PartialEq, Eq)]
pub struct BoardRows {
    /// `(node id, version start, version end, content without uuid and times)`.
    pub nodes: BTreeSet<(String, i64, Option<i64>, String)>,
    /// `(from, to, relation, version start, version end)`.
    pub edges: BTreeSet<(String, String, String, i64, Option<i64>)>,
    /// `(node id, version start, recipient)` of both route tables.
    pub routes: BTreeSet<(String, String, i64, String)>,
    pub snapshots: BTreeSet<i64>,
}

fn without_times(content: Option<String>) -> String {
    let Some(content) = content else {
        return String::new();
    };
    let mut value: serde_json::Value = serde_json::from_str(&content).expect("content json");
    if let Some(map) = value.as_object_mut() {
        map.remove("uuid");
        map.remove("sent_at");
        if let Some(receipt) = map.get_mut("receipt").and_then(|r| r.as_object_mut()) {
            receipt.remove("at");
        }
    }
    value.to_string()
}

impl BoardRows {
    pub fn read(path: &Utf8Path) -> Self {
        let conn = rusqlite::Connection::open(path.as_std_path()).expect("plain connection");
        let nodes = conn
            .prepare("SELECT node_id, snapshot_start, snapshot_end, content FROM nodes")
            .expect("nodes")
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, without_times(r.get(3)?)))
            })
            .expect("nodes")
            .map(|row| row.expect("node"))
            .collect();
        let edges = conn
            .prepare(
                "SELECT from_id, to_id, relation_kind, snapshot_start, snapshot_end FROM edges",
            )
            .expect("edges")
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .expect("edges")
            .map(|row| row.expect("edge"))
            .collect();
        let mut routes = BTreeSet::new();
        for table in ["work_receipt_routes", "work_addressed_routes"] {
            let mut statement = conn
                .prepare(&format!(
                    "SELECT node_id, snapshot_start, recipient FROM {table}"
                ))
                .expect("routes");
            for row in statement
                .query_map([], |r| {
                    Ok((table.to_owned(), r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .expect("routes")
            {
                routes.insert(row.expect("route"));
            }
        }
        let snapshots = conn
            .prepare("SELECT snapshot FROM snapshots")
            .expect("snapshots")
            .query_map([], |r| r.get(0))
            .expect("snapshots")
            .map(|row| row.expect("snapshot"))
            .collect();
        Self {
            nodes,
            edges,
            routes,
            snapshots,
        }
    }
}

/// The keyword index of a Legacy board file and of a Compact one.
pub const KEYWORD_INDEXES: [&str; 2] = ["nodes_fts", "board_text"];

/// FTS5 keeps its index in segments whose number follows how many transactions
/// wrote it, not what it holds, so these tables are compared by size only.
pub const SEGMENT_TABLES: [&str; 4] = [
    "nodes_fts_data",
    "nodes_fts_idx",
    "board_text_data",
    "board_text_idx",
];

/// Every difference between what two boards hold, by table, node kind and edge
/// relation, apart from [`SEGMENT_TABLES`]. Empty when they hold the same rows.
pub fn count_differences(a: &BoardStats, b: &BoardStats) -> Vec<String> {
    let mut out = Vec::new();
    let mut compare = |what: &str, x: String, y: String| {
        if x != y {
            out.push(format!("{what}: {x} != {y}"));
        }
    };
    let tables = |s: &BoardStats| -> BTreeMap<String, i64> {
        s.table_rows
            .iter()
            .filter(|(name, _)| !SEGMENT_TABLES.contains(&name.as_str()))
            .map(|(name, rows)| (name.clone(), *rows))
            .collect()
    };
    compare(
        "table rows",
        format!("{:?}", tables(a)),
        format!("{:?}", tables(b)),
    );
    // Content bytes are left out: a time's last digits vary with the clock.
    // `BoardRows` compares the contents themselves.
    let kinds = |s: &BoardStats| -> BTreeMap<String, (i64, i64)> {
        s.kinds
            .iter()
            .map(|(kind, (rows, open, _))| (kind.clone(), (*rows, *open)))
            .collect()
    };
    compare(
        "node kinds (rows, open)",
        format!("{:?}", kinds(a)),
        format!("{:?}", kinds(b)),
    );
    compare(
        "edge relations (rows, open)",
        format!("{:?}", a.relations),
        format!("{:?}", b.relations),
    );
    out
}
