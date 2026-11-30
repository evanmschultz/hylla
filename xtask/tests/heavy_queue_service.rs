//! The heavy queue service through its real socket and client, with a fixture runner that starts
//! nothing and finishes a run only when a test says so, and fake slots. Every test owns a
//! temporary state folder; nothing touches the build volume, the home folder or the board.
#![cfg(target_os = "macos")]

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::net::Shutdown;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use tempfile::TempDir;
use xtask::heavy_queue::identity::{Credential, Issuer};
use xtask::heavy_queue::outbox::{Delivery, EventId, EventKind, Record};
use xtask::heavy_queue::protocol::{
    self, CAPACITY_HELD, Client, ClientError, ListView, Op, OtherRuns, Reply,
};
use xtask::heavy_queue::request::{Facts, JobEnv, JobsCap, Request};
use xtask::heavy_queue::service::{
    self, AUDIT_FILE, Completion, FactsReader, Hold, Parts, Runner, Service, Slots, StartError,
    StartRun, TakeError,
};
use xtask::heavy_queue::store::{self, RunId, State};
use xtask::heavy_queue::{Config, RunEnv};

#[path = "support/heavy_issuer.rs"]
mod heavy_issuer;
use heavy_issuer::{NoGrants, TestIssuer};

const CHECK: &[&str] = &["cargo", "check", "--locked", "-p", "xtask"];
const PATIENCE: Duration = Duration::from_secs(10);
/// The longest a client read may block, past the waits' own [`PATIENCE`], so a stuck service
/// fails a test in seconds.
const READ_LIMIT: Duration = Duration::from_secs(15);
const DROPPED: &str = "the runner dropped the run without reporting its end";
/// The fixed end reason of a failed admission; the `admission-failed` audit line keeps why.
const ADMISSION_FAILED: &str = "admission failed: the operator's audit log has the detail";
/// The fixed end reason of an uncertain start; the `start-failed` audit line keeps the runner's.
const START_FAILED: &str = "start failed: the operator's audit log has the detail";

/// What the fixture runner does with the next start, instead of keeping its completion.
enum Misbehave {
    /// Returns ok and lets go of the completion.
    Drop,
    Panic,
    /// Returns an uncertain start error.
    Uncertain,
}

/// Starts nothing: records each start and keeps its completion until a test finishes the run.
#[derive(Default)]
struct FixtureRunner {
    state: Mutex<RunnerState>,
    started: Condvar,
}

#[derive(Default)]
struct RunnerState {
    starts: Vec<RunId>,
    live: HashMap<RunId, Completion>,
    misbehave: VecDeque<Misbehave>,
}

impl Runner for FixtureRunner {
    fn start(&self, run: StartRun, done: Completion) -> Result<(), StartError> {
        let mut state = self.state.lock().unwrap();
        state.starts.push(run.id);
        self.started.notify_all();
        match state.misbehave.pop_front() {
            Some(Misbehave::Panic) => {
                // Unlocked first, so the panic poisons nothing the test reads.
                drop(state);
                panic!("the fixture runner panics on {}", run.id);
            }
            Some(Misbehave::Drop) => Ok(()),
            Some(Misbehave::Uncertain) => {
                Err(StartError::Uncertain("the spawn was refused".into()))
            }
            None => {
                state.live.insert(run.id, done);
                Ok(())
            }
        }
    }
}

impl FixtureRunner {
    fn misbehave(&self, next: Misbehave) {
        self.state.lock().unwrap().misbehave.push_back(next);
    }

    /// Takes a live run's completion away from the runner without a report.
    fn let_go(&self, id: RunId) -> Completion {
        self.state
            .lock()
            .unwrap()
            .live
            .remove(&id)
            .unwrap_or_else(|| panic!("run {id} is not live"))
    }

    /// Blocks until `n` runs have started, and returns them in start order.
    fn wait_starts(&self, n: usize) -> Vec<RunId> {
        let deadline = Instant::now() + PATIENCE;
        let mut state = self.state.lock().unwrap();
        while state.starts.len() < n {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(
                !left.is_zero(),
                "{n} starts never came; got {:?}",
                state.starts
            );
            state = self.started.wait_timeout(state, left).unwrap().0;
        }
        state.starts.clone()
    }

    fn starts(&self) -> usize {
        self.state.lock().unwrap().starts.len()
    }

    /// Ends a live run with `code`, its work affirmed gone.
    fn finish(&self, id: RunId, code: i32) {
        self.let_go(id).exited_released(code);
    }

    /// Ends a live run with `code`, its work not affirmed gone.
    fn finish_held(&self, id: RunId, code: i32, reason: &str) {
        self.let_go(id).exited_held(code, reason);
    }
}

/// Slots that are only names: each take and release is recorded, with the state the run's meta
/// held when its take came.
struct FakeSlots {
    state: Mutex<SlotState>,
    state_dir: PathBuf,
}

struct SlotState {
    slots: Vec<Option<String>>,
    takes: Vec<(usize, String)>,
    most_busy: usize,
    /// The lock line of each release that freed a slot.
    releases: Vec<String>,
    /// Each take fails while set.
    fail_takes: bool,
    /// The hold check panics while set.
    panic_hold: bool,
    /// Each take panics while set.
    panic_take: bool,
    /// The run's recorded state at each take, failed ones too.
    seen: Vec<Option<String>>,
}

impl FakeSlots {
    fn new(count: usize, state_dir: PathBuf) -> Self {
        Self {
            state: Mutex::new(SlotState {
                slots: vec![None; count],
                takes: Vec::new(),
                most_busy: 0,
                releases: Vec::new(),
                fail_takes: false,
                panic_hold: false,
                panic_take: false,
                seen: Vec::new(),
            }),
            state_dir,
        }
    }

    /// The state in the meta of the run a lock holder text names (`<holder> run=r<N>`).
    fn recorded_state(&self, holder: &str) -> Option<String> {
        // The holder text is `<holder> run=r<N> svc=<id>`: the run's folder is the word after `run=`.
        let run = holder.split("run=").nth(1)?.split(' ').next()?;
        let meta = self.state_dir.join("runs").join(run).join("meta.json");
        let meta: Value = serde_json::from_str(&fs::read_to_string(meta).ok()?).ok()?;
        meta["state"].as_str().map(str::to_string)
    }

    fn slot_path(i: usize) -> PathBuf {
        PathBuf::from(format!("/fake-slot-{i}"))
    }
}

impl Slots for FakeSlots {
    fn hold(&self) -> Option<Hold> {
        let state = self.state.lock().unwrap();
        if state.panic_hold {
            // Unlocked first, so the panic poisons nothing the test reads.
            drop(state);
            panic!("the fake hold check panics");
        }
        state
            .slots
            .iter()
            .all(Option::is_some)
            .then(|| Hold::new(format!("all {} slots busy", state.slots.len())))
    }

    fn take(&self, holder: &str) -> Result<Option<(PathBuf, String)>, TakeError> {
        let mut state = self.state.lock().unwrap();
        if state.panic_take {
            drop(state);
            panic!("the fake take panics");
        }
        let seen = self.recorded_state(holder);
        state.seen.push(seen);
        if state.fail_takes {
            // A take that may have left its lock: the claim is kept.
            return Err(TakeError::Uncertain {
                slot: None,
                why: "the lock folder is not writable".into(),
            });
        }
        let Some(i) = state.slots.iter().position(Option::is_none) else {
            return Ok(None);
        };
        let line = format!("{holder} pid={}", std::process::id());
        state.slots[i] = Some(line.clone());
        state.takes.push((i, line.clone()));
        let busy = state.slots.iter().filter(|s| s.is_some()).count();
        state.most_busy = state.most_busy.max(busy);
        Ok(Some((Self::slot_path(i), line)))
    }

    fn release(&self, slot: &Path, line: &str) -> Result<(), String> {
        let mut state = self.state.lock().unwrap();
        let i = state
            .slots
            .iter()
            .position(|held| held.as_deref() == Some(line))
            .ok_or_else(|| format!("no slot holds {line:?}"))?;
        if slot != Self::slot_path(i) {
            return Err(format!(
                "{line:?} is held in slot {i}, not {}",
                slot.display()
            ));
        }
        state.slots[i] = None;
        state.releases.push(line.to_string());
        Ok(())
    }

    fn holds(&self, slot: &Path, line: &str) -> Result<bool, String> {
        let state = self.state.lock().unwrap();
        Ok(state
            .slots
            .iter()
            .enumerate()
            .any(|(i, held)| slot == Self::slot_path(i) && held.as_deref() == Some(line)))
    }
}

/// Facts read from the temporary tree: every lane is a worktree with its own capped build folder.
struct FakeFacts {
    main: PathBuf,
    worktrees: Vec<PathBuf>,
}

impl FactsReader for FakeFacts {
    fn read(&self, config: &Config, request: &Request) -> Facts {
        let checkout = request.checkout.canonicalize().ok();
        let build_folder = checkout.as_ref().and_then(|c| c.file_name()).map(|name| {
            config
                .disk
                .join(format!("hylla-build-{}", name.to_string_lossy()))
        });
        let build_folder_is_dir = build_folder.as_ref().is_some_and(|b| b.is_dir());
        let mut service_env = vec![("LANG".to_string(), "C".to_string())];
        // An operator run's Cargo home must be known; the fixture runner starts nothing, so no
        // folder is made there.
        if config.run_env == RunEnv::Operator {
            let home = self.main.join("home").display().to_string();
            service_env.push(("HOME".to_string(), home));
        }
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

// Fields drop in order: the service stops before its temporary folder goes.
struct Harness {
    service: Option<Service>,
    root: PathBuf,
    lanes: BTreeMap<String, PathBuf>,
    config: Config,
    runner: Arc<FixtureRunner>,
    slots: Arc<FakeSlots>,
    issuer: Arc<TestIssuer>,
    /// Each holder's own session's credential.
    creds: BTreeMap<String, Credential>,
    peer_uid: Option<u32>,
    status_every: Duration,
    _tmp: TempDir,
}

impl Harness {
    fn new(holders: &[&str], slots: usize) -> Self {
        Self::with_operator(holders, slots, None)
    }

    /// As [`Harness::new`], and with `operator`, when named, in the config's `[operators]` under
    /// `run_env = "operator"`, with a credential of its own session.
    fn with_operator(holders: &[&str], slots: usize, operator: Option<&str>) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let disk = root.join("disk");
        let main = root.join("main");
        fs::create_dir_all(&main).unwrap();
        let mut lanes = BTreeMap::new();
        let issuer = Arc::new(TestIssuer::new());
        let mut creds = BTreeMap::new();
        let mut holder_lines = String::new();
        let mut notice_tables = String::new();
        for holder in holders {
            let lane = root.join("lanes").join(format!("wt-{holder}"));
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
        let (run_env, operator_table) = match operator {
            Some(name) => {
                let session = format!("{name}-session");
                creds.insert(name.to_string(), issuer.issue(&session, name).unwrap());
                let table = format!(
                    "[operators.{name}]\nsession = \"{session}\"\ncard = \"card-{name}\"\n"
                );
                ("run_env = \"operator\"\n", table)
            }
            None => ("", String::new()),
        };
        // The state folder is thrown away, so its syncs need not reach the drive.
        service::skip_syncs_for_this_test_process();
        let text = format!(
            "disk = \"{disk}\"\n\
             floor_gib = 25\n\
             gate_marker = \"{root}/gate-e2e-running\"\n\
             state_dir = \"{root}/state\"\n\
             path = \"/opt/homebrew/opt/python@3.14/libexec/bin:/usr/bin:/bin\"\n\
             cargo = \"{root}/no-such-cargo\"\n\
             node_bin = \"{root}/no-such-node-bin\"\n\
             ci_jobs = [\"lint\"]\n{run_env}\n\
             [holders]\n{holder_lines}\n{notice_tables}{operator_table}",
            disk = disk.display(),
            root = root.display(),
        );
        let config = Config::parse(&text).unwrap();
        let socket = config.state_dir.join(service::SOCKET_FILE);
        // A Unix socket path holds at most 104 bytes on macOS.
        assert!(
            socket.as_os_str().len() < 100,
            "the temporary socket path {} is too long for a Unix socket",
            socket.display()
        );
        Self {
            service: None,
            root,
            lanes,
            runner: Arc::new(FixtureRunner::default()),
            slots: Arc::new(FakeSlots::new(slots, config.state_dir.clone())),
            issuer,
            creds,
            config,
            peer_uid: None,
            status_every: protocol::STATUS_EVERY,
            _tmp: tmp,
        }
    }

    fn status_every(mut self, every: Duration) -> Self {
        self.status_every = every;
        self
    }

    fn parts(&self) -> Parts {
        let mut worktrees: Vec<PathBuf> = self.lanes.values().cloned().collect();
        let main = self.root.join("main");
        worktrees.push(main.clone());
        Parts {
            config: self.config.clone(),
            runner: Arc::clone(&self.runner) as Arc<dyn Runner>,
            slots: Arc::clone(&self.slots) as Arc<dyn Slots>,
            facts: Arc::new(FakeFacts { main, worktrees }),
            issuer: Arc::clone(&self.issuer) as Arc<dyn Issuer>,
            grant_check: Arc::new(NoGrants),
            peer_uid: self.peer_uid,
            status_every: self.status_every,
        }
    }

    fn start(mut self, peer_uid: Option<u32>) -> Self {
        self.peer_uid = peer_uid;
        // A stopped service's connection threads, or a child another test forked, may hold its
        // store or its outbox for a moment after the stop, so only that refusal is tried again.
        let deadline = Instant::now() + PATIENCE;
        loop {
            match service::start(self.parts()) {
                Ok(service) => {
                    self.service = Some(service);
                    return self;
                }
                Err(e)
                    if format!("{e:#}").contains("another heavy queue service holds")
                        && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("the service never started: {e:#}"),
            }
        }
    }

    fn socket(&self) -> PathBuf {
        self.service.as_ref().unwrap().socket().to_path_buf()
    }

    fn client(&self) -> Client {
        let client = Client::connect(&self.socket()).unwrap();
        client.set_read_timeout(Some(READ_LIMIT)).unwrap();
        client
    }

    /// The credential of the holder's own session.
    fn cred(&self, holder: &str) -> Credential {
        self.creds[holder].clone()
    }

    /// A second session, which shares the holder's folder, assigned `holder` by the issuer.
    fn intruder(&self, session: &str, holder: &str) -> Credential {
        self.issuer.issue(session, holder).unwrap()
    }

    fn submit_op(&self, holder: &str, key: &str, argv: &[&str], env: &[(&str, &str)]) -> Op {
        self.submit_op_as(&self.cred(holder), holder, key, argv, env)
    }

    /// A submit sent with `credential`, naming `holder` and its folder.
    fn submit_op_as(
        &self,
        credential: &Credential,
        holder: &str,
        key: &str,
        argv: &[&str],
        env: &[(&str, &str)],
    ) -> Op {
        Op::Submit {
            credential: credential.clone(),
            holder: holder.into(),
            key: key.into(),
            checkout: self.lanes[holder].clone(),
            argv: argv.iter().map(|a| a.to_string()).collect(),
            env: env
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    fn submit(&self, holder: &str, key: &str, argv: &[&str], env: &[(&str, &str)]) -> Reply {
        self.client()
            .call(&self.submit_op(holder, key, argv, env))
            .unwrap()
    }

    /// The queue as the first holder's own session sees it.
    fn list(&self) -> ListView {
        let first = self.creds.values().next().unwrap().clone();
        self.list_as(&first)
    }

    fn list_as(&self, credential: &Credential) -> ListView {
        let op = Op::List {
            credential: credential.clone(),
        };
        match self.client().call(&op).unwrap() {
            Reply::List { view } => *view,
            other => panic!("list gave {other:?}"),
        }
    }

    /// The notices file of run `id`, submitted under the store's current epoch.
    fn notices_file(&self, id: RunId) -> PathBuf {
        let epoch = store::read_epoch(&self.config.state_dir).unwrap();
        self.config
            .state_dir
            .join("notices")
            .join(format!("{epoch}-{id}.json"))
    }

    /// Waits on run `id` as the holder's own session; with no timeout, within [`PATIENCE`], so a
    /// run that never ends fails the test in seconds.
    fn wait(&self, holder: &str, id: RunId, timeout_secs: Option<u64>) -> Reply {
        let timeout_secs = timeout_secs.or(Some(PATIENCE.as_secs()));
        self.client()
            .wait(&self.cred(holder), id, timeout_secs, |_| {})
            .unwrap()
    }

    /// A look at the holder's owed notices, as its own session.
    fn notices(&self, holder: &str) -> Vec<Record> {
        self.notices_by(&Op::Notices {
            credential: self.cred(holder),
            holder: holder.into(),
        })
    }

    /// The holder's own session claiming its owed notices to write them.
    fn claim(&self, holder: &str) -> Vec<Record> {
        self.notices_by(&Op::NoticesClaim {
            credential: self.cred(holder),
            holder: holder.into(),
        })
    }

    /// A notice's event id in this service's store.
    fn event(&self, id: RunId, kind: EventKind) -> EventId {
        let epoch = store::read_epoch(&self.config.state_dir).unwrap();
        EventId::of(&epoch, id, kind)
    }

    fn notices_by(&self, op: &Op) -> Vec<Record> {
        match self.client().call(op).unwrap() {
            Reply::Notices { records } => records,
            other => panic!("notices gave {other:?}"),
        }
    }

    fn wait_running(&self, id: RunId) {
        eventually("the run is recorded as running", || {
            self.list()
                .running
                .iter()
                .any(|r| r.id == id && r.state == State::Running)
        });
    }

    fn audit(&self) -> Vec<Value> {
        let text = fs::read_to_string(self.config.state_dir.join(AUDIT_FILE)).unwrap_or_default();
        text.lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn audit_events(&self, event: &str) -> Vec<Value> {
        self.audit()
            .into_iter()
            .filter(|line| line["event"] == event)
            .collect()
    }
}

fn submitted(reply: Reply) -> (RunId, State, bool) {
    match reply {
        Reply::Submitted { id, state, dedup } => (id, state, dedup),
        other => panic!("not submitted: {other:?}"),
    }
}

/// Waits, in the test only, for a condition the service reaches on its own threads.
fn eventually(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !condition() {
        assert!(Instant::now() < deadline, "{what} never happened");
        thread::sleep(Duration::from_millis(10));
    }
}

fn ids(rows: &[protocol::RunRow]) -> Vec<RunId> {
    rows.iter().map(|r| r.id).collect()
}

/// What a thread of the test gives back, read within [`PATIENCE`].
struct Bounded<T>(mpsc::Receiver<T>);

impl<T> Bounded<T> {
    fn join(self, what: &str) -> T {
        self.0
            .recv_timeout(PATIENCE)
            .unwrap_or_else(|e| panic!("{what} gave nothing within {PATIENCE:?}: {e}"))
    }
}

fn bounded<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Bounded<T> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(f());
    });
    Bounded(rx)
}

/// One stream of a child as it drains: the time of its first byte from the spawn request, seen
/// live, and its bytes once it closes.
struct Drain {
    first: Arc<Mutex<Option<Duration>>>,
    bytes: mpsc::Receiver<Vec<u8>>,
}

impl Drain {
    fn start(stream: Option<Box<dyn io::Read + Send>>, spawned: Instant) -> Self {
        let first: Arc<Mutex<Option<Duration>>> = Arc::default();
        let (tx, bytes) = mpsc::channel();
        let seen = Arc::clone(&first);
        thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut stream) = stream {
                let mut buf = [0u8; 4096];
                loop {
                    match stream.read(&mut buf) {
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            seen.lock()
                                .unwrap()
                                .get_or_insert_with(|| spawned.elapsed());
                            bytes.extend_from_slice(&buf[..n]);
                        }
                    }
                }
            }
            let _ = tx.send(bytes);
        });
        Self { first, bytes }
    }

    fn first(&self) -> Option<Duration> {
        *self.first.lock().unwrap()
    }

    /// The stream's bytes, once it closes before `deadline`.
    fn join(&self, name: &str, deadline: Instant) -> Vec<u8> {
        let left = deadline.saturating_duration_since(Instant::now());
        self.bytes.recv_timeout(left).unwrap_or_else(|e| {
            panic!("the child's {name} did not close within {PATIENCE:?} of its spawn request: {e}")
        })
    }
}

/// A child the test owns, guarded from the moment it is spawned, with both streams draining.
/// Dropped before it is reaped, by a panic in the test's setup or at a deadline, it kills and
/// reaps the child, so no failure leaves a process behind.
struct OwnedChild {
    child: Option<Child>,
    spawned: Instant,
    stdout: Option<Drain>,
    stderr: Option<Drain>,
}

impl Drop for OwnedChild {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl OwnedChild {
    /// Spawns `command` with no input and both outputs piped, and starts draining them.
    fn spawn(command: &mut Command) -> Self {
        let spawned = Instant::now();
        let child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut owned = Self {
            child: Some(child),
            spawned,
            stdout: None,
            stderr: None,
        };
        let child = owned.child.as_mut().unwrap();
        let stdout = child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn io::Read + Send>);
        let stderr = child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn io::Read + Send>);
        owned.stdout = Some(Drain::start(stdout, spawned));
        owned.stderr = Some(Drain::start(stderr, spawned));
        owned
    }

    /// The child's output once it exits and both streams close, all within [`PATIENCE`] of the
    /// spawn request; past that the child is killed and the test fails. A first byte is "first
    /// output", not proof of entering main: a client that talks to the service first writes only
    /// after its socket I/O.
    fn finish(mut self) -> Output {
        let deadline = self.spawned + PATIENCE;
        let (stdout, stderr) = (self.stdout.take().unwrap(), self.stderr.take().unwrap());
        let status = loop {
            let child = self.child.as_mut().unwrap();
            if let Some(status) = child.try_wait().unwrap() {
                self.child = None;
                break status;
            }
            if Instant::now() >= deadline {
                // The panic drops `self`, which kills and reaps the child.
                match (stdout.first(), stderr.first()) {
                    (None, None) => panic!(
                        "no output before deadline: the heavy client wrote nothing within {PATIENCE:?} of its spawn request"
                    ),
                    (out, err) => panic!(
                        "client did not finish: first output on stdout at {out:?}, on stderr at {err:?}, after its spawn request; no exit within {PATIENCE:?}"
                    ),
                }
            }
            thread::sleep(Duration::from_millis(10));
        };
        let exited = self.spawned.elapsed();
        // Printed before the joins, so a drain that misses its deadline still leaves the timeline.
        eprintln!(
            "heavy client timeline: first stdout byte {:?}, first stderr byte {:?}, exit {exited:?}, each from its spawn request",
            stdout.first(),
            stderr.first(),
        );
        let out_bytes = stdout.join("stdout", deadline);
        let err_bytes = stderr.join("stderr", deadline);
        Output {
            status,
            stdout: out_bytes,
            stderr: err_bytes,
        }
    }
}

fn run_within(command: &mut Command) -> Output {
    OwnedChild::spawn(command).finish()
}

/// A socket in front of the service for one client: it passes every byte on and keeps each line
/// the client sends, so a test counts the client's requests.
struct CountingProxy {
    path: PathBuf,
    sent: Arc<Mutex<Vec<String>>>,
}

impl CountingProxy {
    fn start(h: &Harness) -> Self {
        let path = h.root.join("proxy.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let service = h.socket();
        let sent = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&sent);
        thread::spawn(move || {
            let Ok((client, _)) = listener.accept() else {
                return;
            };
            let upstream = UnixStream::connect(&service).unwrap();
            let mut to_service = upstream.try_clone().unwrap();
            let mut to_client = client.try_clone().unwrap();
            thread::spawn(move || {
                let mut from_service = upstream;
                let _ = io::copy(&mut from_service, &mut to_client);
                let _ = to_client.shutdown(Shutdown::Both);
            });
            let mut from_client = BufReader::new(client);
            let mut line = String::new();
            while from_client.read_line(&mut line).unwrap_or(0) > 0 {
                seen.lock().unwrap().push(line.clone());
                if to_service.write_all(line.as_bytes()).is_err() {
                    break;
                }
                line.clear();
            }
            let _ = to_service.shutdown(Shutdown::Both);
        });
        Self { path, sent }
    }

    fn sent(&self) -> Vec<String> {
        self.sent.lock().unwrap().clone()
    }
}

#[test]
fn two_submits_with_one_slot_run_in_order_and_the_second_reuses_the_slot() {
    let h = Harness::new(&["ada", "bo"], 1).start(None);
    let mode = fs::metadata(h.socket()).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "the socket is owner-only");

    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    let (b, _, _) = submitted(h.submit("bo", "k1", CHECK, &[]));
    assert_eq!(h.runner.wait_starts(1), vec![a]);
    eventually("the second run is held for the busy slot", || {
        h.list().hold.is_some_and(|hold| hold.contains("busy"))
    });
    let view = h.list();
    assert_eq!(ids(&view.running), vec![a]);
    assert!(view.queued.is_empty(), "{view:?}");
    assert_eq!(view.others.queued, 1, "{view:?}");
    assert_eq!(ids(&h.list_as(&h.cred("bo")).queued), vec![b]);
    assert_eq!(h.runner.starts(), 1, "the second run waits for the slot");

    h.runner.finish(a, 0);
    assert_eq!(h.runner.wait_starts(2), vec![a, b]);
    let takes = h.slots.state.lock().unwrap().takes.clone();
    assert_eq!(
        takes.iter().map(|(slot, _)| *slot).collect::<Vec<_>>(),
        vec![0, 0],
        "both runs took the one slot"
    );
    assert!(takes[0].1.starts_with("ada run=r1 "), "{takes:?}");
    assert!(takes[1].1.starts_with("bo run=r2 "), "{takes:?}");
    assert_eq!(h.slots.state.lock().unwrap().most_busy, 1);

    h.runner.finish(b, 0);
    let end = h.wait("bo", b, None);
    assert_eq!(protocol::exit_code(&end), 0);
    assert!(h.slots.hold().is_none(), "the slot is free again");
    let released = h.slots.state.lock().unwrap().releases.clone();
    assert_eq!(
        released,
        takes
            .iter()
            .map(|(_, line)| line.clone())
            .collect::<Vec<_>>(),
        "each confirmed end freed its own slot once"
    );
    assert!(h.list().held.is_empty());
}

#[test]
fn a_waiting_client_is_woken_by_the_run_ending() {
    let h = Harness::new(&["ada"], 1).start(None);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    h.runner.wait_starts(1);

    let proxy = CountingProxy::start(&h);
    let socket = proxy.path.clone();
    let cred = h.cred("ada");
    let waiter = bounded(move || {
        let mut client = Client::connect(&socket).unwrap();
        client
            .wait(&cred, a, Some(PATIENCE.as_secs()), |_| {})
            .unwrap()
    });
    // Once the service counts the waiter, it is blocked on the service's condition variable.
    eventually("the client waits", || h.list().waiters == 1);
    // A client that polled would send more requests meanwhile, at any plausible interval.
    thread::sleep(Duration::from_secs(2));
    let finished = Instant::now();
    h.runner.finish(a, 3);

    let end = waiter.join("the woken wait");
    // Well under the 30 s status interval, which would also end a wait that nothing woke.
    assert!(
        finished.elapsed() < PATIENCE,
        "the end did not wake the client: {:?}",
        finished.elapsed()
    );
    assert_eq!(
        end,
        Reply::End {
            id: a,
            state: State::Failed,
            code: Some(3),
            reason: None,
            held: None,
        }
    );
    let sent = proxy.sent();
    assert_eq!(
        sent.len(),
        2,
        "a hello and one wait, nothing more: {sent:?}"
    );
    assert!(sent[0].contains("\"hello\""), "{sent:?}");
    assert!(
        matches!(
            protocol::parse::<Op>(sent[1].trim_end()),
            Ok(Op::Wait { id, .. }) if id == a
        ),
        "{sent:?}"
    );
    assert_eq!(protocol::exit_code(&end), 3);
    assert_eq!(
        protocol::end_line(a, State::Failed, 3),
        "heavy: r1 failed exit 3"
    );
}

#[test]
fn a_client_that_drops_mid_run_reconnects_to_the_same_run_with_no_second_start() {
    let h = Harness::new(&["ada"], 1)
        .status_every(Duration::from_millis(50))
        .start(None);
    let op = h.submit_op("ada", "k1", CHECK, &[]);
    let (a, _, _) = submitted(h.client().call(&op).unwrap());
    h.runner.wait_starts(1);

    // A raw client starts a wait and then goes away mid-run.
    {
        let mut stream = UnixStream::connect(h.socket()).unwrap();
        stream.set_read_timeout(Some(READ_LIMIT)).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let hello = format!("{{\"hello\":{}}}\n", protocol::VERSION);
        stream.write_all(hello.as_bytes()).unwrap();
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(line.contains("\"hello\""), "{line}");
        let wait = serde_json::to_string(&Op::Wait {
            credential: h.cred("ada"),
            id: a,
            timeout_secs: None,
        })
        .unwrap();
        stream.write_all(format!("{wait}\n").as_bytes()).unwrap();
        eventually("the raw client waits", || h.list().waiters == 1);
    }
    // The next progress line finds the client gone, and the wait ends.
    eventually("the dropped client's wait ends", || h.list().waiters == 0);
    eventually("the run is recorded as running", || {
        h.list()
            .running
            .first()
            .is_some_and(|r| r.state == State::Running)
    });

    let mut again = h.client();
    let (same, state, dedup) = submitted(again.call(&op).unwrap());
    assert_eq!((same, state, dedup), (a, State::Running, true));
    h.runner.finish(a, 0);
    let end = again
        .wait(&h.cred("ada"), a, Some(PATIENCE.as_secs()), |_| {})
        .unwrap();
    assert_eq!(
        end,
        Reply::End {
            id: a,
            state: State::Ok,
            code: Some(0),
            reason: None,
            held: None,
        }
    );
    let result = Op::RunResult {
        credential: h.cred("ada"),
        id: a,
    };
    match h.client().call(&result).unwrap() {
        Reply::RunResult { run } => {
            assert_eq!((run.state, run.code), (State::Ok, Some(0)));
        }
        other => panic!("result gave {other:?}"),
    }
    assert_eq!(h.runner.starts(), 1, "the run started once");
}

#[test]
fn a_second_submit_with_the_same_key_returns_the_same_id() {
    let h = Harness::new(&["ada"], 1).start(None);
    let env = [("RUST_LOG", "quiet-value-7f3")];
    let (first, _, dedup) = submitted(h.submit("ada", "k1", CHECK, &env));
    assert!(!dedup);
    match h.submit("ada", "k2", CHECK, &env) {
        Reply::Denied { reason } => assert!(reason.contains("one at a time"), "{reason}"),
        other => panic!("a second live run of one holder was not denied: {other:?}"),
    }
    // The key lookup comes before the check: with the build folder gone, the check would deny,
    // and the same key still gets its run back.
    fs::remove_dir(h.config.disk.join("hylla-build-wt-ada")).unwrap();
    let (second, _, dedup) = submitted(h.submit("ada", "k1", CHECK, &env));
    assert_eq!(second, first);
    assert!(dedup);

    let changed = h.submit("ada", "k1", &["cargo", "build", "--locked"], &env);
    assert_eq!(
        changed,
        Reply::Denied {
            reason: "key reused with a different request".into()
        }
    );
    assert_eq!(h.runner.wait_starts(1), vec![first]);
    h.runner.finish(first, 0);
    let end = h.wait("ada", first, None);
    assert_eq!(protocol::exit_code(&end), 0);
    assert_eq!(h.runner.starts(), 1);

    let audit = h.audit();
    assert_eq!(h.audit_events("dedup-hit").len(), 1);
    let text = serde_json::to_string(&audit).unwrap();
    assert!(text.contains("RUST_LOG"), "the audit names env keys");
    assert!(
        !text.contains("quiet-value-7f3"),
        "the audit never holds an env value"
    );
}

#[test]
fn a_denied_request_starts_nothing_and_gives_its_reason() {
    let h = Harness::new(&["ada"], 1).start(None);
    let shell = h.submit("ada", "k1", &["sh", "-c", "true"], &[]);
    match &shell {
        Reply::Denied { reason } => assert!(reason.contains("\"sh\" is not allowed"), "{reason}"),
        other => panic!("not denied: {other:?}"),
    }
    assert_eq!(protocol::exit_code(&shell), protocol::exit::DENIED);
    let ci = h.submit("ada", "k2", CHECK, &[("CI", "1")]);
    match &ci {
        Reply::Denied { reason } => assert!(reason.contains("env key \"CI\""), "{reason}"),
        other => panic!("not denied: {other:?}"),
    }

    let view = h.list();
    assert!(view.running.is_empty() && view.queued.is_empty() && view.finished.is_empty());
    assert_eq!(h.runner.starts(), 0);
    assert_eq!(h.audit_events("denied").len(), 2);
    for event in ["submitted", "queued", "admitted"] {
        assert!(
            h.audit_events(event).is_empty(),
            "a denied request was {event}"
        );
    }
}

#[test]
fn a_peer_of_another_uid_is_refused() {
    let h = Harness::new(&["ada"], 1);
    let our_uid = fs::metadata(&h.root).unwrap().uid();
    let h = h.start(Some(our_uid.wrapping_add(1)));

    match Client::connect(&h.socket()) {
        Err(ClientError::Gone) => {}
        Err(e) => panic!("refused for another reason: {e}"),
        Ok(_) => panic!("a peer of another uid was served"),
    }
    eventually("the refusal is audited", || {
        !h.audit_events("connect-denied").is_empty()
    });
    let denied = &h.audit_events("connect-denied")[0];
    assert_eq!(denied["peer_uid"], our_uid);
    assert_eq!(h.runner.starts(), 0);
}

#[test]
fn a_holder_lists_and_acks_only_its_own_notices() {
    let h = Harness::new(&["ada", "bo"], 2).start(None);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    let (b, _, _) = submitted(h.submit("bo", "k1", CHECK, &[]));
    h.runner.wait_starts(2);
    let ada_submitted = h.event(a, EventKind::Submitted);
    let bo_submitted = h.event(b, EventKind::Submitted);

    let ada = h.notices("ada");
    assert_eq!(
        ada.iter().map(|r| r.event.id.clone()).collect::<Vec<_>>(),
        vec![ada_submitted.clone()]
    );
    assert!(ada.iter().all(|r| r.event.holder == "ada"));

    let mut client = h.client();
    // A notice is settled only once it was handed out: a pending one gets the no-notice refusal.
    let early = client
        .call(&Op::NoticeAck {
            credential: h.cred("ada"),
            event: ada_submitted.clone(),
            holder: "ada".into(),
            item: "entry-1".into(),
        })
        .unwrap();
    assert!(
        denied(early, "an ack of a notice never handed out").contains("no notice"),
        "an unclaimed notice was settled"
    );
    assert!(matches!(
        h.notices("ada")[0].delivery,
        Delivery::Pending { .. }
    ));
    assert_eq!(event_ids(&h.claim("ada")), vec![ada_submitted.clone()]);
    assert_eq!(event_ids(&h.claim("bo")), vec![bo_submitted.clone()]);

    let stolen = client
        .call(&Op::NoticeAck {
            credential: h.cred("bo"),
            event: ada_submitted.clone(),
            holder: "bo".into(),
            item: "entry-1".into(),
        })
        .unwrap();
    match &stolen {
        Reply::Denied { reason } => assert!(reason.contains("no notice"), "{reason}"),
        other => panic!("bo acked ada's notice: {other:?}"),
    }
    let acked = client
        .call(&Op::NoticeAck {
            credential: h.cred("ada"),
            event: ada_submitted.clone(),
            holder: "ada".into(),
            item: "entry-1".into(),
        })
        .unwrap();
    assert_eq!(
        acked,
        Reply::NoticeSettled {
            event: ada_submitted,
            delivery: Delivery::Delivered {
                item_id: "entry-1".into()
            },
        }
    );
    assert!(h.notices("ada").is_empty());

    let uncertain = client
        .call(&Op::NoticeUncertain {
            credential: h.cred("bo"),
            event: bo_submitted.clone(),
            holder: "bo".into(),
            reason: "the board write timed out".into(),
        })
        .unwrap();
    assert!(
        matches!(uncertain, Reply::NoticeSettled { .. }),
        "{uncertain:?}"
    );
    let bo = h.notices("bo");
    assert_eq!(bo.len(), 1);
    assert_eq!(bo[0].event.id, bo_submitted);
    assert!(matches!(bo[0].delivery, Delivery::Uncertain { .. }));
    assert_eq!(h.audit_events("notice-acked").len(), 1);
    assert_eq!(h.audit_events("notice-report-denied").len(), 2);
    assert_eq!(h.audit_events("notice-uncertain").len(), 1);

    h.runner.finish(a, 0);
    h.runner.finish(b, 0);
}

#[test]
fn a_returned_wait_leaves_the_notice_pending_until_it_is_acked() {
    let h = Harness::new(&["ada"], 1).start(None);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    h.runner.wait_starts(1);
    h.runner.finish(a, 0);
    let end = h.wait("ada", a, None);
    assert!(
        matches!(
            end,
            Reply::End {
                state: State::Ok,
                ..
            }
        ),
        "{end:?}"
    );

    let ended = h.event(a, EventKind::Ended);
    let ended_of = |records: &[Record]| {
        records
            .iter()
            .find(|r| r.event.id == ended)
            .expect("the ended notice is owed")
            .clone()
    };
    // A look marks nothing.
    for _ in 0..2 {
        let record = ended_of(&h.notices("ada"));
        assert!(matches!(record.delivery, Delivery::Pending { .. }));
        assert!(!record.maybe_sent);
    }

    // Claimed once, it shows as claimed, says it may already be written, and is owed still.
    let claimed = ended_of(&h.claim("ada"));
    assert!(
        matches!(claimed.delivery, Delivery::Claimed { .. }),
        "{claimed:?}"
    );
    assert!(claimed.maybe_sent);
    let shown = ended_of(&h.notices("ada"));
    assert_eq!(shown.delivery, claimed.delivery);
    // A second claim hands out nothing.
    assert!(h.claim("ada").is_empty());

    let acked = h
        .client()
        .call(&Op::NoticeAck {
            credential: h.cred("ada"),
            event: ended.clone(),
            holder: "ada".into(),
            item: "entry-9".into(),
        })
        .unwrap();
    assert!(matches!(acked, Reply::NoticeSettled { .. }), "{acked:?}");
    let left = h.notices("ada");
    assert_eq!(
        left.iter().map(|r| r.event.id.clone()).collect::<Vec<_>>(),
        vec![h.event(a, EventKind::Submitted)],
        "only the unacked submitted notice is still owed"
    );
}

#[test]
fn queued_runs_start_in_submit_order() {
    let h = Harness::new(&["ada", "bo", "cy"], 1).start(None);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    let (b, _, _) = submitted(h.submit("bo", "k1", CHECK, &[]));
    let (c, _, _) = submitted(h.submit("cy", "k1", CHECK, &[]));
    assert_eq!(h.runner.wait_starts(1), vec![a]);
    eventually("the other two queue", || h.list().others.queued == 2);
    assert_eq!(ids(&h.list_as(&h.cred("bo")).queued), vec![b]);
    assert_eq!(ids(&h.list_as(&h.cred("cy")).queued), vec![c]);

    h.runner.finish(a, 0);
    assert_eq!(h.runner.wait_starts(2), vec![a, b]);
    assert!(h.list_as(&h.cred("bo")).queued.is_empty());
    assert_eq!(ids(&h.list_as(&h.cred("cy")).queued), vec![c]);
    h.runner.finish(b, 0);
    assert_eq!(h.runner.wait_starts(3), vec![a, b, c]);
    h.runner.finish(c, 0);
}

#[test]
fn a_client_of_another_protocol_version_is_told_to_rebuild() {
    let h = Harness::new(&["ada"], 1).start(None);
    let mut stream = UnixStream::connect(h.socket()).unwrap();
    stream.set_read_timeout(Some(PATIENCE)).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let hello = format!("{{\"hello\":{}}}\n", protocol::VERSION + 1);
    stream.write_all(hello.as_bytes()).unwrap();
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    match serde_json::from_str::<Reply>(&line).unwrap() {
        Reply::Refused { reason } => assert!(reason.starts_with("rebuild heavy"), "{reason}"),
        other => panic!("not refused: {other:?}"),
    }
    let mut rest = String::new();
    assert_eq!(
        reader.read_line(&mut rest).unwrap(),
        0,
        "still open: {rest}"
    );
}

#[test]
fn a_line_over_the_cap_gets_an_error_and_the_connection_closes() {
    let h = Harness::new(&["ada"], 1).start(None);
    let mut stream = UnixStream::connect(h.socket()).unwrap();
    stream.set_read_timeout(Some(PATIENCE)).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let hello = format!("{{\"hello\":{}}}\n", protocol::VERSION);
    stream.write_all(hello.as_bytes()).unwrap();
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert!(line.contains("\"hello\""), "{line}");
    // One byte over the cap and no newline: the service reads all of it before it refuses.
    stream
        .write_all(&vec![b'a'; protocol::MAX_LINE + 1])
        .unwrap();
    line.clear();
    reader.read_line(&mut line).unwrap();
    match serde_json::from_str::<Reply>(&line).unwrap() {
        Reply::Error { message } => assert!(message.contains("64 KiB"), "{message}"),
        other => panic!("not an error: {other:?}"),
    }
    line.clear();
    assert_eq!(
        reader.read_line(&mut line).unwrap(),
        0,
        "still open: {line}"
    );
}

#[test]
fn a_second_service_on_the_same_folder_fails_and_leaves_the_first_serving() {
    let h = Harness::new(&["ada"], 1).start(None);
    let err = match service::start(h.parts()) {
        Err(e) => format!("{e:#}"),
        Ok(_) => panic!("a second service started on the same folder"),
    };
    assert!(err.contains("serve.lock"), "{err}");
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    assert_eq!(h.runner.wait_starts(1), vec![a]);
    h.runner.finish(a, 0);
}

#[test]
fn a_stale_socket_file_is_replaced_by_an_owner_only_socket() {
    let h = Harness::new(&["ada"], 1);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&h.config.state_dir)
        .unwrap();
    fs::write(
        h.config.state_dir.join(service::SOCKET_FILE),
        b"left by a dead service",
    )
    .unwrap();
    let h = h.start(None);
    let meta = fs::metadata(h.socket()).unwrap();
    assert!(meta.file_type().is_socket());
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    assert!(h.list().running.is_empty());
}

#[test]
fn a_wait_that_runs_out_of_time_says_so_and_a_huge_timeout_is_no_deadline() {
    let h = Harness::new(&["ada"], 1).start(None);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    h.runner.wait_starts(1);
    h.wait_running(a);

    let reply = h.wait("ada", a, Some(1));
    assert_eq!(
        reply,
        Reply::Timeout {
            id: a,
            state: State::Running
        }
    );
    assert_eq!(protocol::exit_code(&reply), protocol::exit::TIMEOUT);

    let socket = h.socket();
    let cred = h.cred("ada");
    let waiter = bounded(move || {
        Client::connect(&socket)
            .unwrap()
            .wait(&cred, a, Some(u64::MAX), |_| {})
            .unwrap()
    });
    eventually("the client waits", || h.list().waiters == 1);
    h.runner.finish(a, 0);
    let end = waiter.join("the wait with a huge timeout");
    assert!(
        matches!(
            end,
            Reply::End {
                state: State::Ok,
                ..
            }
        ),
        "{end:?}"
    );
}

/// The hold of each progress line the holder's wait on `id` hears within one second.
fn holds_heard(h: &Harness, holder: &str, id: RunId) -> Vec<Option<String>> {
    let mut holds = Vec::new();
    let reply = h
        .client()
        .wait(&h.cred(holder), id, Some(1), |progress| {
            if let Reply::Waiting { hold, .. } = progress {
                holds.push(hold.clone());
            }
        })
        .unwrap();
    assert!(matches!(reply, Reply::Timeout { .. }), "{reply:?}");
    holds
}

#[test]
fn a_queued_client_hears_why_its_run_waits() {
    let h = Harness::new(&["ada", "bo", "cy"], 1)
        .status_every(Duration::from_millis(50))
        .start(None);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    let (b, _, _) = submitted(h.submit("bo", "k1", CHECK, &[]));
    let (c, _, _) = submitted(h.submit("cy", "k1", CHECK, &[]));
    assert_eq!(h.runner.wait_starts(1), vec![a]);
    eventually("the head is held for the busy slot", || {
        h.list().hold.is_some_and(|hold| hold.contains("busy"))
    });

    let heard = holds_heard(&h, "bo", b);
    assert!(
        heard
            .iter()
            .any(|hold| hold.as_deref().is_some_and(|hold| hold.contains("busy"))),
        "{heard:?}"
    );
    let heard = holds_heard(&h, "cy", c);
    assert!(
        heard
            .iter()
            .any(|hold| hold.as_deref() == Some("queued behind 1 runs")),
        "{heard:?}"
    );

    h.runner.finish(a, 0);
    h.runner.wait_starts(2);
    h.runner.finish(b, 0);
    h.runner.wait_starts(3);
    h.runner.finish(c, 0);
}

#[test]
fn a_failed_slot_take_ends_the_run_and_keeps_its_claim_until_a_reconcile_on_proof() {
    let mut h = Harness::new(&["ada", "bo"], 1).start(None);
    h.slots.state.lock().unwrap().fail_takes = true;
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    match h.wait("ada", a, None) {
        Reply::End {
            id,
            state: State::Cancelled,
            code: None,
            reason: Some(reason),
            held: Some(held),
        } if id == a => {
            assert_eq!(reason, ADMISSION_FAILED);
            assert_eq!(held, CAPACITY_HELD);
        }
        other => panic!("the failed take did not end the wait: {other:?}"),
    }
    // A failed take may have left its lock in place: nothing affirms the slot is free. The
    // requester hears only that capacity is held; the audit line keeps the take's error and why.
    let view = h.list();
    assert_eq!(ids(&view.held), vec![a], "{view:?}");
    assert_eq!(
        view.held[0].held.as_deref(),
        Some(CAPACITY_HELD),
        "{view:?}"
    );
    let failed = h.audit_events("admission-failed");
    assert!(
        failed.iter().any(|line| {
            line["error"]
                .as_str()
                .is_some_and(|e| e.contains("taking a slot failed"))
                && line["held"]
                    .as_str()
                    .is_some_and(|held| held.contains("may be left in place"))
        }),
        "{failed:?}"
    );
    assert!(
        view.queued.is_empty() && view.running.is_empty(),
        "{view:?}"
    );
    assert_eq!(h.audit_events("admission-failed").len(), 1);
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(
            slots.seen,
            vec![Some("admitting".to_string())],
            "admitting is recorded before the take"
        );
        assert!(slots.takes.is_empty() && slots.releases.is_empty());
    }

    // The queue goes on once takes work; the failed run never starts.
    h.slots.state.lock().unwrap().fail_takes = false;
    let (b, _, _) = submitted(h.submit("bo", "k1", CHECK, &[]));
    assert_eq!(h.runner.wait_starts(1), vec![b]);
    h.runner.finish(b, 0);
    assert_eq!(protocol::exit_code(&h.wait("bo", b, None)), 0);
    assert!(h.slots.hold().is_none(), "the confirmed end freed its slot");

    h.service.take().unwrap().stop();
    let h = h.start(None);
    let leftovers = h.audit_events("leftover");
    assert_eq!(leftovers.len(), 1, "{leftovers:?}");
    assert_eq!(leftovers[0]["id"], a.to_string());
    assert_eq!(ids(&h.list().held), vec![a]);
    assert_eq!(h.runner.starts(), 1);
}

#[test]
fn a_hold_check_that_panics_stops_the_scheduler_ends_the_queue_and_denies_every_later_submit() {
    let h = Harness::new(&["ada", "bo"], 1).start(None);
    h.slots.state.lock().unwrap().panic_hold = true;
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    eventually("the list shows the scheduler stopped", || {
        h.list().scheduler.is_some()
    });
    let view = h.list();
    let down = view.scheduler.clone().unwrap();
    assert!(down.contains("the scheduler is not running"), "{down}");
    assert!(down.contains("hold check panicked"), "{down}");
    assert_eq!(view.hold.as_deref(), Some(down.as_str()), "{view:?}");
    // Nothing will start the queued run, so it ends and its wait returns.
    assert!(view.queued.is_empty(), "{view:?}");
    assert!(
        view.held.is_empty(),
        "a run that took no slot holds none: {view:?}"
    );
    match h.wait("ada", a, None) {
        Reply::End {
            id,
            state: State::Cancelled,
            reason: Some(reason),
            ..
        } if id == a => {
            assert!(reason.contains("the scheduler is not running"), "{reason}");
            assert!(reason.contains("hold check panicked"), "{reason}");
        }
        other => panic!("the queued run's wait did not end: {other:?}"),
    }

    let reason = denied(
        h.submit("bo", "k1", CHECK, &[]),
        "a submit to a stopped scheduler",
    );
    assert!(reason.contains("the scheduler is not running"), "{reason}");
    assert_eq!(h.audit_events("scheduler-stopped").len(), 1);
    assert_eq!(h.runner.starts(), 0);
    assert!(h.slots.state.lock().unwrap().takes.is_empty());
}

#[test]
fn a_slot_take_that_panics_ends_its_run_keeps_its_claim_and_stops_the_scheduler() {
    let h = Harness::new(&["ada", "bo"], 1).start(None);
    h.slots.state.lock().unwrap().panic_take = true;
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    match h.wait("ada", a, None) {
        Reply::End {
            id,
            state: State::Cancelled,
            reason: Some(reason),
            ..
        } if id == a => assert_eq!(reason, ADMISSION_FAILED),
        other => panic!("the panicking take did not end the wait: {other:?}"),
    }
    let failed = h.audit_events("admission-failed");
    assert!(
        failed.iter().any(|line| line["error"]
            .as_str()
            .is_some_and(|e| e.contains("taking a slot panicked"))),
        "{failed:?}"
    );
    eventually("the list shows the scheduler stopped", || {
        h.list().scheduler.is_some()
    });
    let view = h.list();
    // The take may have left its lock in place, so the claim is kept.
    assert_eq!(ids(&view.held), vec![a], "{view:?}");

    h.slots.state.lock().unwrap().panic_take = false;
    let reason = denied(
        h.submit("bo", "k1", CHECK, &[]),
        "a submit to a stopped scheduler",
    );
    assert!(reason.contains("the scheduler is not running"), "{reason}");
    let stopped = h.audit_events("scheduler-stopped");
    assert_eq!(stopped.len(), 1, "{stopped:?}");
    assert!(
        stopped[0]["reason"]
            .as_str()
            .is_some_and(|why| why.contains("taking a slot panicked")),
        "{stopped:?}"
    );
    assert_eq!(h.runner.starts(), 0);
}

#[test]
fn a_run_whose_runner_lets_go_of_it_ends_its_wait_and_keeps_its_slot_held() {
    let h = Harness::new(&["ada", "bo", "cy"], 2).start(None);
    let dropped_end = |id| Reply::End {
        id,
        state: State::Failed,
        code: None,
        reason: Some(DROPPED.into()),
        held: Some(CAPACITY_HELD.into()),
    };
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    h.runner.wait_starts(1);
    h.wait_running(a);
    drop(h.runner.let_go(a));
    assert_eq!(h.wait("ada", a, None), dropped_end(a));

    // Let go inside the runner's start, too.
    h.runner.misbehave(Misbehave::Drop);
    let (b, _, _) = submitted(h.submit("bo", "k1", CHECK, &[]));
    assert_eq!(h.wait("bo", b, None), dropped_end(b));

    // Nothing affirmed that either run's work is gone, so neither slot is freed.
    assert!(h.slots.state.lock().unwrap().releases.is_empty());
    let view = h.list();
    assert_eq!(ids(&view.held), vec![a], "{view:?}");
    assert_eq!(view.others.held, 1, "{view:?}");
    let bo_view = h.list_as(&h.cred("bo"));
    assert_eq!(ids(&bo_view.held), vec![b], "{bo_view:?}");
    assert!(
        view.held
            .iter()
            .chain(&bo_view.held)
            .all(|r| r.held.as_deref() == Some(CAPACITY_HELD)),
        "{view:?} {bo_view:?}"
    );
    let (c, _, _) = submitted(h.submit("cy", "k1", CHECK, &[]));
    eventually("the third run is held for the busy slots", || {
        h.list().hold.is_some_and(|hold| hold.contains("busy"))
    });
    assert_eq!(ids(&h.list_as(&h.cred("cy")).queued), vec![c]);
    assert_eq!(h.runner.starts(), 2);
}

#[test]
fn a_runner_that_panics_ends_its_wait_keeps_its_slot_and_the_queue_goes_on() {
    let h = Harness::new(&["ada", "bo"], 2).start(None);
    h.runner.misbehave(Misbehave::Panic);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    assert_eq!(
        h.wait("ada", a, None),
        Reply::End {
            id: a,
            state: State::Failed,
            code: None,
            reason: Some(START_FAILED.into()),
            held: Some(CAPACITY_HELD.into()),
        }
    );
    assert_start_failure_audited(&h, a, "the runner panicked");
    let (b, _, _) = submitted(h.submit("bo", "k1", CHECK, &[]));
    assert_eq!(h.runner.wait_starts(2), vec![a, b]);
    let view = h.list();
    assert_eq!(ids(&view.held), vec![a], "{view:?}");
    assert_eq!(view.held[0].held.as_deref(), Some(CAPACITY_HELD));
    let takes = h.slots.state.lock().unwrap().takes.clone();
    assert_eq!(
        takes.iter().map(|(slot, _)| *slot).collect::<Vec<_>>(),
        vec![0, 1],
        "the second run took the other slot"
    );

    h.runner.finish(b, 0);
    assert_eq!(protocol::exit_code(&h.wait("bo", b, None)), 0);
    let releases = h.slots.state.lock().unwrap().releases.clone();
    assert_eq!(
        releases,
        vec![takes[1].1.clone()],
        "only the confirmed end freed its slot"
    );
}

#[test]
fn a_start_error_ends_the_wait_and_keeps_the_slot_held() {
    let h = Harness::new(&["ada"], 1).start(None);
    h.runner.misbehave(Misbehave::Uncertain);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    assert_eq!(
        h.wait("ada", a, None),
        Reply::End {
            id: a,
            state: State::Failed,
            code: None,
            reason: Some(START_FAILED.into()),
            held: Some(CAPACITY_HELD.into()),
        }
    );
    assert_start_failure_audited(&h, a, "the spawn was refused");
    let view = h.list();
    assert_eq!(ids(&view.held), vec![a], "{view:?}");
    assert_eq!(view.held[0].held.as_deref(), Some(CAPACITY_HELD));
    assert!(h.slots.hold().is_some(), "the one slot stays held");
    assert!(h.slots.state.lock().unwrap().releases.is_empty());
}

/// The `start-failed` audit line of `id` keeps the runner's own reason `why`.
fn assert_start_failure_audited(h: &Harness, id: RunId, why: &str) {
    let failed = h.audit_events("start-failed");
    assert!(
        failed
            .iter()
            .any(|line| line["id"] == id.to_string() && line["reason"] == why),
        "{failed:?}"
    );
}

const MAY_LIVE: &str = "the process group may still have members";

#[test]
fn an_exit_the_runner_cannot_confirm_reports_its_code_and_keeps_the_slot_held() {
    let h = Harness::new(&["ada", "bo"], 1).start(None);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    h.runner.wait_starts(1);
    h.wait_running(a);
    h.runner.finish_held(a, 0, MAY_LIVE);
    assert_eq!(
        h.wait("ada", a, None),
        Reply::End {
            id: a,
            state: State::Ok,
            code: Some(0),
            reason: None,
            held: Some(CAPACITY_HELD.into()),
        }
    );
    let (b, _, _) = submitted(h.submit("bo", "k1", CHECK, &[]));
    eventually("the next run is held for the kept slot", || {
        h.list().hold.is_some_and(|hold| hold.contains("busy"))
    });
    let view = h.list();
    assert_eq!(view.others.queued, 1, "{view:?}");
    assert_eq!(ids(&h.list_as(&h.cred("bo")).queued), vec![b]);
    assert_eq!(ids(&view.held), vec![a]);
    assert_eq!(view.held[0].held.as_deref(), Some(CAPACITY_HELD));
    assert!(
        !serde_json::to_string(&view).unwrap().contains(MAY_LIVE),
        "the runner's reason stays with the operator: {view:?}"
    );
    assert_eq!(h.runner.starts(), 1);
    assert!(h.slots.state.lock().unwrap().releases.is_empty());
}

#[test]
fn a_restart_audits_the_run_the_last_service_left_live() {
    let mut h = Harness::new(&["ada"], 1).start(None);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    h.runner.wait_starts(1);
    h.wait_running(a);
    h.service.take().unwrap().stop();
    // Let go after the stop, the run is left to the next start's recovery.
    drop(h.runner.let_go(a));

    let h = h.start(None);
    let leftovers = h.audit_events("leftover");
    assert_eq!(leftovers.len(), 1, "{leftovers:?}");
    assert_eq!(leftovers[0]["id"], a.to_string());
    assert_eq!(leftovers[0]["interrupted"], "running");
    assert!(h.list().running.is_empty());
}

/// An owner-only file in `dir` holding `text`, as the client reads a credential from.
fn credential_file(dir: &Path, text: &str) -> PathBuf {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let path = dir.join("credential");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .unwrap();
    file.write_all(text.as_bytes()).unwrap();
    path
}

#[test]
fn the_heavy_client_exits_with_a_failed_runs_code_and_names_it_last() {
    let h = Harness::new(&["ada"], 1).start(None);
    // Guarded and draining from its spawn, so a failure in the steps below still reaps it.
    let secrets = tempfile::tempdir().unwrap();
    let child = OwnedChild::spawn(
        Command::new(env!("CARGO_BIN_EXE_heavy"))
            .env(
                "HEAVY_CREDENTIAL_FILE",
                credential_file(secrets.path(), h.cred("ada").expose()),
            )
            .arg("--socket")
            .arg(h.socket())
            .args(["run", "--holder", "ada", "--key", "k1", "--checkout"])
            .arg(&h.lanes["ada"])
            .arg("--")
            .args(CHECK),
    );
    let a = h.runner.wait_starts(1)[0];
    h.runner.finish(a, 3);
    let out = child.finish();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{stderr}");
    assert_eq!(
        stderr.lines().last(),
        Some("heavy: r1 failed exit 3"),
        "{stderr}"
    );
    // The fixture runner writes no output file.
    let missing = output_file(&h);
    assert_eq!(
        stderr.lines().rev().nth(1),
        Some(format!("heavy: r1 no output file at {}", missing.display()).as_str()),
        "{stderr}"
    );
}

/// Run r1's output file under the state folder of the harness's socket.
fn output_file(h: &Harness) -> PathBuf {
    h.socket()
        .parent()
        .unwrap()
        .join("runs")
        .join("r1")
        .join(store::OUTPUT_FILE)
}

/// The client's arguments for an operator's cancel-run of `run`, as `holder`, with `reason`.
fn cancel_run_args<'a>(run: &'a str, holder: &'a str, reason: &'a str) -> [&'a str; 7] {
    [
        "operator",
        "cancel-run",
        run,
        "--holder",
        holder,
        "--reason",
        reason,
    ]
}

#[test]
fn heavy_operator_cancel_run_by_an_operator_ends_a_queued_run_and_a_holder_is_refused() {
    let h = Harness::with_operator(&["ada", "bo"], 1, Some("orch")).start(None);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    assert_eq!(h.runner.wait_starts(1), vec![a]);
    let (b, state, _) = submitted(h.submit("bo", "k1", CHECK, &[]));
    assert_eq!(state, State::Queued);
    let ada_dir = tempfile::tempdir().unwrap();
    let orch_dir = tempfile::tempdir().unwrap();
    let ada = credential_file(ada_dir.path(), h.cred("ada").expose());
    let orch = credential_file(orch_dir.path(), h.cred("orch").expose());
    let run = b.to_string();
    let reason = "the queue is blocked behind it; freed for the retro";
    let by_ada = cancel_run_args(&run, "ada", reason);
    let by_orch = cancel_run_args(&run, "orch", reason);

    let out = heavy_on(&h.socket(), &ada, &by_ada);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(protocol::exit::DENIED), "{stderr}");
    assert!(
        stderr.contains("heavy: denied: operator acts are only for an operator"),
        "{stderr}"
    );
    assert!(out.stdout.is_empty());
    let queued = ids(&h.list_as(&h.cred("bo")).queued);
    assert_eq!(queued, vec![b], "the run stays queued");
    assert!(h.audit_events("run-cancel-intent").is_empty());

    let out = heavy_on(&h.socket(), &orch, &by_orch);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim_end(),
        format!("{b}: cancelled while queued; it never started")
    );
    match h.wait("bo", b, None) {
        Reply::End {
            state: State::Cancelled,
            reason: Some(reason),
            ..
        } => assert_eq!(
            reason,
            "cancelled by an operator while queued; it never started"
        ),
        other => panic!("bo's run: {other:?}"),
    }
    let intents = h.audit_events("run-cancel-intent");
    assert_eq!(intents.len(), 1, "{intents:?}");
    assert_eq!(intents[0]["by"], "operator:orch");
    assert_eq!(intents[0]["reason"], reason);
    h.runner.finish(a, 0);
    assert_eq!(h.runner.starts(), 1, "the cancelled run never started");
}

#[test]
fn the_heavy_client_takes_the_attested_stops_and_its_usage_names_them() {
    let tmp = tempfile::tempdir().unwrap();
    let credential = credential_file(tmp.path(), "unchecked");
    let socket = tmp.path().join("sock");
    for action in ["stop-run-attest", "stop-job-attest"] {
        // The action's word is taken: what is missing is the reason.
        let out = heavy_on(
            &socket,
            &credential,
            &["operator", action, "r1", "--holder", "orch"],
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(protocol::exit::USAGE), "{stderr}");
        assert!(stderr.contains("operator needs --reason"), "{stderr}");
        // Whole, it goes to the service, and none answers here.
        let whole = [
            "operator",
            action,
            "r1",
            "--holder",
            "orch",
            "--reason",
            "a restart left it",
        ];
        let out = heavy_on(&socket, &credential, &whole);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            out.status.code(),
            Some(protocol::exit::NO_SERVICE),
            "{action}: {stderr}"
        );
    }
    let out = heavy_on(
        &socket,
        &credential,
        &[
            "operator", "kill-run", "r1", "--holder", "orch", "--reason", "x",
        ],
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(protocol::exit::USAGE), "{stderr}");
    assert!(
        stderr.contains(
            "one of clear-job, clear-job-attest, cancel-run, reconcile, reconcile-attest, \
             stop-job, stop-run, stop-job-attest, stop-run-attest"
        ),
        "{stderr}"
    );
    assert!(
        stderr.contains("stop-job-attest, stop-run-attest)"),
        "{stderr}"
    );
    assert!(!socket.exists(), "nothing made a socket");
}

/// Runs the heavy client on `socket` with `args`, as the holder whose credential is `credential`.
fn heavy_on(socket: &Path, credential: &Path, args: &[&str]) -> Output {
    run_within(
        Command::new(env!("CARGO_BIN_EXE_heavy"))
            .env("HEAVY_CREDENTIAL_FILE", credential)
            .arg("--socket")
            .arg(socket)
            .args(args),
    )
}

/// Submits r1 as ada, writes its output file, and ends it with exit 3. Gives the client's
/// credential file, inside `secrets`.
fn run_r1_to_a_failed_end(h: &Harness, secrets: &Path) -> PathBuf {
    let credential = credential_file(secrets, h.cred("ada").expose());
    let child = OwnedChild::spawn(
        Command::new(env!("CARGO_BIN_EXE_heavy"))
            .env("HEAVY_CREDENTIAL_FILE", &credential)
            .arg("--socket")
            .arg(h.socket())
            .args(["submit", "--holder", "ada", "--key", "k1", "--checkout"])
            .arg(&h.lanes["ada"])
            .arg("--")
            .args(CHECK),
    );
    let submitted = child.finish();
    assert_eq!(
        submitted.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&submitted.stderr)
    );
    let a = h.runner.wait_starts(1)[0];
    fs::write(output_file(h), "the run's output\n").unwrap();
    h.runner.finish(a, 3);
    credential
}

#[test]
fn the_heavy_client_names_the_runs_output_file_before_its_end_line_on_result_and_wait() {
    let h = Harness::new(&["ada"], 1).start(None);
    let secrets = tempfile::tempdir().unwrap();
    let credential = run_r1_to_a_failed_end(&h, secrets.path());
    let named = format!("heavy: r1 output {}", output_file(&h).display());
    // The wait comes first, so the result reads a run the service has surely ended.
    for command in [&["wait", "r1"][..], &["result", "r1"]] {
        let out = heavy_on(&h.socket(), &credential, command);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(3), "{command:?}: {stderr}");
        let mut tail = stderr.lines().rev();
        assert_eq!(
            tail.next(),
            Some("heavy: r1 failed exit 3"),
            "{command:?}: {stderr}"
        );
        assert_eq!(tail.next(), Some(named.as_str()), "{command:?}: {stderr}");
        assert!(
            !String::from_utf8_lossy(&out.stdout).contains("output.log"),
            "{command:?}: the path stays off stdout"
        );
    }
}

#[test]
fn the_heavy_client_json_stdout_is_unchanged_by_the_output_line() {
    let h = Harness::new(&["ada"], 1).start(None);
    let secrets = tempfile::tempdir().unwrap();
    let credential = run_r1_to_a_failed_end(&h, secrets.path());
    let named = format!("heavy: r1 output {}", output_file(&h).display());

    let wait = heavy_on(&h.socket(), &credential, &["wait", "r1", "--json"]);
    let stdout = String::from_utf8_lossy(&wait.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 1, "{stdout}");
    let end: Reply = protocol::parse(lines[0]).unwrap();
    assert!(matches!(end, Reply::End { .. }), "{end:?}");
    let stderr = String::from_utf8_lossy(&wait.stderr);
    let mut tail = stderr.lines().rev();
    assert_eq!(tail.next(), Some("heavy: r1 failed exit 3"), "{stderr}");
    assert_eq!(tail.next(), Some(named.as_str()), "{stderr}");

    let result = heavy_on(&h.socket(), &credential, &["result", "r1", "--json"]);
    let stdout = String::from_utf8_lossy(&result.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 1, "{stdout}");
    let row: protocol::RunRow = protocol::parse(lines[0]).unwrap();
    assert_eq!(row.id, RunId(1));
    let stderr = String::from_utf8_lossy(&result.stderr);
    let mut tail = stderr.lines().rev();
    assert_eq!(tail.next(), Some("heavy: r1 failed exit 3"), "{stderr}");
    assert_eq!(tail.next(), Some(named.as_str()), "{stderr}");
}

#[test]
fn a_socket_not_named_sock_names_no_output_path() {
    let h = Harness::new(&["ada"], 1).start(None);
    let secrets = tempfile::tempdir().unwrap();
    let credential = run_r1_to_a_failed_end(&h, secrets.path());
    let elsewhere = tempfile::tempdir().unwrap();
    let other = elsewhere.path().join("other");
    std::os::unix::fs::symlink(h.socket(), &other).unwrap();
    let out = heavy_on(&other, &credential, &["wait", "r1"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{stderr}");
    let mut tail = stderr.lines().rev();
    assert_eq!(tail.next(), Some("heavy: r1 failed exit 3"), "{stderr}");
    let unknown = format!(
        "heavy: r1 output not known: --socket {} is not a state folder's sock",
        other.display()
    );
    assert_eq!(tail.next(), Some(unknown.as_str()), "{stderr}");
    assert!(!stderr.contains("output.log"), "{stderr}");
}

#[test]
fn the_heavy_client_exit_codes_for_usage_no_service_and_serve() {
    let heavy = env!("CARGO_BIN_EXE_heavy");
    let tmp = tempfile::tempdir().unwrap();
    let none = run_within(
        Command::new(heavy)
            .env(
                "HEAVY_CREDENTIAL_FILE",
                credential_file(tmp.path(), "unchecked"),
            )
            .arg("--socket")
            .arg(tmp.path().join("sock"))
            .arg("list"),
    );
    assert_eq!(none.status.code(), Some(protocol::exit::NO_SERVICE));
    let usage = run_within(&mut Command::new(heavy));
    assert_eq!(usage.status.code(), Some(protocol::exit::USAGE));
    // serve reads its config from the folder it is started in, and refuses a folder with none
    // before it touches a socket or any state.
    let serve = run_within(Command::new(heavy).current_dir(tmp.path()).arg("serve"));
    let stderr = String::from_utf8_lossy(&serve.stderr);
    assert_eq!(serve.status.code(), Some(64), "{stderr}");
    assert!(stderr.contains("heavy-queue.toml"), "{stderr}");
}

#[test]
fn the_heavy_client_refuses_a_malformed_operator_job_command_before_it_connects() {
    let tmp = tempfile::tempdir().unwrap();
    let credential = credential_file(tmp.path(), "unchecked");
    let socket = tmp.path().join("sock");
    let refused = [
        (&["submit-job"][..], "needs a job name"),
        (
            &["submit-job", "--holder", "orch", "--key", "k1", "gate"][..],
            "takes the job name first",
        ),
        (
            &["run-job", "gate", "--key", "k1"][..],
            "--holder is required",
        ),
        (
            &["submit-job", "gate", "--holder", "orch"][..],
            "--key is required",
        ),
        (
            &[
                "submit-job",
                "gate",
                "--holder",
                "orch",
                "--key",
                "k1",
                "--timeout",
                "5",
            ][..],
            "unexpected argument \"--timeout\"",
        ),
        (
            &[
                "submit-job",
                "gate",
                "--holder",
                "orch",
                "--key",
                "k1",
                "--json",
            ][..],
            "unexpected argument \"--json\"",
        ),
    ];
    for (command, says) in refused {
        let out = heavy_on(&socket, &credential, command);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            out.status.code(),
            Some(protocol::exit::USAGE),
            "{command:?}: {stderr}"
        );
        assert!(stderr.contains(says), "{command:?}: {stderr}");
    }
    assert!(!socket.exists(), "nothing made a socket");
}

#[test]
fn the_heavy_client_refuses_a_request_with_no_credential() {
    let h = Harness::new(&["ada"], 1).start(None);
    for command in [
        &[
            "submit",
            "--holder",
            "ada",
            "--key",
            "k1",
            "--checkout",
            "/x",
            "--",
            "cargo",
        ][..],
        &["wait", "r1"],
        &["result", "r1"],
        &["list"],
        &["notices", "--holder", "ada"],
        &["notice-ack", "e", "--holder", "ada", "--item", "i"],
    ] {
        let out = run_within(
            Command::new(env!("CARGO_BIN_EXE_heavy"))
                .env_remove("HEAVY_CREDENTIAL_FILE")
                .arg("--socket")
                .arg(h.socket())
                .args(command),
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            out.status.code(),
            Some(protocol::exit::ERROR),
            "{command:?}: {stderr}"
        );
        assert!(stderr.contains("no credential"), "{command:?}: {stderr}");
    }
    assert!(
        h.audit_events("identity-refused").is_empty(),
        "nothing reached the service"
    );
    assert_eq!(h.runner.starts(), 0);
}

/// The reason of a denial; anything else fails the test.
fn denied(reply: Reply, what: &str) -> String {
    match reply {
        Reply::Denied { reason } => reason,
        other => panic!("{what} was not denied: {other:?}"),
    }
}

#[test]
fn a_second_session_claiming_the_same_holder_cannot_reach_the_first_sessions_run() {
    let h = Harness::new(&["ada", "bo"], 1).start(None);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    h.runner.wait_starts(1);
    h.wait_running(a);
    let ada_submitted = h.event(a, EventKind::Submitted);
    // Assigned bo, it names ada and ada's folder.
    let bo = h.cred("bo");
    // Assigned ada too, as a second session in the same folder.
    let twin = h.intruder("ada-twin", "ada");

    let call = |op: &Op| h.client().call(op).unwrap();
    let reason = denied(
        call(&h.submit_op_as(&bo, "ada", "k1", CHECK, &[])),
        "bo's submit as ada",
    );
    assert!(reason.contains("not the credential's holder"), "{reason}");
    let reason = denied(
        call(&h.submit_op_as(&twin, "ada", "k1", CHECK, &[])),
        "the twin's submit of ada's key",
    );
    assert!(reason.contains("did not submit"), "{reason}");
    assert!(!reason.contains(&a.to_string()), "{reason}");
    let reason = denied(
        call(&h.submit_op_as(&twin, "ada", "k2", CHECK, &[])),
        "the twin's second live run of ada",
    );
    assert!(reason.contains("already has a run"), "{reason}");
    assert!(!reason.contains(&a.to_string()), "{reason}");

    let missing = RunId(a.0 + 100);
    for cred in [&bo, &twin] {
        // Another session's run and a run that does not exist get one and the same denial.
        for id in [a, missing] {
            let result = Op::RunResult {
                credential: cred.clone(),
                id,
            };
            let reason = denied(call(&result), "a result of another session's run");
            assert_eq!(reason, "no such run for this session");
            let reply = h.client().wait(cred, id, Some(1), |_| {}).unwrap();
            let reason = denied(reply, "a wait on another session's run");
            assert_eq!(reason, "no such run for this session");
        }
    }

    let as_bo = [
        Op::Notices {
            credential: bo.clone(),
            holder: "ada".into(),
        },
        Op::NoticesClaim {
            credential: bo.clone(),
            holder: "ada".into(),
        },
        Op::NoticeAck {
            credential: bo.clone(),
            event: ada_submitted.clone(),
            holder: "ada".into(),
            item: "entry-1".into(),
        },
    ];
    for op in &as_bo {
        let reason = denied(call(op), "bo naming ada");
        assert!(reason.contains("not the credential's holder"), "{reason}");
    }
    for op in [
        Op::Notices {
            credential: twin.clone(),
            holder: "ada".into(),
        },
        Op::NoticesClaim {
            credential: twin.clone(),
            holder: "ada".into(),
        },
    ] {
        assert!(h.notices_by(&op).is_empty(), "{op:?}");
    }
    let ack = Op::NoticeAck {
        credential: twin.clone(),
        event: ada_submitted.clone(),
        holder: "ada".into(),
        item: "entry-1".into(),
    };
    let reason = denied(call(&ack), "the twin's ack");
    assert!(reason.contains("no notice"), "{reason}");
    let uncertain = Op::NoticeUncertain {
        credential: twin.clone(),
        event: ada_submitted.clone(),
        holder: "ada".into(),
        reason: "made up".into(),
    };
    let reason = denied(call(&uncertain), "the twin's report");
    assert!(reason.contains("no notice"), "{reason}");

    // The first session's notice is as it was: owed, never handed out.
    let owed = h.notices("ada");
    assert_eq!(
        owed.iter().map(|r| r.event.id.clone()).collect::<Vec<_>>(),
        vec![ada_submitted]
    );
    assert!(!owed[0].maybe_sent);
    assert!(matches!(owed[0].delivery, Delivery::Pending { .. }));
    assert_eq!(h.runner.starts(), 1);
    assert_eq!(h.list().waiters, 0);
    assert!(!h.audit_events("access-denied").is_empty());
    assert!(!h.audit_events("identity-refused").is_empty());
    let audit = serde_json::to_string(&h.audit()).unwrap();
    for cred in [h.cred("ada"), bo.clone(), twin.clone()] {
        assert!(
            !audit.contains(cred.expose()),
            "the audit holds a credential"
        );
    }

    h.runner.finish(a, 3);
    assert_eq!(protocol::exit_code(&h.wait("ada", a, None)), 3);
    // A list shows the twin and bo only a count of ada's run, never the run or its result.
    for cred in [&bo, &twin] {
        let view = h.list_as(cred);
        assert!(
            view.finished.is_empty()
                && view.running.is_empty()
                && view.lost.is_empty()
                && view.held.is_empty(),
            "{view:?}"
        );
        assert_eq!(view.others.finished, 1, "{view:?}");
    }
    let own = h.list_as(&h.cred("ada"));
    assert_eq!(ids(&own.finished), vec![a]);
    assert_eq!(own.finished[0].code, Some(3));
}

#[test]
fn a_wait_whose_credential_is_revoked_meanwhile_gets_a_denial_not_the_end() {
    let h = Harness::new(&["ada"], 1).start(None);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    h.runner.wait_starts(1);
    let cred = h.cred("ada");
    let mut client = h.client();
    let waiter = {
        let cred = cred.clone();
        bounded(move || {
            client
                .wait(&cred, a, Some(PATIENCE.as_secs()), |_| {})
                .unwrap()
        })
    };
    eventually("the client waits", || h.list().waiters == 1);
    h.issuer.revoke(&cred);
    h.runner.finish(a, 0);
    let reason = denied(
        waiter.join("the revoked wait"),
        "a wait whose credential was revoked",
    );
    assert_eq!(reason, "credential refused");
    let refused = h.audit_events("identity-refused");
    assert_eq!(refused.len(), 1);
    assert!(
        refused[0]["detail"]
            .as_str()
            .is_some_and(|d| d.contains("revoked")),
        "{refused:?}"
    );
}

#[test]
fn a_revoked_or_unknown_credential_is_refused_for_every_request() {
    let h = Harness::new(&["ada"], 1).start(None);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    h.runner.wait_starts(1);
    let cred = h.cred("ada");
    h.issuer.revoke(&cred);
    let ops = [
        h.submit_op("ada", "k1", CHECK, &[]),
        Op::RunResult {
            credential: cred.clone(),
            id: a,
        },
        Op::Notices {
            credential: cred.clone(),
            holder: "ada".into(),
        },
        Op::NoticesClaim {
            credential: cred.clone(),
            holder: "ada".into(),
        },
        Op::NoticeAck {
            credential: cred.clone(),
            event: h.event(a, EventKind::Submitted),
            holder: "ada".into(),
            item: "entry-1".into(),
        },
        Op::NoticeUncertain {
            credential: cred.clone(),
            event: h.event(a, EventKind::Submitted),
            holder: "ada".into(),
            reason: "the board's reply was lost".into(),
        },
        Op::List {
            credential: cred.clone(),
        },
    ];
    for op in &ops {
        let reason = denied(
            h.client().call(op).unwrap(),
            "a revoked credential's request",
        );
        assert_eq!(reason, "credential refused", "{op:?}");
    }
    let reply = h.client().wait(&cred, a, Some(1), |_| {}).unwrap();
    assert_eq!(denied(reply, "a revoked wait"), "credential refused");
    let forged = Op::RunResult {
        credential: Credential::new("forged"),
        id: a,
    };
    let reason = denied(h.client().call(&forged).unwrap(), "a forged credential");
    assert_eq!(reason, "credential refused");
    // The issuer's own words reach only the operator's audit.
    let refused = h.audit_events("identity-refused");
    assert_eq!(refused.len(), ops.len() + 2);
    let detail = |text: &str| {
        refused
            .iter()
            .any(|line| line["detail"].as_str().is_some_and(|d| d.contains(text)))
    };
    assert!(detail("revoked") && detail("never issued"), "{refused:?}");
    assert_eq!(h.runner.starts(), 1);
    h.runner.finish(a, 0);
}

#[test]
fn a_broken_notices_file_is_listed_and_audited_and_other_runs_go_on() {
    let mut h = Harness::new(&["ada", "bo"], 1).start(None);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    h.runner.wait_starts(1);
    h.runner.finish(a, 0);
    assert_eq!(protocol::exit_code(&h.wait("ada", a, None)), 0);
    h.service.take().unwrap().stop();
    let bad = h.notices_file(a);
    let garbage = b"{ not json".to_vec();
    fs::write(&bad, &garbage).unwrap();

    let h = h.start(None);
    // Every session sees only how many files are broken: a file's name carries its run's number.
    for cred in [h.cred("ada"), h.cred("bo")] {
        let view = h.list_as(&cred);
        assert_eq!(view.broken_notices, 1, "{view:?}");
        let shown = serde_json::to_string(&view).unwrap();
        let name = bad.file_name().unwrap().to_str().unwrap();
        assert!(!shown.contains(name), "{name} shows in {shown}");
    }
    let audited = h.audit_events("notice-file-broken");
    assert_eq!(audited.len(), 1, "{audited:?}");
    assert_eq!(audited[0]["path"], bad.to_str().unwrap());

    let (b, _, _) = submitted(h.submit("bo", "k1", CHECK, &[]));
    assert_eq!(h.runner.wait_starts(2), vec![a, b]);
    h.runner.finish(b, 0);
    assert_eq!(protocol::exit_code(&h.wait("bo", b, None)), 0);
    let claimed: Vec<EventId> = h.claim("bo").into_iter().map(|r| r.event.id).collect();
    assert_eq!(
        claimed,
        vec![
            h.event(b, EventKind::Submitted),
            h.event(b, EventKind::Ended)
        ]
    );
    assert!(h.notices("ada").is_empty());

    // Its pending work waits on disk as it was, and it is reported once.
    assert_eq!(fs::read(&bad).unwrap(), garbage);
    assert_eq!(h.audit_events("notice-file-broken").len(), 1);
}

#[test]
fn a_list_shows_another_sessions_live_and_queued_runs_only_as_counts() {
    let h = Harness::new(&["ada", "bo", "cy"], 1).start(None);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    let (b, _, _) = submitted(h.submit("bo", "k1", CHECK, &[]));
    let (c, _, _) = submitted(h.submit("cy", "k1", CHECK, &[]));
    assert_eq!(h.runner.wait_starts(1), vec![a]);
    h.wait_running(a);
    eventually("the other two queue", || h.list().others.queued == 2);

    let own = h.list();
    assert_eq!(ids(&own.running), vec![a]);
    let shown = serde_json::to_string(&own).unwrap();
    assert!(!shown.contains("fake-slot"), "a row names no slot: {shown}");
    assert!(own.queued.is_empty(), "{own:?}");

    let bo = h.list_as(&h.cred("bo"));
    assert!(bo.running.is_empty(), "{bo:?}");
    assert_eq!(ids(&bo.queued), vec![b]);
    assert_eq!(
        bo.others,
        OtherRuns {
            running: 1,
            queued: 1,
            ..OtherRuns::default()
        }
    );
    // A second session assigned the same holder sees no row of the first's either.
    let twin = h.list_as(&h.intruder("ada-twin", "ada"));
    assert!(
        twin.running.is_empty() && twin.queued.is_empty() && twin.held.is_empty(),
        "{twin:?}"
    );
    assert_eq!(
        twin.others,
        OtherRuns {
            running: 1,
            queued: 2,
            ..OtherRuns::default()
        }
    );
    // Nothing of another session's run is in the reply: no id, holder, checkout, slot or pid.
    let shown = serde_json::to_string(&bo).unwrap();
    for leak in [
        h.lanes["ada"].display().to_string(),
        h.lanes["cy"].display().to_string(),
        "fake-slot".to_string(),
        "\"ada\"".to_string(),
        "\"cy\"".to_string(),
    ] {
        assert!(!shown.contains(&leak), "{leak} shows in {shown}");
    }
    let rows: Vec<RunId> = bo
        .running
        .iter()
        .chain(&bo.queued)
        .chain(&bo.lost)
        .chain(&bo.held)
        .chain(&bo.finished)
        .map(|r| r.id)
        .collect();
    assert_eq!(rows, vec![b], "{bo:?}");
    assert!(!rows.contains(&a) && !rows.contains(&c));

    h.runner.finish(a, 0);
    h.runner.wait_starts(2);
    h.runner.finish(b, 0);
    h.runner.wait_starts(3);
    h.runner.finish(c, 0);
}

#[test]
fn a_list_shows_another_sessions_held_and_lost_runs_only_as_counts() {
    let mut h = Harness::new(&["ada", "bo", "cy"], 2).start(None);
    // One run per holder at a time, so the live run and the held run belong to two holders.
    let bo = h.cred("bo");
    let cy = h.cred("cy");
    let (live, _, _) = submitted(h.submit("bo", "k1", CHECK, &[]));
    let (kept, _, _) = submitted(h.submit("cy", "k1", CHECK, &[]));
    assert_eq!(h.runner.wait_starts(2), vec![live, kept]);
    h.runner.finish_held(kept, 0, MAY_LIVE);
    assert_eq!(protocol::exit_code(&h.wait("cy", kept, None)), 0);
    eventually("bo's first run is recorded as running", || {
        h.list_as(&bo)
            .running
            .iter()
            .any(|r| r.id == live && r.state == State::Running)
    });
    // The service stops while the first run is live, so the next start finds it lost.
    h.service.take().unwrap().stop();
    drop(h.runner.let_go(live));
    let h = h.start(None);

    let own = h.list_as(&bo);
    assert_eq!(ids(&own.lost), vec![live], "{own:?}");
    let own = h.list_as(&cy);
    assert_eq!(ids(&own.held), vec![kept], "{own:?}");
    let ada = h.list_as(&h.cred("ada"));
    let rows: Vec<RunId> = ada
        .running
        .iter()
        .chain(&ada.queued)
        .chain(&ada.lost)
        .chain(&ada.held)
        .chain(&ada.finished)
        .map(|r| r.id)
        .collect();
    assert!(rows.is_empty(), "{ada:?}");
    assert_eq!((ada.others.lost, ada.others.held), (1, 1), "{ada:?}");
    let shown = serde_json::to_string(&ada).unwrap();
    for leak in [
        h.lanes["bo"].display().to_string(),
        h.lanes["cy"].display().to_string(),
        "fake-slot".to_string(),
        "\"bo\"".to_string(),
        "\"cy\"".to_string(),
        MAY_LIVE.to_string(),
    ] {
        assert!(!shown.contains(&leak), "{leak} shows in {shown}");
    }
}

#[test]
fn a_submit_the_run_counter_cannot_number_safely_is_denied_and_audited_once() {
    let mut h = Harness::new(&["ada", "bo"], 2).start(None);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    h.runner.wait_starts(1);
    let counter = h.config.state_dir.join("state").join("next_id");
    let epoch = store::read_epoch(&h.config.state_dir).unwrap();

    fs::remove_file(&counter).unwrap();
    let reason = denied(h.submit("bo", "k1", CHECK, &[]), "a submit with no counter");
    // The requester hears a fixed text; why goes only to the operator's audit detail.
    assert!(
        reason.starts_with("the store cannot give out a run number now"),
        "{reason}"
    );
    assert!(
        !reason.contains(&*h.config.state_dir.to_string_lossy()),
        "{reason}"
    );
    let denials = h.audit_events("denied");
    assert_eq!(denials.len(), 1, "{denials:?}");
    assert_eq!(denials[0]["reason"], reason.as_str());
    let detail = denials[0]["detail"].as_str().unwrap_or_default();
    assert!(detail.contains("is missing"), "{detail}");
    assert!(detail.contains("restarts"), "{detail}");
    assert!(!counter.exists(), "a refused submit writes no counter");

    // A counter set back to a number already given out gets the same refusal.
    fs::write(&counter, format!("{}\n", a.0)).unwrap();
    let reason = denied(
        h.submit("bo", "k2", CHECK, &[]),
        "a submit with a counter set back",
    );
    assert!(
        reason.starts_with("the store cannot give out a run number now"),
        "{reason}"
    );
    let denials = h.audit_events("denied");
    assert_eq!(denials.len(), 2);
    let detail = denials[1]["detail"].as_str().unwrap_or_default();
    assert!(detail.contains("went back"), "{detail}");
    assert_eq!(h.audit_events("submitted").len(), 1);
    assert_eq!(store::read_epoch(&h.config.state_dir).unwrap(), epoch);
    assert_eq!(h.runner.starts(), 1);

    // Only a restart renews the epoch, and its numbering starts past every run on disk.
    h.runner.finish(a, 0);
    assert_eq!(protocol::exit_code(&h.wait("ada", a, None)), 0);
    h.service.take().unwrap().stop();
    let h = h.start(None);
    assert_ne!(store::read_epoch(&h.config.state_dir).unwrap(), epoch);
    let (b, _, _) = submitted(h.submit("bo", "k3", CHECK, &[]));
    assert!(b.0 > a.0, "{b} gives out a number at or below {a}");
    assert_eq!(h.runner.wait_starts(2), vec![a, b]);
    h.runner.finish(b, 0);
}

/// The event ids of `records`, in order.
fn event_ids(records: &[Record]) -> Vec<EventId> {
    records.iter().map(|r| r.event.id.clone()).collect()
}

#[test]
fn a_lost_reply_leaves_a_claimed_notice_uncertain_and_it_is_never_claimed_again() {
    let h = Harness::new(&["ada"], 1).start(None);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    h.runner.wait_starts(1);
    let event = h.event(a, EventKind::Submitted);

    let claimed = h.claim("ada");
    assert_eq!(event_ids(&claimed), vec![event.clone()]);
    assert!(
        matches!(claimed[0].delivery, Delivery::Claimed { .. }),
        "{claimed:?}"
    );
    // A second claim, on another connection, gets nothing to write again.
    assert!(h.claim("ada").is_empty());
    assert!(matches!(
        h.notices("ada")[0].delivery,
        Delivery::Claimed { .. }
    ));

    let lost = Op::NoticeUncertain {
        credential: h.cred("ada"),
        event: event.clone(),
        holder: "ada".into(),
        reason: "the board's reply was lost".into(),
    };
    let uncertain = Delivery::Uncertain {
        reason: "the board's reply was lost".into(),
    };
    assert_eq!(
        h.client().call(&lost).unwrap(),
        Reply::NoticeSettled {
            event: event.clone(),
            delivery: uncertain.clone(),
        }
    );
    assert!(
        h.claim("ada").is_empty(),
        "an uncertain notice is not handed out again"
    );
    let owed = h.notices("ada");
    assert_eq!(event_ids(&owed), vec![event]);
    assert_eq!(owed[0].delivery, uncertain);
    assert_eq!(h.audit_events("notices-handed-out").len(), 1);
    assert_eq!(h.audit_events("notice-uncertain").len(), 1);
    h.runner.finish(a, 0);
}

#[test]
fn a_claim_cut_off_before_its_report_is_uncertain_after_a_restart_and_never_claimed_again() {
    let mut h = Harness::new(&["ada"], 1).start(None);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    h.runner.wait_starts(1);
    h.runner.finish(a, 0);
    assert_eq!(protocol::exit_code(&h.wait("ada", a, None)), 0);
    let claimed = h.claim("ada");
    assert_eq!(
        event_ids(&claimed),
        vec![
            h.event(a, EventKind::Submitted),
            h.event(a, EventKind::Ended)
        ]
    );
    assert!(
        claimed
            .iter()
            .all(|r| matches!(r.delivery, Delivery::Claimed { .. })),
        "{claimed:?}"
    );

    // The client stops before it reports, and the service restarts.
    h.service.take().unwrap().stop();
    let h = h.start(None);
    let owed = h.notices("ada");
    assert_eq!(event_ids(&owed), event_ids(&claimed));
    for record in &owed {
        match &record.delivery {
            Delivery::Uncertain { reason } => {
                assert!(reason.contains("never reported"), "{reason}")
            }
            other => panic!("a cut-off claim shows {other:?}"),
        }
        assert!(record.maybe_sent);
    }
    assert!(h.claim("ada").is_empty(), "nothing is claimed again");

    // A client that finds its entry on the board still settles the notice with the entry's id.
    let found = Op::NoticeAck {
        credential: h.cred("ada"),
        event: owed[0].event.id.clone(),
        holder: "ada".into(),
        item: "entry-7".into(),
    };
    assert!(matches!(
        h.client().call(&found).unwrap(),
        Reply::NoticeSettled {
            delivery: Delivery::Delivered { .. },
            ..
        }
    ));
    assert_eq!(event_ids(&h.notices("ada")), vec![owed[1].event.id.clone()]);
}

#[test]
fn an_ack_with_an_empty_entry_id_is_refused_and_the_notice_stays_claimed() {
    let h = Harness::new(&["ada"], 1).start(None);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    h.runner.wait_starts(1);
    let event = h.event(a, EventKind::Submitted);
    assert_eq!(event_ids(&h.claim("ada")), vec![event.clone()]);
    let ack = |item: &str| Op::NoticeAck {
        credential: h.cred("ada"),
        event: event.clone(),
        holder: "ada".into(),
        item: item.into(),
    };
    let reason = denied(h.client().call(&ack("")).unwrap(), "an empty entry id");
    assert!(reason.contains("1 to"), "{reason}");
    assert!(matches!(
        h.notices("ada")[0].delivery,
        Delivery::Claimed { .. }
    ));
    assert!(h.audit_events("notice-acked").is_empty());
    assert_eq!(
        h.client().call(&ack("entry-1")).unwrap(),
        Reply::NoticeSettled {
            event,
            delivery: Delivery::Delivered {
                item_id: "entry-1".into()
            },
        }
    );
    assert!(h.notices("ada").is_empty());
    h.runner.finish(a, 0);
}

#[test]
fn a_credential_revoked_while_the_wait_sends_status_lines_is_denied_before_the_end() {
    let h = Harness::new(&["ada"], 1)
        .status_every(Duration::from_millis(50))
        .start(None);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    h.runner.wait_starts(1);
    h.wait_running(a);
    let cred = h.cred("ada");
    let (lines, heard) = mpsc::channel();
    let mut client = h.client();
    let waiter = {
        let cred = cred.clone();
        bounded(move || {
            client
                // No timeout of its own: only a status line's check can end this wait early.
                .wait(&cred, a, None, |line| {
                    let _ = lines.send(line.clone());
                })
                .unwrap()
        })
    };
    // The wait is sending status lines on a live run.
    let first = heard.recv_timeout(PATIENCE).expect("a status line");
    assert!(
        matches!(first, Reply::Waiting { id, state: State::Running, .. } if id == a),
        "{first:?}"
    );
    h.issuer.revoke(&cred);
    let reason = denied(
        waiter.join("the wait revoked mid-stream"),
        "a wait whose credential was revoked between status lines",
    );
    assert_eq!(reason, "credential refused");
    // The run has not ended: the denial came from a status line's own check.
    let same_session = h.intruder("ada-requester", "ada");
    let view = h.list_as(&same_session);
    assert_eq!(ids(&view.running), vec![a], "{view:?}");
    assert_eq!(view.running[0].state, State::Running);
    assert_eq!(view.waiters, 0);
    assert_eq!(h.audit_events("identity-refused").len(), 1);
    h.runner.finish(a, 0);
}

#[test]
#[should_panic(expected = "no output before deadline")]
fn a_child_that_writes_nothing_before_the_deadline_fails_as_no_output_before_deadline() {
    // An owned stand-in that stays silent; the helper kills it at the deadline.
    run_within(Command::new("/bin/sleep").arg("30"));
}

#[test]
#[should_panic(expected = "client did not finish")]
fn a_child_that_writes_and_then_hangs_fails_as_client_did_not_finish() {
    // An owned stand-in that writes one line, then stays; the helper kills it at the deadline.
    run_within(Command::new("/bin/sh").args(["-c", "echo ready; exec /bin/sleep 30"]));
}
