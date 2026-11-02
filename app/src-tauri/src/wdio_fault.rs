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
