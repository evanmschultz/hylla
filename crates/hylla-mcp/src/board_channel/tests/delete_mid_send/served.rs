//! A card deleted while the serve's own loop sends a slice, over the pinned
//! rmcp's real service loop and an in-process byte pipe each way, on both
//! board-file formats.

use std::sync::Arc;
use std::time::Duration;

use hylla_test_support::board_format::BOARD_FORMATS;

use super::super::cursor_poll::{ME, OTHER, stores};
use super::super::{author, comment};
use super::{Owed, delete, delivered};
use crate::board_channel::{BoardChannel, Watcher};
use crate::tests_session_end::{Client, served_through};

/// Each pipe holds less than one board item's line, so a send returns only
/// once the client has read most of its line.
const PIPE: usize = 32;

/// Far longer than a slice of three sends takes, so the slice never ends on
/// the interval, and short enough to keep the test quick.
const INTERVAL: Duration = Duration::from_millis(500);

/// Only a backstop for a serve that stops handing items over.
const BACKSTOP: Duration = Duration::from_secs(30);

/// The `item_id` of the next board item the serve sends the client.
async fn next_item(client: &mut Client) -> String {
    loop {
        let line = tokio::time::timeout(BACKSTOP, client.line())
            .await
            .expect("the serve sends again")
            .expect("the serve's stdout is open");
        if let Some(id) = line["params"]["meta"]["item_id"].as_str() {
            return id.to_owned();
        }
    }
}

/// The serve's loop sends three items on three cards. Once the client has
/// read two, and while the third is still being written, the middle card is
/// deleted, so it lands before the slice records anything. The loop goes on:
/// it sends an item written later and then another, the two items left and
/// the later one hold Delivered receipts, and the gone item holds none.
/// Catches a loop that ends on a slice whose receipt write met a gone item.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_deleted_while_the_loop_sends_leaves_the_loop_running() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}: deleted while the loop sends");
        let s = stores(format).await;
        let owed = Owed::new(&s.work).await;
        let watcher = Watcher::start(
            BoardChannel::new(INTERVAL, author(ME), None),
            Arc::clone(&s.work),
            Some(s.settings.clone()),
        );
        let (running, mut client) = served_through(PIPE).await;
        let serve = watcher.run(running.peer().clone());
        let session = async {
            let mut went = vec![next_item(&mut client).await, next_item(&mut client).await];
            delete(Arc::clone(&s.work), owed.cards[1].id.clone()).await;
            went.push(next_item(&mut client).await);
            went.sort();
            let mut all: Vec<String> = owed.all().iter().map(ToString::to_string).collect();
            all.sort();
            assert_eq!(went, all, "{step}: the slice of three");
            let later = comment(&s.work, &owed.cards[0], "later", OTHER, &[ME]).await;
            assert_eq!(next_item(&mut client).await, later.id.to_string(), "{step}");
            // The slice that sent `later` recorded it before the poll that
            // finds `last`, so its receipt is in place once `last` arrives.
            let last = comment(&s.work, &owed.cards[2], "last", OTHER, &[ME]).await;
            assert_eq!(next_item(&mut client).await, last.id.to_string(), "{step}");
            for item in [&owed.said[0], &owed.said[2], &later.id] {
                assert!(delivered(&s.work, item).await, "{step}: {item:?} delivered");
            }
            assert!(
                !delivered(&s.work, &owed.said[1]).await,
                "{step}: the gone item holds no receipt"
            );
        };
        tokio::select! {
            ended = serve => panic!("{step}: the loop ended: {ended:?}"),
            () = session => {}
        }
        running.cancellation_token().cancel();
        running.waiting().await.expect("the session's loop joins");
    }
}
