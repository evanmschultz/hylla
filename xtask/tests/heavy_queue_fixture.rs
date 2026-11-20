//! **Fixture proof only.** The heavy queue service with the fixture runner and real lock-folder
//! slots, building the dependency-free `hq-fixture` package with the pinned cargo under the
//! deny-default profile. Every folder is a temporary one the test owns: the fixture `ROOT` (with a
//! level between it and `RUN`, so the ancestor config test plants only in an owned folder), the
//! service state and the lock root. Nothing touches the build volume, the home folder or the board.
//! No agent checkout code runs, and nothing here shows same-user immutability, production identity
//! or a Ghostty speedup.
//!
//! The pinned rustc is `HQ_FIXTURE_RUSTC` when set, else the `rustc` beside the cargo that built
//! this test; the fixture refuses any toolchain that is not 1.99.0.
#![cfg(target_os = "macos")]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::Value;
use tempfile::TempDir;
use xtask::heavy_queue::Config;
use xtask::heavy_queue::fixture_runner::{FixtureJob, FixtureRunner, Layout, Tool, sha256_file};
use xtask::heavy_queue::identity::{Credential, Issuer};
use xtask::heavy_queue::protocol::{self, Client, Op, Reply};
use xtask::heavy_queue::request::{Facts, Request};
use xtask::heavy_queue::service::{self, FactsReader, Parts, Runner, Service, Slots};
use xtask::heavy_queue::store::{RunId, State};
use xtask::heavy_run::{self, HOLDER_FILE, Release};

#[path = "support/heavy_issuer.rs"]
#[allow(dead_code)]
mod heavy_issuer;
use heavy_issuer::TestIssuer;

/// What a submit names; the fixture runner runs its own job whatever the request says.
const CHECK: &[&str] = &["cargo", "check", "--locked", "-p", "xtask"];
/// The longest one fixture build may take before the test fails.
const BUILD_LIMIT_SECS: u64 = 120;
const READ_LIMIT: Duration = Duration::from_secs(150);
const JOIN_LIMIT: Duration = Duration::from_secs(30);
/// The fixture source's message when a planted config was read.
const PLANTED: &str = "hq-fixture: a planted cargo config was read";

fn pinned_rustc() -> PathBuf {
    std::env::var_os("HQ_FIXTURE_RUSTC")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO")).with_file_name("rustc"))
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
    _root: TempDir,
}

/// The fixture library's one item.
const GOOD_BODY: &str = "pub fn one() -> u32 {\n    1\n}\n";
/// A type error, so the build exits 101.
const BAD_BODY: &str = "pub fn one() -> u32 {\n    \"one\"\n}\n";

impl Prepared {
    fn new() -> Self {
        Self::with_body(GOOD_BODY)
    }

    fn with_body(body: &str) -> Self {
        let tmp = tempfile::Builder::new().prefix("hqfx").tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        assert!(
            !root.starts_with("/Volumes"),
            "ROOT {} is on a volume",
            root.display()
        );
        // One level between ROOT and RUN, owned, for the ancestor config test.
        let run = root.join("a").join("run");
        let job = FixtureJob::prepare(&pinned_rustc(), &root, &run)
            .unwrap_or_else(|e| panic!("the fixture cannot be prepared: {e}"));
        write_package(job.layout(), body);
        job.generate_lockfile()
            .unwrap_or_else(|e| panic!("the lock file cannot be made: {e}"));
        let mut hashes = BTreeMap::new();
        for file in package_files(job.layout()) {
            fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
            hashes.insert(file.clone(), sha256_file(&file).unwrap());
        }
        Self {
            job,
            hashes,
            _root: tmp,
        }
    }

    fn layout(&self) -> &Layout {
        self.job.layout()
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

/// One slot, as `heavy-run` takes it: a lock folder with a holder file, under an owned lock root.
struct LockSlots {
    dir: PathBuf,
    /// Each take and release, with the slot and the exact line.
    events: Mutex<Vec<(&'static str, PathBuf, String)>>,
}

impl LockSlots {
    fn events(&self) -> Vec<(&'static str, PathBuf, String)> {
        self.events.lock().unwrap().clone()
    }
}

impl Slots for LockSlots {
    fn hold(&self) -> Option<String> {
        self.dir.exists().then(|| "all 1 slots busy".to_string())
    }

    fn take(&self, holder: &str) -> Result<Option<(PathBuf, String)>, String> {
        let Some(lock) = heavy_run::take(&self.dir, holder).map_err(|e| format!("{e:#}"))? else {
            return Ok(None);
        };
        let line = fs::read_to_string(self.dir.join(HOLDER_FILE));
        // The service owns the claim from here; a failed read keeps the lock in place.
        let dir = lock.keep();
        let line = line.map_err(|e| format!("cannot read the line just written: {e}"))?;
        self.events
            .lock()
            .unwrap()
            .push(("take", dir.clone(), line.clone()));
        Ok(Some((dir, line)))
    }

    fn release(&self, slot: &Path, line: &str) -> Result<(), String> {
        if slot != self.dir {
            return Err(format!("{} is not this slot", slot.display()));
        }
        match heavy_run::release(slot, line) {
            Release::Released => {
                self.events
                    .lock()
                    .unwrap()
                    .push(("release", slot.to_path_buf(), line.to_string()));
                Ok(())
            }
            other => Err(format!("{other:?}")),
        }
    }

    fn holds(&self, slot: &Path, line: &str) -> Result<bool, String> {
        if slot != self.dir {
            return Ok(false);
        }
        match fs::read_to_string(slot.join(HOLDER_FILE)) {
            Ok(found) => Ok(found == line),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.to_string()),
        }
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
        Facts {
            main_checkout: self.main.clone(),
            checkout,
            worktrees: self.worktrees.clone(),
            gate_marked: false,
            build_folder,
            build_folder_is_dir,
            jobs_capped: true,
            service_env: vec![("LANG".into(), "C".into())],
        }
    }
}

// Fields drop in order: the service stops before its folders go.
struct Fixture {
    service: Option<Service>,
    runner: Arc<FixtureRunner>,
    slots: Arc<LockSlots>,
    config: Config,
    lanes: BTreeMap<String, PathBuf>,
    creds: BTreeMap<String, Credential>,
    prepared: Prepared,
    _state: TempDir,
}

impl Fixture {
    fn new() -> Self {
        Self::serving(Prepared::new())
    }

    fn serving(prepared: Prepared) -> Self {
        let state = tempfile::tempdir().unwrap();
        let base = state.path().canonicalize().unwrap();
        assert!(
            !base.starts_with("/Volumes"),
            "the state folder {} is on a volume",
            base.display()
        );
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
        let text = format!(
            "disk = \"{disk}\"\n\
             floor_gib = 25\n\
             gate_marker = \"{base}/gate-e2e-running\"\n\
             state_dir = \"{base}/state\"\n\
             path = \"/opt/homebrew/opt/python@3.14/libexec/bin:/usr/bin:/bin\"\n\
             cargo = \"{base}/no-such-cargo\"\n\
             node_bin = \"{base}/no-such-node-bin\"\n\
             ci_jobs = [\"lint\"]\n\n\
             [holders]\n{holder_lines}\n{notice_tables}",
            disk = disk.display(),
            base = base.display(),
        );
        let config = Config::parse(&text).unwrap();
        let socket = config.state_dir.join(service::SOCKET_FILE);
        assert!(
            socket.as_os_str().len() < 100,
            "the temporary socket path {} is too long for a Unix socket",
            socket.display()
        );
        let runner = Arc::new(FixtureRunner::new(prepared.job.clone()));
        let slots = Arc::new(LockSlots {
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
            _state: state,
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
    /// then stops the service; the folders go after.
    fn finish(mut self) {
        let joined = self.runner.join_owners(JOIN_LIMIT);
        assert_eq!(joined, Ok(()));
        self.service.take().unwrap().stop();
    }
}

// On a failed test too, every run ends before the fields, and with them ROOT, drop.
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
    let fx = Fixture::serving(Prepared::with_body(BAD_BODY));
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

#[test]
fn a_planted_cargo_config_is_not_read() {
    let fx = Fixture::new();
    let layout = fx.prepared.layout().clone();
    let between = layout.root.join("a");
    assert!(layout.run.starts_with(&between) && between != layout.run && between != layout.root);
    let planted = "[build]\nrustflags = [\"--cfg\", \"planted\"]\n";
    let files = [
        layout.run.join(".cargo").join("config.toml"),
        between.join(".cargo").join("config.toml"),
        layout.cargo_home().join("config.toml"),
    ];
    for file in &files {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, planted).unwrap();
    }
    let before = tree(&layout.root);
    let a = fx.submit("ada", "k1");
    let reply = fx.wait("ada", a);
    let output = fx.output(a);
    assert!(
        !output.contains(PLANTED),
        "a planted config was read under the profile:\n{output}"
    );
    // Fail-closed only when the refusal names a planted file, not some unrelated denial.
    let refused = (output.contains("Operation not permitted")
        || output.contains("Permission denied"))
        && files
            .iter()
            .any(|file| output.contains(&file.display().to_string()));
    match reply {
        Reply::End {
            state: State::Ok,
            code: Some(0),
            ..
        } => {
            println!("planted config: not read; the build succeeded under the profile");
            fx.assert_released_ok(a, reply);
            fx.prepared.after_job(&before, true);
        }
        Reply::End {
            state: State::Failed,
            code: Some(_),
            ..
        } if refused => {
            println!("planted config: fail-closed; cargo refused the denied read:\n{output}");
            let meta = fx.meta(a);
            assert!(meta["child_pid"].as_i64().unwrap_or_default() > 1, "{meta}");
            assert!(
                meta["lock_released_at"].is_u64() || !meta["held"].is_null(),
                "the slot neither released nor held: {meta}"
            );
            fx.prepared.after_job(&before, false);
        }
        other => panic!("neither a clean build nor a permission refusal: {other:?}\n{output}"),
    }

    // Each plant alone breaks the same build without the profile, so the outcome above shows
    // the profile, not a plant cargo never looks at.
    for file in &files {
        fs::remove_file(file).unwrap();
    }
    for file in &files {
        fs::write(file, planted).unwrap();
        let twin = fx
            .prepared
            .job
            .unsandboxed(Tool::Cargo, &fx.prepared.job.build_args())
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
    let prepared = Prepared::new();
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
