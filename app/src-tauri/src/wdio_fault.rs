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
static COMMENT_CARD: Mutex<Option<String>> = Mutex::new(None);
static COMMENT_RESPONSE: AtomicBool = AtomicBool::new(false);
static FAIL_CARD_READ: Mutex<Option<String>> = Mutex::new(None);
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
    if pending.as_deref() != Some(card) {
        return false;
    }
    *pending = None;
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
    let matches = COMMENT_CARD.lock().expect("comment fault lock").as_deref() == Some(card);
    if matches && COMMENT_RESPONSE.swap(false, Ordering::SeqCst) {
        log::info!("wdio comment response held: {card}");
        hold_comment_read(card).await;
        log::info!("wdio comment response released: {card}");
    }
}

pub async fn hold_comment_read(card: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while COMMENT_CARD.lock().expect("comment fault lock").as_deref() == Some(card) {
        if tokio::time::Instant::now() >= deadline {
            log::error!("wdio comment hold reached its test backstop: {card}");
            *COMMENT_CARD.lock().expect("comment fault lock") = None;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

static FAIL_NEXT_REATTACH: AtomicBool = AtomicBool::new(false);
static FAIL_NEXT_SHELLS_READ: AtomicBool = AtomicBool::new(false);

/// Listens for the page's arming for the life of the app.
pub fn install(app: &AppHandle) {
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
        let card = match serde_json::from_str::<String>(event.payload()) {
            Ok(card) if !card.is_empty() => card,
            _ => {
                log::error!("wdio card read fault refused: expected a nonempty card id");
                return;
            }
        };
        let mut pending = FAIL_CARD_READ.lock().expect("card read fault lock");
        if pending.is_some() {
            log::error!("wdio card read fault refused: another card is already armed");
            return;
        }
        *pending = Some(card.clone());
        if let Err(error) = read_app.emit("wdio-card-read-failure-armed", &card) {
            *pending = None;
            log::error!("wdio card read fault refused: acknowledgment failed: {error}");
        }
    });
    let confirmation_app = app.clone();
    app.listen_any(HOLD_COMMENT_EVENT, move |event| {
        let card = match serde_json::from_str::<String>(event.payload()) {
            Ok(card) if !card.is_empty() => card,
            _ => {
                log::error!("wdio comment fault refused: expected a nonempty card id");
                return;
            }
        };
        let mut armed = COMMENT_CARD.lock().expect("comment fault lock");
        if armed.is_some() {
            log::error!("wdio comment fault refused: another card is already armed");
            return;
        }
        *armed = Some(card.clone());
        COMMENT_RESPONSE.store(true, Ordering::SeqCst);
        if let Err(error) = confirmation_app.emit("wdio-comment-confirmation-armed", &card) {
            *armed = None;
            COMMENT_RESPONSE.store(false, Ordering::SeqCst);
            log::error!("wdio comment fault refused: acknowledgment failed: {error}");
        }
    });
    app.listen_any(RELEASE_COMMENT_EVENT, |_| {
        log::info!("wdio comment hold explicitly released");
        *COMMENT_CARD.lock().expect("comment fault lock") = None;
        COMMENT_RESPONSE.store(false, Ordering::SeqCst);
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
        *COMMENT_CARD.lock().expect("lock") = Some("fixture-card".to_owned());
        COMMENT_RESPONSE.store(true, Ordering::SeqCst);
        hold_comment_response("other-card").await;
        assert!(COMMENT_RESPONSE.load(Ordering::SeqCst));
        let held = tokio::spawn(hold_comment_response("fixture-card"));
        tokio::task::yield_now().await;
        assert!(!COMMENT_RESPONSE.load(Ordering::SeqCst));
        assert!(!held.is_finished());
        *COMMENT_CARD.lock().expect("lock") = None;
        held.await.expect("released response");
        hold_comment_response("fixture-card").await;
        hold_comment_read("fixture-card").await;
    }

    #[test]
    fn a_card_read_fault_matches_only_its_card_and_fires_once() {
        *FAIL_CARD_READ.lock().expect("lock") = Some("failed-card".to_owned());
        assert!(!card_read_fails("other-card"));
        assert!(card_read_fails("failed-card"));
        assert!(!card_read_fails("failed-card"));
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
