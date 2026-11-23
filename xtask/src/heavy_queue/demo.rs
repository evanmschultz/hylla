//! **Fixture proof only.** `heavy serve-fixture --config <toml>`: one private heavy queue service,
//! one synthetic requester and two runs, one after the other, of the fixture runner's fixed
//! offline job, in one process, from start to a confirmed stop.
//!
//! Nothing outside this process reaches the service. It binds no socket and has no listener: each
//! connection is one end of a socket pair this process makes, handed to
//! [`PrivateService::serve_stream`], with the other end in this process's own client. Its issuer
//! accepts exactly one credential, minted at the start from `/dev/urandom` and held only in
//! memory: never written, printed or passed to another process. That credential names the session
//! [`SESSION`] and the holder [`HOLDER`]. No credential file, board delivery, external list or
//! repository job exists here. The service records a submitted notice for the holder, as every
//! submit does; nothing claims or delivers it, and it goes with the state folder.
//!
//! The config is fixture-only ([`DemoConfig`]): the folder fresh state goes under, the lock root,
//! the build volume, its floor, the gate's marker, the pinned toolchain, the folder the child
//! records go to and the run correlation they carry. Every other key is
//! refused by name, the heavy queue service's own keys (holders, notices, the state folder and the
//! rest) with their own reason, so no holder, checkout or notice setting is ever silently taken.
//!
//! Under `state_root` the command makes one fresh owner-only folder, `hq-demo-<random>`, named on
//! stderr at the start. In it: the service's state, a main checkout and one worktree registered
//! to it in git's own layout, bound to holder [`HOLDER`] with a jobs cap of 1, and the fixture's
//! own folders and package. The facts reader is the production one made fixture-only
//! ([`GitFactsReader::fixture_job_only`]), so the submit check and the dispatch recheck read real
//! files. The submit check needs that worktree's own build folder on the build volume, so the
//! command makes the empty folder `<disk>/hylla-build-hq-demo-<random>` and removes it at the
//! end. The slots are the production lock folders under `lock_root`, with the real admission
//! checks: the gate's marker, the mounted volume, the lock root on it and the free-space floor.
//!
//! The flow, on stdout: `serve-fixture: ready` once a list request on the first private
//! connection has its reply. Then two runs, one after the other, each under its own key of
//! [`KEYS_RUN`]: `serve-fixture: submitted <id>` with the id the submit returned on a private
//! connection of its own, which is then closed and its thread joined; a fresh private connection
//! waits on that id, with no second submit, and reads its result,
//! `serve-fixture: result <id> <state> exit <code>`; the runner's own owners are joined;
//! `serve-fixture: starts <n>`, how many times the scheduler handed that run to the runner; and
//! the bounded tail of the run's output, each line after `serve-fixture: | `.
//!
//! The holder runs one run at a time, so the second key is submitted only after the first run's
//! end, and only when that run passed every check here, the runner's owners are joined and every
//! child so far is accounted for. Before it, everything in the fixture's own target folder is
//! removed, the folder kept and no link followed, so the second build compiles again: one service
//! and one runner carry two jobs, and each shows its own `Compiling` line. Any failure skips the
//! second run and stops the service.
//!
//! Last, `serve-fixture: stopped`, printed only when each run's child is reaped and its output
//! closed, every worker joined (every connection thread, the runner's owners, the scheduler),
//! each run's slot recorded free and its lock no longer carrying the run's line, no other run in
//! the store, and the fresh folder and the build folder removed. The command exits 0 only then,
//! and only for two runs with distinct ids, each with an ok result and exit 0, one start, a
//! recorded child and the fixture's own `Compiling hq-fixture v0.1.0` line in its tail.
//!
//! Every child the demo makes is accounted for by its own owner's records ([`Receipts`]), kept in
//! the config's `receipt_dir` rather than in the fresh folder, so they outlive a clean stop and a
//! caller finds them by the correlation it chose: each toolchain probe and the lock file's cargo,
//! through the fixture runner's bounded runner, and each fixture build. Each child has a start
//! record (pid, process group, start time) and, after its owner's own `waitpid`, a reap record
//! (exit status, or for an end that was not an exit its signal and raw wait status, and whether
//! one read of its process group after the reap, made with no signal, was empty). A record that
//! cannot be persisted, a start with no reap, a reap that was not an exit, a group read that
//! failed or found the group not empty, each leaves the demo unresolved. A failure before the
//! service started removes nothing while any of these stands.
//!
//! The service's stop is taken under the lock the scheduler decides each start under, so no new
//! start begins once it has begun. A stop that times out with a start in flight names that run,
//! and the demo is then unresolved: that run's child and reap are not accounted for.
//!
//! When the stop cannot be confirmed (an owner, a reader or a connection thread still running, a
//! slot claim kept, a release unproven, a scheduler that panicked or a start in flight at the
//! stop's bound, a child record missing or unresolved), the command exits 1, keeps the
//! fresh folder and the build folder, and names on stderr what remains, with the recovery path. A
//! clean stop of a run that failed keeps the fresh folder as the failed run's evidence, removes
//! the build folder and exits 1. A failure before the service started removes what was made,
//! unless a toolchain probe or the lock file's cargo ended uncertain or is not accounted for by its
//! records: that child may still run in the fresh folder, so the command keeps both folders, names
//! the child and exits 1.
//!
//! No signal is handled. An interruption (Ctrl-C, SIGINT) ends the command at once, with no stop
//! and no cleanup. Each fixture build runs in its own process group, so the terminal's SIGINT does
//! not reach it: it is not signalled, and it may run on to its end or end when it next writes to
//! its closed output pipe. The fresh folder, the build folder and any slot lock either run took
//! stay.
//! An interruption is not a graceful stop. The operator leaves the lock and both folders intact
//! and tells orch the demo's run IDs and the fresh folder's path. Only orch releases a shared
//! builder lock by hand, after proving the exact run, its child's identity and its end, and that
//! the lock still holds this run's exact line; what cannot be proved stays held. The command
//! gives no removal recipe.
//!
//! What this shows is fixture proof only: not repository jobs, production identity, the board
//! bridge or Ghostty timing.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use super::config::{
    Assignment, Config, DEFAULT_MAX_LOAD_1M, DEFAULT_MAX_RUNS, DEFAULT_OPEN_FILES,
    DEFAULT_WAITING_LIMIT_SECS, Durability, RunEnv, check_path, check_tool_path, valid_sha256,
};
use super::durable;
use super::facts::GitFactsReader;
use super::fixture_runner::{
    self, ChildLog, ChildReap, ChildStart, FixtureJob, FixtureRunner, Layout,
};
use super::identity::{Credential, GrantCheck, GrantRef, Issuer, Principal, Refused};
use super::lock_slots::LockSlots;
use super::protocol::{self, Client, Op, Reply, exit};
use super::request::own_build_folder;
use super::service::{
    self, Completion, Parts, PrivateService, Runner, Slots, StartError, StartRun,
};
use super::store::{Meta, RunId, State, random_hex};

/// The keys a serve-fixture config takes, every one required.
pub const KEYS: [&str; 10] = [
    "state_root",
    "lock_root",
    "disk",
    "floor_gib",
    "gate_marker",
    "fixture_rustc",
    "fixture_rustc_sha256",
    "fixture_cargo_sha256",
    "receipt_dir",
    "run_correlation",
];

/// The heavy queue service's own keys that a serve-fixture config does not take: the command makes
/// its own state folder, holder, checkout and notice assignment.
pub const SERVICE_KEYS: [&str; 8] = [
    "state_dir",
    "path",
    "cargo",
    "node_bin",
    "ci_jobs",
    "holders",
    "notices",
    "git_common_dir",
];

/// The one holder, bound to the command's own worktree.
pub const HOLDER: &str = "demo";
/// The session the one credential names.
pub const SESSION: &str = "demo-client";
/// The fresh folder's name starts so; the rest is random.
pub const FRESH_PREFIX: &str = "hq-demo-";
/// The fixture build's own line that the output tail must hold.
pub const COMPILING: &str = "Compiling hq-fixture v0.1.0";

/// The keys of the two runs, in submit order: a key the holder has not used is a new run.
const KEYS_RUN: [&str; 2] = ["serve-fixture-1", "serve-fixture-2"];
/// The notice card of the one holder's assignment, which nothing delivers to.
const NOTICE_CARD: &str = "serve-fixture";
/// What the submit names; the fixture runner runs its own job whatever it says.
const ARGV: [&str; 6] = ["cargo", "build", "--locked", "--lib", "-p", "hq-fixture"];
/// Satisfies the service config's check (Python 3.14 first); the fixture job sets its own PATH.
const SERVICE_PATH: &str = "/opt/homebrew/opt/python@3.14/libexec/bin:/usr/bin:/bin";
/// The worktree's cargo config as the repository tracks it.
const TRACKED: &str = concat!(
    "include = [{ path = \"../.hylla/cargo-build.toml\", optional = true }]\n\n",
    "[alias]\nxtask = \"run --quiet --package xtask --\"\n\n[build]\n",
);
/// The longest the wait on each run takes before the command gives up on it.
const WAIT_SECS: u64 = 300;
/// The longest one reply line may take; above the service's status interval.
const READ_LIMIT: Duration = Duration::from_secs(60);
/// The longest the runner's owners may take to end once the run's end is heard or asked for.
const JOIN_LIMIT: Duration = Duration::from_secs(30);
/// The longest a connection thread may take to end once its peer closed: a wait in progress
/// notices only at its next status line.
const CONN_JOIN_LIMIT: Duration = Duration::from_secs(45);
/// The most bytes and lines of the run's output shown.
const OUTPUT_TAIL_BYTES: u64 = 4096;
const OUTPUT_TAIL_LINES: usize = 20;

/// A serve-fixture config: exactly [`KEYS`], each required.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DemoConfig {
    /// The existing folder the fresh state folder is made in.
    pub state_root: PathBuf,
    /// The existing folder that holds the slots' lock folders, on the build volume.
    pub lock_root: PathBuf,
    /// The mounted build volume; the worktree's empty build folder goes on it.
    pub disk: PathBuf,
    /// Free space on `disk` below which nothing is admitted.
    pub floor_gib: u64,
    /// The gate's end-to-end marker; no run starts while it exists.
    pub gate_marker: PathBuf,
    /// The pinned 1.99.0 rustc, as the service config's `fixture_rustc` takes it.
    pub fixture_rustc: PathBuf,
    pub fixture_rustc_sha256: String,
    pub fixture_cargo_sha256: String,
    /// The existing folder each child record goes to; see [`Receipts`].
    pub receipt_dir: PathBuf,
    /// The caller's correlation of this run, 16 lowercase hex digits, carried by every child
    /// record. It identifies the run and grants nothing.
    pub run_correlation: String,
}

impl DemoConfig {
    /// Parses and checks a serve-fixture config. The error names the key at fault.
    pub fn parse(text: &str) -> Result<Self, String> {
        let table: toml::Table = text.parse().map_err(|e: toml::de::Error| {
            format!("cannot be parsed ({})", e.to_string().trim_end())
        })?;
        for key in table.keys() {
            if SERVICE_KEYS.contains(&key.as_str()) {
                return Err(format!(
                    "has `{key}`, a key of the heavy queue service's config; serve-fixture makes \
                     its own state folder, holder, checkout and notice assignment and takes none \
                     of them"
                ));
            }
            if !KEYS.contains(&key.as_str()) {
                return Err(format!(
                    "has `{key}`, which is not a serve-fixture key; it takes only {}",
                    KEYS.join(", ")
                ));
            }
        }
        let config: Self = toml::from_str(text)
            .map_err(|e| format!("cannot be read ({})", e.to_string().trim_end()))?;
        for (key, path) in [
            ("state_root", &config.state_root),
            ("lock_root", &config.lock_root),
            ("disk", &config.disk),
            ("gate_marker", &config.gate_marker),
            ("receipt_dir", &config.receipt_dir),
        ] {
            check_path(key, path)?;
        }
        if !valid_correlation(&config.run_correlation) {
            return Err(format!(
                "has `run_correlation` {:?}, which is not exactly 16 lowercase hex digits",
                config.run_correlation
            ));
        }
        check_tool_path("fixture_rustc", &config.fixture_rustc)?;
        for (key, digest) in [
            ("fixture_rustc_sha256", &config.fixture_rustc_sha256),
            ("fixture_cargo_sha256", &config.fixture_cargo_sha256),
        ] {
            if !valid_sha256(digest) {
                return Err(format!(
                    "has `{key}` {digest:?}, which is not a SHA-256 of exactly 64 lowercase hex \
                     digits"
                ));
            }
        }
        Ok(config)
    }
}

/// Runs `heavy serve-fixture` with the config at `config_file` and returns its exit code: 0 for
/// both runs passed and a confirmed stop, 64 for a config that cannot be read or is refused, and 1
/// for anything else.
pub fn serve_fixture(config_file: &Path) -> i32 {
    let text = match fs::read_to_string(config_file) {
        Ok(text) => text,
        Err(e) => {
            eprintln!(
                "serve-fixture: cannot read the config {}: {e}",
                config_file.display()
            );
            return exit::USAGE;
        }
    };
    let config = match DemoConfig::parse(&text) {
        Ok(config) => config,
        Err(e) => {
            eprintln!("serve-fixture: the config {} {e}", config_file.display());
            return exit::USAGE;
        }
    };
    let roots = match Roots::of(&config) {
        Ok(roots) => roots,
        Err(e) => {
            eprintln!(
                "serve-fixture: the config {} has {e}",
                config_file.display()
            );
            return exit::USAGE;
        }
    };
    let fresh = match fresh_folder(&roots.state_root) {
        Ok(fresh) => fresh,
        Err(e) => {
            eprintln!(
                "serve-fixture: cannot make a fresh state folder in {}: {e}",
                roots.state_root.display()
            );
            return exit::ERROR;
        }
    };
    eprintln!("serve-fixture: state folder {}", fresh.display());
    let mut kept = Kept {
        places: Places::new(&fresh, &roots.disk),
        build_folder_made: false,
        remains: Vec::new(),
    };
    let ending = demo(&config, &roots, &mut kept);
    finish(ending, kept)
}

/// A run correlation as the config takes it: exactly 16 of `[0-9a-f]`.
pub fn valid_correlation(text: &str) -> bool {
    text.len() == 16 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The config's folders, each existing, canonical and of the characters the fixture's profile
/// and configs take.
struct Roots {
    state_root: PathBuf,
    lock_root: PathBuf,
    disk: PathBuf,
    receipt_dir: PathBuf,
}

impl Roots {
    fn of(config: &DemoConfig) -> Result<Self, String> {
        Ok(Self {
            state_root: canonical_folder("state_root", &config.state_root)?,
            lock_root: canonical_folder("lock_root", &config.lock_root)?,
            disk: canonical_folder("disk", &config.disk)?,
            receipt_dir: canonical_folder("receipt_dir", &config.receipt_dir)?,
        })
    }
}

/// `path` is an existing folder named by its canonical path, which the fixture's profile can
/// take ([`fixture_runner::check_path`]).
fn canonical_folder(key: &str, path: &Path) -> Result<PathBuf, String> {
    let found = path
        .canonicalize()
        .map_err(|e| format!("`{key}` {}, which cannot be resolved ({e})", path.display()))?;
    if found != path {
        return Err(format!(
            "`{key}` {}, which is not canonical: it resolves to {}",
            path.display(),
            found.display()
        ));
    }
    if !found.is_dir() {
        return Err(format!("`{key}` {}, which is not a folder", path.display()));
    }
    fixture_runner::check_path(&found).map_err(|e| {
        format!("`{key}` {e}; the fixture's profile and configs take only [A-Za-z0-9/_.-]")
    })?;
    Ok(found)
}

/// Makes `<root>/hq-demo-<random>`, owner-only. It never reuses a folder: one that exists already
/// is an error.
pub fn fresh_folder(root: &Path) -> io::Result<PathBuf> {
    let path = root.join(format!("{FRESH_PREFIX}{}", random_hex(8)?));
    DirBuilder::new().mode(0o700).create(&path)?;
    // The mode a umask may have narrowed, set exactly.
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
    Ok(path)
}

/// Where everything of one demo lies.
#[derive(Debug, Clone)]
struct Places {
    fresh: PathBuf,
    /// The service's `state_dir`.
    state_dir: PathBuf,
    /// The main checkout, whose `.git` folder is the common git folder.
    main: PathBuf,
    /// The worktree's admin folder in that git folder.
    admin: PathBuf,
    /// The worktree bound to [`HOLDER`]; its folder name is the fresh folder's.
    lane: PathBuf,
    /// The worktree's own build folder on the build volume.
    build_folder: PathBuf,
    /// The fixture's `ROOT` and `RUN`.
    fixture_root: PathBuf,
    run: PathBuf,
}

impl Places {
    fn new(fresh: &Path, disk: &Path) -> Self {
        let name = fresh
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let lane = fresh.join("lanes").join(&name);
        let build_folder = own_build_folder(disk, &lane)
            .unwrap_or_else(|| disk.join(format!("hylla-build-{name}")));
        let fixture_root = fresh.join("fixture");
        Self {
            fresh: fresh.to_path_buf(),
            state_dir: fresh.join("state"),
            main: fresh.join("main"),
            admin: fresh
                .join("main")
                .join(".git")
                .join("worktrees")
                .join(&name),
            run: fixture_root.join("a").join("run"),
            fixture_root,
            lane,
            build_folder,
        }
    }
}

/// What a demo made, and what of it cannot be shown gone.
struct Kept {
    places: Places,
    build_folder_made: bool,
    /// Each thing that may still run or hold a claim; any one keeps every folder.
    remains: Vec<String>,
}

/// How a demo ended.
enum Ending {
    /// The service never started, so no run exists; the text says why. Built only by
    /// [`before_start`], which first checks that the receipts leave no child unresolved.
    NotStarted(String),
    /// The service never started, but a child the preparation ran may still run in the fresh
    /// folder; the text names it.
    Uncertain(String),
    /// The service ran and was stopped; each text says why the demo did not pass, none when it did.
    Stopped { failed: Vec<String> },
}

/// The issuer of one demo: it accepts the one credential it minted and no other.
struct DemoIssuer {
    token: String,
}

impl DemoIssuer {
    /// The issuer and its one credential, random, in memory only.
    fn mint() -> io::Result<(Self, Credential)> {
        let token = random_hex(32)?;
        let credential = Credential::new(token.clone());
        Ok((Self { token }, credential))
    }
}

impl Issuer for DemoIssuer {
    fn verify(&self, credential: &Credential) -> Result<Principal, Refused> {
        if credential.expose() == self.token {
            Ok(Principal {
                session_id: SESSION.into(),
                holder: HOLDER.into(),
                grant: None,
            })
        } else {
            Err(Refused(
                "serve-fixture's issuer accepts only the one credential it minted".into(),
            ))
        }
    }
}

/// The grant check of one demo. Its issuer binds no grant, so the service never asks it; a grant
/// it is asked about anyway is refused.
struct NoDemoGrants;

impl GrantCheck for NoDemoGrants {
    fn holds(&self, _session_id: &str, _grant: &GrantRef) -> Result<(), Refused> {
        Err(Refused("serve-fixture's issuer binds no grant".into()))
    }
}

/// The fixture runner, counting how often the scheduler hands it each run.
struct CountingRunner {
    fixture: FixtureRunner,
    starts: Mutex<HashMap<RunId, usize>>,
}

impl CountingRunner {
    fn starts(&self, id: RunId) -> usize {
        self.starts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id)
            .copied()
            .unwrap_or(0)
    }
}

impl Runner for CountingRunner {
    fn start(&self, run: StartRun, done: Completion) -> Result<(), StartError> {
        *self
            .starts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(run.id)
            .or_default() += 1;
        self.fixture.start(run, done)
    }

    fn cancel(&self, id: RunId) -> Result<(), String> {
        self.fixture.cancel(id)
    }
}

/// The durable records of every child the demo's fixture runs, in the config's `receipt_dir`: one
/// file per start (`child-<n>-start.json`) and one per reap (`child-<n>-reap.json`), each with
/// the run correlation, the child's pid, process group and start time, and for a reap its exit
/// status and the group read after it. Each file is published whole ([`publish_new`]) and never
/// written over. A record holds no credential.
pub struct Receipts {
    dir: PathBuf,
    correlation: String,
    seen: Mutex<Seen>,
}

/// What the receipts recorded, and what they could not.
#[derive(Default)]
struct Seen {
    next: u64,
    starts: Vec<ChildStart>,
    reaps: Vec<ChildReap>,
    failed: Vec<String>,
}

impl Receipts {
    pub fn new(dir: PathBuf, correlation: String) -> Self {
        Self {
            dir,
            correlation,
            seen: Mutex::default(),
        }
    }

    fn seen(&self) -> std::sync::MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Publishes one record of `kind`; a failure is kept as a reason the children are unresolved.
    fn publish(
        &self,
        seen: &mut Seen,
        kind: &str,
        child: &ChildStart,
        mut body: Value,
    ) -> Result<(), String> {
        seen.next += 1;
        let name = format!("child-{:04}-{kind}.json", seen.next);
        body["record"] = json!(format!("child-{kind}"));
        body["correlation"] = json!(self.correlation);
        body["what"] = json!(child.what);
        body["pid"] = json!(child.pid);
        body["pgid"] = json!(child.pgid);
        body["start_time"] = json!(child.start_time);
        let published = serde_json::to_vec(&body)
            .map_err(|e| format!("cannot encode {name}: {e}"))
            .and_then(|bytes| publish_new(&self.dir, &name, &bytes));
        if let Err(e) = &published {
            seen.failed
                .push(format!("{} pid {}: {e}", child.what, child.pid));
        }
        published
    }

    /// Whether a reap of `what` with `pid` is recorded.
    pub fn has_reap(&self, what: &str, pid: i32) -> bool {
        self.seen()
            .reaps
            .iter()
            .any(|reap| reap.child.what == what && reap.child.pid == pid)
    }

    /// Why the children are not all accounted for, none when they are: a record not persisted, a
    /// start with an unproven identity or with no reap, a reap that was not an exit, or a group
    /// read after a reap that failed or found the group not empty.
    pub fn unresolved(&self) -> Vec<String> {
        let seen = self.seen();
        let mut open = seen.failed.clone();
        for start in &seen.starts {
            let name = format!("{} pid {}", start.what, start.pid);
            if start.pgid.is_none() || start.start_time.is_none() {
                open.push(format!(
                    "{name}: its process group and start time are unproven"
                ));
            }
            let Some(reap) = seen.reaps.iter().find(|reap| reap.child == *start) else {
                open.push(format!("{name}: started, with no reap recorded"));
                continue;
            };
            if reap.exit.is_none() {
                open.push(format!(
                    "{name}: its reap was not an exit (signal {}, raw wait status {})",
                    or_none(reap.signal),
                    or_none(reap.raw_status)
                ));
            }
            match reap.group_empty {
                Some(true) => {}
                Some(false) => {
                    open.push(format!("{name}: its group was not empty after the reap"));
                }
                None => open.push(format!(
                    "{name}: its group could not be read after the reap"
                )),
            }
        }
        for reap in &seen.reaps {
            if !seen.starts.contains(&reap.child) {
                open.push(format!(
                    "{} pid {}: reaped, with no start recorded",
                    reap.child.what, reap.child.pid
                ));
            }
        }
        open
    }
}

/// A recorded number, or `none` when the reap gave none.
fn or_none(value: Option<i32>) -> String {
    value.map_or_else(|| "none".to_string(), |v| v.to_string())
}

impl ChildLog for Receipts {
    fn started(&self, child: &ChildStart) -> Result<(), String> {
        let mut seen = self.seen();
        seen.starts.push(child.clone());
        self.publish(&mut seen, "start", child, json!({}))
    }

    fn reaped(&self, reap: &ChildReap) -> Result<(), String> {
        let mut seen = self.seen();
        seen.reaps.push(reap.clone());
        let body = json!({
            "exit": reap.exit,
            "signal": reap.signal,
            "raw_status": reap.raw_status,
            "group_empty": reap.group_empty,
        });
        self.publish(&mut seen, "reap", &reap.child, body)
    }
}

/// Publishes `bytes` as `dir/name`, never over a file already there: a temp file made new, written
/// and fsynced, hard-linked into place, which fails on a name already there where a rename would
/// replace it, the temp name removed, then the folder fsynced, so a crash leaves either no record
/// or the whole one.
pub fn publish_new(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let path = dir.join(name);
    match fs::symlink_metadata(&path) {
        Ok(_) => return Err(format!("{} already exists", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("cannot check {}: {e}", path.display())),
    }
    let temp = dir.join(format!(".{name}.tmp"));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)
        .map_err(|e| format!("cannot make {}: {e}", temp.display()))?;
    file.write_all(bytes)
        .and_then(|()| durable::sync_file(&file))
        .map_err(|e| format!("cannot write {}: {e}", temp.display()))?;
    drop(file);
    let linked = fs::hard_link(&temp, &path).map_err(|e| match e.kind() {
        io::ErrorKind::AlreadyExists => format!("{} already exists", path.display()),
        _ => format!("cannot publish {}: {e}", path.display()),
    });
    let unlinked =
        fs::remove_file(&temp).map_err(|e| format!("cannot remove {}: {e}", temp.display()));
    linked?;
    unlinked?;
    durable::sync_dir(dir).map_err(|e| format!("cannot sync {}: {e}", dir.display()))
}

/// Makes the checkout, the build folder, the service config and the fixture job.
fn prepare(
    config: &DemoConfig,
    roots: &Roots,
    kept: &mut Kept,
    receipts: &Receipts,
) -> Result<(Config, FixtureJob), String> {
    let p = kept.places.clone();
    make_checkout(&p)?;
    DirBuilder::new()
        .mode(0o700)
        .create(&p.build_folder)
        .map_err(|e| {
            format!(
                "cannot make the build folder {}: {e}",
                p.build_folder.display()
            )
        })?;
    kept.build_folder_made = true;
    let service_config = Config {
        disk: roots.disk.clone(),
        floor_gib: config.floor_gib,
        gate_marker: config.gate_marker.clone(),
        state_dir: p.state_dir.clone(),
        path: SERVICE_PATH.into(),
        // Never started: the fixture runner runs its own pinned cargo.
        cargo: p.fresh.join("no-such-cargo"),
        node_bin: p.fresh.join("no-such-node-bin"),
        ci_jobs: Vec::new(),
        holders: BTreeMap::from([(HOLDER.to_string(), p.lane.clone())]),
        notices: BTreeMap::from([(
            HOLDER.to_string(),
            Assignment {
                session: SESSION.into(),
                card: NOTICE_CARD.into(),
            },
        )]),
        fixture_rustc: Some(config.fixture_rustc.clone()),
        fixture_rustc_sha256: Some(config.fixture_rustc_sha256.clone()),
        fixture_cargo_sha256: Some(config.fixture_cargo_sha256.clone()),
        git_common_dir: None,
        max_runs: DEFAULT_MAX_RUNS,
        max_load_1m: DEFAULT_MAX_LOAD_1M,
        max_run_secs: None,
        waiting_limit_secs: DEFAULT_WAITING_LIMIT_SECS,
        open_files: DEFAULT_OPEN_FILES,
        run_env: RunEnv::Sealed,
        durability: Durability::Full,
        operators: BTreeMap::new(),
        operator_jobs: BTreeMap::new(),
    }
    .checked()
    .map_err(|e| format!("the service config serve-fixture made {e}"))?;
    make_dir(&p.fixture_root)?;
    let log = Some(receipts as &dyn ChildLog);
    let mut job = FixtureJob::from_config_logged(&service_config, &p.fixture_root, &p.run, log)
        .map_err(|e| format!("the fixture cannot be prepared: {e}"))?;
    let files = write_package(job.layout())?;
    job.generate_lockfile_logged(log)
        .map_err(|e| format!("the fixture's lock file cannot be made: {e}"))?;
    for file in files.iter().chain([&job.layout().pkg.join("Cargo.lock")]) {
        fs::set_permissions(file, fs::Permissions::from_mode(0o444))
            .map_err(|e| format!("cannot make {} read-only: {e}", file.display()))?;
    }
    job.record_package()
        .map_err(|e| format!("the fixture's package digests cannot be recorded: {e}"))?;
    Ok((service_config, job))
}

/// The main checkout and one worktree registered to it as git writes it with absolute paths, with
/// the tracked cargo config and a cargo-build file that names the worktree's own build folder and
/// a jobs cap of 1, the fixture job's own.
fn make_checkout(p: &Places) -> Result<(), String> {
    make_dir(&p.admin)?;
    make_dir(&p.lane.join(".cargo"))?;
    make_dir(&p.lane.join(".hylla"))?;
    let lane_git = p.lane.join(".git");
    write_file(
        &p.admin.join("gitdir"),
        &format!("{}\n", lane_git.display()),
    )?;
    write_file(&p.admin.join("commondir"), "../..\n")?;
    write_file(&lane_git, &format!("gitdir: {}\n", p.admin.display()))?;
    write_file(&p.lane.join(".cargo").join("config.toml"), TRACKED)?;
    write_file(
        &p.lane.join(".hylla").join("cargo-build.toml"),
        &format!(
            "[build]\ntarget-dir = \"{}\"\njobs = 1\n",
            p.build_folder.display()
        ),
    )
}

/// The fixed package: one library item, no dependency and no build script. Returns the files
/// written.
fn write_package(layout: &Layout) -> Result<Vec<PathBuf>, String> {
    make_dir(&layout.pkg.join("src"))?;
    let manifest = layout.manifest();
    let lib = layout.pkg.join("src").join("lib.rs");
    write_file(
        &manifest,
        "[package]\n\
         name = \"hq-fixture\"\n\
         version = \"0.1.0\"\n\
         edition = \"2024\"\n\n\
         [lib]\n\
         path = \"src/lib.rs\"\n\n\
         [workspace]\n",
    )?;
    write_file(&lib, "pub fn one() -> u32 {\n    1\n}\n")?;
    Ok(vec![manifest, lib])
}

fn make_dir(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))
}

fn write_file(path: &Path, text: &str) -> Result<(), String> {
    fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Prepares, starts the private service, runs each key of [`KEYS_RUN`] in turn over two private
/// connections of its own, and stops it.
fn demo(config: &DemoConfig, roots: &Roots, kept: &mut Kept) -> Ending {
    let receipts = Arc::new(Receipts::new(
        roots.receipt_dir.clone(),
        config.run_correlation.clone(),
    ));
    let (service_config, job) = match prepare(config, roots, kept, &receipts) {
        Ok(prepared) => prepared,
        Err(e) if fixture_runner::is_uncertain(&e) => return Ending::Uncertain(e),
        Err(e) => return before_start(e, &receipts),
    };
    let (issuer, credential) = match DemoIssuer::mint() {
        Ok(minted) => minted,
        Err(e) => return before_start(format!("cannot mint the credential: {e}"), &receipts),
    };
    let runner = Arc::new(CountingRunner {
        fixture: FixtureRunner::new(job).with_child_log(Arc::clone(&receipts) as Arc<dyn ChildLog>),
        starts: Mutex::default(),
    });
    let slots = Arc::new(LockSlots::new(&service_config, roots.lock_root.clone()));
    let facts = GitFactsReader::new(kept.places.main.clone()).fixture_job_only();
    let started = service::start_private(Parts {
        config: service_config,
        runner: Arc::clone(&runner) as Arc<dyn Runner>,
        slots: Arc::clone(&slots) as Arc<dyn Slots>,
        facts: Arc::new(facts),
        issuer: Arc::new(issuer),
        grant_check: Arc::new(NoDemoGrants),
        peer_uid: None,
        status_every: protocol::STATUS_EVERY,
    });
    let mut service = match started {
        Ok(service) => service,
        Err(e) => {
            return before_start(
                format!("the private service did not start: {e:#}"),
                &receipts,
            );
        }
    };

    let lane = kept.places.lane.clone();
    let target = runner.fixture.job().layout().pkg_target();
    let mut failed = Vec::new();
    let remains = &mut kept.remains;
    let mut ids: Vec<RunId> = Vec::new();
    // The run whose end was not heard, if any; none runs after it.
    let mut unheard: Option<Option<RunId>> = None;
    for (n, key) in KEYS_RUN.into_iter().enumerate() {
        if n > 0
            && let Err(why) = ready_for_next(&receipts, &target, &failed, remains.as_slice())
        {
            failed.push(format!("the run of {key} was not submitted: {why}"));
            break;
        }
        let (id, heard) = one_run(
            &service,
            &credential,
            &lane,
            key,
            n == 0,
            &mut failed,
            remains,
        );
        // An id the store gave again is a failure already; its checks ran with its first run.
        let id = match id {
            Some(id) if ids.contains(&id) => {
                failed.push(format!(
                    "the submit of {key} gave {id} again, not a new run"
                ));
                None
            }
            Some(id) => {
                ids.push(id);
                Some(id)
            }
            None => None,
        };
        if !heard {
            unheard = Some(id);
            break;
        }
        // Its end was heard: once its owner has ended, its child's reap is on record.
        if let Err(e) = runner.fixture.join_owners(JOIN_LIMIT) {
            remains.push(format!("a fixture run may still be live: {e}"));
        }
        if let Some(id) = id {
            check_run(
                &service,
                &runner,
                slots.as_ref(),
                &receipts,
                id,
                &mut failed,
                remains,
            );
        }
    }
    stop_then_read(
        &mut service,
        JOIN_LIMIT,
        &ids,
        matches!(unheard, Some(None)),
        &mut *remains,
        |remains| {
            // A run whose end was not heard may still be live: no run starts once the scheduler
            // is stopped, and its owner is asked to end it.
            // Every run whose end was heard had its owners joined in the loop.
            if unheard.is_some() {
                runner.fixture.cancel_live();
                if let Err(e) = runner.fixture.join_owners(JOIN_LIMIT) {
                    remains.push(format!("a fixture run may still be live: {e}"));
                }
            }
        },
        |service, remains| {
            // A submit whose reply was lost may still have queued, or admitted, a run: every run
            // but those whose ids came back is such a run, and its claim is checked as well.
            // A record set aside is named, not read: whether its submit queued it is unknown.
            match service.read_runs() {
                Ok(runs) => {
                    for meta in runs.metas.iter().filter(|meta| !ids.contains(&meta.id)) {
                        remains.push(format!(
                            "{} was queued though its submit had no reply",
                            meta.id
                        ));
                        check_record(meta, slots.as_ref(), &mut failed, &mut *remains);
                    }
                    for bad in runs.unreadable.iter().filter(|bad| !ids.contains(&bad.id)) {
                        remains.push(format!(
                            "{} is set aside, so its claim is unknown: {}",
                            bad.id, bad.error
                        ));
                    }
                }
                Err(e) => remains.push(format!("the store's runs cannot be read: {e:#}")),
            }
            if let Some(Some(id)) = unheard {
                check_run(
                    service,
                    &runner,
                    slots.as_ref(),
                    &receipts,
                    id,
                    &mut failed,
                    remains,
                );
            }
        },
    );
    // Read once every owner is joined, so each child that ended has its reap recorded.
    for why in receipts.unresolved() {
        remains.push(format!("a child is not accounted for: {why}"));
    }
    drop(service);
    Ending::Stopped { failed }
}

/// Stops `service` within `limit` once, then runs `settle`, then `read` only when the stop was
/// confirmed: an unconfirmed stop may have left the service's lock held by a take, and every
/// store read takes that lock with no bound. After an unconfirmed stop the store is left unread,
/// so nothing here says a run ended or a slot is free: one line in `remains` names the runs
/// submitted, `ids`, and, when `lost_reply`, a submit whose reply was lost. Gives whether the
/// stop was confirmed.
pub(super) fn stop_then_read(
    service: &mut PrivateService,
    limit: Duration,
    ids: &[RunId],
    lost_reply: bool,
    remains: &mut Vec<String>,
    settle: impl FnOnce(&mut Vec<String>),
    read: impl FnOnce(&PrivateService, &mut Vec<String>),
) -> bool {
    let confirmed = match service.stop(limit) {
        Ok(()) => true,
        Err(e) => {
            remains.push(format!("the private service: {e}"));
            false
        }
    };
    settle(&mut *remains);
    if confirmed {
        read(service, remains);
    } else {
        let held: Vec<String> = ids.iter().map(ToString::to_string).collect();
        let held = if held.is_empty() {
            "none".to_string()
        } else {
            held.join(", ")
        };
        let lost = if lost_reply {
            ", and a submit whose reply was lost may have queued a run not named here"
        } else {
            ""
        };
        remains.push(format!(
            "the store was not read because the private service's stop is unconfirmed; the \
             runs submitted here are {held}{lost}, and no record of any run is read after the stop"
        ));
    }
    confirmed
}

/// One run of `key`: its submit on a private connection of its own, the list before it when
/// `first`, then its result on a fresh one. Gives the id the submit returned and whether the
/// run's end was heard.
fn one_run(
    service: &PrivateService,
    credential: &Credential,
    checkout: &Path,
    key: &str,
    first: bool,
    failed: &mut Vec<String>,
    remains: &mut Vec<String>,
) -> (Option<RunId>, bool) {
    let id = match submit(service, credential, checkout, key, first, remains) {
        Ok(id) => id,
        Err(e) => {
            failed.push(e);
            return (None, false);
        }
    };
    match result(service, credential, id, remains) {
        Ok(reply) => {
            let Reply::RunResult { run } = &reply else {
                failed.push(format!("the result of {id} came as {reply:?}"));
                return (Some(id), false);
            };
            let code = protocol::exit_code(&reply);
            println!("serve-fixture: result {} {} exit {code}", run.id, run.state);
            if run.state != State::Ok || code != 0 {
                failed.push(format!("{id} ended {} with exit {code}", run.state));
            }
            (Some(id), run.state.is_finished())
        }
        Err(e) => {
            failed.push(e);
            (Some(id), false)
        }
    }
}

/// Run `id`'s own checks, once its owner is joined or asked to end: one start, its record
/// ([`check_record`]) with its child's reap recorded, and the fixture's own [`COMPILING`] line in
/// its output tail, which is printed.
fn check_run(
    service: &PrivateService,
    runner: &CountingRunner,
    slots: &dyn Slots,
    receipts: &Receipts,
    id: RunId,
    failed: &mut Vec<String>,
    remains: &mut Vec<String>,
) {
    let starts = runner.starts(id);
    println!("serve-fixture: starts {starts}");
    if starts != 1 {
        failed.push(format!(
            "the scheduler handed {id} to the runner {starts} times, not once"
        ));
    }
    match service.run_meta(id) {
        Ok(Some(meta)) => {
            check_record(&meta, slots, failed, remains);
            if let Some(pid) = meta.child_pid
                && !receipts.has_reap(&id.to_string(), pid)
            {
                remains.push(format!("the child {pid} of {id} has no reap record"));
            }
        }
        Ok(None) => remains.push(format!("the store has no record of {id}")),
        Err(e) => remains.push(format!("the record of {id} cannot be read: {e:#}")),
    }
    match output_tail(&service.output_path(id)) {
        Ok(lines) => {
            for line in &lines {
                println!("serve-fixture: | {line}");
            }
            if !lines.iter().any(|line| line.contains(COMPILING)) {
                failed.push(format!(
                    "the output tail of {id} has no \"{COMPILING}\" line"
                ));
            }
        }
        Err(e) => failed.push(e),
    }
}

/// Whether the next run may be submitted: the runs before it passed every check, ended clean and
/// left every child accounted for. Then empties the fixture's target folder `target`, so the next
/// build compiles again.
fn ready_for_next(
    receipts: &Receipts,
    target: &Path,
    failed: &[String],
    remains: &[String],
) -> Result<(), String> {
    if !failed.is_empty() || !remains.is_empty() {
        return Err("the run before it did not pass or did not end clean".into());
    }
    let open = receipts.unresolved();
    if !open.is_empty() {
        return Err(format!("a child is not accounted for: {}", open.join("; ")));
    }
    empty_folder(target).map_err(|e| {
        format!(
            "the fixture's target folder {} cannot be emptied: {e}",
            target.display()
        )
    })
}

/// Removes everything in `dir` and keeps `dir` itself. A link, there or below, is removed as a
/// link and never followed; `dir` must be a folder, not a link to one.
fn empty_folder(dir: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(dir)?.is_dir() {
        return Err(io::Error::other(format!(
            "{} is not a folder",
            dir.display()
        )));
    }
    // Listed whole before any removal: a listing may skip entries removed while it runs.
    let paths = fs::read_dir(dir)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    for path in paths {
        if fs::symlink_metadata(&path)?.is_dir() {
            // A build may leave a read-only folder; the walk follows no link.
            make_writable(&path)?;
            fs::remove_dir_all(&path)?;
        } else {
            fs::remove_file(&path)?;
        }
    }
    if fs::read_dir(dir)?.next().is_some() {
        return Err(io::Error::other(format!(
            "{} still holds entries after emptying",
            dir.display()
        )));
    }
    Ok(())
}

/// A failure before the service started. It is [`Ending::NotStarted`], which removes the folders,
/// only while the receipts account for every child; any child they leave unresolved may still run
/// in the fresh folder, so the ending is [`Ending::Uncertain`] and the folders are kept.
fn before_start(why: String, receipts: &Receipts) -> Ending {
    let open = receipts.unresolved();
    if open.is_empty() {
        Ending::NotStarted(why)
    } else {
        Ending::Uncertain(format!("{why}; and {}", open.join("; ")))
    }
}

/// On a private connection of its own: when `first`, a list, whose reply means the service
/// answers; then the submit of `key`, which must queue a new run. The connection is closed and
/// its thread joined either way.
fn submit(
    service: &PrivateService,
    credential: &Credential,
    checkout: &Path,
    key: &str,
    first: bool,
    remains: &mut Vec<String>,
) -> Result<RunId, String> {
    let (mut client, conn) = connect(service, remains)?;
    let submitted = (|| {
        if first {
            match client.call(&Op::List {
                credential: credential.clone(),
            }) {
                Ok(Reply::List { .. }) => println!("serve-fixture: ready"),
                Ok(other) => {
                    return Err(format!(
                        "the private service answered a list with {other:?}"
                    ));
                }
                Err(e) => {
                    return Err(format!("the private service did not answer a list: {e}"));
                }
            }
        }
        let op = Op::Submit {
            credential: credential.clone(),
            holder: HOLDER.into(),
            key: key.into(),
            checkout: checkout.to_path_buf(),
            argv: ARGV.iter().map(|a| a.to_string()).collect(),
            env: BTreeMap::new(),
        };
        match client.call(&op) {
            Ok(Reply::Submitted {
                id, dedup: false, ..
            }) => {
                println!("serve-fixture: submitted {id}");
                Ok(id)
            }
            Ok(other) => Err(format!("the submit of {key} was not queued: {other:?}")),
            Err(e) => Err(format!("the submit of {key} had no reply: {e}")),
        }
    })();
    close(client, conn, remains);
    submitted
}

/// On a fresh private connection, with no second submit: a wait on `id` to its end, then its
/// result. The connection is closed and its thread joined either way.
fn result(
    service: &PrivateService,
    credential: &Credential,
    id: RunId,
    remains: &mut Vec<String>,
) -> Result<Reply, String> {
    let (mut client, conn) = connect(service, remains)?;
    let read = (|| {
        let end = client
            .wait(credential, id, Some(WAIT_SECS), |progress| {
                if let Reply::Waiting { id, state, hold } = progress {
                    match hold {
                        Some(hold) => eprintln!("serve-fixture: {id} {state}: {hold}"),
                        None => eprintln!("serve-fixture: {id} {state}"),
                    }
                }
            })
            .map_err(|e| format!("the wait on {id} had no end: {e}"))?;
        if !matches!(end, Reply::End { .. }) {
            return Err(format!("the wait on {id} ended with {end:?}"));
        }
        match client.call(&Op::RunResult {
            credential: credential.clone(),
            id,
        }) {
            Ok(reply @ Reply::RunResult { .. }) => Ok(reply),
            Ok(other) => Err(format!("the result of {id} came as {other:?}")),
            Err(e) => Err(format!("the result of {id} had no reply: {e}")),
        }
    })();
    close(client, conn, remains);
    read
}

/// One end of a fresh socket pair served by `service`, past the hello, and the thread serving the
/// other end.
fn connect(
    service: &PrivateService,
    remains: &mut Vec<String>,
) -> Result<(Client, JoinHandle<()>), String> {
    let (served, ours) =
        UnixStream::pair().map_err(|e| format!("cannot make a socket pair: {e}"))?;
    let conn = service
        .serve_stream(served)
        .map_err(|e| format!("cannot start a connection thread: {e}"))?;
    match Client::over(ours) {
        Ok(client) => match client.set_read_timeout(Some(READ_LIMIT)) {
            Ok(()) => Ok((client, conn)),
            Err(e) => {
                close(client, conn, remains);
                Err(format!("cannot bound a reply's read: {e}"))
            }
        },
        // The client's end is gone with the error, so the thread sees the close.
        Err(e) => {
            join_conn(conn, remains);
            Err(format!("the private service did not take the hello: {e}"))
        }
    }
}

/// Closes this side of a private connection, then joins the thread serving the other side.
fn close(client: Client, conn: JoinHandle<()>, remains: &mut Vec<String>) {
    drop(client);
    join_conn(conn, remains);
}

fn join_conn(conn: JoinHandle<()>, remains: &mut Vec<String>) {
    if let Err(e) = join_within(conn, CONN_JOIN_LIMIT) {
        remains.push(format!("a connection thread {e}"));
    }
}

/// Joins `handle` once it has ended, waiting at most `limit`.
fn join_within(handle: JoinHandle<()>, limit: Duration) -> Result<(), String> {
    let deadline = Instant::now() + limit;
    while !handle.is_finished() {
        if Instant::now() >= deadline {
            return Err(format!("did not end within {}s", limit.as_secs()));
        }
        thread::sleep(Duration::from_millis(10));
    }
    handle.join().map_err(|_| "panicked".to_string())
}

/// The run's record: its child was recorded, and its slot claim is recorded free with the lock no
/// longer carrying its line. A claim kept, a slot named with no recorded release (as the service
/// itself counts it held), or a lock not read goes to `remains`.
fn check_record(
    meta: &Meta,
    slots: &dyn Slots,
    failed: &mut Vec<String>,
    remains: &mut Vec<String>,
) {
    let id = meta.id;
    if meta.child_pid.is_none() {
        failed.push(format!("the record of {id} names no child"));
    }
    let slot = meta.slot.as_deref().map_or_else(
        || "of unknown place".to_string(),
        |s| s.display().to_string(),
    );
    if meta.lock_open() || (meta.slot.is_some() && meta.lock_released_at.is_none()) {
        let why = meta
            .held
            .as_deref()
            .unwrap_or("its release is not recorded");
        remains.push(format!("the slot {slot} keeps the claim of {id}: {why}"));
        return;
    }
    match (&meta.slot, &meta.lock_line) {
        (Some(dir), Some(line)) => match slots.holds(dir, line) {
            Ok(false) => {}
            Ok(true) => remains.push(format!("the lock {slot} still carries the line of {id}")),
            Err(e) => remains.push(format!("the lock {slot} cannot be read: {e}")),
        },
        (Some(_), None) => remains.push(format!(
            "the lock {slot} cannot be checked: the record of {id} has no lock line"
        )),
        (None, _) => {}
    }
}

/// The last lines of the output at `path`, at most [`OUTPUT_TAIL_LINES`] from its last
/// [`OUTPUT_TAIL_BYTES`], with control characters shown as `?`.
fn output_tail(path: &Path) -> Result<Vec<String>, String> {
    let read = |e: io::Error| format!("cannot read the output {}: {e}", path.display());
    let mut file = File::open(path).map_err(read)?;
    let len = file.metadata().map_err(read)?.len();
    let start = len.saturating_sub(OUTPUT_TAIL_BYTES);
    file.seek(SeekFrom::Start(start)).map_err(read)?;
    let mut bytes = Vec::new();
    file.take(OUTPUT_TAIL_BYTES)
        .read_to_end(&mut bytes)
        .map_err(read)?;
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<&str> = text.lines().collect();
    // A tail that starts inside the file starts inside a line.
    if start > 0 && !lines.is_empty() {
        lines.remove(0);
    }
    let skip = lines.len().saturating_sub(OUTPUT_TAIL_LINES);
    Ok(lines[skip..]
        .iter()
        .map(|line| {
            line.chars()
                .map(|c| if c.is_control() && c != '\t' { '?' } else { c })
                .collect()
        })
        .collect())
}

/// Says how the demo ended, removes what may go, and gives the exit code.
fn finish(ending: Ending, kept: Kept) -> i32 {
    let fresh = kept.places.fresh.display().to_string();
    match ending {
        Ending::NotStarted(why) => {
            eprintln!("serve-fixture: failed before the service started: {why}");
            match remove_made(&kept, true) {
                Ok(()) => eprintln!("serve-fixture: removed {fresh}; no run existed"),
                Err(e) => eprintln!("serve-fixture: kept {fresh}: {e}"),
            }
            exit::ERROR
        }
        Ending::Uncertain(why) => {
            eprintln!("serve-fixture: failed before the service started: {why}");
            eprintln!(
                "serve-fixture: kept {fresh}{}, since the child named above may still run in it. \
                 Leave the folders as they are, and tell orch that child's pid, pgid and start \
                 time and this folder's path",
                built_too(&kept)
            );
            exit::ERROR
        }
        Ending::Stopped { failed } if kept.remains.is_empty() => {
            if failed.is_empty() {
                return match remove_made(&kept, true) {
                    Ok(()) => {
                        println!("serve-fixture: stopped");
                        0
                    }
                    Err(e) => {
                        eprintln!(
                            "serve-fixture: both runs passed and the service stopped, but {e}"
                        );
                        exit::ERROR
                    }
                };
            }
            for why in &failed {
                eprintln!("serve-fixture: failed: {why}");
            }
            if let Err(e) = remove_made(&kept, false) {
                eprintln!("serve-fixture: {e}");
            }
            eprintln!(
                "serve-fixture: kept {fresh} as the failed run's evidence; nothing of either run \
                 is live and neither holds a slot; remove the folder when done"
            );
            exit::ERROR
        }
        Ending::Stopped { failed } => {
            for why in &failed {
                eprintln!("serve-fixture: failed: {why}");
            }
            for what in &kept.remains {
                eprintln!("serve-fixture: remains: {what}");
            }
            let build = built_too(&kept);
            eprintln!(
                "serve-fixture: kept {fresh}{build}, since the stop is not confirmed. Leave the \
                 lock and these folders as they are, and tell orch each run ID printed after \
                 \"submitted\" (and any listed under \"remains\") and this folder's path: only \
                 orch releases a shared builder lock by hand, once the exact run, its child and \
                 its end are proved"
            );
            exit::ERROR
        }
    }
}

/// Names the build folder after the fresh folder when this demo made it, for a kept ending.
fn built_too(kept: &Kept) -> String {
    if kept.build_folder_made {
        format!(
            " and the build folder {}",
            kept.places.build_folder.display()
        )
    } else {
        String::new()
    }
}

/// Removes the build folder this demo made, which nothing writes, and the fresh folder too when
/// `with_fresh`.
fn remove_made(kept: &Kept, with_fresh: bool) -> Result<(), String> {
    let mut errors = Vec::new();
    if kept.build_folder_made {
        let folder = &kept.places.build_folder;
        if let Err(e) = fs::remove_dir(folder) {
            errors.push(format!(
                "the build folder {} cannot be removed: {e}",
                folder.display()
            ));
        }
    }
    if with_fresh {
        let fresh = &kept.places.fresh;
        // The fixture leaves read-only folders; the walk follows no link.
        let removed = make_writable(fresh).and_then(|()| fs::remove_dir_all(fresh));
        if let Err(e) = removed {
            errors.push(format!("{} cannot be removed: {e}", fresh.display()));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

/// Gives the owner every right on each folder under `dir`, never through a link.
fn make_writable(dir: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(dir)?;
    if !meta.is_dir() {
        return Ok(());
    }
    fs::set_permissions(
        dir,
        fs::Permissions::from_mode(meta.permissions().mode() | 0o700),
    )?;
    for entry in fs::read_dir(dir)? {
        make_writable(&entry?.path())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good() -> String {
        format!(
            "state_root = \"/srv/state\"\n\
             lock_root = \"/Volumes/HyllaBuild/locks\"\n\
             disk = \"/Volumes/HyllaBuild\"\n\
             floor_gib = 25\n\
             gate_marker = \"/Volumes/HyllaGate/gate-e2e-running\"\n\
             fixture_rustc = \"/opt/tc/bin/rustc\"\n\
             fixture_rustc_sha256 = \"{}\"\n\
             fixture_cargo_sha256 = \"{}\"\n\
             receipt_dir = \"/Volumes/HyllaBuild/hq-serve-fixture-0123456789abcdef/receipts\"\n\
             run_correlation = \"0123456789abcdef\"\n",
            "a".repeat(64),
            "b".repeat(64)
        )
    }

    #[test]
    fn a_complete_config_parses_to_its_values() {
        let config = DemoConfig::parse(&good()).unwrap();
        assert_eq!(config.state_root, PathBuf::from("/srv/state"));
        assert_eq!(config.lock_root, PathBuf::from("/Volumes/HyllaBuild/locks"));
        assert_eq!(config.disk, PathBuf::from("/Volumes/HyllaBuild"));
        assert_eq!(config.floor_gib, 25);
        assert_eq!(config.fixture_rustc, PathBuf::from("/opt/tc/bin/rustc"));
        assert_eq!(config.fixture_cargo_sha256, "b".repeat(64));
    }

    #[test]
    fn each_service_key_is_refused_by_name() {
        for (key, text) in [
            ("holders", "[holders]\ndemo = \"/srv/lanes/wt-demo\"\n"),
            ("notices", "[notices.demo]\nsession = \"s\"\ncard = \"c\"\n"),
            ("state_dir", "state_dir = \"/srv/state/q\"\n"),
            ("path", "path = \"/usr/bin\"\n"),
            ("git_common_dir", "git_common_dir = \"/srv/repo\"\n"),
        ] {
            let err = DemoConfig::parse(&format!("{}{text}", good())).unwrap_err();
            assert!(
                err.contains(&format!("`{key}`")) && err.contains("service's config"),
                "{key}: {err}"
            );
        }
        assert!(SERVICE_KEYS.iter().all(|key| !KEYS.contains(key)));
    }

    #[test]
    fn an_unknown_key_is_refused_by_name() {
        for (key, text) in [
            ("checkouts", "[checkouts]\ndemo = \"/srv/lanes/wt-demo\"\n"),
            ("holder", "holder = \"demo\"\n"),
            ("socket", "socket = \"/srv/sock\"\n"),
        ] {
            let err = DemoConfig::parse(&format!("{}{text}", good())).unwrap_err();
            assert!(
                err.contains(&format!("`{key}`")) && err.contains("not a serve-fixture key"),
                "{key}: {err}"
            );
        }
    }

    #[test]
    fn every_key_is_required() {
        for key in KEYS {
            let text: String = good()
                .lines()
                .filter(|line| !line.starts_with(&format!("{key} = ")))
                .map(|line| format!("{line}\n"))
                .collect();
            let err = DemoConfig::parse(&text).unwrap_err();
            assert!(err.contains(key), "{key}: {err}");
        }
    }

    #[test]
    fn a_relative_path_a_tool_home_or_a_malformed_digest_is_refused() {
        let cases = [
            (
                "state_root = \"/srv/state\"",
                "state_root = \"srv/state\"",
                "state_root",
            ),
            (
                "disk = \"/Volumes/HyllaBuild\"",
                "disk = \"/Volumes/../x\"",
                "disk",
            ),
            (
                "fixture_rustc = \"/opt/tc/bin/rustc\"",
                "fixture_rustc = \"/Users/u/.cargo/bin/rustc\"",
                "fixture_rustc",
            ),
        ];
        for (from, to, key) in cases {
            let err = DemoConfig::parse(&good().replacen(from, to, 1)).unwrap_err();
            assert!(err.contains(&format!("`{key}`")), "{to}: {err}");
        }
        let text = good().replacen(&"a".repeat(64), &"A".repeat(64), 1);
        let err = DemoConfig::parse(&text).unwrap_err();
        assert!(err.contains("`fixture_rustc_sha256`"), "{err}");
    }

    #[test]
    fn the_issuer_accepts_its_one_credential_and_refuses_any_other() {
        let (issuer, credential) = DemoIssuer::mint().unwrap();
        assert_eq!(
            issuer.verify(&credential).unwrap(),
            Principal {
                session_id: SESSION.into(),
                holder: HOLDER.into(),
                grant: None,
            }
        );
        let (_, other) = DemoIssuer::mint().unwrap();
        assert_ne!(other, credential);
        assert!(issuer.verify(&other).is_err());
        assert!(issuer.verify(&Credential::new("made-up")).is_err());
        let shown = format!("{credential:?}");
        assert!(!shown.contains(credential.expose()), "{shown}");
    }

    #[test]
    fn a_fresh_folder_is_owner_only_under_its_root_and_never_reused() {
        let root = tempfile::tempdir().unwrap();
        let first = fresh_folder(root.path()).unwrap();
        let second = fresh_folder(root.path()).unwrap();
        assert_ne!(first, second);
        for fresh in [&first, &second] {
            assert_eq!(fresh.parent(), Some(root.path()));
            let name = fresh.file_name().unwrap().to_string_lossy().into_owned();
            assert!(name.starts_with(FRESH_PREFIX), "{name}");
            let mode = fs::metadata(fresh).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "{}", fresh.display());
            assert_eq!(fs::read_dir(fresh).unwrap().count(), 0);
        }
    }

    #[test]
    fn the_worktree_and_its_build_folder_take_the_fresh_folders_name() {
        let places = Places::new(
            Path::new("/srv/state/hq-demo-ab12"),
            Path::new("/Volumes/V"),
        );
        assert_eq!(
            places.lane,
            PathBuf::from("/srv/state/hq-demo-ab12/lanes/hq-demo-ab12")
        );
        assert_eq!(
            places.build_folder,
            PathBuf::from("/Volumes/V/hylla-build-hq-demo-ab12")
        );
        // The worktree's cargo config is no ancestor of the fixture's run folder.
        assert!(!places.run.starts_with(&places.lane));
        assert!(
            places
                .admin
                .starts_with(places.main.join(".git").join("worktrees"))
        );
    }
    #[test]
    fn a_run_correlation_that_is_not_16_lowercase_hex_digits_is_refused() {
        for bad in [
            "0123456789abcde",
            "0123456789abcdef0",
            "0123456789ABCDEF",
            "0123456789abcdeg",
        ] {
            let text = good().replacen("0123456789abcdef\"\n", &format!("{bad}\"\n"), 1);
            let err = DemoConfig::parse(&text).unwrap_err();
            assert!(err.contains("`run_correlation`"), "{bad}: {err}");
        }
        assert_eq!(
            DemoConfig::parse(&good()).unwrap().run_correlation,
            "0123456789abcdef"
        );
    }

    fn child(what: &str, pid: i32) -> ChildStart {
        ChildStart {
            what: what.into(),
            pid,
            pgid: Some(pid),
            start_time: Some(1_800_000_000_000_000),
        }
    }

    fn reap(child: &ChildStart, exit: Option<i32>, group_empty: Option<bool>) -> ChildReap {
        ChildReap {
            child: child.clone(),
            exit,
            signal: None,
            raw_status: None,
            group_empty,
        }
    }

    #[test]
    fn each_child_record_is_published_whole_with_the_correlation_and_never_written_over() {
        let dir = tempfile::tempdir().unwrap();
        let receipts = Receipts::new(dir.path().to_path_buf(), "0123456789abcdef".into());
        let probe = child("rustc -vV", 41);
        receipts.started(&probe).unwrap();
        receipts.reaped(&reap(&probe, Some(0), Some(true))).unwrap();
        assert!(
            receipts.unresolved().is_empty(),
            "{:?}",
            receipts.unresolved()
        );
        let mut names: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["child-0001-start.json", "child-0002-reap.json"]);
        let start: Value =
            serde_json::from_slice(&fs::read(dir.path().join(&names[0])).unwrap()).unwrap();
        assert_eq!(start["record"], "child-start");
        assert_eq!(start["correlation"], "0123456789abcdef");
        assert_eq!(
            (start["pid"].as_i64(), start["pgid"].as_i64()),
            (Some(41), Some(41))
        );
        let reaped: Value =
            serde_json::from_slice(&fs::read(dir.path().join(&names[1])).unwrap()).unwrap();
        assert_eq!(reaped["record"], "child-reap");
        assert_eq!(reaped["exit"], 0);
        assert_eq!(reaped["group_empty"], true);
        let again = publish_new(dir.path(), &names[0], b"{}").unwrap_err();
        assert!(again.contains("already exists"), "{again}");
        assert_eq!(
            fs::read(dir.path().join(&names[0])).unwrap(),
            serde_json::to_vec(&start).unwrap()
        );
    }

    #[test]
    fn a_child_with_no_reap_a_reap_that_is_no_exit_or_a_group_not_read_empty_is_unresolved() {
        let dir = tempfile::tempdir().unwrap();
        let receipts = Receipts::new(dir.path().to_path_buf(), "0123456789abcdef".into());
        let unreaped = child("cargo generate-lockfile", 51);
        let killed = child("rustc -V", 52);
        let unread = child("r1", 53);
        for started in [&unreaped, &killed, &unread] {
            receipts.started(started).unwrap();
        }
        receipts.reaped(&reap(&killed, None, Some(true))).unwrap();
        receipts.reaped(&reap(&unread, Some(0), None)).unwrap();
        let open = receipts.unresolved();
        assert_eq!(open.len(), 3, "{open:?}");
        assert!(
            open[0].contains("pid 51") && open[0].contains("no reap"),
            "{open:?}"
        );
        assert!(
            open[1].contains("pid 52") && open[1].contains("not an exit"),
            "{open:?}"
        );
        assert!(
            open[2].contains("pid 53") && open[2].contains("could not be read"),
            "{open:?}"
        );
        assert!(!receipts.has_reap("cargo generate-lockfile", 51));
        assert!(receipts.has_reap("r1", 53));
    }

    #[test]
    fn a_record_that_cannot_be_published_leaves_the_child_unresolved() {
        let dir = tempfile::tempdir().unwrap();
        let receipts = Receipts::new(dir.path().join("missing"), "0123456789abcdef".into());
        let probe = child("rustc -vV", 61);
        assert!(receipts.started(&probe).is_err());
        assert!(receipts.reaped(&reap(&probe, Some(0), Some(true))).is_err());
        let open = receipts.unresolved();
        assert!(open.iter().any(|why| why.contains("pid 61")), "{open:?}");
        assert_eq!(open.len(), 2, "{open:?}");
    }

    #[test]
    fn a_reap_that_was_not_an_exit_publishes_its_signal_and_raw_status_and_stays_unresolved() {
        let dir = tempfile::tempdir().unwrap();
        let receipts = Receipts::new(dir.path().to_path_buf(), "0123456789abcdef".into());
        let probe = child("rustc -V", 71);
        receipts.started(&probe).unwrap();
        let killed = ChildReap {
            signal: Some(9),
            raw_status: Some(9),
            ..reap(&probe, None, Some(true))
        };
        receipts.reaped(&killed).unwrap();
        let open = receipts.unresolved();
        assert_eq!(open.len(), 1, "{open:?}");
        assert!(
            open[0].contains("not an exit (signal 9, raw wait status 9)"),
            "{open:?}"
        );
        let path = dir.path().join("child-0002-reap.json");
        let reaped: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(reaped["exit"], Value::Null);
        assert_eq!(reaped["signal"], 9);
        assert_eq!(reaped["raw_status"], 9);
    }

    /// A demo's folders in `root`: a fresh folder with a file in it, and no build folder made.
    fn kept_in(root: &Path) -> Kept {
        let fresh = fresh_folder(root).unwrap();
        fs::write(fresh.join("left"), b"x").unwrap();
        Kept {
            places: Places::new(&fresh, root),
            build_folder_made: false,
            remains: Vec::new(),
        }
    }

    #[test]
    fn a_failure_before_the_start_with_an_unresolved_child_keeps_the_folders() {
        let root = tempfile::tempdir().unwrap();
        let receipt_dir = tempfile::tempdir().unwrap();
        let receipts = Receipts::new(receipt_dir.path().to_path_buf(), "0123456789abcdef".into());
        // A probe started and never reaped, then a later step fails as not started.
        receipts.started(&child("rustc -V", 81)).unwrap();
        let ending = before_start("cannot mint the credential: no entropy".into(), &receipts);
        let Ending::Uncertain(why) = &ending else {
            panic!("an unresolved child still ended not started");
        };
        assert!(why.contains("cannot mint the credential"), "{why}");
        assert!(why.contains("pid 81") && why.contains("no reap"), "{why}");
        let kept = kept_in(root.path());
        let fresh = kept.places.fresh.clone();
        assert_eq!(finish(ending, kept), exit::ERROR);
        assert!(fresh.join("left").exists(), "the fresh folder was removed");

        // Control: with every child accounted for, the same failure removes the folders.
        let resolved = Receipts::new(receipt_dir.path().join("none"), "0123456789abcdef".into());
        let ending = before_start("cannot mint the credential: no entropy".into(), &resolved);
        assert!(matches!(ending, Ending::NotStarted(_)));
        let kept = kept_in(root.path());
        let fresh = kept.places.fresh.clone();
        assert_eq!(finish(ending, kept), exit::ERROR);
        assert!(
            !fresh.exists(),
            "a failure with no child left kept the fresh folder"
        );
    }

    /// Gives a temp folder's tree its write bits back when dropped, so a failed test whose tree
    /// holds read-only folders still leaves nothing behind.
    struct Writable(tempfile::TempDir);

    impl Drop for Writable {
        fn drop(&mut self) {
            let _ = make_writable(self.0.path());
        }
    }

    /// A target folder holding one file, in a fresh temp folder.
    fn target_with_a_file() -> (Writable, PathBuf) {
        let root = Writable(tempfile::tempdir().unwrap());
        let target = root.0.path().join("target");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("built"), b"built").unwrap();
        (root, target)
    }

    #[test]
    fn the_next_run_waits_for_a_clean_end_and_its_target_is_untouched_until_then() {
        let (root, target) = target_with_a_file();
        let receipts = Receipts::new(root.0.path().to_path_buf(), "0123456789abcdef".into());
        let why = ready_for_next(
            &receipts,
            &target,
            &["r1 ended failed with exit 1".into()],
            &[],
        )
        .unwrap_err();
        assert!(why.contains("did not pass"), "{why}");
        let why = ready_for_next(
            &receipts,
            &target,
            &[],
            &["a fixture run may still be live".into()],
        )
        .unwrap_err();
        assert!(why.contains("did not end clean"), "{why}");
        assert_eq!(fs::read(target.join("built")).unwrap(), b"built");

        receipts
            .started(&ChildStart {
                what: "r1".into(),
                pid: 4242,
                pgid: Some(4242),
                start_time: Some(1),
            })
            .unwrap();
        let why = ready_for_next(&receipts, &target, &[], &[]).unwrap_err();
        assert!(why.contains("not accounted for"), "{why}");
        assert_eq!(fs::read(target.join("built")).unwrap(), b"built");
    }

    #[test]
    fn the_next_run_after_a_clean_end_finds_its_target_empty() {
        let (root, target) = target_with_a_file();
        let receipts = Receipts::new(root.0.path().to_path_buf(), "0123456789abcdef".into());
        ready_for_next(&receipts, &target, &[], &[]).unwrap();
        assert!(fs::symlink_metadata(&target).unwrap().is_dir());
        assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
    }

    #[test]
    fn emptying_keeps_the_folder_removes_links_as_links_and_refuses_a_link_to_a_folder() {
        let root = Writable(tempfile::tempdir().unwrap());
        let root = &root.0;
        let target = root.path().join("target");
        let outside = root.path().join("outside");
        fs::create_dir_all(target.join("debug/deps")).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(target.join(".rustc_info.json"), b"{}").unwrap();
        fs::write(target.join("debug/deps/libhq.rlib"), b"lib").unwrap();
        fs::write(outside.join("keep"), b"keep").unwrap();
        std::os::unix::fs::symlink(&outside, target.join("link")).unwrap();
        fs::set_permissions(target.join("debug/deps"), fs::Permissions::from_mode(0o500)).unwrap();
        fs::set_permissions(target.join("debug"), fs::Permissions::from_mode(0o500)).unwrap();

        empty_folder(&target).unwrap();
        assert!(fs::symlink_metadata(&target).unwrap().is_dir());
        assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
        assert_eq!(fs::read(outside.join("keep")).unwrap(), b"keep");

        let linked = root.path().join("linked");
        std::os::unix::fs::symlink(&outside, &linked).unwrap();
        let refused = empty_folder(&linked).unwrap_err();
        assert!(refused.to_string().contains("is not a folder"), "{refused}");
        assert_eq!(fs::read(outside.join("keep")).unwrap(), b"keep");
    }
}
