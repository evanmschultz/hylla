//! Whether a test tier promises that a folder's permission bits are obeyed,
//! read here because this crate is the workspace's sole env reader.
//!
//! A test that proves "nothing was read" by making a folder unreadable cannot
//! prove it where modes are ignored, as under root. It reports a skip there,
//! unless this variable is set, where the skip becomes a failure: a tier that
//! declares modes enforced never goes green on a skip.
//!
//! The name carries no [`crate::ENV_PREFIX`], for the reason
//! [`crate::pdfium_test_env`] gives.

/// Set, to any value, by a tier that runs as an ordinary user on a file
/// system that obeys permission bits.
pub const FILE_MODES_TEST_REQUIRED_VAR: &str = "FILE_MODES_TEST_REQUIRED";

/// Whether this tier requires permission bits to be obeyed. Presence
/// decides, whatever the value, so a mistyped `0` cannot turn into a skip.
pub fn file_modes_test_required() -> bool {
    std::env::var_os(FILE_MODES_TEST_REQUIRED_VAR).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RestoreVar;

    #[test]
    fn any_declared_value_requires_obeyed_modes() {
        let _guard = crate::lock_env();
        let restore = RestoreVar::unset(FILE_MODES_TEST_REQUIRED_VAR);
        assert!(!file_modes_test_required());

        for value in ["1", "0", ""] {
            restore.overwrite(value);
            assert!(file_modes_test_required(), "{value:?} must require it");
        }
    }

    #[test]
    fn the_name_is_not_in_the_product_namespace() {
        assert!(!FILE_MODES_TEST_REQUIRED_VAR.starts_with(crate::ENV_PREFIX));
    }
}
