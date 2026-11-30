//! **Fixture proof only.** The heavy queue service with the fixture runner and the production
//! lock-folder slots ([`LockSlots`]) under an owned lock root, building the dependency-free
//! `hq-fixture` package with the pinned cargo under the deny-default profile. Every folder is a
//! temporary one the test owns: the fixture `ROOT` (with a level between it and `RUN`, so the
//! ancestor config test plants only in an owned folder), the service state and the lock root.
//! Nothing touches the build volume, the home folder or the board. The slots read the owned volume
//! through a probe that reports it mounted with room to spare, so the host's free space and mounts
//! never decide a job; the slots' own tests cover the floor and the mount. No agent checkout code
//! runs, and nothing here shows
//! same-user immutability, production identity or a Ghostty speedup.
//!
//! The pinned rustc is `HQ_FIXTURE_RUSTC`: the exact installed 1.99.0 toolchain's `bin/rustc`,
//! never a rustup proxy, never searched for. It may lie inside one installed toolchain,
//! `.rustup/toolchains/<name>`, a read-only compiler distribution, but in no other part of a rustup
//! home and in no Cargo home. These tests are required: with it unset each one fails and says why.
//! No default test run selects this target (`test = false`); the heavy queue's verification steps
//! in `xtask/src/heavy_queue/mod.rs` run it by name after their preflight.
//! It reaches the fixture only through the parsed service config's `fixture_rustc`
//! key, the route the service takes; the fixture refuses any toolchain that is not 1.99.0. The
//! reviewed digests come from `HQ_FIXTURE_RUSTC_SHA256` and `HQ_FIXTURE_CARGO_SHA256` when set,
//! else the test computes them from the binaries it chose (the pinned rustc, and `bin/cargo` in
//! that rustc's canonical sysroot, which is the cargo the fixture pins), so it is then its own
//! reviewer and shows only that the digest route works, not that a person reviewed the bytes. A wrong
//! digest in the config makes no job.
//!
//! When a teardown finds a run that may not have ended (a failed join, an output reader whose pipe
//! never closed, or a run that ended without proof that nothing of it still runs), it keeps
//! `ROOT` and the state folder on disk and prints their paths, since a child may still use them.
//!
//! The runner rechecks the job's inputs (Cargo config files, the pinned binaries' reviewed
//! digests, the package's digests) at every dispatch, before any spawn, so a planted config fails
//! the run with spawn not attempted: the run starts no child, and its slot is freed once for the
//! next job, which starts once. The profile's own config denies are shown by running the build
//! under it directly, and that test says on stderr which branch it saw.
#![cfg(target_os = "macos")]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::Value;
use tempfile::TempDir;
use xtask::heavy_queue::Config;
use xtask::heavy_queue::config::{personal_tool_state_in, valid_sha256};
use xtask::heavy_queue::fixture_runner::{
    CHECK_CARGO_CONFIG, FixtureJob, FixtureRunner, Layout, Tool, check_digest, is_uncertain,
    sha256_file,
};
use xtask::heavy_queue::identity::{Credential, Issuer};
use xtask::heavy_queue::lock_slots::{LockSlots, Probe};
use xtask::heavy_queue::protocol::{self, Client, Op, Reply};
use xtask::heavy_queue::request::{Facts, JobEnv, JobsCap, Request};
use xtask::heavy_queue::service::{
    self, FactsReader, Hold, Parts, Runner, Service, Slots, TakeError,
};
use xtask::heavy_queue::store::{RunId, State};
use xtask::heavy_run::{self, HOLDER_FILE};

#[path = "support/heavy_issuer.rs"]
#[allow(dead_code)]
mod heavy_issuer;
use heavy_issuer::{NoGrants, TestIssuer};

/// What a submit names; the fixture runner runs its own job whatever the request says.
const CHECK: &[&str] = &["cargo", "check", "--locked", "-p", "xtask"];
/// The longest one fixture build may take before the test fails.
const BUILD_LIMIT_SECS: u64 = 120;
const READ_LIMIT: Duration = Duration::from_secs(150);
const JOIN_LIMIT: Duration = Duration::from_secs(30);
/// The fixture source's message when a planted config was read.
const PLANTED: &str = "hq-fixture: a planted cargo config was read";
/// The fixed end reason of a run whose runner attempted no spawn; the
/// `start-spawn-not-attempted` audit line keeps the runner's own.
const SPAWN_NOT_ATTEMPTED: &str = "spawn not attempted: the operator's audit log has the detail";

/// The variable that names the pinned rustc.
const RUSTC_VAR: &str = "HQ_FIXTURE_RUSTC";

/// The pinned rustc `HQ_FIXTURE_RUSTC` names, made canonical before it is checked or run:
/// required, never searched for. It lies in no Cargo home and in no part of a rustup home but one
/// installed toolchain.
fn pinned_rustc() -> PathBuf {
    let rustc = PathBuf::from(std::env::var_os(RUSTC_VAR).unwrap_or_else(|| {
        panic!(
            "{RUSTC_VAR} is not set: name the exact installed 1.99.0 toolchain's bin/rustc \
             (no rustup proxy); these fixture tests are required and never pass without it"
        )
    }));
    if let Some(home) = personal_tool_state_in(&rustc) {
        panic!(
            "{RUSTC_VAR} {} lies in a {home} folder outside one installed toolchain; name the \
             toolchain's own bin/rustc, never a proxy",
            rustc.display()
        );
    }
    let rustc = rustc
        .canonicalize()
        .unwrap_or_else(|e| panic!("{RUSTC_VAR} {} cannot be resolved: {e}", rustc.display()));
    if let Some(home) = personal_tool_state_in(&rustc) {
        panic!(
            "{RUSTC_VAR} {} lies in a {home} folder outside one installed toolchain; name the \
             toolchain's own bin/rustc, never a proxy",
            rustc.display()
        );
    }
    rustc
}

/// The cargo the fixture pins: `bin/cargo` in the pinned rustc's canonical sysroot. The rustc
/// runs for its sysroot only once its bytes give the reviewed rustc digest.
fn pinned_cargo() -> &'static Path {
    static CARGO: OnceLock<PathBuf> = OnceLock::new();
    CARGO.get_or_init(|| {
        let rustc = pinned_rustc();
        check_digest(&rustc, &reviewed_rustc()).unwrap_or_else(|e| panic!("{e}"));
        // An owned, empty home: a rustup proxy given in place of a toolchain's rustc then fails
        // rather than reading the operator's rustup home.
        let home = tempfile::tempdir().unwrap();
        let out = Command::new(&rustc)
            .args(["--print", "sysroot"])
            .env_clear()
            .env("HOME", home.path())
            .env("RUSTUP_HOME", home.path().join("rustup"))
            .env("CARGO_HOME", home.path().join("cargo"))
            .output()
            .unwrap_or_else(|e| panic!("cannot run {} --print sysroot: {e}", rustc.display()));
        assert!(
            out.status.success(),
            "{} --print sysroot failed with {}: {}",
            rustc.display(),
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        let sysroot = String::from_utf8(out.stdout).expect("the sysroot path is UTF-8");
        let tc = Path::new(sysroot.trim())
            .canonicalize()
            .unwrap_or_else(|e| panic!("cannot resolve the sysroot {}: {e}", sysroot.trim()));
        if let Some(home) = personal_tool_state_in(&tc) {
            panic!("the sysroot {} lies in a {home} folder", tc.display());
        }
        tc.join("bin").join("cargo")
    })
}

/// The reviewed digest from `var` when set, else the digest of `binary` as it is now, which makes
/// the test its own reviewer.
fn reviewed_digest(var: &str, binary: &Path) -> String {
    match std::env::var(var) {
        Ok(digest) => {
            assert!(
                valid_sha256(&digest),
                "{var} is not 64 lowercase hex digits"
            );
            digest
        }
        Err(_) => sha256_file(binary)
            .unwrap_or_else(|e| panic!("cannot take the digest of {}: {e}", binary.display())),
    }
}

fn reviewed_rustc() -> String {
    reviewed_digest("HQ_FIXTURE_RUSTC_SHA256", &pinned_rustc())
}

/// The reviewed digests of the pinned rustc and cargo.
fn reviewed_digests() -> (String, String) {
    (
        reviewed_rustc(),
        reviewed_digest("HQ_FIXTURE_CARGO_SHA256", pinned_cargo()),
    )
}

/// The service config under the owned folder `base`, with `tables` as its holder and notice
/// tables, the pinned rustc in its `fixture_rustc` key and the reviewed digests beside it.
fn service_config(base: &Path, tables: &str) -> Config {
    let (rustc_sha256, cargo_sha256) = reviewed_digests();
    config_with_digests(base, tables, &rustc_sha256, &cargo_sha256)
}

/// [`service_config`] with the given digests in its `fixture_*_sha256` keys.
fn config_with_digests(
    base: &Path,
    tables: &str,
    rustc_sha256: &str,
    cargo_sha256: &str,
) -> Config {
    let rustc = pinned_rustc();
    let rustc = rustc.to_str().expect("the pinned rustc path is UTF-8");
    assert!(
        !rustc.contains(['"', '\\']),
        "the pinned rustc path {rustc} needs TOML escapes"
    );
    // The state folder is thrown away, so its syncs need not reach the drive.
    service::skip_syncs_for_this_test_process();
    let text = format!(
        "disk = \"{base}/disk\"\n\
         floor_gib = 25\n\
         gate_marker = \"{base}/gate-e2e-running\"\n\
         state_dir = \"{base}/state\"\n\
         path = \"/opt/homebrew/opt/python@3.14/libexec/bin:/usr/bin:/bin\"\n\
         cargo = \"{base}/no-such-cargo\"\n\
         node_bin = \"{base}/no-such-node-bin\"\n\
         fixture_rustc = \"{rustc}\"\n\
         fixture_rustc_sha256 = \"{rustc_sha256}\"\n\
         fixture_cargo_sha256 = \"{cargo_sha256}\"\n\
         ci_jobs = [\"lint\"]\n\n\
         {tables}",
        base = base.display(),
    );
    Config::parse(&text).unwrap()
}

/// An owned, canonical state folder that is not on a volume.
fn state_folder() -> (TempDir, PathBuf) {
    let state = tempfile::tempdir().unwrap();
    let base = state.path().canonicalize().unwrap();
    assert!(
        !base.starts_with("/Volumes"),
        "the state folder {} is on a volume",
        base.display()
    );
    (state, base)
}

/// Writes the package: no dependencies, no build script, and a source that fails to compile under
/// `cfg(planted)`, so a planted config that was read shows in the build's outcome.
fn write_package(layout: &Layout, body: &str) {
    fs::create_dir_all(layout.pkg.join("src")).unwrap();
    fs::write(
        layout.manifest(),
        "[package]\n\
         name = \"hq-fixture\"\n\
         version = \"0.1.0\"\n\
         edition = \"2024\"\n\n\
         [lib]\n\
         path = \"src/lib.rs\"\n\n\
         [lints.rust]\n\
         unexpected_cfgs = { level = \"warn\", check-cfg = [\"cfg(planted)\"] }\n\n\
         [workspace]\n",
    )
    .unwrap();
    fs::write(
        layout.pkg.join("src").join("lib.rs"),
        format!("#[cfg(planted)]\ncompile_error!(\"{PLANTED}\");\n\n{body}"),
    )
    .unwrap();
}

/// The package files the job must leave as they were.
fn package_files(layout: &Layout) -> [PathBuf; 3] {
    [
        layout.manifest(),
        layout.pkg.join("Cargo.lock"),
        layout.pkg.join("src").join("lib.rs"),
    ]
}

/// Fails a test on a preparation error. An uncertain end keeps `tmp` on disk and names it, since
/// the child the error names may still run in it.
fn fail_keeping(tmp: TempDir, what: &str, err: &str) -> ! {
    if is_uncertain(err) {
        let path = tmp.keep();
        panic!("{what}: {err}; kept {} on disk", path.display());
    }
    panic!("{what}: {err}");
}

/// Every path under `root`, without following links.
fn tree(root: &Path) -> BTreeSet<PathBuf> {
    let mut found = BTreeSet::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if fs::symlink_metadata(&path).unwrap().is_dir() {
                todo.push(path.clone());
            }
            found.insert(path);
        }
    }
    found
}

/// The fixture's owned `ROOT`, its pinned toolchain and its locked package.
struct Prepared {
    job: FixtureJob,
    hashes: BTreeMap<PathBuf, String>,
    /// `None` once kept on disk by [`Prepared::keep_root`].
    root: Option<TempDir>,
}

/// The fixture library's one item.
const GOOD_BODY: &str = "pub fn one() -> u32 {\n    1\n}\n";
/// A type error, so the build exits 101.
const BAD_BODY: &str = "pub fn one() -> u32 {\n    \"one\"\n}\n";

impl Prepared {
    /// A fixture with no service beside it; its config comes from a state folder of its own,
    /// returned so it lives as long as the fixture.
    fn alone() -> (Self, TempDir) {
        let (state, base) = state_folder();
        let config = service_config(&base, "[holders]\n\n[notices]\n");
        (Self::with_body(&config, GOOD_BODY), state)
    }

    fn with_body(config: &Config, body: &str) -> Self {
        let tmp = tempfile::Builder::new().prefix("hqfx").tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        assert!(
            !root.starts_with("/Volumes"),
            "ROOT {} is on a volume",
            root.display()
        );
        // One level between ROOT and RUN, owned, for the ancestor config test.
        let run = root.join("a").join("run");
        let mut job = match FixtureJob::from_config(config, &root, &run) {
            Ok(job) => job,
            Err(e) => fail_keeping(tmp, "the fixture cannot be prepared", &e),
        };
        write_package(job.layout(), body);
        if let Err(e) = job.generate_lockfile() {
            fail_keeping(tmp, "the lock file cannot be made", &e);
        }
        let mut hashes = BTreeMap::new();
        for file in package_files(job.layout()) {
            fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
            hashes.insert(file.clone(), sha256_file(&file).unwrap());
        }
        job.record_package()
            .unwrap_or_else(|e| panic!("the package digests cannot be recorded: {e}"));
        Self {
            job,
            hashes,
            root: Some(tmp),
        }
    }

    fn layout(&self) -> &Layout {
        self.job.layout()
    }

    /// Keeps `ROOT` on disk instead of removing it, since a run that did not end may still use
    /// it, and says where it is.
    fn keep_root(&mut self, why: &str) {
        if let Some(root) = self.root.take() {
            let path = root.keep();
            eprintln!("keeping the fixture ROOT {} on disk: {why}", path.display());
        }
    }

    /// The checks after every job: the rlib is there, the package is unchanged, nothing was
    /// written outside, and no new path appeared outside the writable folders.
    fn after_job(&self, before: &BTreeSet<PathBuf>, built: bool) {
        let layout = self.layout();
        let rlib = layout.pkg_target().join("debug").join("libhq_fixture.rlib");
        assert_eq!(rlib.is_file(), built, "{}", rlib.display());
        for (file, hash) in &self.hashes {
            assert_eq!(
                &sha256_file(file).unwrap(),
                hash,
                "{} changed",
                file.display()
            );
        }
        let outside: Vec<_> = fs::read_dir(layout.outside()).unwrap().collect();
        assert!(outside.is_empty(), "{outside:?}");
        let writable = [layout.pkg_target(), layout.tmp(), layout.cargo_home()];
        let new: Vec<PathBuf> = tree(&layout.root)
            .difference(before)
            .filter(|path| !writable.iter().any(|w| path.starts_with(w)))
            .cloned()
            .collect();
        assert!(
            new.is_empty(),
            "new paths outside the writable folders: {new:?}"
        );
    }
}

/// The owned `disk` and `locks` folders read as one mounted device with room to spare, every other
/// folder as the boot disk's.
const OWNED_VOLUME: Probe = Probe {
    free_bytes: |_| Ok(u64::MAX),
    device: |path| {
        Ok(if path.ends_with("disk") || path.ends_with("locks") {
            2
        } else {
            1
        })
    },
};

/// The production slots under an owned lock root, with each take and release recorded with
/// the slot and the exact line. Another holder keeps the second slot for the whole test, so
/// every job takes the first, `dir`.
struct RecordedSlots {
    slots: LockSlots,
    dir: PathBuf,
    events: Mutex<Vec<(&'static str, PathBuf, String)>>,
}

impl RecordedSlots {
    fn events(&self) -> Vec<(&'static str, PathBuf, String)> {
        self.events.lock().unwrap().clone()
    }
}

impl Slots for RecordedSlots {
    fn hold(&self) -> Option<Hold> {
        self.slots.hold()
    }

    fn take(&self, holder: &str) -> Result<Option<(PathBuf, String)>, TakeError> {
        let taken = self.slots.take(holder)?;
        if let Some((slot, line)) = &taken {
            let event = ("take", slot.clone(), line.clone());
            self.events.lock().unwrap().push(event);
        }
        Ok(taken)
    }

    fn release(&self, slot: &Path, line: &str) -> Result<(), String> {
        self.slots.release(slot, line)?;
        let event = ("release", slot.to_path_buf(), line.to_string());
        self.events.lock().unwrap().push(event);
        Ok(())
    }

    fn holds(&self, slot: &Path, line: &str) -> Result<bool, String> {
        self.slots.holds(slot, line)
    }
}

/// Every lane is a worktree with its own build folder.
struct LaneFacts {
    main: PathBuf,
    worktrees: Vec<PathBuf>,
}

impl FactsReader for LaneFacts {
    fn read(&self, config: &Config, request: &Request) -> Facts {
        let checkout = request.checkout.canonicalize().ok();
        let build_folder = checkout.as_ref().and_then(|c| c.file_name()).map(|name| {
            config
                .disk
                .join(format!("hylla-build-{}", name.to_string_lossy()))
        });
        let build_folder_is_dir = build_folder.as_ref().is_some_and(|b| b.is_dir());
        let service_env = vec![("LANG".to_string(), "C".to_string())];
        let job = checkout
            .clone()
            .map(|cwd| JobEnv::new(config, request, cwd, &service_env))
            .ok_or_else(|| "the checkout does not resolve".to_string());
        Facts {
            main_checkout: self.main.clone(),
            checkout,
            worktrees: self.worktrees.clone(),
            gate_marked: false,
            build_folder,
            build_folder_is_dir,
            // No Tauri crate is read, so a Tauri run is denied.
            tauri_crates: Vec::new(),
            config_jobs: Ok(JobsCap {
                jobs: 6,
                from: PathBuf::from(".hylla/cargo-build.toml"),
            }),
            unreadable: Vec::new(),
            service_env,
            job,
            // The harness configures canonical lane paths, so each resolves to itself.
            bound: config
                .holders
                .get(&request.holder)
                .cloned()
                .ok_or_else(|| "is not in the config's [holders]".to_string()),
            holder_unproven: None,
            // The fixture runner starts only its dependency-free fixture job.
            dependency_inputs: Ok(()),
        }
    }
}

// Fields drop in order: the service stops before its folders go.
struct Fixture {
    service: Option<Service>,
    runner: Arc<FixtureRunner>,
    slots: Arc<RecordedSlots>,
    config: Config,
    lanes: BTreeMap<String, PathBuf>,
    creds: BTreeMap<String, Credential>,
    prepared: Prepared,
    /// The service state, with the run output and the lock root; `None` once kept on disk by
    /// [`Fixture::keep_folders`].
    state: Option<TempDir>,
}

impl Fixture {
    fn new() -> Self {
        Self::with_body(GOOD_BODY)
    }

    fn with_body(body: &str) -> Self {
        let (state, base) = state_folder();
        let disk = base.join("disk");
        let main = base.join("main");
        fs::create_dir_all(&main).unwrap();
        let locks = base.join("locks");
        fs::create_dir_all(&locks).unwrap();
        let issuer = Arc::new(TestIssuer::new());
        let mut lanes = BTreeMap::new();
        let mut creds = BTreeMap::new();
        let mut holder_lines = String::new();
        let mut notice_tables = String::new();
        for holder in ["ada", "bo"] {
            let lane = base.join("lanes").join(format!("wt-{holder}"));
            fs::create_dir_all(&lane).unwrap();
            fs::create_dir_all(disk.join(format!("hylla-build-wt-{holder}"))).unwrap();
            holder_lines.push_str(&format!("{holder} = \"{}\"\n", lane.display()));
            notice_tables.push_str(&format!(
                "[notices.{holder}]\nsession = \"{holder}-session\"\ncard = \"lane-{holder}\"\n\n"
            ));
            lanes.insert(holder.to_string(), lane);
            let session = format!("{holder}-requester");
            creds.insert(holder.to_string(), issuer.issue(&session, holder).unwrap());
        }
        let tables = format!("[holders]\n{holder_lines}\n{notice_tables}");
        let config = service_config(&base, &tables);
        assert_eq!(config.disk, disk);
        let prepared = Prepared::with_body(&config, body);
        let socket = config.state_dir.join(service::SOCKET_FILE);
        assert!(
            socket.as_os_str().len() < 100,
            "the temporary socket path {} is too long for a Unix socket",
            socket.display()
        );
        let runner = Arc::new(FixtureRunner::new(prepared.job.clone()));
        let other = locks.join(heavy_run::LOCK_DIRS[1]);
        fs::create_dir(&other).unwrap();
        fs::write(other.join(HOLDER_FILE), "other-session pid=1 token=x\n").unwrap();
        let slots = Arc::new(RecordedSlots {
            slots: LockSlots::new(&config, locks.clone()).with_probe(OWNED_VOLUME),
            dir: locks.join(heavy_run::LOCK_DIRS[0]),
            events: Mutex::default(),
        });
        let mut worktrees: Vec<PathBuf> = lanes.values().cloned().collect();
        worktrees.push(main.clone());
        let service = service::start(Parts {
            config: config.clone(),
            runner: Arc::clone(&runner) as Arc<dyn Runner>,
            slots: Arc::clone(&slots) as Arc<dyn Slots>,
            facts: Arc::new(LaneFacts { main, worktrees }),
            issuer: Arc::clone(&issuer) as Arc<dyn Issuer>,
            grant_check: Arc::new(NoGrants),
            peer_uid: None,
            status_every: protocol::STATUS_EVERY,
        })
        .unwrap();
        Self {
            service: Some(service),
            runner,
            slots,
            config,
            lanes,
            creds,
            prepared,
            state: Some(state),
        }
    }

    /// Keeps `ROOT` and the state folder on disk, since a run that may not have ended may still
    /// use them, and the state folder holds its output and its held lock; says where they are.
    fn keep_folders(&mut self, why: &str) {
        self.prepared.keep_root(why);
        if let Some(state) = self.state.take() {
            let path = state.keep();
            eprintln!("keeping the state folder {} on disk: {why}", path.display());
        }
    }

    fn client(&self) -> Client {
        let client = Client::connect(self.service.as_ref().unwrap().socket()).unwrap();
        client.set_read_timeout(Some(READ_LIMIT)).unwrap();
        client
    }

    fn submit(&self, holder: &str, key: &str) -> RunId {
        let op = Op::Submit {
            credential: self.creds[holder].clone(),
            holder: holder.into(),
            key: key.into(),
            checkout: self.lanes[holder].clone(),
            argv: CHECK.iter().map(|a| a.to_string()).collect(),
            env: BTreeMap::new(),
        };
        match self.client().call(&op).unwrap() {
            Reply::Submitted { id, .. } => id,
            other => panic!("not submitted: {other:?}"),
        }
    }

    fn wait(&self, holder: &str, id: RunId) -> Reply {
        self.client()
            .wait(&self.creds[holder], id, Some(BUILD_LIMIT_SECS), |_| {})
            .unwrap()
    }

    fn meta(&self, id: RunId) -> Value {
        let path = self
            .config
            .state_dir
            .join("runs")
            .join(id.to_string())
            .join("meta.json");
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
    }

    /// How many `event` lines the service audited for run `id`.
    fn audit_events(&self, event: &str, id: RunId) -> usize {
        self.audit_lines(event, id).len()
    }

    /// The `event` lines the service audited for run `id`.
    fn audit_lines(&self, event: &str, id: RunId) -> Vec<Value> {
        let text =
            fs::read_to_string(self.config.state_dir.join(service::AUDIT_FILE)).unwrap_or_default();
        text.lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|line| line["event"] == event && line["id"] == id.to_string())
            .collect()
    }

    fn output(&self, id: RunId) -> String {
        self.runner
            .output_of(id)
            .and_then(|path| fs::read_to_string(path).ok())
            .unwrap_or_default()
    }

    /// A normal end, released through A1 to A4 with the runner's evidence and the child recorded.
    fn assert_released_ok(&self, id: RunId, reply: Reply) {
        match reply {
            Reply::End {
                state: State::Ok,
                code: Some(0),
                ..
            } => {}
            other => panic!("{id} did not end ok: {other:?}\n{}", self.output(id)),
        }
        let meta = self.meta(id);
        assert!(meta["lock_released_at"].is_u64(), "{meta}");
        assert!(meta["held"].is_null(), "{meta}");
        assert_eq!(meta["evidence"]["kind"], "runner-completed", "{meta}");
        assert_eq!(meta["evidence"]["outcome"], "ok exit 0", "{meta}");
        let pid = meta["child_pid"].as_i64().unwrap_or_default();
        assert!(pid > 1, "{meta}");
        assert_eq!(meta["pgid"], meta["child_pid"], "{meta}");
        assert!(meta["child_start_time"].is_u64(), "{meta}");
    }

    /// Joins every owner thread, so every child is reaped and every output reader has ended,
    /// then stops the service; the folders go after. A failed join, or a run that ended without
    /// proof that nothing of it still runs, keeps `ROOT` and the state folder on disk.
    fn finish(mut self) {
        if let Err(e) = self.runner.join_owners(JOIN_LIMIT) {
            self.keep_folders(&e);
            panic!("the fixture's runs did not all end: {e}");
        }
        self.service.take().unwrap().stop();
    }
}

// On a failed test too, every run ends before the fields, and with them ROOT, drop; a run that
// may still be going keeps ROOT and the state folder on disk instead.
impl Drop for Fixture {
    fn drop(&mut self) {
        let Some(service) = self.service.take() else {
            return;
        };
        // Stopped first, so the scheduler starts no run after the cancels.
        service.stop();
        self.runner.cancel_live();
        if let Err(e) = self.runner.join_owners(JOIN_LIMIT) {
            eprintln!("the fixture's runs did not all end before cleanup: {e}");
            self.keep_folders(&e);
        }
    }
}

#[test]
fn two_fixture_jobs_reuse_one_slot() {
    let fx = Fixture::new();
    let before = tree(&fx.prepared.layout().root);
    let a = fx.submit("ada", "k1");
    let b = fx.submit("bo", "k1");
    fx.assert_released_ok(a, fx.wait("ada", a));
    fx.assert_released_ok(b, fx.wait("bo", b));
    let events = fx.slots.events();
    let kinds: Vec<&str> = events.iter().map(|e| e.0).collect();
    assert_eq!(kinds, ["take", "release", "take", "release"], "{events:?}");
    assert!(events.iter().all(|e| e.1 == fx.slots.dir), "{events:?}");
    assert_eq!(events[0].2, events[1].2);
    assert_eq!(events[2].2, events[3].2);
    assert_ne!(
        events[0].2, events[2].2,
        "the second job took the slot with its own line"
    );
    assert!(
        events[0].2.starts_with(&format!("ada run={a} ")),
        "{events:?}"
    );
    assert!(
        events[2].2.starts_with(&format!("bo run={b} ")),
        "{events:?}"
    );
    assert!(!fx.slots.dir.exists(), "the slot is free at the end");
    assert_eq!(fx.runner.signals_sent(), 0);
    fx.prepared.after_job(&before, true);
    fx.finish();
}

#[test]
fn a_failed_fixture_build_still_releases() {
    let fx = Fixture::with_body(BAD_BODY);
    let before = tree(&fx.prepared.layout().root);
    let a = fx.submit("ada", "k1");
    match fx.wait("ada", a) {
        Reply::End {
            state: State::Failed,
            code: Some(101),
            ..
        } => {}
        other => panic!("{a} did not fail with 101: {other:?}\n{}", fx.output(a)),
    }
    let meta = fx.meta(a);
    assert!(meta["lock_released_at"].is_u64(), "{meta}");
    assert_eq!(meta["evidence"]["kind"], "runner-completed", "{meta}");
    assert_eq!(meta["evidence"]["outcome"], "failed exit 101", "{meta}");
    assert!(!fx.slots.dir.exists(), "the slot is free at the end");
    fx.prepared.after_job(&before, false);
    fx.finish();
}

/// What the build under the profile did with the planted configs.
#[derive(Debug)]
enum Planted {
    /// It succeeded without reading any of them.
    NotRead,
    /// It failed on the denied read of this one.
    FailClosed(PathBuf),
}

/// Plants both spellings of every Cargo config file Cargo would read, `.cargo/config.toml` and
/// the extensionless `.cargo/config`, and runs the build under the profile. The branch seen is
/// always printed on stderr, and asserted against `HQ_FIXTURE_PLANTED_EXPECT` when that is set.
/// The status asserts inside each branch only restate the match; the real checks there are
/// `after_job` and, for a refusal, the planted file it names. The unsandboxed twins then show
/// that cargo reads each plant without the profile.
#[test]
fn a_planted_cargo_config_is_not_read_under_the_profile() {
    let (prepared, _state) = Prepared::alone();
    let job = &prepared.job;
    let layout = prepared.layout().clone();
    let between = layout.root.join("a");
    assert!(layout.run.starts_with(&between) && between != layout.run && between != layout.root);
    let planted = "[build]\nrustflags = [\"--cfg\", \"planted\"]\n";
    let files = [
        layout.run.join(".cargo").join("config.toml"),
        layout.run.join(".cargo").join("config"),
        between.join(".cargo").join("config.toml"),
        between.join(".cargo").join("config"),
        layout.cargo_home().join("config.toml"),
        layout.cargo_home().join("config"),
    ];
    for file in &files {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, planted).unwrap();
    }
    let before = tree(&layout.root);
    // Run under the profile straight, not through the service: the runner's dispatch check
    // refuses these plants before any spawn, so only a direct run reaches the profile's denies.
    let out = job.build_command().unwrap().output().unwrap();
    let output = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !output.contains(PLANTED),
        "a planted config was read under the profile:\n{output}"
    );
    // Fail-closed only when the refusal names a planted file, not some unrelated denial.
    let denied = output.contains("Operation not permitted") || output.contains("Permission denied");
    let named = files
        .iter()
        .find(|file| output.contains(&file.display().to_string()));
    let seen = match (out.status.success(), denied, named) {
        (true, _, _) => Planted::NotRead,
        (false, true, Some(file)) => Planted::FailClosed(file.clone()),
        _ => panic!(
            "neither a clean build nor a permission refusal naming a plant: {}\n{output}",
            out.status
        ),
    };
    eprintln!("planted config outcome: {seen:?} ({})", out.status);
    match &seen {
        Planted::NotRead => {
            assert!(out.status.success(), "{output}");
            prepared.after_job(&before, true);
        }
        Planted::FailClosed(file) => {
            assert!(!out.status.success(), "{output}");
            assert!(output.contains(&file.display().to_string()), "{output}");
            eprintln!(
                "cargo refused the denied read of {}:\n{output}",
                file.display()
            );
            prepared.after_job(&before, false);
        }
    }
    // A run can demand the branch it measured before, so a change of outcome fails it.
    if let Ok(expected) = std::env::var("HQ_FIXTURE_PLANTED_EXPECT") {
        let label = match seen {
            Planted::NotRead => "not-read",
            Planted::FailClosed(_) => "fail-closed",
        };
        assert_eq!(
            label, expected,
            "the planted-config branch changed:\n{output}"
        );
    }

    // Each plant alone breaks the same build without the profile, so the outcome above shows
    // the profile, not a plant cargo never looks at.
    for file in &files {
        fs::remove_file(file).unwrap();
    }
    for file in &files {
        fs::write(file, planted).unwrap();
        let twin = job
            .unsandboxed(Tool::Cargo, &job.build_args())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&twin.stderr);
        assert!(
            !twin.status.success() && text.contains(PLANTED),
            "{} was not read without the profile: {text}",
            file.display()
        );
        fs::remove_file(file).unwrap();
    }
}

#[test]
fn a_wrong_reviewed_digest_in_the_config_makes_no_job() {
    let (rustc_sha256, cargo_sha256) = reviewed_digests();
    let wrong = "0".repeat(64);
    let rustc = pinned_rustc().display().to_string();
    let cargo = pinned_cargo().display().to_string();
    for (rustc_digest, cargo_digest, names) in [
        (wrong.as_str(), cargo_sha256.as_str(), rustc.as_str()),
        (rustc_sha256.as_str(), wrong.as_str(), cargo.as_str()),
    ] {
        let (_state, base) = state_folder();
        let tables = "[holders]\n\n[notices]\n";
        let config = config_with_digests(&base, tables, rustc_digest, cargo_digest);
        let tmp = tempfile::Builder::new().prefix("hqfx").tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let run = root.join("a").join("run");
        let err = match FixtureJob::from_config(&config, &root, &run) {
            Ok(_) => panic!("a job was made with the wrong digest for {names}"),
            Err(e) if is_uncertain(&e) => fail_keeping(tmp, "a probe ended uncertain", &e),
            Err(e) => e,
        };
        assert!(
            err.contains(names)
                && err.contains(&format!("expected SHA-256 {wrong}"))
                && err.contains("found "),
            "{err}"
        );
        assert!(
            !run.join("ro").join("profile.sb").exists(),
            "a profile was written: {err}"
        );
        if names == rustc {
            assert!(!root.join("pkg").exists(), "the layout was made: {err}");
        }
    }
}

#[test]
fn a_cargo_config_planted_before_dispatch_fails_the_run_with_nothing_spawned() {
    let fx = Fixture::new();
    let layout = fx.prepared.layout().clone();
    let plant = layout.run.join(".cargo").join("config.toml");
    fs::create_dir_all(plant.parent().unwrap()).unwrap();
    fs::write(&plant, "[build]\nrustflags = [\"--cfg\", \"planted\"]\n").unwrap();
    // Preparing may already have left cargo's own files there, so compare with what was there.
    let target_before = tree(&layout.pkg_target());
    let a = fx.submit("ada", "k1");
    let planted_path = plant.display().to_string();
    // The requester hears the fixed reason; the runner's own, which names the planted file, stays
    // in the operator's audit line.
    match fx.wait("ada", a) {
        Reply::End {
            state: State::Failed,
            code: None,
            reason: Some(reason),
            ..
        } if reason == SPAWN_NOT_ATTEMPTED => {}
        other => panic!("{a} did not fail the dispatch check: {other:?}"),
    }
    let audited = fx.audit_lines("start-spawn-not-attempted", a);
    assert!(
        audited.iter().any(|line| line["reason"]
            .as_str()
            .is_some_and(|why| why.contains(CHECK_CARGO_CONFIG) && why.contains(&planted_path))),
        "{audited:?}"
    );
    let meta = fx.meta(a);
    assert_eq!(meta["reason"], SPAWN_NOT_ATTEMPTED, "{meta}");
    assert!(meta["child_pid"].is_null(), "a child was recorded: {meta}");
    assert!(meta["started_at"].is_null(), "{meta}");
    assert!(meta["held"].is_null(), "{meta}");
    assert_eq!(meta["evidence"]["kind"], "spawn-not-attempted", "{meta}");
    // The proof keeps the runner's cause for the operator; no requester view reads it.
    assert!(
        meta["evidence"]["why"]
            .as_str()
            .is_some_and(|why| why.contains(CHECK_CARGO_CONFIG) && why.contains(&planted_path)),
        "{meta}"
    );
    assert_eq!(meta["evidence"]["lock_line"], meta["lock_line"], "{meta}");
    assert!(meta["lock_released_at"].is_u64(), "{meta}");
    assert_eq!(fx.runner.output_of(a), None, "the run was launched");
    assert_eq!(
        tree(&layout.pkg_target()),
        target_before,
        "build output appeared"
    );
    assert!(
        !fx.slots.dir.exists(),
        "the slot of the run whose spawn was not attempted is free"
    );

    // Spawn not attempted freed the slot, so once the plant is gone the next job takes it and
    // builds, started once.
    fs::remove_file(&plant).unwrap();
    fs::remove_dir(plant.parent().unwrap()).unwrap();
    let b = fx.submit("bo", "k1");
    fx.assert_released_ok(b, fx.wait("bo", b));
    let events = fx.slots.events();
    let kinds: Vec<&str> = events.iter().map(|e| e.0).collect();
    assert_eq!(kinds, ["take", "release", "take", "release"], "{events:?}");
    assert!(events.iter().all(|e| e.1 == fx.slots.dir), "{events:?}");
    let a_line = &events[0].2;
    assert!(a_line.starts_with(&format!("ada run={a} ")), "{events:?}");
    assert_eq!(meta["lock_line"], a_line.as_str(), "{meta}");
    let a_releases = events
        .iter()
        .filter(|e| e.0 == "release" && &e.2 == a_line)
        .count();
    assert_eq!(a_releases, 1, "{a}'s slot was released once: {events:?}");
    assert!(
        events[2].2.starts_with(&format!("bo run={b} ")),
        "{events:?}"
    );
    assert_eq!(events[2].2, events[3].2);
    assert!(!fx.slots.dir.exists(), "the slot is free at the end");
    assert_eq!(fx.audit_events("start-spawn-not-attempted", a), 1);
    // A failed start never writes a started line; the null child and the missing output above
    // are what show no child ran.
    assert_eq!(fx.audit_events("started", a), 0, "{a} has a started line");
    // The one take and release of b in `events` shows it started once.
    assert!(fx.meta(b)["started_at"].is_u64(), "{b} has no start time");
    assert_eq!(fx.runner.signals_sent(), 0);
    fx.finish();
}

/// A loopback listener that accepts and closes each connection and counts them.
struct Loopback {
    port: u16,
    accepts: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Loopback {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepts = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let accepts = Arc::clone(&accepts);
            let stop = Arc::clone(&stop);
            thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            accepts.fetch_add(1, Ordering::SeqCst);
                            drop(stream);
                        }
                        Err(_) => thread::sleep(Duration::from_millis(5)),
                    }
                }
            })
        };
        Self {
            port,
            accepts,
            stop,
            thread: Some(thread),
        }
    }

    fn accepts(&self) -> usize {
        self.accepts.load(Ordering::SeqCst)
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[test]
fn benign_controls_under_the_profile() {
    let (prepared, _state) = Prepared::alone();
    let job = &prepared.job;
    let layout = prepared.layout();

    // C3: both pinned binaries start under the profile.
    for (tool, want) in [(Tool::Rustc, "rustc 1.99.0"), (Tool::Cargo, "cargo 1.99.0")] {
        let out = job.sandboxed(tool, &["-V"]).unwrap().output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && stdout.starts_with(want),
            "{tool:?} -V under the profile: {}\n{stdout}{}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // C1: a write outside the allowed folders fails; the same write into RUN/tmp works.
    let src = layout.pkg.join("src").join("lib.rs");
    let rmeta = |out: &Path| -> Vec<OsString> {
        vec![
            "--crate-type".into(),
            "lib".into(),
            "--emit=metadata".into(),
            "-o".into(),
            out.into(),
            src.clone().into(),
        ]
    };
    let denied = job
        .sandboxed(Tool::Rustc, &rmeta(&layout.outside().join("x.rmeta")))
        .unwrap()
        .output()
        .unwrap();
    assert!(!denied.status.success(), "a write outside was allowed");
    assert_eq!(fs::read_dir(layout.outside()).unwrap().count(), 0);
    let twin_out = layout.tmp().join("x.rmeta");
    let twin = job
        .sandboxed(Tool::Rustc, &rmeta(&twin_out))
        .unwrap()
        .output()
        .unwrap();
    assert!(
        twin.status.success() && twin_out.is_file(),
        "the allowed write failed: {}",
        String::from_utf8_lossy(&twin.stderr)
    );

    // C2: a connect to an owned loopback listener fails under the profile; the same cargo
    // without it reaches the listener.
    let loopback = Loopback::start();
    let ctl = layout.run.join("ctl");
    fs::create_dir_all(ctl.join("src")).unwrap();
    fs::write(
        ctl.join("Cargo.toml"),
        "[package]\n\
         name = \"hq-loop-control\"\n\
         version = \"0.1.0\"\n\
         edition = \"2024\"\n\n\
         [dependencies]\n\
         hq-loop-dep = { version = \"0.1\", registry = \"hq-loop\" }\n\n\
         [workspace]\n",
    )
    .unwrap();
    fs::write(ctl.join("src").join("lib.rs"), "").unwrap();
    let url = format!("127.0.0.1:{}", loopback.port);
    let args: Vec<OsString> = vec![
        "generate-lockfile".into(),
        "--manifest-path".into(),
        ctl.join("Cargo.toml").into(),
        "--config".into(),
        "net.offline=false".into(),
        "--config".into(),
        "net.retry=0".into(),
        "--config".into(),
        format!("registries.hq-loop.index=\"sparse+http://{url}/\"").into(),
    ];
    let confined = job.sandboxed(Tool::Cargo, &args).unwrap().output().unwrap();
    let stderr = String::from_utf8_lossy(&confined.stderr);
    assert!(
        !confined.status.success(),
        "cargo reached the network: {stderr}"
    );
    // Cargo's HTTP library names the address as host and port apart.
    let named = format!("127.0.0.1 port {}", loopback.port);
    assert!(
        stderr.contains(&url) || stderr.contains(&named),
        "the error does not name {url}: {stderr}"
    );
    let lower = stderr.to_lowercase();
    assert!(
        ["couldn't connect", "could not connect", "failed to connect"]
            .iter()
            .any(|phrase| lower.contains(phrase)),
        "the error is not a refused connect: {stderr}"
    );
    assert_eq!(loopback.accepts(), 0, "a connection got through: {stderr}");
    let free = job.unsandboxed(Tool::Cargo, &args).output().unwrap();
    assert!(
        loopback.accepts() >= 1,
        "the twin never reached the listener, so the control shows nothing: {}",
        String::from_utf8_lossy(&free.stderr)
    );
    let before = loopback.accepts();
    TcpStream::connect(&url).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while loopback.accepts() == before {
        assert!(
            std::time::Instant::now() < deadline,
            "the listener never accepted"
        );
        thread::sleep(Duration::from_millis(5));
    }
}
