//! The board channel: whether `hylla serve` pushes board answers into the
//! Claude Code session that asked, and how often it looks for them.
//!
//! Whether it runs, and for whom, is the serve's `--board-channel <author>`
//! flag, never a stored row: `settings.db` is shared by every serve on a data
//! root, so a stored author would wake one session from every serve and refuse
//! every card-pinned spawn. The row holds only how often to read `work.db`,
//! and ships no default: that cadence is the operator's call.

use std::num::NonZeroU64;
use std::time::Duration;

use crate::ConfigError;
use crate::cascade::Cascade;

/// The `settings.db` row key holding the channel's cadence.
pub const BOARD_CHANNEL_ROW: &str = "board.channel";
/// Cascade key for how often `work.db` is checked for new answers.
pub const BOARD_CHANNEL_POLL_INTERVAL_MS_KEY: &str = "board.channel.poll_interval_ms";

/// Keys the `--board-channel` flag replaced.
pub const RETIRED_BOARD_CHANNEL_KEYS: &[&str] = &["board.channel.enabled", "board.channel.author"];

/// Refuses a declaration of any [`RETIRED_BOARD_CHANNEL_KEYS`] in any layer.
///
/// # Errors
/// [`ConfigError::RetiredBoardChannelKey`] naming the key and its layer.
pub fn refuse_retired_board_channel_keys(cascade: &Cascade) -> Result<(), ConfigError> {
    for key in RETIRED_BOARD_CHANNEL_KEYS {
        match cascade.resolve_raw(key) {
            Ok(found) => {
                return Err(ConfigError::RetiredBoardChannelKey {
                    key: (*key).to_owned(),
                    provenance: found.provenance.to_string(),
                });
            }
            Err(ConfigError::MissingKey(_)) => {}
            Err(other) => return Err(other),
        }
    }
    Ok(())
}

/// The declared time between two `work.db` checks.
///
/// Read only when a serve turns the channel on, so a row nobody uses is not an
/// error.
///
/// # Errors
/// [`ConfigError::MissingKey`] when undeclared; [`ConfigError::InvalidCap`]
/// for a value outside `1..`; [`ConfigError::Deserialize`] for a wrong type.
pub fn resolve_board_channel_interval(cascade: &Cascade) -> Result<Duration, ConfigError> {
    let raw = cascade
        .resolve::<i64>(BOARD_CHANNEL_POLL_INTERVAL_MS_KEY)?
        .value;
    let millis = u64::try_from(raw)
        .ok()
        .and_then(NonZeroU64::new)
        .ok_or_else(|| ConfigError::InvalidCap {
            key: BOARD_CHANNEL_POLL_INTERVAL_MS_KEY.to_owned(),
            value: raw,
        })?;
    Ok(Duration::from_millis(millis.get()))
}

/// Refuses an author that names no one who can ask.
///
/// # Errors
/// [`ConfigError::InvalidBoardChannelAuthor`] for a blank or padded value.
pub fn validate_board_channel_author(value: &str) -> Result<(), ConfigError> {
    if value.trim().is_empty() || value.trim() != value {
        return Err(ConfigError::InvalidBoardChannelAuthor {
            value: value.to_owned(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;

    fn cascade(toml: &str) -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(toml).expect("valid toml"));
        c
    }

    #[test]
    fn the_declared_interval_resolves() {
        let got =
            resolve_board_channel_interval(&cascade("[board.channel]\npoll_interval_ms = 250\n"))
                .unwrap();
        assert_eq!(got, Duration::from_millis(250));
    }

    #[test]
    fn env_declares_the_interval() {
        let mut c = Cascade::new();
        c.push(Layer::from_pairs(std::iter::once((
            "HYLLA_BOARD__CHANNEL__POLL_INTERVAL_MS".to_owned(),
            "1000".to_owned(),
        ))));
        assert_eq!(
            resolve_board_channel_interval(&c).unwrap(),
            Duration::from_secs(1)
        );
    }

    #[test]
    fn an_undeclared_interval_is_a_missing_key() {
        let err = resolve_board_channel_interval(&cascade("")).unwrap_err();
        assert!(
            matches!(&err, ConfigError::MissingKey(k) if k == BOARD_CHANNEL_POLL_INTERVAL_MS_KEY),
            "{err:?}"
        );
    }

    #[test]
    fn a_non_positive_interval_is_refused_never_clamped() {
        for bad in ["0", "-5"] {
            let err = resolve_board_channel_interval(&cascade(&format!(
                "[board.channel]\npoll_interval_ms = {bad}\n"
            )))
            .unwrap_err();
            assert!(
                matches!(&err, ConfigError::InvalidCap { key, .. } if key == BOARD_CHANNEL_POLL_INTERVAL_MS_KEY),
                "{bad}: {err:?}"
            );
        }
    }

    #[test]
    fn a_retired_key_in_a_file_layer_is_refused() {
        for key in ["enabled = true", "author = \"orchestrator\""] {
            let err = refuse_retired_board_channel_keys(&cascade(&format!(
                "[board.channel]\npoll_interval_ms = 2000\n{key}\n"
            )))
            .unwrap_err();
            assert!(
                matches!(&err, ConfigError::RetiredBoardChannelKey { .. }),
                "{key}: {err:?}"
            );
            assert!(
                err.to_string().contains("--board-channel <author>"),
                "{err}"
            );
        }
    }

    #[test]
    fn a_retired_key_in_env_is_refused_naming_the_variable() {
        for (var, value) in [
            ("HYLLA_BOARD__CHANNEL__ENABLED", "true"),
            ("HYLLA_BOARD__CHANNEL__AUTHOR", "orchestrator"),
        ] {
            let mut c = Cascade::new();
            c.push(Layer::from_pairs(std::iter::once((
                var.to_owned(),
                value.to_owned(),
            ))));
            let err = refuse_retired_board_channel_keys(&c).unwrap_err();
            assert!(err.to_string().contains(var), "{var}: {err}");
            assert!(
                err.to_string().contains("--board-channel <author>"),
                "{err}"
            );
        }
    }

    #[test]
    fn only_the_interval_is_not_refused() {
        refuse_retired_board_channel_keys(&cascade("[board.channel]\npoll_interval_ms = 2000\n"))
            .expect("the cadence row stays");
    }

    #[test]
    fn a_blank_or_padded_author_is_refused() {
        for bad in ["", "  ", " orchestrator", "orchestrator\n"] {
            let err = validate_board_channel_author(bad).unwrap_err();
            assert!(
                matches!(&err, ConfigError::InvalidBoardChannelAuthor { .. }),
                "{bad:?}: {err:?}"
            );
        }
        validate_board_channel_author("orchestrator").expect("a plain author");
    }
}
