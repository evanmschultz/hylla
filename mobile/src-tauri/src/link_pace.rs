//! Which pace a `link_send` asks for. Keystrokes need the link's typing beat; a call the app
//! makes on its own timer, such as a board check, says `quiet` so it never starts the beat.

use hylla_remote_link::pacing::Pace;
use tauri::http::HeaderMap;

use crate::link_commands::LinkCommandError;

/// Absent for a keystroke; [`QUIET`] for a frame the app sends on its own.
pub const LINK_PACE_HEADER: &str = "x-hylla-link-pace";
pub const QUIET: &str = "quiet";

/// A pace header naming no pace this phone knows. Refused rather than read as typed, because a
/// misspelt `quiet` would silently keep the beat running.
#[derive(Debug, PartialEq, Eq)]
pub struct BadPace(pub String);

impl std::fmt::Display for BadPace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "link_send header {LINK_PACE_HEADER} must be {QUIET:?} or absent, not {:?}",
            self.0
        )
    }
}

impl std::error::Error for BadPace {}

impl From<BadPace> for LinkCommandError {
    fn from(e: BadPace) -> Self {
        Self::BadPace(e)
    }
}

/// The pace a send's headers name: no [`LINK_PACE_HEADER`] is [`Pace::Typed`], exactly
/// [`QUIET`] is [`Pace::Quiet`].
///
/// # Errors
///
/// [`BadPace`] for any other value, carrying it as text.
pub fn pace_of(headers: &HeaderMap) -> Result<Pace, BadPace> {
    match headers.get(LINK_PACE_HEADER) {
        None => Ok(Pace::Typed),
        Some(v) if v.as_bytes() == QUIET.as_bytes() => Ok(Pace::Quiet),
        Some(v) => Err(BadPace(String::from_utf8_lossy(v.as_bytes()).into_owned())),
    }
}

#[cfg(test)]
mod tests {
    use tauri::http::HeaderValue;

    use super::*;

    fn with(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        let value = HeaderValue::from_str(value).expect("a legal header value");
        headers.insert(LINK_PACE_HEADER, value);
        headers
    }

    #[test]
    fn absent_is_typed_quiet_is_quiet_and_anything_else_is_refused() {
        assert_eq!(pace_of(&HeaderMap::new()), Ok(Pace::Typed));
        assert_eq!(pace_of(&with(QUIET)), Ok(Pace::Quiet));
        for bad in ["", "Quiet", "quiet ", "typed", "loud"] {
            assert_eq!(pace_of(&with(bad)), Err(BadPace(bad.to_owned())), "{bad:?}");
        }
    }
}
