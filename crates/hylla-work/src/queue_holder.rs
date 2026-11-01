//! A point-in-time lock observation, never a claim or a process-liveness guess.

use std::path::Path;

/// Lock state at the query instant. It grants no right to claim a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HolderObservation {
    Free,
    Held,
    Unknown(HolderUnknown),
}

/// Why the observer cannot attribute a lock state to the requested name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HolderUnknown {
    InvalidName,
    UnsupportedPlatform,
    Missing,
    NotRegular,
    IdentityChanged,
    Io {
        operation: &'static str,
        code: Option<i32>,
    },
}

impl HolderObservation {
    /// Queue evidence keeps uncertainty rather than treating a failed read as absence.
    pub fn evidence(self) -> crate::Observed<crate::HolderStatus> {
        match self {
            Self::Free => crate::Observed::Known(crate::HolderStatus::Absent),
            Self::Held => crate::Observed::Known(crate::HolderStatus::Present),
            Self::Unknown(_) => crate::Observed::Unknown,
        }
    }
}

/// Observe an existing board-name lock without acquiring, releasing or writing it.
/// Missing files remain unknown. Holder JSON is not evidence of a lock.
///
/// A successful answer is only a point-in-time observation, not a lease.
pub fn observe_board_holder(dir: &Path, name: &str) -> HolderObservation {
    if !hylla_config::is_board_name(name) {
        return HolderObservation::Unknown(HolderUnknown::InvalidName);
    }
    #[cfg(target_os = "macos")]
    {
        observe_macos(dir, name).unwrap_or_else(HolderObservation::Unknown)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = dir;
        HolderObservation::Unknown(HolderUnknown::UnsupportedPlatform)
    }
}

/// Observe a session that goes by several names. A serve claims the name it
/// resolved when it started, so one started before an alias still holds the old
/// name's lock while the new name's lock sits free: Held on any name is Held, and
/// Free needs every name that can hold a lock to be free.
///
/// A name with no lock file, or one no serve could take, says nothing either way.
/// Any other unreadable name leaves the answer Unknown, since that name may be
/// the held one.
pub fn observe_session_holder(dir: &Path, names: &[String]) -> HolderObservation {
    let mut free = false;
    let mut unreadable = None;
    for name in names {
        match observe_board_holder(dir, name) {
            HolderObservation::Held => return HolderObservation::Held,
            HolderObservation::Free => free = true,
            HolderObservation::Unknown(HolderUnknown::Missing | HolderUnknown::InvalidName) => {}
            HolderObservation::Unknown(why) => unreadable = Some(why),
        }
    }
    match unreadable {
        Some(why) => HolderObservation::Unknown(why),
        None if free => HolderObservation::Free,
        None => HolderObservation::Unknown(HolderUnknown::Missing),
    }
}

#[cfg(target_os = "macos")]
fn observe_macos(dir: &Path, name: &str) -> Result<HolderObservation, HolderUnknown> {
    use std::ffi::CString;
    use std::fs::{File, Metadata, OpenOptions};
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    fn io(operation: &'static str, error: std::io::Error) -> HolderUnknown {
        if error.kind() == std::io::ErrorKind::NotFound {
            HolderUnknown::Missing
        } else {
            HolderUnknown::Io {
                operation,
                code: error.raw_os_error(),
            }
        }
    }
    fn same(left: &Metadata, right: &Metadata) -> bool {
        left.dev() == right.dev() && left.ino() == right.ino()
    }

    // An anchored directory descriptor prevents a replacement parent redirecting openat.
    let parent = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir)
        .map_err(|e| io("open directory", e))?;
    let parent_identity = parent.metadata().map_err(|e| io("stat directory", e))?;
    let leaf = CString::new(format!("{name}.lock")).map_err(|_| HolderUnknown::InvalidName)?;
    // SAFETY: parent is live, leaf is NUL-terminated, and no creation flag is supplied.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            leaf.as_ptr(),
            libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
        )
    };
    if fd < 0 {
        return Err(io("open lock", std::io::Error::last_os_error()));
    }
    // SAFETY: successful openat returned a new descriptor, owned here exactly once.
    let file = unsafe { File::from_raw_fd(fd) };
    let identity = file.metadata().map_err(|e| io("stat lock", e))?;
    if !identity.is_file() {
        return Err(HolderUnknown::NotRegular);
    }
    let check_identity = || -> Result<(), HolderUnknown> {
        let current_parent =
            std::fs::symlink_metadata(dir).map_err(|e| io("check directory", e))?;
        if !current_parent.is_dir() || !same(&parent_identity, &current_parent) {
            return Err(HolderUnknown::IdentityChanged);
        }
        // SAFETY: zero is a valid initial stat buffer; both pointers remain live.
        let mut current: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: fstatat only fills current and does not follow a substituted symlink.
        if unsafe {
            libc::fstatat(
                parent.as_raw_fd(),
                leaf.as_ptr(),
                &mut current,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } != 0
        {
            return Err(io("check lock", std::io::Error::last_os_error()));
        }
        if current.st_dev as u64 != identity.dev()
            || current.st_ino != identity.ino()
            || current.st_mode & libc::S_IFMT != libc::S_IFREG
            || current.st_nlink == 0
        {
            return Err(HolderUnknown::IdentityChanged);
        }
        Ok(())
    };
    check_identity()?;
    // SAFETY: flock is a plain C record; all query fields are explicitly set below.
    let mut query: libc::flock = unsafe { std::mem::zeroed() };
    query.l_type = libc::F_WRLCK as _;
    query.l_whence = libc::SEEK_SET as _;
    query.l_start = 0;
    query.l_len = 0;
    // SAFETY: F_GETLK reads lock state into a live record; it cannot take or unlock a lock.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &mut query) } == -1 {
        return Err(io("query lock", std::io::Error::last_os_error()));
    }
    check_identity()?;
    Ok(if query.l_type == libc::F_UNLCK as libc::c_short {
        HolderObservation::Free
    } else {
        HolderObservation::Held
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_names_never_touch_the_directory() {
        let root = tempfile::tempdir().expect("owned root");
        let missing = root.path().join("not-created");
        for name in ["", "../orch", "a/b", "UPPER", "a\0b"] {
            assert_eq!(
                observe_board_holder(&missing, name),
                HolderObservation::Unknown(HolderUnknown::InvalidName)
            );
        }
        assert!(!missing.exists());
        assert_eq!(std::fs::read_dir(root.path()).expect("entries").count(), 0);
    }

    #[test]
    fn unknown_evidence_is_not_absence() {
        assert!(matches!(
            HolderObservation::Unknown(HolderUnknown::Missing).evidence(),
            crate::Observed::Unknown
        ));
        assert!(matches!(
            HolderObservation::Free.evidence(),
            crate::Observed::Known(crate::HolderStatus::Absent)
        ));
        assert!(matches!(
            HolderObservation::Held.evidence(),
            crate::Observed::Known(crate::HolderStatus::Present)
        ));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn other_platforms_are_explicitly_unknown() {
        let root = tempfile::tempdir().expect("owned root");
        assert_eq!(
            observe_board_holder(root.path(), "orch"),
            HolderObservation::Unknown(HolderUnknown::UnsupportedPlatform)
        );
        assert_eq!(
            observe_session_holder(root.path(), &["orch".to_owned()]),
            HolderObservation::Unknown(HolderUnknown::UnsupportedPlatform)
        );
        assert_eq!(std::fs::read_dir(root.path()).expect("entries").count(), 0);
    }

    #[test]
    fn a_session_with_no_name_to_read_is_unknown() {
        let root = tempfile::tempdir().expect("owned root");
        assert!(matches!(
            observe_session_holder(root.path(), &[]),
            HolderObservation::Unknown(_)
        ));
        assert!(matches!(
            observe_session_holder(root.path(), &["UPPER".to_owned()]),
            HolderObservation::Unknown(_)
        ));
    }

    #[cfg(target_os = "macos")]
    mod macos {
        use super::*;
        use std::fs::{File, OpenOptions, TryLockError};
        use std::io::{BufRead, BufReader, Write};
        use std::process::{Child, ChildStdin, Command, Stdio};
        use std::time::Duration;

        fn contender(dir: &Path) -> File {
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(dir.join("orch.lock"))
                .expect("independent open")
        }

        fn unchanged(dir: &Path, expected: HolderObservation) {
            let path = dir.join("orch.lock");
            let bytes = std::fs::read(&path).expect("before bytes");
            let entries = std::fs::read_dir(dir)
                .expect("before entries")
                .map(|e| e.expect("entry").file_name())
                .collect::<Vec<_>>();
            use std::os::unix::fs::MetadataExt;
            let before = std::fs::metadata(&path).expect("before metadata");
            for _ in 0..3 {
                assert_eq!(observe_board_holder(dir, "orch"), expected);
            }
            let after = std::fs::metadata(&path).expect("after metadata");
            assert_eq!(
                (
                    before.dev(),
                    before.ino(),
                    before.len(),
                    before.mtime(),
                    before.mtime_nsec()
                ),
                (
                    after.dev(),
                    after.ino(),
                    after.len(),
                    after.mtime(),
                    after.mtime_nsec()
                )
            );
            assert_eq!(std::fs::read(&path).expect("after bytes"), bytes);
            assert_eq!(
                std::fs::read_dir(dir)
                    .expect("after entries")
                    .map(|e| e.expect("entry").file_name())
                    .collect::<Vec<_>>(),
                entries
            );
        }

        /// Held on any name is held, whichever name it is; free needs them all.
        /// A name with no lock file gives way to one that has a lock.
        #[test]
        fn a_session_is_held_on_any_of_its_names() {
            let dir = tempfile::tempdir().expect("owned root");
            let names = ["b-new".to_owned(), "b-old".to_owned()];
            assert_eq!(
                observe_session_holder(dir.path(), &names),
                HolderObservation::Unknown(HolderUnknown::Missing),
                "neither was ever claimed"
            );
            std::fs::write(dir.path().join("b-new.lock"), b"").expect("fixture");
            assert_eq!(
                observe_session_holder(dir.path(), &names),
                HolderObservation::Free,
                "the old name never held a lock"
            );
            let old = hylla_settings::claim_board_name(dir.path(), "b-old").expect("old name");
            assert_eq!(
                observe_session_holder(dir.path(), &names),
                HolderObservation::Held,
                "the new name's free lock says nothing of the old name's session"
            );
            drop(old);
            assert_eq!(
                observe_session_holder(dir.path(), &names),
                HolderObservation::Free
            );
            let new = hylla_settings::claim_board_name(dir.path(), "b-new").expect("new name");
            assert_eq!(
                observe_session_holder(dir.path(), &names),
                HolderObservation::Held
            );
            drop(new);
        }

        /// A claim, however brief, refuses a serve starting at that moment and
        /// leaves no trace in the file, so only a contender racing the reads can
        /// see one. The contender here is refused only by a lock some reader took.
        #[test]
        fn a_contender_is_never_refused_while_a_name_is_observed() {
            use std::sync::Arc;
            use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
            const READS: u64 = 5_000;
            let dir = tempfile::tempdir().expect("owned root");
            std::fs::write(dir.path().join("orch.lock"), b"").expect("fixture");
            let path = dir.path().to_owned();
            let done = Arc::new(AtomicBool::new(false));
            let reads = Arc::new(AtomicU64::new(0));
            let observer = std::thread::spawn({
                let done = Arc::clone(&done);
                let reads = Arc::clone(&reads);
                move || {
                    while !done.load(Ordering::Relaxed) {
                        assert!(!matches!(
                            observe_board_holder(&path, "orch"),
                            HolderObservation::Unknown(_)
                        ));
                        reads.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
            let mut refused = 0_u32;
            while reads.load(Ordering::Relaxed) < READS && !observer.is_finished() {
                match contender(dir.path()).try_lock() {
                    Ok(()) => {}
                    Err(TryLockError::WouldBlock) => refused += 1,
                    Err(other) => panic!("{other:?}"),
                }
            }
            done.store(true, Ordering::Relaxed);
            observer.join().expect("observer");
            assert!(reads.load(Ordering::Relaxed) >= READS, "the race ran");
            assert_eq!(refused, 0, "an observation took the lock");
        }

        #[test]
        fn free_and_stale_json_are_free_without_taking_a_lock() {
            let dir = tempfile::tempdir().expect("owned root");
            for bytes in [
                b"".as_slice(),
                b"malformed",
                br#"{"pid":1,"started_at":"old","cwd":"fixture"}"#,
            ] {
                std::fs::write(dir.path().join("orch.lock"), bytes).expect("fixture");
                unchanged(dir.path(), HolderObservation::Free);
                contender(dir.path())
                    .try_lock()
                    .expect("observer did not claim");
            }
        }

        #[test]
        fn same_process_production_holder_survives_independent_observation() {
            let dir = tempfile::tempdir().expect("owned root");
            let holder =
                hylla_settings::claim_board_name(dir.path(), "orch").expect("production holder");
            for bytes in [b"".as_slice(), b"malformed"] {
                std::fs::write(dir.path().join("orch.lock"), bytes)
                    .expect("untrusted fixture bytes");
                unchanged(dir.path(), HolderObservation::Held);
                assert!(matches!(
                    contender(dir.path()).try_lock(),
                    Err(TryLockError::WouldBlock)
                ));
            }
            drop(holder);
            unchanged(dir.path(), HolderObservation::Free);
            contender(dir.path())
                .try_lock()
                .expect("released by owner only");
        }

        #[test]
        fn missing_paths_are_unknown_and_not_created() {
            let dir = tempfile::tempdir().expect("owned root");
            assert_eq!(
                observe_board_holder(dir.path(), "orch"),
                HolderObservation::Unknown(HolderUnknown::Missing)
            );
            let missing = dir.path().join("missing");
            assert_eq!(
                observe_board_holder(&missing, "orch"),
                HolderObservation::Unknown(HolderUnknown::Missing)
            );
            assert_eq!(std::fs::read_dir(dir.path()).expect("entries").count(), 0);
        }

        #[test]
        fn symlinks_and_nonregular_files_are_unknown() {
            let dir = tempfile::tempdir().expect("owned root");
            let target = dir.path().join("target");
            std::fs::write(&target, b"fixture").expect("target");
            std::os::unix::fs::symlink(&target, dir.path().join("orch.lock")).expect("symlink");
            assert!(matches!(
                observe_board_holder(dir.path(), "orch"),
                HolderObservation::Unknown(_)
            ));
            assert_eq!(std::fs::read(target).expect("target bytes"), b"fixture");
            let other = tempfile::tempdir().expect("owned root");
            std::fs::create_dir(other.path().join("orch.lock")).expect("directory fixture");
            assert_eq!(
                observe_board_holder(other.path(), "orch"),
                HolderObservation::Unknown(HolderUnknown::NotRegular)
            );
        }

        struct OwnedChild(Child);
        impl Drop for OwnedChild {
            fn drop(&mut self) {
                if self.0.try_wait().expect("child status").is_none() {
                    self.0.kill().expect("stop owned child");
                }
                self.0.wait().expect("reap owned child");
            }
        }

        #[test]
        fn child_production_holder_is_held_until_release_or_exit() {
            for mode in ["release", "exit"] {
                let dir = tempfile::tempdir().expect("owned root");
                let mut child = OwnedChild(
                    Command::new(std::env::current_exe().expect("test executable"))
                        .args([
                            "--ignored",
                            "--exact",
                            "queue_holder::tests::macos::child_holder",
                            "--nocapture",
                        ])
                        .stdin(Stdio::piped())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::inherit())
                        .spawn()
                        .expect("owned child"),
                );
                let mut input: ChildStdin = child.0.stdin.take().expect("stdin");
                writeln!(input, "{}", dir.path().display()).expect("fixture path");
                input.flush().expect("flush path");
                let output = child.0.stdout.take().expect("stdout");
                let (send, receive) = std::sync::mpsc::channel();
                let reader = std::thread::spawn(move || {
                    for line in BufReader::new(output).lines() {
                        let line = line.expect("child output");
                        for marker in ["HOLDER_READY", "HOLDER_RELEASED"] {
                            if line.ends_with(marker) && send.send(marker.to_owned()).is_err() {
                                return;
                            }
                        }
                    }
                });
                assert_eq!(
                    receive
                        .recv_timeout(Duration::from_secs(10))
                        .expect("holder readiness"),
                    "HOLDER_READY"
                );
                unchanged(dir.path(), HolderObservation::Held);
                assert!(matches!(
                    contender(dir.path()).try_lock(),
                    Err(TryLockError::WouldBlock)
                ));
                writeln!(input, "{mode}").expect("release instruction");
                input.flush().expect("flush release instruction");
                if mode == "release" {
                    assert_eq!(
                        receive
                            .recv_timeout(Duration::from_secs(10))
                            .expect("release acknowledgement"),
                        "HOLDER_RELEASED"
                    );
                    assert!(child.0.try_wait().expect("released child status").is_none());
                    unchanged(dir.path(), HolderObservation::Free);
                    let contender = contender(dir.path());
                    contender
                        .try_lock()
                        .expect("released while producer remains alive");
                    drop(contender);
                    writeln!(input, "finish").expect("finish released child");
                }
                drop(input);
                let deadline = std::time::Instant::now() + Duration::from_secs(10);
                loop {
                    if let Some(status) = child.0.try_wait().expect("child status") {
                        assert!(status.success());
                        break;
                    }
                    assert!(std::time::Instant::now() < deadline, "child exit deadline");
                    std::thread::sleep(Duration::from_millis(10));
                }
                reader.join().expect("output reader");
                unchanged(dir.path(), HolderObservation::Free);
                contender(dir.path())
                    .try_lock()
                    .expect("child no longer holds lock");
            }
        }

        #[test]
        #[ignore = "subprocess fixture; parent supplies an owned directory over stdin"]
        fn child_holder() {
            let stdin = std::io::stdin();
            let mut lines = stdin.lock().lines();
            let dir = lines.next().expect("directory line").expect("directory");
            let holder = hylla_settings::claim_board_name(Path::new(&dir), "orch")
                .expect("production claim");
            println!("HOLDER_READY");
            std::io::stdout().flush().expect("ready flush");
            let mode = lines.next().expect("mode line").expect("mode");
            if mode == "exit" {
                std::process::exit(0);
            }
            assert_eq!(mode, "release");
            drop(holder);
            println!("HOLDER_RELEASED");
            std::io::stdout().flush().expect("released flush");
            assert_eq!(
                lines.next().expect("finish line").expect("finish"),
                "finish"
            );
        }
    }
}
