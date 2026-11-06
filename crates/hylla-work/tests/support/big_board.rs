//! A large board, on a real SQLite file, for the tests that measure what a read costs.
//! Both `selection_writes` here and `hylla-mcp`'s tool-level measure stand on it.
//!
//! What is measured and what is assumed: the comment and receipt counts and their id
//! widths are those the receipt spill was measured at. The card count, the question
//! count, their id widths and half the comments sitting on one card are assumptions,
//! because nothing here read them from a live board. Every card has one version, so
//! this board says nothing of history: `a_column_reads_cost_does_not_grow_with_history`
//! in `hylla-storage-sqlite` measures that.

// Each test binary reaches a different part of this file.
#![allow(dead_code)]

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeId, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow,
};
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewQuestion, NewWorkNode, ReceiptStage, WorkEdgeKind,
    WorkGraph, WorkLimits, WorkNodeKind,
};

// A statement that bound every receipt for the reader as one list would spill its temp
// B-tree to disk at this width: 15,000 ids write 0.6 MiB, 16,000 write 1.8 MiB, 17,000
// write 3.6 MiB and 18,000 write 5.9 MiB. So with 15,000 such receipts or fewer, this
// board could not catch that regression.
pub const COMMENTS: usize = 26_561;
pub const RECEIPTS: usize = 41_711;
pub const ADDRESSED_TO_READER: usize = 13_708;
pub const RECEIPTS_FOR_READER: usize = 23_561;
pub const COMMENT_ID_WIDTH: usize = 60;
pub const RECEIPT_ID_WIDTH: usize = 107;
pub const IDS_SEEN_OVER_THE_LIMIT: usize = 16_000;
const _: () = assert!(RECEIPTS_FOR_READER >= IDS_SEEN_OVER_THE_LIMIT);

/// Every card on the board, in the columns of [`SPREAD_COLUMNS`]: a read that cost
/// what the board holds would have all of them to pay for.
pub const CARDS: usize = 1_500;
/// A minted key is a UUID, 36 bytes, behind `hylla.work@main/card/`.
pub const CARD_ID_WIDTH: usize = 57;
/// Questions, each with one answer: the thread's second edge kind.
pub const QUESTIONS: usize = 200;
pub const QUESTION_ID_WIDTH: usize = 61;
pub const ANSWER_ID_WIDTH: usize = 59;
/// One comment in this many sits on the one card these tests read by name. The rest
/// walk the board's cards in turn, so every card has a thread to pay for.
pub const NAMED_CARD_EVERY: usize = 2;
pub const SPREAD_COLUMNS: [&str; 4] = [COLUMN, "running", "blocked", "done"];
/// Holds only the two cards the real move changes.
pub const MOVE_COLUMN: &str = "ready";

/// Items the reader has not yet received: one in this many addressed items, spread
/// across the whole id range so the result depends on every part of the drain.
pub const PENDING_EVERY: usize = 1_713;
pub const READER: &str = "orch";
/// A column the default settings declare, so a move's own check admits it.
pub const COLUMN: &str = "backlog";

/// A counter that stands still would pass every limit a test sets, so it must first be
/// seen moving by at least what this process really wrote.
pub fn assert_counter_sees_writes(dir: &tempfile::TempDir) {
    use std::io::Write;

    const CONTROL_BYTES: usize = 4 * 1024 * 1024;
    let before = hylla_work::write_counter::logical_bytes_written();
    let mut file = std::fs::File::create(dir.path().join("control")).expect("control file");
    file.write_all(&vec![7_u8; CONTROL_BYTES])
        .expect("control write");
    file.sync_all().expect("control sync");
    let moved = hylla_work::write_counter::logical_bytes_written() - before;
    assert!(
        moved >= CONTROL_BYTES as u64,
        "the write counter moved {moved} bytes for a {CONTROL_BYTES} byte write"
    );
}

/// The id this board gives its `index`th question.
pub fn question_id(index: usize) -> NodeId {
    NodeIdBuilder::new(&ArtifactRef::new("hylla.work", "main").expect("artifact"))
        .segment("question")
        .segment(padded_key(
            "question",
            &format!("{index:06}"),
            QUESTION_ID_WIDTH,
        ))
        .build()
}

/// A key that gives an id of `kind` the width a real one has.
fn padded_key(kind: &str, prefix: &str, id_width: usize) -> String {
    let width = id_width - format!("hylla.work@main/{kind}/").len();
    format!("{prefix:-<width$}")
}

/// A copy of `template` under its own id, key and uuid, open at the fixture's write.
fn cloned_row(
    template: &Node,
    artifact: &ArtifactRef,
    kind: &str,
    key: String,
    uuid: String,
    window: SnapshotWindow,
) -> Node {
    let mut row = template.clone();
    row.core.id = NodeIdBuilder::new(artifact)
        .segment(kind)
        .segment(key.clone())
        .build();
    row.core.name = key.into();
    row.version = window;
    let mut payload: serde_json::Value =
        serde_json::from_str(row.core.content.as_deref().expect("template")).expect("json");
    payload["uuid"] = serde_json::json!(uuid);
    row.core.content = Some(payload.to_string());
    row
}

/// Logical population, including the rows created through the template APIs and
/// the final unaddressed comment. Tenfold means generated data, not a private board.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Population {
    pub cards: usize,
    pub questions: usize,
    pub answers: usize,
    pub comments: usize,
    pub receipts: usize,
    pub addressed_to_reader: usize,
    pub receipts_for_reader: usize,
}

#[derive(Clone, Copy, Debug)]
pub enum Scale {
    Base,
    Tenfold,
}

impl Scale {
    pub const fn population(self) -> Population {
        let factor = match self {
            Self::Base => 1,
            Self::Tenfold => 10,
        };
        Population {
            cards: CARDS * factor,
            questions: (QUESTIONS + 1) * factor,
            answers: (QUESTIONS + 1) * factor,
            comments: (COMMENTS + 2) * factor,
            receipts: (RECEIPTS + 2) * factor,
            addressed_to_reader: ADDRESSED_TO_READER * factor,
            receipts_for_reader: (RECEIPTS_FOR_READER + 2) * factor,
        }
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Seeded {
    pub expected: Vec<NodeId>,
    /// Holds half the comments; on top of its column once the board settles.
    pub card: NodeId,
    /// On top of [`MOVE_COLUMN`].
    pub newer: NodeId,
    /// Under it.
    pub older: NodeId,
}

/// Bulk rows come through the storage adapter's real `apply`, cloned from rows real
/// writes made, because tens of thousands of single writes would cost more than the
/// suite's per-test timeout. The window and the edges match what `WorkGraph` writes,
/// so the projections validate them for real.
#[allow(clippy::too_many_lines)]
async fn seed(
    work: &WorkGraph,
    limits: &WorkLimits,
    population: Population,
    deadline: &PreparationDeadline,
) -> Seeded {
    deadline.check("template writes");
    // Template rows and the settling comment belong to the declared population.
    let comments = population.comments - 2;
    let receipts_total = population.receipts - 2;
    let reader_receipts = population.receipts_for_reader - 2;
    let addressed = population.addressed_to_reader;
    let writer = Author::new("writer").expect("author");
    let reader = Author::new(READER).expect("author");
    let declared = DeclaredColumns::new([COLUMN, MOVE_COLUMN]).expect("columns");
    let new_card = |key: &str, column: &str| NewCard {
        key: key.to_owned(),
        author: writer.clone(),
        title: key.to_owned(),
        column: column.to_owned(),
        body: "body".to_owned(),
        to: Vec::new(),
    };
    let card = work
        .create_card(new_card("selection-card", COLUMN), &declared)
        .await
        .expect("card");
    let older = work
        .create_card(new_card("move-older", MOVE_COLUMN), &declared)
        .await
        .expect("older card");
    let newer = work
        .create_card(new_card("move-newer", MOVE_COLUMN), &declared)
        .await
        .expect("newer card");
    let question = work
        .ask(
            &card.id,
            NewQuestion {
                key: "selection-question".to_owned(),
                author: writer.clone(),
                title: "a question".to_owned(),
                body: "a question of ordinary length".to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            limits,
            &[],
        )
        .await
        .expect("template question");
    let answer = work
        .answer(&question, writer.clone(), "an answer of ordinary length")
        .await
        .expect("template answer");
    let template = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "selection-template".to_owned(),
                author: writer,
                body: "a comment of ordinary length".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("template comment");
    let delivered = work
        .record_receipt(&template.id, &reader, ReceiptStage::Delivered)
        .await
        .expect("delivered receipt");
    let received = work
        .record_receipt(&template.id, &reader, ReceiptStage::Received)
        .await
        .expect("received receipt");

    let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
    let scope = Scope::Artifact(artifact.clone());
    let comment_row = work
        .storage()
        .get_node(&scope, &template.id)
        .await
        .expect("comment template");
    let delivered_row = work
        .storage()
        .get_node(&scope, &delivered.node.id)
        .await
        .expect("delivered template");
    let received_row = work
        .storage()
        .get_node(&scope, &received.node.id)
        .await
        .expect("received template");
    let card_row = work
        .storage()
        .get_node(&scope, &card.id)
        .await
        .expect("card template");
    let question_row = work
        .storage()
        .get_node(&scope, &question.id)
        .await
        .expect("question template");
    let answer_row = work
        .storage()
        .get_node(&scope, &answer.id)
        .await
        .expect("answer template");
    let at =
        Snapshot::committed(work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1)
            .expect("pin");
    let edge = |from: NodeId, to: NodeId, relation: &str| Edge {
        from,
        to,
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(relation.into()),
        scope: scope.clone(),
        algo_provenance: "fixture".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        version: SnapshotWindow::open(at),
        span: None,
    };

    let mut rows = Vec::new();
    let mut edges = Vec::new();
    let mut serial = 0_u64;
    let mut uuid = move || {
        serial += 1;
        format!("00000000-0000-4000-8000-{serial:012x}")
    };

    // The three cards written above count among the board's.
    let mut cards = vec![card.id.clone(), older.id.clone(), newer.id.clone()];
    for index in cards.len()..population.cards {
        deadline.check("card generation");
        let mut row = cloned_row(
            &card_row,
            &artifact,
            "card",
            padded_key("card", &format!("{index:06}"), CARD_ID_WIDTH),
            uuid(),
            SnapshotWindow::open(at),
        );
        assert_eq!(row.core.id.as_str().len(), CARD_ID_WIDTH);
        let mut payload: serde_json::Value =
            serde_json::from_str(row.core.content.as_deref().expect("card")).expect("json");
        payload["column"] = serde_json::json!(SPREAD_COLUMNS[index % SPREAD_COLUMNS.len()]);
        row.core.content = Some(payload.to_string());
        cards.push(row.core.id.clone());
        rows.push(row);
    }
    for index in 0..population.questions - 1 {
        deadline.check("question generation");
        let question = cloned_row(
            &question_row,
            &artifact,
            "question",
            padded_key("question", &format!("{index:06}"), QUESTION_ID_WIDTH),
            uuid(),
            SnapshotWindow::open(at),
        );
        assert_eq!(question.core.id.as_str().len(), QUESTION_ID_WIDTH);
        let answer = cloned_row(
            &answer_row,
            &artifact,
            "answer",
            padded_key("answer", &format!("{index:06}"), ANSWER_ID_WIDTH),
            uuid(),
            SnapshotWindow::open(at),
        );
        assert_eq!(answer.core.id.as_str().len(), ANSWER_ID_WIDTH);
        edges.push(edge(
            question.core.id.clone(),
            cards[index % cards.len()].clone(),
            "on",
        ));
        edges.push(edge(
            answer.core.id.clone(),
            question.core.id.clone(),
            "answers",
        ));
        rows.push(question);
        rows.push(answer);
    }

    let mut receipts = 0_usize;
    let mut add_receipt = |rows: &mut Vec<_>,
                           edges: &mut Vec<_>,
                           uuid: String,
                           item: &NodeId,
                           index: usize,
                           owner: &str,
                           received: bool| {
        deadline.check("receipt generation");
        let template = if received {
            &received_row
        } else {
            &delivered_row
        };
        let stage = if received { "received" } else { "delivered" };
        let mut row = template.clone();
        row.core.id = NodeIdBuilder::new(&artifact)
            .segment("receipt")
            .segment(padded_key(
                "receipt",
                &format!("{index:06}-{owner}-{stage}"),
                RECEIPT_ID_WIDTH,
            ))
            .build();
        assert_eq!(row.core.id.as_str().len(), RECEIPT_ID_WIDTH);
        row.version = SnapshotWindow::open(at);
        let mut payload: serde_json::Value =
            serde_json::from_str(row.core.content.as_deref().expect("receipt")).expect("json");
        payload["uuid"] = serde_json::json!(uuid);
        payload["author"] = serde_json::json!(owner);
        payload["receipt"]["to"] = serde_json::json!(owner);
        row.core.content = Some(payload.to_string());
        edges.push(edge(row.core.id.clone(), item.clone(), "receipt_of"));
        rows.push(row);
        receipts += 1;
    };

    let mut items = Vec::with_capacity(comments);
    for index in 0..comments {
        deadline.check("comment generation");
        let mut row = comment_row.clone();
        row.core.id = NodeIdBuilder::new(&artifact)
            .segment("comment")
            .segment(padded_key(
                "comment",
                &format!("{index:06}"),
                COMMENT_ID_WIDTH,
            ))
            .build();
        assert_eq!(row.core.id.as_str().len(), COMMENT_ID_WIDTH);
        row.version = SnapshotWindow::open(at);
        let to = if index < addressed { READER } else { "builder" };
        let mut payload: serde_json::Value =
            serde_json::from_str(row.core.content.as_deref().expect("comment")).expect("json");
        payload["uuid"] = serde_json::json!(uuid());
        payload["to"] = serde_json::json!([to]);
        row.core.content = Some(payload.to_string());
        let on = if index % NAMED_CARD_EVERY == 0 {
            &card.id
        } else {
            &cards[(index / NAMED_CARD_EVERY) % cards.len()]
        };
        edges.push(edge(row.core.id.clone(), on.clone(), "on"));
        items.push(row.core.id.clone());
        rows.push(row);
    }

    // Every addressed item carries a receipt, and all but the pending few are Received.
    // Extra Delivered receipts then bring the reader's count up to the real one.
    let mut expected = Vec::new();
    let mut extra = reader_receipts - addressed;
    for (index, item) in items.iter().enumerate().take(addressed) {
        let pending = index % PENDING_EVERY == 0;
        if pending {
            expected.push(item.clone());
        } else if extra > 0 {
            add_receipt(&mut rows, &mut edges, uuid(), item, index, READER, false);
            extra -= 1;
        }
        add_receipt(&mut rows, &mut edges, uuid(), item, index, READER, !pending);
    }
    assert_eq!(extra, 0, "the addressed items could not hold every receipt");

    // Everyone else's receipts, on the items not addressed to the reader, so the
    // total matches the board and the reader's filter has something to skip.
    let mut other = receipts_total - reader_receipts;
    'others: for owner in ["builder", "planner"] {
        for (index, item) in items.iter().enumerate().skip(addressed) {
            if other == 0 {
                break 'others;
            }
            add_receipt(&mut rows, &mut edges, uuid(), item, index, owner, true);
            other -= 1;
        }
    }
    assert_eq!(other, 0, "the other items could not hold every receipt");
    assert_eq!(receipts, receipts_total);

    deadline.phase("generated rows");
    work.storage()
        .apply(ChangeSet {
            scope: scope.clone(),
            nodes: rows,
            edges,
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("owned board fixture");
    expected.sort();
    Seeded {
        expected,
        card: card.id,
        newer: newer.id,
        older: older.id,
    }
}

pub const WRAPPER_INVOCATION: &str = "cargo xtask board-prepared --scales base,tenfold --prepare-seconds 1200 -- cargo nextest run --locked -p hylla-work -p hylla-mcp --all-features";

impl Scale {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Base => "base",
            Self::Tenfold => "tenfold",
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SeedMetadata {
    seeded: Seeded,
    names: Vec<String>,
    pin: Snapshot,
    population: Population,
    sha256: String,
}

/// A cooperative bound keeps ownership intact while a SQLite operation finishes.
/// Blocking calls can exceed it; the next boundary refuses to release consumers.
pub struct PreparationDeadline {
    start: std::time::Instant,
    limit: std::time::Duration,
    phase: std::cell::Cell<std::time::Instant>,
}

impl PreparationDeadline {
    pub fn new(seconds: u64) -> Self {
        assert!(
            seconds > 0,
            "preparation deadline must be finite and positive"
        );
        let start = std::time::Instant::now();
        Self {
            start,
            limit: std::time::Duration::from_secs(seconds),
            phase: std::cell::Cell::new(start),
        }
    }

    pub fn check(&self, phase: &str) {
        assert!(
            self.start.elapsed() < self.limit,
            "preparation deadline exceeded at {phase}: elapsed={:?} declared={:?}",
            self.start.elapsed(),
            self.limit
        );
    }

    pub fn phase(&self, phase: &str) {
        let now = std::time::Instant::now();
        eprintln!(
            "BOARD_PREPARATION phase={phase:?} phase_elapsed={:?} total={:?} deadline={:?}",
            now.duration_since(self.phase.replace(now)),
            self.start.elapsed(),
            self.limit
        );
        self.check(phase);
    }
}

/// A run-owned seed. Only preparation can construct it; consumers copy a closed,
/// checkpointed file, never a live WAL or another consumer's writable database.
pub struct PreparedBoard {
    dir: Option<tempfile::TempDir>,
    path: Utf8PathBuf,
    seeded: Seeded,
    names: Vec<String>,
    pin: Snapshot,
    population: Population,
}

impl PreparedBoard {
    pub fn publish(&self, root: &std::path::Path, scale: Scale) {
        use sha2::Digest;
        let metadata = SeedMetadata {
            seeded: self.seeded.clone(),
            names: self.names.clone(),
            pin: self.pin,
            population: self.population,
            sha256: format!(
                "{:x}",
                sha2::Sha256::digest(std::fs::read(&self.path).expect("seed bytes"))
            ),
        };
        let target = root.join(scale.name());
        std::fs::create_dir(&target).expect("scale directory");
        std::fs::copy(&self.path, target.join("work.db")).expect("publish closed seed");
        std::fs::write(
            target.join("seed.json"),
            serde_json::to_vec(&metadata).expect("metadata"),
        )
        .expect("publish metadata");
    }

    pub fn from_run(scale: Scale) -> Self {
        use sha2::Digest;
        let root = std::env::var_os("HYLLA_PREPARED_BOARD_RUN").unwrap_or_else(|| {
            panic!("missing run-owned board preparation; run: {WRAPPER_INVOCATION}")
        });
        let root = std::path::PathBuf::from(root).join(scale.name());
        let metadata: SeedMetadata = serde_json::from_slice(
            &std::fs::read(root.join("seed.json")).unwrap_or_else(|error| {
                panic!(
                    "missing prepared {} seed: {error}; run: {WRAPPER_INVOCATION}",
                    scale.name()
                )
            }),
        )
        .expect("prepared seed metadata");
        assert_eq!(
            metadata.population,
            scale.population(),
            "declared seed population"
        );
        let path = Utf8PathBuf::from_path_buf(root.join("work.db")).expect("seed path");
        let hash = format!(
            "{:x}",
            sha2::Sha256::digest(std::fs::read(&path).expect("seed bytes"))
        );
        assert_eq!(hash, metadata.sha256, "prepared seed hash");
        Self {
            dir: None,
            path,
            seeded: metadata.seeded,
            names: metadata.names,
            pin: metadata.pin,
            population: metadata.population,
        }
    }

    pub async fn prepare(scale: Scale, deadline: &PreparationDeadline) -> Self {
        let SettledBoard {
            dir,
            path,
            work,
            seeded,
            names,
            pin,
        } = settled_board_at_scale(scale, deadline).await;
        deadline.phase("settled projections");
        validate_population(&path, scale.population());
        deadline.phase("validated population");
        drop(work);
        let connection = rusqlite::Connection::open(&path).expect("checkpoint connection");
        let checkpoint: (i64, i64, i64) = connection
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .expect("checkpoint seed");
        assert_eq!(checkpoint, (0, 0, 0), "seed checkpoint must finish");
        connection.close().expect("close checkpoint connection");
        let prepared = Self {
            dir: Some(dir),
            path,
            seeded,
            names,
            pin,
            population: scale.population(),
        };
        // This validates persisted routing on a reopened copy without reopening or
        // changing the seed itself. Failed preparation cannot release consumers.
        deadline.phase("checkpointed seed");
        let control = prepared.writable_copy().await;
        drop(control);
        deadline.phase("reopened control");
        prepared
    }

    pub fn seed_path(&self) -> &camino::Utf8Path {
        &self.path
    }

    pub async fn writable_copy(&self) -> SettledBoard {
        // Keep ownership of the seed directory until every copy is complete.
        assert!(
            self.path.parent().expect("seed directory").is_dir(),
            "run-owned seed directory"
        );
        let dir = tempfile::tempdir().expect("consumer directory");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
        std::fs::copy(&self.path, &path).expect("copy closed seed");
        validate_population(&path, self.population);
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
        cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
        let work = WorkGraph::open_at(&path, &cascade)
            .await
            .expect("open consumer");
        assert!(
            work.receipt_projection_status()
                .await
                .expect("persisted routing")
        );
        assert_eq!(work.high_water().await.expect("copied pin"), self.pin);
        let mut ids = work
            .recipient_ids_at(&self.names, self.pin)
            .await
            .expect("copied selection");
        ids.sort();
        assert_eq!(ids, self.seeded.expected, "persisted selection");
        SettledBoard {
            dir,
            path,
            work,
            seeded: self.seeded.clone(),
            names: self.names.clone(),
            pin: self.pin,
        }
    }
}

/// Population is checked independently of the generator's loop counters. SQL here
/// validates fixture identity; measured work still goes through production APIs.
pub fn validate_population(path: &camino::Utf8Path, population: Population) {
    let connection =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("population connection");
    for (kind, expected) in [
        ("work.card", population.cards),
        ("work.question", population.questions),
        ("work.answer", population.answers),
        ("work.comment", population.comments),
        ("work.receipt", population.receipts),
    ] {
        let actual: i64 = connection
            .query_row(
                "SELECT count(*) FROM nodes WHERE kind = ?1 AND version_end IS NULL",
                [kind],
                |row| row.get(0),
            )
            .expect("logical population");
        let actual = usize::try_from(actual).unwrap_or_else(|error| {
            panic!("logical population for {kind}: count {actual} cannot fit usize: {error}")
        });
        assert_eq!(actual, expected, "logical population for {kind}");
    }
    let (addressed, receipts): (i64, i64) = connection
        .query_row(
            "SELECT
          (SELECT count(*) FROM nodes n WHERE n.kind = 'work.comment' AND n.version_end IS NULL
           AND EXISTS (SELECT 1 FROM json_each(n.content, '$.to') WHERE value = ?1)),
          (SELECT count(*) FROM nodes WHERE kind = 'work.receipt' AND version_end IS NULL
           AND json_extract(content, '$.receipt.to') = ?1)",
            [READER],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("recipient population");
    let addressed = usize::try_from(addressed).unwrap_or_else(|error| {
        panic!("addressed population: count {addressed} cannot fit usize: {error}")
    });
    let receipts = usize::try_from(receipts).unwrap_or_else(|error| {
        panic!("reader receipt population: count {receipts} cannot fit usize: {error}")
    });
    assert_eq!(
        addressed, population.addressed_to_reader,
        "addressed population"
    );
    assert_eq!(
        receipts, population.receipts_for_reader,
        "reader receipt population"
    );
}

pub struct SettledBoard {
    pub dir: tempfile::TempDir,
    pub path: Utf8PathBuf,
    pub work: WorkGraph,
    pub seeded: Seeded,
    pub names: Vec<String>,
    pub pin: Snapshot,
}

/// The board as production reads it: both projections backfilled and still ready
/// after the latest write, and that write above every seeded row.
pub async fn settled_board() -> SettledBoard {
    PreparedBoard::from_run(Scale::Base).writable_copy().await
}

async fn settled_board_at_scale(scale: Scale, deadline: &PreparationDeadline) -> SettledBoard {
    let population = scale.population();
    let dir = tempfile::tempdir().expect("tempdir");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    let work = WorkGraph::open_at(&path, &cascade)
        .await
        .expect("open work graph");
    let limits = WorkLimits::resolve(&cascade).expect("limits");
    deadline.phase("opened seed");
    let seeded = seed(&work, &limits, population, deadline).await;
    deadline.phase("applied rows");
    eprintln!(
        "generated selection fixture {population:?} expected={}",
        seeded.expected.len()
    );
    let names = vec![READER.to_owned()];

    // The first selection backfills both projections, a real write this test does
    // not measure, and must already give the answer the measured one gives.
    let mut settled = work
        .recipient_ids_at(&names, work.high_water().await.expect("pin"))
        .await
        .expect("settling selection");
    settled.sort();
    assert_eq!(settled, seeded.expected, "settling selection");
    deadline.phase("backfilled projections");

    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: "addressed-to-no-one".to_owned(),
            author: Author::new("writer").expect("author"),
            body: "a comment for no one".to_owned(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::On, seeded.card.clone())],
    )
    .await
    .expect("comment for no one");
    let pin = work.high_water().await.expect("pin");
    // A comment addressed to no one must leave both projections ready, because that
    // is the path production takes and the path the limit below has to hold on.
    assert!(
        work.receipt_projection_status()
            .await
            .expect("projection status"),
        "both projections must be ready before the measured read"
    );
    SettledBoard {
        dir,
        path,
        work,
        seeded,
        names,
        pin,
    }
}
