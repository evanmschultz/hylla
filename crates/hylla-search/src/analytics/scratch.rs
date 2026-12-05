//! A scratch folder for one test, removed when the test ends, pass or fail.

use std::path::PathBuf;

/// A folder under the system's temporary folder, removed with the guard.
pub(crate) struct Scratch(pub(crate) PathBuf);

impl Scratch {
    /// A new, empty folder named for `test` and this process.
    pub(crate) fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("hylla-search-{test}-{}", std::process::id()));
        // A folder a killed run left behind holds nothing this run needs.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("make the scratch folder");
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
