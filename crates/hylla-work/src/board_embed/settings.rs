//! The worker's settings, from the declared `board.catchup` row and the
//! waits it does not declare yet.

use hylla_board_embed::Settings;
use hylla_settings::BoardCatchupSettings;

/// The worker's waits and limits that `board.catchup` holds no field for.
/// The caller passes them; nothing here picks a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmbedLimits {
    /// Lease time kept back from a model call for the publication after it.
    pub lease_margin_ms: i64,
    /// The longest one model call may take. Each HTTP attempt inside it is
    /// also bounded by the provider's own declared timeout.
    pub request_timeout_ms: i64,
    /// Pieces read and sent in one batch.
    pub batch_pieces: u32,
    pub first_delay_ms: i64,
    pub max_delay_ms: i64,
    /// At this many failed tries a piece is marked failed.
    pub max_tries: u32,
    /// The wait before a claim after the provider's key was missing.
    pub no_key_wait_ms: i64,
    /// The wait after a turn that found nothing to do.
    pub idle_wait_ms: i64,
    /// The wait before a piece policy held back is read again.
    pub held_wait_ms: i64,
}

/// Why the declared values cannot drive a worker.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("board embedding setting `{field}` {reason}")]
pub struct EmbedSettingsError {
    pub field: &'static str,
    pub reason: &'static str,
}

fn refuse(field: &'static str, reason: &'static str) -> EmbedSettingsError {
    EmbedSettingsError { field, reason }
}

fn millis(field: &'static str, value: u64) -> Result<i64, EmbedSettingsError> {
    i64::try_from(value).map_err(|_| refuse(field, "is too large"))
}

/// The worker's settings. The lease and the page sizes come from
/// `board.catchup`: its renewal interval becomes the time left at which
/// the worker renews, and its recovery page bounds both the close and the
/// fill.
///
/// # Errors
/// A value no worker can run with, naming its field.
pub fn worker_settings(
    catchup: &BoardCatchupSettings,
    limits: &EmbedLimits,
) -> Result<Settings, EmbedSettingsError> {
    let lease_ms = millis("lease_ms", catchup.lease_ms)?;
    let renew_ms = millis("renew_ms", catchup.renew_ms)?;
    let page = u32::try_from(catchup.recovery_page_items)
        .map_err(|_| refuse("recovery_page_items", "is too large"))?;
    let positive = [
        ("lease_ms", lease_ms),
        ("renew_ms", renew_ms),
        ("recovery_page_items", i64::from(page)),
        ("lease_margin_ms", limits.lease_margin_ms),
        ("request_timeout_ms", limits.request_timeout_ms),
        ("batch_pieces", i64::from(limits.batch_pieces)),
        ("first_delay_ms", limits.first_delay_ms),
        ("max_delay_ms", limits.max_delay_ms),
        ("max_tries", i64::from(limits.max_tries)),
        ("no_key_wait_ms", limits.no_key_wait_ms),
        ("idle_wait_ms", limits.idle_wait_ms),
        ("held_wait_ms", limits.held_wait_ms),
    ];
    if let Some((field, _)) = positive.into_iter().find(|&(_, value)| value <= 0) {
        return Err(refuse(field, "must be positive"));
    }
    if renew_ms >= lease_ms {
        return Err(refuse("renew_ms", "must be less than lease_ms"));
    }
    if limits.lease_margin_ms >= lease_ms {
        return Err(refuse("lease_margin_ms", "must be less than lease_ms"));
    }
    if limits.first_delay_ms > limits.max_delay_ms {
        return Err(refuse(
            "first_delay_ms",
            "must not be longer than max_delay_ms",
        ));
    }
    Ok(Settings {
        lease_ms,
        renew_when_left_ms: lease_ms - renew_ms,
        lease_margin_ms: limits.lease_margin_ms,
        request_timeout_ms: limits.request_timeout_ms,
        batch_pieces: limits.batch_pieces,
        close_page: page,
        fill_page: page,
        first_delay_ms: limits.first_delay_ms,
        max_delay_ms: limits.max_delay_ms,
        max_tries: limits.max_tries,
        no_key_wait_ms: limits.no_key_wait_ms,
        idle_wait_ms: limits.idle_wait_ms,
        held_wait_ms: limits.held_wait_ms,
    })
}
