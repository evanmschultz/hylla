//! Whether a test leaves anything in the temporary folder once its process ends.

use std::process::Command;

/// Runs `test` (its path without the crate name) alone, in a child of the
/// test binary running now, whose temporary folder is an empty one of the
/// caller's own, and returns what the child left there once it exited.
/// `ignored` runs a test marked `#[ignore]`, one that exists to be run here.
pub fn left_in_tmp(test: &str, ignored: bool) -> Vec<String> {
    let tmp = tempfile::tempdir().expect("a temporary folder for the child");
    let mut args = vec!["--exact", test, "--test-threads=1"];
    if ignored {
        args.push("--ignored");
    }
    let out = Command::new(std::env::current_exe().expect("this test binary"))
        .args(&args)
        .env("TMPDIR", tmp.path())
        .output()
        .expect("run the child test");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "{test} did not run and pass alone: {}\n{stdout}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let mut left: Vec<String> = std::fs::read_dir(tmp.path())
        .expect("the child's temporary folder")
        .map(|e| {
            e.expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    left.sort();
    left
}

#[cfg(test)]
mod tests {
    use super::left_in_tmp;

    /// Run only by the oracle's own check: it leaves one file behind.
    #[test]
    #[ignore = "run by left_in_tmp_finds_what_a_test_leaves"]
    fn leaves_one_file() {
        std::fs::write(std::env::temp_dir().join("left-behind"), b"x").expect("write");
    }

    /// Run only by the oracle's own check: everything it makes goes with it.
    #[test]
    #[ignore = "run by left_in_tmp_finds_nothing_after_a_clean_test"]
    fn cleans_up_after_itself() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("inside"), b"x").expect("write");
    }

    #[test]
    fn left_in_tmp_finds_what_a_test_leaves() {
        assert_eq!(
            left_in_tmp("tmp_leak::tests::leaves_one_file", true),
            vec!["left-behind".to_owned()]
        );
    }

    #[test]
    fn left_in_tmp_finds_nothing_after_a_clean_test() {
        assert_eq!(
            left_in_tmp("tmp_leak::tests::cleans_up_after_itself", true),
            Vec::<String>::new()
        );
    }
}
