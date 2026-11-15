//! Receipt reads on a Compact board file, which keeps its receipts in the
//! file's receipt table: for the same history they give what a Legacy file
//! gives from receipt nodes, a head read before a stamp and moved forward
//! sees it, and a reader's received item leaves only that reader's delivery.
//! A reader added back still has its item to receive, and a row read after a
//! head's pin counts no later than that pin.

mod held;

use std::collections::HashSet;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::NodeId;
use hylla_settings::{BoardRecipients, SettingsDb};
use hylla_storage::{WorkReceiptStage, WorkReceiptStamp};
use hylla_test_support::board_format::{BoardFormat, prepare_board_file};

use crate::{
    Author, DeclaredColumns, NewCard, NewWorkNode, Receipt, ReceiptStage, WorkEdgeKind, WorkGraph,
    WorkNode, WorkNodeKind, board_columns,
};

const READER: &str = "reader";
const OTHER: &str = "planner";

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn who(name: &str) -> Author {
    Author::new(name).expect("author")
}

/// A real `work.db` of one format and a real `settings.db` beside it.
struct Stores {
    _dir: tempfile::TempDir,
    work: WorkGraph,
    _settings: SettingsDb,
    columns: DeclaredColumns,
}

async fn stores(format: BoardFormat) -> Stores {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
    let path = root.join("work.db");
    prepare_board_file(path.as_std_path(), format).expect("board file");
    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("work.db");
    assert_eq!(work.format(), format);
    let settings = SettingsDb::open(root.join("settings.db"))
        .await
        .expect("settings.db");
    settings
        .board_recipients_set(&BoardRecipients {
            default: vec![OTHER.to_owned()],
        })
        .await
        .expect("recipients");
    let columns = board_columns(&settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    Stores {
        _dir: dir,
        work,
        _settings: settings,
        columns,
    }
}

impl Stores {
    /// A card to the reader and a comment on it to the reader and another.
    async fn card_with_comment(&self) -> (WorkNode, WorkNode) {
        let card = self
            .work
            .create_card(
                NewCard {
                    key: "c".to_owned(),
                    author: who(crate::DEVELOPER),
                    title: "card c".to_owned(),
                    column: "backlog".to_owned(),
                    body: "body".to_owned(),
                    to: vec![READER.to_owned()],
                },
                &self.columns,
            )
            .await
            .expect("card");
        let said = self
            .work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "c-said".to_owned(),
                    author: who(crate::DEVELOPER),
                    body: "words".to_owned(),
                    to: vec![READER.to_owned(), OTHER.to_owned()],
                },
                &[(WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .expect("comment");
        (card, said)
    }

    async fn graph_receipts(&self, item: &NodeId) -> Vec<Receipt> {
        self.work
            .receipts_of(std::slice::from_ref(item))
            .await
            .expect("receipts")
            .remove(item)
            .expect("every item asked for is listed")
    }

    async fn head_receipts(&self, item: &NodeId) -> Vec<Receipt> {
        self.work
            .head()
            .await
            .expect("head")
            .receipts_of(item)
            .expect("receipts")
    }

    /// Of `item`, whether a reader going by `name` still has it to receive.
    async fn owes(&self, name: &str, item: &NodeId) -> bool {
        let at = self.work.high_water().await.expect("mark");
        let (kept, _, _) = self
            .work
            .without_received(
                vec![item.clone()],
                &[name.to_owned()],
                at,
                &HashSet::new(),
                None,
            )
            .await
            .expect("without received");
        kept.contains(item)
    }
}

/// The receipts a Legacy file lists for the comment after the reader's
/// Delivered, then Received: by the graph read, and by a fresh head.
struct Legacy {
    graph: Vec<Receipt>,
    head: Vec<Receipt>,
    reader_owes: bool,
    other_owes: bool,
}

async fn legacy() -> Legacy {
    let s = stores(BoardFormat::Legacy).await;
    let (_, said) = s.card_with_comment().await;
    for stage in [ReceiptStage::Delivered, ReceiptStage::Received] {
        s.work
            .record_receipt(&said.id, &who(READER), stage)
            .await
            .expect("receipt");
    }
    Legacy {
        graph: s.graph_receipts(&said.id).await,
        head: s.head_receipts(&said.id).await,
        reader_owes: s.owes(READER, &said.id).await,
        other_owes: s.owes(OTHER, &said.id).await,
    }
}

fn port_stage(stage: ReceiptStage) -> WorkReceiptStage {
    match stage {
        ReceiptStage::Delivered => WorkReceiptStage::Delivered,
        ReceiptStage::Received => WorkReceiptStage::Received,
        ReceiptStage::Pushed => WorkReceiptStage::Pushed,
    }
}

/// Stamps the reader's `stage` on `item` with the time text Legacy recorded.
async fn stamp(s: &Stores, item: &NodeId, stage: ReceiptStage, like: &[Receipt]) {
    let at = like
        .iter()
        .find(|receipt| receipt.stage == stage)
        .expect("Legacy recorded the stage")
        .at
        .clone();
    let stamped = s
        .work
        .storage
        .stamp_work_receipts(
            &s.work.scope,
            &[WorkReceiptStamp {
                item: item.clone(),
                recipient: READER.to_owned(),
                stage: port_stage(stage),
                at,
            }],
        )
        .await
        .expect("stamped");
    assert_eq!(stamped.written, vec![true], "{stage:?}: the stamp wrote");
}

/// Every receipt read on a Compact file answers from its table. Fails while
/// the reads look for receipt nodes, which a stamp never writes: the lists
/// come back empty, the held head and the card's mark stay where they were,
/// and the reader still owes the comment.
#[tokio::test]
async fn compact_receipt_reads_answer_from_the_table_as_legacy_reads_nodes() {
    let legacy = legacy().await;
    assert_eq!(legacy.graph.len(), 2, "control: Legacy lists both stages");
    assert!(!legacy.reader_owes && legacy.other_owes, "control: Legacy");

    let s = stores(BoardFormat::Compact).await;
    let (card, said) = s.card_with_comment().await;
    let mut early = s.work.head().await.expect("head before the stamps");
    let before = s.work.board_head().await.expect("board before the stamps");
    let touched_before = *before.touched().get(&card.id).expect("card held");
    assert!(s.owes(READER, &said.id).await, "control: owed before");

    for stage in [ReceiptStage::Delivered, ReceiptStage::Received] {
        stamp(&s, &said.id, stage, &legacy.graph).await;
    }
    let at = s.work.high_water().await.expect("mark");
    assert!(at > before.head.at(), "control: a stamp moves the mark");

    assert_eq!(
        s.graph_receipts(&said.id).await,
        legacy.graph,
        "the graph read lists what Legacy lists, in the same order"
    );
    assert_eq!(
        s.head_receipts(&said.id).await,
        legacy.head,
        "a fresh head lists what Legacy's lists, in the same order"
    );
    let thread = s
        .work
        .card_thread_head_at(&card.id, at)
        .await
        .expect("thread head");
    assert_eq!(
        thread.receipts_of(&said.id).expect("receipts"),
        legacy.head,
        "a card's thread head holds its entries' receipts"
    );
    let (to_other, _, _) = s
        .work
        .recipient_head_cached_at(&[OTHER.to_owned()], at, None)
        .await
        .expect("recipient head");
    assert_eq!(
        to_other.receipts_of(&said.id).expect("receipts"),
        legacy.head,
        "a recipient head holds the receipts of what it delivers"
    );

    early.refresh(&s.work, at).await.expect("refresh");
    assert_eq!(
        early.receipts_of(&said.id).expect("receipts"),
        legacy.head,
        "a head read before the stamps and moved forward sees them"
    );
    let after = s.work.board_head().await.expect("board after the stamps");
    assert_eq!(after.head.at(), at, "control: the held board moved");
    assert_eq!(
        after.head.receipts_of(&said.id).expect("receipts"),
        legacy.head,
        "the held board moved forward sees the stamps"
    );
    let touched_after = *after.touched().get(&card.id).expect("card held");
    assert!(
        touched_after > touched_before,
        "the card's mark moves with a stamp on its comment: {touched_before:?} -> {touched_after:?}"
    );

    assert_eq!(
        s.owes(READER, &said.id).await,
        legacy.reader_owes,
        "the reader received the comment"
    );
    assert_eq!(
        s.owes(OTHER, &said.id).await,
        legacy.other_owes,
        "another reader still has it to receive"
    );
}

/// An item whose reader was added back stays owed to that reader although
/// the reader has a Received receipt on it, on either format.
#[tokio::test]
async fn an_item_a_reader_was_added_back_to_stays_owed_on_either_format() {
    for format in [BoardFormat::Legacy, BoardFormat::Compact] {
        let s = stores(format).await;
        let (_, said) = s.card_with_comment().await;
        s.work
            .record_receipt(&said.id, &who(READER), ReceiptStage::Received)
            .await
            .expect("received");
        assert!(
            !s.owes(READER, &said.id).await,
            "{format}: control: the reader received it"
        );
        let at = s.work.high_water().await.expect("mark");
        let added_back = HashSet::from([said.id.clone()]);
        let (kept, _, _) = s
            .work
            .without_received(
                vec![said.id.clone()],
                &[READER.to_owned()],
                at,
                &added_back,
                None,
            )
            .await
            .expect("without received");
        assert_eq!(
            kept,
            vec![said.id.clone()],
            "{format}: a reader added back still has the item to receive"
        );
    }
}

/// A Delivered or Pushed receipt alone leaves the item owed to its reader;
/// only Received ends what is owed.
#[tokio::test]
async fn an_item_only_delivered_or_pushed_stays_owed_on_either_format() {
    for format in [BoardFormat::Legacy, BoardFormat::Compact] {
        for stage in [ReceiptStage::Delivered, ReceiptStage::Pushed] {
            let s = stores(format).await;
            let (_, said) = s.card_with_comment().await;
            assert!(
                s.owes(READER, &said.id).await,
                "{format}: control: a fresh item is owed"
            );
            s.work
                .record_receipt(&said.id, &who(READER), stage)
                .await
                .expect("first stage");
            assert!(
                s.owes(READER, &said.id).await,
                "{format}: an item only {stage:?} to the reader stays owed"
            );
            s.work
                .record_receipt(&said.id, &who(READER), ReceiptStage::Received)
                .await
                .expect("received");
            assert!(
                !s.owes(READER, &said.id).await,
                "{format}: after {stage:?} then Received the item is not owed"
            );
        }
    }
}

/// A row stamped after a head's pin and then held by that head counts no
/// later than the pin: the head's own mark for the item never passes it.
#[tokio::test]
async fn a_row_held_after_a_heads_pin_counts_no_later_than_the_pin() {
    let s = stores(BoardFormat::Compact).await;
    let (_, said) = s.card_with_comment().await;
    let mut early = s.work.head().await.expect("head before the stamp");
    let pin = early.at();
    s.work
        .record_receipt(&said.id, &who(READER), ReceiptStage::Delivered)
        .await
        .expect("delivered");
    let rows = s
        .work
        .receipt_rows_of(std::slice::from_ref(&said.id))
        .await
        .expect("rows");
    assert!(
        !rows.is_empty() && rows.iter().all(|row| row.seq > pin),
        "control: the stamp lands past the pin: {rows:?}"
    );

    early
        .hold_receipts_of(&s.work, std::slice::from_ref(&said.id))
        .await
        .expect("hold");
    assert_eq!(early.at(), pin, "control: holding rows leaves the pin");
    assert_eq!(
        early.table_receipts_of(&said.id).map(|list| list.len()),
        Some(1),
        "control: the head holds the row"
    );
    assert_eq!(
        early.table_touched(&said.id),
        Some(pin),
        "the row's change counts at the pin, not above it"
    );
    let own = early.own_touched(&said.id).expect("own mark");
    assert!(own <= pin, "the item's mark {own:?} passes the pin {pin:?}");

    let older = s.work.head_at(pin).await.expect("full head at the old pin");
    assert_eq!(
        older.table_touched(&said.id),
        Some(pin),
        "a full head at the old pin holds the later row, counted at its pin"
    );
}
