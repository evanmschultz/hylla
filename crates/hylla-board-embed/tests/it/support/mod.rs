//! Fakes for the four ports, sharing one clock and one ordered call log.

#![allow(dead_code)]

mod model;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

use async_trait::async_trait;
use hylla_board_embed::{
    Declared, Fence, Fenced, Page, Phase, PieceFailure, PieceNow, PieceResult, Pieces, PortError,
    Published, Refused, SetAside, Settings, Store, StoreState, TextResult, Timer, Waiting, Worker,
};

/// The fake store's mark for a parked row: never due by time.
pub const PARKED: i64 = i64::MAX;
use hylla_model::{ArtifactRef, HashHex, NodeId, NodeIdBuilder, Snapshot};

pub use model::FakeModel;

pub const GENERATION: &str = "gen-1";

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("fake state lock")
}

pub fn node(name: &str) -> NodeId {
    let board = ArtifactRef::new("board", "main").expect("artifact");
    NodeIdBuilder::new(&board).segment(name).build()
}

pub fn fingerprint(n: u64) -> HashHex {
    HashHex::parse(format!("{n:016x}")).expect("fingerprint")
}

pub fn settings() -> Settings {
    Settings {
        lease_ms: 60_000,
        renew_when_left_ms: 20_000,
        lease_margin_ms: 5_000,
        request_timeout_ms: 30_000,
        batch_pieces: 10,
        close_page: 100,
        fill_page: 100,
        first_delay_ms: 1_000,
        max_delay_ms: 60_000,
        max_tries: 5,
        no_key_wait_ms: 300_000,
        idle_wait_ms: 10_000,
        held_wait_ms: 120_000,
        failed_retry_wait_ms: 86_400_000,
    }
}

/// Every port call in the order it happened. A store call logs its start
/// as `store.<name>(` and its end as `store.<name>)`.
#[derive(Clone, Default)]
pub struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    pub fn push(&self, entry: impl Into<String>) {
        lock(&self.0).push(entry.into());
    }

    pub fn entries(&self) -> Vec<String> {
        lock(&self.0).clone()
    }

    /// The names of the store calls, in order.
    pub fn store_calls(&self) -> Vec<String> {
        self.entries()
            .iter()
            .filter_map(|entry| entry.strip_prefix("store.")?.strip_suffix('('))
            .map(str::to_owned)
            .collect()
    }

    pub fn clear(&self) {
        lock(&self.0).clear();
    }
}

/// A manual clock: only `sleep` and the test move it. The wall time and the
/// elapsed time are kept apart, so a test can step the wall time back.
#[derive(Clone)]
pub struct FakeTimer {
    now: Arc<Mutex<i64>>,
    elapsed: Arc<Mutex<i64>>,
    log: Log,
}

impl FakeTimer {
    /// Moves the wall time and the elapsed time forward.
    pub fn advance(&self, ms: i64) {
        *lock(&self.now) += ms;
        *lock(&self.elapsed) += ms;
    }

    /// Steps the wall time back; the elapsed time stays.
    pub fn step_back(&self, ms: i64) {
        *lock(&self.now) -= ms;
    }

    /// Steps the wall time forward; the elapsed time stays.
    pub fn step_forward(&self, ms: i64) {
        *lock(&self.now) += ms;
    }
}

#[async_trait]
impl Timer for FakeTimer {
    fn now_ms(&self) -> i64 {
        *lock(&self.now)
    }

    fn elapsed_ms(&self) -> i64 {
        *lock(&self.elapsed)
    }

    async fn sleep(&self, ms: i64) {
        self.log.push(format!("timer.sleep {ms}"));
        self.advance(ms);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowState {
    Waiting,
    Failed,
    TooLong,
}

#[derive(Debug, Clone)]
pub struct QueueRow {
    pub node_id: NodeId,
    pub snapshot_start: Snapshot,
    pub tries: u32,
    /// When a waiting row is due; when a failed row failed, as the real
    /// store keeps it.
    pub next_try_ms: i64,
    pub state: RowState,
}

/// The fake store's row, queue and record of every write.
pub struct StoreRow {
    pub owner: Option<String>,
    pub epoch: u64,
    pub lease_until_ms: i64,
    pub generation: Option<String>,
    pub vectors_valid: bool,
    pub phase: Phase,
    pub provider_failure: Option<String>,
    pub provider_failures: u64,
    pub provider_next_probe_ms: Option<i64>,
    pub queue: Vec<QueueRow>,
    /// Pages a close takes before it finds nothing.
    pub close_pages: u32,
    pub fill_pages: u32,
    /// Refuses the next publish with this.
    pub refuse_publish: Option<Refused>,
    pub published: Vec<Vec<PieceResult>>,
    pub failures: Vec<PieceFailure>,
    /// The store's time at each entry of `failures`.
    pub failed_at: Vec<i64>,
    /// Held pieces set aside, with their wait.
    pub defers: Vec<(NodeId, i64)>,
    /// Pieces set aside as parked.
    pub parked: Vec<NodeId>,
    /// Pieces set aside as gone.
    pub gone: Vec<NodeId>,
    /// Unparks that found a parked row and wrote.
    pub unparks: u32,
    /// Stale retries that found a row due and wrote, with the wait each
    /// was asked with.
    pub stale_retries: Vec<i64>,
    pub provider_failed: Vec<(String, i64)>,
    pub recovered: u32,
    pub claims: Vec<String>,
    pub releases: u32,
    /// Writes each claim, then never answers it: a claim whose caller is
    /// stopped while the store writes it.
    pub claim_unanswered: bool,
    /// Holds the next release before the store sees it, never answering:
    /// a release whose caller is stopped before the store writes it.
    pub release_stalls: bool,
    /// Makes the state read fail.
    pub state_fails: bool,
    /// Each call that names a generation, and the generation it named.
    pub generations: Vec<(String, String)>,
    /// Runs inside each renew.
    pub on_renew: Option<Hook>,
    pub admission_error: Option<PortError>,
}

impl StoreRow {
    fn check(&self, fence: &Fence, now: i64) -> Fenced<()> {
        let held = self.owner.as_deref() == Some(fence.owner.as_str())
            && self.epoch == fence.epoch
            && self.lease_until_ms > now;
        if held {
            Ok(())
        } else {
            Err(Refused::FenceLost)
        }
    }

    fn check_generation(&self, fence: &Fence, now: i64, generation: &str) -> Fenced<()> {
        self.check(fence, now)?;
        if self.generation.as_deref() == Some(generation) {
            Ok(())
        } else {
            Err(Refused::WrongGeneration)
        }
    }

    fn row(&mut self, node_id: &NodeId, snapshot_start: Snapshot) -> Option<&mut QueueRow> {
        self.queue.iter_mut().find(|row| {
            row.node_id == *node_id
                && row.snapshot_start == snapshot_start
                && row.state == RowState::Waiting
        })
    }
}

#[derive(Clone)]
pub struct FakeStore {
    pub row: Arc<Mutex<StoreRow>>,
    timer: FakeTimer,
    log: Log,
}

impl FakeStore {
    pub fn row(&self) -> MutexGuard<'_, StoreRow> {
        lock(&self.row)
    }

    /// Runs `body` as one store call, logging its start and end and
    /// yielding inside, so anything run beside it would show in the log.
    async fn call<R>(&self, name: &str, body: impl FnOnce(&mut StoreRow, i64) -> R) -> R {
        self.log.push(format!("store.{name}("));
        tokio::task::yield_now().await;
        let now = self.timer.now_ms();
        let result = body(&mut lock(&self.row), now);
        tokio::task::yield_now().await;
        self.log.push(format!("store.{name})"));
        result
    }

    /// `call` for a call that names a generation, recording which.
    async fn call_for<R>(
        &self,
        name: &str,
        generation: &str,
        body: impl FnOnce(&mut StoreRow, i64) -> R,
    ) -> R {
        let entry = (name.to_owned(), generation.to_owned());
        lock(&self.row).generations.push(entry);
        self.call(name, body).await
    }

    /// The generation each call named `name` carried, in order.
    pub fn generations_of(&self, name: &str) -> Vec<String> {
        self.row()
            .generations
            .iter()
            .filter(|(call, _)| call == name)
            .map(|(_, generation)| generation.clone())
            .collect()
    }
}

#[async_trait]
impl Store for FakeStore {
    async fn admits(
        &self,
        fence: &Fence,
        generation: &str,
        minimum_ms: u64,
    ) -> Result<bool, PortError> {
        let now = self.timer.now_ms();
        let row = self.row();
        if let Some(error) = &row.admission_error {
            return Err(error.clone());
        }
        Ok(row.check(fence, now).is_ok()
            && row.generation.as_deref() == Some(generation)
            && row.lease_until_ms.abs_diff(now) >= minimum_ms)
    }

    async fn claim(&self, owner: &str, lease_ms: i64) -> Result<Option<Fence>, PortError> {
        let claimed = self
            .call("claim", |row, now| {
                if row.owner.is_some() && row.lease_until_ms > now {
                    return Ok(None);
                }
                row.owner = Some(owner.to_owned());
                row.epoch += 1;
                row.lease_until_ms = now + lease_ms;
                row.claims.push(owner.to_owned());
                Ok(Some(Fence {
                    owner: owner.to_owned(),
                    epoch: row.epoch,
                    lease_until_ms: row.lease_until_ms,
                }))
            })
            .await;
        let unanswered = self.row().claim_unanswered;
        if unanswered {
            std::future::pending::<()>().await;
        }
        claimed
    }

    async fn renew(&self, fence: &Fence, lease_ms: i64) -> Result<Fenced<Fence>, PortError> {
        self.call("renew", |row, now| {
            if let Some(hook) = row.on_renew.as_mut() {
                hook();
            }
            Ok(row.check(fence, now).map(|()| {
                row.lease_until_ms = now + lease_ms;
                Fence {
                    lease_until_ms: row.lease_until_ms,
                    ..fence.clone()
                }
            }))
        })
        .await
    }

    async fn release(&self, fence: &Fence) -> Result<(), PortError> {
        let stalls = std::mem::take(&mut self.row().release_stalls);
        if stalls {
            std::future::pending::<()>().await;
        }
        self.call("release", |row, _| {
            if row.owner.as_deref() == Some(fence.owner.as_str()) && row.epoch == fence.epoch {
                row.owner = None;
                row.releases += 1;
            }
            Ok(())
        })
        .await
    }

    async fn release_owner(&self, owner: &str) -> Result<(), PortError> {
        self.call("release_owner", |row, _| {
            if row.owner.as_deref() == Some(owner) {
                row.owner = None;
                row.releases += 1;
            }
            Ok(())
        })
        .await
    }

    async fn state(&self) -> Result<StoreState, PortError> {
        self.call("state", |row, _| {
            if row.state_fails {
                return Err(PortError::new("state unreadable"));
            }
            Ok(StoreState {
                owner: row.owner.clone(),
                lease_until_ms: row.owner.is_some().then_some(row.lease_until_ms),
                generation: row.generation.clone(),
                vectors_valid: row.vectors_valid,
                phase: row.phase,
                provider_failure: row.provider_failure.clone(),
                provider_failures: row.provider_failures,
                provider_next_probe_ms: row.provider_next_probe_ms,
            })
        })
        .await
    }

    async fn begin_generation(
        &self,
        fence: &Fence,
        generation: &str,
    ) -> Result<Fenced<()>, PortError> {
        self.call_for("begin_generation", generation, |row, now| {
            Ok(row.check(fence, now).map(|()| {
                if row.generation.as_deref() != Some(generation) {
                    row.generation = Some(generation.to_owned());
                    row.vectors_valid = false;
                    row.phase = Phase::Closing;
                }
            }))
        })
        .await
    }

    async fn close_page(
        &self,
        fence: &Fence,
        generation: &str,
        _limit: u32,
    ) -> Result<Fenced<Page>, PortError> {
        self.call_for("close_page", generation, |row, now| {
            Ok(row.check_generation(fence, now, generation).and_then(|()| {
                if row.phase != Phase::Closing {
                    return Err(Refused::WrongPhase);
                }
                row.close_pages = row.close_pages.saturating_sub(1);
                let more = row.close_pages > 0;
                if !more {
                    row.phase = Phase::Filling;
                }
                Ok(Page { more })
            }))
        })
        .await
    }

    async fn fill_page(
        &self,
        fence: &Fence,
        generation: &str,
        _limit: u32,
    ) -> Result<Fenced<Page>, PortError> {
        self.call_for("fill_page", generation, |row, now| {
            Ok(row.check_generation(fence, now, generation).and_then(|()| {
                if row.phase != Phase::Filling {
                    return Err(Refused::WrongPhase);
                }
                row.fill_pages = row.fill_pages.saturating_sub(1);
                let more = row.fill_pages > 0;
                if !more {
                    row.phase = Phase::Idle;
                    row.vectors_valid = true;
                }
                Ok(Page { more })
            }))
        })
        .await
    }

    async fn queue_page(&self, limit: u32) -> Result<Vec<Waiting>, PortError> {
        self.call("queue_page", |row, now| {
            Ok(row
                .queue
                .iter()
                .filter(|q| q.state == RowState::Waiting && q.next_try_ms <= now)
                .take(limit as usize)
                .map(|q| Waiting {
                    node_id: q.node_id.clone(),
                    snapshot_start: q.snapshot_start,
                    tries: q.tries,
                })
                .collect())
        })
        .await
    }

    async fn publish(
        &self,
        fence: &Fence,
        generation: &str,
        results: Vec<PieceResult>,
    ) -> Result<Fenced<Published>, PortError> {
        self.call_for("publish", generation, |row, now| {
            if let Some(refused) = row.refuse_publish.take() {
                return Ok(Err(refused));
            }
            if let Err(refused) = row.check_generation(fence, now, generation) {
                return Ok(Err(refused));
            }
            if row.phase == Phase::Closing {
                return Ok(Err(Refused::WrongPhase));
            }
            let mut published = Published::default();
            for result in &results {
                let Some(queued) = row.row(&result.node_id, result.snapshot_start) else {
                    published.not_queued += 1;
                    continue;
                };
                match result.result {
                    TextResult::Vector(_) => {
                        let key = (queued.node_id.clone(), queued.snapshot_start);
                        row.queue
                            .retain(|q| (q.node_id.clone(), q.snapshot_start) != key);
                        published.embedded += 1;
                    }
                    TextResult::TooLong => {
                        queued.state = RowState::TooLong;
                        published.too_long += 1;
                    }
                }
            }
            row.published.push(results.clone());
            Ok(Ok(published))
        })
        .await
    }

    async fn piece_failed(
        &self,
        fence: &Fence,
        generation: &str,
        failure: PieceFailure,
    ) -> Result<Fenced<()>, PortError> {
        self.call_for("piece_failed", generation, |row, now| {
            if let Err(refused) = row.check_generation(fence, now, generation) {
                return Ok(Err(refused));
            }
            if let Some(queued) = row.row(&failure.node_id, failure.snapshot_start) {
                queued.tries += 1;
                queued.next_try_ms = now + failure.retry_in_ms;
                if queued.tries >= failure.max_tries {
                    queued.state = RowState::Failed;
                    queued.next_try_ms = now;
                }
            }
            row.failures.push(failure.clone());
            row.failed_at.push(now);
            Ok(Ok(()))
        })
        .await
    }

    async fn set_aside(
        &self,
        fence: &Fence,
        generation: &str,
        aside: &SetAside,
    ) -> Result<Fenced<()>, PortError> {
        self.call_for("set_aside", generation, |row, now| {
            if let Err(refused) = row.check_generation(fence, now, generation) {
                return Ok(Err(refused));
            }
            for piece in &aside.held {
                if let Some(queued) = row.row(&piece.node_id, piece.snapshot_start) {
                    queued.next_try_ms = now.saturating_add(aside.retry_in_ms);
                }
                row.defers.push((piece.node_id.clone(), aside.retry_in_ms));
            }
            for piece in &aside.parked {
                if let Some(queued) = row.row(&piece.node_id, piece.snapshot_start) {
                    queued.next_try_ms = PARKED;
                }
                row.parked.push(piece.node_id.clone());
            }
            for piece in &aside.gone {
                row.queue.retain(|q| {
                    !(q.node_id == piece.node_id
                        && q.snapshot_start == piece.snapshot_start
                        && q.state == RowState::Waiting)
                });
                row.gone.push(piece.node_id.clone());
            }
            Ok(Ok(()))
        })
        .await
    }

    /// Like the real store, it checks the fence only when a row is parked.
    async fn unpark(&self, fence: &Fence, generation: &str) -> Result<Fenced<u64>, PortError> {
        self.call_for("unpark", generation, |row, now| {
            let parked = |q: &QueueRow| q.state == RowState::Waiting && q.next_try_ms == PARKED;
            if !row.queue.iter().any(parked) {
                return Ok(Ok(0));
            }
            if let Err(refused) = row.check_generation(fence, now, generation) {
                return Ok(Err(refused));
            }
            let mut woken = 0;
            for queued in row.queue.iter_mut().filter(|q| parked(q)) {
                queued.next_try_ms = 0;
                woken += 1;
            }
            row.unparks += 1;
            Ok(Ok(woken))
        })
        .await
    }

    /// Like the real store, it checks the fence only when a row is due, and
    /// wakes the oldest due row only.
    async fn retry_stale(
        &self,
        fence: &Fence,
        generation: &str,
        older_than_ms: i64,
    ) -> Result<Fenced<u64>, PortError> {
        self.call_for("retry_stale", generation, |row, now| {
            let cutoff = now.saturating_sub(older_than_ms);
            let due = |q: &QueueRow| q.state == RowState::Failed && q.next_try_ms <= cutoff;
            if !row.queue.iter().any(due) {
                return Ok(Ok(0));
            }
            if let Err(refused) = row.check_generation(fence, now, generation) {
                return Ok(Err(refused));
            }
            let oldest = row
                .queue
                .iter_mut()
                .filter(|q| due(q))
                .min_by(|a, b| {
                    (a.next_try_ms, &a.node_id, a.snapshot_start).cmp(&(
                        b.next_try_ms,
                        &b.node_id,
                        b.snapshot_start,
                    ))
                })
                .expect("a due row");
            oldest.state = RowState::Waiting;
            oldest.tries = oldest.tries.saturating_sub(1);
            oldest.next_try_ms = 0;
            row.stale_retries.push(older_than_ms);
            Ok(Ok(1))
        })
        .await
    }

    async fn provider_failed(
        &self,
        fence: &Fence,
        generation: &str,
        reason: &str,
        retry_in_ms: i64,
    ) -> Result<Fenced<()>, PortError> {
        self.call_for("provider_failed", generation, |row, now| {
            Ok(row.check_generation(fence, now, generation).map(|()| {
                row.provider_failure = Some(reason.to_owned());
                row.provider_failures += 1;
                row.provider_next_probe_ms = Some(now + retry_in_ms);
                row.provider_failed.push((reason.to_owned(), retry_in_ms));
            }))
        })
        .await
    }

    async fn provider_recovered(
        &self,
        fence: &Fence,
        generation: &str,
    ) -> Result<Fenced<()>, PortError> {
        self.call_for("provider_recovered", generation, |row, now| {
            Ok(row.check_generation(fence, now, generation).map(|()| {
                row.provider_failure = None;
                row.provider_failures = 0;
                row.provider_next_probe_ms = None;
                row.recovered += 1;
            }))
        })
        .await
    }
}

pub struct PiecesRow {
    pub declared: Result<Declared, String>,
    pub revision: u64,
    pub revision_fails: bool,
    pub admission: Option<Result<bool, PortError>>,
    /// Fails the next revision read only.
    pub revision_fails_once: bool,
    /// Moves the revision after every read of it.
    pub revision_moves: bool,
    pub pieces: HashMap<NodeId, PieceNow>,
    pub read_fails: HashSet<NodeId>,
    /// Runs at the start of each piece read, with the piece read.
    pub on_read: Option<ReadHook>,
    /// Runs at the start of each revision read.
    pub on_revision: Option<RevisionHook>,
    /// What `parked_lifted` answers.
    pub parked_lifted: bool,
}

pub type ReadHook = Box<dyn FnMut(&NodeId, &mut PiecesRow) + Send>;
pub type RevisionHook = Box<dyn FnMut(&mut PiecesRow) + Send>;

#[derive(Clone)]
pub struct FakePieces {
    pub row: Arc<Mutex<PiecesRow>>,
    log: Log,
}

impl FakePieces {
    pub fn row(&self) -> MutexGuard<'_, PiecesRow> {
        lock(&self.row)
    }

    /// Sets one piece and moves the revision, as a policy change does.
    pub fn change(&self, name: &str, now: PieceNow) {
        let mut row = self.row();
        row.pieces.insert(node(name), now);
        row.revision += 1;
    }
}

#[async_trait]
impl Pieces for FakePieces {
    async fn declared(&self) -> Result<Declared, PortError> {
        self.log.push("pieces.declared");
        self.row().declared.clone().map_err(PortError::new)
    }

    async fn still_allowed(&self, revision: u64, _: &str) -> Result<bool, PortError> {
        if let Some(answer) = self.row().admission.clone() {
            return answer;
        }
        Ok(self.revision().await? == revision)
    }

    async fn revision(&self) -> Result<u64, PortError> {
        self.log.push("pieces.revision");
        let mut row = self.row();
        if let Some(mut hook) = row.on_revision.take() {
            hook(&mut row);
            row.on_revision = Some(hook);
        }
        if row.revision_fails || std::mem::take(&mut row.revision_fails_once) {
            return Err(PortError::new("policy revision unreadable"));
        }
        let revision = row.revision;
        if row.revision_moves {
            row.revision += 1;
        }
        Ok(revision)
    }

    async fn read(&self, node_id: &NodeId, _version: Snapshot) -> Result<PieceNow, PortError> {
        self.log.push("pieces.read");
        let mut row = self.row();
        if let Some(mut hook) = row.on_read.take() {
            hook(node_id, &mut row);
            row.on_read = Some(hook);
        }
        if row.read_fails.contains(node_id) {
            return Err(PortError::new("policy read failed"));
        }
        Ok(row.pieces.get(node_id).cloned().unwrap_or(PieceNow::Gone))
    }

    async fn parked_lifted(&self) -> Result<bool, PortError> {
        self.log.push("pieces.parked_lifted");
        Ok(self.row().parked_lifted)
    }
}

type Hook = Box<dyn FnMut() + Send>;

pub type FakeWorker = Worker<FakeStore, FakePieces, FakeModel, FakeTimer>;

/// One store, one policy, one model and one clock, shared by every worker
/// a test makes.
pub struct Rig {
    pub log: Log,
    pub timer: FakeTimer,
    pub store: FakeStore,
    pub pieces: FakePieces,
    pub model: FakeModel,
}

impl Rig {
    /// A board on `GENERATION`, idle, with an empty queue, at time 1000.
    pub fn new() -> Self {
        let log = Log::default();
        let timer = FakeTimer {
            now: Arc::new(Mutex::new(1_000)),
            elapsed: Arc::new(Mutex::new(0)),
            log: log.clone(),
        };
        let store = FakeStore {
            row: Arc::new(Mutex::new(StoreRow {
                owner: None,
                epoch: 0,
                lease_until_ms: 0,
                generation: Some(GENERATION.to_owned()),
                vectors_valid: true,
                phase: Phase::Idle,
                provider_failure: None,
                provider_failures: 0,
                provider_next_probe_ms: None,
                queue: Vec::new(),
                close_pages: 1,
                fill_pages: 1,
                refuse_publish: None,
                published: Vec::new(),
                failures: Vec::new(),
                failed_at: Vec::new(),
                defers: Vec::new(),
                parked: Vec::new(),
                gone: Vec::new(),
                unparks: 0,
                stale_retries: Vec::new(),
                provider_failed: Vec::new(),
                recovered: 0,
                claims: Vec::new(),
                releases: 0,
                claim_unanswered: false,
                release_stalls: false,
                state_fails: false,
                generations: Vec::new(),
                on_renew: None,
                admission_error: None,
            })),
            timer: timer.clone(),
            log: log.clone(),
        };
        let pieces = FakePieces {
            row: Arc::new(Mutex::new(PiecesRow {
                declared: Ok(Declared::Usable {
                    generation: GENERATION.to_owned(),
                }),
                revision: 1,
                revision_fails: false,
                admission: None,
                revision_fails_once: false,
                revision_moves: false,
                pieces: HashMap::new(),
                read_fails: HashSet::new(),
                on_read: None,
                on_revision: None,
                parked_lifted: true,
            })),
            log: log.clone(),
        };
        let model = FakeModel::new(timer.clone(), store.row.clone(), log.clone());
        Self {
            log,
            timer,
            store,
            pieces,
            model,
        }
    }

    pub fn worker(&self, owner: &str) -> FakeWorker {
        self.worker_with(owner, settings())
    }

    pub fn worker_with(&self, owner: &str, settings: Settings) -> FakeWorker {
        Worker::new(
            self.store.clone(),
            self.pieces.clone(),
            self.model.clone(),
            self.timer.clone(),
            settings,
            owner,
        )
    }

    /// Queues piece `name` with text `name` and fingerprint `n`, allowed.
    pub fn piece(&self, name: &str, n: u64) {
        self.store.row().queue.push(QueueRow {
            node_id: node(name),
            snapshot_start: Snapshot::new(1),
            tries: 0,
            next_try_ms: 0,
            state: RowState::Waiting,
        });
        self.pieces.row().pieces.insert(
            node(name),
            PieceNow::Allowed {
                text: name.to_owned(),
                fingerprint: fingerprint(n),
            },
        );
    }

    /// The node names of every published batch.
    pub fn published(&self) -> Vec<Vec<String>> {
        self.store
            .row()
            .published
            .iter()
            .map(|batch| batch.iter().map(|r| name_of(&r.node_id)).collect())
            .collect()
    }

    /// Every queued piece's name and tries.
    pub fn tries(&self) -> Vec<(String, u32)> {
        self.store
            .row()
            .queue
            .iter()
            .map(|q| (name_of(&q.node_id), q.tries))
            .collect()
    }
}

/// Every model call was given no more time than the stored lease had left
/// at the call, less the margin.
pub fn assert_calls_end_inside_the_lease(rig: &Rig) {
    let margin = settings().lease_margin_ms;
    for call in &rig.model.row().at {
        assert!(
            call.at_ms + call.timeout_ms <= call.lease_until_ms - margin,
            "a model call may outlive the lease: {call:?}"
        );
    }
}

pub fn name_of(node_id: &NodeId) -> String {
    node_id
        .as_str()
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_owned()
}
