//! An admission whose store write fails part way, at each side of the lock-line write and of the
//! spawning write, through the store's test-only write seam: the run ends for its client, its
//! slot claim is kept and accounted for across a restart, it never starts, nothing is released
//! twice, the failure is audited once, and another holder's run goes on in the other slot. A
//! write that fails before any slot is taken ends the run with no claim and stalls nothing. An end
//! the store cannot record still reaches its client and frees its holder. A run whose admitted
//! request the service lost ends cancelled, with an audit line and an ended notice. A scheduler
//! thread that panics mid-admission, outside every guarded slot call, ends every waiter, keeps the
//! head's claim and denies later submits. A run whose jobs cap or environment changes between its
//! submit and its turn is refused at dispatch with no slot taken, with one ended notice. A dispatch
//! read that blocks lets other sessions list and read results, and a head that leaves the queue
//! or a stop that comes while its read blocks starts nothing. A fact the reader cannot read, at
//! submit or at dispatch, reaches the requester as a fixed reason and the audit log in full. The
//! reconcile and spawn-not-attempted tests share this harness.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use tempfile::TempDir;

use super::*;
use crate::heavy_queue::identity::testing::TestIssuer;
use crate::heavy_queue::protocol::Client;
use crate::heavy_queue::request::{JobEnv, JobsCap, UNREADABLE_FACTS};
use crate::heavy_queue::store::{FailWrite, WriteStep};

const CHECK: &[&str] = &["cargo", "check", "--locked", "-p", "xtask"];
const PATIENCE: Duration = Duration::from_secs(10);
/// The longest a client read may block, past the waits' own [`PATIENCE`], so a stuck service
/// fails a test in seconds.
const READ_LIMIT: Duration = Duration::from_secs(15);

/// Starts nothing: records each start and keeps its completion until the test ends the run.
#[derive(Default)]
pub(super) struct KeepRunner {
    starts: Mutex<Vec<RunId>>,
    /// Every run each start was handed, in start order.
    pub(super) runs: Mutex<Vec<StartRun>>,
    live: Mutex<HashMap<RunId, Completion>>,
    /// When set, each start records this child (pid, pgid, start time) before it returns.
    pub(super) spawn: Mutex<Option<(i32, i32, u64)>>,
    /// What each start's spawn record returned, in start order.
    pub(super) spawn_results: Mutex<Vec<std::result::Result<(), String>>>,
    /// When set, the next spawn record's meta write fails, armed from inside the start so the
    /// admission's own spawning write is not the one that fails.
    pub(super) fail_spawn_write: Mutex<bool>,
    /// Errors the coming starts return, in order, after any spawn record, each with whether the
    /// start keeps its completion live instead of letting go of it.
    failures: Mutex<VecDeque<(StartError, bool)>>,
}

impl Runner for KeepRunner {
    fn start(&self, run: StartRun, done: Completion) -> std::result::Result<(), StartError> {
        let id = run.id;
        self.runs.lock().unwrap().push(run);
        let spawn = *self.spawn.lock().unwrap();
        if let Some((pid, pgid, start_time)) = spawn {
            if std::mem::take(&mut *self.fail_spawn_write.lock().unwrap()) {
                done.shared.lock().store.fail_next_write(FailWrite {
                    into: State::Spawning,
                    lock_line: false,
                    step: WriteStep::Meta,
                });
            }
            let recorded = done.spawned(pid, pgid, start_time);
            self.spawn_results.lock().unwrap().push(recorded);
        }
        let failure = self.failures.lock().unwrap().pop_front();
        if let Some((failure, keep)) = failure {
            if keep {
                self.live.lock().unwrap().insert(id, done);
            } else {
                drop(done);
            }
            self.starts.lock().unwrap().push(id);
            return Err(failure);
        }
        self.live.lock().unwrap().insert(id, done);
        // Last, so a test that sees the start also sees its spawn record and its live run.
        self.starts.lock().unwrap().push(id);
        Ok(())
    }
}

impl KeepRunner {
    pub(super) fn starts(&self) -> Vec<RunId> {
        self.starts.lock().unwrap().clone()
    }

    /// Queues `failure` for a coming start: each start returns the oldest one still queued.
    pub(super) fn fail_next_start(&self, failure: StartError) {
        self.failures.lock().unwrap().push_back((failure, false));
    }

    /// Like [`KeepRunner::fail_next_start`], but the start keeps its completion live.
    pub(super) fn fail_next_start_keeping(&self, failure: StartError) {
        self.failures.lock().unwrap().push_back((failure, true));
    }

    /// Whether run `id` still has a completion the runner kept.
    pub(super) fn is_live(&self, id: RunId) -> bool {
        self.live.lock().unwrap().contains_key(&id)
    }

    fn take(&self, id: RunId) -> Completion {
        let done = self.live.lock().unwrap().remove(&id);
        done.unwrap_or_else(|| panic!("run {id} is not live"))
    }

    /// Ends a live run with exit 0, its work affirmed gone.
    pub(super) fn finish(&self, id: RunId) {
        self.take(id).exited_released(0);
    }

    /// Ends a live run with exit 0, its work not affirmed gone.
    pub(super) fn finish_held(&self, id: RunId, reason: &str) {
        self.take(id).exited_held(0, reason);
    }

    /// Ends a live run as an accepted cancel whose program exited with `code`.
    pub(super) fn finish_cancelled(&self, id: RunId, code: Option<i32>) {
        self.take(id).cancelled_held(code, "cancelled");
    }

    /// Records a child for a live run after its start returned.
    pub(super) fn spawned_late(&self, id: RunId) -> std::result::Result<(), String> {
        let live = self.live.lock().unwrap();
        let done = live
            .get(&id)
            .unwrap_or_else(|| panic!("run {id} is not live"));
        done.spawned(7, 7, 1)
    }
}

/// Two slots that are only names, with every take and release recorded.
#[derive(Default)]
pub(super) struct TwoSlots {
    pub(super) state: Mutex<SlotState>,
}

#[derive(Default)]
pub(super) struct SlotState {
    pub(super) held: [Option<String>; 2],
    pub(super) takes: Vec<(usize, String)>,
    pub(super) releases: Vec<String>,
    /// The next take finds no free slot, though one is.
    pub(super) none_once: bool,
    /// The next release fails and leaves its lock in place.
    pub(super) fail_release_once: bool,
    /// The next take finds this hold set since the hold check, as a take that rechecks the floor
    /// does, takes nothing, and leaves it as the hold.
    pub(super) hold_at_take: Option<String>,
    /// The hold every hold check reads until a test clears it.
    pub(super) hold: Option<String>,
}

pub(super) fn slot_path(i: usize) -> PathBuf {
    PathBuf::from(format!("/fake-slot-{i}"))
}

impl Slots for TwoSlots {
    fn hold(&self) -> Option<String> {
        let state = self.state.lock().unwrap();
        if let Some(reason) = &state.hold {
            return Some(reason.clone());
        }
        state
            .held
            .iter()
            .all(Option::is_some)
            .then(|| "all 2 slots busy".to_string())
    }

    fn take(&self, holder: &str) -> std::result::Result<Option<(PathBuf, String)>, TakeError> {
        let mut state = self.state.lock().unwrap();
        if std::mem::take(&mut state.none_once) {
            return Ok(None);
        }
        if let Some(reason) = state.hold_at_take.take() {
            state.hold = Some(reason);
            return Ok(None);
        }
        let Some(i) = state.held.iter().position(Option::is_none) else {
            return Ok(None);
        };
        let line = format!("{holder} pid=1");
        state.held[i] = Some(line.clone());
        state.takes.push((i, line.clone()));
        Ok(Some((slot_path(i), line)))
    }

    fn release(&self, slot: &Path, line: &str) -> std::result::Result<(), String> {
        let mut state = self.state.lock().unwrap();
        if std::mem::take(&mut state.fail_release_once) {
            return Err("the lock folder is not writable".into());
        }
        let i = state
            .held
            .iter()
            .position(|held| held.as_deref() == Some(line))
            .ok_or_else(|| format!("no slot holds {line:?}"))?;
        if slot != slot_path(i) {
            return Err(format!("{line:?} is in slot {i}, not {}", slot.display()));
        }
        state.held[i] = None;
        state.releases.push(line.to_string());
        Ok(())
    }

    fn holds(&self, slot: &Path, line: &str) -> std::result::Result<bool, String> {
        let state = self.state.lock().unwrap();
        Ok((0..state.held.len())
            .any(|i| slot == slot_path(i) && state.held[i].as_deref() == Some(line)))
    }
}

/// Blocks the first facts read made after it is armed, until the test lets that read go.
#[derive(Default)]
pub(super) struct ReadGate {
    /// What the next read blocks on, while armed.
    armed: Mutex<Option<mpsc::Receiver<()>>>,
    /// The holder of each request a read blocked on, in order.
    blocked: Mutex<Vec<String>>,
    /// The holder of each request read, armed or not, in order.
    reads: Mutex<Vec<String>>,
}

/// Lets the read an armed [`ReadGate`] blocks go when released or dropped, so a test that fails
/// never leaves the scheduler blocked and the harness can stop.
pub(super) struct Release(mpsc::Sender<()>);

impl Release {
    pub(super) fn release(self) {
        let _ = self.0.send(());
    }
}

impl ReadGate {
    /// The next read blocks until the returned [`Release`] is released or dropped.
    pub(super) fn arm(&self) -> Release {
        let (tx, rx) = mpsc::channel();
        *self.armed.lock().unwrap() = Some(rx);
        Release(tx)
    }

    fn pass(&self, request: &Request) {
        self.reads.lock().unwrap().push(request.holder.clone());
        let armed = self.armed.lock().unwrap().take();
        if let Some(rx) = armed {
            self.blocked.lock().unwrap().push(request.holder.clone());
            // A dropped sender ends the wait too.
            let _ = rx.recv();
        }
    }

    /// How many facts reads of `holder`'s requests were made, submit reads included.
    pub(super) fn reads_of(&self, holder: &str) -> usize {
        self.reads
            .lock()
            .unwrap()
            .iter()
            .filter(|h| *h == holder)
            .count()
    }

    /// The holders of the reads blocked so far, once there are `n`, within a bound.
    pub(super) fn wait_blocked(&self, n: usize) -> Vec<String> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let blocked = self.blocked.lock().unwrap().clone();
            if blocked.len() >= n {
                return blocked;
            }
            assert!(
                Instant::now() < deadline,
                "{n} blocked reads never came; got {blocked:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Every lane is a worktree with its own build folder, capped at the harness's `jobs`.
struct LaneFacts {
    main: PathBuf,
    worktrees: Vec<PathBuf>,
    jobs: Arc<Mutex<u32>>,
    lang: Arc<Mutex<String>>,
    unreadable: Arc<Mutex<Vec<String>>>,
    gate: Arc<ReadGate>,
}

impl FactsReader for LaneFacts {
    fn read(&self, config: &Config, request: &Request) -> Facts {
        self.gate.pass(request);
        let checkout = request.checkout.canonicalize().ok();
        let build_folder = checkout.as_ref().and_then(|c| c.file_name()).map(|name| {
            config
                .disk
                .join(format!("hylla-build-{}", name.to_string_lossy()))
        });
        let build_folder_is_dir = build_folder.as_ref().is_some_and(|b| b.is_dir());
        let service_env = vec![("LANG".to_string(), self.lang.lock().unwrap().clone())];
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
            config_jobs: Ok(JobsCap {
                jobs: *self.jobs.lock().unwrap(),
                from: request.checkout.join(".hylla/cargo-build.toml"),
            }),
            unreadable: self.unreadable.lock().unwrap().clone(),
            service_env,
            job,
            // The stand-in runner starts nothing, so nothing needs a dependency.
            dependency_inputs: Ok(()),
        }
    }
}

// Fields drop in order: the service stops before its temporary folder goes.
pub(super) struct Harness {
    pub(super) service: Option<Service>,
    root: PathBuf,
    lanes: BTreeMap<String, PathBuf>,
    pub(super) config: Config,
    pub(super) runner: Arc<KeepRunner>,
    pub(super) slots: Arc<TwoSlots>,
    /// The slots the service uses in place of [`TwoSlots`], when a test gives its own.
    other_slots: Option<Arc<dyn Slots>>,
    issuer: Arc<TestIssuer>,
    pub(super) creds: BTreeMap<String, Credential>,
    /// The jobs cap every lane's facts read, 6 until a test changes it.
    pub(super) jobs: Arc<Mutex<u32>>,
    /// The service's `LANG` every lane's facts read, `C` until a test changes it.
    pub(super) lang: Arc<Mutex<String>>,
    /// What every lane's facts read could not read, nothing until a test sets it.
    pub(super) unreadable: Arc<Mutex<Vec<String>>>,
    /// Blocks a facts read once a test arms it.
    pub(super) gate: Arc<ReadGate>,
    _tmp: TempDir,
}

impl Harness {
    pub(super) fn start(holders: &[&str]) -> Self {
        let mut h = Self::unstarted(holders);
        h.serve();
        h
    }

    /// Starts the service on the slots `slots` makes from the harness's own folder and config,
    /// in place of [`TwoSlots`].
    pub(super) fn start_with_slots(
        holders: &[&str],
        slots: impl FnOnce(&Path, &Config) -> Arc<dyn Slots>,
    ) -> Self {
        let mut h = Self::unstarted(holders);
        h.other_slots = Some(slots(&h.root, &h.config));
        h.serve();
        h
    }

    fn unstarted(holders: &[&str]) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let disk = root.join("disk");
        fs::create_dir_all(root.join("main")).unwrap();
        let issuer = Arc::new(TestIssuer::new());
        let mut lanes = BTreeMap::new();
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
        Self {
            service: None,
            root,
            lanes,
            config,
            runner: Arc::new(KeepRunner::default()),
            slots: Arc::new(TwoSlots::default()),
            other_slots: None,
            issuer,
            creds,
            jobs: Arc::new(Mutex::new(6)),
            lang: Arc::new(Mutex::new("C".into())),
            unreadable: Arc::new(Mutex::new(Vec::new())),
            gate: Arc::new(ReadGate::default()),
            _tmp: tmp,
        }
    }

    fn parts(&self) -> Parts {
        let main = self.root.join("main");
        let mut worktrees: Vec<PathBuf> = self.lanes.values().cloned().collect();
        worktrees.push(main.clone());
        Parts {
            config: self.config.clone(),
            runner: Arc::clone(&self.runner) as Arc<dyn Runner>,
            slots: self
                .other_slots
                .clone()
                .unwrap_or_else(|| Arc::clone(&self.slots) as Arc<dyn Slots>),
            facts: Arc::new(LaneFacts {
                main,
                worktrees,
                jobs: Arc::clone(&self.jobs),
                lang: Arc::clone(&self.lang),
                unreadable: Arc::clone(&self.unreadable),
                gate: Arc::clone(&self.gate),
            }),
            issuer: Arc::clone(&self.issuer) as Arc<dyn Issuer>,
            peer_uid: None,
            status_every: protocol::STATUS_EVERY,
        }
    }

    fn serve(&mut self) {
        // A stopped service's connection threads may hold its store for a moment after the stop.
        let deadline = Instant::now() + PATIENCE;
        loop {
            match start(self.parts()) {
                Ok(service) => {
                    self.service = Some(service);
                    return;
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

    pub(super) fn restart(&mut self) {
        self.service.take().unwrap().stop();
        self.serve();
    }

    /// Restarts as after a crash of the whole process: the runner's live runs go with the
    /// stopped service, and with them their hold on its store.
    pub(super) fn restart_after_crash(&mut self) {
        self.service.take().unwrap().stop();
        self.runner.live.lock().unwrap().clear();
        self.serve();
    }

    /// Fails one chosen write of the running service's store.
    pub(super) fn fail_next_write(&self, at: FailWrite) {
        let service = self.service.as_ref().unwrap();
        service.shared.lock().store.fail_next_write(at);
    }

    /// Panics at one chosen write of the running service's store, on the thread that makes it.
    pub(super) fn panic_next_write(&self, at: FailWrite) {
        let service = self.service.as_ref().unwrap();
        service.shared.lock().store.panic_next_write(at);
    }

    /// Fails the running service's next record of a released lock.
    pub(super) fn fail_next_mark_released(&self) {
        let service = self.service.as_ref().unwrap();
        service.shared.lock().store.fail_next_mark_released();
    }

    pub(super) fn client(&self) -> Client {
        let client = Client::connect(self.service.as_ref().unwrap().socket()).unwrap();
        client.set_read_timeout(Some(READ_LIMIT)).unwrap();
        client
    }

    pub(super) fn submit(&self, holder: &str, key: &str) -> RunId {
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

    /// The run's end, within a bound so a run that never ends fails the test in seconds.
    pub(super) fn wait(&self, holder: &str, id: RunId) -> Reply {
        self.client()
            .wait(&self.creds[holder], id, Some(PATIENCE.as_secs()), |_| {})
            .unwrap()
    }

    pub(super) fn list(&self) -> ListView {
        let op = Op::List {
            credential: self.creds.values().next().unwrap().clone(),
        };
        match self.client().call(&op).unwrap() {
            Reply::List { view } => *view,
            other => panic!("list gave {other:?}"),
        }
    }

    /// The queue as `holder`'s session sees it.
    pub(super) fn list_as(&self, holder: &str) -> ListView {
        let op = Op::List {
            credential: self.creds[holder].clone(),
        };
        match self.client().call(&op).unwrap() {
            Reply::List { view } => *view,
            other => panic!("{holder}: list gave {other:?}"),
        }
    }

    /// How many ended notices of run `id` its holder's notices hold.
    pub(super) fn ended_notices(&self, holder: &str, id: RunId) -> usize {
        let op = Op::Notices {
            credential: self.creds[holder].clone(),
            holder: holder.into(),
        };
        match self.client().call(&op).unwrap() {
            Reply::Notices { records } => records
                .iter()
                .filter(|r| r.event.run == id && r.event.kind == EventKind::Ended)
                .count(),
            other => panic!("{holder}: notices gave {other:?}"),
        }
    }

    pub(super) fn audit_events(&self, event: &str, id: RunId) -> usize {
        let text = fs::read_to_string(self.config.state_dir.join(AUDIT_FILE)).unwrap_or_default();
        text.lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|line| line["event"] == event && line["id"] == id.to_string())
            .count()
    }

    pub(super) fn wait_starts(&self, n: usize) -> Vec<RunId> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let starts = self.runner.starts();
            if starts.len() >= n {
                return starts;
            }
            assert!(
                Instant::now() < deadline,
                "{n} starts never came; got {starts:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
}

pub(super) fn held_ids(view: &ListView) -> Vec<RunId> {
    view.held.iter().map(|r| r.id).collect()
}

/// One failure point, then a restart on the same folder.
fn a_partial_write_keeps_one_claim(at: FailWrite) {
    let mut h = Harness::start(&["ada", "bo"]);
    h.fail_next_write(at);
    let a = h.submit("ada", "k1");
    match h.wait("ada", a) {
        Reply::End {
            id,
            state: State::Cancelled,
            code: None,
            reason: Some(reason),
        } if id == a => {
            assert!(reason.starts_with("admission failed: "), "{at:?}: {reason}");
            assert!(reason.contains("test write failure"), "{at:?}: {reason}");
        }
        other => panic!("{at:?}: the failed admission did not end its wait: {other:?}"),
    }
    let a_line = {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.takes.len(), 1, "{at:?}: {:?}", slots.takes);
        assert_eq!(slots.takes[0].0, 0);
        assert!(slots.releases.is_empty(), "{at:?}: {:?}", slots.releases);
        slots.takes[0].1.clone()
    };
    assert!(a_line.starts_with(&format!("ada run={a} ")), "{a_line}");
    assert_eq!(h.audit_events("admission-failed", a), 1, "{at:?}");
    let view = h.list();
    assert_eq!(held_ids(&view), vec![a], "{at:?}: {view:?}");
    assert_eq!(view.held[0].slot, Some(slot_path(0)));
    assert!(
        view.held[0]
            .held
            .as_deref()
            .is_some_and(|why| why.contains("kept")),
        "{at:?}: {view:?}"
    );
    assert!(
        view.queued.is_empty() && view.running.is_empty(),
        "{view:?}"
    );

    // The failed head left the queue: another holder's run takes the other slot.
    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(1), vec![b], "{at:?}");
    h.runner.finish(b);
    assert!(matches!(
        h.wait("bo", b),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));

    h.restart();
    assert_eq!(
        h.audit_events("leftover", a),
        1,
        "{at:?}: one claim accounted for"
    );
    assert_eq!(
        h.audit_events("admission-failed", a),
        1,
        "{at:?}: audited once"
    );
    assert_eq!(held_ids(&h.list()), vec![a], "{at:?}");

    let b2 = h.submit("bo", "k2");
    assert_eq!(
        h.wait_starts(2),
        vec![b, b2],
        "{at:?}: no second start of {a}"
    );
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(
            slots.takes.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
            vec![0, 1, 1],
            "{at:?}"
        );
        assert_eq!(slots.held[0].as_deref(), Some(a_line.as_str()), "{at:?}");
        assert!(
            !slots.releases.contains(&a_line),
            "{at:?}: {a}'s slot was released: {:?}",
            slots.releases
        );
    }
    h.runner.finish(b2);
    assert!(matches!(
        h.wait("bo", b2),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
    assert_eq!(h.slots.state.lock().unwrap().releases.len(), 2, "{at:?}");
}

#[test]
fn a_failed_meta_write_of_the_lock_line_keeps_one_claim() {
    a_partial_write_keeps_one_claim(FailWrite {
        into: State::Admitting,
        lock_line: true,
        step: WriteStep::Meta,
    });
}

#[test]
fn a_failed_key_write_of_the_lock_line_keeps_one_claim() {
    a_partial_write_keeps_one_claim(FailWrite {
        into: State::Admitting,
        lock_line: true,
        step: WriteStep::KeyRecord,
    });
}

#[test]
fn a_failed_meta_write_of_spawning_keeps_one_claim() {
    a_partial_write_keeps_one_claim(FailWrite {
        into: State::Spawning,
        lock_line: false,
        step: WriteStep::Meta,
    });
}

#[test]
fn a_failed_key_write_of_spawning_keeps_one_claim() {
    a_partial_write_keeps_one_claim(FailWrite {
        into: State::Spawning,
        lock_line: false,
        step: WriteStep::KeyRecord,
    });
}

/// A write that fails before any slot is taken, then a restart on the same folder.
fn a_failed_write_before_a_take_ends_the_run_with_no_claim(at: FailWrite, none_first: bool) {
    let mut h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().none_once = none_first;
    h.fail_next_write(at);
    let a = h.submit("ada", "k1");
    match h.wait("ada", a) {
        Reply::End {
            id,
            state: State::Cancelled,
            code: None,
            reason: Some(reason),
        } if id == a => {
            assert!(reason.starts_with("admission failed: "), "{at:?}: {reason}");
            assert!(reason.contains("test write failure"), "{at:?}: {reason}");
        }
        other => panic!("{at:?}: the failed admission did not end its wait: {other:?}"),
    }
    assert!(h.slots.state.lock().unwrap().takes.is_empty(), "{at:?}");
    assert_eq!(h.audit_events("admission-failed", a), 1, "{at:?}");
    let view = h.list();
    assert!(view.held.is_empty(), "{at:?}: no claim is kept: {view:?}");
    assert!(
        view.queued.is_empty() && view.running.is_empty(),
        "{at:?}: {view:?}"
    );

    // Nothing behind the failed head stalls.
    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(1), vec![b], "{at:?}");
    h.runner.finish(b);
    assert!(matches!(
        h.wait("bo", b),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));

    h.restart();
    assert_eq!(
        h.audit_events("leftover", a),
        0,
        "{at:?}: no claim to account for"
    );
    assert_eq!(
        h.audit_events("admission-failed", a),
        1,
        "{at:?}: audited once"
    );
    let a2 = h.submit("ada", "k2");
    assert_eq!(h.wait_starts(2), vec![b, a2], "{at:?}: no start of {a}");
    h.runner.finish(a2);
    assert!(matches!(
        h.wait("ada", a2),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
    let slots = h.slots.state.lock().unwrap();
    assert_eq!(slots.takes.len(), 2, "{at:?}: {:?}", slots.takes);
    assert_eq!(slots.releases.len(), 2, "{at:?}: each take freed once");
    assert!(slots.held.iter().all(Option::is_none), "{at:?}");
}

#[test]
fn a_failed_meta_write_of_admitting_ends_the_run_with_no_claim() {
    a_failed_write_before_a_take_ends_the_run_with_no_claim(
        FailWrite {
            into: State::Admitting,
            lock_line: false,
            step: WriteStep::Meta,
        },
        false,
    );
}

#[test]
fn a_failed_key_write_of_admitting_ends_the_run_with_no_claim() {
    a_failed_write_before_a_take_ends_the_run_with_no_claim(
        FailWrite {
            into: State::Admitting,
            lock_line: false,
            step: WriteStep::KeyRecord,
        },
        false,
    );
}

#[test]
fn a_failed_meta_write_back_to_the_queue_ends_the_run_with_no_claim() {
    a_failed_write_before_a_take_ends_the_run_with_no_claim(
        FailWrite {
            into: State::Queued,
            lock_line: false,
            step: WriteStep::Meta,
        },
        true,
    );
}

#[test]
fn a_failed_key_write_back_to_the_queue_ends_the_run_with_no_claim() {
    a_failed_write_before_a_take_ends_the_run_with_no_claim(
        FailWrite {
            into: State::Queued,
            lock_line: false,
            step: WriteStep::KeyRecord,
        },
        true,
    );
}

#[test]
fn an_admission_whose_failure_cannot_be_recorded_still_ends_and_frees_its_holder() {
    let mut h = Harness::start(&["ada"]);
    h.fail_next_write(FailWrite {
        into: State::Spawning,
        lock_line: false,
        step: WriteStep::Meta,
    });
    // The cancelled record of the failed admission carries its lock line.
    h.fail_next_write(FailWrite {
        into: State::Cancelled,
        lock_line: true,
        step: WriteStep::Meta,
    });
    let a = h.submit("ada", "k1");
    match h.wait("ada", a) {
        Reply::End {
            id,
            state: State::Cancelled,
            code: None,
            reason: Some(reason),
        } if id == a => assert!(reason.starts_with("admission failed: "), "{reason}"),
        other => panic!("the unrecorded end did not end the wait: {other:?}"),
    }
    let a_line = h.slots.state.lock().unwrap().takes[0].1.clone();
    assert_eq!(h.audit_events("admission-failed", a), 1);
    let view = h.list();
    assert_eq!(held_ids(&view), vec![a], "{view:?}");
    assert!(view.running.is_empty(), "{view:?}");

    // The holder is free for its next run, which takes the other slot.
    let a2 = h.submit("ada", "k2");
    assert_eq!(h.wait_starts(1), vec![a2]);
    h.runner.finish(a2);
    assert!(matches!(
        h.wait("ada", a2),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));

    h.restart();
    assert_eq!(h.audit_events("leftover", a), 1, "one claim accounted for");
    assert_eq!(held_ids(&h.list()), vec![a]);
    let slots = h.slots.state.lock().unwrap();
    assert_eq!(slots.held[0].as_deref(), Some(a_line.as_str()));
    assert!(!slots.releases.contains(&a_line), "{:?}", slots.releases);
    assert_eq!(slots.releases.len(), 1);
}

#[test]
fn a_run_whose_request_the_service_lost_is_cancelled_with_an_ended_notice() {
    let h = Harness::start(&["ada"]);
    // Both slots busy, so the run stays queued while its admitted request goes.
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let a = h.submit("ada", "k1");
    h.service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .admitted
        .remove(&a)
        .expect("the queued run's request");
    h.slots.state.lock().unwrap().held = [None, None];

    match h.wait("ada", a) {
        Reply::End {
            state: State::Cancelled,
            reason: Some(reason),
            ..
        } => assert_eq!(reason, LOST_START),
        other => panic!("the run was not cancelled: {other:?}"),
    }
    assert_eq!(h.audit_events("ended", a), 1);
    let epoch = crate::heavy_queue::store::read_epoch(&h.config.state_dir).unwrap();
    let ended = EventId::of(&epoch, a, EventKind::Ended);
    let op = Op::Notices {
        credential: h.creds["ada"].clone(),
        holder: "ada".into(),
    };
    let records = match h.client().call(&op).unwrap() {
        Reply::Notices { records } => records,
        other => panic!("notices gave {other:?}"),
    };
    assert!(records.iter().any(|r| r.event.id == ended), "{records:?}");
    assert!(h.runner.starts().is_empty());
    assert!(h.slots.state.lock().unwrap().takes.is_empty());
}

#[test]
fn a_scheduler_that_dies_mid_admission_ends_every_waiter_and_keeps_the_heads_claim() {
    let h = Harness::start(&["ada", "bo", "cy"]);
    // Both slots busy, so every run queues before any admission starts.
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let ids: Vec<(&str, RunId)> = ["ada", "bo", "cy"]
        .into_iter()
        .map(|holder| (holder, h.submit(holder, "k1")))
        .collect();
    let waits: Vec<_> = ids
        .iter()
        .map(|&(holder, id)| {
            let mut client = h.client();
            let credential = h.creds[holder].clone();
            thread::spawn(move || {
                client
                    .wait(&credential, id, Some(PATIENCE.as_secs()), |_| {})
                    .unwrap()
            })
        })
        .collect();
    let deadline = Instant::now() + PATIENCE;
    while h.list().waiters < ids.len() {
        assert!(Instant::now() < deadline, "the waiters never registered");
        thread::sleep(Duration::from_millis(10));
    }

    // The head's write of its lock line panics on the scheduler thread, outside every guarded
    // slot call, so only the thread's exit guard sees it.
    h.panic_next_write(FailWrite {
        into: State::Admitting,
        lock_line: true,
        step: WriteStep::Meta,
    });
    h.slots.state.lock().unwrap().held = [None, None];

    let why = format!("{SCHEDULER_DOWN}: the scheduler thread panicked");
    for (wait, &(holder, id)) in waits.into_iter().zip(&ids) {
        match wait.join().unwrap() {
            Reply::End {
                id: ended,
                state: State::Cancelled,
                code: None,
                reason: Some(reason),
            } if ended == id => assert!(reason.starts_with(&why), "{holder}: {reason}"),
            other => panic!("{holder}'s waiter got no terminal outcome: {other:?}"),
        }
    }
    let a = ids[0].1;

    let text = fs::read_to_string(h.config.state_dir.join(AUDIT_FILE)).unwrap();
    let lines: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let stopped: Vec<&Value> = lines
        .iter()
        .filter(|line| line["event"] == "scheduler-stopped")
        .collect();
    assert_eq!(stopped.len(), 1, "{stopped:?}");
    assert_eq!(stopped[0]["reason"], "the scheduler thread panicked");

    // The head was mid-admission with its lock taken: its end is recorded with a held reason, so
    // its claim stays open for a reconcile on proof.
    assert_eq!(h.audit_events("end-unrecorded", a), 0);
    let head = h
        .service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .meta(a)
        .unwrap()
        .unwrap();
    assert_eq!(head.state, State::Cancelled);
    assert!(
        head.held
            .as_deref()
            .is_some_and(|held| held.contains("was admitting")),
        "{head:?}"
    );
    assert!(head.lock_released_at.is_none(), "{head:?}");
    assert!(head.lock_open());
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.takes.len(), 1, "{:?}", slots.takes);
        let a_line = slots.takes[0].1.clone();
        assert!(a_line.starts_with(&format!("ada run={a} ")), "{a_line}");
        assert_eq!(slots.held[0].as_deref(), Some(a_line.as_str()));
        assert!(slots.releases.is_empty(), "{:?}", slots.releases);
    }
    let view = h.list();
    assert_eq!(held_ids(&view), vec![a], "{view:?}");
    assert!(
        view.queued.is_empty() && view.running.is_empty(),
        "{view:?}"
    );
    assert_eq!(view.others.queued, 0, "{view:?}");
    assert!(
        view.scheduler
            .as_deref()
            .is_some_and(|down| down.starts_with(&why)),
        "{view:?}"
    );

    // Every queued run, the head too, ends recorded, with its ended notice.
    let epoch = crate::heavy_queue::store::read_epoch(&h.config.state_dir).unwrap();
    for &(holder, id) in &ids {
        assert_eq!(h.audit_events("ended", id), 1, "{holder}");
        let op = Op::Notices {
            credential: h.creds[holder].clone(),
            holder: holder.into(),
        };
        let records = match h.client().call(&op).unwrap() {
            Reply::Notices { records } => records,
            other => panic!("{holder}: notices gave {other:?}"),
        };
        let ended = EventId::of(&epoch, id, EventKind::Ended);
        assert!(
            records.iter().any(|r| r.event.id == ended),
            "{holder}: {records:?}"
        );
    }

    // A same-key resubmit still finds its own run.
    for &(holder, id) in &ids {
        assert_eq!(h.submit(holder, "k1"), id, "{holder}");
    }
    // A new submit is denied: nothing would start it.
    let op = Op::Submit {
        credential: h.creds["bo"].clone(),
        holder: "bo".into(),
        key: "k2".into(),
        checkout: h.lanes["bo"].clone(),
        argv: CHECK.iter().map(|a| a.to_string()).collect(),
        env: BTreeMap::new(),
    };
    match h.client().call(&op).unwrap() {
        Reply::Denied { reason } => assert!(reason.starts_with(&why), "{reason}"),
        other => panic!("a submit after the stop was not denied: {other:?}"),
    }
    assert!(h.runner.starts().is_empty());
}

/// Queues one run while both slots are busy, sets every lane's cap to `jobs`, frees the slots and
/// returns the run's end reason, as [`a_fact_changed_after_submit`] shows it.
fn a_cap_changed_after_submit(jobs: u32) -> (Harness, String) {
    a_fact_changed_after_submit(|h| *h.jobs.lock().unwrap() = jobs)
}

/// Queues one run while both slots are busy, lets `change` change what the facts read, frees the
/// slots and returns the run's end reason, once it is shown that the recheck ended it before its
/// admission: no slot taken or released, no start, no claim kept, audited once.
fn a_fact_changed_after_submit(change: impl FnOnce(&Harness)) -> (Harness, String) {
    let h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let a = h.submit("ada", "k1");
    change(&h);
    h.slots.state.lock().unwrap().held = [None, None];
    let reason = match h.wait("ada", a) {
        Reply::End {
            id,
            state: State::Cancelled,
            code: None,
            reason: Some(reason),
        } if id == a => reason,
        other => panic!("the changed run was not refused: {other:?}"),
    };
    assert!(reason.starts_with(DISPATCH_REFUSED), "{reason}");
    {
        let slots = h.slots.state.lock().unwrap();
        assert!(
            slots.takes.is_empty(),
            "no slot was taken: {:?}",
            slots.takes
        );
        assert!(slots.releases.is_empty(), "{:?}", slots.releases);
        assert!(slots.held.iter().all(Option::is_none), "{:?}", slots.held);
    }
    assert!(h.runner.starts().is_empty());
    assert_eq!(h.audit_events("dispatch-refused", a), 1);
    assert_eq!(h.audit_events("admission-failed", a), 0);
    assert_eq!(h.audit_events("admitted", a), 0);
    assert_eq!(h.audit_events("ended", a), 1);
    assert_eq!(
        h.ended_notices("ada", a),
        1,
        "one notice for the refused run"
    );
    let view = h.list();
    assert!(view.held.is_empty(), "no claim is kept: {view:?}");
    assert!(
        view.queued.is_empty() && view.running.is_empty(),
        "{view:?}"
    );
    let meta = h
        .service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .meta(a)
        .unwrap()
        .unwrap();
    assert!(!meta.lock_open(), "{meta:?}");
    (h, reason)
}

#[test]
fn a_cap_raised_past_six_after_submit_is_refused_at_dispatch_with_no_slot_taken() {
    let (h, reason) = a_cap_changed_after_submit(7);
    assert!(reason.contains("jobs = 7, not 1 to 6"), "{reason}");

    // Nothing stalls, and both slots are still there to take.
    *h.jobs.lock().unwrap() = 6;
    let b = h.submit("bo", "k1");
    let a2 = h.submit("ada", "k2");
    assert_eq!(h.wait_starts(2), vec![b, a2]);
    h.runner.finish(b);
    h.runner.finish(a2);
    for (holder, id) in [("bo", b), ("ada", a2)] {
        assert!(matches!(
            h.wait(holder, id),
            Reply::End {
                state: State::Ok,
                ..
            }
        ));
    }
    let slots = h.slots.state.lock().unwrap();
    assert_eq!(slots.takes.len(), 2, "{:?}", slots.takes);
    assert_eq!(slots.releases.len(), 2, "each take freed once");
}

#[test]
fn a_cap_lowered_after_submit_is_refused_at_dispatch_as_a_change() {
    let (h, reason) = a_cap_changed_after_submit(4);
    assert!(
        reason.contains("the jobs cap is 4") && reason.contains("not the 6"),
        "{reason}"
    );

    // A new submit is checked against the cap as it is now, and starts.
    let a2 = h.submit("ada", "k2");
    assert_eq!(h.wait_starts(1), vec![a2]);
    h.runner.finish(a2);
    assert!(matches!(
        h.wait("ada", a2),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
}

#[test]
fn an_environment_changed_after_submit_is_refused_at_dispatch_as_a_change() {
    let (h, reason) =
        a_fact_changed_after_submit(|h| *h.lang.lock().unwrap() = "en_US.UTF-8".into());
    assert_eq!(
        reason,
        format!("{DISPATCH_REFUSED}: what the run would start changed since its submit")
    );

    // A new submit is checked against the facts as they are now, and starts.
    let a2 = h.submit("ada", "k2");
    assert_eq!(h.wait_starts(1), vec![a2]);
    h.runner.finish(a2);
    assert!(matches!(
        h.wait("ada", a2),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
}

/// A path outside every lane, as a reader's entry names the main checkout's git folder.
const OUTSIDE: &str = "/elsewhere/main/.git/worktrees";

/// Every audit line of `event`.
fn audit_lines(h: &Harness, event: &str) -> Vec<Value> {
    let text = fs::read_to_string(h.config.state_dir.join(AUDIT_FILE)).unwrap_or_default();
    text.lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|line| line["event"] == event)
        .collect()
}

#[test]
fn a_submit_whose_facts_cannot_be_read_tells_the_requester_no_path() {
    let h = Harness::start(&["ada"]);
    let entry = format!("{OUTSIDE} cannot be read (permission denied)");
    *h.unreadable.lock().unwrap() = vec![entry.clone()];
    let op = Op::Submit {
        credential: h.creds["ada"].clone(),
        holder: "ada".into(),
        key: "k1".into(),
        checkout: h.lanes["ada"].clone(),
        argv: CHECK.iter().map(|a| a.to_string()).collect(),
        env: BTreeMap::new(),
    };
    match h.client().call(&op).unwrap() {
        Reply::Denied { reason } => assert_eq!(reason, UNREADABLE_FACTS),
        other => panic!("the submit was not denied: {other:?}"),
    }
    let denied = audit_lines(&h, "denied");
    assert_eq!(denied.len(), 1, "{denied:?}");
    assert_eq!(denied[0]["reason"], UNREADABLE_FACTS);
    assert_eq!(denied[0]["detail"], entry.as_str());
    assert!(h.runner.starts().is_empty());
}

#[test]
fn a_dispatch_read_that_cannot_be_read_ends_the_run_telling_no_path() {
    let entry = format!("{OUTSIDE} cannot be read (permission denied)");
    let (h, reason) =
        a_fact_changed_after_submit(|h| *h.unreadable.lock().unwrap() = vec![entry.clone()]);
    assert_eq!(reason, format!("{DISPATCH_REFUSED}: {UNREADABLE_FACTS}"));
    let refused = audit_lines(&h, "dispatch-refused");
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0]["reason"], reason.as_str());
    assert_eq!(refused[0]["detail"], entry.as_str());
    // The requester's list and notices carry the run's reason alone.
    let view = serde_json::to_string(&h.list_as("ada")).unwrap();
    assert!(!view.contains(OUTSIDE), "{view}");
    let op = Op::Notices {
        credential: h.creds["ada"].clone(),
        holder: "ada".into(),
    };
    let notices = h.client().call(&op).unwrap();
    assert!(matches!(notices, Reply::Notices { .. }), "{notices:?}");
    let shown = serde_json::to_string(&notices).unwrap();
    assert!(!shown.contains(OUTSIDE), "{shown}");
}

#[test]
fn a_take_that_finds_a_new_hold_shows_that_hold_not_no_free_slot() {
    let reason = "free space on the build volume is 24 GiB, below the floor of 25 GiB";
    let h = Harness::start(&["ada"]);
    h.slots.state.lock().unwrap().hold_at_take = Some(reason.into());
    let a = h.submit("ada", "k1");
    let deadline = Instant::now() + PATIENCE;
    while h.list().hold.as_deref() != Some(reason) {
        assert!(Instant::now() < deadline, "the hold never read the floor");
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        h.audit_events("held", a),
        1,
        "the floor is the first and only hold the run shows"
    );
    assert!(h.slots.state.lock().unwrap().takes.is_empty());
    assert!(h.runner.starts().is_empty());

    h.slots.state.lock().unwrap().hold = None;
    assert_eq!(h.wait_starts(1), vec![a]);
    h.runner.finish(a);
    assert!(matches!(
        h.wait("ada", a),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
    let slots = h.slots.state.lock().unwrap();
    assert_eq!(slots.releases.len(), 1, "the one take is freed once");
}

#[test]
fn a_blocked_dispatch_read_lets_another_session_list_and_read_its_result() {
    let h = Harness::start(&["ada", "bo"]);
    // Bo's run ends first, so bo has a finished result to read while ada's read blocks.
    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(1), vec![b]);
    h.runner.finish(b);
    assert!(matches!(
        h.wait("bo", b),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));

    // Both slots busy, so ada's submit read is done before the gate is armed.
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let a = h.submit("ada", "k1");
    let release = h.gate.arm();
    h.slots.state.lock().unwrap().held = [None, None];
    assert_eq!(h.gate.wait_blocked(1), vec!["ada".to_string()]);

    // Each call takes the service's lock; a read made under it would fail the client's bounded
    // read, and the dropped release would let the scheduler go.
    let view = h.list_as("bo");
    assert!(
        view.queued.is_empty() && view.running.is_empty(),
        "{view:?}"
    );
    assert_eq!(
        view.others.queued, 1,
        "ada's head is still queued: {view:?}"
    );
    let op = Op::RunResult {
        credential: h.creds["bo"].clone(),
        id: b,
    };
    match h.client().call(&op).unwrap() {
        Reply::RunResult { meta } => {
            assert_eq!(meta.id, b);
            assert_eq!(meta.state, State::Ok);
        }
        other => panic!("bo's result gave {other:?}"),
    }
    assert_eq!(
        h.runner.starts(),
        vec![b],
        "nothing starts while the read blocks"
    );
    assert_eq!(h.slots.state.lock().unwrap().takes.len(), 1);

    release.release();
    assert_eq!(h.wait_starts(2), vec![b, a]);
    h.runner.finish(a);
    assert!(matches!(
        h.wait("ada", a),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
    assert_eq!(
        h.gate.reads_of("ada"),
        2,
        "one submit read and one dispatch read"
    );
    assert_eq!(h.audit_events("dispatch-refused", a), 0);
    assert_eq!(h.audit_events("admitted", a), 1);
}

#[test]
fn a_submit_while_the_heads_read_blocks_reads_the_head_again_and_starts_it_once() {
    let h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let a = h.submit("ada", "k1");
    let release = h.gate.arm();
    h.slots.state.lock().unwrap().held = [None, None];
    assert_eq!(h.gate.wait_blocked(1), vec!["ada".to_string()]);

    // The head stays ada, but bo's submit changes the queue while ada's read blocks.
    let b = h.submit("bo", "k1");
    release.release();

    assert_eq!(h.wait_starts(2), vec![a, b], "the head starts first, once");
    assert_eq!(
        h.gate.reads_of("ada"),
        3,
        "the stale dispatch read is made again"
    );
    assert_eq!(
        h.gate.reads_of("bo"),
        2,
        "one submit read and one dispatch read"
    );
    assert_eq!(h.audit_events("dispatch-refused", a), 0);
    assert_eq!(h.audit_events("admitted", a), 1);
    assert_eq!(h.slots.state.lock().unwrap().takes.len(), 2);
    for (holder, id) in [("ada", a), ("bo", b)] {
        h.runner.finish(id);
        assert!(matches!(
            h.wait(holder, id),
            Reply::End {
                state: State::Ok,
                ..
            }
        ));
        assert_eq!(h.ended_notices(holder, id), 1);
    }
}

#[test]
fn a_stop_that_comes_while_the_heads_read_blocks_starts_nothing() {
    let mut h = Harness::start(&["ada"]);
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let a = h.submit("ada", "k1");
    let release = h.gate.arm();
    h.slots.state.lock().unwrap().held = [None, None];
    assert_eq!(h.gate.wait_blocked(1), vec!["ada".to_string()]);

    // The stop joins the scheduler, which waits on the read, so it runs on its own thread; the
    // read goes on only once the stop has begun.
    let service = h.service.take().unwrap();
    let shared = Arc::clone(&service.shared);
    let (stopped_tx, stopped) = mpsc::channel();
    let stopper = thread::spawn(move || {
        service.stop();
        let _ = stopped_tx.send(());
    });
    let deadline = Instant::now() + PATIENCE;
    while !shared.stopping.load(std::sync::atomic::Ordering::SeqCst) {
        assert!(Instant::now() < deadline, "the stop never began");
        thread::sleep(Duration::from_millis(10));
    }
    release.release();
    assert!(
        stopped.recv_timeout(PATIENCE).is_ok(),
        "the stop never ended"
    );
    stopper.join().unwrap();

    // The scheduler has ended, so its try at the head is over.
    assert!(h.runner.starts().is_empty(), "{:?}", h.runner.starts());
    let slots = h.slots.state.lock().unwrap();
    assert!(slots.takes.is_empty(), "{:?}", slots.takes);
    assert!(slots.held.iter().all(Option::is_none), "{:?}", slots.held);
    assert_eq!(h.audit_events("admitted", a), 0);
    assert_eq!(h.audit_events("dispatch-refused", a), 0);
    assert_eq!(
        h.gate.reads_of("ada"),
        2,
        "one submit read and one dispatch read"
    );
}

#[test]
fn a_head_cancelled_while_its_read_blocks_starts_nothing_and_the_next_run_starts() {
    let h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let a = h.submit("ada", "k1");
    let b = h.submit("bo", "k1");
    let release = h.gate.arm();
    h.slots.state.lock().unwrap().held = [None, None];
    assert_eq!(h.gate.wait_blocked(1), vec!["ada".to_string()]);
    // Bounded by the client's read, before the test takes the lock itself.
    assert_eq!(h.list_as("bo").queued.len(), 1);

    // No client op cancels a queued run, so the test ends the head as the service's own cancel
    // does: out of the queue, then ended cancelled.
    {
        let shared = &h.service.as_ref().unwrap().shared;
        let mut inner = shared.lock();
        assert_eq!(inner.pop_head(), Some(a));
        shared.cancel_queued(&mut inner, a, "cancelled", None);
    }
    release.release();

    assert_eq!(h.wait_starts(1), vec![b], "only the next run starts");
    match h.wait("ada", a) {
        Reply::End {
            id,
            state: State::Cancelled,
            code: None,
            reason: Some(reason),
        } if id == a => assert_eq!(reason, "cancelled"),
        other => panic!("the cancelled head did not end cancelled: {other:?}"),
    }
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.takes.len(), 1, "{:?}", slots.takes);
        assert!(
            slots.takes[0].1.starts_with(&format!("bo run={b} ")),
            "{:?}",
            slots.takes
        );
    }
    assert_eq!(h.gate.wait_blocked(1), vec!["ada".to_string()]);
    assert_eq!(
        h.gate.reads_of("ada"),
        2,
        "the stale read is not made again"
    );
    assert_eq!(h.audit_events("dispatch-refused", a), 0);
    assert_eq!(h.audit_events("admission-failed", a), 0);
    assert_eq!(h.audit_events("admitted", a), 0);
    assert_eq!(h.audit_events("ended", a), 1);
    assert_eq!(h.ended_notices("ada", a), 1);

    h.runner.finish(b);
    assert!(matches!(
        h.wait("bo", b),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
}
