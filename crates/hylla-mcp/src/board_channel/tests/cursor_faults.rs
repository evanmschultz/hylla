//! A served poll on the cursor where a poll fails or stops after the read,
//! and where a receipt reaches an item still in the send queue, on both
//! board-file formats: a scan that fails after the cursor moved loses
//! nothing; a poll after a kept head with nothing written reads nothing; a
//! receipt on a queued item is handed over as a full read hands it over.

use hylla_test_support::board_format::BOARD_FORMATS;
use hylla_test_support::sqlite_fault::damage_with;
use hylla_work::{CursorAdvance, FullReadReason, ReceiptStage, WorkError};

use super::cursor_poll::{ME, OTHER, applied, ids, kept, polled, stores};
use super::{Differential, author, card, comment, decided_ahead, owed_from_scratch, take};
use crate::board_channel::BoardChannelError;

/// A scan that fails after the cursor folded a new item in loses nothing: the
/// poll fails, the cursor is dropped, and once the fault is gone the next
/// poll hands the item over, once, as a full read does. The fault is a
/// damaged decision on the item's card in `settings.db`, which only the scan
/// reads, so the read before it moves the cursor. Damage and repair change a
/// row in place, so the settings a scan depends on read as unchanged and the
/// next poll would trust a kept cursor. Catches a watcher that keeps a cursor
/// moved past an item it never handed over.
#[tokio::test]
async fn a_scan_that_fails_after_the_read_loses_nothing() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let mine = card(&s.work, "mine", "developer", &[]).await;
        decided_ahead(&s.work, &s.settings, &mine).await;
        let mut watcher = s.serve();
        take(&mut watcher).await;
        let path = s.dir.path().join("settings.db");
        // An approval holds no comment, so that column keeps the true value.
        let damage = "UPDATE settings_decisions SET comment = recipients, recipients = '[1]'";
        assert_eq!(damage_with(&path, damage), 1, "{format:?}: one decision");
        let said = comment(&s.work, &mine, "said", OTHER, &[ME]).await;
        let reads = watcher.read.advances.len();
        let failed = watcher.poll().await;
        assert!(
            matches!(
                failed,
                Err(BoardChannelError::Work(WorkError::SettingsDecision(_)))
            ),
            "{format:?}: the scan fails on the decision: {failed:?}"
        );
        let read = watcher.read.advances.get(reads).copied();
        assert!(applied(read), "{format:?}: the read moved first: {read:?}");
        assert!(
            watcher.read.view().is_none(),
            "{format:?}: a failed poll holds no cursor"
        );
        let repair = "UPDATE settings_decisions SET recipients = comment, comment = NULL";
        assert_eq!(damage_with(&path, repair), 1, "{format:?}: repaired");
        let owed = owed_from_scratch(&watcher).await;
        let next = polled(&mut watcher).await;
        assert_eq!(
            next.read,
            Some(CursorAdvance::Full(FullReadReason::NoCursor)),
            "{format:?}"
        );
        assert_eq!(next.events, owed, "{format:?}");
        let handed = ids(&next.events);
        assert_eq!(
            handed.iter().filter(|id| **id == said.id).count(),
            1,
            "{format:?}: the item goes: {handed:?}"
        );
        watcher.delivered_batch(&next.events).await.expect("sent");
        assert!(take(&mut watcher).await.is_empty(), "{format:?}: once");
    }
}

/// After a poll that kept its head, a poll with nothing written since stops
/// at the cursor's mark: no read, no scan and no settings read. Clearing the
/// data-version sample stands for one that moved while the high water did
/// not, as a Legacy route rebuild moves it, so the poll gets past its first
/// stop. Catches a stop that compares the high water with the kept head's
/// mark, not the cursor's: a skip does not move the first.
#[tokio::test]
async fn a_poll_after_a_kept_head_with_nothing_written_reads_nothing() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let on = card(&s.work, "mine", "developer", &[ME]).await;
        let mut watcher = s.serve();
        assert_eq!(ids(&take(&mut watcher).await), std::slice::from_ref(&on.id));
        kept(
            &polled(&mut watcher).await,
            &format!("{format:?}: delivered"),
            1,
        );
        card(&s.work, "elsewhere", "developer", &[OTHER]).await;
        kept(
            &polled(&mut watcher).await,
            &format!("{format:?}: a card to someone else"),
            0,
        );
        let written = s.work.high_water().await.expect("mark");
        assert_eq!(
            watcher.read.upto(),
            Some(written),
            "{format:?}: at the mark"
        );
        assert_ne!(
            watcher.last,
            Some(written),
            "{format:?}: the kept head is below the mark"
        );
        watcher.work_completed = None;
        let before = watcher.read_calls;
        let reads = watcher.read.advances.len();
        assert!(watcher.poll().await.expect("poll").is_empty(), "{format:?}");
        assert_eq!(
            watcher.read_calls.high_water,
            before.high_water + 1,
            "{format:?}: the control: the poll got past its first stop"
        );
        assert_eq!(watcher.read.advances.len(), reads, "{format:?}: no read");
        assert_eq!(watcher.read_calls.head, before.head, "{format:?}: no scan");
        assert_eq!(
            watcher.read_calls.columns, before.columns,
            "{format:?}: no settings read beyond an idle tick's"
        );
    }
}

/// The session's Received receipt on an item queued and not yet sent takes
/// it out of the queue: it is never sent, the rest of the queue goes, and
/// every tick hands over what a full read does. The queue is a restarted
/// serve's replays, which go one a tick. Catches a cursor that keeps a
/// received item owed, and a kept queue that sends it anyway.
#[tokio::test]
async fn a_received_receipt_takes_a_queued_item_out_of_the_queue() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let on = card(&s.work, "replays", "developer", &[]).await;
        for n in 0..3 {
            comment(&s.work, &on, &format!("r{n}"), OTHER, &[ME]).await;
        }
        let sent = ids(&take(&mut s.serve()).await);
        assert_eq!(sent.len(), 3, "{format:?}");
        let mut both = Differential::start(&s.work, &s.settings);
        let first = both.tick_with("restart", || std::future::ready(())).await;
        assert_eq!(ids(&first), sent[..1], "{format:?}: a replay yields");
        assert_eq!(ids(&both.served_pending), sent[1..], "{format:?}: queued");
        s.work
            .record_receipt(&sent[1], &author(ME), ReceiptStage::Received)
            .await
            .expect("received");
        let step = format!("{format:?}: received while queued");
        let after = ids(&both.settle(&step).await);
        assert!(!after.contains(&sent[1]), "{format:?}: {after:?}");
        assert!(after.contains(&sent[2]), "{format:?}: {after:?}");
    }
}

/// A second serve of the same name that hands over an item this serve has
/// queued and not sent leaves this serve the queue a full read builds, and
/// the item goes from it once. The item is queued as `run` queues what a
/// tick's time cap left unsent. A Delivered receipt is written once per name,
/// so only an item no serve had sent yet gets the second serve's receipt.
/// Catches a cursor that takes another serve's delivery for its own.
#[tokio::test]
async fn another_serves_delivery_of_a_queued_item_queues_what_a_full_read_does() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let on = card(&s.work, "c", "developer", &[]).await;
        let mut watcher = s.serve();
        assert!(take(&mut watcher).await.is_empty(), "{format:?}");
        let said = comment(&s.work, &on, "said", OTHER, &[ME]).await;
        let mut pending = Vec::new();
        let before = (watcher.last, watcher.eligibility_completed);
        let fresh = watcher.poll().await.expect("poll");
        watcher.replace_pending(&mut pending, before, fresh);
        let queued = ids(&pending);
        assert_eq!(queued, std::slice::from_ref(&said.id), "{format:?}");
        let theirs = ids(&take(&mut s.serve()).await);
        assert_eq!(theirs, std::slice::from_ref(&said.id), "{format:?}");
        let owed = owed_from_scratch(&watcher).await;
        let before = (watcher.last, watcher.eligibility_completed);
        let fresh = watcher.poll().await.expect("poll");
        watcher.replace_pending(&mut pending, before, fresh);
        assert_eq!(pending, owed, "{format:?}: the queue a full read builds");
        let handed = std::mem::take(&mut pending);
        watcher.delivered_batch(&handed).await.expect("sent");
        assert!(take(&mut watcher).await.is_empty(), "{format:?}: once");
    }
}
