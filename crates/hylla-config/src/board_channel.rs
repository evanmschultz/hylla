//! The board channel: whether `hylla serve` pushes board answers into the
//! Claude Code session that asked, and how often it looks for them.
//!
//! Off unless declared. No defaults layer carries these keys: a push nobody
//! asked for is noise, and how often to read `work.db` is the operator's call.

use std::num::NonZeroU64;
use std::time::Duration;

use crate::ConfigError;
use crate::cascade::Cascade;

/// Cascade key turning the channel on.
pub const BOARD_CHANNEL_ENABLED_KEY: &str = "board.channel.enabled";
/// Cascade key for how often `work.db` is checked for new answers.
pub const BOARD_CHANNEL_POLL_INTERVAL_MS_KEY: &str = "board.channel.poll_interval_ms";
/// Cascade key naming whose questions an unpinned serve watches.
pub const BOARD_CHANNEL_AUTHOR_KEY: &str = "board.channel.author";

/// Every key that only means something while the channel is on.
const PARAMETER_KEYS: [&str; 2] = [BOARD_CHANNEL_POLL_INTERVAL_MS_KEY, BOARD_CHANNEL_AUTHOR_KEY];

/// The resolved board-channel declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardChannelDeclaration {
    /// No capability declared, no watcher run.
    Off,
    /// Declare the capability and watch `work.db`.
    On {
        /// Time between two `work.db` checks.
        poll_interval: Duration,
        /// Whose questions to watch. `None` leaves it to the serve's card pin;
        /// a serve with neither refuses to start.
        author: Option<String>,
    },
}

/// Resolve the board-channel declaration from `cascade`.
///
/// # Errors
/// [`ConfigError::MissingKey`] when on without an interval;
/// [`ConfigError::InvalidCap`] for an interval outside `1..`;
/// [`ConfigError::InvalidBoardChannelAuthor`] for a blank or padded author;
/// [`ConfigError::BoardChannelParameterWithoutEnabled`] when a setting is
/// declared while the channel is off; [`ConfigError::Deserialize`] for a
/// wrongly typed value.
pub fn resolve_board_channel(cascade: &Cascade) -> Result<BoardChannelDeclaration, ConfigError> {
    let enabled = cascade
        .resolve_optional::<bool>(BOARD_CHANNEL_ENABLED_KEY)?
        .is_some_and(|r| r.value);
    if !enabled {
        for key in PARAMETER_KEYS {
            if cascade.resolve_optional::<toml::Value>(key)?.is_some() {
                return Err(ConfigError::BoardChannelParameterWithoutEnabled {
                    key: key.to_owned(),
                });
            }
        }
        return Ok(BoardChannelDeclaration::Off);
    }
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
    let author = cascade
        .resolve_optional::<String>(BOARD_CHANNEL_AUTHOR_KEY)?
        .map(|r| r.value);
    if let Some(value) = &author
        && (value.trim().is_empty() || value.trim() != value)
    {
        return Err(ConfigError::InvalidBoardChannelAuthor {
            value: value.clone(),
        });
    }
    Ok(BoardChannelDeclaration::On {
        poll_interval: Duration::from_millis(millis.get()),
        author,
    })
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
    fn absent_is_off() {
        assert_eq!(
            resolve_board_channel(&cascade("")).unwrap(),
            BoardChannelDeclaration::Off
        );
        assert_eq!(
            resolve_board_channel(&cascade("[board.channel]\nenabled = false\n")).unwrap(),
            BoardChannelDeclaration::Off
        );
    }

    #[test]
    fn on_carries_the_declared_interval_and_author() {
        let got = resolve_board_channel(&cascade(
            "[board.channel]\nenabled = true\npoll_interval_ms = 250\nauthor = \"orchestrator\"\n",
        ))
        .unwrap();
        assert_eq!(
            got,
            BoardChannelDeclaration::On {
                poll_interval: Duration::from_millis(250),
                author: Some("orchestrator".to_owned()),
            }
        );
    }

    #[test]
    fn env_turns_it_on() {
        let mut c = Cascade::new();
        c.push(Layer::from_pairs(
            [("ENABLED", "true"), ("POLL_INTERVAL_MS", "1000")]
                .into_iter()
                .map(|(k, v)| (format!("HYLLA_BOARD__CHANNEL__{k}"), v.to_owned())),
        ));
        assert_eq!(
            resolve_board_channel(&c).unwrap(),
            BoardChannelDeclaration::On {
                poll_interval: Duration::from_secs(1),
                author: None,
            }
        );
    }

    #[test]
    fn on_without_an_interval_is_a_missing_key() {
        let err = resolve_board_channel(&cascade("[board.channel]\nenabled = true\n")).unwrap_err();
        assert!(
            matches!(&err, ConfigError::MissingKey(k) if k == BOARD_CHANNEL_POLL_INTERVAL_MS_KEY),
            "{err:?}"
        );
    }

    #[test]
    fn a_non_positive_interval_is_refused_never_clamped() {
        for bad in ["0", "-5"] {
            let err = resolve_board_channel(&cascade(&format!(
                "[board.channel]\nenabled = true\npoll_interval_ms = {bad}\n"
            )))
            .unwrap_err();
            assert!(
                matches!(&err, ConfigError::InvalidCap { key, .. } if key == BOARD_CHANNEL_POLL_INTERVAL_MS_KEY),
                "{bad}: {err:?}"
            );
        }
    }

    #[test]
    fn settings_without_enabled_are_refused() {
        for key in PARAMETER_KEYS {
            let leaf = key.rsplit('.').next().unwrap();
            for enabled in ["", "enabled = false\n"] {
                let toml = format!("[board.channel]\n{enabled}{leaf} = \"x\"\n");
                let err = resolve_board_channel(&cascade(&toml)).unwrap_err();
                assert!(
                    matches!(&err, ConfigError::BoardChannelParameterWithoutEnabled { key: k } if k == key),
                    "{toml}: {err:?}"
                );
            }
        }
    }

    #[test]
    fn a_blank_or_padded_author_is_refused() {
        for bad in ["", "  ", " orchestrator"] {
            let err = resolve_board_channel(&cascade(&format!(
                "[board.channel]\nenabled = true\npoll_interval_ms = 10\nauthor = {bad:?}\n"
            )))
            .unwrap_err();
            assert!(
                matches!(&err, ConfigError::InvalidBoardChannelAuthor { .. }),
                "{bad:?}: {err:?}"
            );
        }
    }
}
