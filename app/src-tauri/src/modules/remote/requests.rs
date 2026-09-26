//! Phones that scanned the code and wait for the owner. The code alone pairs
//! nothing: a phone holding it is asked about on this desktop, and only Allow
//! here enrolls it, so a photographed code is worth nothing without a click.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use tokio::sync::oneshot;

/// One phone waiting, as the pairing panel asks about it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairRequest {
    pub id: String,
    /// The name the phone gave itself.
    pub label: String,
    /// The fingerprint the phone shows for its own key.
    pub fingerprint: String,
}

struct Waiting {
    request: PairRequest,
    decide: oneshot::Sender<bool>,
}

static WAITING: LazyLock<Mutex<Vec<Waiting>>> = LazyLock::new(Mutex::default);
static NEXT: AtomicU64 = AtomicU64::new(1);
type Notifier = Box<dyn Fn(&[PairRequest]) + Send + Sync>;
static NOTIFY: LazyLock<Mutex<Option<Notifier>>> = LazyLock::new(Mutex::default);

fn waiting_now() -> MutexGuard<'static, Vec<Waiting>> {
    WAITING.lock().unwrap_or_else(PoisonError::into_inner)
}

fn listed(all: &[Waiting]) -> Vec<PairRequest> {
    all.iter().map(|w| w.request.clone()).collect()
}

fn announce(requests: &[PairRequest]) {
    let notify = NOTIFY.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(fn_) = notify.as_ref() {
        fn_(requests);
    }
}

/// A phone's place in the list. It leaves as it drops, so a phone that hangs
/// up, or a server that stops, never leaves a request nobody can answer.
pub(super) struct Asked {
    id: String,
    answer: oneshot::Receiver<bool>,
}

impl Asked {
    /// The owner's answer: `true` is Allow. Cancel-safe.
    pub(super) async fn answer(&mut self) -> bool {
        // The sender is dropped only by `decide`, which sends first.
        (&mut self.answer).await.unwrap_or(false)
    }
}

impl Drop for Asked {
    fn drop(&mut self) {
        let mut all = waiting_now();
        let before = all.len();
        all.retain(|w| w.request.id != self.id);
        if all.len() == before {
            return;
        }
        let now = listed(&all);
        drop(all);
        announce(&now);
    }
}

pub(super) fn ask(label: String, fingerprint: String) -> Asked {
    let id = NEXT.fetch_add(1, Ordering::Relaxed).to_string();
    let (decide, answer) = oneshot::channel();
    let mut all = waiting_now();
    all.push(Waiting {
        request: PairRequest {
            id: id.clone(),
            label,
            fingerprint,
        },
        decide,
    });
    let now = listed(&all);
    drop(all);
    announce(&now);
    Asked { id, answer }
}

pub fn waiting() -> Vec<PairRequest> {
    listed(&waiting_now())
}

/// The request is gone: its phone hung up, or it was answered already.
#[derive(Debug, PartialEq, Eq)]
pub struct NotWaiting(pub String);

impl std::fmt::Display for NotWaiting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "That phone stopped waiting. Scan the code again.\nrequest {}",
            self.0
        )
    }
}

impl std::error::Error for NotWaiting {}

/// Allow or Deny. The phone's own connection does the enrolling, under the
/// same checks every pairing passes, so this only hands it the answer.
pub fn decide(id: &str, allow: bool) -> Result<(), NotWaiting> {
    let mut all = waiting_now();
    let at = all
        .iter()
        .position(|w| w.request.id == id)
        .ok_or_else(|| NotWaiting(id.to_owned()))?;
    let waiting = all.remove(at);
    let now = listed(&all);
    drop(all);
    // A phone that hung up this instant has nobody left to tell.
    let _ = waiting.decide.send(allow);
    announce(&now);
    Ok(())
}

/// The host's way of telling its windows; replacing one is how a restart
/// re-points it rather than accumulating dead emitters.
pub fn on_change(notify: Notifier) {
    *NOTIFY.lock().unwrap_or_else(PoisonError::into_inner) = Some(notify);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[tokio::test]
    async fn a_request_is_listed_until_answered_or_dropped_and_every_change_is_announced() {
        let seen: Arc<Mutex<Vec<usize>>> = Arc::default();
        let into = seen.clone();
        on_change(Box::new(move |now| {
            into.lock().unwrap().push(now.len());
        }));

        let mut allowed = ask("iphone".to_owned(), "aa".to_owned());
        let denied = ask("ipad".to_owned(), "bb".to_owned());
        let both = waiting()
            .iter()
            .map(|r| r.label.clone())
            .collect::<Vec<_>>();
        decide(&allowed.id, true).expect("the iphone is waiting");
        let answer = allowed.answer().await;
        let again = decide(&allowed.id, false);
        drop(denied);

        assert_eq!(
            (
                both,
                answer,
                again.is_err(),
                waiting(),
                seen.lock().unwrap().clone()
            ),
            (
                vec!["iphone".to_owned(), "ipad".to_owned()],
                true,
                true,
                Vec::new(),
                vec![1, 2, 1, 0]
            ),
        );
    }
}
