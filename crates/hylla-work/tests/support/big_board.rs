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

use std::time::Instant;

use camino::Utf8PathBuf;
use futures::TryStreamExt;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, Node, NodeId,
    NodeIdBuilder, NodeQuery, Scope, Snapshot, SnapshotPredicate, SnapshotWindow,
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
pub const COMMENT_ID_WIDTH: usize = 72;
pub const RECEIPT_ID_WIDTH: usize = 107;
pub const IDS_SEEN_OVER_THE_LIMIT: usize = 16_000;
const _: () = assert!(RECEIPTS_FOR_READER >= IDS_SEEN_OVER_THE_LIMIT);

/// Every card on the default board, in the columns of [`SPREAD_COLUMNS`]: a read that
/// cost what the board holds would have all of them to pay for.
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

pub struct Seeded {
    pub expected: Vec<NodeId>,
    /// Holds half the comments; on top of its column once the board settles.
    pub card: NodeId,
    /// On top of [`MOVE_COLUMN`].
    pub newer: NodeId,
    /// Under it.
    pub older: NodeId,
}

/// How many cards a board holds, and how long their titles are. Every other count is
/// the same at any size, so a read that follows the cards shows it.
#[derive(Debug, Clone, Copy)]
pub struct BoardSize {
    pub cards: usize,
    /// The bulk cards' title length; `None` keeps the template's short one.
    pub title_chars: Option<usize>,
}

/// Bulk rows come through the storage adapter's real `apply`, cloned from rows real
/// writes made, because tens of thousands of single writes would cost more than the
/// suite's per-test timeout. The window and the edges match what `WorkGraph` writes,
/// so the projections validate them for real.
pub(super) struct PreparedFixture {
    // The source must stay alive until its complete history has been replayed.
    pub template_dir: tempfile::TempDir,
    pub templates: WorkGraph,
    pub bulk: ChangeSet,
    pub receipt_rows: Vec<hylla_storage::WorkReceiptMetadata>,
    pub seeded: Seeded,
}

pub(super) struct FixtureSize {
    pub cards: usize,
    pub questions: usize,
    pub comments: usize,
    pub receipts: usize,
    pub addressed_to_reader: usize,
    pub receipts_for_reader: usize,
    pub pending_every: usize,
}

pub(super) async fn prepare_fixture(cascade: &Cascade, limits: &WorkLimits) -> PreparedFixture {
    prepare_fixture_sized(
        cascade,
        limits,
        FixtureSize {
            cards: CARDS,
            questions: QUESTIONS,
            comments: COMMENTS,
            receipts: RECEIPTS,
            addressed_to_reader: ADDRESSED_TO_READER,
            receipts_for_reader: RECEIPTS_FOR_READER,
            pending_every: PENDING_EVERY,
        },
    )
    .await
}

pub(super) async fn prepare_fixture_sized(
    cascade: &Cascade,
    limits: &WorkLimits,
    size: FixtureSize,
) -> PreparedFixture {
    prepare_fixture_titled(cascade, limits, size, None).await
}

/// [`prepare_fixture_sized`] with every bulk card's title `title_chars` long;
/// `None` keeps the template's short one.
#[allow(clippy::too_many_lines)]
async fn prepare_fixture_titled(
    cascade: &Cascade,
    limits: &WorkLimits,
    size: FixtureSize,
    title_chars: Option<usize>,
) -> PreparedFixture {
    assert!(size.cards >= 3);
    assert!(size.pending_every > 0);
    assert!(size.addressed_to_reader <= size.comments);
    assert!(size.receipts_for_reader >= size.addressed_to_reader);
    assert!(size.receipts >= size.receipts_for_reader);
    let phase_started = Instant::now();
    let template_dir = tempfile::tempdir().expect("template tempdir");
    let template_path = Utf8PathBuf::from_path_buf(template_dir.path().join("work.db"))
        .expect("template utf8 path");
    let work = WorkGraph::open_at(&template_path, cascade)
        .await
        .expect("open template graph")
        .with_author_ids(
            hylla_settings::SettingsDb::open_in_memory()
                .await
                .expect("template settings"),
        )
        .await
        .expect("attach template settings");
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
    eprintln!(
        "selection fixture phase=template_writes event=complete elapsed={:?}",
        phase_started.elapsed()
    );

    let phase_started = Instant::now();
    let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
    let scope = Scope::Artifact(artifact.clone());
    let comment_row = work
        .storage()
        .get_node(&scope, &template.id)
        .await
        .expect("comment template");
    let receipt_time = received
        .node
        .receipt
        .as_ref()
        .expect("received record")
        .at
        .clone();
    assert!(delivered.node.receipt.is_some());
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
    eprintln!(
        "selection fixture phase=template_retrieval event=complete elapsed={:?}",
        phase_started.elapsed()
    );

    let phase_started = Instant::now();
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

    let mut rows =
        Vec::with_capacity(size.comments + size.receipts + size.cards + 2 * size.questions);
    let mut edges = Vec::with_capacity(size.comments + size.receipts + 2 * size.questions);
    let mut serial = 0_u64;
    let mut uuid = move || {
        serial += 1;
        format!("00000000-0000-4000-8000-{serial:012x}")
    };

    // The three cards written above count among the board's.
    let mut cards = vec![card.id.clone(), older.id.clone(), newer.id.clone()];
    for index in cards.len()..size.cards {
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
        if let Some(chars) = title_chars {
            payload["title"] = serde_json::json!(format!("{index:06} {}", "t".repeat(chars - 7)));
        }
        row.core.content = Some(payload.to_string());
        cards.push(row.core.id.clone());
        rows.push(row);
    }
    for index in 0..size.questions {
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
    let mut receipt_rows = Vec::new();
    let mut add_receipt = |_rows: &mut Vec<Node>,
                           _edges: &mut Vec<Edge>,
                           uuid: String,
                           item: &NodeId,
                           _index: usize,
                           owner: &str,
                           received: bool| {
        let stage = if received {
            ReceiptStage::Received
        } else {
            ReceiptStage::Delivered
        };
        let part = |value: &str| {
            value
                .replace('%', "%25")
                .replace('/', "%2F")
                .replace('.', "%2E")
        };
        let key = format!(
            "{}.{}.{}",
            part(item.as_str()),
            part(owner),
            part(stage.as_str())
        );
        let id = NodeIdBuilder::new(&artifact)
            .segment("receipt")
            .segment(key)
            .build();
        assert!(
            id.as_str().len() >= RECEIPT_ID_WIDTH,
            "real canonical receipt identities retain the spill-sized payload"
        );
        receipt_rows.push(hylla_storage::WorkReceiptMetadata {
            id,
            uuid,
            item: item.clone(),
            recipient: owner.to_owned(),
            stage,
            author_id: None,
            at: receipt_time.clone(),
        });
        receipts += 1;
    };

    let mut items = Vec::with_capacity(size.comments);
    for index in 0..size.comments {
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
        let to = if index < size.addressed_to_reader {
            READER
        } else {
            "builder"
        };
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
    let mut extra = size.receipts_for_reader - size.addressed_to_reader;
    for (index, item) in items.iter().enumerate().take(size.addressed_to_reader) {
        let pending = index % size.pending_every == 0;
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
    let mut other = size.receipts - size.receipts_for_reader;
    'others: for owner in ["builder", "planner"] {
        for (index, item) in items.iter().enumerate().skip(size.addressed_to_reader) {
            if other == 0 {
                break 'others;
            }
            add_receipt(&mut rows, &mut edges, uuid(), item, index, owner, true);
            other -= 1;
        }
    }
    assert_eq!(other, 0, "the other items could not hold every receipt");
    assert_eq!(receipts, size.receipts);
    eprintln!(
        "selection fixture phase=row_construction event=complete elapsed={:?}",
        phase_started.elapsed()
    );

    expected.sort();
    receipt_rows.extend(
        work.storage()
            .work_current_metadata(&scope)
            .await
            .expect("template receipt metadata")
            .receipts,
    );
    PreparedFixture {
        template_dir,
        templates: work,
        bulk: ChangeSet {
            scope,
            nodes: rows,
            edges,
            evict_file_paths: Vec::new(),
        },
        receipt_rows,
        seeded: Seeded {
            expected,
            card: card.id,
            newer: newer.id,
            older: older.id,
        },
    }
}

async fn seed(
    target: &WorkGraph,
    cascade: &Cascade,
    limits: &WorkLimits,
    size: BoardSize,
) -> Seeded {
    let fixture = prepare_fixture_titled(
        cascade,
        limits,
        FixtureSize {
            cards: size.cards,
            questions: QUESTIONS,
            comments: COMMENTS,
            receipts: RECEIPTS,
            addressed_to_reader: ADDRESSED_TO_READER,
            receipts_for_reader: RECEIPTS_FOR_READER,
            pending_every: PENDING_EVERY,
        },
        size.title_chars,
    )
    .await;
    let scope = fixture.bulk.scope.clone();
    let phase_started = Instant::now();
    target
        .storage()
        .apply(fixture.bulk)
        .await
        .expect("owned board fixture");
    eprintln!(
        "selection fixture phase=bulk_apply event=complete elapsed={:?}",
        phase_started.elapsed()
    );
    let phase_started = Instant::now();
    copy_template_history(&fixture.templates, target, &scope).await;
    eprintln!(
        "selection fixture phase=template_copy event=complete elapsed={:?}",
        phase_started.elapsed()
    );
    target
        .storage()
        .write_work_receipt_metadata(&scope, &fixture.receipt_rows)
        .await
        .expect("current receipt fixture");
    fixture.seeded
}

/// Template order rows have history, so one changeset cannot carry them all.
/// Generated identities are disjoint; their large batch can use the empty-scope
/// path before these small, chronological batches restore every template window.
pub(super) async fn copy_template_history(source: &WorkGraph, target: &WorkGraph, scope: &Scope) {
    let snapshot = Some(SnapshotPredicate::AtOrAfter(Snapshot::new(0)));
    let nodes: Vec<Node> = source
        .storage()
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            snapshot,
            ..NodeQuery::default()
        })
        .try_collect()
        .await
        .expect("template node history");
    let edges: Vec<Edge> = source
        .storage()
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            snapshot,
            ..EdgeQuery::default()
        })
        .try_collect()
        .await
        .expect("template edge history");
    let mut batches = std::collections::BTreeMap::new();
    for node in nodes {
        let batch = batches
            .entry(node.version.version_start)
            .or_insert_with(|| ChangeSet {
                scope: scope.clone(),
                nodes: Vec::new(),
                edges: Vec::new(),
                evict_file_paths: Vec::new(),
            });
        batch.nodes.push(node);
    }
    for edge in edges {
        let batch = batches
            .entry(edge.version.version_start)
            .or_insert_with(|| ChangeSet {
                scope: scope.clone(),
                nodes: Vec::new(),
                edges: Vec::new(),
                evict_file_paths: Vec::new(),
            });
        batch.edges.push(edge);
    }
    for batch in batches.into_values() {
        target
            .storage()
            .apply(batch)
            .await
            .expect("template history fixture");
    }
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
    settled_board_of(BoardSize {
        cards: CARDS,
        title_chars: None,
    })
    .await
}

/// [`settled_board`] at `size`.
pub async fn settled_board_of(size: BoardSize) -> SettledBoard {
    let phase_started = Instant::now();
    let dir = tempfile::tempdir().expect("tempdir");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    let work = WorkGraph::open_at(&path, &cascade)
        .await
        .expect("open work graph")
        .with_author_ids(
            hylla_settings::SettingsDb::open_in_memory()
                .await
                .expect("board settings"),
        )
        .await
        .expect("attach board settings");
    let limits = WorkLimits::resolve(&cascade).expect("limits");
    eprintln!(
        "selection fixture phase=open event=complete elapsed={:?}",
        phase_started.elapsed()
    );
    let seeded = seed(&work, &cascade, &limits, size).await;
    eprintln!(
        "selection fixture cards={} card_id_width={CARD_ID_WIDTH} questions={QUESTIONS} \
         comments={COMMENTS} comment_id_width={COMMENT_ID_WIDTH} \
         receipts={RECEIPTS} receipt_id_width={RECEIPT_ID_WIDTH} \
         addressed_to_reader={ADDRESSED_TO_READER} receipts_for_reader={RECEIPTS_FOR_READER} \
         expected={}",
        size.cards,
        seeded.expected.len()
    );
    let names = vec![READER.to_owned()];

    // The first selection backfills both projections, a real write this test does
    // not measure, and must already give the answer the measured one gives.
    let phase_started = Instant::now();
    let mut settled = work
        .recipient_ids_at(&names, work.high_water().await.expect("pin"))
        .await
        .expect("settling selection");
    settled.sort();
    assert_eq!(settled, seeded.expected, "settling selection");
    eprintln!(
        "selection fixture phase=projection_settling event=complete elapsed={:?}",
        phase_started.elapsed()
    );

    let phase_started = Instant::now();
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
    eprintln!(
        "selection fixture phase=final_comment event=complete elapsed={:?}",
        phase_started.elapsed()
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
