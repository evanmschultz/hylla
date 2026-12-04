//! A delete or a purge takes an item's receipts with it on either board-file
//! format. A Legacy file closes the receipt nodes with the item; a Compact
//! one removes the item's receipt table rows in the same write. Either way
//! the mark does not fall and the item's key is never made again.

use camino::Utf8PathBuf;
use futures::TryStreamExt;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{ArtifactRef, NodeId, Scope};
use hylla_storage::WorkReceiptRow;
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_work::{
    ArchivePurgePolicy, Author, DeclaredColumns, NewCard, NewWorkNode, ReceiptStage, WorkEdgeKind,
    WorkError, WorkGraph, WorkNode, WorkNodeKind,
};

const READER: &str = "orchestrator";

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn who(name: &str) -> Author {
    Author::new(name).expect("author")
}

fn scope() -> Scope {
    Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"))
}

fn columns() -> DeclaredColumns {
    DeclaredColumns::new(["todo"]).expect("columns")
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

fn new_card(key: &str) -> NewCard {
    NewCard {
        key: key.to_owned(),
        author: who("developer"),
        title: format!("card {key}"),
        column: "todo".to_owned(),
        body: "body".to_owned(),
        to: vec![READER.to_owned()],
    }
}

/// A card and a comment on it, each to the reader, with the reader's
/// Delivered on both and Received on the comment. Returns the card, the
/// comment and the receipts' ids.
async fn stamped_thread(work: &WorkGraph, key: &str) -> (WorkNode, WorkNode, Vec<NodeId>) {
    let card = work
        .create_card(new_card(key), &columns())
        .await
        .expect("card");
    let said = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: format!("{key}-said"),
                author: who("developer"),
                body: "a remark".to_owned(),
                to: vec![READER.to_owned()],
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("comment");
    let mut receipts = Vec::new();
    for (item, stage) in [
        (&card.id, ReceiptStage::Delivered),
        (&said.id, ReceiptStage::Delivered),
        (&said.id, ReceiptStage::Received),
    ] {
        receipts.push(
            work.record_receipt(item, &who(READER), stage)
                .await
                .expect("receipt")
                .id,
        );
    }
    (card, said, receipts)
}

/// The receipt table rows of `items` on a Compact file.
async fn table_rows(work: &WorkGraph, items: &[NodeId]) -> Vec<WorkReceiptRow> {
    work.storage()
        .work_receipts_of_items(&scope(), items)
        .try_collect()
        .await
        .expect("table rows")
}

/// Before the item goes: its receipts are there, as nodes or as rows.
async fn assert_receipts_held(work: &WorkGraph, items: &[NodeId], receipts: &[NodeId]) {
    match work.format() {
        BoardFormat::Legacy => {
            for id in receipts {
                assert!(work.node(id).await.is_ok(), "control: {id} is open");
            }
        }
        BoardFormat::Lean => unreachable!("no board suite runs over Lean"),
        BoardFormat::Compact => assert_eq!(
            table_rows(work, items).await.len(),
            2,
            "control: one row per item for the reader"
        ),
    }
}

/// After the item goes: no receipt of it is left, as a node or as a row.
async fn assert_receipts_gone(
    work: &WorkGraph,
    items: &[NodeId],
    receipts: &[NodeId],
    format: BoardFormat,
) {
    match format {
        BoardFormat::Legacy => {
            for id in receipts {
                assert!(work.node(id).await.is_err(), "{id} closes with its item");
            }
        }
        BoardFormat::Lean => unreachable!("no board suite runs over Lean"),
        BoardFormat::Compact => {
            let left = table_rows(work, items).await;
            assert!(left.is_empty(), "rows outlive their items: {left:?}");
        }
    }
    let listed = work.receipts_of(items).await.expect("receipts of");
    assert!(
        listed.values().all(Vec::is_empty),
        "{format}: receipts listed on a gone item: {listed:?}"
    );
}

/// The error a create of `key` gives once its card is gone.
async fn create_again(work: &WorkGraph, key: &str) -> std::mem::Discriminant<WorkError> {
    let again = work
        .create_card(new_card(key), &columns())
        .await
        .expect_err("a gone card's key is never made again");
    assert!(
        matches!(again, WorkError::AlreadyExists { .. }),
        "{}: {again:?}",
        work.format()
    );
    std::mem::discriminant(&again)
}

/// A card delete takes the receipts on the card and on its comment. Fails on
/// Compact while a delete leaves the items' rows in the table.
#[tokio::test]
async fn a_card_delete_takes_its_items_receipts_on_either_format() {
    let mut refusals = Vec::new();
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open_as(&dir, format).await;
        let (card, said, receipts) = stamped_thread(&work, "c").await;
        let items = [card.id.clone(), said.id.clone()];
        assert_receipts_held(&work, &items, &receipts).await;
        let before = work.high_water().await.expect("mark");

        work.delete_card(&card).await.expect("delete");

        assert_receipts_gone(&work, &items, &receipts, format).await;
        let after = work.high_water().await.expect("mark after");
        assert!(
            after > before,
            "{format}: the mark falls: {before:?} -> {after:?}"
        );
        refusals.push(create_again(&work, "c").await);
    }
    assert!(
        refusals.windows(2).all(|pair| pair[0] == pair[1]),
        "one refusal on both formats"
    );
}

/// An archive purge takes the receipts on the purged card and its comment.
/// Fails on Compact while a purge leaves the items' rows in the table.
#[tokio::test]
async fn an_archive_purge_takes_its_items_receipts_on_either_format() {
    let mut refusals = Vec::new();
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open_as(&dir, format).await;
        let (card, said, receipts) = stamped_thread(&work, "p").await;
        let items = [card.id.clone(), said.id.clone()];
        work.archive_card(&card, who("developer"))
            .await
            .expect("archive");
        assert_receipts_held(&work, &items, &receipts).await;
        let before = work.high_water().await.expect("mark");

        let policy = ArchivePurgePolicy::new(vec!["keeper".into()], Vec::new())
            .expect("policy")
            .with_declaration(hylla_settings::shipped_archive_purge().expect("declared"));
        let plan = work.plan_archive_purge(&policy).await.expect("plan");
        assert_eq!(
            plan.delete_keys,
            ["p"],
            "{format}: control: the card is planned"
        );
        let purged = work.execute_archive_purge(&plan).await.expect("purge");
        assert_eq!(purged.cards_closed, 1, "{format}");

        assert_receipts_gone(&work, &items, &receipts, format).await;
        let after = work.high_water().await.expect("mark after");
        assert!(
            after > before,
            "{format}: the mark falls: {before:?} -> {after:?}"
        );
        refusals.push(create_again(&work, "p").await);
    }
    assert!(
        refusals.windows(2).all(|pair| pair[0] == pair[1]),
        "one refusal on both formats"
    );
}
