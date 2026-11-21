//! **Fixture proof only.** The live acceptance of `heavy serve-fixture` as an operator runs it:
//! the built `heavy` binary with a config of its own, a private service with no socket, one
//! in-memory requester and the fixture runner's fixed offline job, under the real admission
//! checks. It lives in the library so its checks and records have one home that the
//! `heavy_serve_fixture` test target calls; it takes plain values and reads no variable. The cases
//! that check those checks and records alone are unit tests at the end of this file; the cases
//! that run the built `heavy` stay in that target.
//!
//! # The outer reservation
//!
//! Orch takes one real builder slot by hand before the live run and names it: the reservation is
//! that slot's folder, exactly `<volume>/<one of heavy_run::LOCK_DIRS>`, and the line is the one
//! its holder file carries. [`run_live`] refuses any other path, either value missing, and a
//! holder file that does not read exactly that line (with at most one trailing newline), before it
//! makes anything, and reads the holder again right before the first thing is made. It only reads
//! the reservation: every write, link and remove here goes through [`Owned`], which refuses any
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
//! - `intent.json`, before the launch: the reservation, the line, the calling test's pid and start
//!   time, the config path and the planned state root;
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
//! proxy. The reviewed digests are the ones given when set, else the run computes them from the
//! binaries it chose, and is then its own reviewer.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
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
/// The outcome record's name; public so the tests can find the record a run published.
pub const OUTCOME: &str = "outcome.json";
/// The longest the live run waits on one serve-fixture run; past it, it keeps everything and
/// records the run unresolved.
/// Above the demo's own worst case within its limits (three probes, the lock file's cargo, the
/// run's wait, the owners' and the stop's joins and the connections' joins, about 680 s), so a
/// slow run the demo still bounds is never cut short.
pub const RUN_LIMIT: Duration = Duration::from_secs(900);
/// A folder that exists, is empty and takes no write, for the tool homes of the sysroot probe.
const EMPTY_HOME: &str = "/var/empty";
/// The fixture build's own line.
const COMPILING: &str = "Compiling hq-fixture v0.1.0";
/// The toolchain probes the demo runs, by the end of the name each record gives.
const PROBES: [&str; 3] = [r#" ["--print", "sysroot"]"#, r#" ["-vV"]"#, r#" ["-V"]"#];
/// The lock file's cargo, by the name its records give; public so the tests can build records
/// that name it.
pub const LOCKFILE: &str = "cargo generate-lockfile";

/// The one way the acceptance writes, links or removes anything. It refuses a path that is not
/// absolute and plain (a `.` or `..` part), and any path at or under one of its refused roots, as
/// written or as its existing parent folder resolves, so nothing it does can reach the outer
/// reservation or a real slot.
#[derive(Clone)]
pub struct Owned {
    refused: Vec<PathBuf>,
}

impl Owned {
    /// A helper that refuses every path at or under one of `refused`.
    pub fn refusing(refused: Vec<PathBuf>) -> Self {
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
                        "{} lies at or under the reservation {}, which this test never changes",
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
    pub fn create_dir(&self, dir: &Path) -> Result<(), String> {
        self.check(dir)?;
        fs::create_dir(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
        let parent = dir
            .parent()
            .ok_or_else(|| format!("{} has no parent folder", dir.display()))?;
        File::open(parent)
            .and_then(|p| p.sync_all())
            .map_err(|e| format!("cannot sync {}: {e}", parent.display()))
    }

    /// Makes the new file `path`, owner-only; one already there is an error.
    pub fn create_new(&self, path: &Path) -> Result<File, String> {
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
    pub fn publish(&self, dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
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
    pub fn symlink(&self, target: &Path, link: &Path) -> Result<(), String> {
        self.check(link)?;
        std::os::unix::fs::symlink(target, link)
            .map_err(|e| format!("cannot link {}: {e}", link.display()))
    }

    /// Removes the file or link `path`.
    pub fn remove_file(&self, path: &Path) -> Result<(), String> {
        self.check(path)?;
        fs::remove_file(path).map_err(|e| format!("cannot remove {}: {e}", path.display()))
    }

    /// Removes the empty folder `dir`.
    pub fn remove_dir(&self, dir: &Path) -> Result<(), String> {
        self.check(dir)?;
        fs::remove_dir(dir).map_err(|e| format!("cannot remove {}: {e}", dir.display()))
    }

    /// Removes `path` and everything under it, each entry checked on its own and no link
    /// followed; an entry refused stays, and so does every folder above it.
    pub fn remove_tree(&self, path: &Path) -> Result<(), String> {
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
pub fn real_slots(named_volume: Option<&Path>, reservation: Option<&Path>) -> Vec<PathBuf> {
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
    owned: &Owned,
    evidence: &Path,
    correlation: &str,
    name: &str,
    mut body: Value,
) -> Result<(), String> {
    body["correlation"] = json!(correlation);
    let bytes =
        serde_json::to_vec_pretty(&body).map_err(|e| format!("cannot encode {name}: {e}"))?;
    owned.publish(evidence, name, &bytes)
}

/// When the live run panics: records the outcome `unresolved`, unless one is already
/// published, and names the evidence folder. Nothing here removes anything.
pub struct KeepOnPanic {
    /// The helper the outcome record is published through.
    pub owned: Owned,
    /// The evidence folder the outcome record goes in.
    pub evidence: PathBuf,
    /// The run's correlation, carried by the outcome record.
    pub correlation: String,
}

impl Drop for KeepOnPanic {
    fn drop(&mut self) {
        if !thread::panicking() {
            return;
        }
        let outcome = json!({
            "record": "outcome",
            "outcome": "unresolved",
            "reasons": ["the case panicked"],
        });
        let published = publish_record(
            &self.owned,
            &self.evidence,
            &self.correlation,
            OUTCOME,
            outcome,
        );
        if let Err(e) = published
            && !e.ends_with("already exists")
        {
            eprintln!("the outcome record after the panic: {e}");
        }
        eprintln!(
            "keeping {} on disk: the case panicked, so its run is unresolved; the reservation \
             stays held for orch",
            self.evidence.display()
        );
    }
}

/// The outer reservation orch took by hand: its folder and the line its holder file carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reservation {
    /// The slot folder.
    pub dir: PathBuf,
    /// The line its holder file carries.
    pub line: String,
}

/// The reservation `dir` and `line` name, as the variables give them: `dir` exactly
/// `<volume>/<one of LOCK_DIRS>`, and `line` one non-empty line.
pub fn reservation_of(
    volume: &Path,
    dir: Option<OsString>,
    line: Option<OsString>,
) -> Result<Reservation, String> {
    let dir = PathBuf::from(dir.ok_or_else(|| {
        format!(
            "{RESERVATION_VAR} is not set: name the slot folder orch took by hand, exactly \
             {}/<one of {LOCK_DIRS:?}>; this case never runs without it",
            volume.display()
        )
    })?);
    if !LOCK_DIRS.iter().any(|name| dir == volume.join(name)) {
        return Err(format!(
            "{RESERVATION_VAR} {} is not exactly {}/<one of {LOCK_DIRS:?}>",
            dir.display(),
            volume.display()
        ));
    }
    let line = line
        .ok_or_else(|| {
            format!(
                "{LINE_VAR} is not set: name the line the reservation's holder file carries; \
                 this case never runs without it"
            )
        })?
        .into_string()
        .map_err(|_| format!("{LINE_VAR} is not UTF-8"))?;
    if line.is_empty() || line.contains(['\n', '\r', '\0']) {
        return Err(format!("{LINE_VAR} is not one non-empty line"));
    }
    Ok(Reservation { dir, line })
}

/// The reservation is a folder, not a link, whose holder file reads exactly its line, with at most
/// one trailing newline. It only reads.
pub fn check_holder(reservation: &Reservation) -> Result<(), String> {
    let dir = &reservation.dir;
    let meta = fs::symlink_metadata(dir)
        .map_err(|e| format!("the reservation {} cannot be read: {e}", dir.display()))?;
    if !meta.is_dir() {
        return Err(format!("the reservation {} is not a folder", dir.display()));
    }
    let holder = dir.join(HOLDER_FILE);
    let text = fs::read_to_string(&holder)
        .map_err(|e| format!("the holder file {} cannot be read: {e}", holder.display()))?;
    let found = text.strip_suffix('\n').unwrap_or(&text);
    if found != reservation.line {
        return Err(format!(
            "the holder file {} reads {found:?}, not {LINE_VAR}",
            holder.display()
        ));
    }
    Ok(())
}

/// Adds a reason when the reservation is no longer the one the run started under: a run under
/// another holder proves nothing, so its outcome is unresolved.
pub fn recheck_holder(reservation: &Reservation, reasons: &mut Vec<String>) {
    if let Err(e) = check_holder(reservation) {
        reasons.push(format!("the reservation changed during the run: {e}"));
    }
}

/// heavy's reap record: its pid and start time, and its end as the wait gave it, raw.
pub fn heavy_reap(pid: u32, start: Option<&u64>, status: ExitStatus) -> Value {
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
pub fn correlation(line: &str) -> String {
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

/// The pinned rustc `rustc` names, as [`RUSTC_VAR`] gives it, made canonical, in no Cargo home
/// and in no part of a rustup home but one installed toolchain.
fn pinned_rustc(rustc: Option<OsString>) -> Result<PathBuf, String> {
    let rustc = PathBuf::from(rustc.ok_or_else(|| {
        format!(
            "{RUSTC_VAR} is not set: name the exact installed 1.99.0 toolchain's bin/rustc \
             (no rustup proxy); this case is required and never passes without it"
        )
    })?);
    let rustc = rustc
        .canonicalize()
        .map_err(|e| format!("{RUSTC_VAR} {} cannot be resolved: {e}", rustc.display()))?;
    if let Some(home) = personal_tool_state_in(&rustc) {
        return Err(format!(
            "{RUSTC_VAR} {} lies in a {home} folder outside one installed toolchain",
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

/// The reviewed digest `given` from the variable `var` when set, else the digest of `binary`
/// as it is now.
fn reviewed_digest(var: &str, given: Option<String>, binary: &Path) -> Result<String, String> {
    match given {
        Some(digest) if valid_sha256(&digest) => Ok(digest),
        Some(_) => Err(format!("{var} is not 64 lowercase hex digits")),
        None => sha256_file(binary),
    }
}

/// A path as a TOML basic string; the paths here need no escape.
pub fn quoted(path: &Path) -> Result<String, String> {
    let text = path
        .to_str()
        .ok_or_else(|| format!("{} is not UTF-8", path.display()))?;
    if text.contains(['"', '\\']) {
        return Err(format!("{text} needs TOML escapes"));
    }
    Ok(format!("\"{text}\""))
}

/// Where one serve-fixture config puts things.
pub struct Folders<'a> {
    /// The folder the state root, lock root and receipts folder go under.
    pub base: &'a Path,
    /// The disk whose free space the demo checks.
    pub disk: &'a Path,
    /// The gate marker the demo's admission reads.
    pub gate_marker: &'a Path,
    /// The pinned rustc.
    pub rustc: &'a Path,
    /// The reviewed rustc and cargo digests.
    pub digests: (&'a str, &'a str),
    /// The run's correlation.
    pub correlation: &'a str,
}

/// A serve-fixture config: the given folders under `base`, the given gate marker, the service's
/// floor, the pinned rustc, the digests, the receipts folder and the correlation.
pub fn config_text(f: &Folders<'_>) -> Result<String, String> {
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
pub fn spawn_heavy<S: AsRef<OsStr>>(
    owned: &Owned,
    heavy: &Path,
    dir: &Path,
    args: &[S],
) -> Result<Child, String> {
    let stdout = owned.create_new(&dir.join("heavy.stdout"))?;
    let stderr = owned.create_new(&dir.join("heavy.stderr"))?;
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
pub enum Waited {
    /// It ended so.
    Ended(ExitStatus),
    /// Still running at the limit: it was sent no signal and is left as it is.
    Running,
    /// Its state could not be read.
    Unknown(String),
}

/// Waits for `child` up to `limit`, sending it nothing.
pub fn wait_within(child: &mut Child, limit: Duration) -> Waited {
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
pub fn names_in(dir: &Path) -> Result<Vec<String>, String> {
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
pub fn gone(path: &Path) -> Result<bool, String> {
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
pub fn check_receipts(dir: &Path, correlation: &str, run: Option<&str>) -> Vec<String> {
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
    owned: Owned,
    heavy: PathBuf,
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
        publish_record(&self.owned, &self.evidence, &self.correlation, name, body)
    }

    /// Makes the demo's folders and config, records the intent, launches heavy, records its
    /// identity, waits for it and checks what it did. Each reason the run is not completed goes
    /// to `reasons`; the result says whether heavy was launched.
    fn run(&self, rustc: &Path, digests: (&str, &str), reasons: &mut Vec<String>) -> bool {
        for dir in [self.state_root(), self.lock_root(), self.receipts()] {
            if let Err(e) = self.owned.create_dir(&dir) {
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
            self.owned
                .publish(&self.evidence, "serve-fixture.toml", text.as_bytes())
        });
        if let Err(e) = written {
            reasons.push(format!("not launched: the config: {e}"));
            return false;
        }
        let test_pid = std::process::id();
        let test_start = i32::try_from(test_pid)
            .map_err(|_| format!("the test's pid {test_pid} is out of range"))
            .and_then(process_start_time);
        let intent = json!({
            "record": "intent",
            "reservation": self.reservation.dir.display().to_string(),
            "line": self.reservation.line,
            "test_pid": test_pid,
            "test_start_time": test_start.as_ref().ok(),
            "config": config.display().to_string(),
            "state_root": self.state_root().display().to_string(),
        });
        let intended = test_start.and_then(|_| self.record(INTENT, intent));
        if let Err(e) = intended {
            reasons.push(format!("not launched: the intent record: {e}"));
            return false;
        }
        let args = [
            OsStr::new("serve-fixture"),
            OsStr::new("--config"),
            config.as_os_str(),
        ];
        let mut child = match spawn_heavy(&self.owned, &self.heavy, &self.evidence, &args) {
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
        eprintln!("heavy pid {pid} ended {status}\nstdout:\n{stdout}\nstderr:\n{stderr}");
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
            self.owned.remove_file(&file)?;
        }
        self.owned.remove_dir(&self.state_root())?;
        self.owned.remove_dir(&self.lock_root())
    }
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

/// The live run: every check before anything is made, then the run in its evidence folder. An
/// error is a refusal before anything was made; the reservation is only ever read.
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
    let reservation = reservation_of(&volume, reservation, line)?;
    check_holder(&reservation).map_err(|e| format!("{e}; nothing was made"))?;
    preflight(&volume)?;
    let rustc = pinned_rustc(rustc)?;
    let rustc_digest = reviewed_digest(RUSTC_SHA256_VAR, rustc_sha256, &rustc)?;
    let cargo = pinned_cargo(&rustc, &rustc_digest)?;
    let cargo_digest = reviewed_digest(CARGO_SHA256_VAR, cargo_sha256, &cargo)?;

    let correlation = correlation(&reservation.line);
    let evidence = volume.join(format!("{EVIDENCE_PREFIX}{correlation}"));
    // Every real slot, the reservation among them.
    let owned = Owned::refusing(real_slots(Some(&volume), Some(&reservation.dir)));
    if !owned.refused.contains(&reservation.dir) {
        return Err(format!(
            "the reservation {} is not among the refused slots; nothing was made",
            reservation.dir.display()
        ));
    }
    // Read again after the digest work, right before the first thing is made.
    check_holder(&reservation).map_err(|e| format!("{e}; nothing was made"))?;
    preflight(&volume)?;
    owned.create_dir(&evidence).map_err(|e| {
        format!("{e}; a folder of this line's run exists or cannot be made, so nothing was made")
    })?;
    let _kept = KeepOnPanic {
        owned: owned.clone(),
        evidence: evidence.clone(),
        correlation: correlation.clone(),
    };
    eprintln!("serve-fixture case: evidence folder {}", evidence.display());
    let live = Live {
        owned,
        heavy,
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
        eprintln!(
            "serve-fixture case: completed; {shown} keeps only its records, for orch to read \
             before it releases the reservation and removes the folder"
        );
        return Ok(Outcome::Completed);
    }
    Ok(Outcome::Unresolved {
        evidence: live.evidence.clone(),
        reasons,
    })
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
    /// [`Owned`], which refuses every real slot of the build volume. A case that panics keeps it
    /// and names it.
    struct Scratch {
        owned: Owned,
        path: PathBuf,
    }

    impl Scratch {
        fn new() -> Result<Self, String> {
            static MADE: AtomicUsize = AtomicUsize::new(0);
            let owned = Owned::refusing(real_slots(None, None));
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
            owned.create_dir(&path)?;
            Ok(Self { owned, path })
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            if thread::panicking() {
                eprintln!("keeping {}: the case failed", self.path.display());
                return;
            }
            if let Err(e) = self.owned.remove_tree(&self.path) {
                eprintln!("cannot remove {}: {e}", self.path.display());
            }
        }
    }

    /// A stand-in volume in a scratch folder, with a stand-in reservation holding `line`.
    fn stand_in(scratch: &Scratch, line: &str) -> (PathBuf, Reservation) {
        let volume = scratch.path.join("volume");
        scratch.owned.create_dir(&volume).unwrap();
        let dir = volume.join(LOCK_DIRS[0]);
        scratch.owned.create_dir(&dir).unwrap();
        scratch
            .owned
            .publish(&dir, HOLDER_FILE, line.as_bytes())
            .unwrap();
        (
            volume,
            Reservation {
                dir,
                line: line.strip_suffix('\n').unwrap_or(line).to_string(),
            },
        )
    }

    #[test]
    fn the_owned_helper_refuses_every_write_rename_and_remove_at_or_under_the_reservation() {
        let scratch = Scratch::new().unwrap();
        let (volume, reservation) = stand_in(&scratch, "orch pid=1 token=00000000000000aa\n");
        let res = &reservation.dir;
        let holder = res.join(HOLDER_FILE);
        let before = fs::read(&holder).unwrap();
        scratch.owned.create_dir(&volume.join("beside")).unwrap();
        let link = volume.join("link");
        scratch.owned.symlink(res, &link).unwrap();
        let climbing = volume
            .join("beside")
            .join("..")
            .join(LOCK_DIRS[0])
            .join("x");
        let guarded = Owned::refusing(vec![res.clone()]);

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
        let scratch = Scratch::new().unwrap();
        let (volume, reservation) = stand_in(&scratch, "orch pid=1 token=00000000000000aa\n");
        let guarded = Owned::refusing(vec![reservation.dir.clone()]);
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
            let found = reservation_of(volume, slot(name), line()).unwrap();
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
                reservation_of(volume, dir.clone(), line()).is_err(),
                "{dir:?}"
            );
        }
        for bad in [None, Some(""), Some("a\nb"), Some("a\n")] {
            let bad = bad.map(OsString::from);
            assert!(
                reservation_of(volume, slot(LOCK_DIRS[1]), bad.clone()).is_err(),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn the_holder_file_must_read_exactly_the_line() {
        let scratch = Scratch::new().unwrap();
        let (volume, reservation) = stand_in(&scratch, "orch pid=1 token=00000000000000aa\n");
        check_holder(&reservation).unwrap();
        let other = Reservation {
            line: "orch pid=1 token=00000000000000ab".into(),
            ..reservation.clone()
        };
        assert!(check_holder(&other).is_err());
        let holding = |name: &str, text: &[u8]| {
            let dir = volume.join(name);
            scratch.owned.create_dir(&dir).unwrap();
            if !text.is_empty() {
                scratch.owned.publish(&dir, HOLDER_FILE, text).unwrap();
            }
            Reservation {
                dir,
                line: reservation.line.clone(),
            }
        };
        check_holder(&holding("bare", b"orch pid=1 token=00000000000000aa")).unwrap();
        let doubled = holding("doubled", b"orch pid=1 token=00000000000000aa\n\n");
        assert!(check_holder(&doubled).is_err());
        assert!(check_holder(&holding("empty", b"")).is_err());
        let link = volume.join("link");
        scratch.owned.symlink(&reservation.dir, &link).unwrap();
        assert!(
            check_holder(&Reservation {
                dir: link,
                ..reservation
            })
            .is_err()
        );
    }

    #[test]
    fn a_holder_changed_during_the_run_is_a_reason_and_the_same_holder_is_none() {
        let scratch = Scratch::new().unwrap();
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
        let scratch = Scratch::new().unwrap();
        let guard = |name: &str| {
            let evidence = scratch.path.join(name);
            scratch.owned.create_dir(&evidence).unwrap();
            KeepOnPanic {
                owned: scratch.owned.clone(),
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
        let scratch = Scratch::new().unwrap();
        let dir = &scratch.path;
        let correlation = "0123456789abcdef";
        let mut n = 0;
        let mut publish = |kind: &str, what: &str, pid: i64, extra: Value| {
            n += 1;
            publish_child(&scratch.owned, dir, n, kind, what, pid, extra);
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
        owned: &Owned,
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
        owned
            .publish(dir, &name, &serde_json::to_vec(&body).unwrap())
            .unwrap();
    }

    /// A new folder `name` in `scratch` with a start and a reap of every child the demo runs: each
    /// reap an exit 0 with its group empty, but the build `r1`'s, which is `build_reap`. Gives the
    /// folder and the next record number.
    fn every_child(scratch: &Scratch, name: &str, build_reap: Value) -> (PathBuf, usize) {
        let dir = scratch.path.join(name);
        scratch.owned.create_dir(&dir).unwrap();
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
            publish_child(&scratch.owned, &dir, n, "start", what, pid, json!({}));
            n += 1;
            publish_child(&scratch.owned, &dir, n, "reap", what, pid, reap);
        }
        (dir, n + 1)
    }

    #[test]
    fn a_reap_with_a_non_zero_exit_a_null_group_or_no_start_leaves_the_children_unresolved() {
        let scratch = Scratch::new().unwrap();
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
        publish_child(&scratch.owned, &dir, n, "reap", "r1", 300, clean);
        let open = check_receipts(&dir, correlation, Some("r1"));
        assert!(
            open.iter()
                .any(|why| why.contains("pid 300") && why.contains("no start")),
            "{open:?}"
        );
    }
}
