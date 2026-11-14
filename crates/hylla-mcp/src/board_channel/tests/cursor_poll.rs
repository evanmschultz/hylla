//! A served poll on the cursor, on both board-file formats: a write that
//! reaches nothing the session holds reads no head, maps no payload row and
//! keeps the send queue; a write that does reach it hands over what a full
//! read would; a restart and a failed read fall back to the full read and
//! lose nothing; a write between a poll's sample and its read goes once, on
//! that poll when it reads and on the next when it stops at its sample.

use std::cell::OnceCell;
use std::sync::Arc;

use camino::Utf8PathBuf;
use hylla_model::NodeId;
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_work::{CursorAdvance, FullReadReason, ReceiptStage, WorkGraph};

use super::{
    ask, author, card, cascade, channel, comment, owed_from_scratch, polling_settings, take,
    tick_hands,
};
use crate::board_channel::{ChannelEvent, Watcher};

/// The name `channel(None)` speaks for.
pub(super) const ME: &str = "orchestrator";
pub(super) const OTHER: &str = "planner";

/// A real `work.db` of one format and a real `settings.db` beside it.
pub(super) struct Stores {
    pub(super) dir: tempfile::TempDir,
    pub(super) work: Arc<WorkGraph>,
    pub(super) settings: hylla_settings::SettingsDb,
}

pub(super) async fn stores(format: BoardFormat) -> Stores {
    let dir = tempfile::tempdir().expect("tempdir");
    prepare_board_file(&dir.path().join("work.db"), format).expect("board file");
    let work = super::work(&dir).await;
    assert_eq!(work.format(), format);
    let settings = polling_settings(&dir).await;
    Stores {
        dir,
        work,
        settings,
    }
}

impl Stores {
    /// A serve of [`ME`] on these stores.
    pub(super) fn serve(&self) -> Watcher {
        Watcher::start(
            channel(None),
            Arc::clone(&self.work),
            Some(self.settings.clone()),
        )
    }
}

pub(super) fn ids(events: &[ChannelEvent]) -> Vec<NodeId> {
    events.iter().map(|event| event.item.clone()).collect()
}

/// What one poll handed over, what it cost the graph's own file reader, and
/// the read it made: `None` when it stopped before reading.
pub(super) struct Polled {
    pub(super) events: Vec<ChannelEvent>,
    payload_rows: u64,
    steps: u64,
    pub(super) read: Option<CursorAdvance>,
    /// The heads the poll scanned for what is due.
    scans: usize,
}

pub(super) async fn polled(watcher: &mut Watcher) -> Polled {
    let work = Arc::clone(&watcher.work);
    let rows = work.reader_payload_row_count().expect("own file reader");
    let steps = work.reader_vm_step_count().expect("own file reader");
    let reads = watcher.read.advances.len();
    let scans = watcher.read.scans;
    let events = watcher.poll().await.expect("poll");
    assert!(watcher.read.advances.len() <= reads + 1, "one read a poll");
    Polled {
        events,
        payload_rows: work.reader_payload_row_count().expect("own file reader") - rows,
        steps: work.reader_vm_step_count().expect("own file reader") - steps,
        read: watcher.read.advances.get(reads).copied(),
        scans: watcher.read.scans - scans,
    }
}

/// Holds `polled` to a poll that kept its head: no head read, no scan of the
/// kept head, nothing handed over, and no payload row but the `own` receipt
/// rows the session wrote since the last read, which the change read maps to
/// learn their stage. A scan of a kept head maps no payload row, so only the
/// scan count shows one.
pub(super) fn kept(polled: &Polled, step: &str, own: u64) {
    assert_eq!(polled.read, Some(CursorAdvance::Skipped), "{step}");
    assert_eq!(polled.scans, 0, "{step}: a kept head is scanned again");
    assert!(
        polled.payload_rows <= own,
        "{step}: {} payload rows read, {own} own receipts",
        polled.payload_rows
    );
    assert!(
        polled.events.is_empty(),
        "{step}: {:?}",
        ids(&polled.events)
    );
}

pub(super) fn applied(read: Option<CursorAdvance>) -> bool {
    matches!(read, Some(CursorAdvance::Applied { .. }))
}

/// The first red test. A poll after a write that is not the session's (a
/// card and a comment to someone else) reads no head and maps no payload
/// row, on a board of some hundred cards with a backlog owed to the session.
/// Catches a poll that reads everything addressed to the session whenever
/// the board's mark moves: that read maps every owed item again.
#[tokio::test]
async fn an_unrelated_write_reads_no_head_and_no_payload_row() {
    const CARDS: usize = 120;
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let mut owed = Vec::new();
        for n in 0..CARDS {
            let on = card(&s.work, &format!("c{n}"), "developer", &[OTHER]).await;
            if n % 4 == 0 {
                let said = comment(&s.work, &on, &format!("owed-{n}"), OTHER, &[ME]).await;
                owed.push(said.id);
            }
        }
        let mut watcher = s.serve();
        let first = take(&mut watcher).await;
        let mut sent = ids(&first);
        sent.sort();
        owed.sort();
        assert_eq!(sent, owed, "{format:?}: the backlog is handed over");
        let delivered = u64::try_from(owed.len()).expect("a count");
        kept(
            &polled(&mut watcher).await,
            &format!("{format:?}: its own deliveries"),
            delivered,
        );
        let elsewhere = card(&s.work, "elsewhere", "developer", &[OTHER]).await;
        comment(&s.work, &elsewhere, "elsewhere-said", "developer", &[OTHER]).await;
        kept(
            &polled(&mut watcher).await,
            &format!("{format:?}: a card and a comment to someone else"),
            0,
        );
        let head = watcher.read.view().expect("a held head");
        assert!(
            owed.iter().all(|id| head.is_delivery_candidate(id)),
            "{format:?}: the backlog is still owed, as nothing received it"
        );
    }
}

/// A receipt by another recipient on an item the session is owed reads no
/// head and hands over nothing. Catches a poll that wakes on every receipt.
#[tokio::test]
async fn another_recipients_receipt_reads_no_head() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let both = card(&s.work, "both", "developer", &[ME, OTHER]).await;
        let mut watcher = s.serve();
        assert_eq!(
            ids(&take(&mut watcher).await),
            std::slice::from_ref(&both.id)
        );
        kept(
            &polled(&mut watcher).await,
            &format!("{format:?}: delivered"),
            1,
        );
        for stage in [ReceiptStage::Delivered, ReceiptStage::Received] {
            s.work
                .record_receipt(&both.id, &author(OTHER), stage)
                .await
                .expect("their receipt");
            kept(
                &polled(&mut watcher).await,
                &format!("{format:?}: their {stage:?}"),
                0,
            );
        }
    }
}

/// The session's own Delivered receipt, which this serve writes when it
/// hands an item over, reads no head on the next poll and sends nothing
/// twice; the poll after it stops at the sample. Catches a serve that wakes
/// itself with its own write.
#[tokio::test]
async fn the_sessions_own_delivery_reads_no_head() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let on = card(&s.work, "mine", "developer", &[ME]).await;
        let said = comment(&s.work, &on, "said", OTHER, &[ME]).await;
        let mut watcher = s.serve();
        let first = polled(&mut watcher).await;
        assert_eq!(
            first.read,
            Some(CursorAdvance::Full(FullReadReason::NoCursor)),
            "{format:?}"
        );
        let mut first_ids = ids(&first.events);
        first_ids.sort();
        let mut written = vec![on.id.clone(), said.id.clone()];
        written.sort();
        assert_eq!(first_ids, written, "{format:?}");
        watcher
            .delivered_batch(&first.events)
            .await
            .expect("delivered");
        kept(
            &polled(&mut watcher).await,
            &format!("{format:?}: its own delivery"),
            2,
        );
        let quiet = polled(&mut watcher).await;
        assert_eq!(
            quiet.read, None,
            "{format:?}: nothing written, nothing read"
        );
        assert!(quiet.events.is_empty(), "{format:?}");
    }
}

/// One new item among N the session was sent before hands over exactly that
/// item, and costs the same payload rows and SQLite steps at N = 100 as at
/// N = 1,000. Catches a poll whose cost follows what the session was ever
/// sent, as the full read's does.
#[tokio::test]
async fn one_new_item_costs_the_same_however_many_were_sent_before() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let mut watcher = s.serve();
        let pile = card(&s.work, "pile", "developer", &[]).await;
        let mut sent_before = 0;
        let mut costs = Vec::new();
        for total in [100, 1_000] {
            let mut old = Vec::new();
            while sent_before < total {
                let key = format!("old-{sent_before}");
                old.push(comment(&s.work, &pile, &key, OTHER, &[ME]).await.id);
                sent_before += 1;
            }
            s.work
                .record_receipts(&old, &author(ME), ReceiptStage::Received)
                .await
                .expect("received");
            assert!(watcher.poll().await.expect("caught up").is_empty());
            let fresh = card(&s.work, &format!("fresh-{total}"), "developer", &[]).await;
            kept(
                &polled(&mut watcher).await,
                &format!("{format:?}: a card to no one"),
                0,
            );
            let new = comment(&s.work, &fresh, &format!("new-{total}"), OTHER, &[ME]).await;
            let step = format!("{format:?}: one new among {total}");
            let one = polled(&mut watcher).await;
            assert!(applied(one.read), "{step}: {:?}", one.read);
            assert_eq!(ids(&one.events), std::slice::from_ref(&new.id), "{step}");
            println!(
                "{step}: payload_rows={} steps={}",
                one.payload_rows, one.steps
            );
            assert!(one.payload_rows > 0, "{step}: the read is counted");
            costs.push((one.payload_rows, one.steps));
            watcher.delivered_batch(&one.events).await.expect("sent");
            s.work
                .record_receipt(&new.id, &author(ME), ReceiptStage::Received)
                .await
                .expect("received");
            assert!(watcher.poll().await.expect("received").is_empty());
        }
        assert_eq!(
            costs[0], costs[1],
            "{format:?}: one new item costs more after more were sent"
        );
    }
}

/// Measures, not a limit: what a poll that a change reaches costs while a
/// backlog is owed, sent and not yet received. The cursor reads every owed
/// item's row again on such a poll, so the cost grows with the backlog.
#[tokio::test]
async fn a_reached_poll_under_an_owed_backlog_is_measured() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let mut watcher = s.serve();
        let pile = card(&s.work, "pile", "developer", &[]).await;
        let mut owed = 0;
        for total in [100, 400] {
            while owed < total {
                comment(&s.work, &pile, &format!("owed-{owed}"), OTHER, &[ME]).await;
                owed += 1;
            }
            let backlog = take(&mut watcher).await;
            assert!(!backlog.is_empty(), "{format:?}: the backlog goes");
            assert!(watcher.poll().await.expect("own deliveries").is_empty());
            let fresh = card(&s.work, &format!("fresh-{total}"), "developer", &[]).await;
            let new = comment(&s.work, &fresh, &format!("new-{total}"), OTHER, &[ME]).await;
            let one = polled(&mut watcher).await;
            assert!(applied(one.read), "{format:?}: {:?}", one.read);
            assert_eq!(
                ids(&one.events),
                std::slice::from_ref(&new.id),
                "{format:?}"
            );
            println!(
                "{format:?}: one new under {total} owed: payload_rows={} steps={}",
                one.payload_rows, one.steps
            );
            watcher.delivered_batch(&one.events).await.expect("sent");
        }
    }
}

/// A poll that keeps its head keeps the send queue: items a restarted serve
/// queued and has not sent yet go after an unrelated write, once each, in
/// their order. Catches a skip that clears the queue or sends it again.
#[tokio::test]
async fn a_kept_head_keeps_the_send_queue() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let on = card(&s.work, "replays", "developer", &[]).await;
        for n in 0..3 {
            comment(&s.work, &on, &format!("r{n}"), OTHER, &[ME]).await;
        }
        let sent = ids(&take(&mut s.serve()).await);
        assert_eq!(sent.len(), 3, "{format:?}");
        let mut watcher = s.serve();
        let mut pending = Vec::new();
        let mut handed = tick_hands(&mut watcher, &mut pending, || std::future::ready(())).await;
        assert_eq!(handed.len(), 1, "{format:?}: a replay yields the tick");
        let queued = pending.clone();
        assert_eq!(queued.len(), 2, "{format:?}");
        watcher.delivered_batch(&handed).await.expect("sent");
        for (n, next) in queued.iter().enumerate() {
            card(&s.work, &format!("elsewhere-{n}"), "developer", &[OTHER]).await;
            let rows = s.work.reader_payload_row_count().expect("own file reader");
            let reads = watcher.read.advances.len();
            let tick = tick_hands(&mut watcher, &mut pending, || std::future::ready(())).await;
            let step = format!("{format:?}: unrelated write {n}");
            assert_eq!(
                watcher.read.advances[reads..],
                [CursorAdvance::Skipped],
                "{step}"
            );
            // The one row is the receipt this serve wrote for the item before.
            let mapped = s.work.reader_payload_row_count().expect("own file reader") - rows;
            assert!(mapped <= 1, "{step}: {mapped} payload rows read");
            assert_eq!(
                tick,
                std::slice::from_ref(next),
                "{step}: the queue goes on"
            );
            watcher.delivered_batch(&tick).await.expect("sent");
            handed.extend(tick);
        }
        assert!(pending.is_empty(), "{format:?}");
        assert_eq!(ids(&handed), sent, "{format:?}: each once, in order");
        let after = tick_hands(&mut watcher, &mut pending, || std::future::ready(())).await;
        assert!(after.is_empty(), "{format:?}: nothing twice");
    }
}

/// A card that leaves a private column, and an answer that ends a declared
/// Waiting, release what they held: the cursor folds the work write and
/// hands over what a full read does. Opening the column is a settings write,
/// which reads the head whole. Catches a cursor that misses a move or an
/// answer on a card it holds, and one that keeps its head over new settings.
#[tokio::test]
async fn leaving_a_private_column_and_an_answer_release_what_waited() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let board = hylla_work::Board::new(&s.work, &s.settings);
        let developer = author(hylla_work::DEVELOPER);
        s.settings
            .board_column_set_private("done", true)
            .await
            .expect("private");
        let held_card = card(&s.work, "moves", "developer", &[ME]).await;
        let mut watcher = s.serve();
        assert_eq!(
            ids(&take(&mut watcher).await),
            std::slice::from_ref(&held_card.id)
        );

        // Out of a private column: a work write.
        board
            .place(&held_card, &developer, "done", None)
            .await
            .expect("into done");
        let hidden = comment(&s.work, &held_card, "hidden", OTHER, &[ME]).await;
        let inside = take(&mut watcher).await;
        assert!(!ids(&inside).contains(&hidden.id), "{format:?}: {inside:?}");
        let held_card = s.work.node(&held_card.id).await.expect("read");
        board
            .place(&held_card, &developer, "todo", None)
            .await
            .expect("out of done");
        let owed = owed_from_scratch(&watcher).await;
        let out = polled(&mut watcher).await;
        assert!(applied(out.read), "{format:?}: {:?}", out.read);
        assert_eq!(out.events, owed, "{format:?}: out of a private column");
        assert!(ids(&out.events).contains(&hidden.id), "{format:?}");
        watcher.delivered_batch(&out.events).await.expect("sent");

        // An answer ends a declared Waiting.
        let mut delivery = hylla_settings::shipped_board_delivery().expect("shipped");
        let waiting = hylla_settings::BoardDeliveryState::Waiting;
        if !delivery.skip_states.contains(&waiting) {
            delivery.skip_states.push(waiting);
        }
        s.settings
            .board_delivery_set(&delivery)
            .await
            .expect("waiting declared");
        let asked = card(&s.work, "asked", "developer", &[]).await;
        let question = ask(&s.work, &asked, "asked-q", OTHER, "Ready?").await;
        let waits = comment(&s.work, &asked, "waits", OTHER, &[ME]).await;
        let waiting = take(&mut watcher).await;
        assert!(
            !ids(&waiting).contains(&waits.id),
            "{format:?}: {waiting:?}"
        );
        s.work
            .answer(&question, developer.clone(), "Yes.")
            .await
            .expect("answer");
        let owed = owed_from_scratch(&watcher).await;
        let answered = polled(&mut watcher).await;
        assert!(applied(answered.read), "{format:?}: {:?}", answered.read);
        assert_eq!(answered.events, owed, "{format:?}: the answer");
        assert!(ids(&answered.events).contains(&waits.id), "{format:?}");
        watcher
            .delivered_batch(&answered.events)
            .await
            .expect("sent");

        // Opening the column: a settings write alone.
        let held_card = s.work.node(&held_card.id).await.expect("read");
        board
            .place(&held_card, &developer, "done", None)
            .await
            .expect("into done again");
        let kept_in = comment(&s.work, &held_card, "kept-in", OTHER, &[ME]).await;
        assert!(!ids(&take(&mut watcher).await).contains(&kept_in.id));
        s.settings
            .board_column_set_private("done", false)
            .await
            .expect("opened");
        let owed = owed_from_scratch(&watcher).await;
        let opened = polled(&mut watcher).await;
        assert!(
            matches!(opened.read, Some(CursorAdvance::Full(_))),
            "{format:?}: {:?}",
            opened.read
        );
        assert_eq!(opened.events, owed, "{format:?}: the column opened");
        assert!(ids(&opened.events).contains(&kept_in.id), "{format:?}");
    }
}

/// A new serve on the same board replays what was delivered and not
/// received, as a full read finds it, then keeps quiet over a write that is
/// not its own. Catches a restarted serve that trusts a cursor it never read.
#[tokio::test]
async fn a_restart_replays_as_a_full_read_does() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let on = card(&s.work, "before", "developer", &[ME]).await;
        comment(&s.work, &on, "said", OTHER, &[ME]).await;
        let sent = ids(&take(&mut s.serve()).await);
        assert_eq!(sent.len(), 2, "{format:?}");
        let mut again = s.serve();
        let owed = owed_from_scratch(&again).await;
        let replayed = polled(&mut again).await;
        assert_eq!(
            replayed.read,
            Some(CursorAdvance::Full(FullReadReason::NoCursor)),
            "{format:?}"
        );
        assert_eq!(replayed.events, owed, "{format:?}");
        assert_eq!(ids(&replayed.events), sent, "{format:?}");
        assert!(replayed.events.iter().all(|e| e.replay), "{format:?}");
        again.delivered_batch(&replayed.events).await.expect("sent");
        card(&s.work, "elsewhere", "developer", &[OTHER]).await;
        kept(
            &polled(&mut again).await,
            &format!("{format:?}: after the replay"),
            2,
        );
    }
}

/// A read that fails part way through a poll loses nothing: the poll fails,
/// the cursor is dropped, and the next poll reads whole and hands over what
/// was owed. The failure is a store that refuses to read rows, standing in
/// for a storage failure the real adapter cannot be made to produce on
/// demand; the real-path test of the same code is
/// `polling_gate_due_events_failure_keeps_completed_state`. Catches a
/// watcher that keeps a cursor moved past items it never handed over.
#[tokio::test]
async fn a_failed_read_loses_nothing() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let on = card(&s.work, "c", "developer", &[ME]).await;
        let mut watcher = s.serve();
        assert_eq!(ids(&take(&mut watcher).await), std::slice::from_ref(&on.id));
        let said = comment(&s.work, &on, "said", OTHER, &[ME]).await;
        let path = Utf8PathBuf::from_path_buf(s.dir.path().join("work.db")).expect("utf8");
        let inner = hylla_work::open_sqlite_at(&path, &cascade())
            .await
            .expect("second handle");
        let refusing = crate::testing::Faulty {
            nodes: Some(crate::testing::RowFault::Refuse("nodes_by_ids_at")),
            ..crate::testing::Faulty::over(Arc::new(inner))
        };
        let refusing = WorkGraph::from_storage(Arc::new(refusing))
            .await
            .expect("refusing graph");
        let good = std::mem::replace(&mut watcher.work, Arc::new(refusing));
        assert!(watcher.poll().await.is_err(), "{format:?}: the read fails");
        assert!(
            watcher.read.view().is_none(),
            "{format:?}: a failed poll holds no cursor"
        );
        watcher.work = good;
        let owed = owed_from_scratch(&watcher).await;
        let next = polled(&mut watcher).await;
        assert_eq!(
            next.read,
            Some(CursorAdvance::Full(FullReadReason::NoCursor)),
            "{format:?}"
        );
        assert_eq!(next.events, owed, "{format:?}");
        assert_eq!(
            ids(&next.events),
            std::slice::from_ref(&said.id),
            "{format:?}"
        );
    }
}

/// A write by another handle that lands between a poll's sample and its read
/// goes on that poll, once, as a full read finds it, when the poll reads. The
/// first poll reads because a write that reaches no one came before it; the
/// second, at once after, because the first one's write came after its
/// sample. Each poll's own write is the one change that reaches the session.
/// Catches a poll that folds such a write into the cursor and hands it over
/// late or never.
#[tokio::test]
async fn a_write_between_the_sample_and_the_read_goes_on_that_poll() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let rival = super::work(&s.dir).await;
        let on = card(&s.work, "c", "developer", &[ME]).await;
        let mut watcher = s.serve();
        let first = take(&mut watcher).await;
        assert_eq!(ids(&first), std::slice::from_ref(&on.id), "{format:?}");
        card(&s.work, "elsewhere", "developer", &[OTHER]).await;
        for n in 0..2 {
            let step = format!("{format:?}: write {n}");
            let sampled = s.work.data_version().await.expect("sample");
            assert_ne!(sampled, watcher.work_completed, "{step}: the poll reads");
            let between = OnceCell::new();
            let reads = watcher.read.advances.len();
            let key = format!("between-{n}");
            let events = watcher
                .poll_after_sample(|| async {
                    let said = comment(&rival, &on, &key, OTHER, &[ME]).await;
                    between.set(said.id).expect("one write");
                })
                .await
                .expect("poll");
            let between = between.get().expect("the hook ran");
            let read = watcher.read.advances.get(reads).copied();
            assert!(applied(read), "{step}: {read:?}");
            assert_eq!(events, owed_from_scratch(&watcher).await, "{step}");
            assert_eq!(ids(&events), std::slice::from_ref(between), "{step}");
            watcher.delivered_batch(&events).await.expect("sent");
        }
        assert!(take(&mut watcher).await.is_empty(), "{format:?}: once");
    }
}

/// A write that lands between the sample and the read of a poll that stops
/// at its sample, nothing having been written since the poll before, goes on
/// the next poll, once: the stopped poll keeps the sample it took before the
/// write. This is the wait of one poll that
/// `polling_gate_work_commit_after_sample_is_not_consumed` allows, here on
/// both formats and on the cursor. Catches a stopped poll that counts the
/// write as seen, and a cursor that moves on a poll that read nothing.
#[tokio::test]
async fn a_write_between_the_sample_and_the_read_of_an_idle_poll_goes_next() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let rival = super::work(&s.dir).await;
        let on = card(&s.work, "c", "developer", &[ME]).await;
        let mut watcher = s.serve();
        let first = take(&mut watcher).await;
        assert_eq!(ids(&first), std::slice::from_ref(&on.id), "{format:?}");
        // A Legacy full read can rebuild its routes after its sample, so the
        // serve may need a few polls to go idle.
        let mut idle = false;
        for _ in 0..4 {
            assert!(watcher.poll().await.expect("settle").is_empty());
            idle = s.work.data_version().await.expect("sample") == watcher.work_completed;
            if idle {
                break;
            }
        }
        assert!(idle, "{format:?}: the serve goes idle");
        let upto = watcher.read.upto();
        let reads = watcher.read.advances.len();
        let between = OnceCell::new();
        let events = watcher
            .poll_after_sample(|| async {
                let said = comment(&rival, &on, "between", OTHER, &[ME]).await;
                between.set(said.id).expect("one write");
            })
            .await
            .expect("poll");
        let between = between.get().expect("the hook ran");
        assert!(events.is_empty(), "{format:?}: the idle poll stops");
        assert_eq!(watcher.read.advances.len(), reads, "{format:?}: no read");
        assert_eq!(watcher.read.upto(), upto, "{format:?}: the cursor stays");
        let owed = owed_from_scratch(&watcher).await;
        let next = polled(&mut watcher).await;
        assert!(applied(next.read), "{format:?}: {:?}", next.read);
        assert_eq!(next.events, owed, "{format:?}");
        assert_eq!(
            ids(&next.events),
            std::slice::from_ref(between),
            "{format:?}"
        );
        watcher.delivered_batch(&next.events).await.expect("sent");
        assert!(take(&mut watcher).await.is_empty(), "{format:?}: once");
    }
}
