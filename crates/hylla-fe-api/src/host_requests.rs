//! Admission and draining for a host's board-producing requests.

use std::sync::{Arc, Mutex};

/// Keeps admitted requests alive through host shutdown without cancelling saved work.
#[derive(Clone, Default)]
pub struct HostRequests(Arc<Inner>);

#[derive(Default)]
struct Inner {
    state: Mutex<State>,
    idle: tokio::sync::Notify,
}

#[derive(Default)]
struct State {
    closing: bool,
    active: usize,
}

/// An admitted request, including time it spends waiting for a database writer.
pub struct HostRequest(Arc<Inner>);

impl HostRequests {
    /// Refuses requests after shutdown admission closes.
    pub fn admit(&self) -> Result<HostRequest, &'static str> {
        let mut state = self
            .0
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.closing {
            return Err("Hylla is shutting down; no new board request was accepted");
        }
        state.active += 1;
        Ok(HostRequest(self.0.clone()))
    }

    /// Closes admission and waits for every previously admitted request.
    pub async fn drain(&self) {
        self.0
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .closing = true;
        loop {
            let idle = self.0.idle.notified();
            tokio::pin!(idle);
            idle.as_mut().enable();
            if self
                .0
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .active
                == 0
            {
                return;
            }
            idle.await;
        }
    }
}

impl Drop for HostRequest {
    fn drop(&mut self) {
        let mut state = self
            .0
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.active -= 1;
        if state.active == 0 {
            self.0.idle.notify_waiters();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn closing_refuses_new_requests_but_waits_for_a_queued_producer() {
        let requests = HostRequests::default();
        let writer = tokio::sync::Mutex::new(());
        let held_writer = writer.lock().await;
        let admitted = requests.admit().expect("admitted before shutdown");
        let producer = async {
            let _admitted = admitted;
            let _writer = writer.lock().await;
        };
        tokio::pin!(producer);
        let drain = requests.drain();
        tokio::pin!(drain);
        assert!(futures::poll!(&mut producer).is_pending());
        assert!(futures::poll!(&mut drain).is_pending());
        assert!(requests.admit().is_err());
        drop(held_writer);
        producer.await;
        drain.await;
        assert!(requests.admit().is_err());
    }
}
