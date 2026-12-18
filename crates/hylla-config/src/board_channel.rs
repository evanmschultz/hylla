//! The board channel: whether `hylla serve` pushes the board items addressed to
//! a session into that Claude Code session, and how often it looks for them.
//!
//! Whether it runs, and for whom, is the serve's `--board-channel <author>`
//! flag, never a stored row: `settings.db` is shared by every serve on a data
//! root, so a stored author would wake one session from every serve and refuse
//! every card-pinned spawn. The row holds the polling cadence (no default) and
//! the board gate's budget for each startup probe.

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
    positive_millis(cascade, BOARD_CHANNEL_POLL_INTERVAL_MS_KEY)
}

/// Budget for each board gate response, not for the whole connection.
///
/// # Errors
/// Returns an error naming the key for a nonpositive or malformed declaration.
pub fn resolve_board_channel_probe_timeout(cascade: &Cascade) -> Result<Duration, ConfigError> {
    match positive_millis(cascade, "board.channel.probe_timeout_ms") {
        // Allow a busy upstream to start, below the reported (unverified) 30 s client limit.
        Err(ConfigError::MissingKey(_)) => Ok(Duration::from_secs(25)),
        other => other,
    }
}

fn positive_millis(cascade: &Cascade, key: &str) -> Result<Duration, ConfigError> {
    let raw = cascade.resolve::<i64>(key)?.value;
    let millis = u64::try_from(raw)
        .ok()
        .and_then(NonZeroU64::new)
        .ok_or_else(|| ConfigError::InvalidCap {
            key: key.to_owned(),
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

/// The board name of the person the board notifies. It is never a session's name.
pub const BOARD_PERSON: &str = "developer";

/// The author of Hylla's own board notices, never a session or an alias.
pub const BOARD_SYSTEM: &str = "system";

/// Why a spelling cannot be bound, claimed or used as a board alias.
#[must_use]
pub fn board_name_refusal(name: &str) -> Option<&'static str> {
    if name == BOARD_SYSTEM {
        Some("is reserved for Hylla's own board notices")
    } else if !is_board_name(name) {
        Some("holds something other than lowercase ASCII letters, digits, '-', '_' and '.'")
    } else {
        None
    }
}

/// Whether `c` may stand in a board name: an agent's, a person's, or an alias
/// of either. One set everywhere, so no name can imitate another with
/// look-alike or invisible characters.
#[must_use]
pub fn is_board_name_char(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.')
}

/// Whether `name` is a board name: not empty, and every character one
/// [`is_board_name_char`] takes.
#[must_use]
pub fn is_board_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(is_board_name_char)
}

/// Why one recipient name in a list cannot be stored: names are kept exactly
/// as given, so `" x"` and `"x"` would be two people, and a repeat two
/// deliveries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipientRefusal {
    /// The refused name.
    pub name: String,
    /// What is wrong with it.
    pub reason: &'static str,
}

/// The first name in `names` a reader could not tell apart from another: a
/// blank or padded name, one holding a control character, or one listed
/// twice. `None` when every name is plain. The one rule the work graph, the
/// default-recipients setting and every write check share.
#[must_use]
pub fn recipient_refusal(names: &[String]) -> Option<RecipientRefusal> {
    names.iter().enumerate().find_map(|(i, name)| {
        let reason = if name.trim().is_empty() {
            "it is blank"
        } else if name.trim() != name {
            "it has leading or trailing whitespace"
        } else if name.chars().any(char::is_control) {
            "it holds a control character"
        } else if names[..i].contains(name) {
            "it is listed twice"
        } else {
            return None;
        };
        Some(RecipientRefusal {
            name: name.clone(),
            reason,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;

    #[test]
    fn a_name_a_reader_cannot_tell_apart_is_refused() {
        let names = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        for (list, bad, reason) in [
            (names(&["a", ""]), "", "it is blank"),
            (names(&["  "]), "  ", "it is blank"),
            (
                names(&[" a"]),
                " a",
                "it has leading or trailing whitespace",
            ),
            (names(&["a\tb"]), "a\tb", "it holds a control character"),
            (names(&["a", "b", "a"]), "a", "it is listed twice"),
        ] {
            assert_eq!(
                recipient_refusal(&list),
                Some(RecipientRefusal {
                    name: bad.to_owned(),
                    reason
                }),
                "{list:?}"
            );
        }
        assert_eq!(recipient_refusal(&names(&["a", "b c", "d.e"])), None);
        assert_eq!(recipient_refusal(&[]), None);
    }

    fn cascade(toml: &str) -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(toml).expect("valid toml"));
        c
    }

    #[test]
    fn board_probe_timeout_defaults_only_when_absent() {
        let resolve = |text: &str| resolve_board_channel_probe_timeout(&cascade(text));
        assert_eq!(resolve("").unwrap(), Duration::from_millis(25_000));
        assert_eq!(
            resolve("[board.channel]\nprobe_timeout_ms = 713").unwrap(),
            Duration::from_millis(713)
        );
        for bad in ["0", "-5", "'garbled'"] {
            let err = resolve(&format!("[board.channel]\nprobe_timeout_ms = {bad}")).unwrap_err();
            assert!(
                err.to_string().contains("board.channel.probe_timeout_ms"),
                "{bad}: {err}"
            );
        }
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
