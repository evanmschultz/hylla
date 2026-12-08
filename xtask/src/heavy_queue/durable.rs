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
//! Outside the test build both functions are the plain sync, unless a test harness in this
//! process called `service::skip_syncs_for_this_test_process` (`skip_syncs`). The integration
//! tests under `xtask/tests` link the library built without `cfg(test)` and start their service
//! in process, so that call is their way to skip the syncs; the `heavy` children they spawn are
//! clients, or a `serve` that is refused before it opens any state, so none of them writes a
//! store. No config key, environment variable, flag or feature reaches the switch: only the
//! harness's own hidden function in `service` names it. A test reads every `.rs` file under
//! `xtask/src` and checks that only `heavy_queue/service.rs` names it, and only in its hidden
//! `skip_syncs_for_this_test_process`, and that this file names it only where it defines it. It
//! reads the sources only, so a call through a macro or a generated name is not seen. Once set it
//! holds for every store, outbox and run home of the process until it exits. The test build
//! ignores it, so its per-thread counts stay exact.
//!
//! The test build's switch and counts are per thread. A test reads only the syncs its own thread
//! made, so a store write on another thread, an owner thread or a parallel test, never adds to
//! them, and runs counted whatever this thread chose. A real-sync test therefore writes on its own
//! thread.

use std::fs::File;
use std::io;
use std::path::Path;
#[cfg(any(not(test), target_os = "macos"))]
use std::sync::atomic::{AtomicBool, Ordering};

/// True once a test harness in this process asked that no sync reach the drive. A test build
/// reads it only on macOS.
#[cfg(any(not(test), target_os = "macos"))]
static SKIPPED: AtomicBool = AtomicBool::new(false);

/// Makes every later sync of this process skip the drive, for the rest of its life.
#[cfg(target_os = "macos")]
pub(crate) fn skip_syncs() {
    SKIPPED.store(true, Ordering::SeqCst);
}

/// Whether a test harness in this process turned the syncs off.
#[cfg(not(test))]
fn skipped() -> bool {
    SKIPPED.load(Ordering::SeqCst)
}

/// Syncs the contents of `file` to the drive, unless this process skips syncs.
#[cfg(not(test))]
pub(crate) fn sync_file(file: &File) -> io::Result<()> {
    if skipped() {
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
    if skipped() {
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

    /// Reads the crate's sources as text. Outside this file only the harness's hidden function in
    /// `service.rs` names the switch. In this file only its definition does, leaving out comment
    /// lines and `mod tests`, which ends the file. It cannot see a call through a macro or a
    /// generated name, or code placed after `mod tests`.
    #[test]
    fn only_the_harness_function_in_service_names_the_sync_skip_in_the_crate_sources() {
        // Inspect the package under test, not the checkout that compiled a cached test binary.
        let package = std::env::var_os("CARGO_MANIFEST_DIR").expect("runtime test package");
        let src = Path::new(&package).join("src");
        let mut sources = Vec::new();
        let mut folders = vec![src.clone()];
        while let Some(folder) = folders.pop() {
            let entries = std::fs::read_dir(&folder).unwrap_or_else(|err| {
                panic!("cannot read source folder {}: {err}", folder.display())
            });
            for entry in entries {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    sources.push(path);
                }
            }
        }
        let durable = src.join("heavy_queue").join("durable.rs");
        let service = src.join("heavy_queue").join("service.rs");
        assert!(
            sources.contains(&durable) && sources.contains(&src.join("bin").join("heavy.rs")),
            "the walk read the crate's sources: {sources:?}"
        );
        let naming: Vec<&std::path::PathBuf> = sources
            .iter()
            .filter(|path| **path != durable)
            .filter(|path| {
                std::fs::read_to_string(path)
                    .unwrap()
                    .contains("skip_syncs")
            })
            .collect();
        assert_eq!(
            naming,
            [&service],
            "only service.rs names the sync skip, which only an in-process test harness may set"
        );
        let text = std::fs::read_to_string(&service).unwrap();
        assert_eq!(
            text.matches("skip_syncs").count(),
            2,
            "service.rs names the sync skip only in the harness's own function"
        );
        assert!(
            text.contains(
                "#[doc(hidden)]\npub fn skip_syncs_for_this_test_process() {\n    \
                 durable::skip_syncs();\n}"
            ),
            "only the harness's own hidden function in service.rs turns the syncs off"
        );
        let own = std::fs::read_to_string(&durable).unwrap();
        let (production, _) = own
            .split_once("#[cfg(test)]\nmod tests {")
            .expect("durable.rs keeps its tests in `mod tests`");
        let uses: Vec<&str> = production
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .filter(|line| line.contains("skip_syncs"))
            .collect();
        assert_eq!(
            uses,
            ["pub(crate) fn skip_syncs() {"],
            "durable.rs names the sync skip only where it defines it"
        );
    }

    #[test]
    fn a_counted_folder_sync_still_fails_on_a_missing_folder() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(sync_dir(&tmp.path().join("missing")).is_err());
    }
}
