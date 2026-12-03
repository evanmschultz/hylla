//! One-shot faults for the real-app tests, built only with the `wdio` feature,
//! so no shipped binary holds them. A test arms one by emitting its event from
//! the page; the next call it names fails once, and the fault disarms.
//!
//! A reattach that fails while its shell still runs happens inside a reloaded
//! page's first load, before WebDriver can reach that page, so the test arms it
//! here, in the app, and then reloads.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Listener};

/// Arms "fail the next `pty_reattach`".
pub const FAIL_NEXT_REATTACH_EVENT: &str = "wdio-fail-next-reattach";
/// Arms "fail the next `pty_shells_read`".
pub const FAIL_NEXT_SHELLS_READ_EVENT: &str = "wdio-fail-next-shells-read";

const HOLD_COMMENT_EVENT: &str = "wdio-hold-comment-confirmation";
const RELEASE_COMMENT_EVENT: &str = "wdio-release-comment-confirmation";
#[path = "wdio_comment_hold.rs"]
mod comment_hold;
use comment_hold::CommentHold;
#[path = "wdio_board_refresh.rs"]
pub(crate) mod board_refresh;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct HoldIdentity {
    card: String,
    hold: String,
}

static COMMENT_CARD: Mutex<Option<CommentHold>> = Mutex::new(None);

fn hold_evidence(evidence: &comment_hold::Evidence) {
    log::info!(
        "wdio native comment hold: {}",
        serde_json::to_string(evidence).expect("hold evidence JSON")
    );
    if let Some(app) = CARD_READ_FAILURE_APP
        .lock()
        .expect("card read app lock")
        .as_ref()
    {
        if let Err(error) = app.emit("wdio-comment-hold-evidence", evidence.clone()) {
            log::error!("wdio comment hold evidence could not be emitted: {error}");
        }
    }
}
static COMMENT_RESPONSE: AtomicBool = AtomicBool::new(false);
static FAIL_CARD_READ: Mutex<Option<(String, Option<CommentHold>)>> = Mutex::new(None);
static DROP_COMMENT: Mutex<Option<String>> = Mutex::new(None);

pub async fn drop_comment_before_write(card: &str) -> bool {
    let matches = {
        let mut armed = DROP_COMMENT.lock().expect("comment transport fault lock");
        if armed.as_deref() == Some(card) {
            *armed = None;
            true
        } else {
            false
        }
    };
    if matches {
        // The client's short deadline expires while card reads remain available.
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    matches
}
static CARD_READ_FAILURE_APP: Mutex<Option<AppHandle>> = Mutex::new(None);

pub fn card_read_fails(card: &str) -> bool {
    let mut pending = FAIL_CARD_READ.lock().expect("card read fault lock");
    if !pending.as_ref().is_some_and(|(id, _)| id == card) {
        return false;
    }
    let (_, hold) = pending.take().expect("matched card read fault");
    if let Some(hold) = hold {
        let hold = CommentHold::new(hold.card, hold.id, hold.legacy);
        let mut armed = COMMENT_CARD.lock().expect("comment fault lock");
        hold_evidence(&hold.evidence("armed"));
        *armed = Some(hold);
    }
    if let Some(app) = CARD_READ_FAILURE_APP
        .lock()
        .expect("card read app lock")
        .as_ref()
    {
        if let Err(error) = app.emit("wdio-card-read-failed", card) {
            log::error!("wdio card read failure evidence could not be emitted: {error}");
        }
    }
    true
}

pub async fn hold_comment_response(card: &str) {
    let matches = COMMENT_CARD
        .lock()
        .expect("comment fault lock")
        .as_ref()
        .is_some_and(|hold| hold.card == card && hold.active());
    if matches && COMMENT_RESPONSE.swap(false, Ordering::SeqCst) {
        log::info!("wdio comment response held: {card}");
        hold_comment_read(card).await;
        log::info!("wdio comment response released: {card}");
    }
}

pub async fn hold_comment_read(card: &str) {
    let identity = COMMENT_CARD
        .lock()
        .expect("comment fault lock")
        .as_ref()
        .filter(|hold| hold.card == card && hold.active())
        .map(|hold| (hold.card.clone(), hold.id.clone()));
    let Some((held_card, identity)) = identity else {
        return;
    };
    loop {
        {
            let mut pending = COMMENT_CARD.lock().expect("comment fault lock");
            let Some(hold) = pending
                .as_mut()
                .filter(|hold| hold.card == held_card && hold.id == identity && hold.active())
            else {
                break;
            };
            if let Some(evidence) = hold.transition(false) {
                hold_evidence(&evidence);
                break;
            }
            if let Some(evidence) = hold.observe_read() {
                hold_evidence(&evidence);
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

static FAIL_NEXT_REATTACH: AtomicBool = AtomicBool::new(false);
static FAIL_NEXT_SHELLS_READ: AtomicBool = AtomicBool::new(false);

/// Listens for the page's arming for the life of the app.
pub fn install(app: &AppHandle) {
    board_refresh::install(app);
    let transport_app = app.clone();
    app.listen_any("wdio-drop-comment-before-write", move |event| {
        let card = match serde_json::from_str::<String>(event.payload()) {
            Ok(card) if !card.is_empty() => card,
            _ => {
                log::error!("wdio transport fault requires a card");
                return;
            }
        };
        let mut armed = DROP_COMMENT.lock().expect("comment transport fault lock");
        if armed.is_some() {
            log::error!("wdio transport fault already armed");
            return;
        }
        *armed = Some(card.clone());
        if let Err(error) = transport_app.emit("wdio-comment-transport-armed", card) {
            *armed = None;
            log::error!("wdio transport acknowledgment failed: {error}");
        }
    });
    *CARD_READ_FAILURE_APP.lock().expect("card read app lock") = Some(app.clone());
    let read_app = app.clone();
    app.listen_any("wdio-fail-next-card-read", move |event| {
        let (card, hold) = match serde_json::from_str::<HoldIdentity>(event.payload()) {
            Ok(identity) if !identity.card.is_empty() && !identity.hold.is_empty() => {
                let card = identity.card;
                let hold = CommentHold::new(card.clone(), identity.hold, false);
                (card, Some(hold))
            }
            _ => match serde_json::from_str::<String>(event.payload()) {
                Ok(card) if !card.is_empty() => (card, None),
                _ => {
                    log::error!("wdio card read fault refused: expected a card or card and hold identity");
                    return;
                }
            },
        };
        let mut pending = FAIL_CARD_READ.lock().expect("card read fault lock");
        if pending.is_some() {
            log::error!("wdio card read fault refused: another card is already armed");
            return;
        }
        if hold.is_some() && COMMENT_CARD.lock().expect("comment fault lock")
            .as_ref().is_some_and(CommentHold::active) {
            log::error!("wdio card read fault refused: comment hold already active");
            return;
        }
        *pending = Some((card.clone(), hold));
        if let Err(error) = read_app.emit("wdio-card-read-failure-armed", &card) {
            *pending = None;
            log::error!("wdio card read fault refused: acknowledgment failed: {error}");
        }
    });
    let confirmation_app = app.clone();
    app.listen_any(HOLD_COMMENT_EVENT, move |event| {
        let (card, id, legacy) = match serde_json::from_str::<HoldIdentity>(event.payload()) {
            Ok(identity) if !identity.card.is_empty() && !identity.hold.is_empty() => {
                (identity.card, identity.hold, false)
            }
            _ => match serde_json::from_str::<String>(event.payload()) {
                Ok(card) if !card.is_empty() => (card, uuid::Uuid::new_v4().to_string(), true),
                _ => {
                    log::error!("wdio comment fault refused: expected a card and hold identity");
                    return;
                }
            },
        };
        let pending_read = FAIL_CARD_READ.lock().expect("card read fault lock");
        if pending_read
            .as_ref()
            .is_some_and(|(_, hold)| hold.is_some())
        {
            log::error!("wdio comment fault refused: card read hold reserved");
            return;
        }
        let mut armed = COMMENT_CARD.lock().expect("comment fault lock");
        if armed.as_ref().is_some_and(CommentHold::active) {
            log::error!("wdio comment fault refused: another card is already armed");
            return;
        }
        let hold = CommentHold::new(card.clone(), id, legacy);
        hold_evidence(&hold.evidence("armed"));
        *armed = Some(hold);
        COMMENT_RESPONSE.store(true, Ordering::SeqCst);
        if let Err(error) = confirmation_app.emit("wdio-comment-confirmation-armed", &card) {
            *armed = None;
            COMMENT_RESPONSE.store(false, Ordering::SeqCst);
            log::error!("wdio comment fault refused: acknowledgment failed: {error}");
        }
    });
    app.listen_any(RELEASE_COMMENT_EVENT, |event| {
        let identity = serde_json::from_str::<HoldIdentity>(event.payload()).ok();
        let mut pending = COMMENT_CARD.lock().expect("comment fault lock");
        let Some(hold) = pending.as_mut() else {
            return;
        };
        let matches = match identity {
            Some(identity) => identity.card == hold.card && identity.hold == hold.id,
            None => hold.legacy && event.payload() == "null",
        };
        if !matches {
            return;
        }
        if let Some(evidence) = hold.transition(true) {
            hold_evidence(&evidence);
            COMMENT_RESPONSE.store(false, Ordering::SeqCst);
        }
    });
    for (event, fault) in [
        (FAIL_NEXT_REATTACH_EVENT, &FAIL_NEXT_REATTACH),
        (FAIL_NEXT_SHELLS_READ_EVENT, &FAIL_NEXT_SHELLS_READ),
    ] {
        app.listen_any(event, move |_| {
            log::warn!("wdio fault: {event} armed; the next call fails once");
            fault.store(true, Ordering::SeqCst);
        });
    }
}

/// Whether this `pty_reattach` is the one to fail; true once per arming.
pub fn reattach_fails() -> bool {
    FAIL_NEXT_REATTACH.swap(false, Ordering::SeqCst)
}

/// Whether this `pty_shells_read` is the one to fail; true once per arming.
pub fn shells_read_fails() -> bool {
    FAIL_NEXT_SHELLS_READ.swap(false, Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn comment_barrier_matches_only_its_card_and_releases() {
        *COMMENT_CARD.lock().expect("lock") = Some(CommentHold::new(
            "fixture-card".to_owned(),
            "fixture-hold".to_owned(),
            false,
        ));
        COMMENT_RESPONSE.store(true, Ordering::SeqCst);
        hold_comment_response("other-card").await;
        assert!(COMMENT_RESPONSE.load(Ordering::SeqCst));
        let held = tokio::spawn(hold_comment_response("fixture-card"));
        tokio::task::yield_now().await;
        assert!(!COMMENT_RESPONSE.load(Ordering::SeqCst));
        assert!(!held.is_finished());
        *COMMENT_CARD.lock().expect("lock") = Some(CommentHold::new(
            "other-card".to_owned(),
            "fixture-hold".to_owned(),
            false,
        ));
        held.await
            .expect("a same-id hold for another card cannot retain the waiter");
        *COMMENT_CARD.lock().expect("lock") = None;
        hold_comment_response("fixture-card").await;
        hold_comment_read("fixture-card").await;

        *FAIL_CARD_READ.lock().expect("lock") = Some(("failed-card".to_owned(), None));
        assert!(!card_read_fails("other-card"));
        assert!(card_read_fails("failed-card"));
        assert!(!card_read_fails("failed-card"));
        *FAIL_CARD_READ.lock().expect("lock") = Some((
            "failed-card".to_owned(),
            Some(CommentHold::new(
                "failed-card".to_owned(),
                "retry-hold".to_owned(),
                false,
            )),
        ));
        assert!(card_read_fails("failed-card"));
        assert!(!card_read_fails("failed-card"));
        let retry = tokio::spawn(hold_comment_read("failed-card"));
        tokio::task::yield_now().await;
        assert!(
            !retry.is_finished(),
            "the first retry must encounter the native hold"
        );
        let mut hold = COMMENT_CARD
            .lock()
            .expect("lock")
            .take()
            .expect("atomic hold");
        assert!(
            hold.observe_read().is_none(),
            "retry already recorded read-held"
        );
        let events = [
            hold.evidence("armed"),
            hold.evidence("read-held"),
            hold.transition(true).expect("explicit release"),
        ];
        assert_eq!(
            comment_hold::require_explicit_release(&events, "failed-card", "retry-hold"),
            Ok(())
        );
        retry.await.expect("released retry");
    }

    #[test]
    fn an_armed_call_fails_exactly_once_and_only_that_call() {
        assert_eq!([reattach_fails(), shells_read_fails()], [false, false]);
        FAIL_NEXT_REATTACH.store(true, Ordering::SeqCst);
        assert_eq!(
            [shells_read_fails(), reattach_fails(), reattach_fails()],
            [false, true, false]
        );
        FAIL_NEXT_SHELLS_READ.store(true, Ordering::SeqCst);
        assert_eq!(
            [reattach_fails(), shells_read_fails(), shells_read_fails()],
            [false, true, false]
        );
    }
}
