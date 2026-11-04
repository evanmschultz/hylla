//! Terminal ids never repeat, across launches too. A saved tab names its
//! shell by id; an id handed out again would let that tab claim a stranger's
//! shell. The highest id handed out is kept in the data directory, written
//! before the id is used.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

/// Holds the highest terminal id this data directory has handed out.
const ID_FILE: &str = "terminal-ids";

/// Holds this data directory's own name, a uuid written once. Ids repeat
/// across data directories; the name in front of one makes it a terminal's
/// name no other data directory hands out.
const NAMESPACE_FILE: &str = "terminal-namespace";

pub(crate) struct IdFile {
    path: PathBuf,
    namespace_path: PathBuf,
    /// The highest id written, so a slower writer of a lower id never moves
    /// the file backwards.
    written: Mutex<u32>,
    namespace: OnceLock<String>,
}

impl IdFile {
    pub(crate) fn at(data_root: &Path) -> Self {
        Self {
            path: data_root.join(ID_FILE),
            namespace_path: data_root.join(NAMESPACE_FILE),
            written: Mutex::new(0),
            namespace: OnceLock::new(),
        }
    }

    /// The name of terminal `id`, unique across data directories: this
    /// directory's uuid, then the id. Exported into the terminal's shell as
    /// `hylla_config::TERMINAL_IDENTITY_VAR`.
    pub(crate) fn identity(&self, id: u32) -> Result<String, String> {
        Ok(format!("{}.{id}", self.namespace()?))
    }

    /// This data directory's uuid, written the first time it is asked for.
    /// Two first askers racing both read the one that landed.
    pub(crate) fn namespace(&self) -> Result<&str, String> {
        if let Some(ns) = self.namespace.get() {
            return Ok(ns);
        }
        let read = match std::fs::read_to_string(&self.namespace_path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.write_namespace()?;
                std::fs::read_to_string(&self.namespace_path).map_err(|e| {
                    format!("terminal names: {}: {e}", self.namespace_path.display())
                })?
            }
            Err(e) => {
                return Err(format!(
                    "terminal names: {}: {e}",
                    self.namespace_path.display()
                ))
            }
        };
        let ns = uuid::Uuid::parse_str(read.trim())
            .map_err(|e| {
                format!(
                    "terminal names: {} holds {:?}, not a uuid ({e}); remove it only once no \
                     terminal is running",
                    self.namespace_path.display(),
                    read.trim()
                )
            })?
            .to_string();
        Ok(self.namespace.get_or_init(|| ns))
    }

    /// Writes a fresh uuid unless one landed first: written whole beside the
    /// file, then linked into place, which fails rather than replace one.
    fn write_namespace(&self) -> Result<(), String> {
        let tmp = self
            .namespace_path
            .with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
        let fail = |e: std::io::Error| {
            format!(
                "terminal names: {} could not be written, so no terminal can be named: {e}",
                self.namespace_path.display()
            )
        };
        std::fs::write(&tmp, format!("{}\n", uuid::Uuid::new_v4())).map_err(fail)?;
        let linked = std::fs::hard_link(&tmp, &self.namespace_path);
        // The link holds the bytes now, or another writer's does.
        if let Err(e) = std::fs::remove_file(&tmp) {
            log::warn!("terminal names: {} was left behind: {e}", tmp.display());
        }
        match linked {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            Err(e) => Err(fail(e)),
        }
    }

    /// The highest id recorded; 0 when none ever was.
    pub(crate) fn highest(&self) -> Result<u32, String> {
        let mut written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        let stored = match std::fs::read_to_string(&self.path) {
            Ok(text) => text.trim().parse::<u32>().map_err(|e| {
                format!(
                    "terminal ids: {} holds {:?}, not an id ({e}); remove it only once no \
                     terminal is running",
                    self.path.display(),
                    text.trim()
                )
            })?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
            Err(e) => return Err(format!("terminal ids: {}: {e}", self.path.display())),
        };
        *written = (*written).max(stored);
        Ok(*written)
    }

    /// Records `id` as handed out. Replaced whole, so a crash mid-write
    /// leaves the previous value, never a torn one.
    pub(crate) fn record(&self, id: u32) -> Result<(), String> {
        let mut written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        if id <= *written {
            return Ok(());
        }
        let tmp = self.path.with_extension("tmp");
        std::fs::write(&tmp, format!("{id}\n"))
            .and_then(|()| std::fs::rename(&tmp, &self.path))
            .map_err(|e| {
                format!(
                    "terminal ids: {} could not be written, so no terminal id can be handed out \
                     safely: {e}",
                    self.path.display()
                )
            })?;
        *written = id;
        Ok(())
    }
}

static IDS: OnceLock<IdFile> = OnceLock::new();

/// Called once at startup, with the data directory this app holds.
pub(crate) fn install(data_root: &Path) {
    if IDS.set(IdFile::at(data_root)).is_err() {
        log::error!("terminal ids: installed twice; the first is kept");
    }
}

#[cfg(not(test))]
pub(crate) fn store() -> Result<&'static IdFile, String> {
    IDS.get()
        .ok_or_else(|| "terminal ids: the id file was never installed".to_owned())
}

/// Tests share one file of their own, as the app's terminals share the app's.
#[cfg(test)]
pub(crate) fn store() -> Result<&'static IdFile, String> {
    static TEST: std::sync::LazyLock<IdFile> =
        std::sync::LazyLock::new(|| IdFile::at(&crate::test_dirs::for_process("hylla-test-ids-")));
    Ok(IDS.get().unwrap_or(&TEST))
}

/// The name of terminal `id` in the data directory this app holds.
pub(crate) fn identity(id: u32) -> Result<String, String> {
    store()?.identity(id)
}

/// This computer's own id, as every list of its terminals carries it: the
/// data directory's uuid, which no other computer's ids share. A device
/// paired with two computers meets the same terminal numbers on both, so a
/// terminal is its computer and its number.
pub(crate) fn computer() -> Result<String, String> {
    store()?.namespace().map(str::to_owned)
}

/// Lifts `next` above every id `ids` ever handed out.
pub(crate) fn lift(next: &AtomicU32, ids: &IdFile) -> Result<(), String> {
    let highest = ids.highest()?;
    next.fetch_max(highest.saturating_add(1), Ordering::Relaxed);
    Ok(())
}

/// The next id, above every id ever recorded, and recorded before it is
/// returned. A record that cannot be read hands out nothing.
pub(crate) fn allocate(next: &AtomicU32, ids: &IdFile) -> Result<u32, String> {
    lift(next, ids)?;
    let id = next.fetch_add(1, Ordering::Relaxed);
    ids.record(id)?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run alone by the test below, in a child process: uses the shared test
    /// store, so its directory exists while the child runs.
    #[test]
    #[ignore = "run by the_test_store_is_gone_once_its_process_exits"]
    fn uses_the_test_store() {
        let ids = store().expect("the test store");
        let next = AtomicU32::new(1);
        allocate(&next, ids).expect("an id");
        assert!(ids.path.is_file(), "{}", ids.path.display());
    }

    #[test]
    fn the_test_store_is_gone_once_its_process_exits() {
        let left = hylla_test_support::tmp_leak::left_in_tmp(
            "modules::pty::ids::tests::uses_the_test_store",
            true,
        );
        assert_eq!(
            left,
            Vec::<String>::new(),
            "the test store outlived its process"
        );
    }

    /// A launch with no daemon to ask, after one that handed out ids whose
    /// shells are all gone, still never hands one of them out again.
    #[test]
    fn ids_never_repeat_across_launches_even_when_no_shell_is_left() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first: Vec<u32> = {
            let ids = IdFile::at(dir.path());
            let next = AtomicU32::new(1);
            (0..3).map(|_| allocate(&next, &ids).expect("id")).collect()
        };
        assert_eq!(first, [1, 2, 3]);
        let ids = IdFile::at(dir.path());
        let next = AtomicU32::new(1);
        assert_eq!(allocate(&next, &ids).expect("id"), 4, "an id came back");
    }

    /// Two opens racing: the one that finishes last may hold the lower id,
    /// and must not move the record back under the higher.
    #[test]
    fn a_lower_id_recorded_late_never_lowers_the_record() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ids = IdFile::at(dir.path());
        ids.record(6).expect("six");
        ids.record(5).expect("five");
        assert_eq!(IdFile::at(dir.path()).highest().expect("read"), 6);
    }

    /// A terminal's name holds its id, stays the same across launches on one
    /// data directory, and differs on another directory where the same id is
    /// handed out again.
    #[test]
    fn a_terminal_name_is_stable_on_one_data_dir_and_differs_across_dirs() {
        let one = tempfile::tempdir().expect("tempdir");
        let other = tempfile::tempdir().expect("tempdir");
        let name = IdFile::at(one.path()).identity(7).expect("name");
        assert!(name.ends_with(".7"), "{name}");
        assert_eq!(
            hylla_config::terminal_identity_refusal(&name),
            None,
            "{name}"
        );
        assert_eq!(
            IdFile::at(one.path()).identity(7).expect("name again"),
            name,
            "a relaunch renamed the terminal"
        );
        assert_ne!(
            IdFile::at(other.path()).identity(7).expect("other dir"),
            name,
            "two data directories gave one terminal name"
        );
    }

    #[test]
    fn a_namespace_that_is_not_a_uuid_is_refused_loudly_and_kept() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join(NAMESPACE_FILE), "mine\n").expect("write");
        let err = IdFile::at(dir.path()).identity(1).expect_err("garbage");
        assert!(err.contains("not a uuid"), "{err}");
        assert_eq!(
            std::fs::read_to_string(dir.path().join(NAMESPACE_FILE)).expect("read"),
            "mine\n"
        );
    }

    #[test]
    fn a_record_that_is_not_an_id_is_refused_loudly_never_read_as_zero() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join(ID_FILE), "twelve\n").expect("write");
        let err = allocate(&AtomicU32::new(1), &IdFile::at(dir.path())).expect_err("garbage");
        assert!(err.contains("not an id"), "{err}");
        assert_eq!(
            std::fs::read_to_string(dir.path().join(ID_FILE)).expect("read"),
            "twelve\n",
            "a record nobody could read was overwritten"
        );
    }
}
