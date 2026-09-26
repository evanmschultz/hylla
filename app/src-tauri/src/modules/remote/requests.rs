//! Phones that scanned the code and wait for the owner. The code alone pairs
//! nothing: a phone holding it is asked about on this desktop, and only Allow
//! here enrolls it. Each request carries the match code its phone shows, so
//! the owner allows the phone in their hand and not one racing it.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use tokio::sync::oneshot;

/// One phone waiting, as the pairing panel asks about it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairRequest {
    pub id: String,
    /// The name the phone gave itself. Anyone can send any name.
    pub label: String,
    /// The fingerprint the phone shows for its own key.
    pub fingerprint: String,
    /// What this phone's screen shows while it waits; the one thing a racing
    /// phone cannot copy.
    pub code: String,
}

/// What a waiting phone's connection is told.
#[derive(Debug)]
pub(super) enum Answer {
    /// Enroll, then report whether the enrollment landed.
    Allow(oneshot::Sender<bool>),
    /// Retire the code, then report whether the new one replaced it.
    Deny(oneshot::Sender<bool>),
    /// Another request was answered: this one's code is spent.
    Ended,
}

struct Waiting {
    request: PairRequest,
    decide: oneshot::Sender<Answer>,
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
    answer: oneshot::Receiver<Answer>,
}

impl Asked {
    /// The owner's answer. Cancel-safe.
    pub(super) async fn answer(&mut self) -> Answer {
        // The sender is dropped only by `decide`, which sends first.
        (&mut self.answer).await.unwrap_or(Answer::Ended)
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

pub(super) fn ask(label: String, fingerprint: String, code: String) -> Asked {
    let id = NEXT.fetch_add(1, Ordering::Relaxed).to_string();
    let (decide, answer) = oneshot::channel();
    let mut all = waiting_now();
    all.push(Waiting {
        request: PairRequest {
            id: id.clone(),
            label,
            fingerprint,
            code,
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

/// What an answer came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Decided {
    Paired,
    /// Allowed, but the code was spent or pairing stopped before it landed.
    NotPaired,
    Denied,
    /// Denied, but the new code could not be written, so the old one still pairs.
    DeniedCodeStillWorks,
}

/// Allow or Deny. Either one ends EVERY waiting request: one code pairs one
/// phone, and a Deny retires the code, so no other phone may stay on it. The
/// phone's own connection does the enrolling, under the same checks every
/// pairing passes.
pub async fn decide(id: &str, allow: bool) -> Result<Decided, NotWaiting> {
    let (chosen, others) = {
        let mut all = waiting_now();
        let at = all
            .iter()
            .position(|w| w.request.id == id)
            .ok_or_else(|| NotWaiting(id.to_owned()))?;
        let chosen = all.remove(at);
        (chosen, std::mem::take(&mut *all))
    };
    for other in others {
        // A phone that hung up this instant has nobody left to tell.
        let _ = other.decide.send(Answer::Ended);
    }
    announce(&[]);
    let (landed, outcome) = oneshot::channel();
    let sent = chosen.decide.send(if allow {
        Answer::Allow(landed)
    } else {
        Answer::Deny(landed)
    });
    // A phone that hung up has no connection left to retire its code on.
    let done = sent.is_ok() && outcome.await.unwrap_or(false);
    Ok(match (allow, done) {
        (true, true) => Decided::Paired,
        (true, false) => Decided::NotPaired,
        (false, true) => Decided::Denied,
        (false, false) => Decided::DeniedCodeStillWorks,
    })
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

    fn ask_for(label: &str) -> Asked {
        ask(label.to_owned(), "ff".to_owned(), "000 000".to_owned())
    }

    /// Whether this request was told it ended, bounded so a request that is
    /// never told fails rather than hangs.
    async fn told_ended(asked: &mut Asked) -> bool {
        matches!(
            tokio::time::timeout(std::time::Duration::from_secs(5), asked.answer()).await,
            Ok(Answer::Ended)
        )
    }

    /// Answering one request ends every other: the racer is told its code is
    /// spent, and the panel is told the list is empty in the same change.
    #[tokio::test]
    async fn one_answer_ends_every_waiting_request_and_is_announced_once() {
        let seen: Arc<Mutex<Vec<usize>>> = Arc::default();
        let into = seen.clone();
        on_change(Box::new(move |now| {
            into.lock().unwrap().push(now.len());
        }));

        let mut owner = ask_for("iphone");
        let mut racer = ask_for("iphone");
        let both = waiting().len();
        let decided = tokio::spawn({
            let id = owner.id.clone();
            async move { decide(&id, true).await }
        });
        let Answer::Allow(landed) = owner.answer().await else {
            panic!("the owner's phone was not allowed");
        };
        landed.send(true).expect("decide waits for the enrollment");
        let racer_told = told_ended(&mut racer).await;
        let outcome = decided.await.expect("decide ran");
        let again = decide(&owner.id, false).await;

        assert_eq!(
            (
                both,
                outcome,
                racer_told,
                again.is_err(),
                waiting(),
                seen.lock().unwrap().clone()
            ),
            (
                2,
                Ok(Decided::Paired),
                true,
                true,
                Vec::new(),
                vec![1, 2, 0]
            ),
        );
    }

    #[tokio::test]
    async fn a_deny_ends_the_others_too_and_an_allow_that_did_not_land_says_so() {
        let mut stranger = ask_for("iphone");
        let mut owner = ask_for("iphone");
        let denied = tokio::spawn({
            let id = stranger.id.clone();
            async move { decide(&id, false).await }
        });
        let Answer::Deny(retired) = stranger.answer().await else {
            panic!("the stranger was not denied");
        };
        retired.send(true).expect("decide waits for the retirement");
        let denied = denied.await.expect("decide ran");
        let owner_told = told_ended(&mut owner).await;

        let mut late = ask_for("ipad");
        let decided = tokio::spawn({
            let id = late.id.clone();
            async move { decide(&id, true).await }
        });
        let Answer::Allow(landed) = late.answer().await else {
            panic!("the phone was not allowed");
        };
        landed.send(false).expect("decide waits for the enrollment");

        assert_eq!(
            (denied, owner_told, decided.await.expect("decide ran"),),
            (Ok(Decided::Denied), true, Ok(Decided::NotPaired)),
        );
    }
}
