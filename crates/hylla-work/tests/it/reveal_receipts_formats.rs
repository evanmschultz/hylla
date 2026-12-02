//! A line that sent its card whole, on both board-file formats: it holds the
//! card back from a reader until that reader has received it, the owed-items
//! read offers the line and never the card, and receiving the line receives
//! the card in the same write. On a Compact file the receipts are rows of the
//! receipt table, so every answer here comes from the table.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::NodeId;
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_work::{
    Author, BoardChange, CardChange, ChangeLine, DeclaredColumns, NewCard, ReceiptStage,
    WorkEdgeKind, WorkGraph, WorkHead, WorkNode,
};

const READER: &str = "orchestrator";

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn columns() -> DeclaredColumns {
    DeclaredColumns::new(["drafts", "ready"]).expect("columns")
}

fn who(name: &str) -> Author {
    Author::new(name).expect("author")
}

fn reader() -> Vec<String> {
    vec![READER.to_owned()]
}

async fn open_as(dir: &tempfile::TempDir, format: BoardFormat) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    prepare_board_file(path.as_std_path(), format).expect("board file");
    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph");
    assert_eq!(work.format(), format);
    work
}

/// A card the developer moves out of Drafts, and the one line that move
/// writes, sent whole to the reader.
async fn sent_whole(work: &WorkGraph) -> (WorkNode, NodeId) {
    let card = work
        .create_card(
            NewCard {
                key: "sent".to_owned(),
                author: who("developer"),
                title: "card sent".to_owned(),
                column: "drafts".to_owned(),
                body: "body".to_owned(),
                to: reader(),
            },
            &columns(),
        )
        .await
        .expect("card");
    let card = work
        .change_card(
            &card,
            CardChange {
                column: Some("ready".to_owned()),
                ..CardChange::default()
            },
            Vec::new(),
            ChangeLine {
                author: who("developer"),
                body: "Moved from Drafts to Ready.".to_owned(),
                change: BoardChange::Moved {
                    from: "drafts".to_owned(),
                    to: "ready".to_owned(),
                    position: None,
                    revealed: true,
                    concealed: false,
                },
                to: reader(),
            },
            &columns(),
        )
        .await
        .expect("move out");
    let head = work.head().await.expect("head");
    let lines: Vec<NodeId> = head
        .sources_into(&card.id, WorkEdgeKind::On)
        .into_iter()
        .filter(|id| head.node(id).expect("entry").change.is_some())
        .collect();
    assert_eq!(lines.len(), 1, "control: the move wrote one line");
    (card, lines[0].clone())
}

/// What the owed-items read offers the reader now.
async fn owed(work: &WorkGraph) -> Vec<NodeId> {
    let at = work.high_water().await.expect("pin");
    work.recipient_ids_at(&reader(), at).await.expect("owed")
}

/// The time the reader's Received stage on `item` was recorded, if it was.
async fn received_at(work: &WorkGraph, item: &NodeId) -> Option<String> {
    let receipts = work
        .receipts_of(std::slice::from_ref(item))
        .await
        .expect("receipts");
    receipts[item]
        .iter()
        .find(|receipt| receipt.stage == ReceiptStage::Received && receipt.to == READER)
        .map(|receipt| receipt.at.clone())
}

/// A Delivered line still holds its card back; a Received one lets it go.
/// Catches a hold that reads receipt nodes, which a Compact file never has,
/// so its line would never let the card go, or always would.
#[tokio::test]
async fn a_whole_line_holds_its_card_back_on_both_formats() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open_as(&dir, format).await;
        let (card, line) = sent_whole(&work).await;
        let held = |head: &WorkHead| head.sent_whole_to(&card.id, &reader()).expect("held");
        assert!(
            held(&work.head().await.expect("head")),
            "{format:?}: control"
        );
        work.record_receipt(&line, &who(READER), ReceiptStage::Delivered)
            .await
            .expect("delivered");
        assert!(
            held(&work.head().await.expect("head")),
            "{format:?}: delivered, not received, still holds"
        );
        work.record_receipt(&line, &who(READER), ReceiptStage::Received)
            .await
            .expect("received");
        assert!(
            !held(&work.head().await.expect("head")),
            "{format:?}: received lets the card go"
        );
    }
}

/// While the line is owed the owed-items read offers the line and not the
/// card; once the line is received it offers neither. Catches a card that
/// comes back on its own after its line was read.
#[tokio::test]
async fn the_owed_read_offers_the_line_alone_then_nothing_on_both_formats() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open_as(&dir, format).await;
        let (card, line) = sent_whole(&work).await;
        let before = owed(&work).await;
        assert!(before.contains(&line), "{format:?}: {before:?}");
        assert!(!before.contains(&card.id), "{format:?}: {before:?}");
        work.record_received(std::slice::from_ref(&line), &who(READER), &reader())
            .await
            .expect("received");
        let after = owed(&work).await;
        assert!(after.is_empty(), "{format:?}: {after:?}");
    }
}

/// Receiving the line receives its card, the answer holds the line's write
/// alone, and both stages carry the one time the single write stamped.
/// Catches a card receipt left out, or written by a second call with its own
/// time.
#[tokio::test]
async fn receiving_a_whole_line_receives_its_card_on_both_formats() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open_as(&dir, format).await;
        let (card, line) = sent_whole(&work).await;
        let writes = work
            .record_received(std::slice::from_ref(&line), &who(READER), &reader())
            .await
            .expect("received");
        assert_eq!(writes.len(), 1, "{format:?}: {writes:?}");
        assert_eq!(writes[0].item, line, "{format:?}");
        assert!(writes[0].written, "{format:?}");
        let line_at = received_at(&work, &line).await;
        assert_eq!(
            line_at.as_deref(),
            Some(writes[0].at.as_str()),
            "{format:?}"
        );
        let card_at = received_at(&work, &card.id).await;
        assert!(card_at.is_some(), "{format:?}: the card is received too");
        if format == BoardFormat::Compact {
            assert_eq!(card_at, line_at, "{format:?}: one stamp, one time");
        }
    }
}
