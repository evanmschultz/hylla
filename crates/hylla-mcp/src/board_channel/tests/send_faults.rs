//! A slice of sends that ends early, on both board-file formats: every item
//! the transport took is recorded as delivered, in one write, however the
//! slice ends, and the next serve offers what is not received, the items that
//! went marked as sent again.

use std::future::Ready;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use hylla_model::NodeId;
use hylla_test_support::board_format::BOARD_FORMATS;
use hylla_work::{ReceiptStage, WorkNodeKind};
use rmcp::service::ServiceError;
use tracing::instrument::WithSubscriber;
use tracing::subscriber::Interest;

use super::cursor_poll::{ME, OTHER, Stores, ids, stores};
use super::{author, card, comment, take};
use crate::board_channel::send_slice::Slice;
use crate::board_channel::{BoardChannel, BoardChannelError, ChannelEvent, Watcher};

/// A serve of [`ME`] whose poll interval never cuts a slice short, so a slice
/// ends only where a test makes it end.
fn patient(s: &Stores) -> Watcher {
    Watcher::start(
        BoardChannel::new(Duration::from_secs(3_600), author(ME), None),
        Arc::clone(&s.work),
        Some(s.settings.clone()),
    )
}

fn closed() -> ServiceError {
    ServiceError::TransportClosed
}

fn broken() -> ServiceError {
    ServiceError::TransportSend(rmcp::transport::DynamicTransportError::from_parts(
        "test transport",
        std::any::TypeId::of::<()>(),
        Box::new(std::io::Error::from(std::io::ErrorKind::BrokenPipe)),
    ))
}

/// A transport stand-in that takes the first `took` sends and answers every
/// later one with `fail`.
fn transport(
    took: usize,
    fail: fn() -> ServiceError,
) -> impl FnMut(&ChannelEvent) -> Ready<Result<(), ServiceError>> {
    let mut sends = 0;
    move |_: &ChannelEvent| {
        sends += 1;
        std::future::ready(if sends <= took { Ok(()) } else { Err(fail()) })
    }
}

/// Five comments to [`ME`] on one card, oldest first.
async fn five(s: &Stores) -> Vec<NodeId> {
    let on = card(&s.work, "c", "developer", &[]).await;
    let mut said = Vec::new();
    for n in 0..5 {
        let line = comment(&s.work, &on, &format!("said-{n}"), OTHER, &[ME]).await;
        said.push(line.id);
    }
    said
}

/// Which of `items` hold a Delivered receipt from [`ME`].
async fn delivered(s: &Stores, items: &[NodeId]) -> Vec<bool> {
    let receipts = s.work.receipts_of(items).await.expect("receipts");
    items
        .iter()
        .map(|id| {
            receipts[id]
                .iter()
                .any(|r| r.to == ME && r.stage == ReceiptStage::Delivered)
        })
        .collect()
}

fn sorted(mut items: Vec<NodeId>) -> Vec<NodeId> {
    items.sort();
    items
}

/// When the transport closes, or a send fails, on the third of five sends,
/// the two items it took hold Delivered receipts and the other three hold
/// none. The closed transport ends the serve without a failure, the failed
/// send with its own. A fresh serve then offers all five, as none is
/// received: the two that went as sent again, the three that did not as new.
/// Catches a send loop that returns before it records what went, so the
/// sender reads two items the session holds as never delivered and the next
/// serve offers them as new.
#[tokio::test]
async fn a_send_that_fails_late_records_what_went_before_it() {
    for format in BOARD_FORMATS {
        for fail in [closed as fn() -> ServiceError, broken] {
            let s = stores(format).await;
            let said = five(&s).await;
            let mut watcher = patient(&s);
            let mut pending = watcher.poll().await.expect("poll");
            let queued = ids(&pending);
            assert_eq!(sorted(queued.clone()), sorted(said), "{format:?}");
            let step = format!("{format:?}, {:?}", fail());
            let ended = watcher.send_slice(&mut pending, transport(2, fail)).await;
            match fail() {
                ServiceError::TransportClosed => {
                    assert!(matches!(ended, Ok(Slice::Closed)), "{step}: {ended:?}");
                }
                _ => assert!(
                    matches!(
                        ended,
                        Err(BoardChannelError::Send(ServiceError::TransportSend(_)))
                    ),
                    "{step}: {ended:?}"
                ),
            }
            assert_eq!(
                delivered(&s, &queued).await,
                [true, true, false, false, false],
                "{step}"
            );
            assert_eq!(ids(&pending), queued[3..], "{step}: the failed one left");
            let offered = patient(&s).poll().await.expect("a fresh serve's poll");
            let (again, new): (Vec<ChannelEvent>, Vec<ChannelEvent>) =
                offered.into_iter().partition(|e| e.replay);
            assert_eq!(sorted(ids(&new)), sorted(queued[2..].to_vec()), "{step}");
            assert_eq!(sorted(ids(&again)), sorted(queued[..2].to_vec()), "{step}");
        }
    }
}

/// Counts the error events the send slice logs, and enables nothing else.
struct SliceErrors(Arc<AtomicUsize>);

impl tracing::Subscriber for SliceErrors {
    fn register_callsite(&self, _: &'static tracing::Metadata<'static>) -> Interest {
        Interest::sometimes()
    }
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        *metadata.level() == tracing::Level::ERROR
            && metadata.module_path() == Some("hylla_mcp::board_channel::send_slice")
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, _: &tracing::Event<'_>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// When a send fails and the receipts for what went before it cannot be
/// written either, the send's failure ends the serve and the write's is
/// logged, once; when the transport closed instead, the write's failure ends
/// the serve and nothing is logged. The write is one for the slice, so a
/// refused write records none of it. The refusal is an item with no row.
/// Catches a slice that drops a failed record without a word.
#[tokio::test]
async fn a_failed_record_after_a_failed_send_is_not_silent() {
    for format in BOARD_FORMATS {
        for fail in [closed as fn() -> ServiceError, broken] {
            let s = stores(format).await;
            five(&s).await;
            let mut watcher = patient(&s);
            let mut pending = watcher.poll().await.expect("poll");
            let real = pending[0].item.clone();
            pending[1].item = s
                .work
                .id_for(WorkNodeKind::Comment, "never-written")
                .expect("id");
            let step = format!("{format:?}, {:?}", fail());
            let logged = Arc::new(AtomicUsize::new(0));
            let ended = watcher
                .send_slice(&mut pending, transport(2, fail))
                .with_subscriber(SliceErrors(Arc::clone(&logged)))
                .await;
            let failed_send = !matches!(fail(), ServiceError::TransportClosed);
            let logged = logged.load(Ordering::SeqCst);
            assert_eq!(logged, usize::from(failed_send), "{step}: logged once");
            match fail() {
                ServiceError::TransportClosed => {
                    assert!(
                        matches!(ended, Err(BoardChannelError::Work(_))),
                        "{step}: {ended:?}"
                    );
                }
                _ => assert!(
                    matches!(
                        ended,
                        Err(BoardChannelError::Send(ServiceError::TransportSend(_)))
                    ),
                    "{step}: {ended:?}"
                ),
            }
            assert_eq!(
                delivered(&s, std::slice::from_ref(&real)).await,
                [false],
                "{step}"
            );
            assert!(!watcher.sent.contains(&real), "{step}");
        }
    }
}

/// A replayed item ends its slice once it goes, so a new item gets the next
/// poll; it is recorded as delivered and the queue keeps the rest. Guards the
/// slice's stops through the receipt change.
#[tokio::test]
async fn a_replay_ends_its_slice_once_recorded() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let said = five(&s).await;
        take(&mut s.serve()).await;
        let mut watcher = patient(&s);
        let mut pending = watcher.poll().await.expect("poll");
        assert!(pending.iter().all(|e| e.replay), "{format:?}");
        let first = pending[0].item.clone();
        let ended = watcher
            .send_slice(&mut pending, transport(usize::MAX, closed))
            .await;
        assert!(matches!(ended, Ok(Slice::Sent)), "{format:?}: {ended:?}");
        assert_eq!(pending.len(), said.len() - 1, "{format:?}");
        assert!(watcher.sent.contains(&first), "{format:?}");
        assert_eq!(watcher.sent.len(), 1, "{format:?}");
    }
}
