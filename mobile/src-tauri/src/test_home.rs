//! A `HOME` of a test's own, for every test that drives the shipped
//! composition: its stores and its markup folders resolve under the app-data
//! directory, and that must never be the phone owner's, nor another test's
//! that deletes it on drop.

/// `HOME` is one per process and the path resolver reads it on every call,
/// so a test that sets it holds this until it is done.
static HOME_HELD: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// `HOME` pointed at a fresh directory for the holder's whole life.
pub(crate) struct ScratchHome {
    pub(crate) path: std::path::PathBuf,
    previous: Option<std::ffi::OsString>,
    // Dropped after `drop` has put `HOME` back and removed the dir.
    _held: std::sync::MutexGuard<'static, ()>,
}

impl ScratchHome {
    pub(crate) fn new(name: &str) -> Self {
        // A test that panicked while holding it has already put `HOME` back.
        let held = HOME_HELD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let path =
            std::env::temp_dir().join(format!("hylla-mobile-home-{name}-{}", std::process::id()));
        // Left by an earlier run that died before its drop; absent is the usual case.
        let _ = std::fs::remove_dir_all(&path);
        let previous = std::env::var_os("HOME");
        std::env::set_var("HOME", &path);
        Self {
            path,
            previous,
            _held: held,
        }
    }
}

impl Drop for ScratchHome {
    fn drop(&mut self) {
        match &self.previous {
            Some(home) => std::env::set_var("HOME", home),
            None => std::env::remove_var("HOME"),
        }
        // Nothing reads the dir after the test; a failed removal only leaves temp files.
        let _ = std::fs::remove_dir_all(&self.path);
    }
}
