//! Removal through open handles, on macOS: the volume root and the build folder are opened
//! without following a link, checked against the identities judged, and every removal is made
//! relative to those handles with `openat`, `fstatat` and `unlinkat`. A folder swapped for a
//! symlink after the handle was opened is never followed: the removals stay in the folder judged.

use std::ffi::{CStr, CString, OsStr};
use std::fs::OpenOptions;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Component, Path};

use super::{Id, Reopen, Target};

/// How every folder is opened: for reading, a folder only, never through a final link.
const DIR_FLAGS: libc::c_int =
    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

/// Open handles on a target's volume root, its build folder and, when the target is a folder
/// inside the build folder, on that folder.
pub(super) struct Handle {
    root: OwnedFd,
    build_name: CString,
    build_id: Id,
    build: OwnedFd,
    inner: Option<OwnedFd>,
}

impl Handle {
    /// Opens `target`'s build folder from its volume root, and the folder inside it the target
    /// names, each without following a link; refuses with [`Reopen::Changed`] when either is not
    /// the entry judged.
    pub(super) fn open(target: &Target) -> Result<Self, Reopen> {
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
            Some(inner)
        };
        Ok(Self {
            root,
            build_name,
            build_id: target.ids.0,
            build,
            inner,
        })
    }

    /// Removes `rel`, a path relative to the target, through the handles: a folder whole, a file
    /// or a symlink itself. An empty `rel` is the whole build folder: it is emptied, then removed
    /// from the volume root while that name still names it.
    pub(super) fn remove(&self, rel: &Path) -> Result<(), Reopen> {
        if rel.as_os_str().is_empty() {
            empty_at(self.build.as_raw_fd()).map_err(Reopen::Failed)?;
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
            return unlink_at(self.root.as_raw_fd(), &self.build_name, libc::AT_REMOVEDIR)
                .map_err(Reopen::Failed);
        }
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
        let Some((last, dirs)) = names.split_last() else {
            return Ok(());
        };
        let base = self.inner.as_ref().unwrap_or(&self.build).as_raw_fd();
        let mut held: Vec<OwnedFd> = Vec::new();
        for d in dirs {
            let at = held.last().map_or(base, |f| f.as_raw_fd());
            held.push(open_at(at, d, DIR_FLAGS).map_err(Reopen::Failed)?);
        }
        let at = held.last().map_or(base, |f| f.as_raw_fd());
        remove_at(at, last).map_err(Reopen::Failed)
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
    let mut st = MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `fd` is open for the call and `st` has room for one `struct stat`.
    if unsafe { libc::fstat(fd.as_raw_fd(), st.as_mut_ptr()) } == -1 {
        return Err(Reopen::Failed(io::Error::last_os_error()));
    }
    // SAFETY: fstat returned 0, so it filled `st`.
    let st = unsafe { st.assume_init() };
    if id_of(&st) == id {
        Ok(())
    } else {
        Err(Reopen::Changed(format!("{what} is another entry now")))
    }
}

/// The device and inode in `st`, as std's `MetadataExt` gives them.
fn id_of(st: &libc::stat) -> Id {
    (st.st_dev as u64, st.st_ino)
}

/// Removes `name` in `at`: a folder with everything in it, a file or a link itself. A name gone
/// already is no error.
fn remove_at(at: RawFd, name: &CStr) -> io::Result<()> {
    let st = match stat_at(at, name) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        other => other?,
    };
    if st.st_mode & libc::S_IFMT == libc::S_IFDIR {
        let sub = open_at(at, name, DIR_FLAGS)?;
        empty_at(sub.as_raw_fd())?;
        drop(sub);
        unlink_at(at, name, libc::AT_REMOVEDIR)
    } else {
        unlink_at(at, name, 0)
    }
}

/// Removes everything in the open folder `dir`.
fn empty_at(dir: RawFd) -> io::Result<()> {
    for name in list_at(dir)? {
        remove_at(dir, &name)?;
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
        let got = handle.remove(Path::new(""));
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
}
