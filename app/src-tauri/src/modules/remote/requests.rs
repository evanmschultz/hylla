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
    /// Allowed, but the phone hung up first: nothing enrolled and the code is
    /// unspent, so the same code still works.
    PhoneLeft,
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
    // A phone that hung up drops its end unanswered: no connection is left to
    // enroll on or to retire its code on.
    let done = match sent {
        Ok(()) => outcome.await.ok(),
        Err(_) => None,
    };
    Ok(match (allow, done) {
        (true, Some(true)) => Decided::Paired,
        (true, Some(false)) => Decided::NotPaired,
        (true, None) => Decided::PhoneLeft,
        (false, Some(true)) => Decided::Denied,
        (false, _) => Decided::DeniedCodeStillWorks,
    })
}

/// The host's way of telling its windows; replacing one is how a restart
/// re-points it rather than accumulating dead emitters.
pub fn on_change(notify: Notifier) {
    *NOTIFY.lock().unwrap_or_else(PoisonError::into_inner) = Some(notify);
}

/// No phone waiting and no listener, as a launch finds them. `NEXT` stays:
/// an id is only ever compared with another, never read for its value.
#[cfg(test)]
pub(super) fn reset() {
    waiting_now().clear();
    *NOTIFY.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

/// Names each of these statics a launch would not find as it is now.
#[cfg(test)]
pub(super) fn touched(found: &mut Vec<&'static str>) {
    if !waiting_now().is_empty() {
        found.push("requests::WAITING");
    }
    if NOTIFY
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .is_some()
    {
        found.push("requests::NOTIFY");
    }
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
        let _fresh = super::super::testing::fresh();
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
        let _fresh = super::super::testing::fresh();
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

    /// A phone that hangs up as Allow lands was never told its code is spent,
    /// because it is not: the answer says the phone left, not that the code died.
    #[tokio::test]
    async fn an_allow_for_a_phone_that_hung_up_says_the_phone_left() {
        let _fresh = super::super::testing::fresh();
        let gone = ask_for("iphone");
        let id = gone.id.clone();
        // Listed, then its connection drops before the answer reaches it.
        let chosen = waiting_now()
            .iter()
            .position(|w| w.request.id == id)
            .expect("listed");
        let hung_up = std::mem::replace(&mut waiting_now()[chosen].decide, oneshot::channel().0);
        drop(hung_up);
        let allowed = decide(&id, true).await;

        let mut left = ask_for("iphone");
        let taken = tokio::spawn({
            let id = left.id.clone();
            async move { decide(&id, true).await }
        });
        let Answer::Allow(landed) = left.answer().await else {
            panic!("the phone was not allowed");
        };
        drop(landed);
        drop(gone);

        assert_eq!(
            (allowed, taken.await.expect("decide ran")),
            (Ok(Decided::PhoneLeft), Ok(Decided::PhoneLeft)),
        );
    }
}
