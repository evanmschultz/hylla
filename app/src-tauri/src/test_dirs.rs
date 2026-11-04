//! Directories a test process holds for its whole life, removed when it exits.
//!
//! A store a whole test process shares lives in a `static`, and Rust never
//! drops a `static`, so a `TempDir` there is never removed. Each one is made
//! here instead, and an exit handler removes it.

use std::path::PathBuf;
use std::sync::{Mutex, Once, PoisonError};

/// Every directory [`for_process`] made, removed when the process exits.
static MADE: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

extern "C" fn remove_made() {
    let made = std::mem::take(&mut *MADE.lock().unwrap_or_else(PoisonError::into_inner));
    for dir in made {
        if let Err(e) = std::fs::remove_dir_all(&dir) {
            eprintln!("test dirs: {} was not removed: {e}", dir.display());
        }
    }
}

/// A fresh directory named `prefix…` that lasts until this test process
/// exits, for a store the whole process shares. Removal is best effort: it
/// runs on every exit a test process makes by itself, a failed test's
/// included, but a process killed outright runs no exit handler and leaves
/// the directory behind.
pub(crate) fn for_process(prefix: &str) -> PathBuf {
    static HANDLER: Once = Once::new();
    HANDLER.call_once(|| {
        // SAFETY: `remove_made` is a plain `extern "C" fn` taking nothing.
        let registered = unsafe { libc::atexit(remove_made) };
        assert_eq!(registered, 0, "atexit refused the test dirs' handler");
    });
    let dir = tempfile::Builder::new()
        .prefix(prefix)
        .tempdir()
        .expect("a directory for this test process")
        .keep();
    MADE.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(dir.clone());
    dir
}
