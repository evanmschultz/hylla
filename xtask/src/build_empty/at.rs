//! Removal through open handles, on macOS: the volume root and the build folder are opened
//! without following a link, checked against the identities judged, and every removal is made
//! relative to those handles with `openat`, `fstatat` and `unlinkat`. A folder swapped for a
//! symlink after the handle was opened is never followed: the removals stay in the folder judged.

use std::ffi::{CStr, CString, OsStr};
use std::fs::{self, OpenOptions};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Component, Path, PathBuf};

use super::{Id, Locks, Reopen, Target, on_volume};
use crate::object_prune::{LOCK_FILES, LockHeld};

/// How every folder is opened: for reading, a folder only, never through a final link.
const DIR_FLAGS: libc::c_int =
    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

/// How a lock file is opened: for reading and writing, made when missing, never through a link.
const LOCK_FLAGS: libc::c_int = libc::O_RDWR | libc::O_CREAT | libc::O_NOFOLLOW | libc::O_CLOEXEC;

/// The mode a lock file is made with, before the umask, as std's `OpenOptions` makes one.
const LOCK_MODE: libc::c_uint = 0o666;

/// Open handles on a target's volume root, its build folder and, when the target is a folder
/// inside the build folder, on that folder.
pub(super) struct Handle {
    root: OwnedFd,
    build_name: CString,
    build_id: Id,
    build: OwnedFd,
    inner: Option<OwnedFd>,
    /// The device every folder opened and every entry removed must be on: the build folder's.
    volume: u64,
}

impl Handle {
    /// Opens `target`'s build folder from its volume root, and the folder inside it the target
    /// names, each without following a link; refuses with [`Reopen::Changed`] when either is not
    /// the entry judged, and with [`Reopen::OtherVolume`] when either is on another volume than
    /// the volume root (a volume mounted there).
    pub(super) fn open(target: &Target) -> Result<Self, Reopen> {
        Self::open_on(target, None, target.ids.0.0)
    }

    /// [`Self::open`], with the devices it checks given: `root_dev` is the device the build folder
    /// must share (the volume root's own when `None`), and `volume` the device the folder named
    /// and every folder opened or entry removed later must be on. A device given that is not the
    /// real one stands in for a volume mounted there.
    fn open_on(target: &Target, root_dev: Option<u64>, volume: u64) -> Result<Self, Reopen> {
        let (Some(root), Some(name)) = (target.build.parent(), target.build.file_name()) else {
            return Err(Reopen::Failed(io::Error::other(
                "the build folder has no volume root above it",
            )));
        };
        let root: OwnedFd = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(root)
            .map_err(Reopen::Failed)?
            .into();
        let build_name = c_name(name)?;
        let build = open_dir(root.as_raw_fd(), &build_name, "the build folder")?;
        same(&build, target.ids.0, "the build folder")?;
        let root_dev = match root_dev {
            Some(dev) => dev,
            None => fstat(&root)?.st_dev as u64,
        };
        on_volume(target.ids.0.0, root_dev, &target.build)?;
        let rel = target.path.strip_prefix(&target.build).map_err(|_| {
            Reopen::Failed(io::Error::other(
                "the folder named lies outside its build folder",
            ))
        })?;
        let inner = if rel.as_os_str().is_empty() {
            None
        } else {
            let inner = open_dir(
                build.as_raw_fd(),
                &c_name(rel.as_os_str())?,
                "the folder named",
            )?;
            same(&inner, target.ids.1, "the folder named")?;
            on_volume(target.ids.1.0, volume, &target.path)?;
            Some(inner)
        };
        Ok(Self {
            root,
            build_name,
            build_id: target.ids.0,
            build,
            inner,
            volume,
        })
    }

    /// Removes the whole build folder, when the target is the build folder itself: it is
    /// emptied, then removed from the volume root while that name still names it.
    pub(super) fn remove_whole(&self) -> Result<(), Reopen> {
        if self.inner.is_some() {
            return Err(Reopen::Failed(io::Error::other(
                "the target is a folder inside its build folder, never removed whole",
            )));
        }
        empty_at(self.build.as_raw_fd(), self.volume, Path::new(""))?;
        match stat_at(self.root.as_raw_fd(), &self.build_name) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(Reopen::Failed(e)),
            Ok(st) if id_of(&st) != self.build_id => {
                return Err(Reopen::Changed(
                    "the build folder's name names another entry now".into(),
                ));
            }
            Ok(_) => {}
        }
        unlink_at(self.root.as_raw_fd(), &self.build_name, libc::AT_REMOVEDIR)
            .map_err(Reopen::Failed)
    }

    /// Removes `rel`, a path relative to the target, through the handles: a folder whole, a file
    /// or a symlink itself. An empty `rel` names no entry and fails: [`Self::remove_whole`]
    /// removes the build folder.
    pub(super) fn remove(&self, rel: &Path) -> Result<(), Reopen> {
        let names = self.names(rel)?;
        let Some((last, dirs)) = names.split_last() else {
            return Err(Reopen::Failed(io::Error::other(
                "an empty path names no entry to remove",
            )));
        };
        let held = self.open_dirs(dirs)?;
        let at = held.last().map_or(self.base(), |f| f.as_raw_fd());
        remove_at(at, last, self.volume, rel)
    }

    /// Takes cargo's locks in the folder `rel` inside the target (the target itself when empty):
    /// each lock file is opened, and made when missing, relative to the handles and never through
    /// a link. A lock another process holds is [`Locks::Held`]; a folder on another device than
    /// the build folder gets no lock file and fails.
    pub(super) fn hold_locks(&self, rel: &Path) -> Result<Vec<fs::File>, Locks> {
        let names = self.names(rel)?;
        let dirs = self.open_dirs(&names).map_err(|e| match e {
            Reopen::Failed(e) => match e.raw_os_error() {
                Some(libc::ELOOP | libc::ENOTDIR | libc::ENOENT) => Locks::Changed(format!(
                    "{} is no longer a folder there ({e})",
                    rel.display()
                )),
                _ => Locks::Failed(format!("could not open {}: {e}", rel.display())),
            },
            other => other.into(),
        })?;
        let dir = dirs.last().map_or(self.base(), |f| f.as_raw_fd());
        let mut held = Vec::new();
        for name in LOCK_FILES {
            let path = || rel.join(name);
            let file = open_lock_at(dir, &c_name(OsStr::new(name))?).map_err(|e| {
                if e.raw_os_error() == Some(libc::ELOOP) {
                    Locks::Failed(format!(
                        "{} is a symlink, never cargo's lock file; nothing in this folder is touched",
                        path().display()
                    ))
                } else {
                    Locks::Failed(format!("could not open {}: {e}", path().display()))
                }
            })?;
            match file.try_lock() {
                Ok(()) => held.push(file),
                Err(fs::TryLockError::WouldBlock) => {
                    return Err(Locks::Held(LockHeld(path()).to_string()));
                }
                Err(fs::TryLockError::Error(e)) => {
                    return Err(Locks::Failed(format!(
                        "could not lock {}: {e}",
                        path().display()
                    )));
                }
            }
        }
        Ok(held)
    }

    /// The folder the target's relative paths start in.
    fn base(&self) -> RawFd {
        self.inner.as_ref().unwrap_or(&self.build).as_raw_fd()
    }

    /// The parts of `rel` as C strings; anything but a plain name fails.
    fn names(&self, rel: &Path) -> Result<Vec<CString>, Reopen> {
        let mut names = Vec::new();
        for c in rel.components() {
            let Component::Normal(n) = c else {
                return Err(Reopen::Failed(io::Error::other(format!(
                    "{} is no plain path inside the folder",
                    rel.display()
                ))));
            };
            names.push(c_name(n)?);
        }
        Ok(names)
    }

    /// Opens each folder of `dirs` in turn, the first in [`Self::base`], each in the one before,
    /// never through a link. A folder on another device than the build folder is
    /// [`Reopen::OtherVolume`], naming its path inside the target, before anything is opened in it.
    fn open_dirs(&self, dirs: &[CString]) -> Result<Vec<OwnedFd>, Reopen> {
        let mut held: Vec<OwnedFd> = Vec::new();
        let mut path = PathBuf::new();
        for d in dirs {
            let at = held.last().map_or(self.base(), |f| f.as_raw_fd());
            let dir = open_at(at, d, DIR_FLAGS).map_err(Reopen::Failed)?;
            path.push(OsStr::from_bytes(d.to_bytes()));
            on_volume(fstat(&dir)?.st_dev as u64, self.volume, &path)?;
            held.push(dir);
        }
        Ok(held)
    }
}

/// `name` as a C string; a NUL in it fails.
fn c_name(name: &OsStr) -> Result<CString, Reopen> {
    CString::new(name.as_bytes()).map_err(|e| Reopen::Failed(io::Error::other(e)))
}

/// Opens the folder `name` in `at`; a link, a file or nothing there is [`Reopen::Changed`].
fn open_dir(at: RawFd, name: &CStr, what: &str) -> Result<OwnedFd, Reopen> {
    open_at(at, name, DIR_FLAGS).map_err(|e| match e.raw_os_error() {
        Some(libc::ELOOP | libc::ENOTDIR | libc::ENOENT) => {
            Reopen::Changed(format!("{what} is no longer a folder there ({e})"))
        }
        _ => Reopen::Failed(e),
    })
}

/// Fails with [`Reopen::Changed`] unless the open `fd` is the entry `id`.
fn same(fd: &OwnedFd, id: Id, what: &str) -> Result<(), Reopen> {
    if id_of(&fstat(fd)?) == id {
        Ok(())
    } else {
        Err(Reopen::Changed(format!("{what} is another entry now")))
    }
}

/// The status of the open `fd`.
fn fstat(fd: &OwnedFd) -> Result<libc::stat, Reopen> {
    let mut st = MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `fd` is open for the call and `st` has room for one `struct stat`.
    if unsafe { libc::fstat(fd.as_raw_fd(), st.as_mut_ptr()) } == -1 {
        return Err(Reopen::Failed(io::Error::last_os_error()));
    }
    // SAFETY: fstat returned 0, so it filled `st`.
    Ok(unsafe { st.assume_init() })
}

/// The device and inode in `st`, as std's `MetadataExt` gives them.
fn id_of(st: &libc::stat) -> Id {
    (st.st_dev as u64, st.st_ino)
}

/// Removes `name` in `at`: a folder with everything in it, a file or a link itself. A name gone
/// already is no error. An entry on another device than `volume`, the build folder's, is
/// [`Reopen::OtherVolume`] naming `rel`, its path inside the target: nothing in it is removed.
fn remove_at(at: RawFd, name: &CStr, volume: u64, rel: &Path) -> Result<(), Reopen> {
    let st = match stat_at(at, name) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        other => other.map_err(Reopen::Failed)?,
    };
    on_volume(st.st_dev as u64, volume, rel)?;
    if st.st_mode & libc::S_IFMT == libc::S_IFDIR {
        let sub = open_at(at, name, DIR_FLAGS).map_err(Reopen::Failed)?;
        empty_at(sub.as_raw_fd(), volume, rel)?;
        drop(sub);
        unlink_at(at, name, libc::AT_REMOVEDIR).map_err(Reopen::Failed)
    } else {
        unlink_at(at, name, 0).map_err(Reopen::Failed)
    }
}

/// Removes everything in the open folder `dir`, whose path inside the target is `rel`.
fn empty_at(dir: RawFd, volume: u64, rel: &Path) -> Result<(), Reopen> {
    for name in list_at(dir).map_err(Reopen::Failed)? {
        let path = rel.join(OsStr::from_bytes(name.to_bytes()));
        remove_at(dir, &name, volume, &path)?;
    }
    Ok(())
}

/// The names in the open folder `dir`, `.` and `..` left out, read through fdopendir(3) on a
/// duplicate rewound to the start.
fn list_at(dir: RawFd) -> io::Result<Vec<CString>> {
    // SAFETY: `dir` is open for the call; F_DUPFD_CLOEXEC makes a new descriptor.
    let fd = unsafe { libc::fcntl(dir, libc::F_DUPFD_CLOEXEC, 0) };
    if fd == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` is an open descriptor that nothing else owns; fdopendir takes it over.
    let stream = unsafe { libc::fdopendir(fd) };
    if stream.is_null() {
        let e = io::Error::last_os_error();
        // SAFETY: fdopendir failed, so `fd` is still owned here and closed once.
        unsafe { libc::close(fd) };
        return Err(e);
    }
    let stream = Stream(stream);
    // SAFETY: `stream.0` is an open stream. The duplicate shares the read position, so it
    // starts again at the first entry.
    unsafe { libc::rewinddir(stream.0) };
    let mut names = Vec::new();
    loop {
        // readdir gives null both at the end and on an error; only errno tells them apart.
        // SAFETY: __error gives this thread's errno location.
        unsafe { *libc::__error() = 0 };
        // SAFETY: `stream.0` stays an open stream until `stream` drops.
        let entry = unsafe { libc::readdir(stream.0) };
        if entry.is_null() {
            let e = io::Error::last_os_error();
            return match e.raw_os_error() {
                Some(0) => Ok(names),
                _ => Err(e),
            };
        }
        // SAFETY: readdir returned an entry whose `d_name` is NUL-terminated and stays valid
        // until the next readdir on this stream; it is copied before that.
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
        if name.to_bytes() != b"." && name.to_bytes() != b".." {
            names.push(name.to_owned());
        }
    }
}

/// A directory stream fdopendir(3) opened, closed when it drops.
struct Stream(*mut libc::DIR);

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: the stream is open and is closed only here, once; closedir closes its
        // descriptor too.
        unsafe { libc::closedir(self.0) };
    }
}

/// The status of `name` in the folder `at`, not following a link.
fn stat_at(at: RawFd, name: &CStr) -> io::Result<libc::stat> {
    let mut st = MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `name` is NUL-terminated, `st` has room for one `struct stat`, and `at` stays
    // open for the call.
    let rc = unsafe {
        libc::fstatat(
            at,
            name.as_ptr(),
            st.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if rc == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fstatat returned 0, so it filled `st`.
    Ok(unsafe { st.assume_init() })
}

/// Opens the lock file `name` in the folder `at` for reading and writing, making it when
/// missing and never through a link, as a file.
fn open_lock_at(at: RawFd, name: &CStr) -> io::Result<fs::File> {
    // SAFETY: `name` is NUL-terminated and `at` stays open for the call. O_CREAT is given, so
    // openat reads the mode argument passed.
    let fd = unsafe { libc::openat(at, name.as_ptr(), LOCK_FLAGS, LOCK_MODE) };
    if fd == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openat returned a new descriptor that nothing else owns.
    Ok(fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) }))
}

/// Opens `name` in the folder `at` with `flags`, as an owned descriptor.
fn open_at(at: RawFd, name: &CStr, flags: libc::c_int) -> io::Result<OwnedFd> {
    // SAFETY: `name` is NUL-terminated and `at` stays open for the call. No flag creates a file,
    // so openat reads no mode argument.
    let fd = unsafe { libc::openat(at, name.as_ptr(), flags) };
    if fd == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openat returned a new descriptor that nothing else owns.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Removes `name` in the folder `at`: an empty folder with `AT_REMOVEDIR`, else the entry
/// itself. A name gone already is no error.
fn unlink_at(at: RawFd, name: &CStr, flags: libc::c_int) -> io::Result<()> {
    // SAFETY: `name` is NUL-terminated and `at` stays open for the call.
    if unsafe { libc::unlinkat(at, name.as_ptr(), flags) } == -1 {
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::NotFound {
            return Err(e);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::MetadataExt as _;

    use super::*;
    use crate::build_empty::Action;

    fn id(p: &Path) -> Id {
        let m = fs::symlink_metadata(p).unwrap();
        (m.dev(), m.ino())
    }

    /// Moves `folder` aside to `moved` and puts a symlink to `outside` in its place.
    fn swap(folder: &Path, moved: &Path, outside: &Path) {
        fs::rename(folder, moved).unwrap();
        std::os::unix::fs::symlink(outside, folder).unwrap();
    }

    /// A handle opened on a build folder keeps removing inside that folder after its name is
    /// swapped for a symlink to an outside folder: the outside file survives.
    #[test]
    fn removals_through_the_handle_never_follow_a_swapped_name() {
        let tmp = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(tmp.path()).unwrap();
        let outside = base.join("outside");
        fs::create_dir_all(outside.join("debug/deps")).unwrap();
        fs::write(outside.join("debug/deps/x"), "keep me").unwrap();
        let keep = || {
            assert_eq!(
                fs::read_to_string(outside.join("debug/deps/x")).unwrap(),
                "keep me"
            );
        };

        // A stray removed whole: the moved original is emptied, the link is left alone.
        let build = base.join("vol/hylla-build-wt-r");
        fs::create_dir_all(build.join("debug/deps")).unwrap();
        fs::write(build.join("debug/deps/x"), "x").unwrap();
        let target = Target {
            ids: (id(&build), id(&build)),
            build: build.clone(),
            path: build.clone(),
            action: Action::Remove,
        };
        let handle = Handle::open(&target).unwrap();
        let moved = base.join("moved-r");
        swap(&build, &moved, &outside);
        let got = handle.remove_whole();
        assert!(matches!(got, Err(Reopen::Changed(_))), "{got:?}");
        keep();
        assert!(!moved.join("debug").exists());
        assert!(build.symlink_metadata().unwrap().file_type().is_symlink());

        // A folder inside a lane emptied: the entry goes from the moved original.
        let lane = base.join("vol/hylla-build-wt-s");
        let debug = lane.join("debug");
        fs::create_dir_all(debug.join("deps")).unwrap();
        fs::write(debug.join("deps/y"), "y").unwrap();
        let target = Target {
            ids: (id(&lane), id(&debug)),
            build: lane.clone(),
            path: debug,
            action: Action::Empty { whole: false },
        };
        let handle = Handle::open(&target).unwrap();
        let moved = base.join("moved-s");
        swap(&lane, &moved, &outside);
        handle.remove(Path::new("deps")).unwrap();
        keep();
        assert!(!moved.join("debug/deps").exists());
        assert!(moved.join("debug").is_dir());
    }

    /// A whole tree on one device goes, and an entry on another device stops the removal before
    /// anything in it goes: the device given stands in for a volume mounted there. An empty
    /// relative path names nothing.
    #[test]
    fn removal_stays_on_the_build_folders_volume() {
        let tmp = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(tmp.path()).unwrap();
        let build = base.join("vol/hylla-build-wt-v");
        fs::create_dir_all(build.join("debug/deps/a/b")).unwrap();
        fs::write(build.join("debug/deps/a/b/x"), "x").unwrap();
        fs::write(build.join("debug/y"), "y").unwrap();
        let target = Target {
            ids: (id(&build), id(&build)),
            build: build.clone(),
            path: build.clone(),
            action: Action::Remove,
        };
        let handle = Handle::open(&target).unwrap();
        let got = handle.remove(Path::new(""));
        assert!(matches!(got, Err(Reopen::Failed(_))), "{got:?}");
        assert!(build.join("debug/y").is_file());

        let dir = open_at(handle.base(), c"debug", DIR_FLAGS).unwrap();
        let other = target.ids.0.0.wrapping_add(1);
        let got = empty_at(dir.as_raw_fd(), other, Path::new("debug"));
        assert!(
            matches!(&got, Err(Reopen::OtherVolume(p)) if p.starts_with("debug")),
            "{got:?}"
        );
        assert!(build.join("debug/deps/a/b/x").is_file());
        assert!(build.join("debug/y").is_file());
        drop(dir);

        handle.remove(Path::new("debug")).unwrap();
        assert!(!build.join("debug").exists());
        fs::create_dir_all(build.join("release/deps")).unwrap();
        handle.remove_whole().unwrap();
        assert!(!build.exists());
    }

    /// Cargo's lock files are made in the folder the handle opened, never through its name once
    /// that name is swapped for a symlink to an outside folder.
    #[test]
    fn locks_are_made_through_the_handle_never_through_a_swapped_name() {
        let tmp = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(tmp.path()).unwrap();
        let outside = base.join("outside");
        fs::create_dir_all(outside.join("debug/deps")).unwrap();
        let lane = base.join("vol/hylla-build-wt-l");
        fs::create_dir_all(lane.join("debug/deps")).unwrap();
        let target = Target {
            ids: (id(&lane), id(&lane)),
            build: lane.clone(),
            path: lane.clone(),
            action: Action::Empty { whole: true },
        };
        let handle = Handle::open(&target).unwrap();
        let moved = base.join("moved-l");
        swap(&lane, &moved, &outside);
        let held = handle.hold_locks(Path::new("debug")).unwrap();
        assert_eq!(held.len(), LOCK_FILES.len());
        for name in LOCK_FILES {
            assert!(moved.join("debug").join(name).is_file(), "{name}");
            assert!(!outside.join("debug").join(name).exists(), "{name}");
        }
        let got = handle.hold_locks(Path::new("gone"));
        assert!(matches!(got, Err(Locks::Changed(_))), "{got:?}");
    }

    /// A name that is a link, or another folder, when the handle is opened is refused.
    #[test]
    fn a_swapped_name_refuses_the_open() {
        let tmp = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(tmp.path()).unwrap();
        let outside = base.join("outside");
        fs::create_dir_all(&outside).unwrap();
        type Change = fn(&Path, &Path, &Path);
        let cases: [(&str, Change); 2] = [
            ("a symlink to an outside folder", swap),
            ("another folder", |folder, moved, _| {
                fs::rename(folder, moved).unwrap();
                fs::create_dir(folder).unwrap();
            }),
        ];
        for (i, (case, change)) in cases.into_iter().enumerate() {
            let build = base.join(format!("vol/hylla-build-wt-{i}"));
            fs::create_dir_all(build.join("debug")).unwrap();
            let target = Target {
                ids: (id(&build), id(&build)),
                build: build.clone(),
                path: build.clone(),
                action: Action::Empty { whole: true },
            };
            change(&build, &base.join(format!("moved-{i}")), &outside);
            let got = Handle::open(&target);
            assert!(matches!(got, Err(Reopen::Changed(_))), "{case}");
        }
    }

    /// The build folder must be on its volume root's device, and the folder named on the build
    /// folder's: a device given that is not the real one stands in for a volume mounted there.
    #[test]
    fn open_refuses_a_folder_on_another_device() {
        let tmp = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(tmp.path()).unwrap();
        let build = base.join("vol/hylla-build-wt-d");
        let debug = build.join("debug");
        fs::create_dir_all(&debug).unwrap();
        let target = Target {
            ids: (id(&build), id(&debug)),
            build: build.clone(),
            path: debug.clone(),
            action: Action::Empty { whole: false },
        };
        let dev = target.ids.0.0;
        let other = dev.wrapping_add(1);
        // A case name, the volume root's device, the build folder's, and the path refused.
        let cases = [
            ("one device throughout", None, dev, None),
            (
                "the build folder on another device than its volume root",
                Some(other),
                dev,
                Some(&build),
            ),
            (
                "the folder named on another device than its build folder",
                None,
                other,
                Some(&debug),
            ),
        ];
        for (case, root_dev, volume, refused) in cases {
            match (refused, Handle::open_on(&target, root_dev, volume)) {
                (None, Ok(_)) => {}
                (Some(want), Err(Reopen::OtherVolume(at))) => assert_eq!(&at, want, "{case}"),
                (_, got) => panic!("{case}: {:?}", got.err()),
            }
        }
    }

    /// A folder on another device than the build folder, a profile folder that is a mount point,
    /// gets no lock file and nothing in it is removed.
    #[test]
    fn locks_and_removals_never_open_a_folder_on_another_device() {
        let tmp = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(tmp.path()).unwrap();
        let build = base.join("vol/hylla-build-wt-m");
        fs::create_dir_all(build.join("debug/deps")).unwrap();
        let target = Target {
            ids: (id(&build), id(&build)),
            build: build.clone(),
            path: build.clone(),
            action: Action::Empty { whole: true },
        };
        let handle = Handle::open_on(&target, None, target.ids.0.0.wrapping_add(1)).unwrap();
        let got = handle.hold_locks(Path::new("debug"));
        assert!(
            matches!(&got, Err(Locks::Failed(why)) if why == "debug is on another volume"),
            "{got:?}"
        );
        for name in LOCK_FILES {
            assert!(!build.join("debug").join(name).exists(), "{name}");
        }
        let got = handle.remove(Path::new("debug/deps"));
        assert!(
            matches!(&got, Err(Reopen::OtherVolume(p)) if p == Path::new("debug")),
            "{got:?}"
        );
        assert!(build.join("debug/deps").is_dir());
    }
}
