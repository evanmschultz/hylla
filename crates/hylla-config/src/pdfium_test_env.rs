//! Where a test finds the native pdfium library, read here because this crate
//! is the workspace's sole env reader.
//!
//! Neither name carries [`crate::ENV_PREFIX`]: the product reads every such
//! variable as configuration and some suites refuse to run while one is set,
//! yet a gate exports these to every test it runs.

use std::ffi::OsString;

/// The directory holding the native pdfium library for tests. A declared
/// directory that holds none is a defect, never a reason to skip.
pub const PDFIUM_TEST_LIB_DIR_VAR: &str = "PDFIUM_TEST_LIB_DIR";

/// Set, to any value, by a tier that provisions pdfium: an absent library
/// FAILS there instead of skipping, so a provisioned tier never goes green on
/// a skip.
pub const PDFIUM_TEST_REQUIRED_VAR: &str = "PDFIUM_TEST_REQUIRED";

/// The declared test library directory, verbatim.
pub fn pdfium_test_lib_dir() -> Option<OsString> {
    std::env::var_os(PDFIUM_TEST_LIB_DIR_VAR)
}

/// Whether this tier requires pdfium. Presence decides, whatever the value: a
/// reader that took `0` or an empty value as "not required" would turn a
/// mistyped declaration into a silent skip.
pub fn pdfium_test_required() -> bool {
    std::env::var_os(PDFIUM_TEST_REQUIRED_VAR).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RestoreVar;

    #[test]
    fn the_test_library_dir_arrives_verbatim_or_not_at_all() {
        let _guard = crate::lock_env();
        let restore = RestoreVar::unset(PDFIUM_TEST_LIB_DIR_VAR);
        assert_eq!(pdfium_test_lib_dir(), None);

        restore.overwrite("/opt/pdfium/lib");
        assert_eq!(
            pdfium_test_lib_dir(),
            Some(OsString::from("/opt/pdfium/lib"))
        );
    }

    #[test]
    fn any_declared_value_requires_pdfium() {
        let _guard = crate::lock_env();
        let restore = RestoreVar::unset(PDFIUM_TEST_REQUIRED_VAR);
        assert!(!pdfium_test_required());

        for value in ["1", "0", ""] {
            restore.overwrite(value);
            assert!(pdfium_test_required(), "{value:?} must require pdfium");
        }
    }

    #[test]
    fn neither_name_is_in_the_product_namespace() {
        for name in [PDFIUM_TEST_LIB_DIR_VAR, PDFIUM_TEST_REQUIRED_VAR] {
            assert!(!name.starts_with(crate::ENV_PREFIX), "{name}");
        }
    }
}
