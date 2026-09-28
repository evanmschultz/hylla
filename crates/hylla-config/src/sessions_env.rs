//! What the terminal-session daemon reads from its environment, kept inside the
//! sole env-reading crate.
//!
//! The daemon starts the daemon that replaces it with an empty environment, so
//! anything the successor must still see is read here and handed on by name.

use std::ffi::OsString;

/// Where an instrumented build writes its coverage profile. A successor started
/// without it writes the profile into its working directory, which is the
/// source tree when a test runs it.
pub const LLVM_PROFILE_FILE: &str = "LLVM_PROFILE_FILE";

/// Test faults for the session handover: a comma-separated list of named
/// points at which a daemon fails, so a test can watch each rollback happen
/// on the real binary.
pub const SESSIONS_TEST_FAULT_VAR: &str = "HYLLA_SESSIONS_TEST_IMPORT_FAULT";

/// The coverage profile path, verbatim, when one is declared.
pub fn llvm_profile_file() -> Option<OsString> {
    std::env::var_os(LLVM_PROFILE_FILE)
}

/// The declared handover test faults, verbatim.
///
/// Returned as the raw bytes so a successor receives exactly what its
/// predecessor was given; [`sessions_test_fault`] is the reader that decides.
pub fn sessions_test_faults() -> Option<OsString> {
    std::env::var_os(SESSIONS_TEST_FAULT_VAR)
}

/// Whether `point` is among the declared handover test faults. A declaration
/// that is not unicode names no point.
pub fn sessions_test_fault(point: &str) -> bool {
    std::env::var(SESSIONS_TEST_FAULT_VAR).is_ok_and(|v| v.split(',').any(|p| p == point))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RestoreVar;

    #[test]
    fn a_fault_is_declared_only_by_its_exact_name_in_the_list() {
        let _guard = crate::lock_env();
        let restore = RestoreVar::unset(SESSIONS_TEST_FAULT_VAR);
        assert!(!sessions_test_fault("exit-at-start"));
        assert_eq!(sessions_test_faults(), None);

        restore.overwrite("slow-reap,exit-at-start");
        assert!(sessions_test_fault("exit-at-start"));
        assert!(sessions_test_fault("slow-reap"));
        assert!(!sessions_test_fault("exit"));
        assert_eq!(
            sessions_test_faults(),
            Some(OsString::from("slow-reap,exit-at-start"))
        );
    }

    #[test]
    fn the_profile_path_arrives_verbatim_or_not_at_all() {
        let _guard = crate::lock_env();
        let restore = RestoreVar::unset(LLVM_PROFILE_FILE);
        assert_eq!(llvm_profile_file(), None);

        restore.overwrite("/scratch/hylla-%p-%m.profraw");
        assert_eq!(
            llvm_profile_file(),
            Some(OsString::from("/scratch/hylla-%p-%m.profraw"))
        );
    }
}
