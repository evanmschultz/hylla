//! The production builder slots: the lock folders `heavy-run` takes, taken the same way.
//!
//! Each slot is one of [`LOCK_DIRS`] under the lock root, and holds [`HOLDER_FILE`] with one
//! line in heavy-run's format: the holder text the service gives (`<holder> run=r<N>`), this
//! process id and a fresh token. A take is heavy-run's own atomic folder creation and a release is
//! heavy-run's own release, so the queue and `heavy-run` exclude each other and
//! `heavy-run --status` names a queued run as the holder. A folder with no holder file or another
//! holder's line is busy: it is never taken and never removed.
//!
//! The lock root is the one the main checkout's `.hylla/heavy-run.toml` declares, read by
//! heavy-run's own parser, so both tools always name one place. The queue config refuses a
//! `lock_root` key, so that place has no second home.
//!
//! The build volume must be mounted: its folder lies on another device than its parent folder,
//! and the lock root lies on the same device as the volume. A plain folder left at the volume's
//! path while the volume is away would otherwise read the boot disk's free space and hold locks
//! that the mounted volume then hides.
//!
//! Admission is held while the gate's marker exists, while the volume is not mounted, while the
//! lock root cannot be written, while free space on it is below the config's floor, and while
//! every slot is taken. A take checks the marker, the mount, the root and the floor again just
//! before its first folder creation, since each can change between a hold check and the take, so
//! the floor holds at the take itself: exactly the floor admits. A check that cannot answer (a
//! missing or unreadable volume, lock root, marker or lock folder, or a failed device or
//! free-space read) holds admission too: doubt never admits a run. There is no load or CPU check.
//! A hold reason is shown to every session, so it is fixed words naming the check, never a path,
//! holder, line, measured value or system error; the operator's audit keeps those as the hold's
//! detail.
//!
//! A take's result comes from its own folder creation and writes, never from a listing of the
//! folders, which another tool may change at any moment. A folder that exists is busy and means
//! no free slot. A creation that failed otherwise made nothing, and a folder whose holder write
//! failed and whose cleanup removed it again leaves nothing: either way the run holds no claim
//! and waits, held with that error. A folder this take made whose holder file could not be put in place, and
//! whose cleanup failed too, may still stand, so it is a kept claim on that slot.

use std::ffi::CString;
use std::fs;
use std::io::{self, ErrorKind};
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::heavy_run::{self, HOLDER_FILE, LOCK_DIRS, LockOps, Release, TakeOutcome};

use super::config::Config;
use super::service::{Hold, Slots, TakeError};

/// Bytes in one GiB, as the floor and the free-space detail count them.
pub const GIB: u64 = 1 << 30;
/// The build volume's free-space floor, in GiB, below which no heavy run may start: the floor the
/// fixture config sets and its preflight checks. The service itself reads its config's floor.
pub const FLOOR_GIB: u64 = 25;

/// What the admission checks read from the volumes. A test gives its own, so it needs neither a
/// full disk nor a mounted volume.
#[derive(Debug, Clone, Copy)]
pub struct Probe {
    /// The bytes an unprivileged writer may still use on the volume that holds a path.
    pub free_bytes: fn(&Path) -> io::Result<u64>,
    /// The id of the device that holds a path.
    pub device: fn(&Path) -> io::Result<u64>,
}

impl Probe {
    /// statvfs for free space and the file's own device id.
    pub const SYSTEM: Self = Self {
        free_bytes: volume_free_bytes,
        device: device_of,
    };
}

/// The slots under one lock root, with the admission checks the queue config names.
#[derive(Debug, Clone)]
pub struct LockSlots {
    lock_root: PathBuf,
    disk: PathBuf,
    floor_gib: u64,
    gate_marker: PathBuf,
    probe: Probe,
    ops: LockOps,
}

/// Why a place fails its check: fixed words that follow its name, and the system error, if any.
type Why = (&'static str, Option<String>);

/// A check that could not answer or failed: what was checked, where, why, and the system error.
struct Doubt {
    what: &'static str,
    path: PathBuf,
    why: &'static str,
    error: Option<String>,
}

impl Doubt {
    fn new(what: &'static str, path: &Path, (why, error): Why) -> Self {
        Self {
            what,
            path: path.to_path_buf(),
            why,
            error,
        }
    }

    /// Fixed words for every session; the path and the error go to the operator's audit.
    fn hold(&self) -> Hold {
        Hold::with_detail(held(self.what, self.why), self.named())
    }

    /// The text a console reader sees, naming the path and the error.
    fn named(&self) -> String {
        let named = format!("{} {} {}", self.what, self.path.display(), self.why);
        match &self.error {
            Some(error) => format!("{named} ({error})"),
            None => named,
        }
    }
}

impl LockSlots {
    /// The slots for `config`, under the lock root the checkout at `main` declares in heavy-run's
    /// file. The error is heavy-run's own refusal, naming the file and what is wrong.
    pub fn for_checkout(config: &Config, main: &Path) -> Result<Self, String> {
        let lock_root = heavy_run::lock_root_in(&main.join(heavy_run::ROOT_FILE))?;
        Ok(Self::new(config, lock_root))
    }

    /// The slots for `config` under `lock_root`, reading the volumes with [`Probe::SYSTEM`].
    pub fn new(config: &Config, lock_root: PathBuf) -> Self {
        Self {
            lock_root,
            disk: config.disk.clone(),
            floor_gib: config.floor_gib,
            gate_marker: config.gate_marker.clone(),
            probe: Probe::SYSTEM,
            ops: LockOps::SYSTEM,
        }
    }

    /// Reads the volumes through `probe`, so a test needs no full disk and no mounted volume.
    pub fn with_probe(mut self, probe: Probe) -> Self {
        self.probe = probe;
        self
    }

    /// Takes locks through `ops`, so a test can make a creation, a write or a cleanup fail.
    pub fn with_lock_ops(mut self, ops: LockOps) -> Self {
        self.ops = ops;
        self
    }

    pub fn lock_root(&self) -> &Path {
        &self.lock_root
    }

    /// The slots' lock folders, in the order a take tries them.
    pub fn dirs(&self) -> Vec<PathBuf> {
        LOCK_DIRS
            .iter()
            .map(|name| self.lock_root.join(name))
            .collect()
    }

    /// `slot` is one of this root's lock folders; a lock anywhere else is not this queue's.
    fn own_slot(&self, slot: &Path) -> Result<(), String> {
        if self.dirs().iter().any(|dir| dir == slot) {
            return Ok(());
        }
        Err(format!(
            "{} is not one of the slots under the lock root {}",
            slot.display(),
            self.lock_root.display()
        ))
    }

    /// Why the gate's marker holds admission, if it does: it exists, or it cannot be read.
    fn gate_hold(&self) -> Option<Hold> {
        match fs::symlink_metadata(&self.gate_marker) {
            Ok(_) => Some(Hold::new("the gate's end-to-end run is on")),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => Some(failed_check("the gate's marker", UNREADABLE, &e)),
        }
    }

    /// Why free space on the volume holds admission, if it does: it is below the floor, or it
    /// cannot be read.
    fn floor_hold(&self) -> Option<Hold> {
        let floor = self.floor_gib.saturating_mul(GIB);
        match (self.probe.free_bytes)(&self.disk) {
            Ok(free) if free < floor => Some(below_floor(free)),
            Ok(_) => None,
            Err(e) => Some(failed_check(
                "free space on the build volume",
                UNREADABLE,
                &e,
            )),
        }
    }

    /// Why the lock root holds admission, if it does: this process may not make a folder in it.
    /// It asks the system and makes nothing, so a read-only volume or a root without write
    /// access is named here, not met as a failed take.
    fn root_hold(&self) -> Option<Hold> {
        writable(&self.lock_root)
            .err()
            .map(|e| failed_check("the lock root", "cannot be written", &e))
    }

    /// Why admission is held, if it is, before the slots are counted: the gate, the volume, the
    /// lock root and the floor, the floor last so a take reads it just before its first creation.
    pub(super) fn admission_hold(&self) -> Option<Hold> {
        if let Some(reason) = self.gate_hold() {
            return Some(reason);
        }
        if let Err(doubt) = self.volume_ready() {
            return Some(doubt.hold());
        }
        if let Some(reason) = self.root_hold() {
            return Some(reason);
        }
        self.floor_hold()
    }

    /// The volume is a mounted folder and the lock root is a folder on it.
    fn volume_ready(&self) -> Result<(), Doubt> {
        let volume = |why: Why| Doubt::new("the build volume", &self.disk, why);
        folder(&self.disk).map_err(volume)?;
        let device = (self.probe.device)(&self.disk).map_err(|e| volume(unreadable(&e)))?;
        let Some(parent) = self.disk.parent() else {
            return Err(volume((
                "has no parent folder, so its mount cannot be told",
                None,
            )));
        };
        let parent_device = (self.probe.device)(parent).map_err(|e| {
            volume((
                "cannot be told mounted: its parent folder cannot be read",
                Some(e.to_string()),
            ))
        })?;
        if device == parent_device {
            return Err(volume((
                "is not mounted: it lies on its parent folder's device",
                None,
            )));
        }
        let root = |why: Why| Doubt::new("the lock root", &self.lock_root, why);
        folder(&self.lock_root).map_err(root)?;
        let root_device = (self.probe.device)(&self.lock_root).map_err(|e| root(unreadable(&e)))?;
        if root_device != device {
            return Err(root(("is not on the build volume", None)));
        }
        Ok(())
    }
}

impl Slots for LockSlots {
    fn hold(&self) -> Option<Hold> {
        if let Some(reason) = self.admission_hold() {
            return Some(reason);
        }
        let mut taken = 0;
        for dir in self.dirs() {
            match fs::symlink_metadata(&dir) {
                Ok(_) => taken += 1,
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                // A denial on the root is named by the root check above; this names any other
                // failure to read a slot.
                Err(e) => return Some(failed_check("a slot's lock", UNREADABLE, &e)),
            }
        }
        if taken < LOCK_DIRS.len() {
            return None;
        }
        Some(Hold::new(format!("all {} slots busy", LOCK_DIRS.len())))
    }

    fn take(&self, holder: &str) -> Result<Option<(PathBuf, String)>, TakeError> {
        if !heavy_run::valid_name(holder) {
            return Err(TakeError::Refused(format!(
                "{holder:?} cannot name a lock's holder"
            )));
        }
        // The service reads the hold again and shows it, so a hold that set since its check
        // takes nothing here.
        if self.admission_hold().is_some() {
            return Ok(None);
        }
        take_from(&self.dirs(), holder, &self.ops)
    }

    fn release(&self, slot: &Path, line: &str) -> Result<(), String> {
        self.own_slot(slot)?;
        release_slot(slot, line)
    }

    fn holds(&self, slot: &Path, line: &str) -> Result<bool, String> {
        self.own_slot(slot)?;
        self.holds_slot(slot, line)
    }

    fn find_line(&self, owns: &dyn Fn(&str) -> bool) -> Result<Option<(PathBuf, String)>, String> {
        self.find_in(&self.dirs(), owns)
    }
}

impl LockSlots {
    /// The slot of `dirs` whose lock carries a line `owns` accepts, with that line, as
    /// [`Slots::find_line`] says. A lock that cannot be read does not stop the search of the
    /// others: a line found elsewhere is the answer. When no lock carries such a line and one could
    /// not be read, the answer is an error naming it, since that lock may be the one sought.
    pub(super) fn find_in(
        &self,
        dirs: &[PathBuf],
        owns: &dyn Fn(&str) -> bool,
    ) -> Result<Option<(PathBuf, String)>, String> {
        self.volume_ready().map_err(|doubt| doubt.named())?;
        let mut unknown = Vec::new();
        for slot in dirs {
            let holder = slot.join(HOLDER_FILE);
            match fs::read_to_string(&holder) {
                Ok(found) if owns(&found) => return Ok(Some((slot.clone(), found))),
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => match fs::symlink_metadata(slot) {
                    // A take cut off before its holder file may be the one sought.
                    Ok(_) => unknown.push(format!(
                        "the lock folder {} stands with no holder file, so whose it is cannot be \
                         told",
                        slot.display()
                    )),
                    Err(e) if e.kind() == ErrorKind::NotFound => {}
                    Err(e) => unknown.push(format!("cannot read {}: {e}", slot.display())),
                },
                Err(e) => unknown.push(format!("cannot read {}: {e}", holder.display())),
            }
        }
        if !unknown.is_empty() {
            return Err(format!(
                "no readable lock carries the line, and the search is not complete: {}",
                unknown.join("; ")
            ));
        }
        // A volume that went away during the reads also reads as no lock.
        self.volume_ready().map_err(|doubt| doubt.named())?;
        Ok(None)
    }

    /// Whether the lock at `slot` still carries exactly `line`, for a slot its caller has checked
    /// is its own.
    pub(super) fn holds_slot(&self, slot: &Path, line: &str) -> Result<bool, String> {
        self.volume_ready().map_err(|doubt| doubt.named())?;
        let holder = slot.join(HOLDER_FILE);
        match fs::read_to_string(&holder) {
            Ok(found) => Ok(found == line),
            Err(e) if e.kind() == ErrorKind::NotFound => match fs::symlink_metadata(slot) {
                // A release that removed the holder file but not the folder leaves it so, and
                // false would record free a slot whose folder still blocks every take.
                Ok(_) => Err(format!(
                    "the lock folder {} stands with no holder file; a release may have stopped \
                     half way",
                    slot.display()
                )),
                Err(e) if e.kind() == ErrorKind::NotFound => {
                    // A volume or lock root that went away between the reads also reads as not
                    // found, and false would let a reconcile record the lock free. No test
                    // reaches this race; the check before the read covers the steady case.
                    self.volume_ready().map_err(|doubt| doubt.named())?;
                    Ok(false)
                }
                Err(e) => Err(format!("cannot read {}: {e}", slot.display())),
            },
            Err(e) => Err(format!("cannot read {}: {e}", holder.display())),
        }
    }
}

/// Takes the first free slot of `dirs` for `holder`, as heavy-run takes one, and returns the slot
/// and the exact line written into its lock, or `None` when every slot is busy.
pub(super) fn take_from(
    dirs: &[PathBuf],
    holder: &str,
    ops: &LockOps,
) -> Result<Option<(PathBuf, String)>, TakeError> {
    match heavy_run::take_first(dirs, holder, ops) {
        TakeOutcome::Taken(lock) => {
            let line = lock.line().to_owned();
            // From here the service owns the claim, and frees it only by this line.
            Ok(Some((lock.keep(), line)))
        }
        TakeOutcome::Busy => Ok(None),
        TakeOutcome::FailedBeforeCreate(e) => Err(TakeError::Failed(format!(
            "a lock folder could not be made in the lock root ({e})"
        ))),
        TakeOutcome::Undone(why) => Err(TakeError::Failed(format!(
            "the lock's holder file could not be put in place, and the lock was removed \
             again: {why}"
        ))),
        TakeOutcome::Uncertain { slot, why } => Err(TakeError::Uncertain {
            slot: Some(slot),
            why,
        }),
    }
}

/// Frees `slot` only if its lock still carries `line`, as heavy-run releases one.
pub(super) fn release_slot(slot: &Path, line: &str) -> Result<(), String> {
    let slot_shown = slot.display();
    match heavy_run::release(slot, line) {
        Release::Released => Ok(()),
        Release::NotOurs(found) => Err(format!(
            "left {slot_shown} in place: its holder file reads {:?}, not the run's line",
            found.trim_end()
        )),
        Release::NoHolder => Err(format!(
            "left {slot_shown} alone: it has no holder file, so it does not carry the run's \
             line"
        )),
        Release::Failed(why) => Err(format!("could not release {slot_shown}: {why}")),
        // Only the wrapper's own release, which waits for its program's group, gives these.
        Release::StillRunning(_) | Release::Unread(_) => Err(format!(
            "could not release {slot_shown}: its lock is not a line of this queue's"
        )),
    }
}

/// This process may make a folder in `dir`: access(2) with write and search, which also names a
/// read-only volume.
fn writable(dir: &Path) -> io::Result<()> {
    let c_path = CString::new(dir.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(ErrorKind::InvalidInput, "the path holds a NUL byte"))?;
    // SAFETY: `c_path` is a NUL-terminated path; access(2) only reads it.
    if unsafe { libc::access(c_path.as_ptr(), libc::W_OK | libc::X_OK) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `path` is an existing folder; otherwise why not, as words that follow its name.
fn folder(path: &Path) -> Result<(), Why> {
    match fs::metadata(path) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(("is not a folder", None)),
        Err(e) if e.kind() == ErrorKind::NotFound => Err(("is missing", None)),
        Err(e) => Err(unreadable(&e)),
    }
}

/// The words for a check that could not read its place.
pub(super) const UNREADABLE: &str = "cannot be read";

/// Why a check that could not answer, or a missing place, holds admission: `what` and `why`,
/// never a path.
fn held(what: &str, why: &str) -> String {
    format!("{what} {why}, so nothing is admitted")
}

/// A hold for a check that failed with `e`: fixed words for every session, the system error for
/// the operator's audit.
pub(super) fn failed_check(what: &str, why: &str, e: &io::Error) -> Hold {
    Hold::with_detail(held(what, why), e.to_string())
}

fn unreadable(e: &io::Error) -> Why {
    (UNREADABLE, Some(e.to_string()))
}

/// Every session's list and wait lines show this fixed text: the measured free space would be a
/// bound on the floor, which is the service's setting, so only the operator's audit keeps it.
fn below_floor(free: u64) -> Hold {
    Hold::with_detail(
        "free space on the build volume is below the service's floor",
        format!("{} GiB free", free / GIB),
    )
}

/// The id of the device that holds `path`, following a symbolic link.
pub fn device_of(path: &Path) -> io::Result<u64> {
    fs::metadata(path).map(|meta| meta.dev())
}

/// The bytes an unprivileged writer may still use on the volume that holds `path`: statvfs's
/// available blocks times its fragment size, as `df` shows them.
pub fn volume_free_bytes(path: &Path) -> io::Result<u64> {
    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(ErrorKind::InvalidInput, "the path holds a NUL byte"))?;
    let mut stat = MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `c_path` is a NUL-terminated path and `stat` has room for one statvfs, which
    // statvfs(3) fills when it returns 0.
    if unsafe { libc::statvfs(c_path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: statvfs returned 0, so it filled `stat`.
    let stat = unsafe { stat.assume_init() };
    let free = u128::from(stat.f_bavail) * u128::from(stat.f_frsize);
    Ok(u64::try_from(free).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::heavy_queue::config::tests::GOOD;
    use crate::heavy_run::Outcome;

    /// An owned folder with a build volume, a lock root and the gate marker's place inside it.
    struct Place {
        _tmp: tempfile::TempDir,
        root: PathBuf,
        disk: PathBuf,
        locks: PathBuf,
        marker: PathBuf,
        config: Config,
    }

    fn place() -> Place {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let disk = root.join("disk");
        let locks = root.join("locks");
        fs::create_dir(&disk).unwrap();
        fs::create_dir(&locks).unwrap();
        let marker = root.join("gate-e2e-running");
        let mut config = Config::parse(GOOD).unwrap();
        config.disk = disk.clone();
        config.gate_marker = marker.clone();
        config.state_dir = root.join("state");
        assert_eq!(
            config.floor_gib, FLOOR_GIB,
            "the probes below count from this floor"
        );
        Place {
            _tmp: tmp,
            root,
            disk,
            locks,
            marker,
            config,
        }
    }

    fn plenty(_: &Path) -> io::Result<u64> {
        Ok(u64::MAX)
    }

    /// One byte short of the floor.
    fn scarce(_: &Path) -> io::Result<u64> {
        Ok(FLOOR_GIB * GIB - 1)
    }

    /// Exactly the floor, which admits.
    fn at_floor(_: &Path) -> io::Result<u64> {
        Ok(FLOOR_GIB * GIB)
    }

    fn unreadable(_: &Path) -> io::Result<u64> {
        Err(io::Error::other("statvfs failed"))
    }

    /// The owned volume and lock root read as one mounted device, every other folder as the
    /// boot disk's.
    fn mounted(path: &Path) -> io::Result<u64> {
        Ok(if path.ends_with("disk") || path.ends_with("locks") {
            2
        } else {
            1
        })
    }

    fn probe(free_bytes: fn(&Path) -> io::Result<u64>) -> Probe {
        Probe {
            free_bytes,
            device: mounted,
        }
    }

    fn slots(p: &Place) -> LockSlots {
        LockSlots::new(&p.config, p.locks.clone()).with_probe(probe(plenty))
    }

    /// Takes read access from `dir` until the guard drops, so the temporary folder can go.
    struct Unreadable(PathBuf);

    impl Unreadable {
        fn new(dir: &Path) -> Self {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o000)).unwrap();
            Self(dir.to_path_buf())
        }
    }

    impl Drop for Unreadable {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        }
    }

    /// A lock another session holds, made by hand.
    fn held_by(dir: &Path, line: &str) {
        fs::create_dir(dir).unwrap();
        fs::write(dir.join(HOLDER_FILE), line).unwrap();
    }

    fn holder_of(dir: &Path) -> String {
        fs::read_to_string(dir.join(HOLDER_FILE)).unwrap()
    }

    /// A hold reason, checked to name no path of the owned folder and no system error.
    fn hold_of(p: &Place, s: &LockSlots) -> Option<String> {
        let reason = s.hold().map(|hold| hold.reason);
        if let Some(reason) = &reason {
            assert!(
                !reason.contains(p.root.to_str().unwrap()),
                "the reason names a path: {reason}"
            );
            assert!(!reason.contains('('), "the reason holds an error: {reason}");
        }
        reason
    }

    #[test]
    fn a_take_writes_heavy_runs_line_and_a_release_by_that_line_frees_it() {
        let p = place();
        let s = slots(&p);
        let dirs = s.dirs();
        let (slot, line) = s.take("ada run=r1").unwrap().unwrap();
        assert_eq!(slot, dirs[0]);
        assert!(
            line.starts_with(&format!("ada run=r1 pid={} token=", std::process::id())),
            "{line:?}"
        );
        let token = line.trim_end().rsplit("token=").next().unwrap();
        assert_eq!(token.len(), 16, "{line:?}");
        assert!(token.bytes().all(|b| b.is_ascii_hexdigit()), "{line:?}");
        assert!(
            line.ends_with('\n') && line.lines().count() == 1,
            "{line:?}"
        );
        assert_eq!(holder_of(&slot), line, "the holder file is the exact line");
        assert_eq!(s.holds(&slot, &line), Ok(true));
        s.release(&slot, &line).unwrap();
        assert!(!slot.exists(), "the lock is gone");
        assert_eq!(s.holds(&slot, &line), Ok(false));
        assert!(!dirs[1].exists(), "the second slot was never made");
    }

    #[test]
    fn each_take_has_a_fresh_token() {
        let p = place();
        let s = slots(&p);
        let (slot, first) = s.take("ada run=r1").unwrap().unwrap();
        s.release(&slot, &first).unwrap();
        let (_, second) = s.take("ada run=r1").unwrap().unwrap();
        assert_ne!(first, second);
    }

    #[test]
    fn a_second_take_gets_the_other_slot_and_a_third_finds_none() {
        let p = place();
        let s = slots(&p);
        let dirs = s.dirs();
        let (a, a_line) = s.take("ada run=r1").unwrap().unwrap();
        assert_eq!(hold_of(&p, &s), None, "one slot is still free");
        let (b, b_line) = s.take("bo run=r2").unwrap().unwrap();
        assert_eq!((&a, &b), (&dirs[0], &dirs[1]));
        assert_eq!(hold_of(&p, &s).as_deref(), Some("all 2 slots busy"));
        assert_eq!(s.take("cy run=r3").unwrap(), None);
        assert_eq!(holder_of(&a), a_line);
        assert_eq!(holder_of(&b), b_line);
        assert_eq!(fs::read_dir(&p.locks).unwrap().count(), 2, "no third lock");
        s.release(&a, &a_line).unwrap();
        assert_eq!(hold_of(&p, &s), None);
        let (again, _) = s.take("cy run=r3").unwrap().unwrap();
        assert_eq!(again, dirs[0], "the freed first slot is taken first");
    }

    #[test]
    fn a_foreign_or_empty_lock_folder_is_busy_and_never_taken_or_removed() {
        let p = place();
        let s = slots(&p);
        let dirs = s.dirs();
        held_by(&dirs[0], "other pid=1 token=x\n");
        fs::create_dir(&dirs[1]).unwrap();
        assert_eq!(hold_of(&p, &s).as_deref(), Some("all 2 slots busy"));
        assert_eq!(s.take("ada run=r1").unwrap(), None);
        let err = s
            .release(&dirs[0], "ada run=r1 pid=7 token=00000000000000ff\n")
            .unwrap_err();
        assert!(err.contains("other pid=1 token=x"), "{err}");
        let err = s.release(&dirs[1], "other pid=1 token=x\n").unwrap_err();
        assert!(err.contains("no holder file"), "{err}");
        assert_eq!(holder_of(&dirs[0]), "other pid=1 token=x\n");
        assert_eq!(fs::read_dir(&dirs[0]).unwrap().count(), 1);
        assert!(dirs[1].is_dir(), "the empty lock folder stays");
        assert_eq!(fs::read_dir(&dirs[1]).unwrap().count(), 0);
        let err = s.holds(&dirs[1], "other pid=1 token=x\n").unwrap_err();
        assert!(err.contains("stands with no holder file"), "{err}");
    }

    /// The line a queue take writes for `holder`, made by hand.
    fn queue_line_of(holder: &str) -> String {
        format!("{holder} pid=7 token=00000000000000ff\n")
    }

    #[test]
    fn a_search_goes_past_a_lock_folder_with_no_holder_file_and_finds_the_line_beyond_it() {
        let p = place();
        let s = slots(&p);
        let dirs = s.dirs();
        fs::create_dir(&dirs[0]).unwrap();
        fs::write(
            dirs[0].join(heavy_run::HOLDER_TEMP),
            queue_line_of("ada run=r1"),
        )
        .unwrap();
        let line = queue_line_of("ada run=r1");
        held_by(&dirs[1], &line);
        let owns = |found: &str| heavy_run::is_holder_line_of(found, "ada run=r1");
        assert_eq!(
            s.find_line(&owns),
            Ok(Some((dirs[1].clone(), line.clone())))
        );
        assert!(dirs[0].is_dir(), "the holder-less folder stays");
        assert_eq!(holder_of(&dirs[1]), line, "a search frees nothing");
    }

    #[test]
    fn a_search_that_finds_no_line_past_a_holder_less_folder_says_it_is_not_complete() {
        let p = place();
        let s = slots(&p);
        let dirs = s.dirs();
        fs::create_dir(&dirs[0]).unwrap();
        fs::write(
            dirs[0].join(heavy_run::HOLDER_TEMP),
            queue_line_of("ada run=r1"),
        )
        .unwrap();
        let other = queue_line_of("bo run=r2");
        held_by(&dirs[1], &other);
        let owns = |found: &str| heavy_run::is_holder_line_of(found, "ada run=r1");
        let err = s.find_line(&owns).unwrap_err();
        assert!(err.contains("not complete"), "{err}");
        assert!(err.contains("stands with no holder file"), "{err}");
        assert!(err.contains(dirs[0].to_str().unwrap()), "{err}");
        assert!(dirs[0].is_dir(), "the holder-less folder stays");
        assert_eq!(
            fs::read_dir(&dirs[0]).unwrap().count(),
            1,
            "the temporary file stays"
        );
        assert_eq!(holder_of(&dirs[1]), other, "the other lock stays");
    }

    #[test]
    fn a_release_with_another_line_refuses_and_leaves_the_lock() {
        let p = place();
        let s = slots(&p);
        let (slot, line) = s.take("ada run=r1").unwrap().unwrap();
        for wrong in [
            "ada run=r1 pid=1 token=0000000000000000\n".to_string(),
            line.trim_end().to_string(),
            format!("{line}\n"),
        ] {
            let err = s.release(&slot, &wrong).unwrap_err();
            assert!(err.contains("not the run's line"), "{err}");
            assert_eq!(holder_of(&slot), line, "the lock is untouched");
        }
        s.release(&slot, &line).unwrap();
        assert!(!slot.exists());
    }

    #[test]
    fn a_lock_outside_the_root_is_never_read_or_released() {
        let p = place();
        let s = slots(&p);
        let elsewhere = p.root.join(LOCK_DIRS[0]);
        held_by(&elsewhere, "ada run=r1 pid=7 token=00000000000000ff\n");
        let line = holder_of(&elsewhere);
        assert!(s.holds(&elsewhere, &line).is_err());
        assert!(s.release(&elsewhere, &line).is_err());
        assert_eq!(holder_of(&elsewhere), line);
    }

    #[test]
    fn holds_matches_the_exact_line_and_errs_when_the_lock_root_is_gone() {
        let p = place();
        let s = slots(&p);
        let (slot, line) = s.take("ada run=r1").unwrap().unwrap();
        assert_eq!(s.holds(&slot, &line), Ok(true));
        assert_eq!(s.holds(&slot, line.trim_end()), Ok(false));
        assert_eq!(s.holds(&slot, "ada run=r1 pid=1 token=0\n"), Ok(false));
        let replacement = "replacement pid=2 token=y\n";
        fs::write(slot.join(HOLDER_FILE), replacement).unwrap();
        assert_eq!(s.holds(&slot, &line), Ok(false), "a replacement");
        fs::remove_file(slot.join(HOLDER_FILE)).unwrap();
        fs::remove_dir(&slot).unwrap();
        assert_eq!(s.holds(&slot, &line), Ok(false), "the line is gone");
        fs::remove_dir(&p.locks).unwrap();
        let err = s.holds(&slot, &line).unwrap_err();
        assert!(err.contains("lock root"), "{err}");
        assert!(err.contains("is missing"), "{err}");
        fs::write(&p.locks, "").unwrap();
        let err = s.holds(&slot, &line).unwrap_err();
        assert!(err.contains("not a folder"), "{err}");
    }

    #[test]
    fn hold_is_none_when_every_check_passes() {
        let p = place();
        assert_eq!(hold_of(&p, &slots(&p)), None);
        let s = slots(&p).with_probe(probe(at_floor));
        assert_eq!(hold_of(&p, &s), None, "the floor itself admits");
    }

    #[test]
    fn the_gate_marker_holds_admission() {
        let p = place();
        let s = slots(&p);
        fs::write(&p.marker, "").unwrap();
        let reason = hold_of(&p, &s).unwrap();
        assert!(reason.contains("gate"), "{reason}");
        assert_eq!(
            s.take("ada run=r1"),
            Ok(None),
            "a take checks the marker again"
        );
        assert_eq!(fs::read_dir(&p.locks).unwrap().count(), 0);
    }

    #[test]
    fn an_unreadable_gate_marker_holds_admission_and_takes_nothing() {
        let p = place();
        let s = slots(&p);
        let gate = p.root.join("gate");
        fs::create_dir(&gate).unwrap();
        let mut config = p.config.clone();
        config.gate_marker = gate.join("gate-e2e-running");
        let s2 = LockSlots::new(&config, p.locks.clone()).with_probe(probe(plenty));
        let _guard = Unreadable::new(&gate);
        let reason = hold_of(&p, &s2).unwrap();
        assert!(reason.contains("gate's marker cannot be read"), "{reason}");
        assert_eq!(s2.take("ada run=r1"), Ok(None));
        assert_eq!(hold_of(&p, &s), None, "the other marker's place admits");
    }

    #[test]
    fn a_volume_that_is_not_mounted_holds_takes_nothing_and_holds_errs() {
        let p = place();
        let (slot, line) = slots(&p).take("ada run=r1").unwrap().unwrap();
        // The owned folders are not mount points, so the system's own device ids show it.
        let s = LockSlots::new(&p.config, p.locks.clone()).with_probe(Probe {
            free_bytes: plenty,
            device: device_of,
        });
        let reason = hold_of(&p, &s).unwrap();
        assert!(reason.contains("build volume is not mounted"), "{reason}");
        assert_eq!(s.take("bo run=r2"), Ok(None));
        assert!(!s.dirs()[1].exists(), "nothing was made");
        let err = s.holds(&slot, &line).unwrap_err();
        assert!(err.contains("is not mounted"), "{err}");
        assert_eq!(holder_of(&slot), line, "the lock stays");
    }

    #[test]
    fn a_lock_root_off_the_volume_holds_and_holds_errs() {
        let p = place();
        let off = p.root.join("elsewhere");
        fs::create_dir(&off).unwrap();
        let s = LockSlots::new(&p.config, off.clone()).with_probe(probe(plenty));
        let reason = hold_of(&p, &s).unwrap();
        assert!(
            reason.contains("lock root is not on the build volume"),
            "{reason}"
        );
        assert_eq!(s.take("ada run=r1"), Ok(None));
        assert_eq!(fs::read_dir(&off).unwrap().count(), 0);
        let slot = off.join(LOCK_DIRS[0]);
        assert!(
            s.holds(&slot, "ada run=r1 pid=7 token=00000000000000ff\n")
                .is_err()
        );
    }

    // Assumes a non-root run: root passes access(2) on a 0o500 folder, so no hold would set.
    #[test]
    fn a_lock_root_that_cannot_be_written_is_a_named_hold_not_a_busy_slot() {
        let p = place();
        let s = slots(&p);
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&p.locks, fs::Permissions::from_mode(0o500)).unwrap();
        }
        let reason = hold_of(&p, &s);
        let taken = s.take("ada run=r1");
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&p.locks, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let reason = reason.expect("an unwritable root holds admission");
        assert!(reason.contains("lock root cannot be written"), "{reason}");
        assert!(!reason.contains("busy"), "{reason}");
        assert_eq!(
            taken,
            Ok(None),
            "the take reads the same hold and makes nothing"
        );
        assert_eq!(fs::read_dir(&p.locks).unwrap().count(), 0);
        assert_eq!(hold_of(&p, &s), None, "a writable root admits again");
    }

    /// Writes half of the line, then fails, as a full disk mid-write does.
    fn write_half_then_fail(path: &Path, text: &[u8]) -> io::Result<()> {
        fs::write(path, &text[..text.len() / 2])?;
        Err(io::Error::other("made-up short write"))
    }

    fn refuse_remove_dir(_: &Path) -> io::Result<()> {
        Err(io::Error::other("made-up remove failure"))
    }

    fn denied(_: &Path) -> io::Result<()> {
        Err(io::Error::from(ErrorKind::PermissionDenied))
    }

    fn read_only(_: &Path) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(libc::EROFS))
    }

    fn with_ops(p: &Place, ops: LockOps) -> LockSlots {
        slots(p).with_lock_ops(ops)
    }

    #[test]
    fn a_creation_that_fails_before_any_folder_is_an_error_with_no_claim() {
        let p = place();
        for create_dir in [denied, read_only] {
            let s = with_ops(
                &p,
                LockOps {
                    create_dir,
                    ..LockOps::SYSTEM
                },
            );
            match s.take("ada run=r1") {
                Err(TakeError::Failed(why)) => {
                    assert!(why.contains("could not be made"), "{why}");
                    assert!(!why.contains(p.root.to_str().unwrap()), "{why}");
                }
                other => panic!("not a refusal: {other:?}"),
            }
            assert_eq!(
                fs::read_dir(&p.locks).unwrap().count(),
                0,
                "nothing was made"
            );
        }
    }

    #[test]
    fn a_short_holder_write_whose_cleanup_worked_is_an_error_with_nothing_left() {
        let p = place();
        let s = with_ops(
            &p,
            LockOps {
                write: write_half_then_fail,
                ..LockOps::SYSTEM
            },
        );
        match s.take("ada run=r1") {
            Err(TakeError::Failed(why)) => {
                assert!(why.contains("made-up short write"), "{why}");
                assert!(why.contains("removed again"), "{why}");
                assert!(!why.contains(p.root.to_str().unwrap()), "{why}");
            }
            other => panic!("not a refusal: {other:?}"),
        }
        assert_eq!(fs::read_dir(&p.locks).unwrap().count(), 0, "nothing stands");
        assert_eq!(hold_of(&p, &s), None, "both slots are free");
    }

    #[test]
    fn a_short_holder_write_whose_cleanup_failed_is_an_uncertain_claim_on_that_slot() {
        let p = place();
        let s = with_ops(
            &p,
            LockOps {
                write: write_half_then_fail,
                remove_dir: refuse_remove_dir,
                ..LockOps::SYSTEM
            },
        );
        let dirs = s.dirs();
        match s.take("ada run=r1") {
            Err(TakeError::Uncertain { slot, why }) => {
                assert_eq!(slot.as_ref(), Some(&dirs[0]));
                assert!(why.contains("made-up remove failure"), "{why}");
            }
            other => panic!("not an uncertain claim: {other:?}"),
        }
        assert!(dirs[0].is_dir(), "the folder stays");
        assert!(!dirs[1].exists(), "one take never claims a second slot");
        let err = s
            .release(&dirs[0], "ada run=r1 pid=7 token=00000000000000ff\n")
            .unwrap_err();
        assert!(err.contains("no holder file"), "{err}");
        assert!(dirs[0].is_dir(), "nothing was released");
        assert!(
            s.holds(&dirs[0], "ada run=r1 pid=7 token=00000000000000ff\n")
                .is_err(),
            "a folder with no holder file is never read as free"
        );
    }

    /// The race a listing could not see: heavy-run holds both slots at the hold check and frees
    /// slot 2 during this take, once its try at slot 1 found that slot busy. The take makes slot
    /// 2's folder, its write fails and its cleanup fails. The outcome comes from that folder's own
    /// creation, so the claim is kept, and heavy-run's lock on slot 1 stays.
    #[test]
    fn a_slot_freed_mid_take_whose_write_and_cleanup_fail_is_kept_not_no_free_slot() {
        use std::sync::Mutex;
        /// The lock heavy-run frees after the take's first folder creation; only this test sets it.
        static FREED_DURING_TAKE: Mutex<Option<PathBuf>> = Mutex::new(None);
        fn create_then_free(dir: &Path) -> io::Result<()> {
            let made = fs::create_dir(dir);
            if let Some(freed) = FREED_DURING_TAKE.lock().unwrap().take() {
                fs::remove_file(freed.join(HOLDER_FILE))?;
                fs::remove_dir(&freed)?;
            }
            made
        }
        let p = place();
        let s = with_ops(
            &p,
            LockOps {
                create_dir: create_then_free,
                write: write_half_then_fail,
                remove_dir: refuse_remove_dir,
                ..LockOps::SYSTEM
            },
        );
        let dirs = s.dirs();
        let theirs = heavy_run::take(&dirs[0], "me", None).unwrap().unwrap();
        let their_line = holder_of(&dirs[0]);
        let freed = heavy_run::take(&dirs[1], "other", None)
            .unwrap()
            .unwrap()
            .keep();
        assert_eq!(hold_of(&p, &s).as_deref(), Some("all 2 slots busy"));
        *FREED_DURING_TAKE.lock().unwrap() = Some(freed);
        match s.take("ada run=r1") {
            Err(TakeError::Uncertain { slot, .. }) => assert_eq!(slot.as_ref(), Some(&dirs[1])),
            other => panic!("not an uncertain claim: {other:?}"),
        }
        assert!(
            FREED_DURING_TAKE.lock().unwrap().is_none(),
            "slot 2 was freed during the take"
        );
        assert!(dirs[1].is_dir(), "the folder this take made stays");
        assert_eq!(
            holder_of(&dirs[0]),
            their_line,
            "another holder's lock is untouched"
        );
        assert_eq!(theirs.release(), Release::Released);
    }

    #[test]
    fn a_failed_cleanup_never_removes_another_holders_folder() {
        let p = place();
        let dirs = slots(&p).dirs();
        held_by(&dirs[0], "other pid=1 token=x\n");
        fn lying_create_dir(_: &Path) -> io::Result<()> {
            Ok(())
        }
        let s = with_ops(
            &p,
            LockOps {
                create_dir: lying_create_dir,
                write: write_half_then_fail,
                ..LockOps::SYSTEM
            },
        );
        assert!(matches!(
            s.take("ada run=r1"),
            Err(TakeError::Uncertain { .. })
        ));
        assert_eq!(holder_of(&dirs[0]), "other pid=1 token=x\n");
        assert_eq!(
            fs::read_dir(&dirs[0]).unwrap().count(),
            1,
            "only its holder file"
        );
    }

    #[test]
    fn free_space_that_falls_between_the_hold_and_the_take_takes_nothing() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static FREE: AtomicU64 = AtomicU64::new(u64::MAX);
        fn falling(_: &Path) -> io::Result<u64> {
            Ok(FREE.load(Ordering::SeqCst))
        }
        let p = place();
        let s = slots(&p).with_probe(probe(falling));
        assert_eq!(hold_of(&p, &s), None);
        FREE.store(FLOOR_GIB * GIB - 1, Ordering::SeqCst);
        assert_eq!(
            s.take("ada run=r1"),
            Ok(None),
            "the take reads the floor again"
        );
        assert_eq!(
            fs::read_dir(&p.locks).unwrap().count(),
            0,
            "nothing was made"
        );
        let reason = hold_of(&p, &s).unwrap();
        assert!(reason.contains("below the service's floor"), "{reason}");
        assert!(
            !reason.contains("25"),
            "the floor is the service's setting: {reason}"
        );
        FREE.store(FLOOR_GIB * GIB, Ordering::SeqCst);
        let (slot, line) = s.take("ada run=r1").unwrap().unwrap();
        assert_eq!(holder_of(&slot), line, "exactly the floor admits");
        s.release(&slot, &line).unwrap();
    }

    #[test]
    fn a_take_leaves_only_the_holder_file_in_its_folder() {
        let p = place();
        let s = slots(&p);
        let (slot, line) = s.take("ada run=r1").unwrap().unwrap();
        let names: Vec<_> = fs::read_dir(&slot)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from(HOLDER_FILE)]);
        assert!(
            heavy_run::is_holder_line_of(&line, "ada run=r1"),
            "{line:?}"
        );
        s.release(&slot, &line).unwrap();
    }

    #[test]
    fn a_take_under_the_floor_or_with_unreadable_free_space_takes_nothing() {
        let p = place();
        for free in [scarce, unreadable] {
            let s = slots(&p).with_probe(probe(free));
            assert_eq!(
                s.take("ada run=r1"),
                Ok(None),
                "a take checks the floor again"
            );
            assert_eq!(
                fs::read_dir(&p.locks).unwrap().count(),
                0,
                "nothing was made"
            );
        }
        let s = slots(&p).with_probe(probe(at_floor));
        let (slot, line) = s.take("ada run=r1").unwrap().unwrap();
        assert_eq!(holder_of(&slot), line, "the floor itself admits a take");
        s.release(&slot, &line).unwrap();
    }

    /// A root this process may not search is named by the root check before any slot is read. The
    /// slot-read hold stays for an error a permission check does not see, which the fake probe
    /// cannot make. Assumes a non-root run: root may search any folder, so no hold would set.
    #[test]
    fn an_unreadable_lock_root_holds_admission_as_one_that_cannot_be_written() {
        let p = place();
        let s = slots(&p);
        let _guard = Unreadable::new(&p.locks);
        let reason = hold_of(&p, &s).unwrap();
        assert!(reason.contains("lock root cannot be written"), "{reason}");
    }

    #[test]
    fn free_space_below_the_floor_or_unreadable_holds_admission() {
        let p = place();
        let reason = hold_of(&p, &slots(&p).with_probe(probe(scarce))).unwrap();
        assert_eq!(
            reason,
            "free space on the build volume is below the service's floor"
        );
        // The measured space would bound the floor, so only the operator's detail holds it.
        let detail = slots(&p).with_probe(probe(scarce)).hold().unwrap().detail;
        assert_eq!(detail.as_deref(), Some("24 GiB free"));
        let reason = hold_of(&p, &slots(&p).with_probe(probe(unreadable))).unwrap();
        assert!(reason.contains("cannot be read"), "{reason}");
        assert!(!reason.contains("statvfs failed"), "{reason}");
        let detail = slots(&p)
            .with_probe(probe(unreadable))
            .hold()
            .unwrap()
            .detail;
        assert!(
            detail
                .as_deref()
                .is_some_and(|d| d.contains("statvfs failed")),
            "{detail:?}"
        );
    }

    #[test]
    fn a_missing_or_unreadable_volume_or_lock_root_holds_admission() {
        let p = place();
        let s = slots(&p);
        fs::remove_dir(&p.disk).unwrap();
        let reason = hold_of(&p, &s).unwrap();
        assert!(reason.contains("build volume is missing"), "{reason}");
        fs::write(&p.disk, "").unwrap();
        let reason = hold_of(&p, &s).unwrap();
        assert!(reason.contains("build volume is not a folder"), "{reason}");
        fs::remove_file(&p.disk).unwrap();
        fs::create_dir(&p.disk).unwrap();
        assert_eq!(hold_of(&p, &s), None);
        fs::remove_dir(&p.locks).unwrap();
        let reason = hold_of(&p, &s).unwrap();
        assert!(reason.contains("lock root is missing"), "{reason}");
        fs::write(&p.locks, "").unwrap();
        let reason = hold_of(&p, &s).unwrap();
        assert!(reason.contains("lock root is not a folder"), "{reason}");
    }

    #[test]
    fn holds_errs_when_the_volume_is_missing() {
        let p = place();
        let s = slots(&p);
        let (slot, line) = s.take("ada run=r1").unwrap().unwrap();
        fs::remove_dir(&p.disk).unwrap();
        let err = s.holds(&slot, &line).unwrap_err();
        assert!(
            err.contains("build volume") && err.contains("is missing"),
            "{err}"
        );
        assert_eq!(holder_of(&slot), line);
    }

    #[test]
    fn a_take_under_a_missing_lock_root_takes_nothing_and_makes_nothing() {
        let p = place();
        let s = slots(&p);
        fs::remove_dir(&p.locks).unwrap();
        assert_eq!(s.take("ada run=r1"), Ok(None));
        assert!(!p.locks.exists(), "the lock root was not made");
    }

    #[test]
    fn a_holder_that_is_not_one_line_is_refused_before_any_folder_is_made() {
        let p = place();
        let s = slots(&p);
        for holder in ["", " ", "-x", "ada\nforged pid=1"] {
            assert!(s.take(holder).is_err(), "{holder:?}");
        }
        assert_eq!(fs::read_dir(&p.locks).unwrap().count(), 0);
    }

    #[test]
    fn statvfs_reads_free_space_and_fails_on_a_missing_path() {
        let p = place();
        assert!(volume_free_bytes(&p.disk).unwrap() > 0);
        let missing = p.root.join("no-such-folder");
        let err = volume_free_bytes(&missing).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::NotFound, "{err}");
    }

    #[test]
    fn the_lock_root_comes_from_the_checkouts_heavy_run_file() {
        let p = place();
        let main = p.root.join("main");
        fs::create_dir_all(main.join(".hylla")).unwrap();
        let err = LockSlots::for_checkout(&p.config, &main).unwrap_err();
        assert!(err.contains(heavy_run::ROOT_FILE), "{err}");
        assert!(err.contains("is missing"), "{err}");
        fs::write(
            main.join(heavy_run::ROOT_FILE),
            format!("lock_root = \"{}\"\n", p.locks.display()),
        )
        .unwrap();
        let s = LockSlots::for_checkout(&p.config, &main).unwrap();
        assert_eq!(s.lock_root(), p.locks);
        assert_eq!(s.dirs(), heavy_run::lock_dirs(&main).unwrap());
    }

    #[test]
    fn a_lock_heavy_run_takes_is_busy_to_the_queue() {
        let p = place();
        let s = slots(&p);
        let dirs = s.dirs();
        let theirs = heavy_run::take(&dirs[0], "me", None).unwrap().unwrap();
        let their_line = holder_of(&dirs[0]);
        let (slot, line) = s.take("ada run=r1").unwrap().unwrap();
        assert_eq!(slot, dirs[1], "the queue takes the slot heavy-run left");
        assert_eq!(hold_of(&p, &s).as_deref(), Some("all 2 slots busy"));
        assert_eq!(s.take("bo run=r2").unwrap(), None);
        assert!(s.release(&dirs[0], &line).is_err());
        assert_eq!(s.holds(&dirs[0], &line), Ok(false));
        assert_eq!(holder_of(&dirs[0]), their_line, "heavy-run's lock stays");
        assert_eq!(theirs.release(), Release::Released);
        assert_eq!(hold_of(&p, &s), None);
        s.release(&slot, &line).unwrap();
    }

    #[test]
    fn a_lock_the_queue_takes_is_busy_to_heavy_run_and_named_by_its_status() {
        let p = place();
        let s = slots(&p);
        let dirs = s.dirs();
        let (a, a_line) = s.take("ada run=r1").unwrap().unwrap();
        let table = heavy_run::RealProcTable;
        let status = heavy_run::status(&a, &table);
        let expected = format!("held: {} by {}", a.display(), a_line.trim_end());
        assert_eq!(status, expected);
        assert!(status.contains("by ada run=r1 pid="), "{status}");
        assert_eq!(holder_of(&a), a_line);
        let again = heavy_run::take(&a, "me", None).unwrap();
        assert_eq!(again.map(|l| l.keep()), None);
        let (b, b_line) = s.take("bo run=r2").unwrap().unwrap();
        let statuses = heavy_run::statuses(&dirs, &table);
        assert!(statuses.contains("by bo run=r2 pid="), "{statuses}");
        let program = ["true".to_string()];
        let outcome = heavy_run::heavy_run(&dirs, "me", None, &program, &table).unwrap();
        let a_held = a_line.trim_end().to_string();
        let b_held = b_line.trim_end().to_string();
        assert_eq!(
            outcome,
            Outcome::Refused {
                holders: vec![a_held, b_held]
            }
        );
        assert_eq!(
            heavy_run::release(&a, "me pid=1 token=0000000000000000\n"),
            Release::NotOurs(a_line.clone()),
            "heavy-run's release leaves the queue's lock"
        );
        assert_eq!(holder_of(&a), a_line);
        s.release(&a, &a_line).unwrap();
        s.release(&b, &b_line).unwrap();
        assert!(!a.exists() && !b.exists());
    }
}
