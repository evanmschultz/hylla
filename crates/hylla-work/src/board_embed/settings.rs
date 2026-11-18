//! The worker's settings, from the declared `board.catchup` and
//! `board.embed` rows.

use hylla_board_embed::Settings;
use hylla_settings::{BoardCatchupSettings, BoardEmbedSettings};

/// Why the declared values cannot drive a worker.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("board embedding setting `{field}` {reason}")]
pub struct EmbedSettingsError {
    pub field: &'static str,
    pub reason: String,
}

fn refuse(field: &'static str, reason: impl Into<String>) -> EmbedSettingsError {
    EmbedSettingsError {
        field,
        reason: reason.into(),
    }
}

fn millis(field: &'static str, value: u64) -> Result<i64, EmbedSettingsError> {
    i64::try_from(value).map_err(|_| refuse(field, "is too large"))
}

fn count(field: &'static str, value: u64) -> Result<u32, EmbedSettingsError> {
    u32::try_from(value).map_err(|_| refuse(field, "is too large"))
}

/// The worker's settings. The lease and the page sizes come from
/// `board.catchup`: its renewal interval becomes the time left at which
/// the worker renews, and its recovery page bounds both the close and the
/// fill. Every other limit and wait comes from `board.embed`.
///
/// # Errors
/// A value no worker can run with, naming its field. The lease margin and
/// the request timeout are checked here because the lease they must fit
/// inside is in the other row: a call must get its full timeout inside the
/// lease less the margin.
pub fn worker_settings(
    catchup: &BoardCatchupSettings,
    embed: &BoardEmbedSettings,
) -> Result<Settings, EmbedSettingsError> {
    let lease_ms = millis("lease_ms", catchup.lease_ms)?;
    let renew_ms = millis("renew_ms", catchup.renew_ms)?;
    let page = count("recovery_page_items", catchup.recovery_page_items)?;
    let lease_margin_ms = millis("lease_margin_ms", embed.lease_margin_ms)?;
    let request_timeout_ms = millis("request_timeout_ms", embed.request_timeout_ms)?;
    let batch_pieces = count("batch_pieces", embed.batch_pieces)?;
    let first_delay_ms = millis("first_delay_ms", embed.first_delay_ms)?;
    let max_delay_ms = millis("max_delay_ms", embed.max_delay_ms)?;
    let max_tries = count("max_tries", embed.max_tries)?;
    let no_key_wait_ms = millis("no_key_wait_ms", embed.no_key_wait_ms)?;
    let idle_wait_ms = millis("idle_wait_ms", embed.idle_wait_ms)?;
    let held_wait_ms = millis("held_wait_ms", embed.held_wait_ms)?;
    let failed_retry_wait_ms = millis("failed_retry_wait_ms", embed.failed_retry_wait_ms)?;
    let positive = [
        ("lease_ms", lease_ms),
        ("renew_ms", renew_ms),
        ("recovery_page_items", i64::from(page)),
        ("lease_margin_ms", lease_margin_ms),
        ("request_timeout_ms", request_timeout_ms),
        ("batch_pieces", i64::from(batch_pieces)),
        ("first_delay_ms", first_delay_ms),
        ("max_delay_ms", max_delay_ms),
        ("max_tries", i64::from(max_tries)),
        ("no_key_wait_ms", no_key_wait_ms),
        ("idle_wait_ms", idle_wait_ms),
        ("held_wait_ms", held_wait_ms),
        ("failed_retry_wait_ms", failed_retry_wait_ms),
    ];
    if let Some((field, _)) = positive.into_iter().find(|&(_, value)| value <= 0) {
        return Err(refuse(field, "must be positive"));
    }
    if renew_ms >= lease_ms {
        return Err(refuse("renew_ms", "must be less than lease_ms"));
    }
    if lease_margin_ms >= lease_ms {
        return Err(refuse("lease_margin_ms", "must be less than lease_ms"));
    }
    if lease_ms - lease_margin_ms < request_timeout_ms {
        return Err(refuse(
            "request_timeout_ms",
            format!(
                "({request_timeout_ms}) must fit in lease_ms ({lease_ms}) less \
                 lease_margin_ms ({lease_margin_ms})"
            ),
        ));
    }
    if first_delay_ms > max_delay_ms {
        return Err(refuse(
            "first_delay_ms",
            "must not be longer than max_delay_ms",
        ));
    }
    Ok(Settings {
        lease_ms,
        renew_when_left_ms: lease_ms - renew_ms,
        lease_margin_ms,
        request_timeout_ms,
        batch_pieces,
        close_page: page,
        fill_page: page,
        first_delay_ms,
        max_delay_ms,
        max_tries,
        no_key_wait_ms,
        idle_wait_ms,
        held_wait_ms,
        failed_retry_wait_ms,
    })
}
