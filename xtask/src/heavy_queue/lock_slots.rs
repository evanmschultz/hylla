//! The production builder slots: the lock folders `heavy-run` takes, taken the same way.
//!
//! Each slot is one of [`LOCK_DIRS`] under the lock root, and holds [`HOLDER_FILE`] with one
//! line in heavy-run's format: the holder text the service gives (`<holder> run=r<N>`), this
//! process id and a fresh token. A take is heavy-run's own atomic folder creation and a release is
//! heavy-run's own release, so the queue and `heavy-run` exclude each other and
//! `heavy-run --status` names a queued run as the holder. A folder with no holder file or another
//! holder's line is busy: it is never taken. Its holder frees it; when that holder no longer runs,
//! the console's attested `free-lock` frees it on the operator's word, or a person removes it by
//! hand.
//!
//! That free takes the folder by its name and its folder id, read at one look ([`Slots::look`]),
//! in one of the shapes a take or a free leaves: its holder file alone, freed through heavy-run's
//! own free, which moves the file aside and compares it again; `holder.part` alone, left by a take
//! cut off after it opened that file; one `holder.freeing-<token>` alone, left by a free cut off
//! midway; or nothing, left by a take cut off between making the folder and opening its file. A
//! half-made folder's file goes only while it reads the looked-at bytes, and the folder only while
//! it is empty and still the folder that was looked at. Any other content is refused with a list
//! of what is there.
//!
//! The lock root is the one the main checkout's `.hylla/heavy-run.toml` declares, read by
//! heavy-run's own parser, so both tools always name one place. The queue config refuses a
//! `lock_root` key, so that place has no second home.
//!
//! The config's `disk` must be mounted: its folder lies on another device than its parent
//! folder, and the lock root lies on the same device as that volume. A plain folder left at the
//! volume's path while the volume is away would otherwise read the boot disk's free space and hold
//! locks that the mounted volume then hides. A run's own build volume, one of the config's
//! `build_volumes` (`Slots::hold_on`), must be mounted the same way.
//!
//! Admission is held while the gate's marker exists within its time limit (below), while `disk`
//! or the run's own build volume is not mounted, while the lock root cannot be written, while free
//! space on `disk` or on the run's own build volume is below the config's floor, the same floor
//! on each volume, and while every slot is taken. `disk` holds the lock root, the service's own
//! state and every run's output, so its floor holds every run; a run on `disk` is judged once.
//! Another volume under its floor holds only the runs that build on it; [`Slots::hold`] and
//! [`Slots::take`] judge a run on `disk`. Whether every slot is taken is also counted apart
//! from these checks ([`Slots::every_slot_busy`]), so a hold read first never hides it. A take checks the marker, the mounts, the root and the
//! floor again just before its first folder creation, since each can change between a hold check
//! and the take, so the floor holds at the take itself: exactly the floor admits. A
//! check that cannot answer (a missing or unreadable volume, lock root or lock folder, or a failed
//! device or free-space read) holds admission too: doubt never admits a run. The one bound on
//! that is the gate's marker, which holds for its time limit only (below), even when it cannot be
//! read. There is no load or CPU check.
//! A hold reason is shown to every session, so it is fixed words naming the check, never a path,
//! holder, line, measured value or system error; the operator's audit keeps those as the hold's
//! detail. The one name in a reason is the floor hold's: it names the short build volume by its
//! folder name, never its path, so a session knows which volume to free.
//!
//! The gate's marker holds for a time limit only, [`Config::gate_marker_limit_secs`], counted from
//! the marker file's own modified time: a marker left by a gate program that died would otherwise
//! stop every session for ever. At the limit the hold lifts by itself. The marker stays: nothing
//! removes it and nothing is signalled. [`LockSlots::gate_note`] says so for the list and the
//! console, and [`LockSlots::gate_news`] gives it once per marker file instance for the audit. That
//! memory lives in the service process only, so after a restart of the service a marker already
//! past its limit is told once more.
//!
//! A marker whose own age cannot be told, because it or its modified time cannot be read or that
//! time lies in the future, holds for the same limit counted from the moment this service first
//! saw it so. A future time is never trusted as a fresh clock: a later future time, or a switch
//! between those cases, does not start the count again. A marker that goes, or whose age becomes
//! readable, starts again by the normal rule. The first sighting lives in the service process
//! only, so a restart of the service counts the limit once more from its own first look: one limit
//! per start, never a hold without end. The audit line names which clock was used.
//!
//! A take's result comes from its own folder creation and writes, never from a listing of the
//! folders, which another tool may change at any moment. A folder that exists is busy and means
//! no free slot. A creation that failed otherwise made nothing, and a folder whose holder write
//! failed and whose cleanup removed it again leaves nothing: either way the run holds no claim
//! and waits, held with that error. A folder this take made whose holder file could not be put in
//! place, and whose cleanup failed too, may still stand, so it is a kept claim on that slot.

use std::ffi::CString;
use std::fs;
use std::io::{self, ErrorKind};
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::heavy_run::{
    self, Freed, HOLDER_FILE, HOLDER_TEMP, LOCK_DIRS, LockOps, ProcTable, RealProcTable, Release,
    TakeOutcome, Verdict,
};

use super::config::Config;
use super::service::{
    Hold, HolderRead, LockContent, LockFreed, LockLook, LockLookRead, OldRouteVerdict, SearchError,
    Slots, Standing, StandingRead, TakeError,
};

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

/// What the gate marker's age is read from. A test gives its own, so it needs no marker hours old.
#[derive(Debug, Clone, Copy)]
pub struct GateClock {
    /// The wall clock now.
    pub now: fn() -> SystemTime,
    /// The modified time of the file at a path, not following a symbolic link.
    pub modified: fn(&Path) -> io::Result<SystemTime>,
}

impl GateClock {
    /// The system's wall clock and the file's own modified time.
    pub const SYSTEM: Self = Self {
        now: SystemTime::now,
        modified: modified_of,
    };
}

/// What every session sees while the gate's marker is younger than its limit.
pub const GATE_ON: &str = "the gate's end-to-end run is on";
/// What every session sees while the gate's marker stands past its limit.
pub const GATE_PAST_LIMIT: &str =
    "the gate's marker stands past its time limit, so it no longer holds admission";
/// The audit event of a gate marker found past its limit, once per marker file instance.
pub const GATE_PAST_LIMIT_EVENT: &str = "gate-marker-past-limit";
const GATE_UNREADABLE: &str = "the gate's marker cannot be read, so nothing is admitted";
const GATE_AGE_UNREADABLE: &str =
    "the gate's marker stands and its age cannot be read, so nothing is admitted";
const GATE_IN_FUTURE: &str = "the gate's marker stands with a modified time in the future, so its \
                              age cannot be told and nothing is admitted";

/// The clock a gate marker's age is counted on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateAgeClock {
    /// The marker file's own modified time.
    Modified,
    /// The moment this service first saw the marker, or its modified time, unreadable.
    FirstSeenUnreadable,
    /// The moment this service first saw the marker with a modified time in the future.
    FirstSeenInFuture,
}

impl GateAgeClock {
    /// The word the audit line keeps.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Modified => "modified",
            Self::FirstSeenUnreadable => "first-seen-age-unreadable",
            Self::FirstSeenInFuture => "first-seen-modified-in-future",
        }
    }
}

/// A gate marker that stands past the slots' time limit, so it no longer holds admission. The
/// marker stays where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatePastLimit {
    pub path: PathBuf,
    /// Its modified time, in whole seconds since the epoch, when it could be read.
    pub modified: Option<u64>,
    /// The clock its age is counted on.
    pub clock: GateAgeClock,
    /// The unix second the count starts from: its modified time, or when this service first saw
    /// it with an age that could not be told.
    pub since: u64,
    pub age_secs: u64,
    pub limit_secs: u64,
}

impl GatePastLimit {
    /// The fixed words every session sees: no path and no measured value.
    pub fn shown(&self) -> &'static str {
        GATE_PAST_LIMIT
    }

    /// The console's line, naming the marker, its age, the clock it is counted on and the limit.
    pub fn named(&self) -> String {
        let from = match (self.clock, self.modified) {
            (GateAgeClock::Modified, _) => format!("modified at unix {}", self.since),
            (GateAgeClock::FirstSeenUnreadable, _) => format!(
                "its age cannot be read, first seen so at unix {}",
                self.since
            ),
            (GateAgeClock::FirstSeenInFuture, modified) => format!(
                "modified at unix {} in the future, first seen so at unix {}",
                modified.unwrap_or_default(),
                self.since
            ),
        };
        format!(
            "gate marker {} stands past its limit and no longer holds admission: {from}, {}s \
             counted, limit {}s; it stays until someone removes it",
            self.path.display(),
            self.age_secs,
            self.limit_secs
        )
    }

    /// The fields of its one audit line.
    pub fn fields(&self) -> Value {
        json!({
            "marker": self.path.display().to_string(),
            "modified": self.modified,
            "clock": self.clock.as_str(),
            "since": self.since,
            "age_secs": self.age_secs,
            "limit_secs": self.limit_secs,
        })
    }
}

/// What names one marker instance for the audit: the clock its age is counted on and the time
/// the count starts from.
type GateInstance = (GateAgeClock, SystemTime);

/// What the gate's marker says now.
enum Gate {
    Absent,
    Holds(Hold),
    /// Past its limit, with what names this marker instance.
    PastLimit(GatePastLimit, GateInstance),
}

/// A marker whose own age cannot be told: the clock of its first sighting, and when that was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Untold {
    clock: GateAgeClock,
    first_seen: SystemTime,
}

/// The slots under one lock root, with the admission checks the queue config names.
#[derive(Debug, Clone)]
pub struct LockSlots {
    lock_root: PathBuf,
    disk: PathBuf,
    floor_gib: u64,
    gate_marker: PathBuf,
    gate_limit: Duration,
    gate_clock: GateClock,
    /// The marker instance last given to the audit, shared by clones.
    gate_reported: Arc<Mutex<Option<GateInstance>>>,
    /// The marker whose age cannot be told now, with its first sighting, shared by clones.
    gate_untold: Arc<Mutex<Option<Untold>>>,
    probe: Probe,
    ops: LockOps,
}

/// Why a place fails its check: fixed words that follow its name, and the system error, if any.
type Why = (&'static str, Option<String>);

/// A check that could not answer or failed: what was checked, where, why, and the system error.
struct Doubt {
    what: String,
    path: PathBuf,
    why: &'static str,
    error: Option<String>,
}

impl Doubt {
    fn new(what: impl Into<String>, path: &Path, (why, error): Why) -> Self {
        Self {
            what: what.into(),
            path: path.to_path_buf(),
            why,
            error,
        }
    }

    /// Fixed words for every session; the path and the error go to the operator's audit.
    fn hold(&self) -> Hold {
        Hold::with_detail(held(&self.what, self.why), self.named())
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
            gate_limit: Duration::from_secs(config.gate_marker_limit_secs()),
            gate_clock: GateClock::SYSTEM,
            gate_reported: Arc::new(Mutex::new(None)),
            gate_untold: Arc::new(Mutex::new(None)),
            probe: Probe::SYSTEM,
            ops: LockOps::SYSTEM,
        }
    }

    /// Reads the gate marker's age through `clock`, so a test needs no marker hours old.
    pub fn with_gate_clock(mut self, clock: GateClock) -> Self {
        self.gate_clock = clock;
        self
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

    /// What the gate's marker says now: absent, holding, or past its limit. A marker that cannot
    /// be read, or whose age cannot be told, holds for the limit from its first sighting.
    fn gate(&self) -> Gate {
        match fs::symlink_metadata(&self.gate_marker) {
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => return self.gate_absent(),
            Err(e) => {
                let now = (self.gate_clock.now)();
                let detail = format!("marker {}: {e}", self.gate_marker.display());
                let words = (GATE_UNREADABLE, detail);
                return self.gate_untold(GateAgeClock::FirstSeenUnreadable, now, None, words);
            }
        }
        let path = self.gate_marker.display();
        let now = (self.gate_clock.now)();
        let modified = match (self.gate_clock.modified)(&self.gate_marker) {
            Ok(modified) => modified,
            Err(e) if e.kind() == ErrorKind::NotFound => return self.gate_absent(),
            Err(e) => {
                let detail = format!("marker {path}: {e}");
                let words = (GATE_AGE_UNREADABLE, detail);
                return self.gate_untold(GateAgeClock::FirstSeenUnreadable, now, None, words);
            }
        };
        let Ok(age) = now.duration_since(modified) else {
            let detail = format!(
                "marker {path} modified at unix {}, the clock reads unix {}",
                unix_secs(modified),
                unix_secs(now)
            );
            let words = (GATE_IN_FUTURE, detail);
            return self.gate_untold(GateAgeClock::FirstSeenInFuture, now, Some(modified), words);
        };
        self.forget_untold();
        let limit_secs = self.gate_limit.as_secs();
        if age < self.gate_limit {
            let detail = format!(
                "marker {path} is {}s old; it holds until {limit_secs}s",
                age.as_secs()
            );
            return Gate::Holds(Hold::with_detail(GATE_ON, detail));
        }
        let past = GatePastLimit {
            path: self.gate_marker.clone(),
            modified: Some(unix_secs(modified)),
            clock: GateAgeClock::Modified,
            since: unix_secs(modified),
            age_secs: age.as_secs(),
            limit_secs,
        };
        Gate::PastLimit(past, (GateAgeClock::Modified, modified))
    }

    /// The marker is gone, so a marker that comes back starts its count again.
    fn gate_absent(&self) -> Gate {
        self.forget_untold();
        Gate::Absent
    }

    fn forget_untold(&self) {
        *self.gate_untold.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// A marker whose age cannot be told on `clock`: it holds with `words` and their detail until
    /// it has stood the limit since this service first saw its age untold, on any clock. A wall
    /// clock now before the first sighting starts the count at `now`. The audit names the
    /// instance by the first sighting, so a switch of clock is not told again.
    fn gate_untold(
        &self,
        clock: GateAgeClock,
        now: SystemTime,
        modified: Option<SystemTime>,
        (words, detail): (&'static str, String),
    ) -> Gate {
        let seen = {
            let mut untold = self.gate_untold.lock().unwrap_or_else(|e| e.into_inner());
            match *untold {
                Some(seen) if seen.first_seen <= now => seen,
                _ => {
                    let seen = Untold {
                        clock,
                        first_seen: now,
                    };
                    *untold = Some(seen);
                    seen
                }
            }
        };
        let first_seen = seen.first_seen;
        let stood = now.duration_since(first_seen).unwrap_or_default();
        let limit_secs = self.gate_limit.as_secs();
        if stood < self.gate_limit {
            let detail = format!(
                "{detail}; first seen so at unix {}, it holds until {limit_secs}s from then",
                unix_secs(first_seen)
            );
            return Gate::Holds(Hold::with_detail(words, detail));
        }
        let past = GatePastLimit {
            path: self.gate_marker.clone(),
            modified: modified.map(unix_secs),
            clock,
            since: unix_secs(first_seen),
            age_secs: stood.as_secs(),
            limit_secs,
        };
        Gate::PastLimit(past, (seen.clock, first_seen))
    }

    /// Why the gate's marker holds admission, if it does: it exists and is younger than its
    /// limit, or it or its age cannot be read or told and it was first seen so within the limit.
    fn gate_hold(&self) -> Option<Hold> {
        match self.gate() {
            Gate::Holds(hold) => Some(hold),
            Gate::Absent | Gate::PastLimit(..) => None,
        }
    }

    /// The gate's marker, when it stands past its limit and so no longer holds, for the list and
    /// the console.
    pub(super) fn gate_note(&self) -> Option<GatePastLimit> {
        match self.gate() {
            Gate::PastLimit(past, _) => Some(past),
            Gate::Absent | Gate::Holds(_) => None,
        }
    }

    /// As [`LockSlots::gate_note`], but only the first time for each marker instance, told by its
    /// clock and the time its count starts from, so its audit line is written once and a new
    /// marker may write its own.
    pub(super) fn gate_news(&self) -> Option<GatePastLimit> {
        let Gate::PastLimit(past, instance) = self.gate() else {
            return None;
        };
        let mut reported = self.gate_reported.lock().unwrap_or_else(|e| e.into_inner());
        if *reported == Some(instance) {
            return None;
        }
        *reported = Some(instance);
        Some(past)
    }

    /// Why free space on the build volume `volume` holds admission, if it does: it is below the
    /// floor, or it cannot be read.
    fn floor_hold(&self, volume: &Path) -> Option<Hold> {
        let floor = self.floor_gib.saturating_mul(GIB);
        match (self.probe.free_bytes)(volume) {
            Ok(free) if free < floor => Some(below_floor(volume, free)),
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

    /// Even a run that compiles nothing needs the gate open and the mounted lock root.
    pub(super) fn access_hold_on(&self, volume: &Path) -> Option<Hold> {
        if let Some(reason) = self.gate_hold() {
            return Some(reason);
        }
        if let Err(doubt) = self.volume_ready() {
            return Some(doubt.hold());
        }
        if volume != self.disk
            && let Err(doubt) = self.mounted(volume)
        {
            return Some(doubt.hold());
        }
        self.root_hold()
    }

    /// Why admission of a run whose own build folder lies on `volume` is held, if it is, before
    /// the slots are counted: the gate, the `disk` volume with the lock root on it, `volume`'s
    /// own mount, the lock root, then the floor on `disk` and on `volume`, the same floor on
    /// each volume, the floors last so a take reads them just before its first creation. A run
    /// on `disk` reads its floor once.
    pub(super) fn admission_hold_on(&self, volume: &Path) -> Option<Hold> {
        if let Some(hold) = self.access_hold_on(volume) {
            return Some(hold);
        }
        // `disk` holds the lock root, the service's own state and every run's output, so a run
        // on another volume must not fill it either.
        if let Some(reason) = self.floor_hold(&self.disk) {
            return Some(reason);
        }
        if volume == self.disk {
            return None;
        }
        self.floor_hold(volume)
    }

    /// How many of the slots' lock folders stand, whoever made them, or the hold of a slot that
    /// cannot be read.
    fn taken(&self) -> Result<usize, Hold> {
        let mut taken = 0;
        for dir in self.dirs() {
            match fs::symlink_metadata(&dir) {
                Ok(_) => taken += 1,
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                // A denial on the root is named by the root check before this count; this names
                // any other failure to read a slot.
                Err(e) => return Err(failed_check("a slot's lock", UNREADABLE, &e)),
            }
        }
        Ok(taken)
    }

    /// The build volume `volume` is a mounted folder: it lies on another device than its parent
    /// folder. Gives its device. A doubt names the volume by its folder name, as the floor does.
    fn mounted(&self, volume: &Path) -> Result<u64, Doubt> {
        let what = format!("the build volume {}", volume_name(volume));
        let doubt = |why: Why| Doubt::new(what.clone(), volume, why);
        folder(volume).map_err(doubt)?;
        let device = (self.probe.device)(volume).map_err(|e| doubt(unreadable(&e)))?;
        let Some(parent) = volume.parent() else {
            return Err(doubt((
                "has no parent folder, so its mount cannot be told",
                None,
            )));
        };
        let parent_device = (self.probe.device)(parent).map_err(|e| {
            doubt((
                "cannot be told mounted: its parent folder cannot be read",
                Some(e.to_string()),
            ))
        })?;
        if device == parent_device {
            return Err(doubt((
                "is not mounted: it lies on its parent folder's device",
                None,
            )));
        }
        Ok(device)
    }

    /// The `disk` volume is a mounted folder and the lock root is a folder on it.
    fn volume_ready(&self) -> Result<(), Doubt> {
        let device = self.mounted(&self.disk)?;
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
        self.hold_on(&self.disk, true)
    }

    /// These slots read no memory pressure, so `own_live` changes nothing here.
    fn hold_on(&self, volume: &Path, _own_live: bool) -> Option<Hold> {
        if let Some(reason) = self.admission_hold_on(volume) {
            return Some(reason);
        }
        match self.taken() {
            Err(hold) => Some(hold),
            Ok(taken) if taken < LOCK_DIRS.len() => None,
            Ok(_) => Some(all_busy(LOCK_DIRS.len() as u64)),
        }
    }

    fn every_slot_busy(&self) -> bool {
        self.taken().is_ok_and(|taken| taken >= LOCK_DIRS.len())
    }

    fn take(&self, holder: &str) -> Result<Option<(PathBuf, String)>, TakeError> {
        self.take_on(holder, None, &self.disk, true)
    }

    /// These slots count no runs, so `cap` takes nothing more here: the service's own check of
    /// [`Slots::live`] holds before it. They read no memory pressure, so `own_live` changes
    /// nothing.
    fn take_on(
        &self,
        holder: &str,
        _cap: Option<u32>,
        volume: &Path,
        _own_live: bool,
    ) -> Result<Option<(PathBuf, String)>, TakeError> {
        if !heavy_run::valid_name(holder) {
            return Err(TakeError::Refused(format!(
                "{holder:?} cannot name a lock's holder"
            )));
        }
        // The service reads the hold again and shows it, so a hold that set since its check
        // takes nothing here.
        if self.admission_hold_on(volume).is_some() {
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

    fn search_line(
        &self,
        owns: &dyn Fn(&str) -> bool,
    ) -> Result<Option<(PathBuf, String)>, SearchError> {
        self.search_in(&self.dirs(), owns)
    }

    fn gate_past_limit(&self) -> Option<GatePastLimit> {
        self.gate_note()
    }

    fn gate_past_limit_news(&self) -> Option<GatePastLimit> {
        self.gate_news()
    }

    fn count(&self) -> Option<usize> {
        Some(LOCK_DIRS.len())
    }

    fn standing(&self) -> Option<StandingRead> {
        Some(self.standing_in(&self.dirs(), &RealProcTable))
    }

    fn look(&self, name: &str) -> LockLookRead {
        self.look_in(&self.dirs(), name, &RealProcTable)
    }

    fn free_looked(&self, look: &LockLook) -> LockFreed {
        self.free_looked_in(&self.dirs(), look)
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
        self.search_in(dirs, owns).map_err(|e| e.why)
    }

    /// [`LockSlots::find_in`], whose error names every lock folder that stopped the search; a
    /// volume that is not ready names none.
    pub(super) fn search_in(
        &self,
        dirs: &[PathBuf],
        owns: &dyn Fn(&str) -> bool,
    ) -> Result<Option<(PathBuf, String)>, SearchError> {
        let not_ready = |doubt: Doubt| SearchError::unnamed(doubt.named());
        self.volume_ready().map_err(not_ready)?;
        let mut unknown = Vec::new();
        let mut folders = Vec::new();
        for slot in dirs {
            let holder = slot.join(HOLDER_FILE);
            let stopped = match fs::read_to_string(&holder) {
                Ok(found) if owns(&found) => return Ok(Some((slot.clone(), found))),
                Ok(_) => None,
                Err(e) if e.kind() == ErrorKind::NotFound => match fs::symlink_metadata(slot) {
                    // A take cut off before its holder file may be the one sought.
                    Ok(_) => Some(format!(
                        "the lock folder {} stands with no holder file, so whose it is cannot be \
                         told",
                        slot.display()
                    )),
                    Err(e) if e.kind() == ErrorKind::NotFound => None,
                    Err(e) => Some(format!("cannot read {}: {e}", slot.display())),
                },
                Err(e) => Some(format!("cannot read {}: {e}", holder.display())),
            };
            if let Some(why) = stopped {
                unknown.push(why);
                folders.push(slot.clone());
            }
        }
        if !unknown.is_empty() {
            return Err(SearchError {
                why: format!(
                    "no readable lock carries the line, and the search is not complete: {}",
                    unknown.join("; ")
                ),
                folders,
            });
        }
        // A volume that went away during the reads also reads as no lock.
        self.volume_ready().map_err(not_ready)?;
        Ok(None)
    }

    /// Every folder of `dirs` that stands, as [`Slots::standing`] gives it: its holder file's
    /// text, or that it has none or cannot be read, that file's modified time through the gate
    /// clock, and, for one of heavy-run's own lock folders, what heavy-run's rule reads of its line
    /// against `table`. A folder that cannot be told standing or gone, or a volume not ready, makes
    /// the read not whole, so no sighting is dropped on it.
    pub(super) fn standing_in(&self, dirs: &[PathBuf], table: &dyn ProcTable) -> StandingRead {
        if let Err(doubt) = self.volume_ready() {
            return StandingRead {
                folders: Vec::new(),
                whole: Err(doubt.named()),
            };
        }
        let mut folders = Vec::new();
        let mut unknown = Vec::new();
        for slot in dirs {
            match fs::symlink_metadata(slot) {
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => {
                    unknown.push(format!("cannot read {}: {e}", slot.display()));
                    continue;
                }
            }
            let file = slot.join(HOLDER_FILE);
            let holder = match fs::read_to_string(&file) {
                Ok(text) => HolderRead::Line(text),
                Err(e) if e.kind() == ErrorKind::NotFound => HolderRead::NoHolder,
                Err(e) => HolderRead::Unreadable(format!("cannot read {}: {e}", file.display())),
            };
            let modified = match holder {
                HolderRead::NoHolder => None,
                HolderRead::Line(_) | HolderRead::Unreadable(_) => {
                    (self.gate_clock.modified)(&file).ok().map(unix_secs)
                }
            };
            let old_route = slot
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| LOCK_DIRS.contains(&name))
                .then(|| old_route_verdict(&holder, table));
            folders.push(Standing {
                slot: slot.clone(),
                holder,
                modified,
                old_route,
            });
        }
        let whole = if unknown.is_empty() {
            self.volume_ready().map_err(|doubt| doubt.named())
        } else {
            Err(unknown.join("; "))
        };
        StandingRead { folders, whole }
    }

    /// The folder of `dirs` named `name`, as [`Slots::look`] gives it: its folder id, the one
    /// file it holds with that file's exact text and its modified time through the gate clock, or
    /// that it holds nothing, and, for one of heavy-run's own lock folders, what heavy-run's rule
    /// reads of that text against `table`. Any other content is refused with a list of what is
    /// there, and so is a folder that changed while it was read.
    pub(super) fn look_in(
        &self,
        dirs: &[PathBuf],
        name: &str,
        table: &dyn ProcTable,
    ) -> LockLookRead {
        let Some(slot) = dirs
            .iter()
            .find(|dir| dir.file_name().is_some_and(|found| found == name))
        else {
            return LockLookRead::NotKnown;
        };
        if let Err(doubt) = self.volume_ready() {
            return LockLookRead::Refused(doubt.named());
        }
        match fs::symlink_metadata(slot) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return LockLookRead::Refused(format!(
                    "{} is not a folder of its own (a link or a file stands there); a person must \
                     check it",
                    slot.display()
                ));
            }
            Err(e) if e.kind() == ErrorKind::NotFound => return LockLookRead::Gone,
            Err(e) => return LockLookRead::Refused(format!("cannot read {}: {e}", slot.display())),
        }
        let Some(folder) = heavy_run::folder_id(slot) else {
            if fs::symlink_metadata(slot).is_err_and(|e| e.kind() == ErrorKind::NotFound) {
                return LockLookRead::Gone;
            }
            return LockLookRead::Refused(format!(
                "{} gives no folder identity, so a free could not tell it from a folder made \
                 again in its place",
                slot.display()
            ));
        };
        let names = match names_in(slot) {
            Ok(names) => names,
            Err(e) if e.kind() == ErrorKind::NotFound => return LockLookRead::Gone,
            Err(e) => return LockLookRead::Refused(format!("listing {}: {e}", slot.display())),
        };
        let read = |file: &str| -> Result<(String, Option<u64>), String> {
            let path = slot.join(file);
            let text = fs::read_to_string(&path).map_err(|e| {
                if e.kind() == ErrorKind::NotFound {
                    format!(
                        "{} changed while it was read; nothing was removed",
                        slot.display()
                    )
                } else {
                    format!("cannot read {}: {e}", path.display())
                }
            })?;
            let modified = (self.gate_clock.modified)(&path).ok().map(unix_secs);
            Ok((text, modified))
        };
        let shape = match names.as_slice() {
            [] => Ok((LockContent::Empty, None)),
            [one] if one == HOLDER_FILE => {
                read(one.as_str()).map(|(text, modified)| (LockContent::Holder(text), modified))
            }
            [one] if one == HOLDER_TEMP => {
                read(one.as_str()).map(|(text, modified)| (LockContent::Part(text), modified))
            }
            [one] if is_freeing(one) => read(one.as_str()).map(|(text, modified)| {
                let name = one.clone();
                (LockContent::Freeing { name, text }, modified)
            }),
            _ => Err(format!(
                "{} holds {}; free-lock frees only a folder that holds nothing, or one file alone: \
                 {HOLDER_FILE}, {HOLDER_TEMP} or {FREEING}<token>; a person must check it",
                slot.display(),
                names.join(", ")
            )),
        };
        let (content, modified) = match shape {
            Ok(shape) => shape,
            Err(why) => return LockLookRead::Refused(why),
        };
        if heavy_run::folder_id(slot) != Some(folder) || names_in(slot).ok() != Some(names) {
            return LockLookRead::Refused(format!(
                "{} changed while it was read; nothing was removed",
                slot.display()
            ));
        }
        let old_route = is_old_route(slot).then(|| match content.file() {
            Some((_, text)) => old_route_verdict(&HolderRead::Line(text.to_string()), table),
            None => OldRouteVerdict::Unproven("it holds no file".to_string()),
        });
        LockLookRead::Found(LockLook {
            slot: slot.clone(),
            folder,
            content,
            modified,
            old_route,
        })
    }

    /// Frees the folder `look` found, one of `dirs`, as [`Slots::free_looked`] says: a holder file
    /// through heavy-run's own free, which moves it aside and compares it again; a half-made
    /// folder's one file only while it still reads the looked-at bytes, then the folder, which a
    /// remove refuses while anything else is inside. Each step checks the folder id the look read.
    pub(super) fn free_looked_in(&self, dirs: &[PathBuf], look: &LockLook) -> LockFreed {
        if !dirs.contains(&look.slot) {
            return LockFreed::Failed(format!(
                "{} is not one of the lock folders under the lock root {}",
                look.slot.display(),
                self.lock_root.display()
            ));
        }
        if let Err(doubt) = self.volume_ready() {
            return LockFreed::Failed(doubt.named());
        }
        let slot = &look.slot;
        match &look.content {
            LockContent::Holder(text) => match heavy_run::free(slot, text, look.folder) {
                Freed::Removed => LockFreed::Removed,
                Freed::Changed => LockFreed::Changed,
                Freed::Failed(why) => LockFreed::Failed(why),
            },
            LockContent::Part(text) => free_half(slot, HOLDER_TEMP, text, look.folder, &self.ops),
            LockContent::Freeing { name, text } => {
                free_half(slot, name, text, look.folder, &self.ops)
            }
            LockContent::Empty => free_empty(slot, look.folder, None, &self.ops),
        }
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

/// What heavy-run's own rule reads of `holder`, one of its own lock folders' holder files, against
/// `table`. A folder with no holder line is never proven live or ended.
fn old_route_verdict(holder: &HolderRead, table: &dyn ProcTable) -> OldRouteVerdict {
    match holder {
        HolderRead::Line(text) => match heavy_run::judge(text, table) {
            Verdict::Live => OldRouteVerdict::Live,
            Verdict::Ended => OldRouteVerdict::Ended,
            Verdict::Idle(why) | Verdict::Unsure(why) => OldRouteVerdict::Unproven(why),
            Verdict::Service(pid) => OldRouteVerdict::Unproven(format!(
                "a run service's line whose process {pid} is gone, while its run may still build"
            )),
        },
        HolderRead::NoHolder => OldRouteVerdict::Unproven("it has no holder file".to_string()),
        HolderRead::Unreadable(why) => OldRouteVerdict::Unproven(why.clone()),
    }
}

/// The start of the name of a holder file heavy-run's free moved aside; 16 hex digits follow.
const FREEING: &str = "holder.freeing-";

/// Whether `name` is a holder file heavy-run's free moved aside: [`FREEING`] and a 16-digit
/// lowercase hex token.
fn is_freeing(name: &str) -> bool {
    name.strip_prefix(FREEING).is_some_and(|token| {
        token.len() == 16
            && token
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// Whether `slot` is one of heavy-run's own lock folders.
fn is_old_route(slot: &Path) -> bool {
    slot.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| LOCK_DIRS.contains(&name))
}

/// The names in the folder `dir`, in order.
fn names_in(dir: &Path) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir)? {
        names.push(entry?.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    Ok(names)
}

/// Frees the half-made lock folder `slot`, still the folder `folder`, whose one file `name` still
/// reads exactly `text`: that file, then the folder through `ops`. Anything changed removes
/// nothing.
fn free_half(
    slot: &Path,
    name: &str,
    text: &str,
    folder: heavy_run::FolderId,
    ops: &LockOps,
) -> LockFreed {
    if heavy_run::folder_id(slot) != Some(folder) {
        return LockFreed::Changed;
    }
    match names_in(slot) {
        Ok(names) if names == [name] => {}
        Ok(_) => return LockFreed::Changed,
        Err(e) if e.kind() == ErrorKind::NotFound => return LockFreed::Changed,
        Err(e) => return LockFreed::Failed(format!("listing {}: {e}", slot.display())),
    }
    let file = slot.join(name);
    match fs::read(&file) {
        Ok(found) if found == text.as_bytes() => {}
        Ok(_) => return LockFreed::Changed,
        Err(e) if e.kind() == ErrorKind::NotFound => return LockFreed::Changed,
        Err(e) => return LockFreed::Failed(format!("reading {}: {e}", file.display())),
    }
    if heavy_run::folder_id(slot) != Some(folder) {
        return LockFreed::Changed;
    }
    match fs::remove_file(&file) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => return LockFreed::Changed,
        Err(e) => return LockFreed::Failed(format!("removing {}: {e}", file.display())),
    }
    free_empty(slot, folder, Some(&file), ops)
}

/// Removes the lock folder `slot` while it is still the folder `folder` and empty, after `removed`,
/// its one file, when a half-made folder held one, through `ops`' folder remove. Once that file
/// is gone the folder stays only on a failure, which says so; a folder another remover took first
/// is gone, as freed.
fn free_empty(
    slot: &Path,
    folder: heavy_run::FolderId,
    removed: Option<&Path>,
    ops: &LockOps,
) -> LockFreed {
    let after = |why: String| match removed {
        Some(file) => LockFreed::Failed(format!(
            "{} was removed, but {why}, so the folder stays",
            file.display()
        )),
        None => LockFreed::Changed,
    };
    if heavy_run::folder_id(slot) != Some(folder) {
        // Another remover took the folder after its one file was removed here: the lock is gone.
        let taken = matches!(fs::symlink_metadata(slot), Err(e) if e.kind() == ErrorKind::NotFound);
        if removed.is_some() && taken {
            return LockFreed::Removed;
        }
        return after(format!(
            "{} is no longer the folder that was read",
            slot.display()
        ));
    }
    match (ops.remove_dir)(slot) {
        Ok(()) => {
            heavy_run::sync_root_after_removal(slot, heavy_run::sync_dir);
            LockFreed::Removed
        }
        // Another free removed it first: with its one file removed here, the lock is gone.
        Err(e) if e.kind() == ErrorKind::NotFound => match removed {
            Some(_) => LockFreed::Removed,
            None => LockFreed::Changed,
        },
        Err(e) if e.kind() == ErrorKind::DirectoryNotEmpty => after(format!(
            "{} holds something written since the look",
            slot.display()
        )),
        Err(e) => match removed {
            Some(_) => after(format!("removing {}: {e}", slot.display())),
            None => LockFreed::Failed(format!("removing {}: {e}", slot.display())),
        },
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

/// The words before and after the count in the hold of slots that are all taken.
const ALL_BUSY: (&str, &str) = ("all ", " slots busy");

/// The hold of slots whose every one of `count` slots is taken. The lock slots and the measured
/// slots both build it here, so [`is_all_busy`] recognises exactly what they say.
pub(super) fn all_busy(count: u64) -> Hold {
    let (head, tail) = ALL_BUSY;
    Hold::new(format!("{head}{count}{tail}"))
}

/// Whether `hold` is the slots' own word that every slot is busy, as [`all_busy`] builds it.
/// The service bounds unread slot claims only while it holds, so it reads the same words the
/// slots write.
pub(super) fn is_all_busy(hold: &Hold) -> bool {
    let (head, tail) = ALL_BUSY;
    hold.reason
        .strip_prefix(head)
        .and_then(|rest| rest.strip_suffix(tail))
        .is_some_and(|count| !count.is_empty() && count.bytes().all(|b| b.is_ascii_digit()))
}

/// A hold for a check that failed with `e`: fixed words for every session, the system error for
/// the operator's audit.
pub(super) fn failed_check(what: &str, why: &str, e: &io::Error) -> Hold {
    Hold::with_detail(held(what, why), e.to_string())
}

fn unreadable(e: &io::Error) -> Why {
    (UNREADABLE, Some(e.to_string()))
}

/// Every session's list and wait lines show this text, which names the build volume `volume` by
/// its folder name alone: the measured free space would be a bound on the floor, which is the
/// service's setting, so only the operator's audit keeps it.
fn below_floor(volume: &Path, free: u64) -> Hold {
    Hold::with_detail(floor_reason(volume), format!("{} GiB free", free / GIB))
}

/// The words before and after the volume's name in the hold of a build volume under the floor.
const BELOW_FLOOR: (&str, &str) = (
    "free space on the build volume ",
    " is below the service's floor",
);

/// The reason of the hold of a build volume `volume` under the floor: its folder name, never
/// its path.
pub(super) fn floor_reason(volume: &Path) -> String {
    let (head, tail) = BELOW_FLOOR;
    format!("{head}{}{tail}", volume_name(volume))
}

/// Whether `hold` is a build volume's floor hold, as [`floor_reason`] builds it.
pub(super) fn is_below_floor(hold: &Hold) -> bool {
    let (head, tail) = BELOW_FLOOR;
    hold.reason
        .strip_prefix(head)
        .and_then(|rest| rest.strip_suffix(tail))
        .is_some_and(|name| !name.is_empty())
}

/// The build volume `volume` as every session's hold names it: its folder name, or its whole
/// path when it has none.
fn volume_name(volume: &Path) -> String {
    volume.file_name().map_or_else(
        || volume.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// The modified time of the file at `path`, not following a symbolic link.
fn modified_of(path: &Path) -> io::Result<SystemTime> {
    fs::symlink_metadata(path)?.modified()
}

/// `at` in whole seconds since the epoch; a time before it reads 0.
fn unix_secs(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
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

    #[test]
    fn the_slots_count_every_lock_folder() {
        let p = place();
        assert_eq!(slots(&p).count(), Some(LOCK_DIRS.len()));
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
    fn the_hold_of_every_slot_taken_is_the_one_the_service_recognises_as_all_busy() {
        let p = place();
        let s = slots(&p);
        let dirs = s.dirs();
        held_by(&dirs[0], "other pid=1 token=x\n");
        let (b, b_line) = s.take("bo run=r2").unwrap().unwrap();
        let hold = s.hold().expect("every slot is taken");
        assert!(is_all_busy(&hold), "{hold:?}");
        assert_eq!(hold, all_busy(LOCK_DIRS.len() as u64));

        s.release(&b, &b_line).unwrap();
        assert_eq!(s.hold(), None, "one slot is free");
        assert!(!is_all_busy(&Hold::new(GATE_ON)));
        assert!(!is_all_busy(&Hold::new("all  slots busy")));
        assert!(!is_all_busy(&Hold::new("all 2 slots busy; more")));
        assert!(!is_all_busy(&below_floor(Path::new("/Volumes/disk"), 0)));
        assert!(is_below_floor(&below_floor(Path::new("/Volumes/disk"), 0)));
        assert!(!is_below_floor(&Hold::new(GATE_ON)));
        assert!(!is_below_floor(&hold));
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

    /// The unix second the fake clock below reads; each test that drives it owns its own.
    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    #[test]
    fn the_gate_marker_holds_until_its_limit_then_lifts_and_a_fresh_marker_holds_again() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NOW: AtomicU64 = AtomicU64::new(0);
        static MODIFIED: AtomicU64 = AtomicU64::new(0);
        fn now() -> SystemTime {
            at(NOW.load(Ordering::SeqCst))
        }
        fn modified(_: &Path) -> io::Result<SystemTime> {
            Ok(at(MODIFIED.load(Ordering::SeqCst)))
        }
        let p = place();
        let s = slots(&p).with_gate_clock(GateClock { now, modified });
        let limit = p.config.gate_marker_limit_secs();
        assert_eq!(
            limit,
            crate::heavy_queue::config::DEFAULT_GATE_MARKER_LIMIT_SECS
        );
        fs::write(&p.marker, "").unwrap();
        let first = 1_000_000;
        MODIFIED.store(first, Ordering::SeqCst);
        NOW.store(first + limit - 1, Ordering::SeqCst);
        assert_eq!(
            hold_of(&p, &s).as_deref(),
            Some(GATE_ON),
            "one second before"
        );
        assert_eq!(s.take("ada run=r1"), Ok(None));
        assert_eq!(s.gate_note(), None);
        assert_eq!(s.gate_news(), None, "no audit while it holds");

        NOW.store(first + limit, Ordering::SeqCst);
        assert_eq!(hold_of(&p, &s), None, "lifted at the limit");
        let past = GatePastLimit {
            path: p.marker.clone(),
            modified: Some(first),
            clock: GateAgeClock::Modified,
            since: first,
            age_secs: limit,
            limit_secs: limit,
        };
        assert_eq!(s.gate_note(), Some(past.clone()));
        assert_eq!(s.gate_news(), Some(past.clone()), "the first look is news");
        assert_eq!(s.gate_news(), None, "once per marker instance");
        assert_eq!(s.clone().gate_news(), None, "a clone shares what was told");
        NOW.store(first + limit + 600, Ordering::SeqCst);
        assert_eq!(s.gate_news(), None, "a later tick tells it no more");
        assert!(s.gate_note().is_some(), "the list still says it");
        assert!(p.marker.exists(), "the marker stays");
        let (slot, line) = s.take("ada run=r1").unwrap().unwrap();
        s.release(&slot, &line).unwrap();

        let fields = past.fields();
        assert_eq!(fields["marker"], p.marker.display().to_string());
        assert_eq!(fields["modified"], first);
        assert_eq!(fields["clock"], "modified");
        assert_eq!(fields["since"], first);
        assert_eq!(fields["age_secs"], limit);
        assert_eq!(fields["limit_secs"], limit);
        let named = past.named();
        assert!(named.contains(p.marker.to_str().unwrap()), "{named}");
        assert!(named.contains("no longer holds"), "{named}");
        assert!(!past.shown().contains(p.root.to_str().unwrap()));

        let fresh = first + limit + 600;
        MODIFIED.store(fresh, Ordering::SeqCst);
        assert_eq!(
            hold_of(&p, &s).as_deref(),
            Some(GATE_ON),
            "a fresh marker holds"
        );
        assert_eq!(s.gate_news(), None);
        NOW.store(fresh + limit, Ordering::SeqCst);
        assert_eq!(hold_of(&p, &s), None);
        let news = s.gate_news().unwrap();
        assert_eq!(
            (news.modified, news.age_secs),
            (Some(fresh), limit),
            "its own clock"
        );
        assert_eq!(s.gate_news(), None);
    }

    #[test]
    fn a_gate_marker_whose_age_cannot_be_read_holds_for_the_limit_from_its_first_sighting() {
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        static NOW: AtomicU64 = AtomicU64::new(0);
        static MODIFIED: AtomicU64 = AtomicU64::new(0);
        static FAIL: AtomicBool = AtomicBool::new(true);
        fn now() -> SystemTime {
            at(NOW.load(Ordering::SeqCst))
        }
        fn modified(_: &Path) -> io::Result<SystemTime> {
            if FAIL.load(Ordering::SeqCst) {
                return Err(io::Error::other("made-up mtime failure"));
            }
            Ok(at(MODIFIED.load(Ordering::SeqCst)))
        }
        let p = place();
        let s = slots(&p).with_gate_clock(GateClock { now, modified });
        let limit = p.config.gate_marker_limit_secs();
        fs::write(&p.marker, "").unwrap();
        let first = 1_000_000;
        NOW.store(first, Ordering::SeqCst);
        let reason = hold_of(&p, &s).unwrap();
        assert!(reason.contains("age cannot be read"), "{reason}");
        let detail = s.hold().unwrap().detail.unwrap();
        assert!(detail.contains("made-up mtime failure"), "{detail}");
        assert!(detail.contains(&first.to_string()), "{detail}");
        assert_eq!(s.take("ada run=r1"), Ok(None));
        assert_eq!((s.gate_note(), s.gate_news()), (None, None));

        NOW.store(first + limit - 1, Ordering::SeqCst);
        assert!(hold_of(&p, &s).is_some(), "one second before the limit");
        assert_eq!((s.gate_note(), s.gate_news()), (None, None));

        NOW.store(first + limit, Ordering::SeqCst);
        assert_eq!(hold_of(&p, &s), None, "lifted at the limit from first seen");
        let past = GatePastLimit {
            path: p.marker.clone(),
            modified: None,
            clock: GateAgeClock::FirstSeenUnreadable,
            since: first,
            age_secs: limit,
            limit_secs: limit,
        };
        assert_eq!(s.gate_note(), Some(past.clone()));
        assert_eq!(s.gate_news(), Some(past.clone()), "the first look is news");
        assert_eq!(s.gate_news(), None, "once per marker instance");
        assert_eq!(s.clone().gate_news(), None, "a clone shares what was told");
        let fields = past.fields();
        assert_eq!(fields["clock"], "first-seen-age-unreadable");
        assert_eq!(fields["since"], first);
        assert_eq!(fields["modified"], Value::Null);
        let named = past.named();
        assert!(named.contains("cannot be read"), "{named}");
        let (slot, line) = s.take("ada run=r1").unwrap().unwrap();
        s.release(&slot, &line).unwrap();

        // Its age read again, and young, it holds by its own modified time.
        let readable = first + limit + 10;
        NOW.store(readable, Ordering::SeqCst);
        MODIFIED.store(readable - 1, Ordering::SeqCst);
        FAIL.store(false, Ordering::SeqCst);
        assert_eq!(hold_of(&p, &s).as_deref(), Some(GATE_ON), "the normal rule");
        assert_eq!(s.gate_news(), None);

        // Unreadable once more, its count starts again from this sighting.
        FAIL.store(true, Ordering::SeqCst);
        let again = readable + 1;
        NOW.store(again, Ordering::SeqCst);
        assert!(hold_of(&p, &s).is_some(), "a new count");
        NOW.store(again + limit - 1, Ordering::SeqCst);
        assert!(hold_of(&p, &s).is_some(), "one second before its own limit");
        NOW.store(again + limit, Ordering::SeqCst);
        assert_eq!(hold_of(&p, &s), None);
        let news = s.gate_news().unwrap();
        assert_eq!((news.since, news.age_secs), (again, limit), "its own count");
        assert_eq!(s.gate_news(), None);

        // A marker that goes and comes back starts its count again too.
        fs::remove_file(&p.marker).unwrap();
        assert_eq!(hold_of(&p, &s), None);
        fs::write(&p.marker, "").unwrap();
        let back = again + limit + 5;
        NOW.store(back, Ordering::SeqCst);
        assert!(hold_of(&p, &s).is_some(), "a marker back holds again");
        NOW.store(back + limit - 1, Ordering::SeqCst);
        assert!(hold_of(&p, &s).is_some());
        NOW.store(back + limit, Ordering::SeqCst);
        assert_eq!(hold_of(&p, &s), None);
        assert_eq!(s.gate_news().map(|past| past.since), Some(back));
        assert_eq!(s.gate_news(), None);
    }

    #[test]
    fn a_gate_marker_modified_in_the_future_holds_for_the_limit_from_its_first_sighting() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NOW: AtomicU64 = AtomicU64::new(0);
        static MODIFIED: AtomicU64 = AtomicU64::new(0);
        fn now() -> SystemTime {
            at(NOW.load(Ordering::SeqCst))
        }
        fn modified(_: &Path) -> io::Result<SystemTime> {
            Ok(at(MODIFIED.load(Ordering::SeqCst)))
        }
        let p = place();
        let s = slots(&p).with_gate_clock(GateClock { now, modified });
        let limit = p.config.gate_marker_limit_secs();
        fs::write(&p.marker, "").unwrap();
        let first = 1_000_000;
        let far = first + 100 * limit;
        MODIFIED.store(far, Ordering::SeqCst);
        NOW.store(first, Ordering::SeqCst);
        let reason = hold_of(&p, &s).unwrap();
        assert!(reason.contains("modified time in the future"), "{reason}");
        let detail = s.hold().unwrap().detail.unwrap();
        assert!(detail.contains(&far.to_string()), "{detail}");
        assert_eq!(s.take("ada run=r1"), Ok(None));
        assert_eq!((s.gate_note(), s.gate_news()), (None, None));

        // A later time still in the future is not a fresh clock: the count goes on.
        NOW.store(first + 1, Ordering::SeqCst);
        MODIFIED.store(far + 1, Ordering::SeqCst);
        assert!(hold_of(&p, &s).is_some());
        NOW.store(first + limit - 1, Ordering::SeqCst);
        assert!(hold_of(&p, &s).is_some(), "one second before the limit");
        assert_eq!((s.gate_note(), s.gate_news()), (None, None));

        NOW.store(first + limit, Ordering::SeqCst);
        assert_eq!(
            hold_of(&p, &s),
            None,
            "lifted at first seen + limit, not at modified + limit"
        );
        let past = GatePastLimit {
            path: p.marker.clone(),
            modified: Some(far + 1),
            clock: GateAgeClock::FirstSeenInFuture,
            since: first,
            age_secs: limit,
            limit_secs: limit,
        };
        assert_eq!(s.gate_note(), Some(past.clone()));
        assert_eq!(s.gate_news(), Some(past.clone()), "the first look is news");
        assert_eq!(s.gate_news(), None, "once per marker instance");
        assert_eq!(past.fields()["clock"], "first-seen-modified-in-future");
        assert_eq!(past.fields()["modified"], far + 1);
        let named = past.named();
        assert!(named.contains("in the future"), "{named}");
        let (slot, line) = s.take("ada run=r1").unwrap().unwrap();
        s.release(&slot, &line).unwrap();

        // Once its modified time comes, its age is readable and it holds by the normal rule.
        NOW.store(far + 1, Ordering::SeqCst);
        assert_eq!(hold_of(&p, &s).as_deref(), Some(GATE_ON), "the normal rule");
        NOW.store(far + limit, Ordering::SeqCst);
        assert_eq!(hold_of(&p, &s).as_deref(), Some(GATE_ON));
        assert_eq!(s.gate_news(), None);
        NOW.store(far + 1 + limit, Ordering::SeqCst);
        assert_eq!(hold_of(&p, &s), None);
        let news = s.gate_news().unwrap();
        assert_eq!((news.clock, news.since), (GateAgeClock::Modified, far + 1));
        assert_eq!(s.gate_news(), None);
    }

    #[test]
    fn the_system_clock_reads_the_marker_files_own_modified_time() {
        let p = place();
        let s = slots(&p);
        let limit = Duration::from_secs(p.config.gate_marker_limit_secs());
        fs::write(&p.marker, "").unwrap();
        let file = fs::File::options().write(true).open(&p.marker).unwrap();
        let old = SystemTime::now() - limit - Duration::from_secs(60);
        file.set_modified(old).unwrap();
        assert_eq!(hold_of(&p, &s), None, "an old marker no longer holds");
        assert_eq!(
            s.gate_note().and_then(|past| past.modified),
            Some(unix_secs(old))
        );
        file.set_modified(SystemTime::now()).unwrap();
        assert_eq!(
            hold_of(&p, &s).as_deref(),
            Some(GATE_ON),
            "a young one holds"
        );
        file.set_modified(SystemTime::now() + Duration::from_secs(3600))
            .unwrap();
        let reason = hold_of(&p, &s).unwrap();
        assert!(reason.contains("in the future"), "{reason}");
    }

    #[test]
    fn an_unreadable_gate_marker_holds_admission_and_takes_nothing() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NOW: AtomicU64 = AtomicU64::new(0);
        fn now() -> SystemTime {
            at(NOW.load(Ordering::SeqCst))
        }
        let p = place();
        let s = slots(&p);
        let gate = p.root.join("gate");
        fs::create_dir(&gate).unwrap();
        let mut config = p.config.clone();
        config.gate_marker = gate.join("gate-e2e-running");
        let s2 = LockSlots::new(&config, p.locks.clone())
            .with_probe(probe(plenty))
            .with_gate_clock(GateClock {
                now,
                modified: modified_of,
            });
        let limit = p.config.gate_marker_limit_secs();
        let first = 1_000_000;
        NOW.store(first, Ordering::SeqCst);
        let _guard = Unreadable::new(&gate);
        let reason = hold_of(&p, &s2).unwrap();
        assert!(reason.contains("gate's marker cannot be read"), "{reason}");
        assert_eq!(s2.take("ada run=r1"), Ok(None));
        assert_eq!(hold_of(&p, &s), None, "the other marker's place admits");

        // It still cannot be read, and it holds for the limit from its first sighting only.
        NOW.store(first + limit - 1, Ordering::SeqCst);
        assert!(hold_of(&p, &s2).is_some(), "one second before the limit");
        assert_eq!(s2.gate_news(), None);
        NOW.store(first + limit, Ordering::SeqCst);
        assert_eq!(
            hold_of(&p, &s2),
            None,
            "lifted at the limit from first seen"
        );
        let news = s2.gate_news().unwrap();
        assert_eq!(
            (news.clock, news.since, news.modified),
            (GateAgeClock::FirstSeenUnreadable, first, None)
        );
        assert_eq!(s2.gate_news(), None, "once per marker instance");
    }

    #[test]
    fn a_gate_marker_between_unreadable_and_future_keeps_its_first_sighting() {
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        static NOW: AtomicU64 = AtomicU64::new(0);
        static MODIFIED: AtomicU64 = AtomicU64::new(0);
        static FAIL: AtomicBool = AtomicBool::new(false);
        fn now() -> SystemTime {
            at(NOW.load(Ordering::SeqCst))
        }
        fn modified(_: &Path) -> io::Result<SystemTime> {
            if FAIL.load(Ordering::SeqCst) {
                return Err(io::Error::other("made-up mtime failure"));
            }
            Ok(at(MODIFIED.load(Ordering::SeqCst)))
        }
        let p = place();
        let s = slots(&p).with_gate_clock(GateClock { now, modified });
        let limit = p.config.gate_marker_limit_secs();
        fs::write(&p.marker, "").unwrap();
        let first = 1_000_000;
        MODIFIED.store(first + 100 * limit, Ordering::SeqCst);
        NOW.store(first, Ordering::SeqCst);
        assert!(hold_of(&p, &s).is_some(), "in the future");
        for (step, fail) in [(1, true), (2, false), (limit - 1, true)] {
            FAIL.store(fail, Ordering::SeqCst);
            NOW.store(first + step, Ordering::SeqCst);
            assert!(
                hold_of(&p, &s).is_some(),
                "a switch at +{step}s keeps the count"
            );
        }
        assert_eq!(s.gate_news(), None);

        NOW.store(first + limit, Ordering::SeqCst);
        assert_eq!(
            hold_of(&p, &s),
            None,
            "lifted at the limit from the first sighting"
        );
        let news = s.gate_news().unwrap();
        assert_eq!(
            (news.clock, news.since),
            (GateAgeClock::FirstSeenUnreadable, first)
        );
        FAIL.store(false, Ordering::SeqCst);
        assert_eq!(hold_of(&p, &s), None);
        assert_eq!(s.gate_news(), None, "a switch of clock is not told again");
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
        let name = p.disk.file_name().unwrap().to_string_lossy();
        assert!(
            reason.starts_with(&format!("the build volume {name} is not mounted")),
            "{reason}"
        );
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
            "free space on the build volume disk is below the service's floor"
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

    /// Free space as each build volume reads it: the second volume, `gate`, one byte short of
    /// the floor; every other volume plenty.
    fn gate_scarce(path: &Path) -> io::Result<u64> {
        if path.ends_with("gate") {
            scarce(path)
        } else {
            plenty(path)
        }
    }

    /// `disk` and `gate` read as mounted volumes of their own, the lock root as `disk`'s, and a
    /// folder `plain` as the boot disk, as a volume's path does while the volume is away.
    fn two_mounted(path: &Path) -> io::Result<u64> {
        Ok(if path.ends_with("gate") {
            3
        } else {
            mounted(path)?
        })
    }

    #[test]
    fn the_floor_and_the_mount_are_judged_on_the_runs_own_build_volume() {
        let p = place();
        let gate = p.root.join("gate");
        let plain = p.root.join("plain");
        fs::create_dir(&gate).unwrap();
        fs::create_dir(&plain).unwrap();
        let s = slots(&p).with_probe(Probe {
            free_bytes: gate_scarce,
            device: two_mounted,
        });
        let floor = "free space on the build volume gate is below the service's floor";
        for (volume, held) in [
            (&p.disk, None),
            (&gate, Some(floor)),
            (&plain, Some("the build volume plain is not mounted")),
        ] {
            let reason = s.hold_on(volume, false).map(|hold| hold.reason);
            match held {
                None => assert_eq!(reason, None, "{}", volume.display()),
                Some(words) => assert!(
                    reason.as_deref().is_some_and(|r| r.starts_with(words)),
                    "{}: {reason:?}",
                    volume.display()
                ),
            }
            let taken = s.take_on("ada run=r1", None, volume, false).unwrap();
            assert_eq!(taken.is_some(), held.is_none(), "{}", volume.display());
            if let Some((slot, line)) = taken {
                s.release(&slot, &line).unwrap();
            }
            assert_eq!(fs::read_dir(&p.locks).unwrap().count(), 0);
        }
        // The plain hold and take judge `disk`, which has room.
        assert_eq!(s.hold(), None);
        let (slot, line) = s.take("ada run=r1").unwrap().unwrap();
        s.release(&slot, &line).unwrap();
    }

    thread_local! {
        /// Every volume a free-space read of this test thread asked for, in order.
        static FREE_READS: std::cell::RefCell<Vec<PathBuf>> = const {
            std::cell::RefCell::new(Vec::new())
        };
    }

    /// `disk` one byte short of the floor, every other volume plenty; each read is noted in
    /// [`FREE_READS`].
    fn disk_scarce_noted(path: &Path) -> io::Result<u64> {
        FREE_READS.with(|reads| reads.borrow_mut().push(path.to_path_buf()));
        if path.ends_with("disk") {
            scarce(path)
        } else {
            plenty(path)
        }
    }

    /// The volumes the free-space reads of this thread asked for since the last call.
    fn free_reads() -> Vec<PathBuf> {
        FREE_READS.with(|reads| std::mem::take(&mut *reads.borrow_mut()))
    }

    #[test]
    fn the_floor_on_disk_holds_a_run_on_every_volume_and_disk_is_read_once() {
        let p = place();
        let gate = p.root.join("gate");
        fs::create_dir(&gate).unwrap();
        let s = slots(&p).with_probe(Probe {
            free_bytes: disk_scarce_noted,
            device: two_mounted,
        });
        let floor = "free space on the build volume disk is below the service's floor";
        for (volume, reads) in [(&p.disk, 1), (&gate, 1)] {
            free_reads();
            let hold = s.hold_on(volume, false).unwrap();
            assert_eq!(hold.reason, floor, "{}", volume.display());
            assert_eq!(
                free_reads(),
                vec![p.disk.clone(); reads],
                "{}",
                volume.display()
            );
            assert_eq!(s.take_on("ada run=r1", None, volume, false), Ok(None));
            assert_eq!(
                fs::read_dir(&p.locks).unwrap().count(),
                0,
                "nothing was made"
            );
        }
        // With room on `disk`, a run on `disk` reads it once and a run on `gate` reads both.
        let s = slots(&p).with_probe(Probe {
            free_bytes: |path| {
                FREE_READS.with(|reads| reads.borrow_mut().push(path.to_path_buf()));
                plenty(path)
            },
            device: two_mounted,
        });
        free_reads();
        assert_eq!(s.hold_on(&p.disk, false), None);
        assert_eq!(free_reads(), vec![p.disk.clone()]);
        assert_eq!(s.hold_on(&gate, false), None);
        assert_eq!(free_reads(), vec![p.disk.clone(), gate.clone()]);
    }

    #[test]
    fn every_slot_busy_is_counted_apart_from_a_floor_that_holds_first() {
        let p = place();
        let s = slots(&p).with_probe(probe(scarce));
        let free = slots(&p);
        let taken: Vec<(PathBuf, String)> = LOCK_DIRS
            .iter()
            .map(|_| free.take("ada run=r1").unwrap().unwrap())
            .collect();
        let hold = s.hold().unwrap();
        assert!(
            !is_all_busy(&hold),
            "the floor is read first: {}",
            hold.reason
        );
        assert!(s.every_slot_busy(), "every slot is busy beneath the floor");
        let (slot, line) = &taken[0];
        free.release(slot, line).unwrap();
        assert!(!s.every_slot_busy());
        for (slot, line) in &taken[1..] {
            free.release(slot, line).unwrap();
        }
    }

    #[test]
    fn a_missing_or_unreadable_volume_or_lock_root_holds_admission() {
        let p = place();
        let s = slots(&p);
        let name = p.disk.file_name().unwrap().to_string_lossy().into_owned();
        fs::remove_dir(&p.disk).unwrap();
        let reason = hold_of(&p, &s).unwrap();
        assert!(
            reason.contains(&format!("build volume {name} is missing")),
            "{reason}"
        );
        fs::write(&p.disk, "").unwrap();
        let reason = hold_of(&p, &s).unwrap();
        assert!(
            reason.contains(&format!("build volume {name} is not a folder")),
            "{reason}"
        );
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

    #[test]
    fn a_half_made_folder_another_remover_took_after_its_file_went_is_reported_gone() {
        let p = place();
        let slot = p.locks.join("slot-1");
        fs::create_dir(&slot).unwrap();
        let folder = heavy_run::folder_id(&slot).unwrap();
        let file = slot.join(HOLDER_TEMP);
        fs::remove_dir(&slot).unwrap();
        let ops = LockOps::SYSTEM;
        assert_eq!(
            free_empty(&slot, folder, Some(&file), &ops),
            LockFreed::Removed
        );
        assert_eq!(
            free_empty(&slot, folder, None, &ops),
            LockFreed::Changed,
            "an empty folder gone before this free removed nothing here"
        );
    }

    /// Removes the folder, then answers that it is gone, as a remove does when another free took
    /// the folder between this free's last check and its own remove.
    fn removed_by_another(dir: &Path) -> io::Result<()> {
        fs::remove_dir(dir)?;
        Err(io::Error::from(ErrorKind::NotFound))
    }

    #[test]
    fn a_half_made_folder_whose_remove_finds_it_gone_after_its_file_went_is_reported_removed() {
        let p = place();
        let ops = LockOps {
            remove_dir: removed_by_another,
            ..LockOps::SYSTEM
        };
        let slot = p.locks.join("slot-1");
        fs::create_dir(&slot).unwrap();
        let text = "bo run=r2 pid=1 token=0000000000000001\n";
        fs::write(slot.join(HOLDER_TEMP), text).unwrap();
        let folder = heavy_run::folder_id(&slot).unwrap();
        assert_eq!(
            free_half(&slot, HOLDER_TEMP, text, folder, &ops),
            LockFreed::Removed,
            "its one file was removed here, so the lock is gone"
        );
        assert!(!slot.exists());

        fs::create_dir(&slot).unwrap();
        let folder = heavy_run::folder_id(&slot).unwrap();
        assert_eq!(
            free_empty(&slot, folder, None, &ops),
            LockFreed::Changed,
            "an empty folder another free removed was not removed here"
        );
        assert!(!slot.exists());
    }
}
