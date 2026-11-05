//! What each board read index costs every write, and what it costs to build, on the
//! board `big_board` seeds and the pinned SQLite. Every write goes through `WorkGraph`
//! and `Board`, so it carries its routes, its compare and its projection rows, as a real
//! one does. It judges nothing, because the numbers are a landing decision. Run it by
//! hand, under `cargo test`: the fixture and the writes together pass nextest's limit.
//!
//! `cargo test -p hylla-work --test index_write_cost -- --ignored --nocapture`
//!
//! The same writes run with every index, without each index in turn, and with every
//! index again, so a drift in what a write costs as the file grows shows up as two
//! `with` phases that differ. Each phase's bytes hold the write-ahead log and the
//! checkpoints those writes cost, because that is what a write costs here: the delta
//! between phases is the index.

#[path = "support/big_board.rs"]
mod big_board;

use std::future::Future;
use std::time::{Duration, Instant};

use big_board::{COLUMN, MOVE_COLUMN, READER, SettledBoard, settled_board};
use camino::Utf8Path;
use hylla_config::{Cascade, Layer, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::NodeId;
use hylla_settings::SettingsDb;
use hylla_work::write_counter::logical_bytes_written;
use hylla_work::{
    Author, Board, NewQuestion, NewWorkNode, ReceiptStage, WorkEdgeKind, WorkGraph, WorkLimits,
    WorkNode, WorkNodeKind,
};

/// Writes of each kind in each phase.
const WRITES: usize = 100;

/// A column-less card's whole body is a key in `idx_work_card_open_place`, so this is
/// what a long one costs that index.
const LONG_BODY_BYTES: usize = 64 * 1024;

/// Every index this lane adds to `work.db`, with what it pays for.
const INDEXES: [&str; 5] = [
    "idx_work_card_open_place",
    "idx_work_card_live",
    "idx_work_on_into",
    "idx_work_answers_into",
    "idx_work_requests",
];

#[derive(Clone, Copy)]
enum Kind {
    /// A card's next version and its line: what both card indexes pay for.
    Move,
    /// A comment and its `on` edge: what `idx_work_on_into` pays for.
    Comment,
    /// A receipt and its edge, which no new index holds: the control.
    Receipt,
    /// A question and its `on` edge: `idx_work_requests` weighs each question.
    Question,
    /// An answer and its edge: what `idx_work_answers_into` pays for.
    Answer,
    /// A card holding no column and a long body.
    LongColumnLessCard,
}

impl Kind {
    const ALL: [Self; 6] = [
        Self::Move,
        Self::Comment,
        Self::Receipt,
        Self::Question,
        Self::Answer,
        Self::LongColumnLessCard,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Move => "move",
            Self::Comment => "comment",
            Self::Receipt => "receipt",
            Self::Question => "question",
            Self::Answer => "answer",
            Self::LongColumnLessCard => "long_column_less_card",
        }
    }
}

fn writer() -> Author {
    Author::new("writer").expect("author")
}

async fn timed<T>(write: impl Future<Output = T>) -> (T, Duration) {
    let started = Instant::now();
    let done = write.await;
    (done, started.elapsed())
}

struct Writer<'a> {
    work: &'a WorkGraph,
    settings: &'a SettingsDb,
    limits: &'a WorkLimits,
    cards: Vec<NodeId>,
    /// The card every move takes between two columns.
    moved: NodeId,
    in_move_column: bool,
    /// What the comments and questions of this phase left for its receipts and answers.
    comments: Vec<NodeId>,
    questions: Vec<WorkNode>,
    serial: usize,
}

impl Writer<'_> {
    fn next_key(&mut self) -> String {
        self.serial += 1;
        format!("measured-{:08}", self.serial)
    }

    fn next_card(&self) -> NodeId {
        self.cards[self.serial % self.cards.len()].clone()
    }

    /// One write of `kind`, timed apart from the read a caller makes to prepare it.
    async fn write_one(&mut self, kind: Kind) -> Duration {
        let work = self.work;
        let key = self.next_key();
        match kind {
            Kind::Move => {
                let card = work.node(&self.moved).await.expect("the moved card");
                let target = if self.in_move_column {
                    COLUMN
                } else {
                    MOVE_COLUMN
                };
                let by = writer();
                let board = Board::new(work, self.settings);
                let (moved, spent) = timed(board.place_outcome(&card, &by, target, None)).await;
                assert!(moved.expect("the move").changed, "the move must land");
                self.in_move_column = !self.in_move_column;
                spent
            }
            Kind::Comment => {
                let on = self.next_card();
                let (comment, spent) = timed(work.create(
                    NewWorkNode {
                        kind: WorkNodeKind::Comment,
                        key,
                        author: writer(),
                        body: "a comment of ordinary length".to_owned(),
                        to: Vec::new(),
                    },
                    &[(WorkEdgeKind::On, on)],
                ))
                .await;
                self.comments.push(comment.expect("the comment").id);
                spent
            }
            Kind::Receipt => {
                let item = self.comments.pop().expect("a comment of this phase");
                let reader = Author::new(READER).expect("author");
                let (receipt, spent) =
                    timed(work.record_receipt(&item, &reader, ReceiptStage::Delivered)).await;
                receipt.expect("the receipt");
                spent
            }
            Kind::Question => {
                let on = self.next_card();
                let (question, spent) = timed(work.ask(
                    &on,
                    NewQuestion {
                        key,
                        author: writer(),
                        title: "a question".to_owned(),
                        body: "a question of ordinary length".to_owned(),
                        refs: Vec::new(),
                        to: Vec::new(),
                        terminal: None,
                    },
                    self.limits,
                    &[],
                ))
                .await;
                self.questions.push(question.expect("the question"));
                spent
            }
            Kind::Answer => {
                let question = self.questions.pop().expect("a question of this phase");
                let (answer, spent) =
                    timed(work.answer(&question, writer(), "an answer of ordinary length")).await;
                answer.expect("the answer");
                spent
            }
            Kind::LongColumnLessCard => {
                let (card, spent) = timed(work.create(
                    NewWorkNode {
                        kind: WorkNodeKind::Card,
                        key: key.clone(),
                        author: writer(),
                        body: format!("{key}{}", "b".repeat(LONG_BODY_BYTES)),
                        to: Vec::new(),
                    },
                    &[],
                ))
                .await;
                card.expect("the column-less card");
                spent
            }
        }
    }

    async fn phase(&mut self, label: &str, path: &Utf8Path) {
        for kind in Kind::ALL {
            hylla_test_support::sqlite_fault::truncate_wal(path.as_std_path());
            let before = logical_bytes_written();
            let mut spent = Duration::ZERO;
            for _ in 0..WRITES {
                spent += self.write_one(kind).await;
            }
            let written = logical_bytes_written() - before;
            eprintln!(
                "index_write_cost phase={label} kind={} writes={WRITES} us_per_write={} \
                 bytes_per_write={}",
                kind.name(),
                spent.as_micros() / WRITES as u128,
                written / WRITES as u64
            );
        }
    }
}

fn plain(path: &Utf8Path) -> rusqlite::Connection {
    rusqlite::Connection::open(path).expect("plain connection")
}

fn index_bytes(path: &Utf8Path, index: &str) -> i64 {
    plain(path)
        .query_row(
            "SELECT sum(pgsize) FROM dbstat WHERE name = ?1",
            [index],
            |row| row.get(0),
        )
        .unwrap_or_else(|error| panic!("the size of {index}: {error}"))
}

/// A phase that measured the wrong set of indexes would say nothing.
fn assert_indexes_are(path: &Utf8Path, absent: Option<&str>) {
    for index in INDEXES {
        let present: bool = plain(path)
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name=?1)",
                [index],
                |row| row.get(0),
            )
            .expect("the schema");
        assert_eq!(
            present,
            absent != Some(index),
            "{index}, without {absent:?}"
        );
    }
}

#[tokio::test]
#[ignore = "MEASURE: a landing decision, run by hand; it reports and judges nothing"]
async fn the_board_read_indexes_write_and_build_cost() {
    let SettledBoard {
        dir: _dir,
        path,
        work,
        seeded,
        pin,
        ..
    } = settled_board().await;
    let settings = SettingsDb::open(path.with_file_name("settings.db"))
        .await
        .expect("settings.db");
    hylla_work::board_columns(&settings).await.expect("columns");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    let limits = WorkLimits::resolve(&cascade).expect("limits");
    let cards: Vec<NodeId> = work
        .card_facts_starting_at("", pin)
        .await
        .expect("the board's cards")
        .into_iter()
        .map(|fact| fact.id)
        .collect();
    let (nodes, edges): (i64, i64) = plain(&path)
        .query_row(
            "SELECT (SELECT count(*) FROM nodes), (SELECT count(*) FROM edges)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("row counts");
    eprintln!(
        "index_write_cost sqlite={} nodes={nodes} edges={edges} cards={} long_body_bytes={LONG_BODY_BYTES}",
        rusqlite::version(),
        cards.len(),
    );
    assert_indexes_are(&path, None);
    for index in INDEXES {
        eprintln!(
            "index_write_cost size index={index} bytes={}",
            index_bytes(&path, index)
        );
    }

    let mut writer = Writer {
        work: &work,
        settings: &settings,
        limits: &limits,
        cards,
        moved: seeded.newer.clone(),
        in_move_column: true,
        comments: Vec::new(),
        questions: Vec::new(),
        serial: 0,
    };
    writer.phase("with_all", &path).await;

    for index in INDEXES {
        plain(&path)
            .execute_batch(&format!("DROP INDEX {index};"))
            .expect("drop the index");
        assert_indexes_are(&path, Some(index));
        writer.phase(&format!("without_{index}"), &path).await;

        hylla_test_support::sqlite_fault::truncate_wal(path.as_std_path());
        let before = logical_bytes_written();
        let started = Instant::now();
        work.storage()
            .ensure_work_receipt_schema()
            .await
            .expect("build the index");
        eprintln!(
            "index_write_cost build index={index} ms={} bytes={} index_bytes={}",
            started.elapsed().as_millis(),
            logical_bytes_written() - before,
            index_bytes(&path, index),
        );
        assert_indexes_are(&path, None);
    }

    writer.phase("with_all_again", &path).await;
}
