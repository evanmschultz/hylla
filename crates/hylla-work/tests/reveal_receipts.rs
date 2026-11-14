//! A line that sent its card whole, against a real `work.db`: it holds the
//! card back from a reader until that reader has received it, and receiving it
//! receives the card too while the answer names only the line.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::NodeId;
use hylla_work::{
    Author, BoardChange, CardChange, ChangeLine, DeclaredColumns, NewCard, ReceiptStage,
    WorkEdgeKind, WorkGraph, WorkNode,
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

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

async fn open(dir: &tempfile::TempDir) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph")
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
                to: names(&[READER]),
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
                to: names(&[READER]),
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

/// A head of the whole board holds every line as a candidate, so the line's
/// own receipts decide: a Delivered one still holds the card back, and a
/// Received one by the reader lets it go.
#[tokio::test]
async fn a_whole_line_holds_its_card_back_until_the_reader_received_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let (card, line) = sent_whole(&work).await;
    let reader = names(&[READER]);
    let held = |head: &hylla_work::WorkHead| head.sent_whole_to(&card.id, &reader).expect("held");
    assert!(held(&work.head().await.expect("head")), "control: owed");
    work.record_receipt(&line, &who(READER), ReceiptStage::Delivered)
        .await
        .expect("delivered");
    assert!(
        held(&work.head().await.expect("head")),
        "a line delivered but not received still holds its card back"
    );
    work.record_receipt(&line, &who(READER), ReceiptStage::Received)
        .await
        .expect("received");
    assert!(
        !held(&work.head().await.expect("head")),
        "a received line no longer holds its card back"
    );
}

/// Receiving the line receives its card in the same write, and the answer
/// holds the line's write alone.
#[tokio::test]
async fn receiving_a_whole_line_receives_its_card_and_answers_for_the_line_alone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let (card, line) = sent_whole(&work).await;
    let writes = work
        .record_received(std::slice::from_ref(&line), &who(READER), &names(&[READER]))
        .await
        .expect("received");
    assert_eq!(writes.len(), 1, "one write per item asked: {writes:?}");
    let receipts = work
        .receipts_of(&[line.clone(), card.id.clone()])
        .await
        .expect("receipts");
    let received = |item: &NodeId| {
        receipts[item]
            .iter()
            .find(|receipt| receipt.stage == ReceiptStage::Received && receipt.to == READER)
            .map(|receipt| receipt.id.clone())
    };
    assert_eq!(
        received(&line),
        Some(writes[0].node.id.clone()),
        "the answer's write is the line's"
    );
    assert!(
        received(&card.id).is_some(),
        "the card the line carried is received too"
    );
}
