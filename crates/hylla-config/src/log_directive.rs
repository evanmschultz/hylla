//! The raw `RUST_LOG` read, kept inside the sole env-reading crate.

/// The environment variable every Rust logging stack reads for its filter.
pub const RUST_LOG: &str = "RUST_LOG";

/// Reads `RUST_LOG` VERBATIM, keeping unset and set-but-empty distinct.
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
/// A non-unicode value reads as unset: the filter parser takes `&str`, so
/// there is nothing a caller could do with the lossy bytes.
pub fn resolve_log_directive() -> Option<String> {
    std::env::var(RUST_LOG).ok()
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// The reader touches the REAL process environment, which is global
    /// mutable state shared by every test in this binary. `cargo nextest`
    /// gives each test its own process, so serializing here makes that
    /// isolation explicit rather than an accident of the runner.
    static ENV_MUTEX: Mutex<()> = Mutex::new(());

    /// Restores whatever the surrounding process declared, so a run under a
    /// real `RUST_LOG` neither leaks into nor is destroyed by this test.
    struct RestoreRustLog(Option<String>);

    impl Drop for RestoreRustLog {
        fn drop(&mut self) {
            // SAFETY: single-threaded within this test; the mutex above keeps
            // any sibling env test in this binary out while it runs.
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
        let _guard = ENV_MUTEX
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _restore = RestoreRustLog(std::env::var(RUST_LOG).ok());

        // SAFETY: as in `RestoreRustLog::drop`.
        unsafe { std::env::remove_var(RUST_LOG) };
        assert_eq!(resolve_log_directive(), None, "unset must read as absent");

        // SAFETY: as in `RestoreRustLog::drop`.
        unsafe { std::env::set_var(RUST_LOG, "") };
        assert_eq!(
            resolve_log_directive(),
            Some(String::new()),
            "set-but-empty must NOT collapse into unset"
        );

        // SAFETY: as in `RestoreRustLog::drop`.
        unsafe { std::env::set_var(RUST_LOG, "info,hylla=debug") };
        assert_eq!(
            resolve_log_directive(),
            Some("info,hylla=debug".to_owned()),
            "a declared filter must arrive verbatim"
        );
    }
}
