//! How long the app waits for one ingest to answer.
//!
//! An ingest starts language servers and embeds content, so it outlasts any
//! request deadline sized for a read. The wait is a declaration: the shipped
//! definition below, overridden by an `ingest.wait` settings.db row or env.
//! Waiting less never stops the ingest; it only stops the app waiting for it.
//!
//! Always on: zero, negative or non-integer is refused by name, never read as
//! "wait forever".

use std::num::NonZeroU64;

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::provenance::Resolved;

/// The `settings.db` row key holding the ingest wait.
pub const INGEST_WAIT_ROW: &str = "ingest.wait";

/// Cascade key of the wait, milliseconds.
pub const INGEST_WAIT_TIMEOUT_MS_KEY: &str = "ingest.wait.timeout_ms";

/// Longest wait, ms: the webview's `setTimeout` is a signed 32-bit delay, and
/// above it the timer fires at once.
pub const INGEST_WAIT_MAX_MS: i64 = 2_147_483_647;

/// The shipped wait: 30 minutes. The only place the number lives.
pub const INGEST_WAIT_DEFAULTS_TOML: &str = "\
[ingest.wait]
timeout_ms = 1800000
";

/// The declared wait, with the layer that set it.
///
/// # Errors
/// [`ConfigError::MissingKey`] when undeclared; [`ConfigError::InvalidCap`]
/// for a value below 1; [`ConfigError::AboveTimerCeiling`] above
/// [`INGEST_WAIT_MAX_MS`]; [`ConfigError::Deserialize`] for a wrong type.
pub fn resolve_ingest_wait(cascade: &Cascade) -> Result<Resolved<NonZeroU64>, ConfigError> {
    let raw = cascade.resolve::<i64>(INGEST_WAIT_TIMEOUT_MS_KEY)?;
    let value = u64::try_from(raw.value)
        .ok()
        .and_then(NonZeroU64::new)
        .ok_or_else(|| ConfigError::InvalidCap {
            key: INGEST_WAIT_TIMEOUT_MS_KEY.to_owned(),
            value: raw.value,
        })?;
    if raw.value > INGEST_WAIT_MAX_MS {
        return Err(ConfigError::AboveTimerCeiling {
            key: INGEST_WAIT_TIMEOUT_MS_KEY.to_owned(),
            value: raw.value,
            ceiling: INGEST_WAIT_MAX_MS,
        });
    }
    Ok(Resolved {
        value,
        provenance: raw.provenance,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Provenance;
    use crate::layers::Layer;

    fn cascade(toml: &str) -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(toml).expect("valid toml"));
        c
    }

    #[test]
    fn the_shipped_wait_resolves_as_the_default() {
        let got = resolve_ingest_wait(&cascade(INGEST_WAIT_DEFAULTS_TOML)).unwrap();
        assert_eq!(got.value.get(), 1_800_000);
        assert_eq!(got.provenance, Provenance::Default);
    }

    #[test]
    fn env_overrides_the_shipped_wait() {
        let mut c = cascade(INGEST_WAIT_DEFAULTS_TOML);
        c.push(Layer::from_pairs(std::iter::once((
            "HYLLA_INGEST__WAIT__TIMEOUT_MS".to_owned(),
            "2500".to_owned(),
        ))));
        assert_eq!(resolve_ingest_wait(&c).unwrap().value.get(), 2500);
    }

    #[test]
    fn an_undeclared_wait_is_a_missing_key() {
        let err = resolve_ingest_wait(&cascade("")).unwrap_err();
        assert!(
            matches!(&err, ConfigError::MissingKey(k) if k == INGEST_WAIT_TIMEOUT_MS_KEY),
            "{err:?}"
        );
    }

    #[test]
    fn a_non_positive_wait_is_refused_never_read_as_forever() {
        for bad in ["0", "-5"] {
            let err =
                resolve_ingest_wait(&cascade(&format!("[ingest.wait]\ntimeout_ms = {bad}\n")))
                    .unwrap_err();
            assert!(
                matches!(&err, ConfigError::InvalidCap { key, .. } if key == INGEST_WAIT_TIMEOUT_MS_KEY),
                "{bad}: {err:?}"
            );
        }
    }

    #[test]
    fn the_timer_ceiling_is_accepted_and_one_above_is_refused_by_name() {
        let at = format!("[ingest.wait]\ntimeout_ms = {INGEST_WAIT_MAX_MS}\n");
        assert_eq!(
            resolve_ingest_wait(&cascade(&at)).unwrap().value.get(),
            2_147_483_647
        );
        let above = format!("[ingest.wait]\ntimeout_ms = {}\n", INGEST_WAIT_MAX_MS + 1);
        let err = resolve_ingest_wait(&cascade(&above)).unwrap_err();
        assert!(
            matches!(&err, ConfigError::AboveTimerCeiling { key, value: 2_147_483_648, ceiling: 2_147_483_647 } if key == INGEST_WAIT_TIMEOUT_MS_KEY),
            "{err:?}"
        );
        let msg = err.to_string();
        assert!(
            msg.contains(INGEST_WAIT_TIMEOUT_MS_KEY) && msg.contains("2147483647"),
            "{msg}"
        );
    }
}
