//! One running app per data directory. A second app on the same directory
//! would find the first one's terminals in the session daemon and take them
//! over, and both would write the same databases.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;

/// Held by the running app, inside its data directory.
const LOCK_FILE: &str = "app.lock";

/// This process's hold on its data directory. [`claim`] is the only way to
/// make one, and whatever opens the directory's databases or takes its
/// terminals asks for it, so none of that can run before the claim.
#[derive(Debug)]
pub struct Claim {
    _lock: File,
}

/// Claims `data_root` for this process until it exits. The lock dies with
/// the process, so a crash never blocks the next launch, and the file is
/// opened close-on-exec, so a process this app starts (the session daemon)
/// never inherits it.
///
/// # Errors
/// Plain words for the person who launched it: another app holds the
/// directory, or the lock cannot be taken at all.
pub fn claim(data_root: &Path) -> Result<Claim, String> {
    std::fs::create_dir_all(data_root).map_err(|e| {
        format!(
            "Hylla could not create its data folder {}: {e}",
            data_root.display()
        )
    })?;
    let path = data_root.join(LOCK_FILE);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|e| format!("Hylla could not open {}: {e}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(Claim { _lock: file }),
        Err(TryLockError::WouldBlock) => Err(format!(
            "Hylla is already running with the data folder {}. Only one Hylla can use a data \
             folder at a time, so this one will close. Switch to the Hylla that is already open.",
            data_root.display()
        )),
        Err(TryLockError::Error(e)) => Err(format!(
            "Hylla could not lock {} to check that no other Hylla is using its data: {e}",
            path.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// flock-style locks conflict between two opens of one file even inside
    /// one process, so this stands in for the second app; the real two-app
    /// run is the acceptance.
    #[test]
    fn a_second_claim_on_a_held_directory_is_refused_in_plain_words() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = claim(dir.path()).expect("the first app claims it");
        let refused = claim(dir.path()).expect_err("a second app on the same directory");
        assert!(
            refused.contains("already running")
                && refused.contains(&dir.path().display().to_string()),
            "{refused}"
        );
        drop(first);
        claim(dir.path()).expect("free again once the first app is gone");
    }

    #[test]
    fn another_directory_is_its_own_claim() {
        let a = tempfile::tempdir().expect("tempdir");
        let b = tempfile::tempdir().expect("tempdir");
        let _a = claim(a.path()).expect("a");
        claim(b.path()).expect("b is not a's");
    }
}
