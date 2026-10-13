//! Where a test finds the native pdfium library: the one finder every real-pdfium test uses.
//!
//! pdfium is the one thing outside Hylla on a PDF's path, and `vendor/` is gitignored, so a fresh
//! clone or a lane has no library of its own. A test finds it at
//! [`PDFIUM_TEST_LIB_DIR_VAR`], else at this checkout's `vendor/pdfium/lib`. Without either it
//! prints a `SKIP` line and the caller returns, unless [`PDFIUM_TEST_REQUIRED_VAR`] is set, where
//! it fails: nextest counts a test that returns as PASS, so only a tier that requires pdfium can
//! tell a skip from a pass.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub use hylla_config::pdfium_test_env::{PDFIUM_TEST_LIB_DIR_VAR, PDFIUM_TEST_REQUIRED_VAR};

/// The library's file name on this platform, as `pdfium-render` binds it.
pub const LIBRARY_NAME: &str = if cfg!(target_os = "macos") {
    "libpdfium.dylib"
} else if cfg!(target_os = "windows") {
    "pdfium.dll"
} else {
    "libpdfium.so"
};

/// This checkout's own copy, where a developer extracts the library.
#[must_use]
pub fn vendored_lib_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/pdfium/lib")
}

/// The directory holding the native pdfium library, or `None` after printing
/// `SKIP <test>: <reason>`.
///
/// # Panics
/// When [`PDFIUM_TEST_LIB_DIR_VAR`] names a directory without the library, or
/// when [`PDFIUM_TEST_REQUIRED_VAR`] is set and no library is found.
#[must_use]
pub fn pdfium_lib_dir_or_skip(test: &str) -> Option<PathBuf> {
    decide(
        test,
        hylla_config::pdfium_test_env::pdfium_test_lib_dir(),
        hylla_config::pdfium_test_env::pdfium_test_required(),
        &vendored_lib_dir(),
    )
}

fn holds_library(dir: &Path) -> bool {
    dir.join(LIBRARY_NAME).is_file()
}

fn decide(
    test: &str,
    declared: Option<OsString>,
    required: bool,
    vendored: &Path,
) -> Option<PathBuf> {
    if let Some(declared) = declared {
        let dir = PathBuf::from(declared);
        assert!(
            holds_library(&dir),
            "{test}: {PDFIUM_TEST_LIB_DIR_VAR}={} holds no {LIBRARY_NAME}",
            dir.display()
        );
        return Some(dir);
    }
    if holds_library(vendored) {
        return Some(vendored.to_path_buf());
    }
    let reason = format!(
        "no {LIBRARY_NAME}: {PDFIUM_TEST_LIB_DIR_VAR} unset and none at {} \
         (fetch it as `hylla_doc::PDFIUM_MAC_ARM64_DOWNLOAD_URL` says)",
        vendored.display()
    );
    assert!(
        !required,
        "{test}: {PDFIUM_TEST_REQUIRED_VAR} is set but {reason}"
    );
    eprintln!("SKIP {test}: {reason}");
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir_holding_library() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join(LIBRARY_NAME), b"").expect("write library stand-in");
        dir
    }

    #[test]
    fn a_declared_directory_holding_the_library_wins_over_the_vendored_one() {
        let declared = dir_holding_library();
        let vendored = dir_holding_library();
        let found = decide(
            "t",
            Some(declared.path().as_os_str().to_owned()),
            true,
            vendored.path(),
        );
        assert_eq!(found.as_deref(), Some(declared.path()));
    }

    #[test]
    #[should_panic(expected = "holds no")]
    fn a_declared_directory_without_the_library_fails_even_when_not_required() {
        let empty = tempfile::tempdir().expect("tempdir");
        let vendored = dir_holding_library();
        decide(
            "t",
            Some(empty.path().as_os_str().to_owned()),
            false,
            vendored.path(),
        );
    }

    #[test]
    fn the_vendored_directory_serves_when_none_is_declared() {
        let vendored = dir_holding_library();
        let found = decide("t", None, true, vendored.path());
        assert_eq!(found.as_deref(), Some(vendored.path()));
    }

    #[test]
    fn an_absent_library_skips_when_not_required() {
        let empty = tempfile::tempdir().expect("tempdir");
        assert_eq!(decide("t", None, false, empty.path()), None);
    }

    #[test]
    #[should_panic(expected = "PDFIUM_TEST_REQUIRED is set")]
    fn an_absent_library_fails_when_required() {
        let empty = tempfile::tempdir().expect("tempdir");
        decide("t", None, true, empty.path());
    }
}
