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
    hylla_config::source_root::active_workspace_root()
        .expect("vendored pdfium requires an active Hylla workspace")
        .join("vendor/pdfium/lib")
}

/// The directory holding the native pdfium library, or `None` after printing
/// `SKIP <test>: <reason>`.
///
/// # Panics
/// When [`PDFIUM_TEST_LIB_DIR_VAR`] names a directory without the library, or
/// when [`PDFIUM_TEST_REQUIRED_VAR`] is set and no library is found.
#[must_use]
pub fn pdfium_lib_dir_or_skip(test: &str) -> Option<PathBuf> {
    lib_dir_or_skip_with_fallback(test, vendored_lib_dir)
}

/// [`pdfium_lib_dir_or_skip`] with the checkout's own copy at `vendored`, so a test can drive
/// the real environment reads against a fallback it controls.
fn lib_dir_or_skip_with_fallback(
    test: &str,
    vendored: impl FnOnce() -> PathBuf,
) -> Option<PathBuf> {
    decide(
        test,
        hylla_config::pdfium_test_env::pdfium_test_lib_dir(),
        hylla_config::pdfium_test_env::pdfium_test_required(),
        vendored,
    )
}

fn holds_library(dir: &Path) -> bool {
    dir.join(LIBRARY_NAME).is_file()
}

fn decide(
    test: &str,
    declared: Option<OsString>,
    required: bool,
    vendored: impl FnOnce() -> PathBuf,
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
    let vendored = vendored();
    if holds_library(&vendored) {
        return Some(vendored);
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
            || vendored.path().to_path_buf(),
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
            || vendored.path().to_path_buf(),
        );
    }

    #[test]
    fn the_vendored_directory_serves_when_none_is_declared() {
        let vendored = dir_holding_library();
        let found = decide("t", None, true, || vendored.path().to_path_buf());
        assert_eq!(found.as_deref(), Some(vendored.path()));
    }

    #[test]
    fn an_absent_library_skips_when_not_required() {
        let empty = tempfile::tempdir().expect("tempdir");
        assert_eq!(
            decide("t", None, false, || empty.path().to_path_buf()),
            None
        );
    }

    #[test]
    #[should_panic(expected = "PDFIUM_TEST_REQUIRED is set")]
    fn an_absent_library_fails_when_required() {
        let empty = tempfile::tempdir().expect("tempdir");
        decide("t", None, true, || empty.path().to_path_buf());
    }

    #[test]
    fn the_public_finder_honors_an_explicit_directory_outside_a_checkout() {
        const CHILD: &str = "HYLLA_TEST_PDFIUM_PUBLIC_FINDER_CHILD";
        const NAME: &str =
            "pdfium::tests::the_public_finder_honors_an_explicit_directory_outside_a_checkout";
        const FOUND: &str = "child-public-finder-found";
        if std::env::var_os(CHILD).is_some() {
            let expected = hylla_config::pdfium_test_env::pdfium_test_lib_dir().map(PathBuf::from);
            assert_eq!(pdfium_lib_dir_or_skip("child-public"), expected);
            println!("{FOUND}");
            return;
        }
        let cwd = tempfile::tempdir().expect("isolated cwd");
        let declared = dir_holding_library();
        let empty = tempfile::tempdir().expect("empty library directory");
        for (dir, failure) in [
            (Some(declared.path()), None),
            (Some(empty.path()), Some("holds no")),
            (
                None,
                Some("vendored pdfium requires an active Hylla workspace"),
            ),
        ] {
            let mut cmd = std::process::Command::new(std::env::current_exe().expect("test binary"));
            cmd.args(["--exact", NAME, "--nocapture", "--test-threads=1"])
                .current_dir(cwd.path())
                .env(CHILD, "1")
                .env_remove("CARGO_MANIFEST_DIR")
                .env_remove(PDFIUM_TEST_LIB_DIR_VAR)
                .env_remove(PDFIUM_TEST_REQUIRED_VAR);
            if let Some(dir) = dir {
                cmd.env(PDFIUM_TEST_LIB_DIR_VAR, dir);
            }
            let out = cmd.output().expect("child runs");
            let said = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            if let Some(failure) = failure {
                assert!(!out.status.success(), "expected {failure}: {said}");
                assert!(said.contains(failure) && !said.contains(FOUND), "{said}");
            } else {
                assert!(out.status.success() && said.contains(FOUND), "{said}");
            }
        }
    }

    /// The finder's own environment reads, not `decide` alone: a wiring that dropped the
    /// required flag would turn every provisioned tier green on a skip. The variables are set
    /// on a child run of this test, never on this process.
    #[test]
    fn the_required_flag_read_from_the_environment_fails_an_absent_library() {
        const CHILD: &str = "HYLLA_TEST_PDFIUM_FINDER_CHILD";
        const NAME: &str =
            "pdfium::tests::the_required_flag_read_from_the_environment_fails_an_absent_library";
        const SKIPPED: &str = "child-finder-skipped";
        if std::env::var_os(CHILD).is_some() {
            let empty = tempfile::tempdir().expect("tempdir");
            assert_eq!(
                lib_dir_or_skip_with_fallback("child", || empty.path().to_path_buf()),
                None
            );
            println!("{SKIPPED}");
            return;
        }
        let run = |required: bool| {
            let mut cmd = std::process::Command::new(std::env::current_exe().expect("test binary"));
            cmd.args(["--exact", NAME, "--nocapture", "--test-threads=1"])
                .env(CHILD, "1")
                .env_remove(PDFIUM_TEST_LIB_DIR_VAR)
                .env_remove(PDFIUM_TEST_REQUIRED_VAR);
            if required {
                cmd.env(PDFIUM_TEST_REQUIRED_VAR, "1");
            }
            let out = cmd.output().expect("child runs");
            let said = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            (out.status.success(), said)
        };

        let (ok, said) = run(false);
        assert!(ok, "unrequired, an absent library skips: {said}");
        assert!(
            said.contains(SKIPPED) && said.contains("SKIP child:"),
            "the child must reach the finder and skip, not filter itself out: {said}"
        );

        let (ok, said) = run(true);
        assert!(!ok, "required, an absent library must fail the run: {said}");
        assert!(
            said.contains("PDFIUM_TEST_REQUIRED is set") && !said.contains(SKIPPED),
            "the failure must be the finder's own refusal: {said}"
        );
    }
}
