//! Whether a folder made unreadable really is, for tests that prove "nothing
//! was read" by taking read permission away.
//!
//! Under root, or on a file system that ignores permission bits, a folder
//! with mode `000` can still be listed, so such a test proves nothing. It then
//! prints a `SKIP` line and the caller returns, unless
//! [`FILE_MODES_TEST_REQUIRED_VAR`] is set, where it fails: nextest counts a
//! test that returns as PASS, so only a tier that requires obeyed modes can
//! tell a skip from a pass.

use std::path::Path;

pub use hylla_config::file_modes_test_env::FILE_MODES_TEST_REQUIRED_VAR;

/// Whether `dir`, already given mode `000`, refuses to be listed. `false`
/// after printing `SKIP <test>: <reason>`.
///
/// # Panics
/// When the folder can still be listed and [`FILE_MODES_TEST_REQUIRED_VAR`]
/// is set.
#[must_use]
pub fn unreadable_or_skip(test: &str, dir: &Path) -> bool {
    decide(
        test,
        std::fs::read_dir(dir).is_err(),
        hylla_config::file_modes_test_env::file_modes_test_required(),
    )
}

fn decide(test: &str, unreadable: bool, required: bool) -> bool {
    if unreadable {
        return true;
    }
    let reason = "a folder with mode 000 can still be listed here (running as root, or a file system that ignores modes)";
    assert!(
        !required,
        "{test}: {FILE_MODES_TEST_REQUIRED_VAR} is set but {reason}"
    );
    eprintln!("SKIP {test}: {reason}");
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unreadable_folder_runs_the_test_whether_or_not_required() {
        assert!(decide("t", true, true));
        assert!(decide("t", true, false));
    }

    #[test]
    fn a_listable_folder_skips_when_not_required() {
        assert!(!decide("t", false, false));
    }

    #[test]
    #[should_panic(expected = "FILE_MODES_TEST_REQUIRED is set")]
    fn a_listable_folder_fails_when_required() {
        let _ = decide("t", false, true);
    }

    /// The environment read, not `decide` alone: a wiring that dropped the
    /// flag would turn a requiring tier green on a skip. A plain folder
    /// stands in for one modes failed to lock, since a test may not need root.
    /// The variable is set on a child run of this test, never on this process.
    #[test]
    fn the_required_flag_read_from_the_environment_fails_a_listable_folder() {
        const CHILD: &str = "HYLLA_TEST_FILE_MODES_CHILD";
        const NAME: &str = "file_modes::tests::the_required_flag_read_from_the_environment_fails_a_listable_folder";
        const SKIPPED: &str = "child-file-modes-skipped";
        if std::env::var_os(CHILD).is_some() {
            let listable = tempfile::tempdir().expect("tempdir");
            assert!(!unreadable_or_skip("child", listable.path()));
            println!("{SKIPPED}");
            return;
        }
        let run = |required: bool| {
            let mut cmd = std::process::Command::new(std::env::current_exe().expect("test binary"));
            cmd.args(["--exact", NAME, "--nocapture", "--test-threads=1"])
                .env(CHILD, "1")
                .env_remove(FILE_MODES_TEST_REQUIRED_VAR);
            if required {
                cmd.env(FILE_MODES_TEST_REQUIRED_VAR, "1");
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
        assert!(ok, "unrequired, a listable folder skips: {said}");
        assert!(
            said.contains(SKIPPED) && said.contains("SKIP child:"),
            "the child must reach the check and skip, not filter itself out: {said}"
        );

        let (ok, said) = run(true);
        assert!(!ok, "required, a listable folder must fail the run: {said}");
        assert!(
            said.contains("FILE_MODES_TEST_REQUIRED is set") && !said.contains(SKIPPED),
            "the failure must be the check's own refusal: {said}"
        );
    }
}
