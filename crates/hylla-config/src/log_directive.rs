//! The raw `RUST_LOG` read, kept inside the sole env-reading crate.

use crate::ConfigError;

/// The environment variable every Rust logging stack reads for its filter.
pub const RUST_LOG: &str = "RUST_LOG";

/// Reads `RUST_LOG` VERBATIM, keeping unset, set-but-empty and non-unicode
/// three distinct answers.
///
/// WHY HERE: `hylla-config` is the SOLE reader of the process environment
/// (`cargo xtask env-guard` allowlists nothing else), so a log seam that needs
/// the operator's declaration must come through this crate.
///
/// WHY NOT [`crate::resolve_secret_from_env`]: that resolver collapses unset,
/// non-unicode and whitespace-only into ONE refusal, because for a credential
/// they all mean "export it". A log filter has no such equivalence — an EMPTY
/// `RUST_LOG` is a declaration that parses to zero directives and silently
/// drops every event, which the caller must be able to tell apart from the
/// variable never being set at all before it decides to warn or fall back.
///
/// WHY VERBATIM: trimming or normalizing here would decide the filter's
/// meaning inside the reader, where no caller can see it. Directive parsing
/// (and failing loud on garbage) belongs to the log seam.
///
/// WHY `var_os`: `std::env::var` reports non-unicode bytes as an error a
/// caller is tempted to `.ok()` away, turning a PRESENT declaration into
/// "unset" and then into a default the operator never declared. The bytes
/// cannot become a filter, but the caller can still fail loud about them —
/// which it can only do if the read tells it they were there.
pub fn resolve_log_directive() -> Result<Option<String>, ConfigError> {
    match std::env::var_os(RUST_LOG) {
        None => Ok(None),
        Some(raw) => raw.into_string().map(Some).map_err(|_| {
            // The rejected bytes never reach the error; only the key does.
            ConfigError::NonUtf8EnvVar {
                var: RUST_LOG.to_owned(),
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::*;

    /// Restores whatever the surrounding process declared, as an `OsString` so
    /// a non-UTF-8 ambient value survives the test that reads it as an error.
    struct RestoreRustLog(Option<OsString>);

    impl RestoreRustLog {
        fn capture() -> Self {
            Self(std::env::var_os(RUST_LOG))
        }
    }

    impl Drop for RestoreRustLog {
        fn drop(&mut self) {
            // SAFETY: every env test in this crate holds `crate::lock_env`, so
            // no concurrent read of the environment is in flight.
            unsafe {
                match self.0.take() {
                    Some(prior) => std::env::set_var(RUST_LOG, prior),
                    None => std::env::remove_var(RUST_LOG),
                }
            }
        }
    }

    /// The whole reason this accessor exists: an empty declaration parses to
    /// zero directives and drops every event, so a caller that cannot tell it
    /// from an absent variable turns the operator's own declaration into a
    /// silent cap.
    #[test]
    fn empty_unset_and_set_rust_log_stay_three_distinct_answers() {
        let _guard = crate::lock_env();
        let _restore = RestoreRustLog::capture();

        // SAFETY: as in `RestoreRustLog::drop`.
        unsafe { std::env::remove_var(RUST_LOG) };
        assert_eq!(
            resolve_log_directive().expect("unset is not an error"),
            None,
            "unset must read as absent"
        );

        // SAFETY: as in `RestoreRustLog::drop`.
        unsafe { std::env::set_var(RUST_LOG, "") };
        assert_eq!(
            resolve_log_directive().expect("empty is not an error"),
            Some(String::new()),
            "set-but-empty must NOT collapse into unset"
        );

        // SAFETY: as in `RestoreRustLog::drop`.
        unsafe { std::env::set_var(RUST_LOG, "info,hylla=debug") };
        assert_eq!(
            resolve_log_directive().expect("a valid filter is not an error"),
            Some("info,hylla=debug".to_owned()),
            "a declared filter must arrive verbatim"
        );
    }

    /// A PRESENT but non-unicode declaration read as `None` would hand the log
    /// seam a default the operator never declared, with no diagnostic — the
    /// silent coercion the fail-loud rule exists to prevent. The bytes must
    /// stay out of the rendered error: they may be a mispaste of something the
    /// operator never meant to print.
    #[cfg(unix)]
    #[test]
    fn a_non_unicode_rust_log_fails_loud_naming_the_key_and_never_the_bytes() {
        use std::os::unix::ffi::OsStrExt;

        let _guard = crate::lock_env();
        let _restore = RestoreRustLog::capture();

        let bytes: &[u8] = &[0x69, 0x6e, 0x66, 0x6f, 0xff, 0xfe];
        let value = std::ffi::OsStr::from_bytes(bytes);
        // SAFETY: as in `RestoreRustLog::drop`.
        unsafe { std::env::set_var(RUST_LOG, value) };

        let err = resolve_log_directive()
            .expect_err("a present non-unicode declaration must not read as unset");
        assert!(
            matches!(err, ConfigError::NonUtf8EnvVar { .. }),
            "the refusal must be typed, not stringly: {err}"
        );

        let lossy = value.to_string_lossy().into_owned();
        for rendered in [format!("{err}"), format!("{err:?}")] {
            assert!(
                rendered.contains(RUST_LOG),
                "the offending key must be named: {rendered}"
            );
            assert!(
                !rendered.contains(&lossy),
                "the rejected bytes must never be rendered: {rendered}"
            );
        }
    }
}
