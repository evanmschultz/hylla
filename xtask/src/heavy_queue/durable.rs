//! The seam for the run service's fsyncs: a file's contents, or a folder's entries.
//!
//! The store, the outbox, the run homes, the grant secrets, the output identity files, the demo
//! and the acceptance helper sync through it. The slot lock writes in `crate::heavy_run` call
//! `sync_all` themselves, so they always reach the drive, in tests too.
//!
//! On macOS `File::sync_all` is a full flush of the drive, which stalls every other writer on it.
//! The service's own tests write many hundreds of small files, so in this crate's test build each
//! seam sync is counted and skipped by default, and a test that must prove a real sync turns it
//! on for its own thread with `real_syncs`.
//!
//! Outside the test build both functions are the plain sync, unless the service config this
//! process started a service from says `durability = "tests-skip"` ([`apply`]). The integration
//! tests under `xtask/tests` link the library built without `cfg(test)`, so that config key is
//! their only way to skip the syncs, in process and in a child `heavy serve` alike. The choice is
//! for the whole process, since every store, outbox and run home in it syncs through here, and
//! it takes effect when a service starts: a write made before the first start still syncs. The
//! key is a config's alone: nothing else sets it, and `heavy serve` prints a LIMIT line, from
//! [`current`], when it is not full. The test build ignores it, so its per-thread counts stay
//! exact.
//!
//! The switch and the counts are per thread. A test reads only the syncs its own thread made, so
//! a store write on another thread, an owner thread or a parallel test, never adds to them, and
//! runs counted whatever this thread chose. A real-sync test therefore writes on its own thread.

use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use super::config::Durability;

/// True while the service this process started last says `durability = "tests-skip"`.
static SKIPPED: AtomicBool = AtomicBool::new(false);

/// Sets this process's durability from the config of the service it starts. Only the service's
/// start calls it, with its config's `durability`, so a production config that names no
/// durability keeps every sync. The service started last wins: a full start turns the syncs
/// back on for every store in the process.
pub(crate) fn apply(durability: Durability) {
    SKIPPED.store(durability == Durability::TestsSkip, Ordering::SeqCst);
}

/// The durability this process's syncs follow now. The test build's syncs ignore it.
pub(crate) fn current() -> Durability {
    if SKIPPED.load(Ordering::SeqCst) {
        Durability::TestsSkip
    } else {
        Durability::Full
    }
}

/// Syncs the contents of `file` to the drive, unless this process skips syncs.
#[cfg(not(test))]
pub(crate) fn sync_file(file: &File) -> io::Result<()> {
    if current() == Durability::TestsSkip {
        return Ok(());
    }
    file.sync_all()
}

/// Syncs the entries of the folder `dir` to the drive, unless this process skips syncs. It
/// opens the folder either way, so a missing folder still fails. An error opening it or syncing
/// it is the same `io::Error`, which each caller words.
#[cfg(not(test))]
pub(crate) fn sync_dir(dir: &Path) -> io::Result<()> {
    let folder = File::open(dir)?;
    if current() == Durability::TestsSkip {
        return Ok(());
    }
    folder.sync_all()
}

/// Syncs the contents of `file` when this thread asked for real syncs; counts it either way.
#[cfg(test)]
pub(crate) fn sync_file(file: &File) -> io::Result<()> {
    if switch::note(switch::Kind::File) {
        file.sync_all()
    } else {
        Ok(())
    }
}

/// Opens the folder `dir` always, so a missing folder still fails, and syncs it when this
/// thread asked for real syncs; counts it either way.
#[cfg(test)]
pub(crate) fn sync_dir(dir: &Path) -> io::Result<()> {
    let folder = File::open(dir)?;
    if switch::note(switch::Kind::Dir) {
        folder.sync_all()
    } else {
        Ok(())
    }
}

#[cfg(test)]
pub(crate) use switch::{Counts, counts, real_syncs, since};

/// The test build's per-thread switch and counts.
#[cfg(test)]
mod switch {
    use std::cell::Cell;

    /// What a sync made durable.
    #[derive(Clone, Copy)]
    pub(super) enum Kind {
        File,
        Dir,
    }

    /// The syncs this thread made so far, split by kind and by whether the drive was flushed.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct Counts {
        pub(crate) real_files: u64,
        pub(crate) real_dirs: u64,
        pub(crate) counted_files: u64,
        pub(crate) counted_dirs: u64,
    }

    thread_local! {
        static REAL: Cell<bool> = const { Cell::new(false) };
        static COUNTS: Cell<Counts> = const { Cell::new(Counts {
            real_files: 0,
            real_dirs: 0,
            counted_files: 0,
            counted_dirs: 0,
        }) };
    }

    /// Counts one sync of `kind` on this thread; true when it must reach the drive.
    pub(super) fn note(kind: Kind) -> bool {
        let real = REAL.with(Cell::get);
        COUNTS.with(|c| {
            let mut n = c.get();
            match (kind, real) {
                (Kind::File, true) => n.real_files += 1,
                (Kind::Dir, true) => n.real_dirs += 1,
                (Kind::File, false) => n.counted_files += 1,
                (Kind::Dir, false) => n.counted_dirs += 1,
            }
            c.set(n);
        });
        real
    }

    /// The syncs this thread made so far.
    pub(crate) fn counts() -> Counts {
        COUNTS.with(Cell::get)
    }

    /// The syncs this thread made between `before` and now.
    pub(crate) fn since(before: Counts) -> Counts {
        let now = counts();
        Counts {
            real_files: now.real_files - before.real_files,
            real_dirs: now.real_dirs - before.real_dirs,
            counted_files: now.counted_files - before.counted_files,
            counted_dirs: now.counted_dirs - before.counted_dirs,
        }
    }

    /// Restores this thread's earlier choice when dropped.
    pub(crate) struct RealSyncs {
        before: bool,
    }

    impl Drop for RealSyncs {
        fn drop(&mut self) {
            REAL.with(|r| r.set(self.before));
        }
    }

    /// Makes every sync on this thread reach the drive until the guard drops.
    pub(crate) fn real_syncs() -> RealSyncs {
        RealSyncs {
            before: REAL.with(|r| r.replace(true)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heavy_queue::store;

    #[test]
    fn a_record_write_with_real_syncs_flushes_the_file_and_its_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("record.json");
        let _real = real_syncs();
        let before = counts();
        store::write_atomic(&path, b"{}\n").unwrap();
        assert_eq!(
            since(before),
            Counts {
                real_files: 1,
                real_dirs: 1,
                ..Counts::default()
            }
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"{}\n");
    }

    #[test]
    fn a_folder_sync_with_real_syncs_flushes_the_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let _real = real_syncs();
        let before = counts();
        store::sync_dir(tmp.path()).unwrap();
        assert_eq!(
            since(before),
            Counts {
                real_dirs: 1,
                ..Counts::default()
            }
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_published_record_with_real_syncs_flushes_the_file_and_its_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let _real = real_syncs();
        let before = counts();
        crate::heavy_queue::demo::publish_new(tmp.path(), "record", b"whole").unwrap();
        assert_eq!(
            since(before),
            Counts {
                real_files: 1,
                real_dirs: 1,
                ..Counts::default()
            }
        );
    }

    #[test]
    fn a_record_write_in_tests_is_counted_and_never_flushed() {
        let tmp = tempfile::tempdir().unwrap();
        let before = counts();
        store::write_atomic(&tmp.path().join("record.json"), b"{}\n").unwrap();
        assert_eq!(
            since(before),
            Counts {
                counted_files: 1,
                counted_dirs: 1,
                ..Counts::default()
            }
        );
    }

    #[test]
    fn the_guard_restores_counted_syncs() {
        let tmp = tempfile::tempdir().unwrap();
        drop(real_syncs());
        let before = counts();
        sync_dir(tmp.path()).unwrap();
        assert_eq!(since(before).counted_dirs, 1);
        assert_eq!(since(before).real_dirs, 0);
    }

    #[test]
    fn a_counted_folder_sync_still_fails_on_a_missing_folder() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(sync_dir(&tmp.path().join("missing")).is_err());
    }
}
