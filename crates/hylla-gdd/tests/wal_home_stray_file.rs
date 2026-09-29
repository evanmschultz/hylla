//! A DEAD WRITER'S LOG THAT CANNOT BE REMOVED MUST KEEP THE PROOF ITS OWNER IS GONE.
//!
//! The lock file is that proof: only a gone owner's lock can be taken. A log directory can hold a
//! file that is not a WAL intent — a Finder `.DS_Store`, an AppleDouble `._lock` on a non-APFS
//! volume — and then cannot be removed after its replay. If the lock goes before the directory,
//! every later start meets a lockless, non-empty log, reads it as "owner cannot be proven gone",
//! and refuses; no serve on that data dir starts again until someone deletes it by hand.

use hylla_gdd::{Coordinator, CoordinatorError, WalHome, WalHomeError};

#[test]
fn a_stray_file_in_a_dead_writers_log_never_leaves_it_lockless() {
    let root = tempfile::tempdir().expect("root");
    let dead = WalHome::claim(root.path()).expect("claim the writer that dies");
    let dead_dir = dead.dir().to_path_buf();
    std::fs::write(dead_dir.join(".DS_Store"), b"").expect("stray file");
    drop(dead);

    let first = Coordinator::claim(root.path()).expect("claim the next start");
    let first_result = first.recover();
    drop(first);
    assert!(
        !dead_dir.exists() || dead_dir.join("lock").is_file(),
        "the dead writer's log was left without its lock: {dead_dir:?}; first start: {:?}",
        first_result.err().map(|e| e.to_string()),
    );

    let second = Coordinator::claim(root.path()).expect("claim a later start");
    let second_result = second.recover();
    assert!(
        !matches!(
            second_result,
            Err(CoordinatorError::WalHome(WalHomeError::Unlocked { .. }))
        ),
        "a later start is refused for a log whose owner an earlier start proved gone: {:?}",
        second_result.err().map(|e| e.to_string()),
    );
}
