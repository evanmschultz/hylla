//! The terminal a process runs in, as the desktop app names it.
//!
//! The app exports one name per terminal into the shell it starts, and a process
//! started under that shell (an agent, and the `hylla serve` the agent runs)
//! inherits it. A question that process raises carries the name, so the app can
//! tell the terminal's wait is already covered by a board push.

/// The variable the desktop app sets in every terminal it starts.
pub const TERMINAL_IDENTITY_VAR: &str = "HYLLA_TERMINAL_IDENTITY";

/// Longest name accepted. The app's own names are a uuid and an id, far
/// shorter; anything longer did not come from it.
pub const TERMINAL_IDENTITY_MAX_CHARS: usize = 128;

/// A terminal name that could not have come from the app.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{TERMINAL_IDENTITY_VAR} is set but {reason}; it is set by the Hylla app in its terminals")]
pub struct TerminalIdentityError {
    /// What is wrong with it.
    pub reason: &'static str,
}

/// Why `name` is not a terminal name, if it is not: blank, padded, too long,
/// or holding anything but ASCII letters, digits, `-` and `.`.
#[must_use]
pub fn terminal_identity_refusal(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        Some("empty")
    } else if name.chars().count() > TERMINAL_IDENTITY_MAX_CHARS {
        Some("longer than any terminal name")
    } else if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
    {
        Some("not made of letters, digits, `-` and `.`")
    } else {
        None
    }
}

/// The terminal this process runs in, when it runs in one the app started.
///
/// # Errors
/// [`TerminalIdentityError`] when the variable is set to something the app
/// never writes, including bytes that are not unicode.
pub fn terminal_identity() -> Result<Option<String>, TerminalIdentityError> {
    match std::env::var(TERMINAL_IDENTITY_VAR) {
        Ok(name) => match terminal_identity_refusal(&name) {
            Some(reason) => Err(TerminalIdentityError { reason }),
            None => Ok(Some(name)),
        },
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(TerminalIdentityError {
            reason: "not unicode",
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RestoreVar;

    #[test]
    fn a_terminal_name_is_read_only_when_it_is_one_the_app_could_write() {
        let _guard = crate::lock_env();
        let restore = RestoreVar::unset(TERMINAL_IDENTITY_VAR);
        assert_eq!(terminal_identity(), Ok(None));

        restore.overwrite("0b6f2d1e-58c4-4a57-9d3e-7f1c2a9b4e60.42");
        assert_eq!(
            terminal_identity(),
            Ok(Some("0b6f2d1e-58c4-4a57-9d3e-7f1c2a9b4e60.42".to_owned()))
        );

        for bad in [
            "",
            " x",
            "a b",
            "x\n",
            &"a".repeat(TERMINAL_IDENTITY_MAX_CHARS + 1),
        ] {
            restore.overwrite(bad);
            assert!(terminal_identity().is_err(), "{bad:?} was read as a name");
        }
    }
}
