//! **Fixture proof only.** The live acceptance of `heavy serve-fixture` as an operator runs it:
//! the built `heavy` binary with a config of its own, a private service with no socket, one
//! in-memory requester and the fixture runner's fixed offline job, under the real admission
//! checks. It lives in the library so its checks and records have one home for both of its
//! callers: the operator entry `heavy accept` ([`run_accept`]) and the live case of the
//! `heavy_serve_fixture` test target ([`run_live`]). It takes plain values and reads no
//! variable. The cases that check those checks and records alone are unit tests at the end of this
//! file; the cases that run the built `heavy` stay in that target.
//!
//! # The operator entry
//!
//! `heavy accept` chooses its pins itself and takes none from the operator. The binary it runs is
//! its own: its canonical path must be exactly `<INSTALL_ROOT>/<64 hex digits>/heavy`, and the
//! SHA-256 of its bytes must be that folder's name. Its pins come only from `pins.toml` in that
//! folder, which orch writes: exactly `fixture_rustc`, `fixture_rustc_sha256` and
//! `fixture_cargo_sha256`, each required. A missing file or key is a refusal, never a digest the
//! run measures itself. The root folder, the digest folder, `heavy` and `pins.toml` must each be
//! owned by this user and writable by no group or other user, and each of the two files a regular
//! file with one link, checked on the open handle it is then read from. Its volume is
//! [`BUILD_VOLUME`], whose canonical path must be itself. It then takes the same path as the test
//! target's live case, and prints one final line. A build that aborts on panic is refused before
//! anything else, since a panic there would end the run with no outcome recorded.
//!
//! # The outer reservation
//!
//! Orch takes one real builder slot by hand before the live run and names it: the reservation is
//! that slot's folder, exactly `<volume>/<one of heavy_run::LOCK_DIRS>`, and the line is the one
//! its holder file carries. The live run refuses any other path, either value missing, and a
//! holder file that does not read exactly that line (with at most one trailing newline), before it
//! makes anything, and reads the holder again right before the first thing is made. It only reads
//! the reservation: every write, link and remove here goes through [`Scratch`], which refuses any
//! path at or under the reservation or any other real slot, and the reservation stays held when
//! the run ends, pass or fail. The line is a correlation identifier, not a credential.
//!
//! Preflight, before anything is made: the gate's real marker `/Volumes/HyllaGate/gate-e2e-running`
//! must be absent, and checked without doubt, and the volume must have the service's own floor
//! free ([`FLOOR_GIB`], read by [`volume_free_bytes`]).
//!
//! # The evidence folder
//!
//! Everything the live run makes lies in one folder on the volume,
//! `hq-serve-fixture-<the first 16 hex digits of the SHA-256 of the line>`, made new: one already
//! there is refused, and the volume fsynced after it, as every folder made here is. So anyone who
//! holds the line finds it, even if the run dies before it prints. Each record in it is published
//! whole (a temp file, fsync, a hard link into place that fails on a name already there, the temp
//! name removed, then a fsync of the folder) and never written over:
//!
//! - `intent.json`, before the launch: the reservation, the line, the caller (`heavy accept` or
//!   `test`) and its pid and start time, the config path and the planned state root;
//! - `identity.json`, after the spawn: heavy's pid and its start time from `proc_pidinfo`. A
//!   death between the spawn and this record leaves the run uncertain, never "not started";
//! - `heavy-reap.json`, as soon as the wait on heavy returns its end and before any of its output
//!   is read: heavy's pid and start time, the raw wait status, and the exit code or the signal.
//!   A run with no such record is `unresolved`;
//! - `receipts/`: the demo's own records of every child it ran, each toolchain probe, the lock
//!   file's cargo and the fixture build, a start and a reap each, with the child's pid, start time,
//!   process group and exit status and the group read after the reap, all with the correlation;
//! - `outcome.json`, last: `completed` or `unresolved`, with the reasons. The holder file is read
//!   again right before it, and a holder that no longer reads the line makes it `unresolved`.
//!
//! The demo's config, state root and lock root lie in the folder too, so the run takes the demo's
//! own inner slots, never a real one, and never waits on the reservation. Its gate marker is the
//! gate's real one, so the demo's own admission also holds the run while a round runs. The command
//! also makes the empty folder `hylla-build-hq-demo-<random>` on the volume and must remove it.
//!
//! # The run
//!
//! The run sends no signal of any kind. Heavy runs in its own process group, so a signal sent to
//! the caller's group, such as the terminal's Ctrl-C, does not reach it. It waits for heavy up to
//! [`RUN_LIMIT`]. Past it, it keeps everything, records `unresolved` and names the evidence
//! folder: ending the caller does not release the reservation, so it need not wait longer. Every
//! check after the spawn returns a result, and [`KeepOnPanic`] records `unresolved` on a panic
//! and names the evidence folder, so no failure skips keeping state or the outcome. It completes
//! only with exit 0, every child's records present and consistent, the inner slots free, the state
//! root empty and the build folder removed. A completed run removes the work it made (the config,
//! heavy's output files, the empty state and lock roots) before it records the outcome, so a
//! removal that fails makes it `unresolved`, and keeps the records, which orch reads before it
//! releases the reservation and removes the folder. An unresolved run keeps everything.
//!
//! The pinned rustc is the exact installed 1.99.0 toolchain's own `bin/rustc`, never a rustup
//! proxy. Under `heavy accept` the reviewed digests are orch's pins, required, and the run never
//! computes them; its cargo is `bin/cargo` beside that rustc in the toolchain's layout, so it
//! starts no process before its intent record. Under the test target they are the ones given
//! when set, else the run computes them from the binaries it chose, and is then its own
//! reviewer: fixture evidence only.

use std::cell::Cell;
use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::panic::AssertUnwindSafe;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::heavy_queue::config::{personal_tool_state_in, valid_sha256};
use crate::heavy_queue::fixture_runner::{check_digest, process_start_time, sha256_file};
use crate::heavy_queue::lock_slots::{FLOOR_GIB, GIB, volume_free_bytes};
use crate::heavy_run::{HOLDER_FILE, LOCK_DIRS};

/// The variable that names the pinned rustc; its name is in the refusals.
pub const RUSTC_VAR: &str = "HQ_FIXTURE_RUSTC";
/// The variable that names the mounted build volume.
pub const VOLUME_VAR: &str = "HQ_FIXTURE_VOLUME";
/// The variable that names the reservation's slot folder; its name is in the refusals.
pub const RESERVATION_VAR: &str = "HQ_FIXTURE_RESERVATION";
/// The variable that names the line the reservation's holder file carries; its name is in the
/// refusals.
pub const LINE_VAR: &str = "HQ_FIXTURE_RESERVATION_LINE";
/// The variable that may carry the reviewed rustc digest; its name is in the refusals.
pub const RUSTC_SHA256_VAR: &str = "HQ_FIXTURE_RUSTC_SHA256";
/// The variable that may carry the reviewed cargo digest; its name is in the refusals.
pub const CARGO_SHA256_VAR: &str = "HQ_FIXTURE_CARGO_SHA256";
/// The gate's real end-to-end marker: no live run starts while it exists.
const GATE_MARKER: &str = "/Volumes/HyllaGate/gate-e2e-running";
/// The build volume as this Mac names it; its real slots are refused in every case.
pub const BUILD_VOLUME: &str = "/Volumes/HyllaBuild";
/// The evidence folder's name starts so; the line's digest follows.
const EVIDENCE_PREFIX: &str = "hq-serve-fixture-";
const INTENT: &str = "intent.json";
const IDENTITY: &str = "identity.json";
const HEAVY_REAP: &str = "heavy-reap.json";
/// The outcome record's name.
const OUTCOME: &str = "outcome.json";
/// Where orch installs the pinned `heavy` that `heavy accept` runs from: each install is
/// `<INSTALL_ROOT>/<the SHA-256 of its bytes>/heavy`.
pub const INSTALL_ROOT: &str = "/Volumes/HyllaBuild/hq-operator";
/// The binary's name in its install folder.
const INSTALLED_NAME: &str = "heavy";
/// The pins file orch writes beside the installed binary.
pub const PINS_FILE: &str = "pins.toml";
/// Exactly the keys of [`PINS_FILE`], each required.
const PIN_KEYS: [&str; 3] = [
    "fixture_rustc",
    "fixture_rustc_sha256",
    "fixture_cargo_sha256",
];
/// `heavy accept`'s exit codes: a completed run, an unresolved one, and a refusal before
/// anything was made.
pub const ACCEPT_COMPLETED: i32 = 0;
pub const ACCEPT_UNRESOLVED: i32 = 1;
pub const ACCEPT_REFUSED: i32 = 64;
/// The longest the live run waits on one serve-fixture run; past it, it keeps everything and
/// records the run unresolved.
/// Above the demo's own worst case within its limits (three probes, the lock file's cargo, the
/// run's wait, the owners' and the stop's joins and the connections' joins, about 680 s), so a
/// slow run the demo still bounds is never cut short.
const RUN_LIMIT: Duration = Duration::from_secs(900);
/// A folder that exists, is empty and takes no write, for the tool homes of the sysroot probe.
const EMPTY_HOME: &str = "/var/empty";
/// The most a holder file may hold: one line, with room to spare.
const HOLDER_CAP: u64 = 4096;
/// The most a pins file may hold: three keys, with room to spare.
const PINS_CAP: u64 = 64 * 1024;
/// `heavy accept`'s refusal of a build that aborts on panic: such a panic would end the run with
/// no outcome recorded, so it never starts.
#[cfg(not(panic = "unwind"))]
const PANIC_REFUSAL: Option<&str> = Some(
    "this build aborts on panic, so a failure could leave no outcome; install a build whose panic \
     strategy is unwind",
);
/// This build unwinds on panic, so a panic still records its outcome.
#[cfg(panic = "unwind")]
const PANIC_REFUSAL: Option<&str> = None;
/// The fixture build's own line.
const COMPILING: &str = "Compiling hq-fixture v0.1.0";
/// The toolchain probes the demo runs, by the end of the name each record gives.
const PROBES: [&str; 3] = [r#" ["--print", "sysroot"]"#, r#" ["-vV"]"#, r#" ["-V"]"#];
/// The lock file's cargo, by the name its records give.
const LOCKFILE: &str = "cargo generate-lockfile";

/// The one way the acceptance writes, links or removes anything. It refuses a path that is not
/// absolute and plain (a `.` or `..` part), and any path at or under one of its refused roots, as
/// written or as its existing parent folder resolves, so nothing it does can reach the outer
/// reservation or a real slot.
#[derive(Clone)]
struct Scratch {
    refused: Vec<PathBuf>,
}

impl Scratch {
    /// A helper that refuses every path at or under one of `refused`.
    fn refusing(refused: Vec<PathBuf>) -> Self {
        Self { refused }
    }

    /// Ok only for a path this helper may change.
    fn check(&self, path: &Path) -> Result<(), String> {
        let plain = path.is_absolute()
            && !path
                .components()
                .any(|c| matches!(c, Component::CurDir | Component::ParentDir));
        if !plain {
            return Err(format!(
                "{} is not an absolute plain path, so it is not touched",
                path.display()
            ));
        }
        let resolved = path
            .parent()
            .and_then(|parent| parent.canonicalize().ok())
            .map(|parent| match path.file_name() {
                Some(name) => parent.join(name),
                None => parent,
            });
        for root in &self.refused {
            let root_resolved = root.canonicalize().ok();
            for candidate in [Some(path), resolved.as_deref()].into_iter().flatten() {
                let under = candidate.starts_with(root)
                    || root_resolved
                        .as_deref()
                        .is_some_and(|r| candidate.starts_with(r));
                if under {
                    return Err(format!(
                        "{} lies at or under the reservation {}, which this run never changes",
                        path.display(),
                        root.display()
                    ));
                }
            }
        }
        Ok(())
    }

    /// Makes the folder `dir`, then fsyncs its parent so the new entry lasts a crash; one
    /// already there is an error.
    fn create_dir(&self, dir: &Path) -> Result<(), String> {
        self.make_dir(dir)?;
        self.sync_parent(dir)
    }

    /// Makes the folder `dir` alone; one already there is an error, and on any error nothing
    /// was made.
    fn make_dir(&self, dir: &Path) -> Result<(), String> {
        self.check(dir)?;
        fs::create_dir(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))
    }

    /// Fsyncs the parent of `dir`, so its entry lasts a crash.
    fn sync_parent(&self, dir: &Path) -> Result<(), String> {
        let parent = dir
            .parent()
            .ok_or_else(|| format!("{} has no parent folder", dir.display()))?;
        File::open(parent)
            .and_then(|p| p.sync_all())
            .map_err(|e| format!("cannot sync {}: {e}", parent.display()))
    }

    /// Makes the new file `path`, owner-only; one already there is an error.
    fn create_new(&self, path: &Path) -> Result<File, String> {
        self.check(path)?;
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| format!("cannot make {}: {e}", path.display()))
    }

    /// Publishes `bytes` as `dir/name`, never over a file already there: a temp file made new,
    /// written and fsynced, hard-linked into place, which fails on a name already there where a
    /// rename would replace it, the temp name removed, then the folder fsynced.
    fn publish(&self, dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
        let path = dir.join(name);
        let temp = dir.join(format!(".{name}.tmp"));
        self.check(&path)?;
        self.check(&temp)?;
        match fs::symlink_metadata(&path) {
            Ok(_) => return Err(format!("{} already exists", path.display())),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot check {}: {e}", path.display())),
        }
        let mut file = self.create_new(&temp)?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|e| format!("cannot write {}: {e}", temp.display()))?;
        drop(file);
        let linked = fs::hard_link(&temp, &path).map_err(|e| match e.kind() {
            ErrorKind::AlreadyExists => format!("{} already exists", path.display()),
            _ => format!("cannot publish {}: {e}", path.display()),
        });
        let unlinked = self.remove_file(&temp);
        linked?;
        unlinked?;
        File::open(dir)
            .and_then(|d| d.sync_all())
            .map_err(|e| format!("cannot sync {}: {e}", dir.display()))
    }

    /// Makes the link `link` to `target`.
    #[cfg(test)]
    fn symlink(&self, target: &Path, link: &Path) -> Result<(), String> {
        self.check(link)?;
        std::os::unix::fs::symlink(target, link)
            .map_err(|e| format!("cannot link {}: {e}", link.display()))
    }

    /// Sets the permission bits of `path` to `mode`.
    #[cfg(test)]
    fn set_mode(&self, path: &Path, mode: u32) -> Result<(), String> {
        use std::os::unix::fs::PermissionsExt;
        self.check(path)?;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .map_err(|e| format!("cannot set the mode of {}: {e}", path.display()))
    }

    /// Gives the file `path` the second name `link`.
    #[cfg(test)]
    fn hard_link(&self, path: &Path, link: &Path) -> Result<(), String> {
        self.check(link)?;
        fs::hard_link(path, link).map_err(|e| format!("cannot link {}: {e}", link.display()))
    }

    /// Makes the owner-only FIFO `path`.
    #[cfg(test)]
    fn mkfifo(&self, path: &Path) -> Result<(), String> {
        self.check(path)?;
        let c_path = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| format!("{} holds a NUL byte", path.display()))?;
        // SAFETY: `c_path` is NUL-terminated.
        if unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) } == -1 {
            return Err(format!(
                "cannot make {}: {}",
                path.display(),
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }

    /// Removes the file or link `path`.
    fn remove_file(&self, path: &Path) -> Result<(), String> {
        self.check(path)?;
        fs::remove_file(path).map_err(|e| format!("cannot remove {}: {e}", path.display()))
    }

    /// Removes the empty folder `dir`.
    fn remove_dir(&self, dir: &Path) -> Result<(), String> {
        self.check(dir)?;
        fs::remove_dir(dir).map_err(|e| format!("cannot remove {}: {e}", dir.display()))
    }

    /// Removes `path` and everything under it, each entry checked on its own and no link
    /// followed; an entry refused stays, and so does every folder above it.
    #[cfg(test)]
    fn remove_tree(&self, path: &Path) -> Result<(), String> {
        self.check(path)?;
        let meta = fs::symlink_metadata(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        if !meta.is_dir() {
            return self.remove_file(path);
        }
        let mut errors = Vec::new();
        let entries =
            fs::read_dir(path).map_err(|e| format!("cannot list {}: {e}", path.display()))?;
        for entry in entries {
            match entry {
                Ok(entry) => {
                    if let Err(e) = self.remove_tree(&entry.path()) {
                        errors.push(e);
                    }
                }
                Err(e) => errors.push(format!("cannot list {}: {e}", path.display())),
            }
        }
        if !errors.is_empty() {
            return Err(errors.join("; "));
        }
        self.remove_dir(path)
    }
}

/// Every real slot the acceptance must never change: the build volume's, the named volume's, and
/// the named reservation, whatever the case.
fn real_slots(named_volume: Option<&Path>, reservation: Option<&Path>) -> Vec<PathBuf> {
    let mut volumes = vec![PathBuf::from(BUILD_VOLUME)];
    volumes.extend(named_volume.map(Path::to_path_buf));
    let mut slots: Vec<PathBuf> = volumes
        .iter()
        .flat_map(|volume| LOCK_DIRS.iter().map(|name| volume.join(name)))
        .collect();
    slots.extend(reservation.map(Path::to_path_buf));
    slots
}

/// Publishes the record `name` in `evidence`, with the run's correlation.
fn publish_record(
    scratch: &Scratch,
    evidence: &Path,
    correlation: &str,
    name: &str,
    mut body: Value,
) -> Result<(), String> {
    body["correlation"] = json!(correlation);
    let bytes =
        serde_json::to_vec_pretty(&body).map_err(|e| format!("cannot encode {name}: {e}"))?;
    scratch.publish(evidence, name, &bytes)
}

/// When the live run panics: records the outcome `unresolved`, unless one is already
/// published, and names the evidence folder. Nothing here removes anything.
struct KeepOnPanic {
    /// The helper the outcome record is published through.
    scratch: Scratch,
    /// The evidence folder the outcome record goes in.
    evidence: PathBuf,
    /// The run's correlation, carried by the outcome record.
    correlation: String,
}

impl Drop for KeepOnPanic {
    fn drop(&mut self) {
        if !thread::panicking() {
            return;
        }
        let outcome = json!({
            "record": "outcome",
            "outcome": "unresolved",
            "reasons": ["the run panicked"],
        });
        let published = publish_record(
            &self.scratch,
            &self.evidence,
            &self.correlation,
            OUTCOME,
            outcome,
        );
        if let Err(e) = published
            && !e.ends_with("already exists")
        {
            let _ = writeln!(std::io::stderr(), "the outcome record after the panic: {e}");
        }
        // A failed write to stderr is ignored here: a panic while already panicking aborts.
        let _ = writeln!(
            std::io::stderr(),
            "keeping {} on disk: the run panicked, so it is unresolved; the reservation \
             stays held for orch",
            self.evidence.display()
        );
    }
}

/// Who runs the live run: its name in the intent record, and the name each refusal gives each
/// input, so a refusal names what that caller can change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Caller {
    /// The intent record's `caller`.
    name: &'static str,
    /// What names the reservation's slot folder.
    reservation: &'static str,
    /// What names the line its holder file carries.
    line: &'static str,
    /// What names the pinned rustc.
    rustc: &'static str,
}

/// The `heavy_serve_fixture` test target, which reads the variables.
const TEST_CALLER: Caller = Caller {
    name: "test",
    reservation: RESERVATION_VAR,
    line: LINE_VAR,
    rustc: RUSTC_VAR,
};

/// `heavy accept`, which takes two flags and reads the rustc from orch's pins.
const ACCEPT_CALLER: Caller = Caller {
    name: "heavy accept",
    reservation: "--reservation",
    line: "--line",
    rustc: "fixture_rustc in pins.toml",
};

/// The outer reservation orch took by hand: its folder and the line its holder file carries.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Reservation {
    /// The slot folder.
    dir: PathBuf,
    /// The line its holder file carries.
    line: String,
    /// What named the line, for the refusals.
    line_name: &'static str,
}

/// The reservation `dir` and `line` name, as `caller` gives them: `dir` exactly
/// `<volume>/<one of LOCK_DIRS>`, and `line` one non-empty line.
fn reservation_of(
    caller: &Caller,
    volume: &Path,
    dir: Option<OsString>,
    line: Option<OsString>,
) -> Result<Reservation, String> {
    let Caller {
        reservation: reservation_name,
        line: line_name,
        ..
    } = *caller;
    let dir = PathBuf::from(dir.ok_or_else(|| {
        format!(
            "{reservation_name} is not set: name the slot folder orch took by hand, exactly \
             {}/<one of {LOCK_DIRS:?}>; the run never starts without it",
            volume.display()
        )
    })?);
    if !LOCK_DIRS.iter().any(|name| dir == volume.join(name)) {
        return Err(format!(
            "{reservation_name} {} is not exactly {}/<one of {LOCK_DIRS:?}>",
            dir.display(),
            volume.display()
        ));
    }
    let line = line
        .ok_or_else(|| {
            format!(
                "{line_name} is not set: name the line the reservation's holder file carries; \
                 the run never starts without it"
            )
        })?
        .into_string()
        .map_err(|_| format!("{line_name} is not UTF-8"))?;
    if line.is_empty() || line.contains(['\n', '\r', '\0']) {
        return Err(format!("{line_name} is not one non-empty line"));
    }
    Ok(Reservation {
        dir,
        line,
        line_name,
    })
}

/// The reservation is a folder, not a link, whose holder file reads exactly its line, with at most
/// one trailing newline. It only reads.
fn check_holder(reservation: &Reservation) -> Result<(), String> {
    let dir = &reservation.dir;
    let meta = fs::symlink_metadata(dir)
        .map_err(|e| format!("the reservation {} cannot be read: {e}", dir.display()))?;
    if !meta.is_dir() {
        return Err(format!("the reservation {} is not a folder", dir.display()));
    }
    let holder = dir.join(HOLDER_FILE);
    // A FIFO or a device in its place is refused before it is opened, so it cannot hold the run.
    let text = open_regular(&holder)
        .and_then(|(file, _)| read_capped(&file, HOLDER_CAP, &holder))
        .and_then(|bytes| {
            String::from_utf8(bytes).map_err(|_| format!("{} is not UTF-8", holder.display()))
        })
        .map_err(|e| format!("the holder file {e}"))?;
    let found = text.strip_suffix('\n').unwrap_or(&text);
    if found != reservation.line {
        return Err(format!(
            "the holder file {} reads {found:?}, not {}",
            holder.display(),
            reservation.line_name
        ));
    }
    Ok(())
}

/// Opens `path` to read and gives the handle with its own metadata, which must be a regular
/// file's. Its folder is opened first, following no link at its last part, and the name is looked
/// up in that open folder, so a folder swapped for a link after its check is never followed. The
/// entry must be a regular file, not followed if it is a link, before it is opened, so no FIFO or
/// device is opened at all. The open still follows no link, waits on nothing and takes no
/// controlling terminal, as the entry can change between the look and the open. Every later check
/// and read uses that handle, so a file put in its place after the open is never read.
fn open_regular(path: &Path) -> Result<(File, fs::Metadata), String> {
    let shown = path.display();
    let unreadable = |e: std::io::Error| format!("{shown} cannot be read: {e}");
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(format!("{shown} names no file in a folder"));
    };
    let c_name = CString::new(name.as_bytes()).map_err(|_| format!("{shown} holds a NUL byte"))?;
    let folder = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)
        .map_err(|e| format!("the folder of {shown} cannot be read: {e}"))?;
    let mut stat = MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `c_name` is NUL-terminated, `stat` has room for one `struct stat`, and `folder`
    // stays open for the call.
    let rc = unsafe {
        libc::fstatat(
            folder.as_raw_fd(),
            c_name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if rc == -1 {
        return Err(unreadable(std::io::Error::last_os_error()));
    }
    // SAFETY: fstatat returned 0, so it filled `stat`.
    let stat = unsafe { stat.assume_init() };
    if stat.st_mode & libc::S_IFMT != libc::S_IFREG {
        return Err(format!("{shown} is not a regular file"));
    }
    let flags =
        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC;
    // SAFETY: `c_name` is NUL-terminated and `folder` stays open for the call. No flag creates a
    // file, so openat reads no mode argument.
    let fd = unsafe { libc::openat(folder.as_raw_fd(), c_name.as_ptr(), flags) };
    if fd == -1 {
        return Err(unreadable(std::io::Error::last_os_error()));
    }
    // SAFETY: openat returned a new descriptor that nothing else owns.
    let file = unsafe { File::from_raw_fd(fd) };
    let meta = file.metadata().map_err(unreadable)?;
    if !meta.file_type().is_file() {
        return Err(format!("{shown} is not a regular file"));
    }
    Ok((file, meta))
}

/// The bytes of `file`, opened from `path`; one longer than `cap` is refused.
fn read_capped(file: &File, cap: u64, path: &Path) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    file.take(cap.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{} cannot be read: {e}", path.display()))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > cap {
        return Err(format!("{} holds more than {cap} bytes", path.display()));
    }
    Ok(bytes)
}

/// The SHA-256 of what `file`, opened from `path`, holds, read from that handle.
fn sha256_of(mut file: &File, path: &Path) -> Result<String, String> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; 1 << 16];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        }
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// The regular file `path`, read from one handle, gives the `reviewed` SHA-256; the error names
/// the file, the reviewed digest and the digest found.
fn check_regular_digest(path: &Path, reviewed: &str) -> Result<(), String> {
    let (file, _) = open_regular(path)?;
    digest_is(path, &sha256_of(&file, path)?, reviewed)
}

/// `found`, the digest of `path`, is the `reviewed` one.
fn digest_is(path: &Path, found: &str, reviewed: &str) -> Result<(), String> {
    if found != reviewed {
        return Err(format!(
            "{} does not match its reviewed digest: expected SHA-256 {reviewed}, found {found}",
            path.display()
        ));
    }
    Ok(())
}

/// Adds a reason when the reservation is no longer the one the run started under: a run under
/// another holder proves nothing, so its outcome is unresolved.
fn recheck_holder(reservation: &Reservation, reasons: &mut Vec<String>) {
    if let Err(e) = check_holder(reservation) {
        reasons.push(format!("the reservation changed during the run: {e}"));
    }
}

/// heavy's reap record: its pid and start time, and its end as the wait gave it, raw.
fn heavy_reap(pid: u32, start: Option<&u64>, status: ExitStatus) -> Value {
    json!({
        "record": "heavy-reap",
        "heavy_pid": pid,
        "heavy_start_time": start,
        "raw_status": status.into_raw(),
        "exit": status.code(),
        "signal": status.signal(),
    })
}

/// The first 16 hex digits of the SHA-256 of `line`: the run's correlation, and its evidence
/// folder's name.
fn correlation(line: &str) -> String {
    Sha256::digest(line.as_bytes())
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The gate's real marker is absent, and the volume has the service's floor free.
fn preflight(volume: &Path) -> Result<(), String> {
    match fs::symlink_metadata(GATE_MARKER) {
        Ok(_) => {
            return Err(format!(
                "the gate's marker {GATE_MARKER} exists: its round runs"
            ));
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => {
            return Err(format!(
                "the gate's marker {GATE_MARKER} cannot be checked: {e}"
            ));
        }
    }
    let free = volume_free_bytes(volume)
        .map_err(|e| format!("free space on {} cannot be read: {e}", volume.display()))?;
    if free < FLOOR_GIB * GIB {
        return Err(format!(
            "{} has {} GiB free, below the floor of {FLOOR_GIB} GiB",
            volume.display(),
            free / GIB
        ));
    }
    Ok(())
}

/// The pinned rustc `rustc` names, as `name` gives it, made canonical, in no Cargo home and in
/// no part of a rustup home but one installed toolchain.
fn pinned_rustc(name: &str, rustc: Option<OsString>) -> Result<PathBuf, String> {
    let rustc = PathBuf::from(rustc.ok_or_else(|| {
        format!(
            "{name} is not set: name the exact installed 1.99.0 toolchain's bin/rustc \
             (no rustup proxy); the run requires it and never starts without it"
        )
    })?);
    let rustc = rustc
        .canonicalize()
        .map_err(|e| format!("{name} {} cannot be resolved: {e}", rustc.display()))?;
    if let Some(home) = personal_tool_state_in(&rustc) {
        return Err(format!(
            "{name} {} lies in a {home} folder outside one installed toolchain",
            rustc.display()
        ));
    }
    Ok(rustc)
}

/// `bin/cargo` in the pinned rustc's canonical sysroot, read once the rustc's bytes give the
/// reviewed digest. The probe's tool homes are an empty folder that takes no write.
fn pinned_cargo(rustc: &Path, reviewed: &str) -> Result<PathBuf, String> {
    check_digest(rustc, reviewed)?;
    let out = Command::new(rustc)
        .args(["--print", "sysroot"])
        .env_clear()
        .env("HOME", EMPTY_HOME)
        .env("RUSTUP_HOME", Path::new(EMPTY_HOME).join("rustup"))
        .env("CARGO_HOME", Path::new(EMPTY_HOME).join("cargo"))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run {} --print sysroot: {e}", rustc.display()))?;
    if !out.status.success() {
        return Err(format!(
            "{} --print sysroot failed with {}: {}",
            rustc.display(),
            out.status,
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let sysroot =
        String::from_utf8(out.stdout).map_err(|_| "the sysroot path is not UTF-8".to_string())?;
    let tc = Path::new(sysroot.trim())
        .canonicalize()
        .map_err(|e| format!("cannot resolve the sysroot {}: {e}", sysroot.trim()))?;
    Ok(tc.join("bin").join("cargo"))
}

/// `bin/cargo` beside the pinned rustc, found from the toolchain's layout alone: the canonical
/// `rustc` must be `<tc>/bin/rustc`, and its bytes must give the reviewed digest. It runs
/// nothing, so `heavy accept` starts no process before its intent record; the cargo's own checks
/// are [`Reviewed::cargo`]'s.
fn layout_cargo(rustc: &Path, reviewed: &str) -> Result<PathBuf, String> {
    let tc = rustc
        .parent()
        .filter(|_| rustc.file_name() == Some(OsStr::new("rustc")))
        .filter(|bin| bin.file_name() == Some(OsStr::new("bin")))
        .and_then(Path::parent)
        .ok_or_else(|| {
            format!(
                "the pinned rustc {} is not <toolchain>/bin/rustc, so no cargo is beside it",
                rustc.display()
            )
        })?;
    check_regular_digest(rustc, reviewed)?;
    Ok(tc.join("bin").join("cargo"))
}

/// The reviewed digest `given` from the variable `var` when set, else the digest of `binary`
/// as it is now.
fn reviewed_digest(var: &str, given: Option<String>, binary: &Path) -> Result<String, String> {
    match given {
        Some(digest) if valid_sha256(&digest) => Ok(digest),
        Some(_) => Err(format!("{var} is not 64 lowercase hex digits")),
        None => sha256_file(binary),
    }
}

/// Where the run's reviewed digests come from.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Reviewed {
    /// The test target's: each given when set, else measured from the binary the run chose, so
    /// the run is then its own reviewer.
    GivenOrMeasured {
        rustc: Option<String>,
        cargo: Option<String>,
    },
    /// `heavy accept`'s: orch's pins, each required and never measured in its place.
    Required { rustc: String, cargo: String },
}

impl Reviewed {
    /// The reviewed digest of the pinned rustc `binary`; under [`Reviewed::Required`] it is the
    /// pin itself, which [`layout_cargo`] then checks the binary against.
    fn rustc(&self, binary: &Path) -> Result<String, String> {
        match self {
            Self::GivenOrMeasured { rustc, .. } => {
                reviewed_digest(RUSTC_SHA256_VAR, rustc.clone(), binary)
            }
            Self::Required { rustc, .. } => required_digest("fixture_rustc_sha256", rustc),
        }
    }

    /// The reviewed digest of the cargo `binary`; under [`Reviewed::Required`] the pin, and the
    /// binary, a regular file read from one handle, must give it before anything is made.
    fn cargo(&self, binary: &Path) -> Result<String, String> {
        match self {
            Self::GivenOrMeasured { cargo, .. } => {
                reviewed_digest(CARGO_SHA256_VAR, cargo.clone(), binary)
            }
            Self::Required { cargo, .. } => {
                let digest = required_digest("fixture_cargo_sha256", cargo)?;
                check_regular_digest(binary, &digest)?;
                Ok(digest)
            }
        }
    }
}

/// The required digest `given` from the pin `name`: it is never computed here, so a binary that
/// differs from the pin is refused, never taken as its own reviewer.
fn required_digest(name: &str, given: &str) -> Result<String, String> {
    if valid_sha256(given) {
        Ok(given.to_string())
    } else {
        Err(format!("{name} is not 64 lowercase hex digits"))
    }
}

/// A path as a TOML basic string; the paths here need no escape.
fn quoted(path: &Path) -> Result<String, String> {
    let text = path
        .to_str()
        .ok_or_else(|| format!("{} is not UTF-8", path.display()))?;
    if text.contains(['"', '\\']) {
        return Err(format!("{text} needs TOML escapes"));
    }
    Ok(format!("\"{text}\""))
}

/// Where one serve-fixture config puts things.
struct Folders<'a> {
    /// The folder the state root, lock root and receipts folder go under.
    base: &'a Path,
    /// The disk whose free space the demo checks.
    disk: &'a Path,
    /// The gate marker the demo's admission reads.
    gate_marker: &'a Path,
    /// The pinned rustc.
    rustc: &'a Path,
    /// The reviewed rustc and cargo digests.
    digests: (&'a str, &'a str),
    /// The run's correlation.
    correlation: &'a str,
}

/// A serve-fixture config: the given folders under `base`, the given gate marker, the service's
/// floor, the pinned rustc, the digests, the receipts folder and the correlation.
fn config_text(f: &Folders<'_>) -> Result<String, String> {
    Ok(format!(
        "state_root = {}\n\
         lock_root = {}\n\
         disk = {}\n\
         floor_gib = {FLOOR_GIB}\n\
         gate_marker = {}\n\
         fixture_rustc = {}\n\
         fixture_rustc_sha256 = \"{}\"\n\
         fixture_cargo_sha256 = \"{}\"\n\
         receipt_dir = {}\n\
         run_correlation = \"{}\"\n",
        quoted(&f.base.join("state-root"))?,
        quoted(&f.base.join("locks"))?,
        quoted(f.disk)?,
        quoted(f.gate_marker)?,
        quoted(f.rustc)?,
        f.digests.0,
        f.digests.1,
        quoted(&f.base.join("receipts"))?,
        f.correlation,
    ))
}

/// Starts the built `heavy` at `heavy` with `args`, a cleared environment and no stdin, its output
/// in new files in `dir`, in its own process group, so no signal to the caller's group reaches it.
fn spawn_heavy<S: AsRef<OsStr>>(
    scratch: &Scratch,
    heavy: &Path,
    dir: &Path,
    args: &[S],
) -> Result<Child, String> {
    let stdout = scratch.create_new(&dir.join("heavy.stdout"))?;
    let stderr = scratch.create_new(&dir.join("heavy.stderr"))?;
    Command::new(heavy)
        .args(args)
        .env_clear()
        .env("LANG", "C")
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .process_group(0)
        .spawn()
        .map_err(|e| format!("cannot start heavy: {e}"))
}

/// How a wait on heavy ended.
enum Waited {
    /// It ended so.
    Ended(ExitStatus),
    /// Still running at the limit: it was sent no signal and is left as it is.
    Running,
    /// Its state could not be read.
    Unknown(String),
}

/// Waits for `child` up to `limit`, sending it nothing.
fn wait_within(child: &mut Child, limit: Duration) -> Waited {
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Waited::Ended(status),
            Ok(None) if Instant::now() >= deadline => return Waited::Running,
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(e) => return Waited::Unknown(e.to_string()),
        }
    }
}

/// The position of the first of `lines` that `matches`, or why it is missing.
fn find(lines: &[&str], what: &str, matches: impl Fn(&str) -> bool) -> Result<usize, String> {
    lines
        .iter()
        .position(|line| matches(line))
        .ok_or_else(|| format!("no {what} line"))
}

/// The run id of a serve-fixture stdout whose lines all came, once each and in order, or the
/// first that did not.
fn check_lines(stdout: &str) -> Result<String, String> {
    let lines: Vec<&str> = stdout.lines().collect();
    let ready = find(&lines, "ready", |l| l == "serve-fixture: ready")?;
    let submitted = find(&lines, "submitted", |l| {
        l.starts_with("serve-fixture: submitted ")
    })?;
    let id = lines[submitted]["serve-fixture: submitted ".len()..].to_string();
    if !id.starts_with('r') || id[1..].parse::<u64>().is_err() {
        return Err(format!("{id:?} is not a run id"));
    }
    let submits = lines
        .iter()
        .filter(|l| l.starts_with("serve-fixture: submitted "))
        .count();
    if submits != 1 {
        return Err(format!("{submits} submitted lines, not one"));
    }
    let want = format!("serve-fixture: result {id} ok exit 0");
    let result = find(&lines, "ok result", |l| l == want)?;
    let starts = find(&lines, "one-start", |l| l == "serve-fixture: starts 1")?;
    let compiling = find(&lines, COMPILING, |l| {
        l.starts_with("serve-fixture: | ") && l.contains(COMPILING)
    })?;
    let stopped = find(&lines, "stopped", |l| l == "serve-fixture: stopped")?;
    let order = [ready, submitted, result, starts, compiling, stopped];
    if !order.windows(2).all(|w| w[0] < w[1]) || stopped != lines.len() - 1 {
        return Err(format!(
            "the lines are out of order: {order:?} of {}",
            lines.len()
        ));
    }
    Ok(id)
}

/// The names in `dir`.
fn names_in(dir: &Path) -> Result<Vec<String>, String> {
    let list = |e: std::io::Error| format!("cannot list {}: {e}", dir.display());
    let mut names = Vec::new();
    for entry in fs::read_dir(dir).map_err(list)? {
        names.push(
            entry
                .map_err(list)?
                .file_name()
                .to_string_lossy()
                .into_owned(),
        );
    }
    names.sort();
    Ok(names)
}

/// Whether `path` is gone, read without following a link; an error when that cannot be told.
fn gone(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(true),
        Err(e) => Err(format!("{} cannot be checked: {e}", path.display())),
    }
}

/// Why `path` is not shown gone, if it is not.
fn still_there(path: &Path, what: &str) -> Option<String> {
    match gone(path) {
        Ok(true) => None,
        Ok(false) => Some(format!("{what} {} is still there", path.display())),
        Err(e) => Some(e),
    }
}

/// What a serve-fixture run left that it should not have: the fresh state folder or anything in
/// the state root, the demo's build folder, an inner slot not free, or anything in the lock root.
fn check_left(stderr: &str, volume: &Path, state_root: &Path, lock_root: &Path) -> Vec<String> {
    let mut left = Vec::new();
    match state_folder(stderr) {
        Some(fresh) if fresh.parent() == Some(state_root) => {
            left.extend(still_there(&fresh, "the state folder"));
        }
        Some(fresh) => left.push(format!("{} is not in the state root", fresh.display())),
        None => left.push("stderr names no state folder".into()),
    }
    match demo_build_folder(stderr, volume) {
        Some(build) => left.extend(still_there(&build, "the build folder")),
        None => left.push("the build folder is unknown: stderr names no state folder".into()),
    }
    for lock in LOCK_DIRS {
        left.extend(still_there(&lock_root.join(lock), "the inner slot"));
    }
    for root in [state_root, lock_root] {
        match names_in(root) {
            Ok(names) if names.is_empty() => {}
            Ok(names) => left.push(format!("{} still holds {names:?}", root.display())),
            Err(e) => left.push(e),
        }
    }
    left
}

/// The fresh state folder the command named on `stderr`.
fn state_folder(stderr: &str) -> Option<PathBuf> {
    stderr
        .lines()
        .find_map(|l| l.strip_prefix("serve-fixture: state folder "))
        .map(PathBuf::from)
}

/// The build folder the command makes on `volume` for the state folder it named on `stderr`.
fn demo_build_folder(stderr: &str, volume: &Path) -> Option<PathBuf> {
    let name = state_folder(stderr)?
        .file_name()?
        .to_string_lossy()
        .into_owned();
    Some(volume.join(format!("hylla-build-{name}")))
}

/// One child as its records name it: what, pid, process group and start time.
type ChildKey = (String, i64, Option<i64>, Option<u64>);

fn child_key(record: &Value) -> ChildKey {
    (
        record["what"].as_str().unwrap_or_default().to_string(),
        record["pid"].as_i64().unwrap_or_default(),
        record["pgid"].as_i64(),
        record["start_time"].as_u64(),
    )
}

/// Why the child records in `dir` do not account for every child of run `run`, none when they
/// do: every record whole and carrying `correlation`; every start with a proven group and start
/// time and exactly one reap of the same child, an exit 0 with its group empty after it; every reap
/// with its start; and the starts exactly the three toolchain probes, the lock file's cargo and
/// the one build of `run`.
fn check_receipts(dir: &Path, correlation: &str, run: Option<&str>) -> Vec<String> {
    let mut open = Vec::new();
    let names = match names_in(dir) {
        Ok(names) => names,
        Err(e) => return vec![e],
    };
    let mut starts = Vec::new();
    let mut reaps = Vec::new();
    for name in &names {
        let kind = match name.rsplit_once('-') {
            _ if name.starts_with('.') => {
                open.push(format!("{name} is a record left half written"));
                continue;
            }
            Some((_, "start.json")) => "start",
            Some((_, "reap.json")) => "reap",
            _ => {
                open.push(format!("{name} is not a child record"));
                continue;
            }
        };
        let path = dir.join(name);
        let record: Value = match fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).map_err(|e| e.to_string()))
        {
            Ok(record) => record,
            Err(e) => {
                open.push(format!("{} cannot be read: {e}", path.display()));
                continue;
            }
        };
        if record["correlation"] != correlation {
            open.push(format!("{name} carries another run's correlation"));
        }
        if record["record"] != format!("child-{kind}") {
            open.push(format!("{name} is not a {kind} record"));
        }
        if kind == "start" {
            starts.push(record);
        } else {
            reaps.push(record);
        }
    }
    for start in &starts {
        let key = child_key(start);
        let named = format!("{} pid {}", key.0, key.1);
        if key.2.is_none() || key.3.is_none() {
            open.push(format!(
                "{named}: its process group or start time is unproven"
            ));
        }
        let matched: Vec<&Value> = reaps.iter().filter(|r| child_key(r) == key).collect();
        match matched.as_slice() {
            [reap] => {
                if reap["exit"] != 0 {
                    open.push(format!(
                        "{named}: its reap gives exit {}, not 0",
                        reap["exit"]
                    ));
                }
                if reap["group_empty"] != true {
                    open.push(format!(
                        "{named}: its group read after the reap gives {}, not empty",
                        reap["group_empty"]
                    ));
                }
            }
            [] => open.push(format!("{named}: started, with no reap recorded")),
            more => open.push(format!("{named}: {} reaps recorded", more.len())),
        }
    }
    for reap in &reaps {
        let key = child_key(reap);
        if !starts.iter().any(|s| child_key(s) == key) {
            open.push(format!("{} pid {}: reaped, with no start", key.0, key.1));
        }
    }
    let whats: Vec<String> = starts.iter().map(|s| child_key(s).0).collect();
    let count = |matches: &dyn Fn(&str) -> bool| whats.iter().filter(|w| matches(w)).count();
    for probe in PROBES {
        let n = count(&|w| w.ends_with(probe));
        if n != 1 {
            open.push(format!("{n} starts of the probe{probe}, not one"));
        }
    }
    let n = count(&|w| w == LOCKFILE);
    if n != 1 {
        open.push(format!("{n} starts of {LOCKFILE}, not one"));
    }
    match run {
        Some(run) => {
            let n = count(&|w| w == run);
            if n != 1 {
                open.push(format!("{n} starts of the build of {run}, not one"));
            }
        }
        None => open.push("the build's records cannot be matched: no run id came".into()),
    }
    if whats.len() != PROBES.len() + 2 {
        open.push(format!(
            "{} children started, not {}",
            whats.len(),
            PROBES.len() + 2
        ));
    }
    open
}

/// The live run's own folders and records.
struct Live {
    scratch: Scratch,
    caller: Caller,
    heavy: PathBuf,
    /// The SHA-256 the bytes of `heavy` must still give right before the spawn, when pinned.
    heavy_sha256: Option<String>,
    volume: PathBuf,
    reservation: Reservation,
    correlation: String,
    evidence: PathBuf,
}

impl Live {
    fn config(&self) -> PathBuf {
        self.evidence.join("serve-fixture.toml")
    }

    fn state_root(&self) -> PathBuf {
        self.evidence.join("state-root")
    }

    fn lock_root(&self) -> PathBuf {
        self.evidence.join("locks")
    }

    fn receipts(&self) -> PathBuf {
        self.evidence.join("receipts")
    }

    /// Publishes the record `name` in the evidence folder, with the correlation.
    fn record(&self, name: &str, body: Value) -> Result<(), String> {
        publish_record(&self.scratch, &self.evidence, &self.correlation, name, body)
    }

    /// Makes the demo's folders and config, records the intent, launches heavy, records its
    /// identity, waits for it and checks what it did. Each reason the run is not completed goes
    /// to `reasons`; the result says whether heavy was launched.
    fn run(&self, rustc: &Path, digests: (&str, &str), reasons: &mut Vec<String>) -> bool {
        for dir in [self.state_root(), self.lock_root(), self.receipts()] {
            if let Err(e) = self.scratch.create_dir(&dir) {
                reasons.push(format!("not launched: {e}"));
                return false;
            }
        }
        let text = config_text(&Folders {
            base: &self.evidence,
            disk: &self.volume,
            // The gate's real marker, so the demo's own admission holds the run while a gate
            // round runs, as the preflight refused to start one.
            gate_marker: Path::new(GATE_MARKER),
            rustc,
            digests,
            correlation: &self.correlation,
        });
        let config = self.config();
        let written = text.and_then(|text| {
            self.scratch
                .publish(&self.evidence, "serve-fixture.toml", text.as_bytes())
        });
        if let Err(e) = written {
            reasons.push(format!("not launched: the config: {e}"));
            return false;
        }
        let caller_pid = std::process::id();
        let caller_start = i32::try_from(caller_pid)
            .map_err(|_| format!("the caller's pid {caller_pid} is out of range"))
            .and_then(process_start_time);
        let intent = intent_record(
            &self.caller,
            &self.reservation,
            caller_pid,
            caller_start.as_ref().ok(),
            &config,
            &self.state_root(),
        );
        let intended = caller_start.and_then(|_| self.record(INTENT, intent));
        if let Err(e) = intended {
            reasons.push(format!("not launched: the intent record: {e}"));
            return false;
        }
        let args = [
            OsStr::new("serve-fixture"),
            OsStr::new("--config"),
            config.as_os_str(),
        ];
        // A pinned install is checked again here, as close to the spawn as it can be. This proves
        // its bytes only at the moment of the hash: the system cannot run an open handle, so the
        // spawn names the path again.
        if let Some(pinned) = &self.heavy_sha256
            && let Err(e) = recheck_install(&self.heavy, pinned)
        {
            reasons.push(format!("not launched: {e}"));
            return false;
        }
        let mut child = match spawn_heavy(&self.scratch, &self.heavy, &self.evidence, &args) {
            Ok(child) => child,
            Err(e) => {
                reasons.push(format!("heavy did not start: {e}"));
                return false;
            }
        };
        let pid = child.id();
        // From here a death of this process leaves the run uncertain, never not started.
        let start = i32::try_from(pid)
            .map_err(|_| format!("heavy's pid {pid} is out of range"))
            .and_then(process_start_time);
        let identity = start.clone().and_then(|start| {
            self.record(
                IDENTITY,
                json!({ "record": "identity", "heavy_pid": pid, "heavy_start_time": start }),
            )
        });
        if let Err(e) = identity {
            reasons.push(format!("heavy pid {pid}: its identity record: {e}"));
        }
        let status = match wait_within(&mut child, RUN_LIMIT) {
            Waited::Ended(status) => status,
            Waited::Running => {
                reasons.push(format!(
                    "heavy pid {pid} did not end within {}s; it was sent no signal and is left \
                     as it is",
                    RUN_LIMIT.as_secs()
                ));
                return true;
            }
            Waited::Unknown(e) => {
                reasons.push(format!("heavy pid {pid}: its state cannot be read: {e}"));
                return true;
            }
        };
        // Before any output is read, so heavy's own end is on disk whatever happens next.
        if let Err(e) = self.record(HEAVY_REAP, heavy_reap(pid, start.as_ref().ok(), status)) {
            reasons.push(format!("heavy pid {pid}: its reap record: {e}"));
            return true;
        }
        let read = |name: &str| {
            let path = self.evidence.join(name);
            fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))
        };
        let (stdout, stderr) = match (read("heavy.stdout"), read("heavy.stderr")) {
            (Ok(stdout), Ok(stderr)) => (stdout, stderr),
            (out, err) => {
                reasons.extend(out.err());
                reasons.extend(err.err());
                return true;
            }
        };
        let _ = writeln!(
            std::io::stderr(),
            "heavy pid {pid} ended {status}\nstdout:\n{stdout}\nstderr:\n{stderr}"
        );
        if status.code() != Some(0) {
            reasons.push(format!(
                "serve-fixture ended {status}, not exit 0; its output is in heavy.stdout and \
                 heavy.stderr"
            ));
        }
        let run = match check_lines(&stdout) {
            Ok(run) => Some(run),
            Err(e) => {
                reasons.push(e);
                None
            }
        };
        reasons.extend(check_left(
            &stderr,
            &self.volume,
            &self.state_root(),
            &self.lock_root(),
        ));
        reasons.extend(check_receipts(
            &self.receipts(),
            &self.correlation,
            run.as_deref(),
        ));
        true
    }

    /// After a pass: removes the work it made and keeps the records.
    fn tidy(&self) -> Result<(), String> {
        for file in [
            self.config(),
            self.evidence.join("heavy.stdout"),
            self.evidence.join("heavy.stderr"),
        ] {
            self.scratch.remove_file(&file)?;
        }
        self.scratch.remove_dir(&self.state_root())?;
        self.scratch.remove_dir(&self.lock_root())
    }
}

/// The intent record: the reservation, the line, which caller runs the run and its pid and start
/// time, the config and the planned state root.
fn intent_record(
    caller: &Caller,
    reservation: &Reservation,
    caller_pid: u32,
    caller_start: Option<&u64>,
    config: &Path,
    state_root: &Path,
) -> Value {
    json!({
        "record": "intent",
        "reservation": reservation.dir.display().to_string(),
        "line": reservation.line,
        "caller": caller.name,
        "caller_pid": caller_pid,
        "caller_start_time": caller_start,
        "config": config.display().to_string(),
        "state_root": state_root.display().to_string(),
    })
}

/// What the live run takes, as plain values: the caller reads the variables.
pub struct LiveInputs {
    /// The built `heavy` binary.
    pub heavy: PathBuf,
    /// The mounted build volume, by its canonical path.
    pub volume: PathBuf,
    /// The reservation's slot folder, as [`RESERVATION_VAR`] gives it.
    pub reservation: Option<OsString>,
    /// The line its holder file carries, as [`LINE_VAR`] gives it.
    pub line: Option<OsString>,
    /// The pinned rustc, as [`RUSTC_VAR`] gives it.
    pub rustc: Option<OsString>,
    /// The reviewed rustc digest, as [`RUSTC_SHA256_VAR`] gives it; none derives it.
    pub rustc_sha256: Option<String>,
    /// The reviewed cargo digest, as [`CARGO_SHA256_VAR`] gives it; none derives it.
    pub cargo_sha256: Option<String>,
}

/// How a live run ended once its evidence folder was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Exit 0 and every check held; the evidence folder keeps only its records.
    Completed,
    /// The run is not shown completed: the evidence folder keeps everything.
    Unresolved {
        /// The evidence folder, for orch to read.
        evidence: PathBuf,
        /// Each reason the run is not completed.
        reasons: Vec<String>,
    },
}

/// The live run as the test target runs it: every check before anything is made, then the run in
/// its evidence folder. An error is a refusal before anything was made; the reservation is only
/// ever read.
pub fn run_live(inputs: LiveInputs) -> Result<Outcome, String> {
    let LiveInputs {
        heavy,
        volume,
        reservation,
        line,
        rustc,
        rustc_sha256,
        cargo_sha256,
    } = inputs;
    run_checked(
        LiveRun {
            caller: TEST_CALLER,
            heavy,
            heavy_sha256: None,
            volume,
            reservation,
            line,
            rustc,
            reviewed: Reviewed::GivenOrMeasured {
                rustc: rustc_sha256,
                cargo: cargo_sha256,
            },
        },
        &Cell::new(false),
    )
}

/// One live run's inputs, from either caller.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LiveRun {
    caller: Caller,
    /// The `heavy` binary the run spawns.
    heavy: PathBuf,
    /// The SHA-256 its bytes must give right before the spawn, when it is pinned.
    heavy_sha256: Option<String>,
    /// The mounted build volume, by its canonical path.
    volume: PathBuf,
    reservation: Option<OsString>,
    line: Option<OsString>,
    rustc: Option<OsString>,
    reviewed: Reviewed,
}

/// The evidence folder of the run whose line has `correlation`.
fn evidence_folder(volume: &Path, correlation: &str) -> PathBuf {
    volume.join(format!("{EVIDENCE_PREFIX}{correlation}"))
}

/// The one run path of both callers: every check before anything is made, then the run in its
/// evidence folder. An error is a refusal before anything was made; the reservation is only ever
/// read. `made` turns true once the evidence folder exists.
fn run_checked(run: LiveRun, made: &Cell<bool>) -> Result<Outcome, String> {
    let LiveRun {
        caller,
        heavy,
        heavy_sha256,
        volume,
        reservation,
        line,
        rustc,
        reviewed,
    } = run;
    let reservation = reservation_of(&caller, &volume, reservation, line)?;
    check_holder(&reservation).map_err(|e| format!("{e}; nothing was made"))?;
    preflight(&volume)?;
    let rustc = pinned_rustc(caller.rustc, rustc)?;
    let rustc_digest = reviewed.rustc(&rustc)?;
    let cargo = match &reviewed {
        // `heavy accept` starts no process before its intent record, so its cargo comes from the
        // toolchain's layout.
        Reviewed::Required { .. } => layout_cargo(&rustc, &rustc_digest)?,
        // The test target asks the rustc for its sysroot, which also finds a cargo outside the
        // `<tc>/bin` layout, so it keeps that probe.
        Reviewed::GivenOrMeasured { .. } => pinned_cargo(&rustc, &rustc_digest)?,
    };
    let cargo_digest = reviewed.cargo(&cargo)?;

    let correlation = correlation(&reservation.line);
    let evidence = evidence_folder(&volume, &correlation);
    // Every real slot, the reservation among them.
    let scratch = Scratch::refusing(real_slots(Some(&volume), Some(&reservation.dir)));
    if !scratch.refused.contains(&reservation.dir) {
        return Err(format!(
            "the reservation {} is not among the refused slots; nothing was made",
            reservation.dir.display()
        ));
    }
    // Read again after the digest work, right before the first thing is made.
    check_holder(&reservation).map_err(|e| format!("{e}; nothing was made"))?;
    preflight(&volume)?;
    scratch.make_dir(&evidence).map_err(|e| {
        format!("{e}; a folder of this line's run exists or cannot be made, so nothing was made")
    })?;
    made.set(true);
    // Armed at once, so a panic from here on still publishes its outcome record.
    let _kept = KeepOnPanic {
        scratch: scratch.clone(),
        evidence: evidence.clone(),
        correlation: correlation.clone(),
    };
    if let Err(e) = scratch.sync_parent(&evidence) {
        let reason = format!("not launched: the evidence folder was made, but {e}");
        // The folder may already be on disk, so it carries its own outcome for orch to read.
        let outcome = json!({
            "record": "outcome",
            "outcome": "unresolved",
            "launched": false,
            "reasons": [reason],
        });
        let mut reasons = vec![reason];
        if let Err(e) = publish_record(&scratch, &evidence, &correlation, OUTCOME, outcome) {
            reasons.push(format!("the outcome record: {e}"));
        }
        return Ok(Outcome::Unresolved { evidence, reasons });
    }
    let _ = writeln!(
        std::io::stderr(),
        "serve-fixture acceptance: evidence folder {}",
        evidence.display()
    );
    let live = Live {
        scratch,
        caller,
        heavy,
        heavy_sha256,
        volume,
        reservation,
        correlation,
        evidence,
    };

    let mut reasons = Vec::new();
    let launched = live.run(&rustc, (&rustc_digest, &cargo_digest), &mut reasons);
    recheck_holder(&live.reservation, &mut reasons);
    // Before the outcome, so a tidy that fails is one of its reasons.
    if reasons.is_empty()
        && let Err(e) = live.tidy()
    {
        reasons.push(format!(
            "the run completed, but its work cannot be removed: {e}"
        ));
    }
    let completed = reasons.is_empty();
    let outcome = json!({
        "record": "outcome",
        "outcome": if completed { "completed" } else { "unresolved" },
        "launched": launched,
        "reasons": reasons,
    });
    if let Err(e) = live.record(OUTCOME, outcome) {
        reasons.push(format!("the outcome record: {e}"));
    }
    let shown = live.evidence.display();
    if reasons.is_empty() {
        let _ = writeln!(
            std::io::stderr(),
            "serve-fixture acceptance: completed; {shown} keeps only its records, for orch to read \
             before it releases the reservation and removes the folder"
        );
        return Ok(Outcome::Completed);
    }
    Ok(Outcome::Unresolved {
        evidence: live.evidence.clone(),
        reasons,
    })
}

/// orch's pins for `heavy accept`, read from [`PINS_FILE`] beside the installed binary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pins {
    /// The pinned 1.99.0 toolchain's own `bin/rustc`, an absolute path.
    pub fixture_rustc: PathBuf,
    /// The reviewed SHA-256 of that rustc.
    pub fixture_rustc_sha256: String,
    /// The reviewed SHA-256 of the cargo beside it.
    pub fixture_cargo_sha256: String,
}

/// Parses a pins file: exactly [`PIN_KEYS`], each a required string; any other key is refused by
/// name, `fixture_rustc` must be absolute and each digest 64 lowercase hex digits.
pub fn parse_pins(text: &str) -> Result<Pins, String> {
    let table: toml::Table = text.parse().map_err(|e: toml::de::Error| {
        format!(
            "{PINS_FILE} cannot be parsed ({})",
            e.to_string().trim_end()
        )
    })?;
    for key in table.keys() {
        if !PIN_KEYS.contains(&key.as_str()) {
            return Err(format!(
                "{PINS_FILE} has `{key}`, which is not a pin; it takes only {}",
                PIN_KEYS.join(", ")
            ));
        }
    }
    let text_of = |key: &str| match table.get(key) {
        Some(toml::Value::String(value)) => Ok(value.clone()),
        Some(_) => Err(format!("{PINS_FILE} `{key}` is not a string")),
        None => Err(format!(
            "{PINS_FILE} has no `{key}`; every pin is required, and none is measured in its place"
        )),
    };
    let digest = |key: &str| -> Result<String, String> {
        let value = text_of(key)?;
        if valid_sha256(&value) {
            Ok(value)
        } else {
            Err(format!(
                "{PINS_FILE} `{key}` {value:?} is not 64 lowercase hex digits"
            ))
        }
    };
    let fixture_rustc = PathBuf::from(text_of("fixture_rustc")?);
    if !fixture_rustc.is_absolute() {
        return Err(format!(
            "{PINS_FILE} `fixture_rustc` {} is not an absolute path",
            fixture_rustc.display()
        ));
    }
    Ok(Pins {
        fixture_rustc,
        fixture_rustc_sha256: digest("fixture_rustc_sha256")?,
        fixture_cargo_sha256: digest("fixture_cargo_sha256")?,
    })
}

/// The pins in `folder`'s [`PINS_FILE`]; a file that cannot be read is a refusal, never a pin
/// measured in its place.
fn read_pins(folder: &Path) -> Result<Pins, String> {
    let path = folder.join(PINS_FILE);
    // A link could carry pins from outside the pinned folder, and a FIFO could hold the run.
    let text = open_install_file(&path)
        .and_then(|file| read_capped(&file, PINS_CAP, &path))
        .and_then(|bytes| {
            String::from_utf8(bytes).map_err(|_| format!("{} is not UTF-8", path.display()))
        })
        .map_err(|e| {
            format!(
                "the pins file {e}; orch writes it in the pinned folder, and no pin is measured \
                 in its place"
            )
        })?;
    parse_pins(&text)
}

/// Refuses install state another user could change: anything not owned by this process's
/// effective user, or writable by its group or others; and, for a file, a second name, through
/// which it could be changed from outside its folder. Folders have no link-count check.
fn check_install_meta(path: &Path, meta: &fs::Metadata, file: bool) -> Result<(), String> {
    // SAFETY: geteuid(2) takes no argument and always succeeds.
    let euid = unsafe { libc::geteuid() };
    if meta.uid() != euid {
        return Err(format!(
            "{} is owned by uid {}, not this user's {euid}",
            path.display(),
            meta.uid()
        ));
    }
    if meta.mode() & 0o022 != 0 {
        return Err(format!(
            "{} is writable by group or others (mode {:o})",
            path.display(),
            meta.mode() & 0o7777
        ));
    }
    if file && meta.nlink() != 1 {
        return Err(format!(
            "{} has {} links, not one",
            path.display(),
            meta.nlink()
        ));
    }
    Ok(())
}

/// The install folder `dir` is a folder itself, not a link, held as [`check_install_meta`] asks.
fn check_install_dir(dir: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(dir)
        .map_err(|e| format!("the install folder {} cannot be read: {e}", dir.display()))?;
    if !meta.is_dir() {
        return Err(format!(
            "the install folder {} is not a folder",
            dir.display()
        ));
    }
    check_install_meta(dir, &meta, false).map_err(|e| format!("the install folder {e}"))
}

/// The install's file `path`, opened as [`open_regular`] opens it, its handle held as
/// [`check_install_meta`] asks.
fn open_install_file(path: &Path) -> Result<File, String> {
    let (file, meta) = open_regular(path)?;
    check_install_meta(path, &meta, true)?;
    Ok(file)
}

/// The SHA-256 of the installed file `path`, read from the handle its checks ran on.
fn installed_sha256(path: &Path) -> Result<String, String> {
    let file = open_install_file(path)?;
    sha256_of(&file, path)
}

/// The pinned install of `heavy` again, right before it runs: its folder and the install root
/// above it pass [`check_install_dir`], and its bytes give `pinned`.
fn recheck_install(heavy: &Path, pinned: &str) -> Result<(), String> {
    let folder = heavy
        .parent()
        .ok_or_else(|| format!("{} has no install folder", heavy.display()))?;
    let root = folder
        .parent()
        .ok_or_else(|| format!("{} has no install root", folder.display()))?;
    check_install_dir(root)?;
    check_install_dir(folder)?;
    let found = installed_sha256(heavy)?;
    digest_is(heavy, &found, pinned)
}

/// The install folder of `exe`, a canonical path: exactly `<root>/<64 hex digits>/heavy`, and
/// `digest` of its bytes must be that folder's name.
fn pinned_folder(
    exe: &Path,
    root: &Path,
    digest: &dyn Fn(&Path) -> Result<String, String>,
) -> Result<PathBuf, String> {
    let shown = exe.display();
    let folder = exe
        .parent()
        .filter(|_| exe.file_name() == Some(OsStr::new(INSTALLED_NAME)))
        .ok_or_else(|| format!("this heavy {shown} is not named {INSTALLED_NAME}"))?;
    if folder.parent() != Some(root) {
        return Err(format!(
            "this heavy {shown} is not installed in a folder of {}",
            root.display()
        ));
    }
    let name = folder
        .file_name()
        .and_then(OsStr::to_str)
        .filter(|name| valid_sha256(name))
        .ok_or_else(|| {
            format!("this heavy {shown} is not in a folder named by 64 lowercase hex digits")
        })?;
    let found = digest(exe)?;
    if found != name {
        return Err(format!(
            "this heavy {shown} has SHA-256 {found}, not its folder's {name}"
        ));
    }
    Ok(folder.to_path_buf())
}

/// `volume` when its canonical path is itself.
fn canonical_volume(volume: &Path) -> Result<PathBuf, String> {
    let found = volume.canonicalize().map_err(|e| {
        format!(
            "the build volume {} cannot be resolved: {e}",
            volume.display()
        )
    })?;
    if found != volume {
        return Err(format!(
            "the build volume {} resolves to {}, not itself",
            volume.display(),
            found.display()
        ));
    }
    Ok(found)
}

/// What `heavy accept` was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcceptArgs {
    /// `--help` alone.
    Help,
    /// `--reservation <slot folder> --line <holder line>`, in either order.
    Run {
        reservation: OsString,
        line: OsString,
    },
}

/// Parses `heavy accept`'s arguments as the process was given them: `--help` alone, or each of
/// `--reservation` and `--line` once with its value. An argument that is not UTF-8 is refused, and
/// anything else by name.
pub fn parse_accept(args: &[OsString]) -> Result<AcceptArgs, String> {
    let args = args
        .iter()
        .map(|arg| {
            arg.to_str()
                .ok_or_else(|| format!("the argument {arg:?} is not UTF-8"))
        })
        .collect::<Result<Vec<&str>, String>>()?;
    if let [help] = args.as_slice()
        && *help == "--help"
    {
        return Ok(AcceptArgs::Help);
    }
    let mut reservation = None;
    let mut line = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let slot = match arg {
            "--reservation" => &mut reservation,
            "--line" => &mut line,
            other => {
                return Err(format!(
                    "unknown flag {other:?}; accept takes only --reservation <slot folder> \
                     --line <holder line>, or --help"
                ));
            }
        };
        let value = args.next().ok_or_else(|| format!("{arg} needs a value"))?;
        if slot.is_some() {
            return Err(format!("{arg} is given twice"));
        }
        *slot = Some(OsString::from(value));
    }
    Ok(AcceptArgs::Run {
        reservation: reservation.ok_or("--reservation is required")?,
        line: line.ok_or("--line is required")?,
    })
}

/// How `heavy accept` ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcceptEnd {
    /// The run completed; its evidence folder keeps only its records.
    Completed { evidence: PathBuf },
    /// The run is not shown completed; its evidence folder keeps everything.
    Unresolved {
        evidence: PathBuf,
        reasons: Vec<String>,
    },
    /// Refused before anything was made.
    Refused(String),
}

/// Writes `end`'s one final line to `out`, after each reason of an unresolved run on `err`, and
/// gives the exit code.
pub fn report(end: &AcceptEnd, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    // A failed write to a closed terminal cannot be reported anywhere better; the exit code still
    // tells the outcome.
    match end {
        AcceptEnd::Completed { evidence } => {
            let _ = writeln!(
                out,
                "heavy accept: COMPLETED; tell orch {}",
                evidence.display()
            );
            ACCEPT_COMPLETED
        }
        AcceptEnd::Unresolved { evidence, reasons } => {
            for reason in reasons {
                let _ = writeln!(err, "heavy accept: {reason}");
            }
            let _ = err.flush();
            let _ = writeln!(
                out,
                "heavy accept: UNRESOLVED; tell orch {}",
                evidence.display()
            );
            ACCEPT_UNRESOLVED
        }
        AcceptEnd::Refused(why) => {
            let why = why
                .strip_suffix("; nothing was made")
                .or_else(|| why.strip_suffix(", so nothing was made"))
                .unwrap_or(why);
            // A tool's error can span lines; the result stays one line.
            let why = why
                .split(['\n', '\r'])
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let _ = writeln!(out, "heavy accept: REFUSED: {why}; nothing was made");
            ACCEPT_REFUSED
        }
    }
}

/// What `heavy accept` reads of its surroundings, so its checks run on stand-ins.
struct AcceptEnv<'a> {
    /// This process's own executable, canonical.
    exe: Result<PathBuf, String>,
    /// Where pinned installs live.
    install_root: &'a Path,
    /// The build volume.
    volume: &'a Path,
    /// The SHA-256 of a file's bytes.
    digest: &'a dyn Fn(&Path) -> Result<String, String>,
}

/// `heavy accept`'s own checks: its pinned executable, orch's pins and the canonical volume. The
/// run's plan, or a refusal before anything is made.
fn accept_plan(
    env: &AcceptEnv<'_>,
    reservation: OsString,
    line: OsString,
) -> Result<LiveRun, String> {
    let exe = env.exe.clone()?;
    let folder = pinned_folder(&exe, env.install_root, env.digest)?;
    check_install_dir(env.install_root)?;
    check_install_dir(&folder)?;
    let heavy_sha256 = folder
        .file_name()
        .and_then(OsStr::to_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("the install folder {} has no name", folder.display()))?;
    let pins = read_pins(&folder)?;
    let volume = canonical_volume(env.volume)?;
    Ok(LiveRun {
        caller: ACCEPT_CALLER,
        heavy: exe,
        heavy_sha256: Some(heavy_sha256),
        volume,
        reservation: Some(reservation),
        line: Some(line),
        rustc: Some(pins.fixture_rustc.into_os_string()),
        reviewed: Reviewed::Required {
            rustc: pins.fixture_rustc_sha256,
            cargo: pins.fixture_cargo_sha256,
        },
    })
}

/// The end of `run` under `catch_unwind`: the flag it is given turns true once its evidence folder
/// exists, so a panic before that is a refusal and one after is unresolved and names `evidence`.
fn caught(
    evidence: PathBuf,
    run: impl FnOnce(&Cell<bool>) -> Result<Outcome, String>,
) -> AcceptEnd {
    let made = Cell::new(false);
    let ran = std::panic::catch_unwind(AssertUnwindSafe(|| run(&made)));
    match ran {
        // `run` returns no error once its folder exists; if it ever did, the folder still stays.
        Ok(Err(why)) if made.get() => AcceptEnd::Unresolved {
            evidence,
            reasons: vec![why],
        },
        Ok(Err(why)) => AcceptEnd::Refused(why),
        Ok(Ok(Outcome::Completed)) => AcceptEnd::Completed { evidence },
        Ok(Ok(Outcome::Unresolved { evidence, reasons })) => {
            AcceptEnd::Unresolved { evidence, reasons }
        }
        Err(_) if !made.get() => {
            AcceptEnd::Refused("the run panicked before anything was made".into())
        }
        Err(_) => AcceptEnd::Unresolved {
            evidence,
            reasons: vec![
                "the run panicked after its evidence folder was made; it keeps everything".into(),
            ],
        },
    }
}

/// `heavy accept` under `env`: its own checks, then the one run path.
fn accept_with(env: &AcceptEnv<'_>, reservation: OsString, line: OsString) -> AcceptEnd {
    let correlated = line.to_str().map(correlation);
    let plan = match accept_plan(env, reservation, line) {
        Ok(plan) => plan,
        Err(why) => return AcceptEnd::Refused(why),
    };
    // A line that is not UTF-8 is refused by the run before anything is made; the volume stands
    // in only so that no end is left without a folder to name.
    let evidence = correlated.map_or_else(
        || plan.volume.clone(),
        |c| evidence_folder(&plan.volume, &c),
    );
    caught(evidence, |made| run_checked(plan, made))
}

/// `heavy accept`: the pinned `heavy` this process is, orch's pins beside it, the build volume,
/// then the same run as [`run_live`]. The reservation is only ever read, on every path.
pub fn run_accept(reservation: OsString, line: OsString) -> AcceptEnd {
    // First, before any read: only an unwinding build records an outcome on a panic.
    if let Some(why) = PANIC_REFUSAL {
        return AcceptEnd::Refused(why.into());
    }
    let exe = std::env::current_exe()
        .and_then(|exe| exe.canonicalize())
        .map_err(|e| format!("this heavy's own path cannot be read: {e}"));
    let env = AcceptEnv {
        exe,
        install_root: Path::new(INSTALL_ROOT),
        volume: Path::new(BUILD_VOLUME),
        digest: &installed_sha256,
    };
    accept_with(&env, reservation, line)
}

#[cfg(test)]
mod tests {
    //! The library's own checks and records, run on stand-ins in the system's temporary folder:
    //! no built binary, no variable and no real slot. The cases that run the built `heavy` live in
    //! `xtask/tests/heavy_serve_fixture.rs`.

    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    /// A folder of a case's own in the system's temporary folder, made and removed through
    /// [`Scratch`], which refuses every real slot of the build volume. A case that panics keeps it
    /// and names it.
    struct TestDirs {
        guard: Scratch,
        path: PathBuf,
    }

    impl TestDirs {
        fn new() -> Result<Self, String> {
            static MADE: AtomicUsize = AtomicUsize::new(0);
            let guard = Scratch::refusing(real_slots(None, None));
            let temp = std::env::temp_dir()
                .canonicalize()
                .map_err(|e| format!("cannot resolve the temporary folder: {e}"))?;
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.subsec_nanos());
            let path = temp.join(format!(
                "hq-serve-fixture-case-{}-{nanos}-{}",
                std::process::id(),
                MADE.fetch_add(1, Ordering::SeqCst)
            ));
            guard.create_dir(&path)?;
            Ok(Self { guard, path })
        }
    }

    impl Drop for TestDirs {
        fn drop(&mut self) {
            if thread::panicking() {
                let _ = writeln!(
                    std::io::stderr(),
                    "keeping {}: the case failed",
                    self.path.display()
                );
                return;
            }
            if let Err(e) = self.guard.remove_tree(&self.path) {
                let _ = writeln!(
                    std::io::stderr(),
                    "cannot remove {}: {e}",
                    self.path.display()
                );
            }
        }
    }

    /// A stand-in volume in a scratch folder, with a stand-in reservation holding `line`.
    fn stand_in(scratch: &TestDirs, line: &str) -> (PathBuf, Reservation) {
        let volume = scratch.path.join("volume");
        scratch.guard.create_dir(&volume).unwrap();
        let dir = volume.join(LOCK_DIRS[0]);
        scratch.guard.create_dir(&dir).unwrap();
        scratch
            .guard
            .publish(&dir, HOLDER_FILE, line.as_bytes())
            .unwrap();
        (
            volume,
            Reservation {
                dir,
                line: line.strip_suffix('\n').unwrap_or(line).to_string(),
                line_name: LINE_VAR,
            },
        )
    }

    #[test]
    fn the_owned_helper_refuses_every_write_rename_and_remove_at_or_under_the_reservation() {
        let scratch = TestDirs::new().unwrap();
        let (volume, reservation) = stand_in(&scratch, "orch pid=1 token=00000000000000aa\n");
        let res = &reservation.dir;
        let holder = res.join(HOLDER_FILE);
        let before = fs::read(&holder).unwrap();
        scratch.guard.create_dir(&volume.join("beside")).unwrap();
        let link = volume.join("link");
        scratch.guard.symlink(res, &link).unwrap();
        let climbing = volume
            .join("beside")
            .join("..")
            .join(LOCK_DIRS[0])
            .join("x");
        let guarded = Scratch::refusing(vec![res.clone()]);

        let refused = [
            guarded.create_dir(res),
            guarded.create_dir(&res.join("inner")),
            guarded.create_new(&holder).map(drop),
            guarded.create_new(&res.join("new")).map(drop),
            guarded.publish(res, HOLDER_FILE, b"other\n"),
            guarded.publish(res, "new", b"other\n"),
            guarded.symlink(&volume, &res.join("link")),
            guarded.remove_file(&holder),
            guarded.remove_dir(res),
            guarded.remove_tree(res),
            // Through a dot-dot part, a link to it, and a relative path.
            guarded.create_new(&climbing).map(drop),
            guarded.create_new(&link.join("x")).map(drop),
            guarded.remove_file(&link.join(HOLDER_FILE)),
            guarded.create_new(Path::new("relative")).map(drop),
        ];
        for (i, result) in refused.iter().enumerate() {
            assert!(result.is_err(), "case {i} was not refused");
        }
        // A tree that holds the reservation loses what lies beside it and keeps the reservation.
        assert!(guarded.remove_tree(&volume).is_err());
        assert_eq!(fs::read(&holder).unwrap(), before);
        assert_eq!(names_in(res).unwrap(), [HOLDER_FILE]);
        assert!(gone(&volume.join("beside")).unwrap());
        assert!(gone(&link).unwrap(), "a link is removed, never followed");
    }

    #[test]
    fn the_owned_helper_publishes_whole_records_beside_the_reservation_and_never_over_one() {
        let scratch = TestDirs::new().unwrap();
        let (volume, reservation) = stand_in(&scratch, "orch pid=1 token=00000000000000aa\n");
        let guarded = Scratch::refusing(vec![reservation.dir.clone()]);
        let sibling = volume.join(format!("{}x", LOCK_DIRS[0]));
        guarded.create_dir(&sibling).unwrap();
        guarded.publish(&sibling, "record.json", b"{}").unwrap();
        let again = guarded.publish(&sibling, "record.json", b"[]").unwrap_err();
        assert!(again.contains("already exists"), "{again}");
        assert_eq!(fs::read(sibling.join("record.json")).unwrap(), b"{}");
        assert_eq!(names_in(&sibling).unwrap(), ["record.json"]);
        guarded.remove_tree(&sibling).unwrap();
        assert!(gone(&sibling).unwrap());
    }

    #[test]
    fn the_reservation_is_exactly_one_slot_folder_of_the_volume_and_one_line() {
        let volume = Path::new("/Volumes/V");
        let line = || Some(OsString::from("orch pid=1 token=00000000000000aa"));
        let slot = |name: &str| Some(volume.join(name).into_os_string());
        for name in LOCK_DIRS {
            let found = reservation_of(&TEST_CALLER, volume, slot(name), line()).unwrap();
            assert_eq!(found.dir, volume.join(name));
        }
        for dir in [
            None,
            slot("other.lock"),
            Some(volume.join(LOCK_DIRS[0]).join(HOLDER_FILE).into_os_string()),
            Some(Path::new("/Volumes/W").join(LOCK_DIRS[0]).into_os_string()),
            Some(OsString::from(LOCK_DIRS[0])),
        ] {
            assert!(
                reservation_of(&TEST_CALLER, volume, dir.clone(), line()).is_err(),
                "{dir:?}"
            );
        }
        for bad in [None, Some(""), Some("a\nb"), Some("a\n")] {
            let bad = bad.map(OsString::from);
            assert!(
                reservation_of(&TEST_CALLER, volume, slot(LOCK_DIRS[1]), bad.clone()).is_err(),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn the_holder_file_must_read_exactly_the_line() {
        let scratch = TestDirs::new().unwrap();
        let (volume, reservation) = stand_in(&scratch, "orch pid=1 token=00000000000000aa\n");
        check_holder(&reservation).unwrap();
        let other = Reservation {
            line: "orch pid=1 token=00000000000000ab".into(),
            ..reservation.clone()
        };
        assert!(check_holder(&other).is_err());
        let holding = |name: &str, text: &[u8]| {
            let dir = volume.join(name);
            scratch.guard.create_dir(&dir).unwrap();
            if !text.is_empty() {
                scratch.guard.publish(&dir, HOLDER_FILE, text).unwrap();
            }
            Reservation {
                dir,
                line: reservation.line.clone(),
                line_name: LINE_VAR,
            }
        };
        check_holder(&holding("bare", b"orch pid=1 token=00000000000000aa")).unwrap();
        let doubled = holding("doubled", b"orch pid=1 token=00000000000000aa\n\n");
        assert!(check_holder(&doubled).is_err());
        assert!(check_holder(&holding("empty", b"")).is_err());
        let link = volume.join("link");
        scratch.guard.symlink(&reservation.dir, &link).unwrap();
        assert!(
            check_holder(&Reservation {
                dir: link,
                ..reservation.clone()
            })
            .is_err()
        );
        // A holder file that is a link to one with the line is refused before it is read.
        let linked = holding("linked", b"");
        let target = reservation.dir.join(HOLDER_FILE);
        scratch
            .guard
            .symlink(&target, &linked.dir.join(HOLDER_FILE))
            .unwrap();
        let err = check_holder(&linked).unwrap_err();
        assert!(err.contains("the holder file"), "{err}");
    }

    #[test]
    fn a_holder_changed_during_the_run_is_a_reason_and_the_same_holder_is_none() {
        let scratch = TestDirs::new().unwrap();
        let (_volume, reservation) = stand_in(&scratch, "orch pid=1 token=00000000000000aa\n");
        let mut reasons = Vec::new();
        recheck_holder(&reservation, &mut reasons);
        assert!(reasons.is_empty(), "{reasons:?}");
        let other = Reservation {
            line: "orch pid=2 token=00000000000000bb".into(),
            ..reservation
        };
        recheck_holder(&other, &mut reasons);
        assert_eq!(reasons.len(), 1, "{reasons:?}");
        assert!(reasons[0].contains("changed during the run"), "{reasons:?}");
    }

    #[test]
    fn heavys_reap_record_keeps_an_exit_and_a_signal_apart_with_the_raw_status() {
        let exited = heavy_reap(41, Some(&7), ExitStatus::from_raw(3 << 8));
        assert_eq!(exited["record"], "heavy-reap");
        assert_eq!(exited["heavy_pid"], 41);
        assert_eq!(exited["heavy_start_time"], 7);
        assert_eq!(exited["raw_status"], 3 << 8);
        assert_eq!(exited["exit"], 3);
        assert_eq!(exited["signal"], Value::Null);
        // SIGTERM: a raw wait status of a bare signal number is that signal's end.
        let sigterm = 15;
        let killed = heavy_reap(41, None, ExitStatus::from_raw(sigterm));
        assert_eq!(killed["heavy_start_time"], Value::Null);
        assert_eq!(killed["raw_status"], sigterm);
        assert_eq!(killed["exit"], Value::Null);
        assert_eq!(killed["signal"], sigterm);
    }

    #[test]
    fn a_panic_after_the_evidence_folder_is_made_records_the_outcome_unresolved() {
        let scratch = TestDirs::new().unwrap();
        let guard = |name: &str| {
            let evidence = scratch.path.join(name);
            scratch.guard.create_dir(&evidence).unwrap();
            KeepOnPanic {
                scratch: scratch.guard.clone(),
                evidence,
                correlation: "0123456789abcdef".into(),
            }
        };
        let kept = guard("panicked");
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _kept = kept;
            panic!("the case fails on purpose");
        }));
        assert!(panicked.is_err());
        let path = scratch.path.join("panicked").join(OUTCOME);
        let outcome: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(outcome["outcome"], "unresolved");
        assert_eq!(outcome["correlation"], "0123456789abcdef");
        // Control: a guard dropped with no panic records nothing.
        drop(guard("passed"));
        assert!(gone(&scratch.path.join("passed").join(OUTCOME)).unwrap());
    }

    #[test]
    fn the_evidence_folder_is_named_by_the_first_16_hex_digits_of_the_lines_digest() {
        assert_eq!(correlation("abc"), "ba7816bf8f01cfea");
        assert_eq!(correlation("abc").len(), 16);
        assert_ne!(correlation("abc"), correlation("abd"));
    }

    #[test]
    fn child_records_account_for_every_child_only_when_each_start_has_its_clean_reap() {
        let scratch = TestDirs::new().unwrap();
        let dir = &scratch.path;
        let correlation = "0123456789abcdef";
        let mut n = 0;
        let mut publish = |kind: &str, what: &str, pid: i64, extra: Value| {
            n += 1;
            publish_child(&scratch.guard, dir, n, kind, what, pid, extra);
        };
        let whats = [
            r#"/tc/bin/rustc ["--print", "sysroot"]"#.to_string(),
            r#"/tc/bin/rustc ["-vV"]"#.to_string(),
            r#"/tc/bin/cargo ["-V"]"#.to_string(),
            LOCKFILE.to_string(),
            "r1".to_string(),
        ];
        for (i, what) in whats.iter().enumerate() {
            let pid = 100 + i as i64;
            publish("start", what, pid, json!({}));
            publish("reap", what, pid, json!({ "exit": 0, "group_empty": true }));
        }
        let open = check_receipts(dir, correlation, Some("r1"));
        assert!(open.is_empty(), "{open:?}");
        assert!(!check_receipts(dir, "fedcba9876543210", Some("r1")).is_empty());
        assert!(!check_receipts(dir, correlation, Some("r2")).is_empty());
        publish("start", "r1", 200, json!({}));
        let open = check_receipts(dir, correlation, Some("r1"));
        assert!(
            open.iter()
                .any(|why| why.contains("pid 200") && why.contains("no reap")),
            "{open:?}"
        );
        publish(
            "reap",
            "r1",
            200,
            json!({ "exit": 0, "group_empty": false }),
        );
        let open = check_receipts(dir, correlation, Some("r1"));
        assert!(
            open.iter()
                .any(|why| why.contains("pid 200") && why.contains("not empty")),
            "{open:?}"
        );
    }

    /// Publishes the child record number `n` of `kind` for `what` with `pid` in `dir`, as the demo
    /// names and fills it, with `extra` added.
    fn publish_child(
        scratch: &Scratch,
        dir: &Path,
        n: usize,
        kind: &str,
        what: &str,
        pid: i64,
        extra: Value,
    ) {
        let mut body = json!({
            "record": format!("child-{kind}"),
            "correlation": "0123456789abcdef",
            "what": what,
            "pid": pid,
            "pgid": pid,
            "start_time": 1_800_000_000_000_000_u64 + pid as u64,
        });
        if let (Some(body), Some(extra)) = (body.as_object_mut(), extra.as_object()) {
            body.extend(extra.clone());
        }
        let name = format!("child-{n:04}-{kind}.json");
        scratch
            .publish(dir, &name, &serde_json::to_vec(&body).unwrap())
            .unwrap();
    }

    /// A new folder `name` in `scratch` with a start and a reap of every child the demo runs: each
    /// reap an exit 0 with its group empty, but the build `r1`'s, which is `build_reap`. Gives the
    /// folder and the next record number.
    fn every_child(scratch: &TestDirs, name: &str, build_reap: Value) -> (PathBuf, usize) {
        let dir = scratch.path.join(name);
        scratch.guard.create_dir(&dir).unwrap();
        let whats = [
            r#"/tc/bin/rustc ["--print", "sysroot"]"#,
            r#"/tc/bin/rustc ["-vV"]"#,
            r#"/tc/bin/cargo ["-V"]"#,
            LOCKFILE,
            "r1",
        ];
        let mut n = 0;
        for (i, what) in whats.iter().enumerate() {
            let pid = 100 + i as i64;
            let reap = if *what == "r1" {
                build_reap.clone()
            } else {
                json!({ "exit": 0, "group_empty": true })
            };
            n += 1;
            publish_child(&scratch.guard, &dir, n, "start", what, pid, json!({}));
            n += 1;
            publish_child(&scratch.guard, &dir, n, "reap", what, pid, reap);
        }
        (dir, n + 1)
    }

    #[test]
    fn a_reap_with_a_non_zero_exit_a_null_group_or_no_start_leaves_the_children_unresolved() {
        let scratch = TestDirs::new().unwrap();
        let correlation = "0123456789abcdef";
        let clean = json!({ "exit": 0, "group_empty": true });
        // Control: every child with its clean reap is accounted for.
        let (dir, _) = every_child(&scratch, "control", clean.clone());
        let open = check_receipts(&dir, correlation, Some("r1"));
        assert!(open.is_empty(), "{open:?}");

        let (dir, _) = every_child(
            &scratch,
            "non-zero",
            json!({ "exit": 101, "group_empty": true }),
        );
        let open = check_receipts(&dir, correlation, Some("r1"));
        assert!(
            open.iter()
                .any(|why| why.contains("r1 pid 104") && why.contains("exit 101")),
            "{open:?}"
        );

        let (dir, _) = every_child(
            &scratch,
            "null-group",
            json!({ "exit": 0, "group_empty": null }),
        );
        let open = check_receipts(&dir, correlation, Some("r1"));
        assert!(
            open.iter()
                .any(|why| why.contains("r1 pid 104") && why.contains("gives null")),
            "{open:?}"
        );

        let (dir, n) = every_child(&scratch, "no-start", clean.clone());
        publish_child(&scratch.guard, &dir, n, "reap", "r1", 300, clean);
        let open = check_receipts(&dir, correlation, Some("r1"));
        assert!(
            open.iter()
                .any(|why| why.contains("pid 300") && why.contains("no start")),
            "{open:?}"
        );
    }

    #[test]
    fn accept_takes_exactly_a_reservation_and_a_line_and_refuses_an_unknown_flag_by_name() {
        let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        let run = AcceptArgs::Run {
            reservation: OsString::from("/Volumes/V/fable-heavy-1.lock"),
            line: OsString::from("orch pid=1"),
        };
        let given = args(&[
            "--reservation",
            "/Volumes/V/fable-heavy-1.lock",
            "--line",
            "orch pid=1",
        ]);
        assert_eq!(parse_accept(&given).unwrap(), run);
        let swapped = args(&[
            "--line",
            "orch pid=1",
            "--reservation",
            "/Volumes/V/fable-heavy-1.lock",
        ]);
        assert_eq!(parse_accept(&swapped).unwrap(), run);
        assert_eq!(parse_accept(&args(&["--help"])).unwrap(), AcceptArgs::Help);

        let unknown = parse_accept(&args(&[
            "--reservation",
            "/r",
            "--line",
            "l",
            "--hash",
            "x",
        ]));
        let unknown = unknown.unwrap_err();
        assert!(unknown.contains("unknown flag \"--hash\""), "{unknown}");
        let help_and_more = parse_accept(&args(&["--help", "--line", "l"])).unwrap_err();
        assert!(help_and_more.contains("\"--help\""), "{help_and_more}");
        for (bad, why) in [
            (args(&[]), "--reservation is required"),
            (args(&["--reservation", "/r"]), "--line is required"),
            (args(&["--line", "l"]), "--reservation is required"),
            (args(&["--reservation"]), "--reservation needs a value"),
            (
                args(&["--line", "a", "--line", "b", "--reservation", "/r"]),
                "--line is given twice",
            ),
        ] {
            let err = parse_accept(&bad).unwrap_err();
            assert!(err.contains(why), "{bad:?}: {err}");
        }
        // An argument that is not UTF-8 is refused, never a panic, as a flag or as a value.
        let not_utf8 = || std::os::unix::ffi::OsStringExt::from_vec(vec![b'/', 0xff]);
        for bad in [
            vec![
                OsString::from("--reservation"),
                not_utf8(),
                OsString::from("--line"),
                OsString::from("l"),
            ],
            vec![not_utf8()],
        ] {
            let err = parse_accept(&bad).unwrap_err();
            assert!(err.contains("is not UTF-8"), "{bad:?}: {err}");
        }
    }

    /// A pins file with every key, `rustc` as the rustc path.
    fn pins_text(rustc: &str) -> String {
        format!(
            "fixture_rustc = \"{rustc}\"\nfixture_rustc_sha256 = \"{}\"\nfixture_cargo_sha256 = \"{}\"\n",
            "a".repeat(64),
            "b".repeat(64)
        )
    }

    #[test]
    fn the_pins_file_takes_exactly_its_three_keys_each_required_and_well_formed() {
        let pins = parse_pins(&pins_text("/opt/tc/bin/rustc")).unwrap();
        assert_eq!(
            pins,
            Pins {
                fixture_rustc: PathBuf::from("/opt/tc/bin/rustc"),
                fixture_rustc_sha256: "a".repeat(64),
                fixture_cargo_sha256: "b".repeat(64),
            }
        );
        let full = pins_text("/opt/tc/bin/rustc");
        for key in PIN_KEYS {
            let missing: String = full
                .lines()
                .filter(|l| !l.starts_with(&format!("{key} ")))
                .map(|l| format!("{l}\n"))
                .collect();
            let err = parse_pins(&missing).unwrap_err();
            assert!(err.contains(&format!("has no `{key}`")), "{err}");
        }
        let extra = format!("{full}fixture_cargo = \"/opt/tc/bin/cargo\"\n");
        let err = parse_pins(&extra).unwrap_err();
        assert!(err.contains("`fixture_cargo`"), "{err}");
        let upper = full.replace(&"a".repeat(64), &"A".repeat(64));
        let err = parse_pins(&upper).unwrap_err();
        assert!(err.contains("`fixture_rustc_sha256`"), "{err}");
        let short = full.replace(&"b".repeat(64), &"b".repeat(63));
        let err = parse_pins(&short).unwrap_err();
        assert!(err.contains("`fixture_cargo_sha256`"), "{err}");
        let err = parse_pins(&pins_text("tc/bin/rustc")).unwrap_err();
        assert!(err.contains("not an absolute path"), "{err}");
        let err = parse_pins(&full.replace(&format!("\"{}\"", "b".repeat(64)), "7")).unwrap_err();
        assert!(err.contains("is not a string"), "{err}");
    }

    #[test]
    fn the_executable_must_be_heavy_in_a_folder_of_the_install_root_named_by_its_digest() {
        let root = Path::new(INSTALL_ROOT);
        let hex = "c".repeat(64);
        let exe = root.join(&hex).join("heavy");
        let same = |_: &Path| -> Result<String, String> { Ok("c".repeat(64)) };
        // Control: the pinned install gives its folder.
        assert_eq!(pinned_folder(&exe, root, &same).unwrap(), root.join(&hex));

        let elsewhere = Path::new("/Volumes/HyllaBuild/other")
            .join(&hex)
            .join("heavy");
        let err = pinned_folder(&elsewhere, root, &same).unwrap_err();
        assert!(err.contains("is not installed in a folder of"), "{err}");
        let deeper = root.join("x").join(&hex).join("heavy");
        assert!(pinned_folder(&deeper, root, &same).is_err());

        let other = |_: &Path| -> Result<String, String> { Ok("d".repeat(64)) };
        let err = pinned_folder(&exe, root, &other).unwrap_err();
        assert!(
            err.contains(&format!("has SHA-256 {}", "d".repeat(64))),
            "{err}"
        );

        let renamed = root.join(&hex).join("heavy-old");
        assert!(pinned_folder(&renamed, root, &same).is_err());
        let unnamed = root.join("latest").join("heavy");
        assert!(pinned_folder(&unnamed, root, &same).is_err());
        let unread = |_: &Path| -> Result<String, String> { Err("cannot read".to_string()) };
        assert!(pinned_folder(&exe, root, &unread).is_err());
    }

    /// A stand-in install in `scratch`: `<root>/<digest>/heavy` with stand-in bytes, and the
    /// pins file `pins` beside it when given. Gives the root and the binary.
    fn stand_in_install(scratch: &TestDirs, pins: Option<&str>) -> (PathBuf, PathBuf) {
        let root = scratch.path.join("hq-operator");
        scratch.guard.create_dir(&root).unwrap();
        // Set, not left to the umask, so the install's own checks pass under any umask.
        scratch.guard.set_mode(&root, 0o755).unwrap();
        let bytes = b"a stand-in heavy";
        let hex: String = Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let folder = root.join(hex);
        scratch.guard.create_dir(&folder).unwrap();
        scratch.guard.set_mode(&folder, 0o755).unwrap();
        scratch.guard.publish(&folder, "heavy", bytes).unwrap();
        if let Some(pins) = pins {
            scratch
                .guard
                .publish(&folder, PINS_FILE, pins.as_bytes())
                .unwrap();
        }
        (root, folder.join("heavy"))
    }

    #[test]
    fn a_missing_pin_is_a_refusal_and_never_a_digest_measured_in_its_place() {
        let scratch = TestDirs::new().unwrap();
        let check = |pins: Option<&str>, why: &str| {
            let case = TestDirs::new().unwrap();
            let (root, exe) = stand_in_install(&case, pins);
            let env = AcceptEnv {
                exe: Ok(exe.clone()),
                install_root: &root,
                volume: &scratch.path,
                digest: &installed_sha256,
            };
            let end = accept_with(&env, OsString::from("/r"), OsString::from("orch pid=1"));
            let AcceptEnd::Refused(err) = end else {
                panic!("{end:?}");
            };
            assert!(err.contains(why), "{err}");
            // Nothing was made beside the install.
            let mut names = vec!["heavy".to_string()];
            names.extend(pins.map(|_| PINS_FILE.to_string()));
            names.sort();
            assert_eq!(names_in(exe.parent().unwrap()).unwrap(), names);
        };
        check(None, "the pins file");
        let full = pins_text("/opt/tc/bin/rustc");
        let no_cargo: String = full
            .lines()
            .filter(|l| !l.starts_with("fixture_cargo_sha256"))
            .map(|l| format!("{l}\n"))
            .collect();
        check(Some(&no_cargo), "none is measured in its place");

        // The required path never computes its own expected value: a pinned rustc digest is
        // given back with no binary read, and a cargo whose bytes differ from its pin is refused.
        let binary = scratch.path.join("tool");
        scratch
            .guard
            .publish(&scratch.path, "tool", b"tool")
            .unwrap();
        let required = Reviewed::Required {
            rustc: "a".repeat(64),
            cargo: "b".repeat(64),
        };
        assert_eq!(
            required.rustc(&scratch.path.join("absent")).unwrap(),
            "a".repeat(64)
        );
        let err = required.cargo(&binary).unwrap_err();
        assert!(err.contains("does not match its reviewed digest"), "{err}");
        // Control: the test target's path measures a digest it was not given.
        let measured = Reviewed::GivenOrMeasured {
            rustc: None,
            cargo: None,
        };
        assert_eq!(
            measured.cargo(&binary).unwrap(),
            sha256_file(&binary).unwrap()
        );
    }

    #[test]
    fn the_volume_must_be_its_own_canonical_path() {
        let scratch = TestDirs::new().unwrap();
        assert_eq!(canonical_volume(&scratch.path).unwrap(), scratch.path);
        let link = scratch.path.join("link");
        scratch.guard.symlink(&scratch.path, &link).unwrap();
        let err = canonical_volume(&link).unwrap_err();
        assert!(err.contains("not itself"), "{err}");
        assert!(canonical_volume(&scratch.path.join("absent")).is_err());

        let (root, exe) = stand_in_install(&scratch, Some(&pins_text("/opt/tc/bin/rustc")));
        let env = AcceptEnv {
            exe: Ok(exe.clone()),
            install_root: &root,
            volume: &link,
            digest: &installed_sha256,
        };
        let end = accept_with(&env, OsString::from("/r"), OsString::from("orch pid=1"));
        assert!(
            matches!(&end, AcceptEnd::Refused(why) if why.contains("not itself")),
            "{end:?}"
        );

        // Control: on its own canonical volume the stand-in install gives the plan, with orch's
        // pins required, never measured, and the install's digest pinned for the spawn.
        let env = AcceptEnv {
            volume: &scratch.path,
            ..env
        };
        let plan = accept_plan(&env, OsString::from("/r"), OsString::from("orch pid=1")).unwrap();
        let hex = exe
            .parent()
            .and_then(Path::file_name)
            .and_then(OsStr::to_str)
            .unwrap()
            .to_string();
        assert_eq!(
            plan.reviewed,
            Reviewed::Required {
                rustc: "a".repeat(64),
                cargo: "b".repeat(64),
            }
        );
        assert_eq!(plan.heavy_sha256.as_deref(), Some(hex.as_str()));
        assert_eq!(
            plan,
            LiveRun {
                caller: ACCEPT_CALLER,
                heavy: exe,
                heavy_sha256: Some(hex),
                volume: scratch.path.clone(),
                reservation: Some(OsString::from("/r")),
                line: Some(OsString::from("orch pid=1")),
                rustc: Some(OsString::from("/opt/tc/bin/rustc")),
                reviewed: Reviewed::Required {
                    rustc: "a".repeat(64),
                    cargo: "b".repeat(64),
                },
            }
        );
    }

    #[test]
    fn a_pins_file_that_is_a_link_is_refused_before_it_is_read() {
        let scratch = TestDirs::new().unwrap();
        let (root, exe) = stand_in_install(&scratch, None);
        let pins = pins_text("/opt/tc/bin/rustc");
        scratch
            .guard
            .publish(&scratch.path, "elsewhere.toml", pins.as_bytes())
            .unwrap();
        let elsewhere = scratch.path.join("elsewhere.toml");
        let folder = exe.parent().unwrap();
        scratch
            .guard
            .symlink(&elsewhere, &folder.join(PINS_FILE))
            .unwrap();
        let env = AcceptEnv {
            exe: Ok(exe),
            install_root: &root,
            volume: &scratch.path,
            digest: &installed_sha256,
        };
        let err =
            accept_plan(&env, OsString::from("/r"), OsString::from("orch pid=1")).unwrap_err();
        assert!(err.contains("the pins file"), "{err}");
    }

    #[test]
    fn install_state_another_user_could_change_is_refused() {
        let pins = pins_text("/opt/tc/bin/rustc");
        let plan = |case: &TestDirs, root: &Path, exe: &Path| {
            let env = AcceptEnv {
                exe: Ok(exe.to_path_buf()),
                install_root: root,
                volume: &case.path,
                digest: &installed_sha256,
            };
            accept_plan(&env, OsString::from("/r"), OsString::from("orch pid=1"))
        };
        // Control: the install as made gives the plan.
        let case = TestDirs::new().unwrap();
        let (root, exe) = stand_in_install(&case, Some(&pins));
        plan(&case, &root, &exe).unwrap();

        let refused = |change: &dyn Fn(&TestDirs, &Path), why: &str| {
            let case = TestDirs::new().unwrap();
            let (root, exe) = stand_in_install(&case, Some(&pins));
            change(&case, &exe);
            let err = plan(&case, &root, &exe).unwrap_err();
            assert!(err.contains(why), "{err}");
        };
        let writable = "writable by group or others";
        refused(
            &|case, exe| {
                let root = exe.parent().and_then(Path::parent).unwrap();
                case.guard.set_mode(root, 0o757).unwrap();
            },
            writable,
        );
        refused(
            &|case, exe| case.guard.set_mode(exe.parent().unwrap(), 0o775).unwrap(),
            writable,
        );
        refused(
            &|case, exe| {
                let pins = exe.with_file_name(PINS_FILE);
                case.guard.set_mode(&pins, 0o664).unwrap();
            },
            writable,
        );
        refused(
            &|case, exe| case.guard.set_mode(exe, 0o620).unwrap(),
            writable,
        );
        refused(
            &|case, exe| {
                case.guard
                    .hard_link(exe, &case.path.join("heavy-again"))
                    .unwrap();
            },
            "links, not one",
        );
        refused(
            &|case, exe| {
                let pins = exe.with_file_name(PINS_FILE);
                case.guard
                    .hard_link(&pins, &case.path.join("pins-again"))
                    .unwrap();
            },
            "links, not one",
        );
    }

    #[test]
    fn a_holder_file_that_is_a_fifo_is_refused_without_waiting() {
        let scratch = TestDirs::new().unwrap();
        let volume = scratch.path.join("volume");
        scratch.guard.create_dir(&volume).unwrap();
        let dir = volume.join(LOCK_DIRS[0]);
        scratch.guard.create_dir(&dir).unwrap();
        let fifo = dir.join(HOLDER_FILE);
        scratch.guard.mkfifo(&fifo).unwrap();
        let reservation = Reservation {
            dir,
            line: "orch pid=1 token=00000000000000aa".into(),
            line_name: LINE_VAR,
        };
        // On a thread with a limit, so a check that waits on the FIFO fails the case, not hangs it.
        // A check that opens the FIFO without waiting also gives "is not a regular file" after the
        // open, so this case proves no wait, not that the FIFO is never opened.
        let (sent, got) = std::sync::mpsc::channel();
        let checker = thread::spawn(move || {
            let _ = sent.send(check_holder(&reservation));
        });
        let result = match got.recv_timeout(Duration::from_secs(5)) {
            Ok(result) => result,
            Err(_) => {
                // A writer held open for a moment frees a reader waiting in open, and closing it
                // ends a reader waiting in read. The join waits only when the thread has answered,
                // so a check stuck anywhere else still fails the case; its process exit ends it.
                const WAITED: &str = "the check waited on the FIFO holder file for 5 seconds";
                let Ok(writer) = OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(&fifo)
                else {
                    panic!("{WAITED}");
                };
                thread::sleep(Duration::from_millis(200));
                drop(writer);
                if got.recv_timeout(Duration::from_secs(5)).is_ok() {
                    let _ = checker.join();
                }
                panic!("{WAITED}");
            }
        };
        checker.join().unwrap();
        let err = result.unwrap_err();
        assert!(err.contains("is not a regular file"), "{err}");
    }

    #[test]
    fn the_layout_gives_cargo_beside_the_pinned_rustc_and_refuses_any_other_shape() {
        let scratch = TestDirs::new().unwrap();
        let bin = scratch.path.join("tc").join("bin");
        scratch.guard.create_dir(&scratch.path.join("tc")).unwrap();
        scratch.guard.create_dir(&bin).unwrap();
        scratch.guard.publish(&bin, "rustc", b"rustc").unwrap();
        let rustc = bin.join("rustc");
        let digest = sha256_file(&rustc).unwrap();
        assert_eq!(layout_cargo(&rustc, &digest).unwrap(), bin.join("cargo"));
        let err = layout_cargo(&rustc, &"0".repeat(64)).unwrap_err();
        assert!(err.contains("does not match its reviewed digest"), "{err}");
        scratch
            .guard
            .publish(&scratch.path, "rustc", b"rustc")
            .unwrap();
        let err = layout_cargo(&scratch.path.join("rustc"), &digest).unwrap_err();
        assert!(err.contains("is not <toolchain>/bin/rustc"), "{err}");
        scratch.guard.publish(&bin, "rustc-1", b"rustc").unwrap();
        assert!(layout_cargo(&bin.join("rustc-1"), &digest).is_err());
    }

    #[test]
    fn a_panic_before_the_evidence_folder_is_refused_and_one_after_it_is_unresolved() {
        // This covers how `caught` reads the flag. Where `run_checked` raises it, right after the
        // evidence folder is made, no case here checks.
        let evidence = PathBuf::from("/Volumes/V/hq-serve-fixture-0123456789abcdef");
        let before = caught(evidence.clone(), |_| panic!("the case panics on purpose"));
        assert!(
            matches!(&before, AcceptEnd::Refused(why) if why.contains("before anything was made")),
            "{before:?}"
        );
        let after = caught(evidence.clone(), |made| {
            made.set(true);
            panic!("the case panics on purpose")
        });
        assert!(
            matches!(&after, AcceptEnd::Unresolved { evidence: e, reasons }
                if *e == evidence && reasons[0].contains("after its evidence folder was made")),
            "{after:?}"
        );
        // An error after the folder exists keeps it, so it is never a refusal.
        let late = caught(evidence.clone(), |made| {
            made.set(true);
            Err("a late error".into())
        });
        assert_eq!(
            late,
            AcceptEnd::Unresolved {
                evidence: evidence.clone(),
                reasons: vec!["a late error".into()],
            }
        );
        // Control: a run that ends gives its own end.
        assert_eq!(
            caught(evidence.clone(), |_| Ok(Outcome::Completed)),
            AcceptEnd::Completed { evidence }
        );
    }

    #[test]
    fn accept_prints_one_final_line_for_each_end_with_its_exit_code() {
        let shown = |end: &AcceptEnd| {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = report(end, &mut out, &mut err);
            (
                code,
                String::from_utf8(out).unwrap(),
                String::from_utf8(err).unwrap(),
            )
        };
        let evidence = PathBuf::from("/Volumes/HyllaBuild/hq-serve-fixture-0123456789abcdef");
        let (code, out, err) = shown(&AcceptEnd::Completed {
            evidence: evidence.clone(),
        });
        assert_eq!(code, 0);
        assert_eq!(
            out,
            "heavy accept: COMPLETED; tell orch /Volumes/HyllaBuild/hq-serve-fixture-0123456789abcdef\n"
        );
        assert_eq!(err, "");

        let (code, out, err) = shown(&AcceptEnd::Unresolved {
            evidence,
            reasons: vec!["first".into(), "second".into()],
        });
        assert_eq!(code, 1);
        assert_eq!(
            out,
            "heavy accept: UNRESOLVED; tell orch /Volumes/HyllaBuild/hq-serve-fixture-0123456789abcdef\n"
        );
        assert_eq!(err, "heavy accept: first\nheavy accept: second\n");

        for why in ["the gate runs", "the gate runs; nothing was made"] {
            let (code, out, err) = shown(&AcceptEnd::Refused(why.into()));
            assert_eq!(code, 64);
            assert_eq!(
                out,
                "heavy accept: REFUSED: the gate runs; nothing was made\n"
            );
            assert_eq!(err, "");
        }
        let (code, out, _) = shown(&AcceptEnd::Refused(
            "a parse error\n  |\n1 | x\n^\r\n; nothing was made".into(),
        ));
        assert_eq!(code, 64);
        assert_eq!(
            out,
            "heavy accept: REFUSED: a parse error | 1 | x ^; nothing was made\n"
        );
    }

    #[test]
    fn the_intent_record_names_its_caller_and_the_callers_pid_and_start_time() {
        let reservation = Reservation {
            dir: PathBuf::from("/Volumes/V/fable-heavy-1.lock"),
            line: "orch pid=1".into(),
            line_name: "--line",
        };
        for (caller, name) in [(ACCEPT_CALLER, "heavy accept"), (TEST_CALLER, "test")] {
            let intent = intent_record(
                &caller,
                &reservation,
                41,
                Some(&7),
                Path::new("/e/serve-fixture.toml"),
                Path::new("/e/state-root"),
            );
            assert_eq!(intent["record"], "intent");
            assert_eq!(intent["caller"], name);
            assert_eq!(intent["caller_pid"], 41);
            assert_eq!(intent["caller_start_time"], 7);
            assert_eq!(intent["reservation"], "/Volumes/V/fable-heavy-1.lock");
            assert_eq!(intent["line"], "orch pid=1");
            assert_eq!(intent["config"], "/e/serve-fixture.toml");
            assert_eq!(intent["state_root"], "/e/state-root");
            assert_eq!(intent.get("test_pid"), None);
            assert_eq!(intent.get("test_start_time"), None);
        }
    }
}
