//! What the board embedding queue and its vectors leave in `work.db` once the
//! worker has drained them: a measurement printed under `--no-capture`. It
//! holds no size; it holds only that a drain empties the queue of every piece
//! it embeds and keeps the row of every piece it holds back.
//!
//! Each measure point first runs `PRAGMA wal_checkpoint(TRUNCATE)` on a plain
//! connection, as the board size budget does, so the file holds every write and
//! the numbers of one point compare with the next. The log's size is read just
//! before that checkpoint, and again after it.

use crate::board_embed_rig as rig;

use hylla_work::{Author, NewCard, NewWorkNode, ReceiptStage, WorkEdgeKind, WorkNodeKind};
use rig::{Rig, columns, orch, until_idle};

/// Actions of each kind in one batch, as the board size budget measures them.
const N: usize = 50;
const RECIPIENT: &str = "orch";
const CARD_BODY: &str = "a card body of ordinary length, a sentence or two about the work.";
const COMMENT_BODY: &str = "a remark of ordinary length on the card.";

/// The vector table the board embedding publish writes.
const VECTORS: &str = "node_embeddings";
const QUEUE: &str = "board_embed_queue";

struct Size {
    queue_rows: i64,
    queue_payload: i64,
    vector_rows: i64,
    vector_payload: i64,
    page_count: i64,
    freelist_count: i64,
    page_size: i64,
    file_bytes: u64,
    wal_before: u64,
    wal_after: u64,
    busy: i64,
}

impl Size {
    fn used(&self) -> i64 {
        (self.page_count - self.freelist_count) * self.page_size
    }
}

fn file_len(path: &str) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}

/// Payload bytes of `table` with its indexes, from `dbstat`.
fn payload(conn: &rusqlite::Connection, table: &str) -> i64 {
    conn.query_row(
        "SELECT coalesce(sum(d.payload), 0) FROM dbstat d
         JOIN sqlite_master m ON m.name = d.name WHERE m.tbl_name = ?1",
        [table],
        |r| r.get(0),
    )
    .expect("dbstat payload")
}

fn measure(rig: &Rig, phase: &str) -> Size {
    let wal = format!("{}-wal", rig.path);
    let wal_before = file_len(&wal);
    let conn = rig::raw(&rig.path);
    let busy: i64 = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))
        .expect("checkpoint");
    let pragma = |name: &str| -> i64 {
        conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
            .expect("pragma")
    };
    let count = |table: &str| -> i64 {
        conn.query_row(&format!("SELECT count(*) FROM \"{table}\""), [], |r| {
            r.get(0)
        })
        .expect("count")
    };
    let size = Size {
        queue_rows: count(QUEUE),
        queue_payload: payload(&conn, QUEUE),
        vector_rows: count(VECTORS),
        vector_payload: payload(&conn, VECTORS),
        page_count: pragma("page_count"),
        freelist_count: pragma("freelist_count"),
        page_size: pragma("page_size"),
        file_bytes: file_len(rig.path.as_str()),
        wal_before,
        wal_after: file_len(&wal),
        busy,
    };
    println!(
        "SIZE-AFTER-DRAIN phase={phase} queue_rows={} queue_payload_bytes={} vector_rows={} \
         vector_payload_bytes={} page_count={} freelist_count={} page_size={} \
         used_page_bytes={} file_bytes={} wal_bytes={} wal_bytes_before_checkpoint={} \
         checkpoint_busy={}",
        size.queue_rows,
        size.queue_payload,
        size.vector_rows,
        size.vector_payload,
        size.page_count,
        size.freelist_count,
        size.page_size,
        size.used(),
        size.file_bytes,
        size.wal_after,
        size.wal_before,
        size.busy,
    );
    size
}

/// `N` card creates, `N` plain comments and `N` addressed comments, each read
/// by its recipient, as the board size budget writes them.
async fn write_batch(rig: &Rig, round: &str) {
    let recipient = Author::new(RECIPIENT).expect("recipient");
    let declared = columns();
    let mut cards = Vec::with_capacity(N);
    for i in 0..N {
        let card = rig
            .work
            .create_card(
                NewCard {
                    key: format!("{round}-card-{i:05}"),
                    author: orch(),
                    title: format!("Measured card {round} {i:05}"),
                    column: "todo".to_owned(),
                    body: CARD_BODY.to_owned(),
                    to: Vec::new(),
                },
                &declared,
            )
            .await
            .expect("card");
        cards.push(card.id);
    }
    let comment = |key: String, to: Vec<String>| NewWorkNode {
        kind: WorkNodeKind::Comment,
        key,
        author: orch(),
        body: COMMENT_BODY.to_owned(),
        to,
    };
    for (i, id) in cards.iter().enumerate() {
        rig.work
            .create(
                comment(format!("{round}-plain-{i}"), Vec::new()),
                &[(WorkEdgeKind::On, id.clone())],
            )
            .await
            .expect("comment");
    }
    for (i, id) in cards.iter().enumerate() {
        let item = rig
            .work
            .create(
                comment(format!("{round}-addressed-{i}"), vec![RECIPIENT.to_owned()]),
                &[(WorkEdgeKind::On, id.clone())],
            )
            .await
            .expect("addressed comment");
        rig.work
            .record_receipts(
                std::slice::from_ref(&item.id),
                &recipient,
                ReceiptStage::Delivered,
            )
            .await
            .expect("delivered");
        rig.work
            .record_receipt(&item.id, &recipient, ReceiptStage::Received)
            .await
            .expect("received");
    }
}

#[tokio::test]
async fn the_board_file_after_each_drain_of_the_embedding_queue() {
    let rig = Rig::plain(true).await;
    let (mut worker, _) = rig.worker();

    write_batch(&rig, "a").await;
    measure(&rig, "A");
    until_idle(&mut worker).await;
    let b = measure(&rig, "B");
    assert_eq!(b.queue_rows, 0, "the drain embeds every piece of round A");

    write_batch(&rig, "c").await;
    measure(&rig, "C");
    until_idle(&mut worker).await;
    let d = measure(&rig, "D");
    assert_eq!(d.queue_rows, 0, "the drain embeds every piece of round C");
}

mod real_wait {
    use super::*;

    /// Held pieces: cards in a private column with their comments, and comments
    /// while the comments switch is off. A drain keeps every held row.
    #[tokio::test]
    async fn a_drain_keeps_the_queue_row_of_every_piece_it_holds_back() {
        const HELD: usize = 10;

        let rig = Rig::plain(true).await;
        for i in 0..HELD {
            let card = rig
                .card(&format!("hid-{i}"), "secret", "hidden", CARD_BODY)
                .await;
            rig.entry(
                WorkNodeKind::Comment,
                &format!("hid-{i}-c"),
                &card.id,
                COMMENT_BODY,
            )
            .await;
        }
        let (mut worker, _) = rig.worker();
        until_idle(&mut worker).await;
        let private = measure(&rig, "held-private");
        assert_eq!(
            private.queue_rows,
            i64::try_from(2 * HELD).expect("fits"),
            "every private card and its comment keeps its row"
        );

        let rig = Rig::plain(false).await;
        for i in 0..HELD {
            let card = rig
                .card(&format!("open-{i}"), "todo", "open", CARD_BODY)
                .await;
            rig.entry(
                WorkNodeKind::Comment,
                &format!("open-{i}-c"),
                &card.id,
                COMMENT_BODY,
            )
            .await;
        }
        let (mut worker, _) = rig.worker();
        until_idle(&mut worker).await;
        let comments_off = measure(&rig, "held-comments-off");
        assert_eq!(
            comments_off.queue_rows,
            i64::try_from(HELD).expect("fits"),
            "every comment keeps its row while comments are off; every card is embedded"
        );
    }
}
