//! Terminal ids never repeat, across launches too. A saved tab names its
//! shell by id; an id handed out again would let that tab claim a stranger's
//! shell. The highest id handed out is kept in the data directory, written
//! before the id is used.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

/// Holds the highest terminal id this data directory has handed out.
const ID_FILE: &str = "terminal-ids";

pub(crate) struct IdFile {
    path: PathBuf,
    /// The highest id written, so a slower writer of a lower id never moves
    /// the file backwards.
    written: Mutex<u32>,
}

impl IdFile {
    pub(crate) fn at(data_root: &Path) -> Self {
        Self {
            path: data_root.join(ID_FILE),
            written: Mutex::new(0),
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
    static TEST: std::sync::LazyLock<IdFile> = std::sync::LazyLock::new(|| {
        let dir = tempfile::tempdir().expect("an id dir").keep();
        IdFile::at(&dir)
    });
    Ok(IDS.get().unwrap_or(&TEST))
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
