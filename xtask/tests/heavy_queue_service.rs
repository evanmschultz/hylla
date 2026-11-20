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
use xtask::heavy_queue::Config;
use xtask::heavy_queue::identity::{Credential, Issuer, TestIssuer};
use xtask::heavy_queue::outbox::{Delivery, EventId, EventKind, Record};
use xtask::heavy_queue::protocol::{self, Client, ClientError, ListView, Op, Reply};
use xtask::heavy_queue::request::{Facts, Request};
use xtask::heavy_queue::service::{
    self, AUDIT_FILE, Completion, FactsReader, Parts, Runner, Service, Slots, StartRun,
};
use xtask::heavy_queue::store::{self, RunId, State};

const CHECK: &[&str] = &["cargo", "check", "--locked", "-p", "xtask"];
const PATIENCE: Duration = Duration::from_secs(10);
/// The longest a client read may block, past the waits' own [`PATIENCE`], so a stuck service
/// fails a test in seconds.
const READ_LIMIT: Duration = Duration::from_secs(15);
const DROPPED: &str = "the runner dropped the run without reporting its end";

/// What the fixture runner does with the next start, instead of keeping its completion.
enum Misbehave {
    /// Returns ok and lets go of the completion.
    Drop,
    Panic,
    /// Returns an error.
    Refuse,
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
    fn start(&self, run: StartRun, done: Completion) -> Result<(), String> {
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
            Some(Misbehave::Refuse) => Err("the spawn was refused".into()),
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
                seen: Vec::new(),
            }),
            state_dir,
        }
    }

    /// The state in the meta of the run a lock holder text names (`<holder> run=r<N>`).
    fn recorded_state(&self, holder: &str) -> Option<String> {
        let run = holder.split("run=").nth(1)?;
        let meta = self.state_dir.join("runs").join(run).join("meta.json");
        let meta: Value = serde_json::from_str(&fs::read_to_string(meta).ok()?).ok()?;
        meta["state"].as_str().map(str::to_string)
    }

    fn slot_path(i: usize) -> PathBuf {
        PathBuf::from(format!("/fake-slot-{i}"))
    }
}

impl Slots for FakeSlots {
    fn hold(&self) -> Option<String> {
        let state = self.state.lock().unwrap();
        state
            .slots
            .iter()
            .all(Option::is_some)
            .then(|| format!("all {} slots busy", state.slots.len()))
    }

    fn take(&self, holder: &str) -> Result<Option<(PathBuf, String)>, String> {
        let mut state = self.state.lock().unwrap();
        let seen = self.recorded_state(holder);
        state.seen.push(seen);
        if state.fail_takes {
            return Err("the lock folder is not writable".into());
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
        let text = format!(
            "disk = \"{disk}\"\n\
             floor_gib = 25\n\
             gate_marker = \"{root}/gate-e2e-running\"\n\
             state_dir = \"{root}/state\"\n\
             path = \"/opt/homebrew/opt/python@3.14/libexec/bin:/usr/bin:/bin\"\n\
             cargo = \"{root}/no-such-cargo\"\n\
             node_bin = \"{root}/no-such-node-bin\"\n\
             ci_jobs = [\"lint\"]\n\n\
             [holders]\n{holder_lines}\n{notice_tables}",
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
            peer_uid: self.peer_uid,
            status_every: self.status_every,
        }
    }

    fn start(mut self, peer_uid: Option<u32>) -> Self {
        self.peer_uid = peer_uid;
        // A stopped service's connection threads may hold its store for a moment after the stop.
        let deadline = Instant::now() + PATIENCE;
        loop {
            match service::start(self.parts()) {
                Ok(service) => {
                    self.service = Some(service);
                    return self;
                }
                Err(e) => {
                    assert!(
                        Instant::now() < deadline,
                        "the service never started: {e:#}"
                    );
                    thread::sleep(Duration::from_millis(10));
                }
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

/// The output of a child that must exit within [`PATIENCE`]; one that does not is killed.
fn output_within(mut child: Child) -> Output {
    let deadline = Instant::now() + PATIENCE;
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the heavy client did not exit within {PATIENCE:?}");
        }
        thread::sleep(Duration::from_millis(10));
    }
    child.wait_with_output().unwrap()
}

fn run_within(command: &mut Command) -> Output {
    output_within(
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    )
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
    assert_eq!(ids(&view.queued), vec![b]);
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
        }
    );
    let result = Op::RunResult {
        credential: h.cred("ada"),
        id: a,
    };
    match h.client().call(&result).unwrap() {
        Reply::RunResult { meta } => {
            assert_eq!((meta.state, meta.code), (State::Ok, Some(0)));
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
    let maybe_sent = |records: &[Record]| {
        let record = records
            .iter()
            .find(|r| r.event.id == ended)
            .expect("the ended notice is owed");
        assert!(matches!(record.delivery, Delivery::Pending { .. }));
        record.maybe_sent
    };
    // A look, by anyone, marks nothing.
    assert!(!maybe_sent(&h.notices("ada")));
    assert!(!maybe_sent(&h.notices("ada")));
    assert!(!maybe_sent(&h.claim("ada")));

    // Claimed once, it stays owed and says it may already be written.
    assert!(maybe_sent(&h.claim("ada")));
    assert!(maybe_sent(&h.notices("ada")));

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
    eventually("the other two queue", || {
        ids(&h.list().queued) == vec![b, c]
    });

    h.runner.finish(a, 0);
    assert_eq!(h.runner.wait_starts(2), vec![a, b]);
    assert_eq!(ids(&h.list().queued), vec![c]);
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
fn a_failed_slot_take_ends_the_run_and_keeps_its_claim_until_freed_by_hand() {
    let mut h = Harness::new(&["ada", "bo"], 1).start(None);
    h.slots.state.lock().unwrap().fail_takes = true;
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    match h.wait("ada", a, None) {
        Reply::End {
            id,
            state: State::Cancelled,
            code: None,
            reason: Some(reason),
        } if id == a => assert!(reason.contains("taking a slot failed"), "{reason}"),
        other => panic!("the failed take did not end the wait: {other:?}"),
    }
    // A failed take may have left its lock in place: nothing affirms the slot is free.
    let view = h.list();
    assert_eq!(ids(&view.held), vec![a], "{view:?}");
    assert!(
        view.held[0]
            .held
            .as_deref()
            .is_some_and(|why| why.contains("may be left in place")),
        "{view:?}"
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
fn a_run_whose_runner_lets_go_of_it_ends_its_wait_and_keeps_its_slot_held() {
    let h = Harness::new(&["ada", "bo", "cy"], 2).start(None);
    let dropped_end = |id| Reply::End {
        id,
        state: State::Failed,
        code: None,
        reason: Some(DROPPED.into()),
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
    assert_eq!(ids(&view.held), vec![a, b], "{view:?}");
    assert!(
        view.held.iter().all(|r| r.held.as_deref() == Some(DROPPED)),
        "{view:?}"
    );
    let (c, _, _) = submitted(h.submit("cy", "k1", CHECK, &[]));
    eventually("the third run is held for the busy slots", || {
        h.list().hold.is_some_and(|hold| hold.contains("busy"))
    });
    assert_eq!(ids(&h.list().queued), vec![c]);
    assert_eq!(h.runner.starts(), 2);
}

#[test]
fn a_runner_that_panics_ends_its_wait_keeps_its_slot_and_the_queue_goes_on() {
    let h = Harness::new(&["ada", "bo"], 2).start(None);
    h.runner.misbehave(Misbehave::Panic);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    let panicked = "start failed: the runner panicked";
    assert_eq!(
        h.wait("ada", a, None),
        Reply::End {
            id: a,
            state: State::Failed,
            code: None,
            reason: Some(panicked.into()),
        }
    );
    let (b, _, _) = submitted(h.submit("bo", "k1", CHECK, &[]));
    assert_eq!(h.runner.wait_starts(2), vec![a, b]);
    let view = h.list();
    assert_eq!(ids(&view.held), vec![a], "{view:?}");
    assert_eq!(view.held[0].held.as_deref(), Some(panicked));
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
    h.runner.misbehave(Misbehave::Refuse);
    let (a, _, _) = submitted(h.submit("ada", "k1", CHECK, &[]));
    let refused = "start failed: the spawn was refused";
    assert_eq!(
        h.wait("ada", a, None),
        Reply::End {
            id: a,
            state: State::Failed,
            code: None,
            reason: Some(refused.into()),
        }
    );
    let view = h.list();
    assert_eq!(ids(&view.held), vec![a], "{view:?}");
    assert_eq!(view.held[0].held.as_deref(), Some(refused));
    assert!(h.slots.hold().is_some(), "the one slot stays held");
    assert!(h.slots.state.lock().unwrap().releases.is_empty());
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
        }
    );
    let (b, _, _) = submitted(h.submit("bo", "k1", CHECK, &[]));
    eventually("the next run is held for the kept slot", || {
        h.list().hold.is_some_and(|hold| hold.contains("busy"))
    });
    let view = h.list();
    assert_eq!(ids(&view.queued), vec![b]);
    assert_eq!(ids(&view.held), vec![a]);
    assert_eq!(view.held[0].held.as_deref(), Some(MAY_LIVE));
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

#[test]
fn the_heavy_client_exits_with_a_failed_runs_code_and_names_it_last() {
    let h = Harness::new(&["ada"], 1).start(None);
    let child = Command::new(env!("CARGO_BIN_EXE_heavy"))
        .env("HEAVY_CREDENTIAL", h.cred("ada").expose())
        .arg("--socket")
        .arg(h.socket())
        .args(["run", "--holder", "ada", "--key", "k1", "--checkout"])
        .arg(&h.lanes["ada"])
        .arg("--")
        .args(CHECK)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let a = h.runner.wait_starts(1)[0];
    h.runner.finish(a, 3);
    let out = output_within(child);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{stderr}");
    assert_eq!(
        stderr.lines().last(),
        Some("heavy: r1 failed exit 3"),
        "{stderr}"
    );
}

#[test]
fn the_heavy_client_exit_codes_for_usage_no_service_and_serve() {
    let heavy = env!("CARGO_BIN_EXE_heavy");
    let tmp = tempfile::tempdir().unwrap();
    let none = run_within(
        Command::new(heavy)
            .env("HEAVY_CREDENTIAL", "unchecked")
            .arg("--socket")
            .arg(tmp.path().join("sock"))
            .arg("list"),
    );
    assert_eq!(none.status.code(), Some(protocol::exit::NO_SERVICE));
    let usage = run_within(&mut Command::new(heavy));
    assert_eq!(usage.status.code(), Some(protocol::exit::USAGE));
    // This build's serve refuses before it reads a config, a socket or any state.
    let serve = run_within(
        Command::new(heavy)
            .arg("--socket")
            .arg(tmp.path().join("serve-sock"))
            .arg("serve"),
    );
    assert_eq!(serve.status.code(), Some(protocol::exit::ERROR));
    assert!(String::from_utf8_lossy(&serve.stderr).contains("no trusted issuer in this build"));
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
                .env_remove("HEAVY_CREDENTIAL")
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
        assert!(
            stderr.contains("no trusted issuer"),
            "{command:?}: {stderr}"
        );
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
    // A list shows the twin and bo the queue, but not ada's result.
    for cred in [&bo, &twin] {
        let view = h.list_as(cred);
        assert!(view.finished.is_empty(), "{view:?}");
        assert!(
            view.running
                .iter()
                .chain(&view.lost)
                .all(|r| r.code.is_none() && r.reason.is_none()),
            "{view:?}"
        );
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
    assert!(reason.contains("revoked"), "{reason}");
    assert_eq!(h.audit_events("identity-refused").len(), 1);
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
    ];
    for op in &ops {
        let reason = denied(
            h.client().call(op).unwrap(),
            "a revoked credential's request",
        );
        assert!(reason.contains("revoked"), "{op:?}: {reason}");
    }
    let reply = h.client().wait(&cred, a, Some(1), |_| {}).unwrap();
    assert!(denied(reply, "a revoked wait").contains("revoked"));
    let forged = Op::RunResult {
        credential: Credential::new("forged"),
        id: a,
    };
    let reason = denied(h.client().call(&forged).unwrap(), "a forged credential");
    assert!(reason.contains("never issued"), "{reason}");
    assert_eq!(h.audit_events("identity-refused").len(), ops.len() + 2);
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
    let view = h.list();
    assert_eq!(
        view.broken_notices
            .iter()
            .map(|b| b.path.clone())
            .collect::<Vec<_>>(),
        vec![bad.clone()]
    );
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
