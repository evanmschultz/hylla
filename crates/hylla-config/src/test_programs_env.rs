//! Whether a run's test programs come prebuilt, read here because this crate is the workspace's
//! sole env reader.
//!
//! A run from a nextest archive has the test programs and the stand-in programs they start, but no
//! cargo build state: asking cargo for a stand-in there compiles its whole dependency tree inside a
//! test's time limit. nextest sets no variable that says a run comes from an archive (its
//! environment variables page names only remapped paths), so the job that runs one sets this.
//!
//! The name carries no [`crate::ENV_PREFIX`], for the reason [`crate::pdfium_test_env`] gives.

/// Set, to any value, by a run whose test programs and stand-in programs were built before it
/// started, as a run from a nextest archive: nothing is compiled there.
pub const TEST_PROGRAMS_PREBUILT_VAR: &str = "TEST_PROGRAMS_PREBUILT";

/// Whether this run's programs come prebuilt. Presence decides, whatever the value, as for
/// [`crate::file_modes_test_env::file_modes_test_required`].
pub fn test_programs_prebuilt() -> bool {
    std::env::var_os(TEST_PROGRAMS_PREBUILT_VAR).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RestoreVar;

    #[test]
    fn any_declared_value_means_prebuilt() {
        let _guard = crate::lock_env();
        let restore = RestoreVar::unset(TEST_PROGRAMS_PREBUILT_VAR);
        assert!(!test_programs_prebuilt());

        for value in ["1", "0", ""] {
            restore.overwrite(value);
            assert!(test_programs_prebuilt(), "{value:?} must mean prebuilt");
        }
    }

    #[test]
    fn the_name_is_not_in_the_product_namespace() {
        assert!(!TEST_PROGRAMS_PREBUILT_VAR.starts_with(crate::ENV_PREFIX));
    }
}
