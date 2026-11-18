//! A cursor across a card delete, on both board-file formats: the delete
//! takes the items' receipts with it, and a reader that was owed them owes
//! nothing for them after its next advance.

use hylla_test_support::board_format::BOARD_FORMATS;

use super::{CursorAdvance, OTHER, READER, ROOMY, Reader, stores};
use crate::ReceiptStage;

/// A reader owed a card and its comment, each with the reader's Delivered,
/// advances past the card's delete without error, owes neither, holds no
/// receipt on either, and matches a full read at every step.
#[tokio::test]
async fn a_cursor_that_owed_a_deleted_comment_owes_nothing_for_it() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let at = |step: &str| format!("{format:?}: {step}");
        let mut r = Reader::new(&[READER], ROOMY);
        let card = s.card("c", &[READER]).await;
        let said = s.comment(&card.id, "c-said", OTHER, &[READER]).await;
        s.receipt(&card.id, READER, ReceiptStage::Delivered).await;
        s.receipt(&said.id, READER, ReceiptStage::Delivered).await;
        r.step(&s.work, &at("owed")).await;
        assert!(r.owes(&said.id), "{}", at("control: the comment is owed"));

        s.work.delete_card(&card).await.expect("delete");
        r.step(&s.work, &at("the delete")).await;
        let head = r.cursor.head().expect("a held cursor");
        for item in [&card.id, &said.id] {
            assert!(!r.owes(item), "{}: {item} is still owed", at("the delete"));
            assert!(
                !head.ids_contains(item),
                "{}: {item} is still held",
                at("the delete")
            );
            assert!(
                head.table_receipts_of(item)
                    .is_none_or(|receipts| receipts.is_empty()),
                "{}: the head holds a row of {item}",
                at("the delete")
            );
        }
        assert_eq!(
            r.step(&s.work, &at("nothing written")).await,
            CursorAdvance::Skipped
        );
    }
}
