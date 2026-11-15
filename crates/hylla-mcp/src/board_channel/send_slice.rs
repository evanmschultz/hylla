//! One tick's sends from the send queue, and the Delivered receipts for them.
//!
//! Every item the session's transport took gets its Delivered receipt, in one
//! write, however the slice ends: the queue ran out, a replay went, the poll
//! interval passed, the transport closed or a send failed. When that write is
//! refused naming an item closed since this serve's read, as a delete of its
//! card before or after the send closes it, the item leaves the batch and the
//! rest are written again without it (`delivered`). A Delivered receipt
//! does not stop the item being offered again, which only Received does; it
//! is the sender's proof the item went, and it marks the next offer of the
//! item as sent again.

use std::future::Future;

use rmcp::service::ServiceError;

use super::{BoardChannelError, ChannelEvent, Watcher};

/// How a slice of sends ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Slice {
    /// The serve goes on: the rest of the queue goes on a later tick.
    Sent,
    /// The session's transport closed: the serve ends without a failure.
    Closed,
}

impl Watcher {
    /// Sends from the front of `pending` through `send` until the queue is
    /// empty, a replay went or the poll interval passed, then records every
    /// item `send` took as delivered. The item whose send failed leaves the
    /// queue unrecorded: no receipt says it went.
    ///
    /// # Errors
    /// The failed send, else a failure to record the receipts. When both fail,
    /// the send's failure is returned and the record's failure is logged.
    pub(super) async fn send_slice<F, Fut>(
        &mut self,
        pending: &mut Vec<ChannelEvent>,
        mut send: F,
    ) -> Result<Slice, BoardChannelError>
    where
        F: FnMut(&ChannelEvent) -> Fut,
        Fut: Future<Output = Result<(), ServiceError>>,
    {
        let mut handed = Vec::new();
        let mut ended = Ok(Slice::Sent);
        let started = std::time::Instant::now();
        while !pending.is_empty() {
            let event = pending.remove(0);
            match send(&event).await {
                Ok(()) => {}
                Err(ServiceError::TransportClosed) => {
                    ended = Ok(Slice::Closed);
                    break;
                }
                Err(other) => {
                    ended = Err(BoardChannelError::Send(other));
                    break;
                }
            }
            let replay = event.replay;
            handed.push(event);
            // Replay yields at each item so a new message gets the next poll.
            if replay || started.elapsed() >= self.channel.poll_interval {
                break;
            }
        }
        let recorded = self.delivered_batch(&handed).await;
        match (ended, recorded) {
            (ended, Ok(())) => ended,
            (Ok(_), Err(error)) => Err(error),
            (Err(send), Err(error)) => {
                tracing::error!(
                    recipient = self.channel.author.as_str(),
                    handed = handed.len(),
                    %error,
                    "the items sent before a failed send could not be recorded as delivered"
                );
                Err(send)
            }
        }
    }
}
