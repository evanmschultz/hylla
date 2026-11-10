//! A test-wide endpoint check, independent of each app launch's lifetime.

use super::background::Workspace;

/// Declare first in a native test so apps and their cleanup drop before this check.
#[must_use]
pub struct WorkspaceGuard {
    test: String,
    before: String,
    read: Box<dyn Fn() -> Result<Workspace, String> + Send>,
}

impl WorkspaceGuard {
    /// An unreadable screen cannot establish that a native test kept its workspace.
    pub fn begin(test: &str) -> Self {
        Self::with_reader(test, read_workspace)
    }

    fn with_reader(
        test: &str,
        read: impl Fn() -> Result<Workspace, String> + Send + 'static,
    ) -> Self {
        let before = name(read())
            .unwrap_or_else(|why| panic!("{test}: workspace tripwire NOT RUN before test: {why}"));
        eprintln!("{test}: workspace tripwire before={before:?}");
        Self {
            test: test.to_owned(),
            before,
            read: Box::new(read),
        }
    }
}

#[cfg(target_os = "macos")]
fn read_workspace() -> Result<Workspace, String> {
    super::background::focused_workspace()
}

#[cfg(not(target_os = "macos"))]
fn read_workspace() -> Result<Workspace, String> {
    Err("the workspace reader requires macOS".to_owned())
}

fn name(read: Result<Workspace, String>) -> Result<String, String> {
    match read? {
        Workspace::Focused { name, .. } if !name.is_empty() => Ok(name),
        Workspace::Focused { .. } => Err("the focused workspace name is empty".to_owned()),
        Workspace::Absent(why) => Err(why),
    }
}

fn completion(
    test: &str,
    before: &str,
    after: Result<Workspace, String>,
) -> Result<String, String> {
    let after = name(after).map_err(|why| {
        format!("{test}: workspace tripwire FAILED: before={before:?}, after=UNREADABLE: {why}")
    })?;
    let report = format!("{test}: workspace tripwire before={before:?}, after={after:?}");
    if before == after {
        Ok(report)
    } else {
        Err(format!("{report}: focused workspace CHANGED"))
    }
}

impl Drop for WorkspaceGuard {
    fn drop(&mut self) {
        match completion(&self.test, &self.before, (self.read)()) {
            Ok(report) => eprintln!("{report}"),
            // Preserve the original failure instead of aborting on a second panic.
            Err(report) if std::thread::panicking() => eprintln!("{report}"),
            Err(report) => panic!("{report}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn focused(name: &str) -> Result<Workspace, String> {
        Ok(Workspace::Focused {
            name: name.to_owned(),
            parking: "D".to_owned(),
        })
    }

    #[test]
    fn unchanged_endpoint_passes_and_names_the_test_and_both_values() {
        assert_eq!(
            completion("native_test", "S", focused("S")),
            Ok("native_test: workspace tripwire before=\"S\", after=\"S\"".to_owned())
        );
    }

    #[test]
    fn every_changed_endpoint_fails_not_only_the_parking_workspace() {
        for after in ["D", "work", "S-2"] {
            let report = completion("native_test", "S", focused(after)).unwrap_err();
            assert!(report.contains("native_test"), "{report}");
            assert!(report.contains("before=\"S\""), "{report}");
            assert!(report.contains(&format!("after={after:?}")), "{report}");
            assert!(report.ends_with("focused workspace CHANGED"), "{report}");
        }
    }

    #[test]
    fn absent_and_failed_reads_cannot_pass_as_unchanged() {
        for after in [
            Ok(Workspace::Absent("no hook".to_owned())),
            Err("bad hook output".to_owned()),
            focused(""),
        ] {
            let report = completion("native_test", "S", after).unwrap_err();
            assert!(
                report.contains("before=\"S\", after=UNREADABLE"),
                "{report}"
            );
        }
    }

    fn guard(after: Result<Workspace, String>) -> WorkspaceGuard {
        let reads = Arc::new(Mutex::new(vec![after, focused("S")]));
        WorkspaceGuard::with_reader("native_test", move || {
            reads.lock().expect("read queue").pop().expect("two reads")
        })
    }

    #[test]
    fn guard_checks_on_drop_and_rejects_a_changed_endpoint() {
        drop(guard(focused("S")));
        let failed = std::panic::catch_unwind(|| drop(guard(focused("other"))));
        let payload = failed.expect_err("changed focus must fail");
        let report = payload.downcast_ref::<String>().expect("text panic");
        assert!(report.contains("native_test"), "{report}");
        assert!(report.contains("after=\"other\""), "{report}");
    }

    #[test]
    fn a_workspace_failure_during_unwind_preserves_the_original_panic() {
        let failed = std::panic::catch_unwind(|| {
            let _workspace = guard(focused("D"));
            panic!("original native failure");
        });
        let payload = failed.expect_err("the original failure remains");
        assert_eq!(
            payload.downcast_ref::<&str>(),
            Some(&"original native failure")
        );
    }

    #[test]
    fn unreadable_baseline_refuses_before_native_work() {
        let failed = std::panic::catch_unwind(|| {
            let _workspace =
                WorkspaceGuard::with_reader("native_test", || Err("unreadable".to_owned()));
        });
        let payload = failed.expect_err("no baseline");
        let report = payload.downcast_ref::<String>().expect("text panic");
        assert!(report.contains("native_test: workspace tripwire NOT RUN before test"));
    }
}
