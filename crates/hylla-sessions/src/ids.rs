//! Terminal ids never repeat, across launches too. A saved tab names its
//! shell by id; an id handed out again would let that tab claim a stranger's
//! shell. The highest id handed out is kept in the data directory, written
//! before the id is used.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Holds the highest terminal id this data directory has handed out.
const ID_FILE: &str = "terminal-ids";

/// Holds this data directory's own name, a uuid written once. Ids repeat
/// across data directories; the name in front of one makes it a terminal's
/// name no other data directory hands out.
const NAMESPACE_FILE: &str = "terminal-namespace";

/// The terminal counter and namespace for one data directory.
pub struct IdFile {
    path: PathBuf,
    namespace_path: PathBuf,
    namespace: OnceLock<String>,
}

impl IdFile {
    /// Use the counter and namespace in `data_root`.
    pub fn at(data_root: &Path) -> Self {
        Self {
            path: data_root.join(ID_FILE),
            namespace_path: data_root.join(NAMESPACE_FILE),
            namespace: OnceLock::new(),
        }
    }

    /// The name of terminal `id`, unique across data directories: this
    /// directory's uuid, then the id. Exported into the terminal's shell as
    /// `hylla_config::TERMINAL_IDENTITY_VAR`.
    pub fn identity(&self, id: u32) -> Result<String, String> {
        Ok(format!("{}.{id}", self.namespace()?))
    }

    /// This data directory's uuid, written the first time it is asked for.
    /// Two first askers racing both read the one that landed.
    pub fn namespace(&self) -> Result<&str, String> {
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
                ));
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

    /// The counter is replaced, so every allocator locks its permanent sibling instead.
    fn lock(&self) -> Result<std::fs::File, String> {
        let path = self.path.with_extension("lock");
        let fail = |e| format!("terminal ids: {}: {e}", path.display());
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .map_err(fail)?;
        let start = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(std::fs::TryLockError::Error(e)) => return Err(fail(e)),
                Err(std::fs::TryLockError::WouldBlock) => {
                    if start.elapsed() >= Duration::from_secs(2) {
                        return Err(format!("terminal ids: {} is busy", path.display()));
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        }
    }

    /// The highest id recorded; 0 when none ever was.
    fn highest(&self) -> Result<u32, String> {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => text.trim().parse::<u32>().map_err(|e| {
                format!(
                    "terminal ids: {} holds {:?}, not an id ({e}); remove it only once no \
                     terminal is running",
                    self.path.display(),
                    text.trim()
                )
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
            Err(e) => Err(format!("terminal ids: {}: {e}", self.path.display())),
        }
    }

    /// Records `id` as handed out. Replaced whole, so a crash mid-write
    /// leaves the previous value, never a torn one.
    fn record(&self, id: u32) -> Result<(), String> {
        let tmp = self.path.with_extension("tmp");
        std::fs::write(&tmp, format!("{id}\n"))
            .and_then(|()| std::fs::rename(&tmp, &self.path))
            .map_err(|e| {
                if let Err(cleanup) = std::fs::remove_file(&tmp)
                    && cleanup.kind() != std::io::ErrorKind::NotFound
                {
                    log::warn!("terminal ids: {} was left behind: {cleanup}", tmp.display());
                }
                format!(
                    "terminal ids: {} could not be written, so no terminal id can be handed out \
                     safely: {e}",
                    self.path.display()
                )
            })
    }
}

/// The next id, above every id ever recorded, and recorded before it is
/// returned. A record that cannot be read hands out nothing.
pub fn allocate(next: &AtomicU32, ids: &IdFile) -> Result<u32, String> {
    let _lock = ids.lock()?;
    let exhausted = || format!("terminal ids: {} is exhausted", ids.path.display());
    let floor = ids.highest()?.checked_add(1).ok_or_else(exhausted)?;
    // The app can observe another live id while we read the record. Reserve
    // against its latest observation, without overwriting a concurrent lift.
    let previous = next
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |seen| {
            seen.max(floor).checked_add(1)
        })
        .map_err(|_| exhausted())?;
    let id = previous.max(floor);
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

    #[test]
    fn exhausted_floors_do_not_wrap_or_reissue_an_id() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ids = IdFile::at(dir.path());
        let next = AtomicU32::new(u32::MAX);
        assert!(allocate(&next, &ids).unwrap_err().contains("exhausted"));
        assert_eq!(next.load(Ordering::Relaxed), u32::MAX);
        std::fs::write(dir.path().join(ID_FILE), "4294967295\n").unwrap();
        assert!(
            allocate(&AtomicU32::new(1), &ids)
                .unwrap_err()
                .contains("exhausted")
        );
        assert_eq!(
            std::fs::read(dir.path().join(ID_FILE)).unwrap(),
            b"4294967295\n"
        );
    }

    mod real_wait {
        use super::*;

        #[test]
        fn a_busy_counter_refuses_then_recovers() {
            let dir = tempfile::tempdir().unwrap();
            let ids = IdFile::at(dir.path());
            let next = AtomicU32::new(14);
            let held = ids.lock().unwrap();
            assert!(allocate(&next, &ids).unwrap_err().contains("busy"));
            drop(held);
            assert_eq!(allocate(&next, &ids).unwrap(), 14);
        }
    }

    fn wait_for_file(path: &Path) {
        let start = Instant::now();
        while !path.exists() {
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "missing {path:?}"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    mod real_program {
        use super::*;

        #[test]
        fn independent_processes_share_one_high_water_mark() {
            const WORKER_DIR: &str = "HYLLA_TEST_TERMINAL_ID_WORKER_DIR";
            if let Some(home) = std::env::var_os(WORKER_DIR) {
                let home = PathBuf::from(home);
                assert!(home.is_absolute());
                assert_eq!(home, std::env::current_dir().unwrap());
                let root = home.parent().unwrap();
                let ids = IdFile::at(root);
                let next = AtomicU32::new(100);
                assert!(allocate(&next, &ids).unwrap_err().contains("busy"));
                std::fs::write(home.join("ready"), []).unwrap();
                wait_for_file(&root.join("go"));
                let mut issued = Vec::new();
                for _ in 0..65 {
                    issued.push(allocate(&next, &ids).unwrap());
                }
                std::fs::write(home.join("issued"), serde_json::to_vec(&issued).unwrap()).unwrap();
                return;
            }

            struct Worker(std::process::Child);
            impl Drop for Worker {
                fn drop(&mut self) {
                    if !matches!(self.0.try_wait(), Ok(Some(_))) {
                        let _ = self.0.kill();
                        let _ = self.0.wait();
                    }
                }
            }

            let dir = tempfile::tempdir().unwrap();
            let held = IdFile::at(dir.path()).lock().unwrap();
            let mut workers = Vec::new();
            for name in ["one", "two"] {
                let home = dir.path().join(name);
                std::fs::create_dir(&home).unwrap();
                let worker = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "ids::tests::real_program::independent_processes_share_one_high_water_mark",
                    ])
                    .env(WORKER_DIR, home.canonicalize().unwrap())
                    .current_dir(&home)
                    .spawn()
                    .unwrap();
                workers.push((Worker(worker), home));
            }
            for (_, home) in &workers {
                wait_for_file(&home.join("ready"));
            }
            drop(held);
            std::fs::write(dir.path().join("go"), []).unwrap();
            let mut all = Vec::<u32>::new();
            for (mut worker, home) in workers {
                assert!(worker.0.wait().unwrap().success());
                let bytes = std::fs::read(home.join("issued")).unwrap();
                all.extend(serde_json::from_slice::<Vec<u32>>(&bytes).unwrap());
            }
            all.sort_unstable();
            assert_eq!(all, (100..230).collect::<Vec<_>>());
            assert_eq!(
                allocate(&AtomicU32::new(1), &IdFile::at(dir.path())).unwrap(),
                230
            );
        }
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
