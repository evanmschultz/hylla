//! Builder slots admitted by measurement: a configured count of lock folders, and admission only
//! while the machine has room for one more run.
//!
//! The two light slots use the same ownership and recovery rules, the gate, mounts and
//! operator limits. They neither wait for nor consume builder capacity, floor or settle time.
//!
//! Each builder slot is a lock folder [`slot_name`] under the lock root, numbered from 1 to the
//! configured `max_runs`. A take and a release are heavy-run's own, through the same calls the
//! fixed slots in [`super::lock_slots`] use, so the holder file holds one line in heavy-run's
//! format and a release frees a slot only by that exact line. A folder with no holder file or
//! another holder's line is busy: it is never taken. Its holder frees it; when that holder no
//! longer runs, the console's attested `free-lock` frees it on the operator's word
//! ([`super::lock_slots`]), or a person removes it by hand.
//!
//! A release and a holds check accept any slot name in [`MAX_RUNS`], not only the configured
//! count, so a slot a run took before `max_runs` was lowered can still be read and freed. The live
//! count reads every one of those names and heavy-run's own lock folders too: a run under
//! `heavy-run` takes one of the configured runs, so the queue and `heavy-run` together never pass
//! `max_runs`. Whether they should share one count is open for orch and the developer.
//!
//! The lock folders keep honest sessions in order. Any process of the same user can make or remove
//! them, so they do not defend against a hostile one.
//!
//! Admission needs every check to pass: the gate's marker is absent or past its time limit, the
//! config's `disk` is mounted with the lock root on it, the run's own build volume is mounted,
//! `disk` and the run's own build volume each have free space at or above the floor, the same
//! floor on each volume (the fixed slots' own checks, [`Slots::hold_on`]), fewer runs live than
//! the config's `max_runs_beside_job` while the service says a beside operator job is live (the
//! cap the service passes to [`Slots::take_on`]), a slot is free, no run was admitted within the
//! settle time, the 1-minute load average is under `max_load_1m`, and memory has room. Memory
//! pressure critical always holds. Pressure warn holds only while a run of the service's own is
//! live (its `own_live`, passed to [`Slots::hold_on`] and [`Slots::take_on`]) and some lock
//! folder stands. With none of its own live a hold frees nothing: a lock the service did not take
//! (a route-2 lock, a slot a restart left) may never go, so it alone never holds the queue at warn.
//! Under `hold_pressure = "warn"` (the default) warn itself holds, so swap is never read; under
//! `hold_pressure = "critical"` warn holds only while swap is `max_swap_pct` of its total full or
//! more. A take runs every check again just before its first folder creation. A reading that
//! cannot be taken holds admission: doubt never admits a run. Swap is the one exception: it is
//! read only at warn under `"critical"` with a run of the service's own live, since pages stay
//! swapped out long after the pressure is gone, and a swap total of 0 never holds. The weight cap
//! is the service's own check, asked after these ([`super::weight`]).
//!
//! The settle time exists because the 1-minute load is a moving average and a run adds load only
//! once its children spawn. Without it, every run queued behind the first would read the same calm
//! load within milliseconds, and up to `max_runs` would start at once.
//!
//! A hold reason is shown to every session, so it is fixed words naming the check, never a measured
//! value. Every hold's detail, which only the operator's audit keeps, starts with all readings in
//! one fixed form, [`MeasuredSlots::readings_line`], its fields split by one space:
//! `load1=<x.xx> load5=<x.xx> pressure=<normal|warn|critical|unknown>`
//! `free_gib=<n.n> live=<k>/<max> swap_gib=<used n.n>/<total n.n>`, as one line.
//! A reading that failed shows `unknown`. In a hold's detail, free space is read on the run's own
//! build volume, or on `disk` where no run is named; in [`MeasuredSlots::readings_line`] it is
//! read on each build volume, in the config's order, the values split by `,`. It is truncated to
//! one decimal, so a value just under the floor
//! never shows as the floor. When the check has its own detail (a system error, the
//! free space the floor read, the seconds since the last admission), it follows after `; `. The
//! floor check reads free space once more for itself, so the two values can differ by what changed
//! in between. The audit is what a retro reads to find a run that failed under load and passed
//! again when the machine was quieter. [`MeasuredSlots::admitted_readings`] gives the line that a
//! successful take's own decision read, for the admission's audit.

use std::fmt;
use std::fs;
use std::io::{self, ErrorKind};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::heavy_run::{self, LOCK_DIRS, LockOps, RealProcTable};

use super::config::{Config, DEFAULT_MAX_SWAP_PCT, HoldPressure};
use super::lock_slots::{self, GIB, GateClock, GatePastLimit, LockSlots, Probe, UNREADABLE};
use super::operator_job;
use super::service::{
    Hold, LockFreed, LockLook, LockLookRead, SearchError, Slots, StandingRead, TakeError,
};

/// How long after an admission nothing more is admitted, so the load can show the new run.
pub const SETTLE: Duration = Duration::from_secs(30);

/// The hold while memory pressure cannot be read.
pub const PRESSURE_UNREAD: &str = "memory pressure cannot be read, so nothing is admitted";
/// The hold at critical memory pressure.
pub const PRESSURE_CRITICAL: &str = "memory pressure is critical";
/// The hold at warn memory pressure, under `hold_pressure = "warn"`.
pub const PRESSURE_WARN: &str = "memory pressure is at warn or over";
/// The hold while memory pressure is not normal and swap is nearly full.
pub const SWAP_FULL: &str = "swap is nearly full";
/// The hold while memory pressure is not normal and swap cannot be read.
pub const SWAP_UNREAD: &str = "swap use cannot be read while memory pressure is up, so nothing is \
     admitted";

/// Separate locks for commands that compile nothing. Never counted as builder slots.
pub const LIGHT_SLOTS: u32 = 2;

/// The slot counts a config may set.
pub const MAX_RUNS: RangeInclusive<u32> = 1..=16;

/// The lock folder name of slot `n`, counted from 1.
pub fn slot_name(n: u32) -> String {
    format!("heavy-queue-{n}.lock")
}

/// How many runs may hold a slot at once, and the 1-minute load average at or over which nothing
/// more is admitted. Only [`Limits::new`] makes one, so every value is in range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    max_runs: u32,
    max_load_1m: f64,
    hold_pressure: HoldPressure,
    max_swap_pct: u32,
}

impl Limits {
    /// The limits, or why not: `max_runs` lies in [`MAX_RUNS`] and `max_load_1m` is a finite
    /// number above 0.
    pub fn new(max_runs: u32, max_load_1m: f64) -> Result<Self, String> {
        if !MAX_RUNS.contains(&max_runs) {
            return Err(format!(
                "has `max_runs` {max_runs}, which is not {} to {}",
                MAX_RUNS.start(),
                MAX_RUNS.end()
            ));
        }
        if !max_load_1m.is_finite() || max_load_1m <= 0.0 {
            return Err(format!(
                "has `max_load_1m` {max_load_1m}, which is not a finite number above 0"
            ));
        }
        Ok(Self {
            max_runs,
            max_load_1m,
            hold_pressure: HoldPressure::default(),
            max_swap_pct: DEFAULT_MAX_SWAP_PCT,
        })
    }

    /// The limits with the memory holds: the pressure level that holds, and the swap share that
    /// holds while pressure is not normal, 1 to 100, where 100 never holds.
    pub fn with_memory(
        mut self,
        hold_pressure: HoldPressure,
        max_swap_pct: u32,
    ) -> Result<Self, String> {
        if !(1..=100).contains(&max_swap_pct) {
            return Err(format!(
                "has `max_swap_pct` {max_swap_pct}, which is not a whole number from 1 to 100"
            ));
        }
        self.hold_pressure = hold_pressure;
        self.max_swap_pct = max_swap_pct;
        Ok(self)
    }

    pub fn max_runs(&self) -> u32 {
        self.max_runs
    }

    pub fn max_load_1m(&self) -> f64 {
        self.max_load_1m
    }

    /// Whether `swap` is full enough to hold admission while memory pressure is not normal: at or
    /// over `max_swap_pct` of a total above 0. At 100 it never holds.
    fn swap_full(&self, swap: Swap) -> bool {
        self.max_swap_pct < 100
            && swap.total > 0
            && u128::from(swap.used) * 100 >= u128::from(swap.total) * u128::from(self.max_swap_pct)
    }
}

/// The system's load averages over 1, 5 and 15 minutes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Load {
    pub one: f64,
    pub five: f64,
    pub fifteen: f64,
}

/// The kernel's memory pressure level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pressure {
    Normal,
    Warn,
    Critical,
}

impl Pressure {
    /// The level `kern.memorystatus_vm_pressure_level` gives: 1 normal, 2 warn, 4 critical. Any
    /// other value is not a level.
    pub fn from_level(level: i32) -> Option<Self> {
        match level {
            1 => Some(Self::Normal),
            2 => Some(Self::Warn),
            4 => Some(Self::Critical),
            _ => None,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Warn => "warn",
            Self::Critical => "critical",
        }
    }
}

/// Swap in use and its total, in bytes, as `vm.swapusage` gives them. macOS grows the total on
/// its own, and it is 0 while no swap file exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Swap {
    pub used: u64,
    pub total: u64,
}

/// The machine readings admission needs. A test gives its own, so it needs no busy machine.
/// Free space is read through the fixed slots' [`Probe`], so the floor check and the readings
/// line have one source.
pub trait Readings: Send + Sync + fmt::Debug {
    fn load(&self) -> io::Result<Load>;
    fn pressure(&self) -> io::Result<Pressure>;
    fn swap(&self) -> io::Result<Swap>;
}

/// The real readings: libc's getloadavg and sysctlbyname on macOS. On other systems every reading
/// is an error, so nothing is admitted.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemReadings;

impl Readings for SystemReadings {
    fn load(&self) -> io::Result<Load> {
        system_load()
    }

    fn pressure(&self) -> io::Result<Pressure> {
        system_pressure()
    }

    fn swap(&self) -> io::Result<Swap> {
        system_swap()
    }
}

#[cfg(target_os = "macos")]
fn system_load() -> io::Result<Load> {
    let mut avg = [0.0f64; 3];
    // SAFETY: `avg` has room for 3 doubles, and getloadavg(3) writes at most the count it is given.
    let got = unsafe { libc::getloadavg(avg.as_mut_ptr(), 3) };
    if got != 3 {
        return Err(io::Error::other(format!(
            "getloadavg gave {got} of 3 samples"
        )));
    }
    if !avg.iter().all(|v| v.is_finite() && *v >= 0.0) {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            format!("getloadavg gave {avg:?}"),
        ));
    }
    Ok(Load {
        one: avg[0],
        five: avg[1],
        fifteen: avg[2],
    })
}

#[cfg(target_os = "macos")]
fn system_pressure() -> io::Result<Pressure> {
    let name = c"kern.memorystatus_vm_pressure_level";
    let mut level: libc::c_int = 0;
    let mut len = std::mem::size_of::<libc::c_int>();
    // SAFETY: `name` is NUL-terminated, `level` has room for the `len` bytes given, and no
    // new value is passed, so sysctlbyname(3) only reads the name and fills `level` and `len`.
    let rc = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            (&raw mut level).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    if len != std::mem::size_of::<libc::c_int>() {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            format!("the pressure level came back as {len} bytes"),
        ));
    }
    Pressure::from_level(level).ok_or_else(|| {
        io::Error::new(
            ErrorKind::InvalidData,
            format!("{level} is not a memory pressure level"),
        )
    })
}

/// `struct xsw_usage` as `<sys/sysctl.h>` declares it, which `vm.swapusage` fills.
#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Default)]
struct XswUsage {
    xsu_total: u64,
    xsu_avail: u64,
    xsu_used: u64,
    xsu_pagesize: u32,
    xsu_encrypted: libc::c_int,
}

#[cfg(target_os = "macos")]
fn system_swap() -> io::Result<Swap> {
    let name = c"vm.swapusage";
    let mut usage = XswUsage::default();
    let mut len = std::mem::size_of::<XswUsage>();
    // SAFETY: `name` is NUL-terminated, `usage` is a `#[repr(C)]` `xsw_usage` with room for the
    // `len` bytes given, and no new value is passed, so sysctlbyname(3) only reads the name and
    // fills `usage` and `len`.
    let rc = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            (&raw mut usage).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    if len != std::mem::size_of::<XswUsage>() {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            format!("the swap usage came back as {len} bytes"),
        ));
    }
    if usage.xsu_used > usage.xsu_total {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            format!(
                "swap reads {} bytes used of {} (avail {}, page {}, encrypted {})",
                usage.xsu_used,
                usage.xsu_total,
                usage.xsu_avail,
                usage.xsu_pagesize,
                usage.xsu_encrypted
            ),
        ));
    }
    Ok(Swap {
        used: usage.xsu_used,
        total: usage.xsu_total,
    })
}

#[cfg(not(target_os = "macos"))]
fn system_swap() -> io::Result<Swap> {
    Err(io::Error::new(
        ErrorKind::Unsupported,
        "swap is read only on macOS",
    ))
}

#[cfg(not(target_os = "macos"))]
fn system_load() -> io::Result<Load> {
    Err(io::Error::new(
        ErrorKind::Unsupported,
        "the load is read only on macOS",
    ))
}

#[cfg(not(target_os = "macos"))]
fn system_pressure() -> io::Result<Pressure> {
    Err(io::Error::new(
        ErrorKind::Unsupported,
        "memory pressure is read only on macOS",
    ))
}

/// The slots under one lock root, admitted by the fixed slots' checks and by measurement.
#[derive(Debug)]
pub struct MeasuredSlots {
    /// The fixed slots' checks of the gate, the volume, the lock root and the floor, over the same
    /// config and lock root. Its own two lock folders are never taken here, only counted as live.
    base: LockSlots,
    lock_root: PathBuf,
    disk: PathBuf,
    /// Every build volume a lane's own build folder may lie on, for the readings line.
    volumes: Vec<PathBuf>,
    limits: Limits,
    probe: Probe,
    ops: LockOps,
    readings: Arc<dyn Readings>,
    settle: Duration,
    last: Mutex<Option<Admitted>>,
}

/// The last successful take: when, its lock line, and the readings its decision read.
#[derive(Debug)]
struct Admitted {
    at: Instant,
    lock_line: String,
    readings: String,
}

/// One set of readings, taken together so a hold's detail shows what its decision read.
struct Snapshot {
    load: io::Result<Load>,
    pressure: io::Result<Pressure>,
    free: io::Result<u64>,
    live: io::Result<u32>,
    swap: io::Result<Swap>,
}

impl Snapshot {
    fn line(&self, max_runs: u32) -> String {
        self.line_with_free(max_runs, &free_shown(&self.free))
    }

    /// The line with `free` as its `free_gib` value.
    fn line_with_free(&self, max_runs: u32, free: &str) -> String {
        let unknown = || "unknown".to_string();
        let (load1, load5) = match &self.load {
            Ok(load) => (format!("{:.2}", load.one), format!("{:.2}", load.five)),
            Err(_) => (unknown(), unknown()),
        };
        let pressure = match &self.pressure {
            Ok(pressure) => pressure.word(),
            Err(_) => "unknown",
        };
        let live = match &self.live {
            Ok(live) => live.to_string(),
            Err(_) => unknown(),
        };
        let swap = match &self.swap {
            Ok(swap) => format!("{}/{}", tenths_of_gib(swap.used), tenths_of_gib(swap.total)),
            Err(_) => unknown(),
        };
        format!(
            "load1={load1} load5={load5} pressure={pressure} free_gib={free} live={live}/{max_runs} \
             swap_gib={swap}"
        )
    }
}

/// Free space as the readings line shows it: [`tenths_of_gib`], or `unknown` when it could not
/// be read.
fn free_shown(free: &io::Result<u64>) -> String {
    match free {
        Ok(free) => tenths_of_gib(*free),
        Err(_) => "unknown".to_string(),
    }
}

/// `bytes` in GiB with one decimal, truncated, so a value under a whole GiB never rounds up to it.
fn tenths_of_gib(bytes: u64) -> String {
    let tenths = u128::from(bytes) * 10 / u128::from(GIB);
    format!("{}.{}", tenths / 10, tenths % 10)
}

impl MeasuredSlots {
    /// The slots for `config` and `limits`, under the lock root the checkout at `main` declares in
    /// heavy-run's file. The error is heavy-run's own refusal, naming the file and what is wrong.
    pub fn for_checkout(config: &Config, main: &Path, limits: Limits) -> Result<Self, String> {
        let lock_root = heavy_run::lock_root_in(&main.join(heavy_run::ROOT_FILE))?;
        Ok(Self::new(config, lock_root, limits))
    }

    /// The slots for `config` and `limits` under `lock_root`, reading the volumes with
    /// [`Probe::SYSTEM`] and the machine with [`SystemReadings`], settling for [`SETTLE`].
    pub fn new(config: &Config, lock_root: PathBuf, limits: Limits) -> Self {
        Self {
            base: LockSlots::new(config, lock_root.clone()),
            lock_root,
            disk: config.disk.clone(),
            volumes: config.build_volumes().to_vec(),
            limits,
            probe: Probe::SYSTEM,
            ops: LockOps::SYSTEM,
            readings: Arc::new(SystemReadings),
            settle: SETTLE,
            last: Mutex::new(None),
        }
    }

    /// Reads the volumes through `probe`, for the floor check and the readings line alike.
    pub fn with_probe(mut self, probe: Probe) -> Self {
        self.base = self.base.with_probe(probe);
        self.probe = probe;
        self
    }

    /// Takes locks, and frees a looked-at lock folder, through `ops`, so a test can make a
    /// creation, a write, a cleanup or a free fail.
    pub fn with_lock_ops(mut self, ops: LockOps) -> Self {
        self.base = self.base.with_lock_ops(ops);
        self.ops = ops;
        self
    }

    /// Reads the gate marker's age through `clock`, as the fixed slots' gate check does.
    pub fn with_gate_clock(mut self, clock: GateClock) -> Self {
        self.base = self.base.with_gate_clock(clock);
        self
    }

    /// Reads the load and the memory pressure through `readings`.
    pub fn with_readings(mut self, readings: Arc<dyn Readings>) -> Self {
        self.readings = readings;
        self
    }

    /// Holds admission for `settle` after each successful take.
    pub fn with_settle(mut self, settle: Duration) -> Self {
        self.settle = settle;
        self
    }

    pub fn lock_root(&self) -> &Path {
        &self.lock_root
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// The slots' lock folders, in the order a take tries them: the configured count.
    pub fn dirs(&self) -> Vec<PathBuf> {
        (1..=self.limits.max_runs)
            .map(|n| self.lock_root.join(slot_name(n)))
            .collect()
    }

    fn light_dirs(&self) -> Vec<PathBuf> {
        (1..=LIGHT_SLOTS)
            .map(|n| self.lock_root.join(format!("heavy-queue-light-{n}.lock")))
            .collect()
    }

    /// Recovery must find a light lock even after a crash before its path was recorded.
    fn all_dirs(&self) -> Vec<PathBuf> {
        self.known_dirs()
            .into_iter()
            .chain(self.light_dirs())
            .collect()
    }

    /// Every slot name any config may set, so a slot taken under a larger count is still known.
    fn known_dirs(&self) -> Vec<PathBuf> {
        MAX_RUNS
            .map(|n| self.lock_root.join(slot_name(n)))
            .collect()
    }

    fn inspected_dirs(&self) -> Vec<PathBuf> {
        self.counted_dirs()
            .into_iter()
            .chain(self.light_dirs())
            .collect()
    }

    /// Every reading now, in the fixed form the module docs give, for the service's audit: free
    /// space read on each build volume, in the config's order.
    pub fn readings_line(&self) -> String {
        let mut reads: Vec<io::Result<u64>> = self
            .volumes
            .iter()
            .map(|volume| (self.probe.free_bytes)(volume))
            .collect();
        let free: Vec<String> = reads.iter().map(free_shown).collect();
        // `disk` is among the volumes, so its free space is the one read above.
        let disk = match self.volumes.iter().position(|volume| *volume == self.disk) {
            Some(at) => reads.swap_remove(at),
            None => (self.probe.free_bytes)(&self.disk),
        };
        self.snapshot_with(disk)
            .line_with_free(self.limits.max_runs, &free.join(","))
    }

    /// The readings line the decision of the take that wrote `lock_line` read, if that take is
    /// the last one. Its live count is the one before the take.
    pub fn admitted_readings(&self, lock_line: &str) -> Option<String> {
        let last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        last.as_ref()
            .filter(|admitted| admitted.lock_line == lock_line)
            .map(|admitted| admitted.readings.clone())
    }

    /// Every reading now, free space read on the build volume `volume`.
    fn snapshot(&self, volume: &Path) -> Snapshot {
        self.snapshot_with((self.probe.free_bytes)(volume))
    }

    /// Every other reading now, beside the free space `free` already read.
    fn snapshot_with(&self, free: io::Result<u64>) -> Snapshot {
        Snapshot {
            load: self.readings.load(),
            pressure: self.readings.pressure(),
            free,
            live: self.live(),
            swap: self.readings.swap(),
        }
    }

    /// Every lock folder name the live count reads: every slot name in [`MAX_RUNS`] and heavy-run's
    /// own lock folders.
    fn counted_dirs(&self) -> Vec<PathBuf> {
        let heavy_run_dirs = LOCK_DIRS.iter().map(|name| self.lock_root.join(name));
        self.known_dirs()
            .into_iter()
            .chain(heavy_run_dirs)
            .collect()
    }

    /// How many lock folders stand, whoever made them: every name of
    /// [`MeasuredSlots::counted_dirs`].
    fn live(&self) -> io::Result<u32> {
        Self::occupied(self.counted_dirs())
    }

    fn occupied(dirs: Vec<PathBuf>) -> io::Result<u32> {
        let mut live = 0;
        for dir in dirs {
            match fs::symlink_metadata(&dir) {
                Ok(_) => live += 1,
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Ok(live)
    }

    /// `slot` is one of the slot names any config may set; a lock anywhere else is not this
    /// queue's.
    fn own_slot(&self, slot: &Path) -> Result<(), String> {
        if self.all_dirs().iter().any(|dir| dir == slot) {
            return Ok(());
        }
        Err(format!(
            "{} is not one of the slots under the lock root {}",
            slot.display(),
            self.lock_root.display()
        ))
    }

    /// Takes a free slot for `holder` while every check of [`MeasuredSlots::admission`] with
    /// `cap` on `volume` and `own_live` passes, read again just before the take.
    fn take_capped(
        &self,
        holder: &str,
        cap: Option<u32>,
        volume: &Path,
        own_live: bool,
    ) -> Result<Option<(PathBuf, String)>, TakeError> {
        if !heavy_run::valid_name(holder) {
            return Err(TakeError::Refused(format!(
                "{holder:?} cannot name a lock's holder"
            )));
        }
        // The service reads the hold again and shows it, so a hold that set since its check
        // takes nothing here.
        let Ok(readings) = self.admission(cap, volume, own_live) else {
            return Ok(None);
        };
        let taken = lock_slots::take_from(&self.dirs(), holder, &self.ops)?;
        if let Some((_, lock_line)) = &taken {
            *self.last.lock().unwrap_or_else(|e| e.into_inner()) = Some(Admitted {
                at: Instant::now(),
                lock_line: lock_line.clone(),
                readings,
            });
        }
        Ok(taken)
    }

    /// Seconds since the last take, while that is under the settle time.
    fn settling(&self) -> Option<u64> {
        let last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        let since = last.as_ref()?.at.elapsed();
        (since < self.settle).then_some(since.as_secs())
    }

    /// The readings line when admission is open for a run whose own build folder lies on
    /// `volume`, or why it is held: the fixed slots' checks on that volume first, then, with
    /// `cap`, the run limit beside a live beside operator job, then a free slot, the settle time,
    /// the load and the memory pressure, which holds at warn only while `own_live` says a run of
    /// the service's own is live. Every hold's detail starts with the readings line, its free
    /// space read on `volume`.
    fn admission(&self, cap: Option<u32>, volume: &Path, own_live: bool) -> Result<String, Hold> {
        let with_line = |hold: Hold, line: &str| {
            let detail = match hold.detail {
                Some(own) => format!("{line}; {own}"),
                None => line.to_string(),
            };
            Hold::with_detail(hold.reason, detail)
        };
        let base = self.base.admission_hold_on(volume);
        let snapshot = self.snapshot(volume);
        let line = snapshot.line(self.limits.max_runs);
        if let Some(hold) = base {
            return Err(with_line(hold, &line));
        }
        let hold = match &snapshot.live {
            Err(e) => Some(lock_slots::failed_check("a slot's lock", UNREADABLE, e)),
            Ok(live) if *live >= self.limits.max_runs => {
                Some(lock_slots::all_busy(u64::from(self.limits.max_runs)))
            }
            Ok(_)
                if cap.is_some_and(|cap| !matches!(self.beside_live(), Some(Ok(n)) if n < cap)) =>
            {
                let cap = cap.unwrap_or_default();
                Some(Hold::with_detail(
                    operator_job::beside_job_hold(cap),
                    format!("max_runs_beside_job={cap}"),
                ))
            }
            Ok(_) => None,
        };
        if let Some(hold) = hold {
            return Err(with_line(hold, &line));
        }
        if let Some(since) = self.settling() {
            let hold = Hold::with_detail(
                "a run was just admitted; the load has not caught up",
                format!("since_take_s={since}"),
            );
            return Err(with_line(hold, &line));
        }
        let hold = match &snapshot.load {
            Err(e) => Some(Hold::with_detail(
                "the 1-minute load cannot be read, so nothing is admitted",
                e.to_string(),
            )),
            Ok(load) if !load.one.is_finite() || load.one >= self.limits.max_load_1m => Some(
                Hold::new("the 1-minute load is at or over the service's limit"),
            ),
            Ok(_) => None,
        };
        if let Some(hold) = hold {
            return Err(with_line(hold, &line));
        }
        // With no run of the service's own live, a hold at warn frees nothing the service
        // controls: another holder's lock may never go.
        let idle = !own_live || matches!(snapshot.live, Ok(0));
        let hold = match (&snapshot.pressure, self.limits.hold_pressure) {
            (Err(e), _) => Hold::with_detail(PRESSURE_UNREAD, e.to_string()),
            (Ok(Pressure::Critical), _) => Hold::new(PRESSURE_CRITICAL),
            (Ok(Pressure::Normal), _) => return Ok(line),
            (Ok(Pressure::Warn), _) if idle => return Ok(line),
            (Ok(Pressure::Warn), HoldPressure::Warn) => Hold::new(PRESSURE_WARN),
            (Ok(Pressure::Warn), HoldPressure::Critical) => match &snapshot.swap {
                Err(e) => Hold::with_detail(SWAP_UNREAD, e.to_string()),
                Ok(swap) if self.limits.swap_full(*swap) => Hold::with_detail(
                    SWAP_FULL,
                    format!("max_swap_pct={}", self.limits.max_swap_pct),
                ),
                Ok(_) => return Ok(line),
            },
        };
        Err(with_line(hold, &line))
    }
}

impl Slots for MeasuredSlots {
    fn admitted_readings(&self, lock_line: &str) -> Option<String> {
        MeasuredSlots::admitted_readings(self, lock_line)
    }

    /// Not told whether a run of the service's own is live, so warn holds while any lock stands.
    fn hold(&self) -> Option<Hold> {
        self.admission(None, &self.disk, true).err()
    }

    fn hold_on(&self, volume: &Path, own_live: bool) -> Option<Hold> {
        self.admission(None, volume, own_live).err()
    }

    fn every_slot_busy(&self) -> bool {
        MeasuredSlots::live(self).is_ok_and(|live| live >= self.limits.max_runs)
    }

    fn light_hold(&self, volume: &Path) -> Option<Hold> {
        self.base
            .access_hold_on(volume)
            .or_else(|| match Self::occupied(self.light_dirs()) {
                Ok(n) if n < LIGHT_SLOTS => None,
                Ok(_) => Some(Hold::new("both light slots are busy")),
                Err(e) => Some(lock_slots::failed_check(
                    "a light slot's lock",
                    UNREADABLE,
                    &e,
                )),
            })
    }

    fn take_light(
        &self,
        holder: &str,
        volume: &Path,
        cap: Option<u32>,
    ) -> Result<Option<(PathBuf, String)>, TakeError> {
        if !heavy_run::valid_name(holder) {
            return Err(TakeError::Refused(format!(
                "{holder:?} cannot name a lock's holder"
            )));
        }
        if self.light_hold(volume).is_some()
            || cap.is_some_and(|cap| !matches!(self.beside_live(), Some(Ok(n)) if n < cap))
        {
            return Ok(None);
        }
        lock_slots::take_from(&self.light_dirs(), holder, &self.ops)
    }

    fn is_light_slot(&self, slot: &Path) -> bool {
        self.light_dirs().iter().any(|dir| dir == slot)
    }

    fn beside_live(&self) -> Option<Result<u32, String>> {
        Some(
            self.live()
                .and_then(|heavy| Self::occupied(self.light_dirs()).map(|light| heavy + light))
                .map_err(|e| e.to_string()),
        )
    }

    fn take(&self, holder: &str) -> Result<Option<(PathBuf, String)>, TakeError> {
        self.take_capped(holder, None, &self.disk, true)
    }

    fn take_within(&self, holder: &str, cap: u32) -> Result<Option<(PathBuf, String)>, TakeError> {
        self.take_capped(holder, Some(cap), &self.disk, true)
    }

    fn take_on(
        &self,
        holder: &str,
        cap: Option<u32>,
        volume: &Path,
        own_live: bool,
    ) -> Result<Option<(PathBuf, String)>, TakeError> {
        self.take_capped(holder, cap, volume, own_live)
    }

    fn live(&self) -> Option<Result<u32, String>> {
        Some(MeasuredSlots::live(self).map_err(|e| format!("a slot's lock cannot be read: {e}")))
    }

    fn release(&self, slot: &Path, line: &str) -> Result<(), String> {
        self.own_slot(slot)?;
        lock_slots::release_slot(slot, line)
    }

    fn holds(&self, slot: &Path, line: &str) -> Result<bool, String> {
        self.own_slot(slot)?;
        self.base.holds_slot(slot, line)
    }

    fn find_line(&self, owns: &dyn Fn(&str) -> bool) -> Result<Option<(PathBuf, String)>, String> {
        self.base.find_in(&self.all_dirs(), owns)
    }

    fn search_line(
        &self,
        owns: &dyn Fn(&str) -> bool,
    ) -> Result<Option<(PathBuf, String)>, SearchError> {
        self.base.search_in(&self.all_dirs(), owns)
    }

    fn gate_past_limit(&self) -> Option<GatePastLimit> {
        self.base.gate_note()
    }

    fn gate_past_limit_news(&self) -> Option<GatePastLimit> {
        self.base.gate_news()
    }

    fn count(&self) -> Option<usize> {
        usize::try_from(self.limits.max_runs).ok()
    }

    fn standing(&self) -> Option<StandingRead> {
        Some(
            self.base
                .standing_in(&self.inspected_dirs(), &RealProcTable),
        )
    }

    fn look(&self, name: &str) -> LockLookRead {
        self.base
            .look_in(&self.inspected_dirs(), name, &RealProcTable)
    }

    fn free_looked(&self, look: &LockLook) -> LockFreed {
        self.base.free_looked_in(&self.inspected_dirs(), look)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    use std::sync::Mutex;

    use crate::heavy_queue::config::tests::GOOD;
    use crate::heavy_queue::lock_slots::FLOOR_GIB;
    use crate::heavy_queue::service::{HolderRead, OldRouteVerdict};
    use crate::heavy_run::HOLDER_FILE;

    /// Readings a test sets: `None` fails the reading; a pressure is a raw kernel level.
    #[derive(Debug)]
    pub(in crate::heavy_queue) struct Fake {
        load1: Mutex<Option<f64>>,
        level: Mutex<Option<i32>>,
        swap: Mutex<Option<Swap>>,
    }

    impl Fake {
        pub(in crate::heavy_queue) fn calm() -> Arc<Self> {
            Arc::new(Self {
                load1: Mutex::new(Some(1.5)),
                level: Mutex::new(Some(1)),
                swap: Mutex::new(Some(Swap { used: 0, total: 0 })),
            })
        }

        fn set_swap(&self, swap: Option<Swap>) {
            *self.swap.lock().unwrap() = swap;
        }

        fn set_load(&self, load1: Option<f64>) {
            *self.load1.lock().unwrap() = load1;
        }

        fn set_level(&self, level: Option<i32>) {
            *self.level.lock().unwrap() = level;
        }
    }

    impl Readings for Fake {
        fn load(&self) -> io::Result<Load> {
            let one = self
                .load1
                .lock()
                .unwrap()
                .ok_or_else(|| io::Error::other("getloadavg failed"))?;
            Ok(Load {
                one,
                five: 1.25,
                fifteen: 1.0,
            })
        }

        fn pressure(&self) -> io::Result<Pressure> {
            let level = self
                .level
                .lock()
                .unwrap()
                .ok_or_else(|| io::Error::other("sysctlbyname failed"))?;
            Pressure::from_level(level).ok_or_else(|| io::Error::other("not a level"))
        }

        fn swap(&self) -> io::Result<Swap> {
            self.swap
                .lock()
                .unwrap()
                .ok_or_else(|| io::Error::other("vm.swapusage failed"))
        }
    }

    /// An owned folder with a build volume, a lock root and the gate marker's place inside it.
    struct Place {
        _tmp: tempfile::TempDir,
        root: PathBuf,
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
            locks,
            marker,
            config,
        }
    }

    fn hundred(_: &Path) -> io::Result<u64> {
        Ok(100 * GIB)
    }

    /// One byte short of the floor.
    fn scarce(_: &Path) -> io::Result<u64> {
        Ok(FLOOR_GIB * GIB - 1)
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

    fn limits(max_runs: u32) -> Limits {
        Limits::new(max_runs, 4.0).unwrap()
    }

    fn slots(p: &Place, max_runs: u32, fake: &Arc<Fake>) -> MeasuredSlots {
        MeasuredSlots::new(&p.config, p.locks.clone(), limits(max_runs))
            .with_probe(probe(hundred))
            .with_readings(Arc::clone(fake) as Arc<dyn Readings>)
            .with_settle(Duration::ZERO)
    }

    fn holder_of(dir: &Path) -> String {
        fs::read_to_string(dir.join(HOLDER_FILE)).unwrap()
    }

    /// A hold, checked to name no path of the owned folder and no measured value in its reason,
    /// and to carry the readings line in its detail.
    fn hold_of(p: &Place, s: &MeasuredSlots) -> Option<Hold> {
        checked(p, s.hold())
    }

    /// `hold`, checked as [`hold_of`] checks it.
    fn checked(p: &Place, hold: Option<Hold>) -> Option<Hold> {
        let hold = hold?;
        assert!(
            !hold.reason.contains(p.root.to_str().unwrap()),
            "the reason names a path: {}",
            hold.reason
        );
        assert!(
            !hold.reason.contains('='),
            "the reason holds a value: {}",
            hold.reason
        );
        let detail = hold.detail.as_deref().unwrap_or_default();
        assert!(detail.starts_with("load1="), "{detail:?}");
        Some(hold)
    }

    fn reason_of(p: &Place, s: &MeasuredSlots) -> Option<String> {
        hold_of(p, s).map(|hold| hold.reason)
    }

    fn made(p: &Place) -> usize {
        fs::read_dir(&p.locks).unwrap().count()
    }

    #[test]
    fn the_slots_count_max_runs() {
        let p = place();
        let fake = Fake::calm();
        assert_eq!(slots(&p, 3, &fake).count(), Some(3));
    }

    #[test]
    fn limits_refuse_a_count_or_load_out_of_range() {
        for max_runs in [0, 17] {
            let err = Limits::new(max_runs, 4.0).unwrap_err();
            assert!(err.contains("max_runs"), "{err}");
        }
        for load in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let err = Limits::new(4, load).unwrap_err();
            assert!(err.contains("max_load_1m"), "{err}");
        }
        let ok = Limits::new(16, 12.5).unwrap();
        assert_eq!((ok.max_runs(), ok.max_load_1m()), (16, 12.5));
        assert_eq!(Limits::new(1, 0.01).unwrap().max_runs(), 1);
    }

    #[test]
    fn admits_up_to_max_runs_and_holds_the_next() {
        let p = place();
        let fake = Fake::calm();
        let s = slots(&p, 3, &fake);
        let dirs = s.dirs();
        assert_eq!(
            dirs.iter()
                .map(|d| d.file_name().unwrap().to_owned())
                .collect::<Vec<_>>(),
            [
                "heavy-queue-1.lock",
                "heavy-queue-2.lock",
                "heavy-queue-3.lock"
            ]
        );
        let mut taken = Vec::new();
        for (n, dir) in dirs.iter().enumerate() {
            assert!(s.hold().is_none(), "slot {} is free", n + 1);
            let (slot, line) = s.take(&format!("ada run=r{n}")).unwrap().unwrap();
            assert_eq!(&slot, dir);
            assert_eq!(holder_of(&slot), line);
            taken.push((slot, line));
        }
        assert_eq!(reason_of(&p, &s).as_deref(), Some("all 3 slots busy"));
        let busy = hold_of(&p, &s).unwrap();
        assert!(
            lock_slots::is_all_busy(&busy),
            "the service reads this hold as every slot busy: {busy:?}"
        );
        assert_eq!(s.take("bo run=r9"), Ok(None));
        assert_eq!(made(&p), 3, "no fourth lock");
        for (slot, line) in &taken {
            s.release(slot, line).unwrap();
        }
        assert_eq!(made(&p), 0);
    }

    #[test]
    fn holds_at_load_at_or_over_the_limit_and_admits_just_under() {
        let p = place();
        let fake = Fake::calm();
        let s = slots(&p, 2, &fake);
        for load in [4.0, 9.0] {
            fake.set_load(Some(load));
            let hold = hold_of(&p, &s).unwrap();
            assert_eq!(
                hold.reason,
                "the 1-minute load is at or over the service's limit"
            );
            let detail = hold.detail.unwrap();
            assert!(detail.contains(&format!("load1={load:.2}")), "{detail}");
            assert_eq!(s.take("ada run=r1"), Ok(None));
            assert_eq!(made(&p), 0, "nothing was made");
        }
        fake.set_load(Some(3.99));
        assert!(s.hold().is_none());
        let (slot, line) = s.take("ada run=r1").unwrap().unwrap();
        s.release(&slot, &line).unwrap();
    }

    #[test]
    fn memory_pressure_and_swap_hold_by_the_settings() {
        use HoldPressure::{Critical, Warn};
        use Live::{Nothing, Ours, Theirs};
        /// What stands live as the hold is read.
        #[derive(Clone, Copy, PartialEq)]
        enum Live {
            Nothing,
            Theirs,
            Ours,
        }
        let swap = |used: u64, total: u64| Some(Swap { used, total });
        let (full, roomy) = (swap(29 * GIB / 2, 15 * GIB), swap(5 * GIB, 15 * GIB));
        let (none, at_total) = (swap(0, 0), swap(15 * GIB, 15 * GIB));
        // A case name, the kernel's pressure level, the swap read (`None` fails it), the
        // `hold_pressure` and `max_swap_pct` settings, what is live (nothing; another holder's
        // lock folder alone; or a run of the service's own, whose lock folder stands), and the
        // hold's reason, or none when the run is admitted.
        let cases = [
            ("normal admits", 1, roomy, Warn, 90, Ours, None),
            (
                "warn holds under warn",
                2,
                roomy,
                Warn,
                90,
                Ours,
                Some(PRESSURE_WARN),
            ),
            (
                "warn admits under warn with nothing live",
                2,
                roomy,
                Warn,
                90,
                Nothing,
                None,
            ),
            (
                "warn admits under warn with only a lock not ours",
                2,
                roomy,
                Warn,
                90,
                Theirs,
                None,
            ),
            (
                "warn admits under critical",
                2,
                roomy,
                Critical,
                90,
                Ours,
                None,
            ),
            (
                "critical holds under warn",
                4,
                roomy,
                Warn,
                90,
                Ours,
                Some(PRESSURE_CRITICAL),
            ),
            (
                "critical holds with nothing live",
                4,
                roomy,
                Warn,
                90,
                Nothing,
                Some(PRESSURE_CRITICAL),
            ),
            (
                "critical holds with only a lock not ours",
                4,
                roomy,
                Warn,
                90,
                Theirs,
                Some(PRESSURE_CRITICAL),
            ),
            (
                "critical holds under critical",
                4,
                roomy,
                Critical,
                90,
                Ours,
                Some(PRESSURE_CRITICAL),
            ),
            (
                "full swap holds at warn",
                2,
                full,
                Critical,
                90,
                Ours,
                Some(SWAP_FULL),
            ),
            (
                "full swap at warn admits with nothing live",
                2,
                full,
                Critical,
                90,
                Nothing,
                None,
            ),
            (
                "full swap at warn admits with only a lock not ours",
                2,
                full,
                Critical,
                90,
                Theirs,
                None,
            ),
            (
                "full swap at critical holds with nothing live",
                4,
                full,
                Critical,
                90,
                Nothing,
                Some(PRESSURE_CRITICAL),
            ),
            (
                "full swap at normal admits",
                1,
                full,
                Critical,
                90,
                Ours,
                None,
            ),
            (
                "roomy swap at warn admits",
                2,
                roomy,
                Critical,
                90,
                Ours,
                None,
            ),
            (
                "no swap file never holds",
                2,
                none,
                Critical,
                90,
                Ours,
                None,
            ),
            (
                "a swap at its total admits at 100",
                2,
                at_total,
                Critical,
                100,
                Ours,
                None,
            ),
            (
                "a swap at its total holds at 99",
                2,
                at_total,
                Critical,
                99,
                Ours,
                Some(SWAP_FULL),
            ),
            (
                "a failed swap read holds at warn",
                2,
                None,
                Critical,
                90,
                Ours,
                Some(SWAP_UNREAD),
            ),
            (
                "a failed swap read at warn admits with nothing live",
                2,
                None,
                Critical,
                90,
                Nothing,
                None,
            ),
            (
                "a failed swap read at normal admits",
                1,
                None,
                Critical,
                90,
                Ours,
                None,
            ),
            (
                "critical before a failed swap read",
                4,
                None,
                Critical,
                90,
                Ours,
                Some(PRESSURE_CRITICAL),
            ),
        ];
        let p = place();
        let occupant = p.locks.join(slot_name(2));
        for (case, level, swap, hold_pressure, max_swap_pct, live, want) in cases {
            let fake = Fake::calm();
            fake.set_level(Some(level));
            fake.set_swap(swap);
            let (lock, own) = (live != Nothing, live == Ours);
            if lock {
                fs::create_dir(&occupant).unwrap();
            }
            let set = limits(2).with_memory(hold_pressure, max_swap_pct).unwrap();
            let s = MeasuredSlots::new(&p.config, p.locks.clone(), set)
                .with_probe(probe(hundred))
                .with_readings(Arc::clone(&fake) as Arc<dyn Readings>)
                .with_settle(Duration::ZERO);
            let hold = checked(&p, s.hold_on(&p.config.disk, own));
            assert_eq!(hold.as_ref().map(|h| h.reason.as_str()), want, "{case}");
            if let Some(hold) = hold {
                let detail = hold.detail.unwrap();
                let word = Pressure::from_level(level).unwrap().word();
                assert!(
                    detail.contains(&format!("pressure={word}")),
                    "{case}: {detail}"
                );
                assert_eq!(
                    s.take_on("ada run=r1", None, &p.config.disk, own),
                    Ok(None),
                    "{case}"
                );
                assert_eq!(made(&p), usize::from(lock), "{case}");
            } else {
                let (slot, line) = s
                    .take_on("ada run=r1", None, &p.config.disk, own)
                    .unwrap()
                    .unwrap();
                s.release(&slot, &line).unwrap();
            }
            if lock {
                fs::remove_dir(&occupant).unwrap();
            }
        }
        // The swap the decision read is in the readings line, and a failed read shows unknown.
        fs::create_dir(&occupant).unwrap();
        let fake = Fake::calm();
        fake.set_level(Some(2));
        fake.set_swap(full);
        let set = limits(2).with_memory(Critical, 90).unwrap();
        let s = MeasuredSlots::new(&p.config, p.locks.clone(), set)
            .with_probe(probe(hundred))
            .with_readings(Arc::clone(&fake) as Arc<dyn Readings>);
        let detail = hold_of(&p, &s).unwrap().detail.unwrap();
        assert!(
            detail.ends_with(" swap_gib=14.5/15.0; max_swap_pct=90"),
            "{detail}"
        );
        fake.set_swap(None);
        let detail = hold_of(&p, &s).unwrap().detail.unwrap();
        assert!(
            detail.contains(" swap_gib=unknown; vm.swapusage failed"),
            "{detail}"
        );
        fs::remove_dir(&occupant).unwrap();
        for pct in [0, 101] {
            let err = set.with_memory(Warn, pct).unwrap_err();
            assert!(err.contains("max_swap_pct"), "{pct}: {err}");
        }
    }

    #[test]
    fn a_reading_that_fails_holds_admission() {
        let p = place();
        let fake = Fake::calm();
        let s = slots(&p, 2, &fake);
        fake.set_load(None);
        let hold = hold_of(&p, &s).unwrap();
        assert!(
            hold.reason.contains("load cannot be read"),
            "{}",
            hold.reason
        );
        let detail = hold.detail.unwrap();
        assert!(
            detail.starts_with("load1=unknown load5=unknown "),
            "{detail}"
        );
        assert!(detail.ends_with("; getloadavg failed"), "{detail}");
        assert_eq!(s.take("ada run=r1"), Ok(None));
        fake.set_load(Some(1.0));
        for level in [None, Some(3), Some(0)] {
            fake.set_level(level);
            let hold = hold_of(&p, &s).unwrap();
            assert!(
                hold.reason.contains("memory pressure cannot be read"),
                "{}",
                hold.reason
            );
            assert!(hold.detail.unwrap().contains("pressure=unknown"));
            assert_eq!(s.take("ada run=r1"), Ok(None));
        }
        fn unreadable(_: &Path) -> io::Result<u64> {
            Err(io::Error::other("statvfs failed"))
        }
        fake.set_level(Some(1));
        let s = s.with_probe(probe(unreadable));
        let hold = hold_of(&p, &s).unwrap();
        assert!(hold.reason.contains("cannot be read"), "{}", hold.reason);
        assert!(hold.detail.unwrap().contains("free_gib=unknown"));
        assert_eq!(made(&p), 0, "nothing was made");
    }

    /// The second build volume `gate` one byte short of the floor, every other volume 100 GiB.
    fn gate_scarce(path: &Path) -> io::Result<u64> {
        if path.ends_with("gate") {
            scarce(path)
        } else {
            hundred(path)
        }
    }

    /// `gate` reads as a mounted volume of its own, the rest as [`mounted`] reads them.
    fn two_mounted(path: &Path) -> io::Result<u64> {
        if path.ends_with("gate") {
            Ok(3)
        } else {
            mounted(path)
        }
    }

    #[test]
    fn the_floor_holds_only_the_runs_on_the_volume_under_it() {
        let mut p = place();
        let gate = p.root.join("gate");
        fs::create_dir(&gate).unwrap();
        p.config.build_volumes = Some(vec![p.config.disk.clone(), gate.clone()]);
        let fake = Fake::calm();
        let s = slots(&p, 2, &fake).with_probe(Probe {
            free_bytes: gate_scarce,
            device: two_mounted,
        });
        let hold = s.hold_on(&gate, false).unwrap();
        assert_eq!(
            hold.reason,
            "free space on the build volume gate is below the service's floor"
        );
        let detail = hold.detail.unwrap();
        assert!(
            detail.contains("free_gib=24.9"),
            "the volume judged: {detail}"
        );
        assert_eq!(s.take_on("ada run=r1", None, &gate, false), Ok(None));
        assert_eq!(made(&p), 0, "nothing was made");
        assert!(s.hold_on(&p.config.disk, false).is_none());
        assert!(reason_of(&p, &s).is_none(), "the plain hold judges disk");
        let (slot, line) = s
            .take_on("bo run=r2", None, &p.config.disk, false)
            .unwrap()
            .unwrap();
        let readings = s.admitted_readings(&line).unwrap();
        assert!(readings.contains("free_gib=100.0 "), "{readings}");
        s.release(&slot, &line).unwrap();
        // The audit's readings line shows each build volume's free space, in the config's order.
        assert_eq!(
            s.readings_line(),
            "load1=1.50 load5=1.25 pressure=normal free_gib=100.0,24.9 live=0/2 swap_gib=0.0/0.0"
        );
    }

    #[test]
    fn every_slot_busy_is_counted_apart_from_a_floor_that_holds_first() {
        let p = place();
        let fake = Fake::calm();
        let free = slots(&p, 2, &fake);
        let taken: Vec<(PathBuf, String)> = ["ada run=r1", "bo run=r2"]
            .into_iter()
            .map(|holder| free.take(holder).unwrap().unwrap())
            .collect();
        let s = slots(&p, 2, &fake).with_probe(probe(scarce));
        let hold = s.hold().unwrap();
        assert!(
            !lock_slots::is_all_busy(&hold),
            "the floor is read first: {}",
            hold.reason
        );
        assert!(s.every_slot_busy(), "every slot is busy beneath the floor");
        free.release(&taken[0].0, &taken[0].1).unwrap();
        assert!(!s.every_slot_busy());
        free.release(&taken[1].0, &taken[1].1).unwrap();
    }

    #[test]
    fn light_slots_reopen_with_exact_ownership_outside_builder_capacity() {
        let p = place();
        let fake = Fake::calm();
        let s = slots(&p, 1, &fake).with_probe(probe(scarce));
        let (slot, line) = s
            .take_light("ada run=r1", &p.config.disk, None)
            .unwrap()
            .unwrap();
        drop(s);
        let reopened = slots(&p, 1, &fake);
        assert_eq!(
            reopened.find_line(&|l| l == line).unwrap(),
            Some((slot.clone(), line.clone()))
        );
        assert!(reopened.release(&slot, "not the same line").is_err());
        assert!(reopened.holds(&slot, &line).unwrap());
        assert_eq!(Slots::live(&reopened), Some(Ok(0)));
        assert_eq!(reopened.beside_live(), Some(Ok(1)));
        assert_eq!(
            reopened.take_light("bo run=r2", &p.config.disk, Some(1)),
            Ok(None)
        );
        fs::write(&p.marker, "").unwrap();
        assert_eq!(
            reopened.take_light("bo run=r2", &p.config.disk, None),
            Ok(None)
        );
        reopened.release(&slot, &line).unwrap();
        assert_eq!(reopened.beside_live(), Some(Ok(0)));
    }

    #[test]
    fn the_floor_and_the_gate_marker_still_hold() {
        let p = place();
        let fake = Fake::calm();
        let s = slots(&p, 2, &fake).with_probe(probe(scarce));
        let hold = hold_of(&p, &s).unwrap();
        assert_eq!(
            hold.reason,
            "free space on the build volume disk is below the service's floor"
        );
        let detail = hold.detail.unwrap();
        assert!(detail.contains("free_gib=24.9"), "{detail}");
        assert!(detail.ends_with("; 24 GiB free"), "{detail}");
        assert_eq!(s.take("ada run=r1"), Ok(None));
        let s = slots(&p, 2, &fake);
        fs::write(&p.marker, "").unwrap();
        let hold = hold_of(&p, &s).unwrap();
        assert_eq!(hold.reason, "the gate's end-to-end run is on");
        assert_eq!(s.take("ada run=r1"), Ok(None));
        assert_eq!(made(&p), 0);
        fs::remove_file(&p.marker).unwrap();
        assert!(s.hold().is_none());
    }

    #[test]
    fn a_gate_marker_past_its_limit_no_longer_holds_the_measured_slots() {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::{SystemTime, UNIX_EPOCH};
        static NOW: AtomicU64 = AtomicU64::new(0);
        const MODIFIED: u64 = 1_000_000;
        fn now() -> SystemTime {
            UNIX_EPOCH + Duration::from_secs(NOW.load(Ordering::SeqCst))
        }
        fn modified(_: &Path) -> io::Result<SystemTime> {
            Ok(UNIX_EPOCH + Duration::from_secs(MODIFIED))
        }
        let p = place();
        let fake = Fake::calm();
        let s = slots(&p, 2, &fake).with_gate_clock(GateClock { now, modified });
        let limit = p.config.gate_marker_limit_secs();
        fs::write(&p.marker, "").unwrap();
        NOW.store(MODIFIED + limit - 1, Ordering::SeqCst);
        assert_eq!(hold_of(&p, &s).unwrap().reason, lock_slots::GATE_ON);
        assert_eq!(s.take("ada run=r1"), Ok(None));
        assert_eq!(Slots::gate_past_limit(&s), None);
        NOW.store(MODIFIED + limit, Ordering::SeqCst);
        assert!(s.hold().is_none(), "the marker is past its limit");
        let past = Slots::gate_past_limit_news(&s).unwrap();
        assert_eq!((past.age_secs, past.limit_secs), (limit, limit));
        assert_eq!(Slots::gate_past_limit_news(&s), None, "once per marker");
        assert!(p.marker.exists(), "the marker stays");
        let (slot, line) = s.take("ada run=r1").unwrap().unwrap();
        s.release(&slot, &line).unwrap();
    }

    #[test]
    fn the_readings_line_reads_each_build_volume_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static READS: AtomicUsize = AtomicUsize::new(0);
        fn counted(_: &Path) -> io::Result<u64> {
            READS.fetch_add(1, Ordering::SeqCst);
            Ok(100 * GIB)
        }
        let p = place();
        let fake = Fake::calm();
        let s = slots(&p, 2, &fake).with_probe(probe(counted));
        assert_eq!(
            s.readings_line(),
            "load1=1.50 load5=1.25 pressure=normal free_gib=100.0 live=0/2 swap_gib=0.0/0.0"
        );
        assert_eq!(READS.load(Ordering::SeqCst), 1, "`disk` is read once");
    }

    #[test]
    fn the_readings_line_has_every_field_in_its_fixed_form() {
        let p = place();
        let fake = Fake::calm();
        let s = slots(&p, 3, &fake);
        let (slot, line) = s.take("ada run=r1").unwrap().unwrap();
        assert_eq!(
            s.readings_line(),
            "load1=1.50 load5=1.25 pressure=normal free_gib=100.0 live=1/3 swap_gib=0.0/0.0"
        );
        let keys: Vec<_> = s
            .readings_line()
            .split(' ')
            .map(|field| field.split_once('=').unwrap().0.to_owned())
            .collect();
        assert_eq!(
            keys,
            ["load1", "load5", "pressure", "free_gib", "live", "swap_gib"]
        );
        fake.set_load(Some(7.0));
        let detail = s.hold().unwrap().detail.unwrap();
        assert_eq!(
            detail,
            "load1=7.00 load5=1.25 pressure=normal free_gib=100.0 live=1/3 swap_gib=0.0/0.0"
        );
        s.release(&slot, &line).unwrap();
    }

    #[test]
    fn a_release_by_the_exact_line_frees_one_slot_and_a_wrong_line_frees_nothing() {
        let p = place();
        let fake = Fake::calm();
        let s = slots(&p, 2, &fake);
        let (a, a_line) = s.take("ada run=r1").unwrap().unwrap();
        let (b, b_line) = s.take("bo run=r2").unwrap().unwrap();
        assert_eq!(s.holds(&a, &a_line), Ok(true));
        for wrong in [b_line.clone(), a_line.trim_end().to_string()] {
            let err = s.release(&a, &wrong).unwrap_err();
            assert!(err.contains("not the run's line"), "{err}");
            assert_eq!(holder_of(&a), a_line, "the lock is untouched");
        }
        assert_eq!(made(&p), 2);
        s.release(&a, &a_line).unwrap();
        assert!(!a.exists(), "the slot is free");
        assert_eq!(holder_of(&b), b_line, "the other slot stays");
        assert_eq!(s.holds(&a, &a_line), Ok(false));
        let elsewhere = p.root.join(slot_name(1));
        assert!(s.release(&elsewhere, &a_line).is_err());
        assert!(s.holds(&elsewhere, &a_line).is_err());
        s.release(&b, &b_line).unwrap();
        assert_eq!(made(&p), 0);
    }

    #[test]
    fn a_run_just_admitted_holds_the_next_until_the_settle_time_passes() {
        let p = place();
        let fake = Fake::calm();
        let s = slots(&p, 3, &fake).with_settle(Duration::from_secs(3600));
        let (slot, line) = s.take("ada run=r1").unwrap().unwrap();
        let hold = hold_of(&p, &s).unwrap();
        assert_eq!(
            hold.reason,
            "a run was just admitted; the load has not caught up"
        );
        let detail = hold.detail.unwrap();
        assert!(detail.contains("; since_take_s="), "{detail}");
        assert_eq!(s.take("bo run=r2"), Ok(None));
        assert_eq!(made(&p), 1, "the burst took one slot");
        s.release(&slot, &line).unwrap();
        let s = s.with_settle(Duration::ZERO);
        assert!(s.hold().is_none(), "the settle time has passed");
        assert_eq!(made(&p), 0);
    }

    #[test]
    fn the_admission_keeps_the_readings_its_own_decision_read() {
        let p = place();
        let fake = Fake::calm();
        let s = slots(&p, 2, &fake);
        assert_eq!(s.admitted_readings("any line"), None);
        let (slot, line) = s.take("ada run=r1").unwrap().unwrap();
        fake.set_load(Some(3.0));
        assert_eq!(
            s.admitted_readings(&line).as_deref(),
            Some("load1=1.50 load5=1.25 pressure=normal free_gib=100.0 live=0/2 swap_gib=0.0/0.0")
        );
        assert_eq!(s.admitted_readings("another line"), None);
        s.release(&slot, &line).unwrap();
    }

    #[test]
    fn a_slot_over_a_lowered_count_still_counts_and_can_be_freed() {
        let p = place();
        let fake = Fake::calm();
        let wide = slots(&p, 3, &fake);
        let taken: Vec<_> = (1..=3)
            .map(|n| wide.take(&format!("ada run=r{n}")).unwrap().unwrap())
            .collect();
        let (first, first_line) = &taken[0];
        wide.release(first, first_line).unwrap();
        let narrow = slots(&p, 2, &fake);
        assert_eq!(reason_of(&p, &narrow).as_deref(), Some("all 2 slots busy"));
        assert_eq!(narrow.take("bo run=r4"), Ok(None));
        let (third, third_line) = &taken[2];
        assert_eq!(third.file_name().unwrap(), "heavy-queue-3.lock");
        assert_eq!(narrow.holds(third, third_line), Ok(true));
        narrow.release(third, third_line).unwrap();
        assert!(narrow.hold().is_none(), "one of two is live");
        let (second, second_line) = &taken[1];
        narrow.release(second, second_line).unwrap();
        assert!(narrow.holds(&p.locks.join(slot_name(17)), "x").is_err());
        assert_eq!(made(&p), 0);
    }

    #[test]
    fn a_heavy_run_lock_counts_as_one_of_the_runs() {
        let p = place();
        let fake = Fake::calm();
        let s = slots(&p, 1, &fake);
        let manual = p.locks.join(LOCK_DIRS[0]);
        fs::create_dir(&manual).unwrap();
        assert_eq!(reason_of(&p, &s).as_deref(), Some("all 1 slots busy"));
        assert!(s.hold().unwrap().detail.unwrap().contains("live=1/1"));
        assert_eq!(s.take("ada run=r1"), Ok(None));
        assert!(
            s.release(&manual, "ada").is_err(),
            "heavy-run's lock is not the queue's"
        );
        assert!(manual.exists());
        fs::remove_dir(&manual).unwrap();
        assert!(s.hold().is_none());
    }

    #[test]
    fn a_search_a_folder_with_no_holder_file_stops_names_that_folder() {
        let p = place();
        let fake = Fake::calm();
        let s = slots(&p, 2, &fake);
        let half = p.locks.join(slot_name(1));
        fs::create_dir(&half).unwrap();
        let stopped = s
            .search_line(&|_| false)
            .expect_err("a folder with no holder file stops the search");
        assert_eq!(stopped.folders, [half], "{stopped}");
    }

    #[test]
    fn the_listing_names_every_standing_folder_and_judges_only_heavy_runs_own() {
        let p = place();
        let fake = Fake::calm();
        let s = slots(&p, 2, &fake);
        // Another service's lock in a slot, a take cut off above the count, and heavy-run's own
        // lock naming this live process.
        let queue = p.locks.join(slot_name(1));
        fs::create_dir(&queue).unwrap();
        let other = "cy run=r900 svc=0a1b2c3d pid=1 token=0000000000000001\n";
        fs::write(queue.join(HOLDER_FILE), other).unwrap();
        let half = p.locks.join(slot_name(5));
        fs::create_dir(&half).unwrap();
        let manual = p.locks.join(LOCK_DIRS[0]);
        fs::create_dir(&manual).unwrap();
        fs::write(
            manual.join(HOLDER_FILE),
            format!("orch pid={}\n", std::process::id()),
        )
        .unwrap();
        let read = s.standing().expect("the measured slots list their folders");
        assert_eq!(read.whole, Ok(()));
        let found: Vec<&Path> = read.folders.iter().map(|f| f.slot.as_path()).collect();
        assert_eq!(found, [queue.as_path(), half.as_path(), manual.as_path()]);
        let [queued, halved, own] = &read.folders[..] else {
            panic!("{read:?}");
        };
        assert_eq!(queued.holder, HolderRead::Line(other.to_string()));
        assert!(queued.modified.is_some(), "{queued:?}");
        assert_eq!(
            queued.old_route, None,
            "a queue slot is not heavy-run's to judge"
        );
        assert_eq!(halved.holder, HolderRead::NoHolder);
        assert_eq!(halved.modified, None, "no holder file, so no time");
        assert_eq!(
            own.old_route,
            Some(OldRouteVerdict::Live),
            "heavy-run's rule reads this process live"
        );
        // A lock taken by hand whose line names no process reads unproven.
        fs::write(manual.join(HOLDER_FILE), "orch reserved\n").unwrap();
        let read = s.standing().unwrap();
        assert!(
            matches!(
                &read.folders[2].old_route,
                Some(OldRouteVerdict::Unproven(why)) if why.contains("names no process")
            ),
            "{read:?}"
        );
        for dir in [&queue, &manual] {
            fs::remove_file(dir.join(HOLDER_FILE)).unwrap();
        }
        for dir in [&queue, &half, &manual] {
            fs::remove_dir(dir).unwrap();
        }
        assert_eq!(made(&p), 0);
    }

    #[test]
    fn a_holder_that_is_not_one_line_is_refused_before_any_folder_is_made() {
        let p = place();
        let fake = Fake::calm();
        let s = slots(&p, 2, &fake);
        for holder in ["", "-x", "ada\nforged pid=1"] {
            assert!(
                matches!(s.take(holder), Err(TakeError::Refused(_))),
                "{holder:?}"
            );
        }
        assert_eq!(made(&p), 0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_system_readings_return_sane_values() {
        let load = SystemReadings.load().unwrap();
        for value in [load.one, load.five, load.fifteen] {
            assert!(
                value.is_finite() && (0.0..1000.0).contains(&value),
                "{load:?}"
            );
        }
        let pressure = SystemReadings.pressure().unwrap();
        assert!(
            matches!(
                pressure,
                Pressure::Normal | Pressure::Warn | Pressure::Critical
            ),
            "{pressure:?}"
        );
        let swap = SystemReadings.swap().unwrap();
        assert!(swap.used <= swap.total, "{swap:?}");
    }

    #[test]
    fn beside_a_job_takes_stop_at_the_cap_and_count_heavy_runs_own_locks() {
        let p = place();
        let fake = Fake::calm();
        let s = slots(&p, 4, &fake);
        assert_eq!(Slots::live(&s), Some(Ok(0)));
        let first = s.take_within("ada run=r1", 2).unwrap().unwrap();
        let second = s.take_within("bo run=r2", 2).unwrap().unwrap();
        assert_eq!(Slots::live(&s), Some(Ok(2)));
        assert_eq!(
            s.take_within("cy run=r3", 2),
            Ok(None),
            "the cap is reached"
        );
        assert_eq!(made(&p), 2, "nothing more was made");
        let hold = s.admission(Some(2), &p.config.disk, true).unwrap_err();
        assert_eq!(hold.reason, operator_job::beside_job_hold(2));
        let detail = hold.detail.unwrap();
        assert!(detail.starts_with("load1="), "{detail}");
        assert!(detail.contains("live=2/4"), "{detail}");
        assert!(detail.ends_with("max_runs_beside_job=2"), "{detail}");
        assert!(
            s.hold().is_none(),
            "with no job live, max_runs is the limit"
        );
        s.release(&second.0, &second.1).unwrap();
        // A plain heavy-run lock is one of the live runs the cap counts.
        let old_route = p.locks.join(LOCK_DIRS[0]);
        fs::create_dir(&old_route).unwrap();
        assert_eq!(Slots::live(&s), Some(Ok(2)));
        assert_eq!(s.take_within("cy run=r3", 2), Ok(None));
        fs::remove_dir(&old_route).unwrap();
        let third = s.take_within("cy run=r3", 2).unwrap().unwrap();
        for (slot, line) in [first, third] {
            s.release(&slot, &line).unwrap();
        }
        assert_eq!(made(&p), 0);
        // A cap not below max_runs reads a full set as every slot busy.
        let full = slots(&p, 2, &fake);
        let taken: Vec<(PathBuf, String)> = ["dee run=r4", "eve run=r5"]
            .into_iter()
            .map(|holder| full.take_within(holder, 2).unwrap().unwrap())
            .collect();
        let hold = full.admission(Some(2), &p.config.disk, true).unwrap_err();
        assert_eq!(hold.reason, lock_slots::all_busy(2).reason);
        for (slot, line) in taken {
            full.release(&slot, &line).unwrap();
        }
        assert_eq!(made(&p), 0);
    }
}
