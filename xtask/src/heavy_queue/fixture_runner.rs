//! **Fixture proof only.** A [`Runner`] that runs one reviewed job shape and nothing else: a
//! dependency-free `hq-fixture` library built by the pinned cargo under a deny-default Seatbelt
//! profile, in folders a test owns. It ignores the admitted request's program and arguments: the
//! request only names who waits on the run. It never runs agent checkout code, and it proves no
//! same-user immutability, no production identity and no Ghostty speedup.
//!
//! # The job
//!
//! `/usr/bin/sandbox-exec -f <RUN>/ro/profile.sb -D <NAME>=<path> ... <TC>/bin/cargo build
//! --frozen --lib -j 1 --config net.offline=true --target-dir <PKG>/target --manifest-path
//! <PKG>/Cargo.toml`, with cwd `RUN`, a cleared environment plus `PATH=<TC>/bin`,
//! `HOME=<RUN>/home`, `TMPDIR=<RUN>/tmp`, `CARGO_HOME=<RUN>/cargo-home`, `RUSTC=<TC>/bin/rustc`,
//! `CARGO_NET_OFFLINE=true`, `CARGO_INCREMENTAL=0`, `CARGO_TERM_COLOR=never` and `LANG=C`, its own
//! process group, stdin null, and stdout and stderr on one pipe whose write end the runner drops
//! at once. A dispatch spawns it through `posix_spawn(2)` (the private `spawn` module), whose
//! file actions change into a held handle of `RUN` rather than a path, and leave the child only
//! descriptors 0, 1 and 2. `TC` is the canonical sysroot of the pinned rustc; its `bin/rustc`
//! and `bin/cargo` must be regular files at exactly those canonical paths, give the SHA-256
//! digests a person reviewed,
//! and report release 1.99.0. Neither the pinned rustc nor `TC` may lie in a Cargo home or in any
//! part of a rustup home but one installed toolchain, `.rustup/toolchains/<name>`: that compiler
//! distribution is a read-only tool input, used only at its exact configured path, while rustup's
//! proxies, settings and every Cargo home are personal state the fixture never runs or reads. The
//! digests cover the two launchers only, not the driver library or std they load.
//!
//! The job is the runner's own: it does not take the admitted request's environment, working
//! directory or owned folders, only its jobs cap, and runs with the environment above in `RUN`.
//!
//! The pinned rustc comes from the service config's `fixture_rustc` key, and the reviewed
//! digests from its `fixture_rustc_sha256` and `fixture_cargo_sha256` keys, through
//! [`FixtureJob::from_config`]. Nothing is looked up through `PATH`, and with any of the three
//! keys unset no job is made. The configured rustc's digest is checked before it first runs, and
//! both binaries' digests before either reports its version: a mismatch refuses the pin and names
//! the binary, the reviewed digest and the digest found. The digests are checked again before the
//! lock file is generated and at every dispatch, and only there: the commands tests run beside
//! the job ([`FixtureJob::sandboxed`], [`FixtureJob::unsandboxed`]) recheck nothing, and a
//! same-user writer can still change a binary between a check and its run.
//!
//! # The dispatch check
//!
//! Every start rechecks the job's inputs through [`check_inputs`], before it spawns anything and
//! before it records a child: no Cargo config file exists in `RUN`, in any ancestor of `RUN` or in
//! `RUN/cargo-home` (a dangling link counts as one); `TC/bin/rustc` and `TC/bin/cargo` are still
//! regular files at their canonical paths inside `TC`, with their reviewed digests; and
//! `PKG/Cargo.toml`, `PKG/Cargo.lock`, any `PKG/build.rs` and the files under a real `PKG/src`
//! folder are still the same set with the digests recorded once the package was written. It also
//! reads the jobs cap from the job's own cargo invocation ([`invocation_jobs`]): exactly one jobs
//! argument, from 1 to the queue's cap, no jobs key in the job's environment, and no more than the
//! cap the service admitted the run with. With every Cargo config file refused, the command line is
//! the only place the job's jobs can come from. Then `RUN` is opened as a folder handle and
//! refused unless the handle is `RUN` itself: no link at its last name, the system's path for it
//! is `RUN`, and its parent's entry of that name is a folder with the handle's device and inode.
//! The spawn changes into that handle, held from this check through the spawn. Last, the job's
//! program, arguments and environment are built, refusing a NUL byte or a bad variable name. The
//! check only reads. Then the output pipe is made and the spawn is prepared: its file actions and
//! attributes are built and checked, and a descriptor at 0 to 2 (the folder handle or an output)
//! and an empty argv are refused, with no process started. The check, the pipe and the preparation all run before the kqueue, the output
//! file, the reader thread and the spawn, and what they make is dropped on a failure, so a failure
//! of any of them is a start whose spawn was not attempted ([`StartError::SpawnNotAttempted`]):
//! the service ends the run failed and frees its slot on that proof. Any failure after the
//! preparation is an uncertain start, which keeps the slot held, and so is a spawn error from the
//! OS. A same-user writer can still change an input between the check and the spawn.
//!
//! # The profile
//!
//! Deny by default. `dyld-support.sb` is imported for dyld's own bootstrap (the cryptex graft
//! points, and the syscalls and fcntl commands dyld needs); `bsd.sb` and `system.sb` never are.
//! No network. Exec of the two pinned binaries only. Every path comes in as its own `-D`
//! parameter, canonical, absolute, non-empty and of `[A-Za-z0-9/_.-]` only; nothing is joined
//! inside the profile. Reads: `TC`, `PKG`, `RUN`, `/usr/lib`, `/System/Library`, three device
//! files and `/private/etc/ssl/openssl.cnf`, which this toolchain's cargo was seen to need on this
//! machine; metadata and existence only for each ancestor folder of `RUN`, `PKG` and `TC`. Writes:
//! `PKG/target`, `RUN/tmp` and `RUN/cargo-home`. After those allows come denies of every Cargo
//! config file Cargo would read: `.cargo/config.toml` and `.cargo/config` in `RUN` and each of its
//! ancestors, and `config.toml` and `config` in `RUN/cargo-home`. That the later deny wins is not
//! proven by this text; the planted-config test is the proof. A further permission is added only
//! from a recorded denial, never ahead of one.
//!
//! The sysctl names read, each by name and none by prefix, are airlock.sb's list with its
//! `hw.perflevel` prefix spelled out, plus the names std, rustc and cargo read on this machine as
//! far as known: `hw.activecpu`, `hw.cachelinesize`, `hw.cpufamily`, `hw.l2cachesize`,
//! `hw.logicalcpu_max`, `hw.logicalcpu`, `hw.machine`, `hw.memsize`, `hw.model`, `hw.ncpu`,
//! `hw.nperflevels`, `hw.optional.arm.caps`, `hw.optional.neon_fp16`, `hw.osenvironment`,
//! `hw.pagesize_compat`, `hw.physicalcpu_max`, `hw.physicalcpu`, `hw.product`, `hw.target`,
//! `hw.vectorunit`, `kern.hv_vmm_present`, `kern.maxfilesperproc`, `kern.osproductversion`,
//! `kern.osvariant_status`, `kern.osversion`, `kern.secure_kernel`, `machdep.ptrauth_enabled`,
//! `security.mac.lockdown_mode_state`, `sysctl.name2oid`, `vm.malloc_ranges`,
//! `hw.perflevel0.logicalcpu`, `hw.perflevel0.physicalcpu`, `hw.perflevel1.logicalcpu`,
//! `hw.perflevel1.physicalcpu`, `hw.pagesize`, `hw.cputype`, `hw.cpusubtype`,
//! `sysctl.proc_cputype`, `kern.argmax`, `kern.osrelease`, `hw.optional.arm64`,
//! `hw.optional.floatingpoint`, `hw.optional.AdvSIMD`, `hw.optional.neon`,
//! `hw.optional.armv8_crc32`, `hw.optional.armv8_1_atomics`, `hw.optional.armv8_2_sha3`,
//! `hw.optional.armv8_2_sha512`, `hw.optional.arm.FEAT_AES`, `hw.optional.arm.FEAT_PMULL`,
//! `hw.optional.arm.FEAT_SHA1`, `hw.optional.arm.FEAT_SHA256`, `hw.optional.arm.FEAT_SHA3`,
//! `hw.optional.arm.FEAT_SHA512`, `hw.optional.arm.FEAT_CRC32`, `hw.optional.arm.FEAT_LSE`,
//! `hw.optional.arm.FEAT_LSE2`, `hw.optional.arm.FEAT_DotProd`, `hw.optional.arm.FEAT_FP16`,
//! `hw.optional.arm.FEAT_RDM`, `hw.optional.arm.FEAT_FHM`, `hw.optional.arm.FEAT_LRCPC`,
//! `hw.optional.arm.FEAT_LRCPC2`, `hw.optional.arm.FEAT_BF16` and `hw.optional.arm.FEAT_I8MM`.
//! A read of any other name is denied silently, which can change behaviour without an error.
//!
//! # The lifecycle
//!
//! One owner thread per run owns its kqueue, its `waitpid` and its one possible `kill`. A cancel
//! ([`Runner::cancel`]) only triggers an `EVFILT_USER` event on that kqueue; the output reader
//! triggers another at end of file. The kqueue's `EINTR` retries keep the wait's first deadline.
//!
//! A cancel and the run's own completion race on one [`Decision`], under one lock, and the first
//! to take it wins. A cancel that wins returns ok, and the run ends cancelled whatever the owner
//! sees after, its event read or not, with the observed exit code kept apart. The owner gathers
//! its evidence (the reap, the end-of-file wait and the group scan) whether or not a cancel won,
//! then takes the decision as it begins choosing the end; from then on completion has won, a
//! cancel returns an error saying the run already finished, and the run ends as completion
//! decides. So a cancel never returns ok for a run that then ends any other way. A cancelled end
//! still names the run's own held reason after `cancelled` when its evidence would keep the
//! claim too, and a panic after the reap keeps the exit code. Only a cancel the decision accepted
//! leads the owner to signal. Before `start` returns, the child's pid, process group and
//! start time are recorded through [`Completion::spawned`]. If that record fails, `start` still
//! returns ok, so no early end is published; the owner sends the leader one SIGTERM, reaps it and
//! reports `spawn-unrecorded` with the claim held.
//!
//! The slot is freed only on affirmative evidence, in order: A1, `NOTE_EXIT` (or a watch refused
//! with ESRCH) and then a blocking `waitpid` that returns the pid exited; A2, end of file on the
//! output pipe within the bound; A3, a clean scan of the process group through
//! `proc_listpgrppids`, which counts pids, not bytes, where an unreadable scan or a buffer still
//! full after its last retry means `group-live`, and a pid gone between listing and reading is
//! rescanned a bounded number of times and still ends held; A4, the release itself. Every other
//! end keeps the claim with its reason. An accepted cancel ends cancelled even on exit 0, with the
//! exit code kept apart.
//!
//! The leader alone is ever signalled, once, and only while every check holds: no `waitpid` yet, a
//! zero-timeout drain finds no `NOTE_EXIT`, the pid is above 1 and not ours, its parent is us, its
//! start time and group are the recorded ones, and `SIGCHLD` is neither ignored nor
//! `SA_NOCLDWAIT`. A `NOTE_EXIT` that lands between the drain and the `kill` means at most one
//! signal to our own unreaped zombie. A descendant that leaves the group is invisible to A2 and A3.
//!
//! Two known liveness limits, both safe because the claim stays held: when the exit watch or the
//! kqueue fails (other than ESRCH), the owner skips its event loop and blocks in `waitpid`, so it
//! cannot signal on a cancel (an accepted one still ends the run cancelled) and a hung cargo pins
//! it; and when the owner thread cannot be spawned,
//! the owner runs inside `start` and blocks the scheduler for the whole build.
//!
//! # Children outside a dispatch
//!
//! The toolchain probes and `cargo generate-lockfile` run in their own process group, each within
//! its limit ([`PROBE_LIMIT`], [`LOCKFILE_LIMIT`]), so a hung cargo or rustc cannot hold its
//! caller. Each reads its child's identity as a dispatch does, and ends clean only when the child
//! exited, was reaped, left a clean group scan and closed its output. A child past its limit is
//! sent no signal and left unreaped, as a dispatch's owner sends no signal while it waits for an
//! exit. Every other end is an error that says `uncertain`, names the pid, process group and start
//! time, and removes no file; [`is_uncertain`] tells a caller to keep every file such a child may
//! still use.
//!
//! # Child records
//!
//! A caller that must account for every child gives a [`ChildLog`]: the probes and the lock file's
//! cargo through [`FixtureJob::from_config_logged`] and [`FixtureJob::generate_lockfile_logged`],
//! each dispatch through [`FixtureRunner::with_child_log`]. The owner of each child records its
//! start (pid, process group and start time, as the process table gave them right after the
//! spawn), then, after its own `waitpid`, the reap's result with one read of the process group
//! made with no signal; a reap that was not an exit records its signal and raw wait status. With a
//! log, that read must find the group empty: a bounded child ends clean, and a dispatch ends
//! released, only then, so a group of zombies alone keeps the child uncertain or the claim held.
//! Without a log the read is not asked for. A record that cannot be persisted makes a bounded
//! child's end uncertain, and a dispatch's record failure is named by
//! [`FixtureRunner::join_owners`], so the caller never counts such a child as accounted for.
//!
//! The syscalls go through [`Sys`], so unit tests drive identity mismatches, late exits, scan
//! failures and an owner that panics with no process at all.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::config::{Config, personal_tool_state_in, valid_sha256};
use super::request::{JOBS_ENV, JOBS_MAX, argv_jobs};
use super::service::{Completion, Runner, StartError, StartRun};
use super::store::RunId;

#[cfg(target_os = "macos")]
mod spawn;

/// The only toolchain release the fixture runs.
pub const PINNED_RELEASE: &str = "1.99.0";
/// How long the output pipe may stay open after the leader is reaped.
pub const EOF_BOUND: Duration = Duration::from_secs(5);
/// How long `cargo generate-lockfile` may run: an offline lock of a dependency-free package takes
/// seconds, so a cargo still running then is hung.
pub const LOCKFILE_LIMIT: Duration = Duration::from_secs(120);
/// How long one toolchain probe may run: a version or sysroot print is immediate, so one still
/// running then is hung.
pub const PROBE_LIMIT: Duration = Duration::from_secs(30);
/// The end of every uncertain error of a bounded child, which [`is_uncertain`] looks for.
const NO_FILE_REMOVED: &str = "; no file removed";

/// Held reasons, as the end of a run records them. [`HeldReason::text`] names each one.
pub const NOT_EXITED: &str = "not-exited";
pub const NOT_OUR_CHILD: &str = "not-our-child";
pub const NO_EOF: &str = "no-eof";
pub const GROUP_LIVE: &str = "group-live";
/// A logged run whose start or reap record could not be persisted: the log does not account for
/// its child, so its claim is kept.
pub const CHILD_UNLOGGED: &str = "child-unlogged";
pub const WATCH_UNCERTAIN: &str = "watch-uncertain";
pub const SPAWN_UNRECORDED: &str = "spawn-unrecorded";
pub const CANCELLED: &str = "cancelled";
pub const OWNER_FAILED: &str = "owner-failed";

/// Every reason the runners write into a record's `held`, alone or after `cancelled; `. The
/// texts are the constants above, so an older record still reads.
///
/// [`HeldReason::text`], `HeldReason::index` and `HeldReason::next` match every variant
/// with no wildcard, so a new variant does not compile until each names it. [`HeldReason::ALL`]
/// is the walk along `next` from the first variant, and the build fails unless that walk meets
/// each index once, in order, and [`HeldReason::COUNT`] reasons in all; a free const after the
/// impl evaluates it in every build. A variant `next` never reaches is missing from `ALL`; the
/// restart table's own match with no wildcard still forces its rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldReason {
    NotExited,
    NotOurChild,
    NoEof,
    GroupLive,
    ChildUnlogged,
    WatchUncertain,
    SpawnUnrecorded,
    Cancelled,
    OwnerFailed,
}

impl HeldReason {
    /// How many held reasons there are.
    pub const COUNT: usize = 9;
    /// Every held reason, in the walk's order.
    pub const ALL: [Self; Self::COUNT] = Self::walk();

    /// The reason whose text is `text`, or `None` for a text no reason carries.
    pub fn from_text(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|reason| reason.text() == text)
    }

    /// The text a record's `held` carries for this reason.
    pub const fn text(self) -> &'static str {
        match self {
            Self::NotExited => NOT_EXITED,
            Self::NotOurChild => NOT_OUR_CHILD,
            Self::NoEof => NO_EOF,
            Self::GroupLive => GROUP_LIVE,
            Self::ChildUnlogged => CHILD_UNLOGGED,
            Self::WatchUncertain => WATCH_UNCERTAIN,
            Self::SpawnUnrecorded => SPAWN_UNRECORDED,
            Self::Cancelled => CANCELLED,
            Self::OwnerFailed => OWNER_FAILED,
        }
    }

    /// This reason's place in [`Self::ALL`].
    const fn index(self) -> usize {
        match self {
            Self::NotExited => 0,
            Self::NotOurChild => 1,
            Self::NoEof => 2,
            Self::GroupLive => 3,
            Self::ChildUnlogged => 4,
            Self::WatchUncertain => 5,
            Self::SpawnUnrecorded => 6,
            Self::Cancelled => 7,
            Self::OwnerFailed => 8,
        }
    }

    /// The reason after this one in [`Self::ALL`], or `None` after the last.
    const fn next(self) -> Option<Self> {
        match self {
            Self::NotExited => Some(Self::NotOurChild),
            Self::NotOurChild => Some(Self::NoEof),
            Self::NoEof => Some(Self::GroupLive),
            Self::GroupLive => Some(Self::ChildUnlogged),
            Self::ChildUnlogged => Some(Self::WatchUncertain),
            Self::WatchUncertain => Some(Self::SpawnUnrecorded),
            Self::SpawnUnrecorded => Some(Self::Cancelled),
            Self::Cancelled => Some(Self::OwnerFailed),
            Self::OwnerFailed => None,
        }
    }

    /// [`Self::ALL`], walked from the first reason; evaluated at build time, so a walk that skips
    /// or repeats an index, or meets other than [`Self::COUNT`] reasons, fails the build.
    const fn walk() -> [Self; Self::COUNT] {
        let mut all = [Self::NotExited; Self::COUNT];
        let mut met = 0;
        let mut next = Some(Self::NotExited);
        while let Some(reason) = next {
            assert!(
                met < Self::COUNT,
                "the walk meets more than COUNT held reasons"
            );
            assert!(reason.index() == met, "a held reason is out of its place");
            all[met] = reason;
            met += 1;
            next = reason.next();
        }
        assert!(
            met == Self::COUNT,
            "the walk meets fewer than COUNT held reasons"
        );
        all
    }
}

/// Evaluated in every build, so a broken walk fails the build.
const _: [HeldReason; HeldReason::COUNT] = HeldReason::ALL;

/// The dispatch checks, as a start error names them.
pub const CHECK_CARGO_CONFIG: &str = "cargo-config";
pub const CHECK_TOOLCHAIN: &str = "toolchain";
pub const CHECK_PACKAGE: &str = "package";
pub const CHECK_JOBS: &str = "jobs";

/// Every sysctl name the profile lets the job read; the module doc lists the same names.
pub const SYSCTL_NAMES: &[&str] = &[
    "hw.activecpu",
    "hw.cachelinesize",
    "hw.cpufamily",
    "hw.l2cachesize",
    "hw.logicalcpu_max",
    "hw.logicalcpu",
    "hw.machine",
    "hw.memsize",
    "hw.model",
    "hw.ncpu",
    "hw.nperflevels",
    "hw.optional.arm.caps",
    "hw.optional.neon_fp16",
    "hw.osenvironment",
    "hw.pagesize_compat",
    "hw.physicalcpu_max",
    "hw.physicalcpu",
    "hw.product",
    "hw.target",
    "hw.vectorunit",
    "kern.hv_vmm_present",
    "kern.maxfilesperproc",
    "kern.osproductversion",
    "kern.osvariant_status",
    "kern.osversion",
    "kern.secure_kernel",
    "machdep.ptrauth_enabled",
    "security.mac.lockdown_mode_state",
    "sysctl.name2oid",
    "vm.malloc_ranges",
    "hw.perflevel0.logicalcpu",
    "hw.perflevel0.physicalcpu",
    "hw.perflevel1.logicalcpu",
    "hw.perflevel1.physicalcpu",
    "hw.pagesize",
    "hw.cputype",
    "hw.cpusubtype",
    "sysctl.proc_cputype",
    "kern.argmax",
    "kern.osrelease",
    "hw.optional.arm64",
    "hw.optional.floatingpoint",
    "hw.optional.AdvSIMD",
    "hw.optional.neon",
    "hw.optional.armv8_crc32",
    "hw.optional.armv8_1_atomics",
    "hw.optional.armv8_2_sha3",
    "hw.optional.armv8_2_sha512",
    "hw.optional.arm.FEAT_AES",
    "hw.optional.arm.FEAT_PMULL",
    "hw.optional.arm.FEAT_SHA1",
    "hw.optional.arm.FEAT_SHA256",
    "hw.optional.arm.FEAT_SHA3",
    "hw.optional.arm.FEAT_SHA512",
    "hw.optional.arm.FEAT_CRC32",
    "hw.optional.arm.FEAT_LSE",
    "hw.optional.arm.FEAT_LSE2",
    "hw.optional.arm.FEAT_DotProd",
    "hw.optional.arm.FEAT_FP16",
    "hw.optional.arm.FEAT_RDM",
    "hw.optional.arm.FEAT_FHM",
    "hw.optional.arm.FEAT_LRCPC",
    "hw.optional.arm.FEAT_LRCPC2",
    "hw.optional.arm.FEAT_BF16",
    "hw.optional.arm.FEAT_I8MM",
];

/// The first group-scan buffer, in pids; each retry makes it four times larger.
const SCAN_START: usize = 64;
/// Retries of a group scan whose buffer came back full.
const SCAN_RETRIES: usize = 3;
/// Rescans of a group whose listed pid was gone by the time it was read.
const ESRCH_RESCANS: usize = 3;
/// The two user events on a run's kqueue.
const CANCEL_IDENT: usize = 1;
const EOF_IDENT: usize = 2;

/// A path a profile parameter or the layout may use: non-empty, absolute, no `..`, and of
/// `[A-Za-z0-9/_.-]` only, so nothing in it can change how the profile reads.
pub fn check_path(path: &Path) -> Result<(), String> {
    let Some(text) = path.to_str() else {
        return Err(format!("{} is not UTF-8", path.display()));
    };
    if text.is_empty() {
        return Err("an empty path".into());
    }
    if !path.is_absolute() {
        return Err(format!("{text} is not absolute"));
    }
    if path.components().any(|c| c == Component::ParentDir) {
        return Err(format!("{text} has a .. part"));
    }
    if let Some(bad) = text
        .chars()
        .find(|c| !(c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '.' | '-')))
    {
        return Err(format!("{text} has the character {bad:?}"));
    }
    Ok(())
}

fn canonical(path: &Path) -> Result<PathBuf, String> {
    path.canonicalize()
        .map_err(|e| format!("cannot canonicalize {}: {e}", path.display()))
}

/// The folders of one fixture, all canonical and owned by the test that made them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub root: PathBuf,
    pub pkg: PathBuf,
    pub run: PathBuf,
}

impl Layout {
    /// Makes the run folders under `root` (canonical, existing) with `run` below it, not inside
    /// `root/pkg`. `RUN/home` is left empty and read-only.
    pub fn create(root: &Path, run: &Path) -> Result<Self, String> {
        check_path(root)?;
        check_path(run)?;
        if canonical(root)? != root {
            return Err(format!("{} is not canonical", root.display()));
        }
        let pkg = root.join("pkg");
        if !run.starts_with(root) || run == root || run.starts_with(&pkg) {
            return Err(format!(
                "{} is not a folder below {} outside its pkg",
                run.display(),
                root.display()
            ));
        }
        let layout = Self {
            root: root.to_path_buf(),
            pkg,
            run: run.to_path_buf(),
        };
        for dir in [
            layout.run.join("ro"),
            layout.home(),
            layout.tmp(),
            layout.cargo_home(),
            layout.outside(),
            layout.pkg.clone(),
            // Made here: cargo makes a missing target folder through a temporary sibling in
            // PKG, where the profile allows no write.
            layout.pkg_target(),
        ] {
            fs::create_dir_all(&dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
        }
        if canonical(&layout.run)? != layout.run {
            return Err(format!("{} is not canonical", layout.run.display()));
        }
        fs::set_permissions(layout.home(), fs::Permissions::from_mode(0o555))
            .map_err(|e| format!("cannot make {} read-only: {e}", layout.home().display()))?;
        Ok(layout)
    }

    pub fn pkg_target(&self) -> PathBuf {
        self.pkg.join("target")
    }

    pub fn manifest(&self) -> PathBuf {
        self.pkg.join("Cargo.toml")
    }

    pub fn outside(&self) -> PathBuf {
        self.root.join("outside")
    }

    pub fn profile(&self) -> PathBuf {
        self.run.join("ro").join("profile.sb")
    }

    pub fn home(&self) -> PathBuf {
        self.run.join("home")
    }

    pub fn tmp(&self) -> PathBuf {
        self.run.join("tmp")
    }

    pub fn cargo_home(&self) -> PathBuf {
        self.run.join("cargo-home")
    }
}

/// Refuses `path`, named `what`, when it lies in a Cargo home or in a rustup home outside one
/// installed toolchain: personal state whose binaries and proxies the fixture never runs.
fn refuse_tool_home(what: &str, path: &Path) -> Result<(), String> {
    match personal_tool_state_in(path) {
        Some(home) => Err(format!(
            "{what} {} lies in a {home} folder; the fixture uses no Cargo or rustup home",
            path.display()
        )),
        None => Ok(()),
    }
}

/// The SHA-256 digests a person reviewed for the two pinned binaries, as the service config's
/// `fixture_rustc_sha256` and `fixture_cargo_sha256` give them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewedDigests {
    pub rustc: String,
    pub cargo: String,
}

/// `tool`'s bytes give the `reviewed` SHA-256. The error names the binary, the reviewed digest
/// and the digest found.
pub fn check_digest(tool: &Path, reviewed: &str) -> Result<(), String> {
    let found = sha256_file(tool)?;
    if found != reviewed {
        return Err(format!(
            "{} does not match its reviewed digest: expected SHA-256 {reviewed}, found {found}",
            tool.display()
        ));
    }
    Ok(())
}

/// The pinned toolchain: its canonical sysroot and the reviewed digests of its two binaries,
/// which their bytes matched at the pin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toolchain {
    pub tc: PathBuf,
    pub rustc_sha256: String,
    pub cargo_sha256: String,
}

impl Toolchain {
    pub fn rustc(&self) -> PathBuf {
        self.tc.join("bin").join("rustc")
    }

    pub fn cargo(&self) -> PathBuf {
        self.tc.join("bin").join("cargo")
    }

    /// Both binaries' bytes still give the reviewed digests this toolchain carries.
    pub fn check_digests(&self) -> Result<(), String> {
        check_digest(&self.rustc(), &self.rustc_sha256)?;
        check_digest(&self.cargo(), &self.cargo_sha256)
    }

    /// Pins the toolchain of `rustc`, an absolute path that is never looked up through `PATH`
    /// and is made canonical before any check or probe, so a link cannot run another binary:
    /// `rustc` must give the reviewed rustc digest before it runs; its sysroot must pass
    /// [`Toolchain::from_sysroot`]; then both binaries must report the pinned release. Every probe
    /// runs with a cleared environment and the layout's folders.
    pub fn pin(rustc: &Path, reviewed: &ReviewedDigests, layout: &Layout) -> Result<Self, String> {
        Self::pin_logged(rustc, reviewed, layout, None)
    }

    /// [`Toolchain::pin`], each probe's start and reap recorded in `log` when given.
    pub fn pin_logged(
        rustc: &Path,
        reviewed: &ReviewedDigests,
        layout: &Layout,
        log: Option<&dyn ChildLog>,
    ) -> Result<Self, String> {
        if !rustc.is_absolute() {
            return Err(format!(
                "the pinned rustc {} is not absolute",
                rustc.display()
            ));
        }
        // Both as written and as resolved, so neither a path nor a link into a home passes.
        refuse_tool_home("the pinned rustc", rustc)?;
        let rustc = &canonical(rustc)?;
        refuse_tool_home("the pinned rustc", rustc)?;
        check_digest(rustc, &reviewed.rustc)?;
        let sysroot = probe(rustc, &["--print", "sysroot"], layout, None, log)?;
        let pinned = Self::from_sysroot(Path::new(sysroot.trim()), reviewed)?;
        let rustc_vv = probe(&pinned.rustc(), &["-vV"], layout, Some(&pinned.tc), log)?;
        let cargo_v = probe(&pinned.cargo(), &["-V"], layout, Some(&pinned.tc), log)?;
        check_versions(&rustc_vv, &cargo_v)?;
        Ok(pinned)
    }

    /// The toolchain at `sysroot`, made canonical as `TC`: `TC/bin/rustc` and `TC/bin/cargo`
    /// must be regular files at exactly those canonical paths, so neither is a proxy, and must
    /// give the `reviewed` digests, which the toolchain then carries. Nothing runs.
    pub fn from_sysroot(sysroot: &Path, reviewed: &ReviewedDigests) -> Result<Self, String> {
        let tc = canonical(sysroot)?;
        check_path(&tc)?;
        refuse_tool_home("the toolchain", &tc)?;
        let pinned = Self {
            tc,
            rustc_sha256: reviewed.rustc.clone(),
            cargo_sha256: reviewed.cargo.clone(),
        };
        for tool in [pinned.rustc(), pinned.cargo()] {
            let meta = fs::symlink_metadata(&tool)
                .map_err(|e| format!("cannot read {}: {e}", tool.display()))?;
            check_tool_path(
                &pinned.tc,
                &tool,
                &canonical(&tool)?,
                meta.file_type().is_file(),
            )?;
        }
        pinned.check_digests()?;
        Ok(pinned)
    }
}

/// A pinned binary is a regular file whose canonical path is the path it is run by, inside `tc`.
pub fn check_tool_path(
    tc: &Path,
    tool: &Path,
    canonical: &Path,
    regular_file: bool,
) -> Result<(), String> {
    if !regular_file {
        return Err(format!("{} is not a regular file", tool.display()));
    }
    if canonical != tool || !canonical.starts_with(tc) {
        return Err(format!(
            "{} resolves to {}, not to itself inside {}",
            tool.display(),
            canonical.display(),
            tc.display()
        ));
    }
    Ok(())
}

/// `rustc -vV` and `cargo -V` both report the pinned release.
pub fn check_versions(rustc_vv: &str, cargo_v: &str) -> Result<(), String> {
    let release = format!("release: {PINNED_RELEASE}");
    if !rustc_vv.lines().any(|line| line.trim() == release) {
        return Err(format!("rustc is not {PINNED_RELEASE}: {rustc_vv:?}"));
    }
    let cargo = format!("cargo {PINNED_RELEASE}");
    let first = cargo_v.lines().next().unwrap_or_default().trim();
    if first != cargo && !first.starts_with(&format!("{cargo} ")) {
        return Err(format!("cargo is not {PINNED_RELEASE}: {cargo_v:?}"));
    }
    Ok(())
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    Ok(Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// The digest of `path`, which must be a regular file itself, never a link to one.
fn regular_digest(path: &Path) -> Result<String, String> {
    let meta =
        fs::symlink_metadata(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if !meta.file_type().is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    sha256_file(path)
}

/// The SHA-256 of every package input the job builds from, by path: `PKG/Cargo.toml`,
/// `PKG/Cargo.lock`, `PKG/build.rs` when it exists, since Cargo builds it unasked, and every
/// file under `PKG/src`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PackageDigests {
    pub files: BTreeMap<PathBuf, String>,
}

impl PackageDigests {
    /// Reads the digests as the files are now. `src` itself must be a real folder, and anything
    /// under it that is neither a folder nor a regular file is refused, so no link can point the
    /// build elsewhere.
    pub fn read(pkg: &Path) -> Result<Self, String> {
        let mut files = BTreeMap::new();
        for file in [pkg.join("Cargo.toml"), pkg.join("Cargo.lock")] {
            let digest = regular_digest(&file)?;
            files.insert(file, digest);
        }
        let build = pkg.join("build.rs");
        match fs::symlink_metadata(&build) {
            Ok(_) => {
                let digest = regular_digest(&build)?;
                files.insert(build, digest);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot read {}: {e}", build.display())),
        }
        let src = pkg.join("src");
        let src_meta = fs::symlink_metadata(&src)
            .map_err(|e| format!("cannot read {}: {e}", src.display()))?;
        if !src_meta.is_dir() {
            return Err(format!("{} is not a folder", src.display()));
        }
        let mut todo = vec![src];
        while let Some(dir) = todo.pop() {
            let entries =
                fs::read_dir(&dir).map_err(|e| format!("cannot list {}: {e}", dir.display()))?;
            for entry in entries {
                let path = entry
                    .map_err(|e| format!("cannot list {}: {e}", dir.display()))?
                    .path();
                let meta = fs::symlink_metadata(&path)
                    .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
                if meta.is_dir() {
                    todo.push(path);
                } else {
                    let digest = regular_digest(&path)?;
                    files.insert(path, digest);
                }
            }
        }
        Ok(Self { files })
    }
}

/// Why `path` counts as present, or `None` when nothing is there. A dangling link is present,
/// and so is a path whose lookup fails for any reason but absence, so the check fails closed.
fn present(path: &Path) -> Option<String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Some(format!("{} exists", path.display())),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            None
        }
        Err(e) => Some(format!("{} cannot be checked ({e})", path.display())),
    }
}

/// The dispatch check: every Cargo config file Cargo would read from `layout` is absent, the two
/// pinned binaries of `toolchain` still give their reviewed digests, and the package matches
/// `package`. The error
/// names the check and the path.
pub fn check_inputs(
    layout: &Layout,
    toolchain: &Toolchain,
    package: &PackageDigests,
) -> Result<(), String> {
    let mut configs = Vec::new();
    for dir in layout.run.ancestors() {
        configs.push(dir.join(".cargo").join("config.toml"));
        configs.push(dir.join(".cargo").join("config"));
    }
    configs.push(layout.cargo_home().join("config.toml"));
    configs.push(layout.cargo_home().join("config"));
    if let Some(found) = configs.iter().find_map(|file| present(file)) {
        return Err(format!("dispatch check {CHECK_CARGO_CONFIG}: {found}"));
    }
    let toolchain_err = |e: String| format!("dispatch check {CHECK_TOOLCHAIN}: {e}");
    for (tool, reviewed) in [
        (toolchain.rustc(), &toolchain.rustc_sha256),
        (toolchain.cargo(), &toolchain.cargo_sha256),
    ] {
        let meta = fs::symlink_metadata(&tool)
            .map_err(|e| toolchain_err(format!("cannot read {}: {e}", tool.display())))?;
        check_tool_path(
            &toolchain.tc,
            &tool,
            &canonical(&tool).map_err(toolchain_err)?,
            meta.file_type().is_file(),
        )
        .map_err(toolchain_err)?;
        check_digest(&tool, reviewed).map_err(toolchain_err)?;
    }
    let package_err = |e: String| format!("dispatch check {CHECK_PACKAGE}: {e}");
    let now = PackageDigests::read(&layout.pkg).map_err(package_err)?;
    if let Some(gone) = package.files.keys().find(|f| !now.files.contains_key(*f)) {
        return Err(package_err(format!("{} was removed", gone.display())));
    }
    for (file, digest) in &now.files {
        match package.files.get(file) {
            None => return Err(package_err(format!("{} was added", file.display()))),
            Some(recorded) if recorded != digest => {
                return Err(package_err(format!(
                    "{} has SHA-256 {digest}, not {recorded} as recorded",
                    file.display()
                )));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// The jobs a cargo invocation with `args` and the whole environment `env` compiles with, when no
/// cargo config file is read: its one jobs argument, from 1 to [`JOBS_MAX`]. No jobs argument, two
/// of them, a value that is no cap, or a jobs key in `env` proves none.
pub fn invocation_jobs(args: &[OsString], env: &[(&str, OsString)]) -> Result<u32, String> {
    if env.iter().any(|(key, _)| *key == JOBS_ENV) {
        return Err(format!("the job's environment sets {JOBS_ENV}"));
    }
    let args: Vec<String> = args
        .iter()
        .map(|arg| {
            arg.to_str()
                .map(str::to_string)
                .ok_or_else(|| format!("the job's argument {arg:?} is not UTF-8"))
        })
        .collect::<Result<_, _>>()?;
    let found = argv_jobs(&args);
    let [one] = found.as_slice() else {
        return Err(format!(
            "the job's cargo arguments set jobs {} times, not once",
            found.len()
        ));
    };
    match &one.value {
        Ok(jobs) if (1..=JOBS_MAX).contains(jobs) => Ok(*jobs),
        Ok(jobs) => Err(format!(
            "`{}` sets {jobs}, not 1 to {JOBS_MAX}",
            one.written
        )),
        Err(why) => Err(format!("`{}`: {why}", one.written)),
    }
}

/// A dispatch's refusal when the run folder's handle cannot be proved to be the run folder; the
/// step follows it.
const RUN_FOLDER_REFUSED: &str = "dispatch check run-folder: the run folder could not be proved to be the folder the job was \
     made in, so no process was started";

/// A dispatch's refusal when the output pipe cannot be made or the spawn cannot be prepared; the
/// cause follows it.
const SPAWN_SETUP_REFUSED: &str =
    "spawn setup: the spawn could not be prepared, so no process was started";

/// The sandbox launcher every sandboxed fixture command runs.
const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// `sandbox-exec`'s arguments: the profile, one `-D NAME=path` per parameter, then `tool` and
/// its `args`.
fn sandbox_args<S: AsRef<OsStr>>(
    profile: &Path,
    params: &[(String, PathBuf)],
    tool: &Path,
    args: &[S],
) -> Vec<OsString> {
    let mut argv = vec![OsString::from("-f"), profile.into()];
    for (name, path) in params {
        let mut define = OsString::from(format!("{name}="));
        define.push(path.as_os_str());
        argv.push("-D".into());
        argv.push(define);
    }
    argv.push(tool.into());
    argv.extend(args.iter().map(|a| a.as_ref().to_os_string()));
    argv
}

/// The cleared environment every fixture process gets; `PATH` and `RUSTC` only once `TC` is
/// known.
fn fixture_env(layout: &Layout, tc: Option<&Path>) -> Vec<(&'static str, OsString)> {
    let mut env = Vec::new();
    if let Some(tc) = tc {
        env.push(("PATH", tc.join("bin").into_os_string()));
        env.push(("RUSTC", tc.join("bin").join("rustc").into_os_string()));
    }
    env.extend([
        ("HOME", layout.home().into_os_string()),
        ("TMPDIR", layout.tmp().into_os_string()),
        ("CARGO_HOME", layout.cargo_home().into_os_string()),
        ("CARGO_NET_OFFLINE", "true".into()),
        ("CARGO_INCREMENTAL", "0".into()),
        ("CARGO_TERM_COLOR", "never".into()),
        ("LANG", "C".into()),
    ]);
    env
}

/// Runs a pre-run probe outside the sandbox, bounded by [`PROBE_LIMIT`], and returns its stdout; a
/// failure is an error. With `log`, the probe's start and reap are recorded there.
fn probe(
    program: &Path,
    args: &[&str],
    layout: &Layout,
    tc: Option<&Path>,
    log: Option<&dyn ChildLog>,
) -> Result<String, String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .env_clear()
        .envs(fixture_env(layout, tc))
        .current_dir(&layout.run);
    let what = format!("{} {args:?}", program.display());
    let out = run_bounded(cmd, &what, PROBE_LIMIT, log)?;
    if out.code != 0 {
        return Err(format!(
            "{what} failed with exit code {}: {}",
            out.code,
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    String::from_utf8(out.stdout).map_err(|_| format!("{} printed no UTF-8", program.display()))
}

/// What a bounded child left once its end was proven clean.
struct Bounded {
    code: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// Runs `cmd` in its own process group with stdin null, and ends clean only when the child exited
/// within `limit`, was reaped and left a clean group, and both its outputs closed within one
/// [`EOF_BOUND`] from the reap, a deadline stdout and stderr share. Any other end is an
/// uncertain error that names the child and removes nothing.
/// With `log`, the child's start and its reap are recorded there ([`bounded_end_logged`]).
fn run_bounded(
    mut cmd: Command,
    what: &str,
    limit: Duration,
    log: Option<&dyn ChildLog>,
) -> Result<Bounded, String> {
    let kq = Arc::new(Kqueue::new().map_err(|e| format!("cannot make a kqueue for {what}: {e}"))?);
    let mut sys = RealSys::new(kq, Arc::new(Decision::default()));
    // Before the spawn, so a kernel that would reap the child for us refuses with nothing started.
    check_children_kept(&mut sys)?;
    cmd.process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("cannot run {what}: {e}"))?;
    // Read from the start, so a full pipe never holds the child.
    let stdout = drain(child.stdout.take(), "child-stdout");
    let stderr = drain(child.stderr.take(), "child-stderr");
    let pid = i32::try_from(child.id()).map_err(|_| {
        format!(
            "{what} uncertain: its pid {} is out of range; pgid unproven, start time \
             unproven{NO_FILE_REMOVED}",
            child.id()
        )
    })?;
    // The std handle never waits: the raw reap below alone reaps the child.
    let (code, info) = bounded_end_logged(&mut sys, pid, what, limit, log)?;
    // One deadline for both pipes, so the two waits together never pass the bound.
    let deadline = Instant::now() + EOF_BOUND;
    let read = |name: &str, rx: mpsc::Receiver<io::Result<Vec<u8>>>| {
        let left = deadline.saturating_duration_since(Instant::now());
        let reason = match rx.recv_timeout(left) {
            Ok(Ok(bytes)) => return Ok(bytes),
            Ok(Err(e)) => format!("its {name} could not be read: {e}"),
            Err(mpsc::RecvTimeoutError::Timeout) => format!("its {name} stayed open"),
            Err(mpsc::RecvTimeoutError::Disconnected) => format!("its {name} reader did not start"),
        };
        Err(uncertain(what, &reason, pid, Identity::Proven(info)))
    };
    let stdout = read("stdout", stdout)?;
    let stderr = read("stderr", stderr)?;
    Ok(Bounded {
        code,
        stdout,
        stderr,
    })
}

/// Reads `pipe` to its end on its own thread. The receiver gets the bytes, or is dropped with no
/// answer when the thread cannot start.
fn drain<R: Read + Send + 'static>(
    pipe: Option<R>,
    name: &str,
) -> mpsc::Receiver<io::Result<Vec<u8>>> {
    let (tx, rx) = mpsc::channel();
    if let Some(mut pipe) = pipe {
        let _ = thread::Builder::new()
            .name(format!("hq-fixture-{name}"))
            .spawn(move || {
                let mut buf = Vec::new();
                let _ = tx.send(pipe.read_to_end(&mut buf).map(|_| buf));
            });
    }
    rx
}

/// [`bounded_end_logged`] with no child log.
#[cfg(test)]
fn bounded_end(
    sys: &mut dyn Sys,
    pid: i32,
    what: &str,
    limit: Duration,
) -> Result<(i32, ProcInfo), String> {
    bounded_end_logged(sys, pid, what, limit, None)
}

/// Waits up to `limit` for child `pid` of a bounded run to exit, then reaps it and scans its group.
/// Its identity is read as a dispatch reads its child's: its parent is us and its group is its own
/// pid. Ok, with its exit code and that identity, only when it exited, was reaped, and the group
/// scan ([`group_scan`]) holds; with `log`, only when that scan also read the group empty, since
/// a record of a group not read empty does not account for the child. A timeout sends no signal,
/// as a dispatch's owner sends no signal while it waits for an exit, and leaves the child
/// unreaped. Every other end is an uncertain error.
///
/// With `log`, the child's start is recorded once its identity is read, and the reap's result,
/// with the group read after it, once `waitpid` returns. A record that fails makes the end
/// uncertain, once the child's own evidence is gathered; a child never reaped has a start record
/// and no reap record, so its caller cannot count it as accounted for.
fn bounded_end_logged(
    sys: &mut dyn Sys,
    pid: i32,
    what: &str,
    limit: Duration,
    log: Option<&dyn ChildLog>,
) -> Result<(i32, ProcInfo), String> {
    let own = sys.own_pid();
    let identity = match sys.proc_info(pid) {
        Ok(info) if info.ppid == own && info.pgid == pid => Identity::Proven(info),
        Ok(_) => Identity::Mismatch,
        Err(_) => Identity::Unreadable,
    };
    let child = child_start(what, pid, identity);
    let mut unrecorded = log.and_then(|log| log.started(&child).err());
    let mut exited = match sys.watch_exit(pid) {
        Ok(()) => false,
        Err(libc::ESRCH) => true,
        // A blocking reap could wait forever, so the end stays unproven.
        Err(errno) => {
            return Err(uncertain(
                what,
                &format!("its exit could not be watched (errno {errno})"),
                pid,
                identity,
            ));
        }
    };
    let deadline = Instant::now() + limit;
    while !exited {
        let left = deadline.saturating_duration_since(Instant::now());
        match sys.next_event(Some(left)) {
            Ok(Some(Event::Exit)) => exited = true,
            // Nothing posts a cancel or an end of file to this kqueue.
            Ok(Some(Event::Cancel | Event::Eof)) => {}
            Ok(None) => {
                return Err(uncertain(
                    what,
                    &format!("it did not exit within {limit:?} and was sent no signal"),
                    pid,
                    identity,
                ));
            }
            Err(errno) => {
                return Err(uncertain(
                    what,
                    &format!("its exit watch failed (errno {errno})"),
                    pid,
                    identity,
                ));
            }
        }
    }
    let waited = sys.reap(pid);
    // One read after the reap, with no signal, so the record and the check below see the same
    // listing. Without a log it is read only where the check needs it.
    let scan = match (waited, identity) {
        (Ok(wait), Identity::Proven(info)) if log.is_some() || matches!(wait, Wait::Exited(_)) => {
            Some(group_scan(sys, info.pgid))
        }
        _ => None,
    };
    if let (Some(log), Ok(wait)) = (log, waited) {
        let reap = ChildReap::of(child.clone(), wait, scan.and_then(|(_, empty)| empty));
        if let Err(e) = log.reaped(&reap)
            && unrecorded.is_none()
        {
            unrecorded = Some(e);
        }
    }
    let code = match waited {
        Ok(Wait::Exited(code)) => code,
        Ok(Wait::NotExited { signal, raw }) => {
            return Err(uncertain(
                what,
                &format!(
                    "it was reaped but did not exit (signal {}, raw wait status {raw})",
                    signal.map_or_else(|| "none".to_string(), |s| s.to_string())
                ),
                pid,
                identity,
            ));
        }
        Err(errno) => {
            return Err(uncertain(
                what,
                &format!("it could not be reaped (errno {errno})"),
                pid,
                identity,
            ));
        }
    };
    let Identity::Proven(info) = identity else {
        return Err(uncertain(
            what,
            "its parent and group were not proven, so its group was not scanned",
            pid,
            identity,
        ));
    };
    if !scan.is_some_and(|(clean, _)| clean) {
        return Err(uncertain(
            what,
            "its process group was not proven clean",
            pid,
            identity,
        ));
    }
    if log.is_some() && scan.and_then(|(_, empty)| empty) != Some(true) {
        return Err(uncertain(
            what,
            "its process group was not read empty after the reap",
            pid,
            identity,
        ));
    }
    if let Some(e) = unrecorded {
        return Err(uncertain(
            what,
            &format!("its child record could not be persisted ({e})"),
            pid,
            identity,
        ));
    }
    Ok((code, info))
}

/// A bounded child's uncertain end: why, then its pid, process group and start time, so an
/// operator can find what may still run.
fn uncertain(what: &str, reason: &str, pid: i32, identity: Identity) -> String {
    let (pgid, start) = match identity {
        Identity::Proven(info) => (info.pgid.to_string(), info.start.to_string()),
        Identity::Mismatch | Identity::Unreadable => ("unproven".into(), "unproven".into()),
    };
    format!(
        "{what} uncertain: {reason}; pid {pid}, pgid {pgid}, start time {start}{NO_FILE_REMOVED}"
    )
}

/// Whether `err` carries a bounded child's uncertain end. Such a child may still run in the files
/// its caller made, so the caller keeps them and reports the child it names.
pub fn is_uncertain(err: &str) -> bool {
    err.contains(" uncertain: ") && err.contains(NO_FILE_REMOVED)
}

/// One child the fixture ran, as the process table named it right after its spawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildStart {
    /// What the child is: a probe's command, `cargo generate-lockfile`, or a dispatch's run id.
    pub what: String,
    pub pid: i32,
    /// `None` when the process table did not prove the child's parent and group.
    pub pgid: Option<i32>,
    /// Microseconds since the epoch; `None` with an unproven identity.
    pub start_time: Option<u64>,
}

/// What a child's owner saw at its own `waitpid`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildReap {
    pub child: ChildStart,
    /// The exit code `waitpid` gave; `None` for an end that was not an exit.
    pub exit: Option<i32>,
    /// The signal that ended the child, `WTERMSIG`; `None` for an exit or another end.
    pub signal: Option<i32>,
    /// The raw wait status of an end that was not an exit; `None` for an exit, whose code
    /// gives the whole status.
    pub raw_status: Option<i32>,
    /// Whether the one listing of the child's process group read after the reap, with no signal,
    /// was empty; `None` when no listing was read whole. Only `Some(true)` accounts for the child.
    pub group_empty: Option<bool>,
}

impl ChildReap {
    /// The record of `child`'s reap as `waitpid` answered `wait`, with the group read after it.
    pub(crate) fn of(child: ChildStart, wait: Wait, group_empty: Option<bool>) -> Self {
        let (exit, signal, raw_status) = match wait {
            Wait::Exited(code) => (Some(code), None, None),
            Wait::NotExited { signal, raw } => (None, signal, Some(raw)),
        };
        Self {
            child,
            exit,
            signal,
            raw_status,
            group_empty,
        }
    }
}

/// Where the owner of each child persists its start and its reap. An error means the record is
/// not persisted, so the child is not accounted for.
pub trait ChildLog: Send + Sync {
    fn started(&self, child: &ChildStart) -> Result<(), String>;
    fn reaped(&self, reap: &ChildReap) -> Result<(), String>;
}

fn child_start(what: &str, pid: i32, identity: Identity) -> ChildStart {
    let (pgid, start_time) = match identity {
        Identity::Proven(info) => (Some(info.pgid), Some(info.start)),
        Identity::Mismatch | Identity::Unreadable => (None, None),
    };
    ChildStart {
        what: what.to_string(),
        pid,
        pgid,
        start_time,
    }
}

/// What the profile is rendered from: the four canonical roots of one fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileInputs {
    pub root: PathBuf,
    pub pkg: PathBuf,
    pub run: PathBuf,
    pub tc: PathBuf,
}

impl ProfileInputs {
    /// Every `-D` parameter, in order, each checked by [`check_path`]. `ANC<n>` are the ancestor
    /// folders that get metadata only; `CFG<n>` are the Cargo config files denied.
    pub fn params(&self) -> Result<Vec<(String, PathBuf)>, String> {
        let cargo_home = self.run.join("cargo-home");
        let mut params: Vec<(String, PathBuf)> = [
            ("TC", self.tc.clone()),
            ("TC_CARGO", self.tc.join("bin").join("cargo")),
            ("TC_RUSTC", self.tc.join("bin").join("rustc")),
            ("TC_LIB", self.tc.join("lib")),
            ("ROOT", self.root.clone()),
            ("PKG", self.pkg.clone()),
            ("PKG_TARGET", self.pkg.join("target")),
            ("RUN", self.run.clone()),
            ("RUN_TMP", self.run.join("tmp")),
            ("CARGO_HOME", cargo_home.clone()),
        ]
        .into_iter()
        .map(|(name, path)| (name.to_string(), path))
        .collect();
        let ancestors: BTreeSet<PathBuf> = [&self.run, &self.pkg, &self.tc]
            .into_iter()
            .flat_map(|p| p.ancestors().skip(1).map(Path::to_path_buf))
            .collect();
        for (i, dir) in ancestors.into_iter().enumerate() {
            params.push((format!("ANC{i}"), dir));
        }
        let mut configs = Vec::new();
        for dir in self.run.ancestors() {
            configs.push(dir.join(".cargo").join("config.toml"));
            configs.push(dir.join(".cargo").join("config"));
        }
        configs.push(cargo_home.join("config.toml"));
        configs.push(cargo_home.join("config"));
        for (i, file) in configs.into_iter().enumerate() {
            params.push((format!("CFG{i}"), file));
        }
        for (name, path) in &params {
            check_path(path).map_err(|e| format!("profile parameter {name}: {e}"))?;
        }
        Ok(params)
    }

    /// The profile text. It names parameters only; no path is written into it.
    pub fn render(&self) -> Result<String, String> {
        let params = self.params()?;
        let literals = |prefix: &str| -> String {
            params
                .iter()
                .filter(|(name, _)| name.starts_with(prefix))
                .map(|(name, _)| format!("\n  (literal (param \"{name}\"))"))
                .collect()
        };
        let sysctls: String = SYSCTL_NAMES
            .iter()
            .map(|name| format!("\n  (sysctl-name \"{name}\")"))
            .collect();
        let ancestors = literals("ANC");
        let configs = literals("CFG");
        Ok([
            "(version 1)".to_string(),
            "(deny default)".to_string(),
            "(import \"dyld-support.sb\")".to_string(),
            "(deny network*)".to_string(),
            "(allow process-fork)".to_string(),
            "(allow process-exec\n  (literal (param \"TC_CARGO\"))\n  (literal (param \"TC_RUSTC\")))"
                .to_string(),
            "(allow signal (target self))".to_string(),
            "(allow process-info* (target self))".to_string(),
            format!("(allow sysctl-read{sysctls})"),
            format!("(allow file-read-metadata file-test-existence{ancestors})"),
            [
                "(allow file-read* file-test-existence",
                "  (subpath (param \"TC\"))",
                "  (subpath (param \"PKG\"))",
                "  (subpath (param \"RUN\"))",
                "  (subpath \"/usr/lib\")",
                "  (subpath \"/System/Library\")",
                "  (literal \"/dev/null\")",
                // Observed for this toolchain's cargo on this machine only: the read was refused
                // at start and the build stopped, and OPENSSL_CONF=/dev/null did not avoid the
                // read. Not a claim about every library a cargo can link.
                "  (literal \"/private/etc/ssl/openssl.cnf\")",
                "  (literal \"/dev/urandom\")",
                "  (literal \"/dev/random\"))",
            ]
            .join("\n"),
            [
                "(allow file-map-executable",
                "  (subpath (param \"TC_LIB\"))",
                "  (subpath \"/usr/lib\")",
                "  (subpath \"/System/Library\"))",
            ]
            .join("\n"),
            [
                "(allow file-write*",
                "  (subpath (param \"PKG_TARGET\"))",
                "  (subpath (param \"RUN_TMP\"))",
                "  (subpath (param \"CARGO_HOME\")))",
            ]
            .join("\n"),
            // After every allow, so a config file inside an allowed folder is still denied.
            format!("(deny file-read* file-test-existence file-write*{configs})"),
        ]
        .join("\n")
            + "\n")
    }
}

/// One of the two pinned binaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Cargo,
    Rustc,
}

/// The reviewed job and the commands its tests run beside it.
#[derive(Debug, Clone)]
pub struct FixtureJob {
    layout: Layout,
    toolchain: Toolchain,
    /// Recorded once the package is written; every dispatch rechecks against it.
    package: Option<PackageDigests>,
}

impl FixtureJob {
    /// Makes the layout, pins the toolchain of the rustc that `config` names in `fixture_rustc`
    /// against the reviewed digests in `fixture_rustc_sha256` and `fixture_cargo_sha256`, and
    /// writes the profile read-only. With any of the three keys unset or a digest malformed, or
    /// when the configured rustc's bytes differ from its reviewed digest, it refuses before making
    /// anything: the rustc is never looked up through `PATH` or guessed, and no digest is taken
    /// from the binary itself.
    pub fn from_config(config: &Config, root: &Path, run: &Path) -> Result<Self, String> {
        Self::from_config_logged(config, root, run, None)
    }

    /// [`FixtureJob::from_config`], each toolchain probe's start and reap recorded in `log` when
    /// given.
    pub fn from_config_logged(
        config: &Config,
        root: &Path,
        run: &Path,
        log: Option<&dyn ChildLog>,
    ) -> Result<Self, String> {
        let rustc = config.fixture_rustc.as_deref().ok_or_else(|| {
            "the service config sets no `fixture_rustc`, so the fixture has no pinned rustc"
                .to_string()
        })?;
        let digest = |key: &str, value: &Option<String>| match value {
            Some(digest) if valid_sha256(digest) => Ok(digest.clone()),
            Some(digest) => Err(format!(
                "the service config's `{key}` {digest:?} is not a SHA-256 of 64 lowercase hex \
                 digits"
            )),
            None => Err(format!(
                "the service config sets no `{key}`, so the pinned binaries have no reviewed \
                 digest"
            )),
        };
        let reviewed = ReviewedDigests {
            rustc: digest("fixture_rustc_sha256", &config.fixture_rustc_sha256)?,
            cargo: digest("fixture_cargo_sha256", &config.fixture_cargo_sha256)?,
        };
        Self::prepare(rustc, &reviewed, root, run, log)
    }

    fn prepare(
        rustc: &Path,
        reviewed: &ReviewedDigests,
        root: &Path,
        run: &Path,
        log: Option<&dyn ChildLog>,
    ) -> Result<Self, String> {
        // Before the layout, so a rustc whose bytes were not reviewed leaves nothing made.
        check_digest(rustc, &reviewed.rustc)?;
        let layout = Layout::create(root, run)?;
        let toolchain = Toolchain::pin_logged(rustc, reviewed, &layout, log)?;
        let job = Self {
            layout,
            toolchain,
            package: None,
        };
        job.write_profile()?;
        Ok(job)
    }

    /// Records the digests of the package inputs, which every dispatch then rechecks. Called once
    /// `PKG/Cargo.toml`, `PKG/Cargo.lock` and `PKG/src` are written; a job with none recorded
    /// refuses every dispatch. It records once only, so a later change cannot be recorded over.
    pub fn record_package(&mut self) -> Result<(), String> {
        if self.package.is_some() {
            return Err(format!(
                "the package digests for {} are already recorded",
                self.layout.pkg.display()
            ));
        }
        self.package = Some(PackageDigests::read(&self.layout.pkg)?);
        Ok(())
    }

    pub fn package(&self) -> Option<&PackageDigests> {
        self.package.as_ref()
    }

    /// [`check_inputs`] against what this job recorded, then the job's own jobs cap against
    /// `admitted`, the cap the service admitted the run with.
    pub fn check_dispatch(&self, admitted: u32) -> Result<(), String> {
        let package = self.package.as_ref().ok_or_else(|| {
            format!(
                "dispatch check {CHECK_PACKAGE}: no digests were recorded for {}",
                self.layout.pkg.display()
            )
        })?;
        check_inputs(&self.layout, &self.toolchain, package)?;
        let jobs_err = |e: String| format!("dispatch check {CHECK_JOBS}: {e}");
        let jobs = self.jobs().map_err(jobs_err)?;
        if jobs > admitted {
            return Err(jobs_err(format!(
                "the job compiles with {jobs} jobs, above the {admitted} the run was admitted with"
            )));
        }
        Ok(())
    }

    /// The jobs the job's cargo compiles with, from [`FixtureJob::build_args`] and the job's
    /// environment.
    pub fn jobs(&self) -> Result<u32, String> {
        invocation_jobs(
            &self.build_args(),
            &fixture_env(&self.layout, Some(&self.toolchain.tc)),
        )
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub fn toolchain(&self) -> &Toolchain {
        &self.toolchain
    }

    pub fn inputs(&self) -> ProfileInputs {
        ProfileInputs {
            root: self.layout.root.clone(),
            pkg: self.layout.pkg.clone(),
            run: self.layout.run.clone(),
            tc: self.toolchain.tc.clone(),
        }
    }

    fn write_profile(&self) -> Result<(), String> {
        let text = self.inputs().render()?;
        let path = self.layout.profile();
        match fs::read_to_string(&path) {
            Ok(found) if found == text => return Ok(()),
            Ok(_) => return Err(format!("{} holds another profile", path.display())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        }
        fs::write(&path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o444))
            .map_err(|e| format!("cannot make {} read-only: {e}", path.display()))
    }

    fn tool(&self, tool: Tool) -> PathBuf {
        match tool {
            Tool::Cargo => self.toolchain.cargo(),
            Tool::Rustc => self.toolchain.rustc(),
        }
    }

    /// `tool` with `args` under the profile, with the fixture's cwd, environment and own process
    /// group, and stdin null. Unlike a dispatch, it rechecks no digest.
    pub fn sandboxed<S: AsRef<OsStr>>(&self, tool: Tool, args: &[S]) -> Result<Command, String> {
        let mut cmd = Command::new(SANDBOX_EXEC);
        cmd.args(self.sandboxed_args(tool, args)?);
        self.setup(&mut cmd);
        Ok(cmd)
    }

    /// The arguments [`FixtureJob::sandboxed`] gives `sandbox-exec`, shared with the dispatch's
    /// spawn so the two cannot drift.
    fn sandboxed_args<S: AsRef<OsStr>>(
        &self,
        tool: Tool,
        args: &[S],
    ) -> Result<Vec<OsString>, String> {
        Ok(sandbox_args(
            &self.layout.profile(),
            &self.inputs().params()?,
            &self.tool(tool),
            args,
        ))
    }

    /// What the dispatch spawns: the program, arguments and environment of
    /// [`FixtureJob::build_command`], from the same pieces. The working folder, process group and
    /// standard descriptors are the spawn's own.
    fn build_exec(&self) -> Result<spawn::Exec, String> {
        spawn::Exec::new(
            Path::new(SANDBOX_EXEC),
            &self.sandboxed_args(Tool::Cargo, &self.build_args())?,
            &fixture_env(&self.layout, Some(&self.toolchain.tc)),
        )
    }

    /// The same as [`FixtureJob::sandboxed`] with no sandbox: the twin of a control.
    pub fn unsandboxed<S: AsRef<OsStr>>(&self, tool: Tool, args: &[S]) -> Command {
        let mut cmd = Command::new(self.tool(tool));
        cmd.args(args);
        self.setup(&mut cmd);
        cmd
    }

    fn setup(&self, cmd: &mut Command) {
        cmd.env_clear()
            .envs(fixture_env(&self.layout, Some(&self.toolchain.tc)))
            .current_dir(&self.layout.run)
            .process_group(0)
            .stdin(Stdio::null());
    }

    /// The job's cargo arguments.
    pub fn build_args(&self) -> Vec<OsString> {
        let mut args: Vec<OsString> = ["build", "--frozen", "--lib", "-j", "1", "--config"]
            .into_iter()
            .map(OsString::from)
            .collect();
        args.push("net.offline=true".into());
        args.push("--target-dir".into());
        args.push(self.layout.pkg_target().into_os_string());
        args.push("--manifest-path".into());
        args.push(self.layout.manifest().into_os_string());
        args
    }

    pub fn build_command(&self) -> Result<Command, String> {
        self.sandboxed(Tool::Cargo, &self.build_args())
    }

    /// Writes `PKG/Cargo.lock` with the pinned cargo, outside the sandbox, with cwd `PKG`, once
    /// both binaries still give their reviewed digests. The cargo is bounded by
    /// [`LOCKFILE_LIMIT`]; an end not proven clean is an error that says `uncertain`.
    pub fn generate_lockfile(&self) -> Result<(), String> {
        self.generate_lockfile_logged(None)
    }

    /// [`FixtureJob::generate_lockfile`], the cargo's start and reap recorded in `log` when given.
    pub fn generate_lockfile_logged(&self, log: Option<&dyn ChildLog>) -> Result<(), String> {
        self.toolchain.check_digests()?;
        let mut cmd = self.unsandboxed(Tool::Cargo, &["generate-lockfile", "--offline"]);
        cmd.current_dir(&self.layout.pkg);
        let out = run_bounded(cmd, "cargo generate-lockfile", LOCKFILE_LIMIT, log)?;
        if out.code != 0 {
            return Err(format!(
                "cargo generate-lockfile failed with exit code {}: {}",
                out.code,
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        Ok(())
    }

    fn check_ready(&self) -> Result<(), String> {
        for file in [self.layout.manifest(), self.layout.pkg.join("Cargo.lock")] {
            if !file.is_file() {
                return Err(format!("the fixture package has no {}", file.display()));
            }
        }
        self.write_profile()
    }
}

/// What a run's owner learns from its kqueue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    Exit,
    Cancel,
    Eof,
}

/// What the process table says of one pid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProcInfo {
    pub(crate) ppid: i32,
    pub(crate) pgid: i32,
    pub(crate) status: u32,
    /// Microseconds since the epoch.
    pub(crate) start: u64,
}

/// A blocking `waitpid`'s answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wait {
    Exited(i32),
    /// Killed by a signal, or any status that is not an exit: the signal, `WTERMSIG`, when one
    /// ended it, and the raw status, so the record keeps what `waitpid` said.
    NotExited {
        signal: Option<i32>,
        raw: i32,
    },
}

/// Which of a cancel and the run's own completion decides how the run ends. Both take the one
/// lock and the first wins: an accepted cancel ends the run cancelled whatever the owner sees
/// after, and once the owner has settled on completion every cancel is refused. So a cancel never
/// returns ok for a run that then ends any other way.
#[derive(Debug, Default)]
pub(crate) struct Decision {
    state: Mutex<Decided>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Decided {
    #[default]
    Open,
    Cancelled,
    Completed,
}

impl Decision {
    /// Accepts a cancel unless completion has won, and posts it to the owner through `post` under
    /// the same lock, so the owner cannot settle between the two. A post that fails leaves the run
    /// undecided, so its error is the whole answer. A cancel of a run already cancelled is
    /// accepted and posts nothing more.
    pub(crate) fn cancel(&self, post: impl FnOnce() -> io::Result<()>) -> Result<(), String> {
        let mut state = self.lock();
        match *state {
            Decided::Cancelled => Ok(()),
            Decided::Completed => Err("the run already finished, so the cancel is refused".into()),
            Decided::Open => {
                post().map_err(|e| format!("cannot post the cancel: {e}"))?;
                *state = Decided::Cancelled;
                Ok(())
            }
        }
    }

    /// Decides the run cancelled with nothing to post, for an owner that stopped the run itself:
    /// true only when this call moved the decision from open, so no cancel or completion had won.
    pub(crate) fn cancel_if_open(&self) -> bool {
        let mut state = self.lock();
        let open = *state == Decided::Open;
        if open {
            *state = Decided::Cancelled;
        }
        open
    }

    /// Whether a cancel was accepted; once true it stays true.
    pub(crate) fn cancelled(&self) -> bool {
        *self.lock() == Decided::Cancelled
    }

    /// The owner's decision as it begins choosing the run's end: true when a cancel already won;
    /// otherwise completion wins now and every later cancel is refused.
    pub(crate) fn settle(&self) -> bool {
        let mut state = self.lock();
        if *state == Decided::Open {
            *state = Decided::Completed;
        }
        *state == Decided::Cancelled
    }

    fn lock(&self) -> MutexGuard<'_, Decided> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The syscalls an owner makes, so tests can stand in for the kernel. Errors are errnos.
pub(crate) trait Sys {
    fn own_pid(&self) -> i32;
    /// The run's [`Decision`], shared with whatever posts its cancels.
    fn decision(&self) -> &Decision;
    /// Registers `NOTE_EXIT | NOTE_EXITSTATUS` for `pid`.
    fn watch_exit(&mut self, pid: i32) -> Result<(), i32>;
    /// The next event; `None` once `timeout` passes, measured from the call, so an EINTR retry
    /// waits only for what is left. `None` as the timeout blocks.
    fn next_event(&mut self, timeout: Option<Duration>) -> Result<Option<Event>, i32>;
    /// A blocking `waitpid(pid, 0)`, retried on EINTR.
    fn reap(&mut self, pid: i32) -> Result<Wait, i32>;
    /// A `waitpid(pid, WNOHANG)`, retried on EINTR: the status once the child has exited, `None`
    /// while it runs. This default waits as [`Sys::reap`] does; a kernel that can poll overrides
    /// it.
    fn try_reap(&mut self, pid: i32) -> Result<Option<Wait>, i32> {
        self.reap(pid).map(Some)
    }
    fn proc_info(&mut self, pid: i32) -> Result<ProcInfo, i32>;
    /// `proc_listpgrppids` into a buffer of `capacity` pids: the pids it wrote, a count, never
    /// bytes. As many as `capacity` may mean the buffer cut the list short.
    fn group_pids(&mut self, pgid: i32, capacity: usize) -> Result<Vec<i32>, i32>;
    /// Whether `SIGCHLD` is neither ignored nor `SA_NOCLDWAIT`, so our children stay ours to reap.
    fn children_kept(&mut self) -> Result<bool, i32>;
    /// `kill(pid, SIGTERM)`.
    fn terminate(&mut self, pid: i32) -> Result<(), i32>;
}

/// Who the spawned child is, as the process table said right after the spawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Identity {
    /// Its parent is us and its group is its own pid.
    Proven(ProcInfo),
    /// The table names another parent or group.
    Mismatch,
    /// The table would not say.
    Unreadable,
}

/// What an owner starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Watch {
    pub(crate) pid: i32,
    pub(crate) identity: Identity,
    /// Whether [`Completion::spawned`] recorded the child.
    pub(crate) recorded: bool,
    /// The exit watch's registration.
    pub(crate) watch: Result<(), i32>,
}

/// How a run ends, as its owner reports it.
///
/// Build a held end with [`Final::exit_held`] or [`Final::failed_held`], so its reason is a
/// [`HeldReason`] with its row in the restart table. A held text reaches its record through
/// [`Final::held`], [`cancelled_reason`] or the service's [`Report::finish`]; each stops a debug
/// build on a text no reason carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Final {
    Released(i32),
    ExitHeld(i32, &'static str),
    FailedHeld(&'static str),
    Cancelled(Option<i32>),
}

impl Final {
    /// An exit with `code` whose claim `reason` keeps.
    pub(crate) const fn exit_held(code: i32, reason: HeldReason) -> Self {
        Self::ExitHeld(code, reason.text())
    }

    /// A run with no exit code whose claim `reason` keeps.
    pub(crate) const fn failed_held(reason: HeldReason) -> Self {
        Self::FailedHeld(reason.text())
    }

    /// The reason this end keeps the claim, or `None` for a release.
    pub(crate) fn held(&self) -> Option<&'static str> {
        match self {
            Self::Released(_) => None,
            Self::ExitHeld(_, reason) | Self::FailedHeld(reason) => Some(checked_reason(reason)),
            Self::Cancelled(_) => Some(HeldReason::Cancelled.text()),
        }
    }
}

/// `reason` unchanged. A text that is no [`HeldReason`] has no row in the restart table, so a
/// debug build stops on it.
fn checked_reason(reason: &str) -> &str {
    debug_assert!(
        HeldReason::from_text(reason).is_some(),
        "held reason {reason:?} is no HeldReason"
    );
    reason
}

/// What an owner came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Owned {
    pub(crate) end: Final,
    /// Why the run's own evidence keeps the claim, whether or not a cancel won; `None` only when
    /// A1 to A3 all held.
    pub(crate) held: Option<&'static str>,
    /// Nothing of the run is seen still running: the leader was reaped, the output reached end of
    /// file and the group scan was clean (with a child log, also read empty). A run that is not quiet may have a child still using its
    /// folders.
    pub(crate) quiet: bool,
    /// The output reader reached end of file, so it can be joined.
    pub(crate) eof: bool,
    pub(crate) signals: u32,
    /// What the owner's own `waitpid` returned; `None` when the owner failed with no reap result.
    pub(crate) wait: Option<Result<Wait, i32>>,
    /// Whether the group listing read after the reap was empty; see [`ChildReap::group_empty`].
    pub(crate) group_empty: Option<bool>,
}

#[derive(Debug, Default)]
struct Seen {
    exit: bool,
    eof: bool,
    cancelled: bool,
    signals: u32,
}

/// Where a run reports to; the service's [`Completion`] in production.
pub(crate) trait Report: Send {
    fn spawned(&self, pid: i32, pgid: i32, start_time: u64) -> Result<(), String>;
    /// Reports `end`; `held` is [`Owned::held`], which a cancelled end names too.
    fn finish(self: Box<Self>, end: Final, held: Option<&'static str>);
}

/// The held reason of a cancelled run: `cancelled`, then the run's own reason when its evidence
/// would keep the claim too, so an operator still sees why it is held.
pub(crate) fn cancelled_reason(held: Option<&str>) -> String {
    match held {
        Some(reason) => format!("{CANCELLED}; {}", checked_reason(reason)),
        None => CANCELLED.to_string(),
    }
}

impl Report for Completion {
    fn spawned(&self, pid: i32, pgid: i32, start_time: u64) -> Result<(), String> {
        Completion::spawned(self, pid, pgid, start_time)
    }

    fn finish(self: Box<Self>, end: Final, held: Option<&'static str>) {
        let done = *self;
        match end {
            Final::Released(code) => done.exited_released(code),
            Final::ExitHeld(code, reason) => done.exited_held(code, checked_reason(reason)),
            Final::FailedHeld(reason) => done.failed_held(checked_reason(reason)),
            Final::Cancelled(code) => done.cancelled_held(code, cancelled_reason(held)),
        }
    }
}

/// Refuses to start while `SIGCHLD` would let the kernel reap our children for us.
pub(crate) fn check_children_kept(sys: &mut dyn Sys) -> Result<(), String> {
    match sys.children_kept() {
        Ok(true) => Ok(()),
        Ok(false) => Err("SIGCHLD is ignored or SA_NOCLDWAIT, so no child can be reaped".into()),
        Err(errno) => Err(format!("cannot read the SIGCHLD action: errno {errno}")),
    }
}

/// Sends the leader its one SIGTERM, only while every identity check holds.
fn signal_leader(sys: &mut dyn Sys, w: &Watch, seen: &mut Seen) {
    if seen.signals > 0 || seen.exit {
        return;
    }
    let Identity::Proven(recorded) = w.identity else {
        return;
    };
    loop {
        match sys.next_event(Some(Duration::ZERO)) {
            Ok(Some(Event::Exit)) => {
                seen.exit = true;
                return;
            }
            Ok(Some(Event::Eof)) => seen.eof = true,
            Ok(Some(Event::Cancel)) => seen.cancelled = true,
            Ok(None) => break,
            Err(_) => return,
        }
    }
    let own = sys.own_pid();
    if w.pid <= 1 || w.pid == own {
        return;
    }
    match sys.proc_info(w.pid) {
        Ok(now) if now.ppid == own && now.start == recorded.start && now.pgid == recorded.pgid => {}
        _ => return,
    }
    if !matches!(sys.children_kept(), Ok(true)) {
        return;
    }
    seen.signals += 1;
    // A refused kill sends nothing; the run still ends held, as a cancel or an unrecorded spawn.
    let _ = sys.terminate(w.pid);
}

/// A3, whether every pid of the group is a zombie, read cleanly; and whether the last listing read
/// whole was empty, `None` when no listing was. It reads only and sends no signal.
fn group_scan(sys: &mut dyn Sys, pgid: i32) -> (bool, Option<bool>) {
    let mut empty = None;
    'scan: for rescan in 0..=ESRCH_RESCANS {
        let mut capacity = SCAN_START;
        let mut listed = None;
        for attempt in 0..=SCAN_RETRIES {
            match sys.group_pids(pgid, capacity) {
                Err(_) => return (false, empty),
                Ok(pids) if pids.len() >= capacity => {
                    if attempt == SCAN_RETRIES {
                        return (false, empty);
                    }
                    capacity = capacity.saturating_mul(4);
                }
                Ok(pids) => {
                    listed = Some(pids);
                    break;
                }
            }
        }
        let Some(pids) = listed else {
            return (false, empty);
        };
        empty = Some(pids.is_empty());
        for pid in pids {
            match sys.proc_info(pid) {
                Ok(info) if info.status == libc::SZOMB => {}
                Ok(_) => return (false, empty),
                Err(libc::ESRCH) if rescan < ESRCH_RESCANS => continue 'scan,
                Err(_) => return (false, empty),
            }
        }
        return (true, empty);
    }
    (false, empty)
}

/// Owns one run from its spawn to its report: waits for the exit, cancels at most once, reaps,
/// waits for end of file and scans the group, and says how the run ends. No child log is given,
/// so the group read after the reap need not be empty.
#[cfg(test)]
pub(crate) fn own(sys: &mut dyn Sys, w: &Watch, eof_bound: Duration) -> Owned {
    own_noting(sys, w, eof_bound, false, &Cell::new(None))
}

/// [`own`] for a run whose child is logged: it is released only when the group read after the
/// reap was empty.
#[cfg(test)]
pub(crate) fn own_logged(sys: &mut dyn Sys, w: &Watch, eof_bound: Duration) -> Owned {
    own_noting(sys, w, eof_bound, true, &Cell::new(None))
}

/// `own`, noting the exit code in `noted` as soon as the reap gives it, so an owner that panics
/// after the reap still reports it. With `logged`, the run's reap goes to a child log, and a
/// record of a group not read empty does not account for the child, so only an empty group
/// releases.
fn own_noting(
    sys: &mut dyn Sys,
    w: &Watch,
    eof_bound: Duration,
    logged: bool,
    noted: &Cell<Option<i32>>,
) -> Owned {
    let mut seen = Seen::default();
    let mut uncertain = false;
    match w.watch {
        Ok(()) => {}
        Err(libc::ESRCH) => seen.exit = true,
        Err(_) => uncertain = true,
    }
    if !w.recorded {
        signal_leader(sys, w, &mut seen);
    }
    while !seen.exit && !uncertain {
        match sys.next_event(None) {
            Ok(Some(Event::Exit)) => seen.exit = true,
            Ok(Some(Event::Eof)) => seen.eof = true,
            // Signalled only for a cancel the decision accepted, never for the event alone.
            Ok(Some(Event::Cancel)) => {
                if !seen.cancelled && sys.decision().cancelled() {
                    seen.cancelled = true;
                    signal_leader(sys, w, &mut seen);
                }
            }
            Ok(None) => {}
            Err(_) => uncertain = true,
        }
    }
    // From here on nothing is signalled: once reaped, the pid may be reused.
    let waited = sys.reap(w.pid);
    let code = match waited {
        Ok(Wait::Exited(code)) => Some(code),
        _ => None,
    };
    noted.set(code);
    let deadline = Instant::now() + eof_bound;
    while !seen.eof {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        match sys.next_event(Some(left)) {
            Ok(Some(Event::Eof)) => seen.eof = true,
            Ok(Some(Event::Cancel)) => seen.cancelled = true,
            Ok(Some(Event::Exit)) => {}
            Ok(None) | Err(_) => break,
        }
    }
    let pgid = match w.identity {
        Identity::Proven(info) => Some(info.pgid),
        Identity::Mismatch | Identity::Unreadable => None,
    };
    // A3, read once and only after the reap and the end of file, cancel or not.
    let scan = if waited.is_ok() && seen.eof {
        pgid.map(|pgid| group_scan(sys, pgid))
    } else {
        None
    };
    let clean_group = scan.is_some_and(|(clean, _)| clean);
    let group_empty = scan.and_then(|(_, empty)| empty);
    let proven_group = clean_group && (!logged || group_empty == Some(true));
    let completed = completion(w, waited, code, seen.eof, uncertain, proven_group);
    // Taken after all the evidence, so a cancel accepted at any moment before decides the end,
    // its event read or not: it may sit behind the exit, or arrive during the reap, the
    // end-of-file wait or the scan.
    let end = if sys.decision().settle() {
        Final::Cancelled(code)
    } else {
        completed.clone()
    };
    Owned {
        end,
        held: completed.held(),
        quiet: proven_group,
        eof: seen.eof,
        signals: seen.signals,
        wait: Some(waited),
        group_empty,
    }
}

/// The end the run's own evidence gives, with no cancel accepted; `clean_group` is A3, and with a
/// child log also an empty group read after the reap.
fn completion(
    w: &Watch,
    waited: Result<Wait, i32>,
    code: Option<i32>,
    eof: bool,
    uncertain: bool,
    clean_group: bool,
) -> Final {
    if waited.is_err() {
        Final::failed_held(HeldReason::NotOurChild)
    } else if w.identity == Identity::Mismatch {
        // Never signalled; an accepted cancel of it still ends cancelled, through the decision.
        match code {
            Some(code) => Final::exit_held(code, HeldReason::NotOurChild),
            None => Final::failed_held(HeldReason::NotOurChild),
        }
    } else if !w.recorded {
        Final::failed_held(HeldReason::SpawnUnrecorded)
    } else if let Some(code) = code {
        if uncertain {
            Final::exit_held(code, HeldReason::WatchUncertain)
        } else if !eof {
            Final::exit_held(code, HeldReason::NoEof)
        } else if !clean_group {
            Final::exit_held(code, HeldReason::GroupLive)
        } else {
            Final::Released(code)
        }
    } else {
        Final::failed_held(HeldReason::NotExited)
    }
}

/// `end` and its held reason once a logged run's child record is known: a run whose start or reap
/// record was not persisted is never released, since the log does not account for its child.
/// A cancel that won over such a run takes `child-unlogged` as its held reason only when its own
/// evidence gave none (`held` is `None`), so the record reads `cancelled; child-unlogged` and the
/// group's proof alone does not free it; a cancel that already names a reason keeps that one.
/// Every other end stands.
fn unlogged_end(
    end: Final,
    held: Option<&'static str>,
    unlogged: bool,
) -> (Final, Option<&'static str>) {
    match end {
        Final::Released(code) if unlogged => {
            let reason = HeldReason::ChildUnlogged;
            (Final::exit_held(code, reason), Some(reason.text()))
        }
        Final::Cancelled(code) if unlogged && held.is_none() => (
            Final::Cancelled(code),
            Some(HeldReason::ChildUnlogged.text()),
        ),
        end => (end, held),
    }
}

/// [`own_guarded_logged`] with no child log.
#[cfg(test)]
pub(crate) fn own_guarded(sys: &mut dyn Sys, w: &Watch, eof_bound: Duration) -> Owned {
    own_guarded_logged(sys, w, eof_bound, false)
}

/// [`own_noting`] with a panic turned into an end that keeps the claim. It still goes through the
/// decision, so a cancel accepted before the panic ends the run cancelled, with the exit code
/// when the reap had given it.
pub(crate) fn own_guarded_logged(
    sys: &mut dyn Sys,
    w: &Watch,
    eof_bound: Duration,
    logged: bool,
) -> Owned {
    let noted = Cell::new(None);
    match panic::catch_unwind(AssertUnwindSafe(|| {
        own_noting(sys, w, eof_bound, logged, &noted)
    })) {
        Ok(owned) => owned,
        Err(_) => Owned {
            end: if sys.decision().settle() {
                Final::Cancelled(noted.get())
            } else {
                Final::failed_held(HeldReason::OwnerFailed)
            },
            held: Some(HeldReason::OwnerFailed.text()),
            quiet: false,
            eof: false,
            signals: 0,
            wait: None,
            group_empty: None,
        },
    }
}

fn errno() -> i32 {
    io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

fn kev(ident: usize, filter: i16, flags: u16, fflags: u32) -> libc::kevent {
    libc::kevent {
        ident,
        filter,
        flags,
        fflags,
        data: 0,
        udata: ptr::null_mut(),
    }
}

/// One run's kqueue: its exit watch and its two user events. The owner waits on it; a cancel
/// and the output reader only trigger it.
pub(crate) struct Kqueue {
    fd: OwnedFd,
}

impl Kqueue {
    pub(crate) fn new() -> io::Result<Self> {
        // SAFETY: kqueue takes no arguments.
        let fd = unsafe { libc::kqueue() };
        if fd == -1 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: kqueue succeeded, so the descriptor is open and ours. A kqueue is not inherited
        // across fork, so no child holds it.
        let kq = Self {
            fd: unsafe { OwnedFd::from_raw_fd(fd) },
        };
        let flags = libc::EV_ADD | libc::EV_CLEAR;
        let changes = [
            kev(CANCEL_IDENT, libc::EVFILT_USER, flags, 0),
            kev(EOF_IDENT, libc::EVFILT_USER, flags, 0),
        ];
        // SAFETY: two live changes, no result slots.
        let n = unsafe {
            libc::kevent(
                kq.fd.as_raw_fd(),
                changes.as_ptr(),
                2,
                ptr::null_mut(),
                0,
                ptr::null(),
            )
        };
        if n == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(kq)
    }

    fn trigger(&self, ident: usize) -> io::Result<()> {
        let change = kev(ident, libc::EVFILT_USER, 0, libc::NOTE_TRIGGER);
        // SAFETY: one live change, no result slots.
        let n = unsafe {
            libc::kevent(
                self.fd.as_raw_fd(),
                &change,
                1,
                ptr::null_mut(),
                0,
                ptr::null(),
            )
        };
        if n == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// Posts a cancel to the run's owner; it signals nothing itself.
    pub(crate) fn cancel(&self) -> io::Result<()> {
        self.trigger(CANCEL_IDENT)
    }

    fn eof(&self) -> io::Result<()> {
        self.trigger(EOF_IDENT)
    }
}

/// The real kernel, through one run's kqueue, beside the run's decision.
pub(crate) struct RealSys {
    kq: Arc<Kqueue>,
    decision: Arc<Decision>,
    own: i32,
}

impl RealSys {
    pub(crate) fn new(kq: Arc<Kqueue>, decision: Arc<Decision>) -> Self {
        // SAFETY: getpid takes no arguments.
        let own = unsafe { libc::getpid() };
        Self { kq, decision, own }
    }
}

/// `waitpid(pid, flags)`, retried on EINTR: the child's status, or `None` when `WNOHANG` found
/// it still running.
fn wait_child(pid: i32, flags: libc::c_int) -> Result<Option<Wait>, i32> {
    loop {
        let mut status: libc::c_int = 0;
        // SAFETY: a live status slot; pid names one child, never a group.
        let got = unsafe { libc::waitpid(pid, &mut status, flags) };
        if got == pid {
            return Ok(Some(if libc::WIFEXITED(status) {
                Wait::Exited(libc::WEXITSTATUS(status))
            } else {
                Wait::NotExited {
                    signal: libc::WIFSIGNALED(status).then(|| libc::WTERMSIG(status)),
                    raw: status,
                }
            }));
        }
        if got == 0 && (flags & libc::WNOHANG) != 0 {
            return Ok(None);
        }
        if got == -1 {
            let e = errno();
            if e == libc::EINTR {
                continue;
            }
            return Err(e);
        }
        return Err(libc::ECHILD);
    }
}

impl Sys for RealSys {
    fn own_pid(&self) -> i32 {
        self.own
    }

    fn decision(&self) -> &Decision {
        &self.decision
    }

    fn watch_exit(&mut self, pid: i32) -> Result<(), i32> {
        let Ok(ident) = usize::try_from(pid) else {
            return Err(libc::ESRCH);
        };
        let flags = libc::EV_ADD | libc::EV_RECEIPT | libc::EV_ONESHOT;
        let fflags = libc::NOTE_EXIT | libc::NOTE_EXITSTATUS;
        let change = kev(ident, libc::EVFILT_PROC, flags, fflags);
        let mut out = kev(ident, libc::EVFILT_PROC, 0, 0);
        let zero = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: one change and one result slot, both live locals.
        let n = unsafe { libc::kevent(self.kq.fd.as_raw_fd(), &change, 1, &mut out, 1, &zero) };
        if n == -1 {
            return Err(errno());
        }
        // EV_RECEIPT answers the change with EV_ERROR; data 0 is success.
        match (n, out.data) {
            (1, 0) => Ok(()),
            (1, e) => Err(i32::try_from(e).unwrap_or(libc::EIO)),
            _ => Err(libc::EIO),
        }
    }

    fn next_event(&mut self, timeout: Option<Duration>) -> Result<Option<Event>, i32> {
        // One deadline for the whole call, so a retry after EINTR never starts the wait again.
        let deadline = timeout.and_then(|t| Instant::now().checked_add(t));
        loop {
            let left = match (timeout, deadline) {
                (None, _) => None,
                (Some(_), Some(at)) => Some(at.saturating_duration_since(Instant::now())),
                // A timeout too far off for a deadline is waited whole each time.
                (Some(t), None) => Some(t),
            };
            let ts = left.map(|t| libc::timespec {
                tv_sec: libc::time_t::try_from(t.as_secs()).unwrap_or(libc::time_t::MAX),
                tv_nsec: libc::c_long::from(t.subsec_nanos()),
            });
            let ts_ptr: *const libc::timespec = match &ts {
                Some(t) => t,
                None => ptr::null(),
            };
            let mut out = kev(0, 0, 0, 0);
            // SAFETY: no changes, one live result slot, and a live timeout or none.
            let n = unsafe {
                libc::kevent(self.kq.fd.as_raw_fd(), ptr::null(), 0, &mut out, 1, ts_ptr)
            };
            if n == -1 {
                let e = errno();
                if e == libc::EINTR {
                    continue;
                }
                return Err(e);
            }
            if n == 0 {
                return Ok(None);
            }
            if out.flags & libc::EV_ERROR != 0 {
                return Err(i32::try_from(out.data).unwrap_or(libc::EIO));
            }
            if out.filter == libc::EVFILT_PROC && out.fflags & libc::NOTE_EXIT != 0 {
                return Ok(Some(Event::Exit));
            }
            if out.filter == libc::EVFILT_USER {
                match out.ident {
                    CANCEL_IDENT => return Ok(Some(Event::Cancel)),
                    EOF_IDENT => return Ok(Some(Event::Eof)),
                    _ => {}
                }
            }
        }
    }

    fn reap(&mut self, pid: i32) -> Result<Wait, i32> {
        wait_child(pid, 0)?.ok_or(libc::ECHILD)
    }

    fn try_reap(&mut self, pid: i32) -> Result<Option<Wait>, i32> {
        wait_child(pid, libc::WNOHANG)
    }

    fn proc_info(&mut self, pid: i32) -> Result<ProcInfo, i32> {
        read_proc_info(pid)
    }

    fn group_pids(&mut self, pgid: i32, capacity: usize) -> Result<Vec<i32>, i32> {
        let mut buf: Vec<libc::pid_t> = vec![0; capacity];
        // The call takes its buffer size in bytes and returns a count of pids.
        let bytes = capacity
            .checked_mul(std::mem::size_of::<libc::pid_t>())
            .and_then(|b| libc::c_int::try_from(b).ok())
            .ok_or(libc::EINVAL)?;
        // SAFETY: errno is this thread's own; cleared, it lets a 0 return tell a failed read.
        unsafe { *libc::__error() = 0 };
        // SAFETY: the buffer is live, writable and exactly `bytes` long.
        let wrote = unsafe { libc::proc_listpgrppids(pgid, buf.as_mut_ptr().cast(), bytes) };
        if wrote < 0 {
            return Err(errno());
        }
        if wrote == 0 {
            // SAFETY: as above.
            let e = unsafe { *libc::__error() };
            if e != 0 {
                return Err(e);
            }
        }
        let count = usize::try_from(wrote).map_err(|_| libc::EIO)?;
        if count > capacity {
            return Err(libc::EIO);
        }
        buf.truncate(count);
        Ok(buf)
    }

    fn children_kept(&mut self) -> Result<bool, i32> {
        // SAFETY: an all-zero sigaction is a valid value of a C struct of integers.
        let mut old: libc::sigaction = unsafe { std::mem::zeroed() };
        // SAFETY: a null new action only reads the current one into a live slot.
        if unsafe { libc::sigaction(libc::SIGCHLD, ptr::null(), &mut old) } != 0 {
            return Err(errno());
        }
        Ok(old.sa_sigaction != libc::SIG_IGN && old.sa_flags & libc::SA_NOCLDWAIT == 0)
    }

    fn terminate(&mut self, pid: i32) -> Result<(), i32> {
        // SAFETY: kill takes a pid and a signal and no pointers.
        if unsafe { libc::kill(pid, libc::SIGTERM) } == 0 {
            Ok(())
        } else {
            Err(errno())
        }
    }
}

/// What the process table says of `pid`, through `proc_pidinfo(PROC_PIDTBSDINFO)`. It reads only.
pub(crate) fn read_proc_info(pid: i32) -> Result<ProcInfo, i32> {
    let size =
        libc::c_int::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).map_err(|_| libc::EIO)?;
    // SAFETY: an all-zero proc_bsdinfo is a valid value of a C struct of integers and byte
    // arrays; proc_pidinfo fills at most `size` bytes.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    // SAFETY: errno is this thread's own; cleared, a failed call cannot carry a stale value.
    unsafe { *libc::__error() = 0 };
    // SAFETY: the buffer is live, writable and exactly `size` bytes long. The argument 1 asks
    // the kernel to answer for a zombie too; with 0 it answers ESRCH for one, so an unreaped
    // leader or a zombie group member would read as gone.
    let got =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 1, (&raw mut info).cast(), size) };
    if got != size {
        let e = errno();
        return Err(if got <= 0 && e != 0 { e } else { libc::EIO });
    }
    Ok(ProcInfo {
        ppid: i32::try_from(info.pbi_ppid).map_err(|_| libc::EIO)?,
        pgid: i32::try_from(info.pbi_pgid).map_err(|_| libc::EIO)?,
        status: info.pbi_status,
        start: info
            .pbi_start_tvsec
            .saturating_mul(1_000_000)
            .saturating_add(info.pbi_start_tvusec),
    })
}

/// The start time of process `pid` as `proc_pidinfo` gives it, in microseconds since the epoch:
/// the same reading a child's spawn record takes, so a caller can name a process it did not spawn
/// through this module. It reads only and sends no signal.
pub fn process_start_time(pid: i32) -> Result<u64, String> {
    read_proc_info(pid)
        .map(|info| info.start)
        .map_err(|errno| format!("proc_pidinfo of pid {pid} failed (errno {errno})"))
}

/// Copies the merged output to the run's output file and triggers end of file on the kqueue.
fn spawn_reader(
    mut pipe: io::PipeReader,
    mut out: File,
    kq: Arc<Kqueue>,
) -> io::Result<JoinHandle<()>> {
    thread::Builder::new()
        .name("hq-fixture-output".into())
        .spawn(move || {
            let mut buf = [0u8; 16 * 1024];
            let mut copying = true;
            loop {
                match pipe.read(&mut buf) {
                    Ok(0) => {
                        let _ = kq.eof();
                        return;
                    }
                    // A failed write stops the copy, never the draining, so the child never
                    // blocks on a full pipe.
                    Ok(n) => copying = copying && out.write_all(&buf[..n]).is_ok(),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    // No end of file is claimed, so the run keeps its claim.
                    Err(_) => return,
                }
            }
        })
}

/// A live run as a cancel reaches it: its owner's kqueue and its decision.
#[derive(Clone)]
struct Live {
    kq: Arc<Kqueue>,
    decision: Arc<Decision>,
}

impl Live {
    /// Posts a cancel through the run's decision; see [`Decision::cancel`].
    fn cancel(&self) -> Result<(), String> {
        self.decision.cancel(|| self.kq.cancel())
    }
}

/// What an owner thread takes; held aside so a failed thread spawn can still run it in place.
struct OwnerTask {
    id: RunId,
    sys: RealSys,
    watch: Watch,
    report: Box<dyn Report>,
    reader: JoinHandle<()>,
    eof_bound: Duration,
    live: Arc<Mutex<HashMap<RunId, Live>>>,
    detached: Arc<AtomicUsize>,
    unquiet: Arc<AtomicUsize>,
    signals: Arc<AtomicUsize>,
    /// The child as its start was recorded, and where its reap goes.
    child: ChildStart,
    log: Option<Arc<dyn ChildLog>>,
    /// The child log refused the start record, so the run cannot be released.
    start_unlogged: bool,
    unlogged: Arc<Mutex<Vec<String>>>,
}

impl OwnerTask {
    fn run(mut self) {
        let owned = own_guarded_logged(
            &mut self.sys,
            &self.watch,
            self.eof_bound,
            self.log.is_some(),
        );
        // Before the end is reported, so nothing hears the run's end before its reap is persisted.
        let mut unlogged = self.start_unlogged;
        if let Some(log) = &self.log {
            let recorded = match owned.wait {
                Some(Ok(wait)) => {
                    log.reaped(&ChildReap::of(self.child.clone(), wait, owned.group_empty))
                }
                Some(Err(errno)) => Err(format!("its reap failed (errno {errno})")),
                None => Err("its owner ended with no reap result".into()),
            };
            if let Err(e) = recorded {
                note_unlogged(&self.unlogged, &self.child, &e);
                unlogged = true;
            }
        }
        let (end, held) = unlogged_end(owned.end, owned.held, unlogged);
        if owned.eof {
            let _ = self.reader.join();
        } else {
            // The pipe is still open somewhere, so its reader cannot end; it is counted instead.
            self.detached.fetch_add(1, Ordering::SeqCst);
        }
        if !owned.quiet {
            self.unquiet.fetch_add(1, Ordering::SeqCst);
        }
        self.signals
            .fetch_add(owned.signals as usize, Ordering::SeqCst);
        self.live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
        self.report.finish(end, held);
    }
}

/// **Fixture proof only**: runs the reviewed fixture job for every admitted run; see the module
/// doc.
pub struct FixtureRunner {
    job: FixtureJob,
    eof_bound: Duration,
    live: Arc<Mutex<HashMap<RunId, Live>>>,
    owners: Mutex<Vec<JoinHandle<()>>>,
    outputs: Mutex<HashMap<RunId, PathBuf>>,
    detached: Arc<AtomicUsize>,
    /// Runs that ended without proof that nothing of theirs still runs; see [`Owned::quiet`].
    unquiet: Arc<AtomicUsize>,
    signals: Arc<AtomicUsize>,
    /// Where each dispatch's child start and reap are recorded, when the caller gave one.
    log: Option<Arc<dyn ChildLog>>,
    /// Each child record that could not be persisted, named for [`FixtureRunner::join_owners`].
    unlogged: Arc<Mutex<Vec<String>>>,
}

/// Names a child whose record could not be persisted, so its caller cannot count it accounted for.
fn note_unlogged(unlogged: &Mutex<Vec<String>>, child: &ChildStart, why: &str) {
    unlogged
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(format!("{} pid {}: {why}", child.what, child.pid));
}

impl FixtureRunner {
    pub fn new(job: FixtureJob) -> Self {
        Self {
            job,
            eof_bound: EOF_BOUND,
            live: Arc::default(),
            owners: Mutex::default(),
            outputs: Mutex::default(),
            detached: Arc::default(),
            unquiet: Arc::default(),
            signals: Arc::default(),
            log: None,
            unlogged: Arc::default(),
        }
    }

    /// Records each dispatch's child in `log`: its start once its identity is read, its reap once
    /// its owner's `waitpid` returns. A logged run is released only when the group read after its
    /// reap was empty; otherwise its claim is held as `group-live`. A run whose start or reap
    /// record the log refused is held as `child-unlogged`.
    pub fn with_child_log(mut self, log: Arc<dyn ChildLog>) -> Self {
        self.log = Some(log);
        self
    }

    pub fn job(&self) -> &FixtureJob {
        &self.job
    }

    /// Where run `id`'s merged output went.
    pub fn output_of(&self, id: RunId) -> Option<PathBuf> {
        self.outputs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id)
            .cloned()
    }

    /// The SIGTERMs the owners have sent.
    pub fn signals_sent(&self) -> usize {
        self.signals.load(Ordering::SeqCst)
    }

    /// Posts a cancel to every live run, so a test can end its children before its folders go. A
    /// run whose completion already won ends as completion decides.
    pub fn cancel_live(&self) {
        let live: Vec<Live> = self
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect();
        for run in live {
            let _ = run.cancel();
        }
    }

    /// Waits up to `limit` for every owner thread to end, then joins each. An error names what is
    /// or may still be live: an owner, an output reader whose pipe never closed, or a run that
    /// ended without proof that its children are gone (its leader unreaped, its output open or its
    /// group not cleanly scanned), whatever its decision; and each child whose record could not be
    /// persisted.
    pub fn join_owners(&self, limit: Duration) -> Result<(), String> {
        let deadline = Instant::now() + limit;
        loop {
            let done = self
                .owners
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .all(JoinHandle::is_finished);
            if done {
                break;
            }
            if Instant::now() >= deadline {
                return Err("an owner thread is still running".into());
            }
            thread::sleep(Duration::from_millis(10));
        }
        let owners: Vec<JoinHandle<()>> = self
            .owners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .collect();
        for owner in owners {
            owner
                .join()
                .map_err(|_| "an owner thread panicked".to_string())?;
        }
        let mut live = Vec::new();
        match self.detached.load(Ordering::SeqCst) {
            0 => {}
            n => live.push(format!("{n} output readers never reached end of file")),
        }
        match self.unquiet.load(Ordering::SeqCst) {
            0 => {}
            n => live.push(format!(
                "{n} runs ended without proof that nothing of theirs still runs"
            )),
        }
        let unlogged = self
            .unlogged
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if !unlogged.is_empty() {
            live.push(format!(
                "child records not persisted: {}",
                unlogged.join("; ")
            ));
        }
        if live.is_empty() {
            Ok(())
        } else {
            Err(live.join("; "))
        }
    }

    /// An error from the dispatch check, the run-folder check, the exec build, the pipe or the
    /// spawn's preparation affirms no spawn was attempted: none of them starts a process, and
    /// what they made is dropped on return. Every later error is uncertain: a kqueue, a file or a
    /// thread may exist.
    fn launch(
        &self,
        id: RunId,
        output: &Path,
        admitted_jobs: u32,
        report: Box<dyn Report>,
    ) -> Result<(), StartError> {
        // First, so a failed check leaves no kqueue, output file, reader or child behind, and
        // its error can affirm that no spawn was attempted.
        self.job
            .check_dispatch(admitted_jobs)
            .map_err(StartError::SpawnNotAttempted)?;
        // Before anything is made, so a refused folder leaves nothing behind. The handle is held
        // through the spawn, and the child changes into it, so a path moved or replaced after
        // this check cannot redirect the child.
        let run_dir = spawn::open_run_dir(&self.job.layout.run).map_err(|step| {
            StartError::SpawnNotAttempted(format!("{RUN_FOLDER_REFUSED}: {step}"))
        })?;
        let exec = self
            .job
            .build_exec()
            .map_err(StartError::SpawnNotAttempted)?;
        // Before the kqueue, the output file and the reader, so a pipe that cannot be made or a
        // spawn that cannot be prepared leaves only values dropped on return. The prepared spawn
        // borrows the folder handle and the write end until it runs.
        let (pipe, writer) = io::pipe().map_err(|e| {
            StartError::SpawnNotAttempted(format!("{SPAWN_SETUP_REFUSED}: no pipe: {e}"))
        })?;
        let prepared = spawn::prepare(&run_dir, &exec, writer.as_fd(), writer.as_fd())
            .map_err(|e| StartError::SpawnNotAttempted(format!("{SPAWN_SETUP_REFUSED}: {e}")))?;
        let kq = Arc::new(Kqueue::new().map_err(|e| format!("cannot make a kqueue: {e}"))?);
        let decision = Arc::new(Decision::default());
        let mut sys = RealSys::new(Arc::clone(&kq), Arc::clone(&decision));
        check_children_kept(&mut sys)?;
        self.job.check_ready()?;
        if let Some(dir) = output.parent() {
            fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
        }
        let out =
            File::create(output).map_err(|e| format!("cannot create {}: {e}", output.display()))?;
        self.outputs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, output.to_path_buf());
        // Started before the child, so a full pipe never blocks it, and after every step that can
        // fail without a child, so no reader is left unjoined.
        let reader = spawn_reader(pipe, out, Arc::clone(&kq))
            .map_err(|e| format!("cannot start the output reader: {e}"))?;
        let spawned = prepared.spawn();
        // Our write end and the folder handle close here on both paths, leaving only the child's
        // copies of the pipe, so the reader sees end of file once the child's side closes.
        drop(writer);
        drop(run_dir);
        // A spawn error stays uncertain: a nonzero posix_spawn result says no child was made,
        // but that is the OS's report, not a proof this runner holds, and the kqueue, the output
        // file and the reader already exist, so the slot stays held.
        let pid = match spawned {
            Ok(pid) => pid,
            Err(e) => {
                // No write end is left, so the reader reaches end of file and ends.
                let _ = reader.join();
                return Err(StartError::Uncertain(format!("spawn-error: {e}")));
            }
        };
        // No std handle exists for the child: the owner's raw waitpid alone reaps it.
        let watch = sys.watch_exit(pid);
        let own = sys.own_pid();
        let identity = match sys.proc_info(pid) {
            Ok(info) if info.ppid == own && info.pgid == pid => Identity::Proven(info),
            Ok(_) => Identity::Mismatch,
            Err(_) => Identity::Unreadable,
        };
        // A failed record still returns ok: the owner then ends the run held, once, after its
        // cleanup, so no early end reaches the client while the child runs.
        let recorded = match identity {
            Identity::Proven(info) => report.spawned(pid, info.pgid, info.start).is_ok(),
            Identity::Mismatch | Identity::Unreadable => false,
        };
        let child = child_start(&id.to_string(), pid, identity);
        let mut start_unlogged = false;
        if let Some(log) = &self.log
            && let Err(e) = log.started(&child)
        {
            note_unlogged(&self.unlogged, &child, &e);
            start_unlogged = true;
        }
        self.live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                id,
                Live {
                    kq: Arc::clone(&kq),
                    decision,
                },
            );
        let task = Arc::new(Mutex::new(Some(OwnerTask {
            id,
            sys,
            watch: Watch {
                pid,
                identity,
                recorded,
                watch,
            },
            report,
            reader,
            eof_bound: self.eof_bound,
            live: Arc::clone(&self.live),
            detached: Arc::clone(&self.detached),
            unquiet: Arc::clone(&self.unquiet),
            signals: Arc::clone(&self.signals),
            child,
            log: self.log.clone(),
            start_unlogged,
            unlogged: Arc::clone(&self.unlogged),
        })));
        let take = |task: &Mutex<Option<OwnerTask>>| {
            task.lock().unwrap_or_else(PoisonError::into_inner).take()
        };
        let handed = Arc::clone(&task);
        let thread = thread::Builder::new()
            .name(format!("hq-fixture-{id}"))
            .spawn(move || {
                if let Some(task) = take(&handed) {
                    task.run();
                }
            });
        match thread {
            Ok(thread) => self
                .owners
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(thread),
            // The child is ours either way: with no thread, this one owns it to its end. That
            // blocks the scheduler for the whole build, outside the service lock; the report
            // still goes through `Completion`. A known liveness limit, never a false release.
            Err(_) => {
                if let Some(task) = take(&task) {
                    task.run();
                }
            }
        }
        Ok(())
    }
}

impl Runner for FixtureRunner {
    fn start(&self, run: StartRun, done: Completion) -> Result<(), StartError> {
        self.launch(run.id, &run.output, run.admitted.jobs.jobs, Box::new(done))
    }

    /// Ok only when the cancel won the run's decision, so the run then ends cancelled; an error
    /// when the run is not live here, its completion already won, or the post failed.
    fn cancel(&self, id: RunId) -> Result<(), String> {
        let live = self
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id)
            .cloned()
            .ok_or_else(|| format!("run {id} is not live here"))?;
        live.cancel().map_err(|e| format!("run {id}: {e}"))
    }
}

#[cfg(test)]
mod tests;
