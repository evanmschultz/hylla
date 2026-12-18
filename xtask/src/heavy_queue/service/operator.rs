//! The service's side of operator jobs ([`operator_job`]): the request, the wait to start, the
//! start on a thread of its own, the end, the hold every session's admission gets while a strict
//! job waits, runs or its marker stands, or while a beside job's marker stands, and what a restart
//! keeps of that hold.
//!
//! A job takes no slot, so no slot lock, lock line or slot evidence is ever written for it. Its
//! run moves queued, admitting, spawning and running in the store as a run does, so a restart finds
//! it. A hold kept past the program's end is recorded on the run as `held`, so the requester's
//! list shows the run as holding capacity until the evidence [`Held`] names is in. Only then is
//! the run's record marked free. A kept hold, and a job live past its `max_secs`, holds ordinary
//! admission only up to its limit, as the module doc of [`operator_job`] says; the record stays
//! held past it.
//!
//! The console reaches a job too: `stop-job` sends a running job's group its one SIGTERM,
//! `clear-job` cancels a job that waits to start or lifts a kept hold once its evidence is in, and
//! `clear-job <run id> attest` lifts one on the operator's word when no evidence can come. Each is
//! typed twice and audits its intent, its evidence and its outcome. An operator's act over the
//! socket (`super::operator_act`) runs the same three through the same functions here. An
//! operator's `stop-job` also arms the one SIGKILL the module doc of [`operator_job`] describes,
//! which the job's thread sends after the grace and audits in one `job-kill` line. A job a restart
//! left gets no `stop-job`, since this service is not its parent; `stop-job <run id> attest` and
//! the act `stop-job-attest` send it one SIGTERM on the operator's word instead, as the console's
//! module doc says. No requester reaches them.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;

use super::console::Actor;
use super::*;
use crate::heavy_queue::command_runner;
use crate::heavy_queue::fixture_runner::process_start_time;
use crate::heavy_queue::lock_slots::{GIB, volume_free_bytes};
use crate::heavy_queue::operator_job::{
    self, Active, Form, Group, Held, JobControl, JobEnd, Kill, KillState, OperatorJob, Output,
    Phase, Prepared, Spawned, Stop, StopBy,
};
use crate::heavy_queue::store::Leftover;

/// The denial of a job asked for while the service stops.
const STOPPING: &str = "the service is stopping";
/// The job a leftover run is shown under when no configured job has its folder and argv.
const UNLISTED: &str = "(a job no longer in the config)";
/// Why a job's thread ended with no end of its own.
const THREAD_PANICKED: &str = "the job's thread panicked";
/// What the audit says of a hold the operator cleared on his word.
const ATTESTED: &str =
    "the operator attested that no process of the job remains; this is not evidence";

impl Shared {
    /// Starts the operator job `job` for the requester `holder` names, under `key`, or says why
    /// not. A credential the issuer refuses hears what every op hears. A requester that is not the
    /// credential's own, is no operator or is not among the job's requesters, and a job that does
    /// not exist, all hear [`operator_job::NO_SUCH_JOB`]; only the audit says which. The same key
    /// is the same run. An accepted job is recorded queued and waits to start
    /// ([`Shared::start_pending_job`]); from then on every session's admission is held, or for a
    /// beside job only while its marker stands. While a job waits, runs or its hold is kept, or
    /// its marker stands, a request is refused, never queued.
    pub(super) fn submit_job(
        self: &Arc<Self>,
        credential: &Credential,
        holder: &str,
        job: &str,
        key: &str,
        conn: &Conn,
    ) -> Result<Reply> {
        let principal = match self.authorize("submit-job", credential, None, conn) {
            Ok(principal) => principal,
            Err(reply) => return Ok(reply),
        };
        let fields = json!({
            "op": "submit-job",
            "operator_job": job,
            "holder": holder,
            "session": principal.session_id,
            "key": key,
            "peer_uid": conn.peer_uid,
            "peer_pid": conn.peer_pid,
        });
        let unknown = |detail: &str| {
            let denied = Denied {
                reason: operator_job::NO_SUCH_JOB.into(),
                detail: Some(detail.into()),
            };
            self.deny_with(&fields, denied)
        };
        if principal.holder != holder {
            return Ok(unknown("the credential names another requester"));
        }
        if !self.config.operators.contains_key(holder) {
            return Ok(unknown("the requester is not in [operators]"));
        }
        let Some(declared) = self.config.operator_jobs.get(job) else {
            return Ok(unknown("no job of that name is in [operator_jobs]"));
        };
        if !declared.requesters.iter().any(|r| r == holder) {
            return Ok(unknown("the requester is not among the job's requesters"));
        }
        if !valid_key(key) {
            let reason = format!("key {} is not 1 to 128 of [A-Za-z0-9._-]", echo(key));
            return Ok(self.deny(&fields, reason));
        }
        if let Err(denied) = self.check_grant(&principal) {
            return Ok(unknown(denied.detail.as_deref().unwrap_or(GRANT_NOT_HELD)));
        }
        let hash = operator_job::request_hash(job, holder, key);
        // The key lookup reads only the holder and key; a request names no folder or argv.
        let request = Request {
            holder: holder.into(),
            key: key.into(),
            checkout: declared.cwd.clone(),
            argv: declared.argv.clone(),
            env: BTreeMap::new(),
        };
        let mut guard = self.lock();
        let inner = &mut *guard;
        // First, so a reconnecting requester gets its own run back, even while it runs.
        if let Some(reply) = self.dedup(inner, &request, &principal, &hash, &fields)? {
            return Ok(reply);
        }
        if let Some(down) = self.scheduler_down() {
            return Ok(self.deny(&fields, down));
        }
        if self.stopping.load(Ordering::SeqCst) {
            return Ok(self.deny(&fields, STOPPING.into()));
        }
        if !inner.quit.serving() {
            return Ok(self.deny(&fields, QUIT_DRAINING.into()));
        }
        self.refresh_operator(inner);
        if let Some(active) = &inner.operator {
            let denied = Denied {
                reason: operator_job::JOB_BUSY.into(),
                detail: Some(active.detail()),
            };
            return Ok(self.deny_with(&fields, denied));
        }
        // A marker before the start is another run of the job's work, or a stale one.
        if let Some(marker) = &declared.marker
            && operator_job::marker_stands(marker)
        {
            let why = format!("the job's marker {} already stands", marker.display());
            let denied = Denied {
                reason: operator_job::JOB_BUSY.into(),
                detail: Some(why),
            };
            return Ok(self.deny_with(&fields, denied));
        }
        let now = unix_now();
        let spec = RunSpec {
            holder: holder.into(),
            key: key.into(),
            session: principal.session_id.clone(),
            grant: principal.grant.clone(),
            request_hash: hash,
            checkout: declared.cwd.clone(),
            argv: declared.argv.clone(),
            env_keys: declared.env.keys().cloned().collect(),
        };
        let id = match inner.store.submit(&spec, now) {
            Ok(Submitted::New(id)) => id,
            Ok(Submitted::Existing { id, state, .. }) => {
                if let Err(reply) = self.run_of(inner, "submit-job", id, &principal) {
                    return Ok(reply);
                }
                let hit = with(
                    &fields,
                    json!({ "id": id.to_string(), "state": state.as_str() }),
                );
                self.audit.write("dedup-hit", hit);
                return Ok(Reply::Submitted {
                    id,
                    state,
                    dedup: true,
                });
            }
            Err(SubmitError::KeyReused) => {
                return Ok(self.deny(&fields, "key reused with a different request".into()));
            }
            Err(SubmitError::Invalid(why)) => return Ok(self.deny(&fields, why)),
            Err(SubmitError::Numbering(why)) => {
                let denied = Denied {
                    reason: NUMBERING_DENIED.into(),
                    detail: Some(why),
                };
                return Ok(self.deny_with(&fields, denied));
            }
            Err(SubmitError::Store(e)) => return Err(e),
        };
        self.audit
            .write("submitted", with(&fields, json!({ "id": id.to_string() })));
        let meta = inner
            .store
            .meta(id)?
            .ok_or_else(|| anyhow!("run {id} has no meta after its submit"))?;
        self.submitted_notice(inner, &meta, now);
        // Held from this moment, so no new run is admitted while a strict job waits to start.
        let (waits, drains) = self.job_waits(inner, id, declared, now);
        let accepted = Instant::now();
        let form = declared.form();
        self.audit.write(
            "operator-job-accepted",
            json!({
                "id": id.to_string(),
                "operator_job": job,
                "waits": waits,
                "form": form.word(),
            }),
        );
        inner.operator = Some(Active {
            id,
            job: job.to_string(),
            phase: Phase::Pending {
                waits,
                accepted,
                drains,
                looked: accepted,
                paused: Duration::ZERO,
            },
            form,
        });
        self.changed.notify_all();
        Ok(Reply::Submitted {
            id,
            state: State::Queued,
            dedup: false,
        })
    }

    /// Starts the operator job that waits to start once nothing it waits on remains, or records
    /// what it still waits on, or gives up on it once its `max_wait_secs` have counted or its
    /// `max_drain_secs` have drained. The wait limit counts only while nothing it waits on is a
    /// live ordinary run: a run that drains is no hang of the job's, and a hung one is ended by the
    /// operator's `stop-run`, except one whose record does not parse, which `stop-run` refuses
    /// since it reads the record. The drain limit counts only while it waits on a live run, so a
    /// drain that never ends, that one's too, does not hold every session for good. The scheduler
    /// calls it
    /// under the service's lock on every tick. Nothing starts once a stop has begun or the
    /// scheduler has stopped.
    pub(super) fn start_pending_job(self: &Arc<Self>, inner: &mut Inner) {
        self.start_pending_job_at(inner, unix_now(), Instant::now());
    }

    /// [`Shared::start_pending_job`] at unix second `now`, which the records take, and at `at` on
    /// the monotonic clock, which both limits are measured on. Tests pass an `at` past the job's
    /// `max_wait_secs` or `max_drain_secs`, so no test sleeps for a limit.
    pub(super) fn start_pending_job_at(self: &Arc<Self>, inner: &mut Inner, now: u64, at: Instant) {
        let Some(Active {
            id,
            job,
            phase: Phase::Pending { .. },
            form,
        }) = &inner.operator
        else {
            return;
        };
        let (id, job, form) = (*id, job.clone(), form.clone());
        if self.stopping.load(Ordering::SeqCst)
            || !self.scheduler_up.load(Ordering::SeqCst)
            || !inner.quit.serving()
        {
            return;
        }
        let Some(declared) = self.config.operator_jobs.get(&job) else {
            // The service's config does not change while it runs, so this is not expected.
            self.cancel_pending(inner, id, operator_job::JOB_NOT_STARTED, "service");
            return;
        };
        let (waits, drains) = self.job_waits(inner, id, declared, now);
        let (mut counted, mut drain_time) = (Duration::ZERO, Duration::ZERO);
        if let Some(Active {
            phase:
                Phase::Pending {
                    waits: shown,
                    accepted,
                    drains: drained,
                    looked,
                    paused,
                },
            ..
        }) = &mut inner.operator
        {
            // The span since the last look counts only when that look found no run to drain.
            if !drained.is_empty() {
                *paused += at.saturating_duration_since(*looked);
            }
            *looked = (*looked).max(at);
            shown.clone_from(&waits);
            drained.clone_from(&drains);
            counted = at
                .saturating_duration_since(*accepted)
                .saturating_sub(*paused);
            drain_time = *paused;
        }
        if let Some(waits) = waits {
            if !drains.is_empty() && drain_time >= Duration::from_secs(declared.max_drain_secs) {
                self.give_up_drained(inner, id, &drains, declared.max_drain_secs, drain_time);
            } else if drains.is_empty() && counted >= Duration::from_secs(declared.max_wait_secs) {
                self.give_up_pending(inner, id, &waits, declared.max_wait_secs);
            }
            return;
        }
        // Admitting, then spawning, before the start, so a restart finds a run that may have a
        // child. Neither write takes a slot. The admitting write marks the run a job's, so a
        // restart that finds it admitting knows it is one whatever the config says then.
        let recorded = inner
            .store
            .meta(id)
            .and_then(|meta| meta.ok_or_else(|| anyhow!("run {id} has no meta")))
            .and_then(|meta| {
                let admitting = Change {
                    job: true,
                    ..Change::default()
                };
                inner
                    .store
                    .set_state(id, State::Admitting, admitting, now)?;
                let spawning = Change {
                    beside: matches!(form, Form::Beside(_)),
                    ..Change::default()
                };
                inner.store.set_state(id, State::Spawning, spawning, now)?;
                Ok(meta)
            });
        let meta = match recorded {
            Ok(meta) => meta,
            Err(e) => {
                inner.operator = None;
                self.job_not_recorded(inner, id, &e, now);
                return;
            }
        };
        let word = form.word();
        inner.operator = Some(Active {
            id,
            job: job.clone(),
            // Counted from now until the spawn reports its recorded start, so a spawn that never
            // reports still has its limit.
            phase: Phase::Live {
                since: declared.max_secs.map(|max| now.saturating_add(max)),
                limit_secs: declared.held_limit_secs,
                expired: false,
            },
            form,
        });
        self.audit.write(
            "operator-job-starting",
            json!({
                "id": id.to_string(),
                "operator_job": job,
                "form": word,
                "cwd": declared.cwd.to_string_lossy(),
                "argv": declared.argv,
                "env_keys": declared.env.keys().collect::<Vec<_>>(),
                "marker": declared.marker.as_ref().map(|m| m.to_string_lossy()),
                "run_env": self.config.run_env.word(),
                "waited_s": now.saturating_sub(meta.submitted_at),
            }),
        );
        // One step under the start mark's lock, as an ordinary start checks the stop: a stop that
        // sets the flag unlocked and then reads the mark either finds this job marked or was seen
        // here, and then nothing starts.
        {
            let mut mark = self.job_starting.lock().unwrap_or_else(|e| e.into_inner());
            if self.stopping.load(Ordering::SeqCst) {
                drop(mark);
                let end = JobEnd::NotStarted(STOPPING.to_string());
                self.job_ended_locked(inner, id, &job, end);
                return;
            }
            *mark = Some(id);
        }
        let service_env = operator_job::service_env();
        let prepared = declared.prepare(&self.config, &meta.holder, &meta.key, &service_env);
        let output = inner.store.output_path(id);
        // Spawned under the lock that saw no stop. The thread holds the service only until the
        // job's start is recorded; then a stopped service is dropped while the job runs on, and
        // the next start finds the run.
        let shared = Arc::clone(self);
        let name = job.clone();
        let started = thread::Builder::new()
            .name(format!("heavy-job-{id}"))
            .spawn(move || run_job(shared, id, &name, &prepared, &output));
        match started {
            Ok(_) => inner.job_thread = Some(id),
            Err(e) => {
                let why = format!("cannot start the job's thread: {e}");
                self.job_ended_locked(inner, id, &job, JobEnd::NotStarted(why));
            }
        }
        self.changed.notify_all();
    }

    /// What the operator job run `id`, which waits to start, still waits on at unix second `now`,
    /// or `None` when nothing: its marker, then, for a strict job only, a run's start in flight,
    /// every other run that is live or holds a slot claim, every live run of this service whose
    /// record does not parse and every other set-aside run the slot claims count, and last its
    /// floor; with the live runs among them, which drain.
    fn job_waits(
        &self,
        inner: &mut Inner,
        id: RunId,
        declared: &OperatorJob,
        now: u64,
    ) -> (Option<String>, Vec<RunId>) {
        let mut waits = Vec::new();
        let mut drains = Vec::new();
        if let Some(marker) = &declared.marker
            && operator_job::marker_stands(marker)
        {
            waits.push(format!("its marker {} stands", marker.display()));
        }
        if declared.form() == Form::Strict {
            drains = self.ordinary_waits(inner, id, now, &mut waits);
        }
        if let Some(floor) = floor_wait(declared) {
            waits.push(floor);
        }
        ((!waits.is_empty()).then(|| waits.join("; ")), drains)
    }

    /// Adds to `waits` what keeps a strict job, run `id`, from starting beside ordinary runs at
    /// unix second `now`: a run's start in flight, every other run that is live, every one that
    /// holds a slot claim with no live process of its own, every live run of this service whose
    /// record does not parse, every other set-aside run while [`Shared::set_aside_may_hold`]
    /// counts it, and every run a slot lock names that has no record. Returns the ones recorded running and the live set-aside ones, which drain.
    fn ordinary_waits(
        &self,
        inner: &mut Inner,
        id: RunId,
        now: u64,
        waits: &mut Vec<String>,
    ) -> Vec<RunId> {
        // The service's lock, then the start mark, as the scheduler takes them.
        if self
            .starting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
        {
            waits.push("a run's start is in flight".to_string());
        }
        let runs = match inner.store.read_runs() {
            Ok(runs) => runs,
            Err(e) => {
                waits.push(format!("the runs cannot be read: {e:#}"));
                return Vec::new();
            }
        };
        // A live run of this service whose record does not parse has a live child whatever its
        // record says, and no meta lists it below, so the job waits until it ends; it drains as a
        // live run does. Any other run whose record does not parse is waited on as the slot claims
        // count it. Its first sighting is taken here too, so its waiting limit runs even when no
        // claims read does.
        let (live_set_aside, set_aside): (Vec<RunId>, Vec<RunId>) = runs
            .unreadable
            .iter()
            .map(|bad| bad.id)
            .filter(|&bad| bad != id)
            .partition(|bad| inner.live.contains(bad));
        if !live_set_aside.is_empty() {
            let ids: Vec<String> = live_set_aside.iter().map(RunId::to_string).collect();
            waits.push(format!(
                "runs {} are live and their records do not parse: the job waits until they end; \
                 the wait limit does not count meanwhile, and the drain limit does; stop-run \
                 refuses them, since it reads the record, so the drain limit \
                 (`max_drain_secs`) is the way out if they hang",
                ids.join(", ")
            ));
        }
        for &bad in &set_aside {
            inner.claims_seen.entry(bad).or_insert(now);
        }
        let held = self.set_aside_may_hold(inner, &set_aside, now);
        if !held.is_empty() {
            let ids: Vec<String> = held.iter().map(RunId::to_string).collect();
            waits.push(format!(
                "runs {} have records that do not parse and may hold a slot; a person repairs or \
                 removes those records by hand, a slot lock that still names a removed one is \
                 freed only by reconcile <run id> attest, and one no slot names stops counting at \
                 the waiting limit (`waiting_limit_secs`) from its first sighting",
                ids.join(", ")
            ));
        }
        // A lock that names a run with no record is a claim this service lost: its processes may
        // still run, and only the attested reconcile frees it.
        let names = super::lost_slots::lock_names(&*self.slots);
        let gone: Vec<String> = self
            .recordless_claims(inner, &runs, &names)
            .into_iter()
            .filter(|&gone| gone != id)
            .map(|gone| gone.to_string())
            .collect();
        if !gone.is_empty() {
            waits.push(format!(
                "slot locks name runs {} that have no record; reconcile <run id> attest frees \
                 each, on your word",
                gone.join(", ")
            ));
        }
        let inner: &Inner = inner;
        let (live, claimed): (Vec<&Meta>, Vec<&Meta>) = runs
            .metas
            .iter()
            .filter(|meta| meta.id != id && run_is_live(inner, meta))
            .partition(|meta| run_drains(inner, meta));
        let named = |metas: &[&Meta]| {
            let ids: Vec<String> = metas.iter().map(|meta| meta.id.to_string()).collect();
            ids.join(", ")
        };
        if !live.is_empty() {
            waits.push(format!(
                "runs {} are live and drain: nothing new is admitted until they end; the wait \
                 limit does not count meanwhile, and the drain limit does",
                named(&live)
            ));
        }
        if !claimed.is_empty() {
            waits.push(format!(
                "runs {} hold a slot claim or are still starting",
                named(&claimed)
            ));
        }
        live.iter()
            .map(|meta| meta.id)
            .chain(live_set_aside)
            .collect()
    }

    /// Ends the operator job run `id`, which waits to start, cancelled with `reason`, and lifts its
    /// hold: nothing of it started. `by` names who ended it, for the audit.
    pub(super) fn cancel_pending(&self, inner: &mut Inner, id: RunId, reason: &str, by: &str) {
        let job = inner.operator.take().map(|active| active.job);
        self.cancel_queued(inner, id, reason, None);
        if let Err(e) = inner.store.mark_released(id, unix_now()) {
            let what = format!("recording that run {id} took nothing");
            self.error(&what, &e);
        }
        self.audit.write(
            "operator-job-cancelled",
            json!({
                "id": id.to_string(),
                "operator_job": job,
                "by": by,
                "reason": cut_to(reason, AUDIT_DETAIL_MAX),
            }),
        );
    }

    /// Ends the operator job run `id`, which has waited to start for its whole `limit` and still
    /// waits on `waits`, cancelled with [`operator_job::JOB_WAITED_TOO_LONG`] and what it waited
    /// on, and lifts its hold, so a job that cannot start never holds every session for good.
    fn give_up_pending(&self, inner: &mut Inner, id: RunId, waits: &str, limit: u64) {
        self.audit.write(
            "operator-job-wait-expired",
            json!({
                "id": id.to_string(),
                "max_wait_secs": limit,
                "waits": cut_to(waits, AUDIT_DETAIL_MAX),
            }),
        );
        let reason = format!(
            "{}: {}",
            operator_job::JOB_WAITED_TOO_LONG,
            cut_to(waits, AUDIT_DETAIL_MAX)
        );
        self.cancel_pending(inner, id, &reason, "max-wait");
    }

    /// Ends the operator job run `id`, which has waited on the live runs `runs` to end for
    /// `drained` in all, at least its `limit`, cancelled with
    /// [`operator_job::JOB_DRAINED_TOO_LONG`] and how many runs were left, and lifts its hold. The
    /// runs go on untouched; only the audit names them.
    fn give_up_drained(
        &self,
        inner: &mut Inner,
        id: RunId,
        runs: &[RunId],
        limit: u64,
        drained: Duration,
    ) {
        self.audit.write(
            "operator-job-drain-expired",
            json!({
                "id": id.to_string(),
                "max_drain_secs": limit,
                "drained_s": drained.as_secs(),
                "runs": runs.iter().map(RunId::to_string).collect::<Vec<_>>(),
            }),
        );
        let reason = format!("{}: {}", operator_job::JOB_DRAINED_TOO_LONG, runs.len());
        self.cancel_pending(inner, id, &reason, "max-drain");
    }

    /// Records the submitted notice of an operator job's run; a failure is audited, and the next
    /// start's reconcile records what is missing.
    fn submitted_notice(&self, inner: &mut Inner, meta: &Meta, now: u64) {
        let kind = EventKind::Submitted;
        if let Err(e) = inner.outbox.enqueue(&self.config, meta, kind, now) {
            self.audit.write(
                "notice-error",
                json!({
                    "id": meta.id.to_string(),
                    "kind": "submitted",
                    "error": cut_to(&format!("{e:#}"), AUDIT_DETAIL_MAX),
                }),
            );
        }
    }

    /// Ends a job's run whose admitting or spawning write failed, before anything started: it
    /// took no slot, so its record is marked free and cancelled.
    fn job_not_recorded(&self, inner: &mut Inner, id: RunId, e: &anyhow::Error, now: u64) {
        let error = cut_to(&format!("{e:#}"), AUDIT_DETAIL_MAX);
        self.audit.write(
            "admission-failed",
            json!({ "id": id.to_string(), "error": error, "operator_job": true }),
        );
        let reason = ADMISSION_FAILED.to_string();
        let change = Change {
            reason: Some(reason.clone()),
            ..Change::default()
        };
        let ended = inner
            .store
            .mark_released(id, now)
            .and_then(|()| inner.store.set_state(id, State::Cancelled, change, now));
        match ended {
            Ok(meta) => self.record_end(inner, &meta, now),
            Err(e) => {
                let state = State::Cancelled;
                self.unrecorded_end(inner, id, state, None, Some(reason), &e);
            }
        }
        self.changed.notify_all();
    }

    /// Records the job's program, which leads its own process group, and its run as running,
    /// even while the service stops, so the next start knows the group. It keeps the program's
    /// one stop for the console.
    pub(super) fn job_spawned(&self, id: RunId, spawned: &Spawned) {
        let mut guard = self.lock();
        let inner = &mut *guard;
        self.unmark_job_start(id);
        let pid = spawned.pid;
        if let Some(control) = &spawned.control {
            inner.job_control = Some((id, Arc::clone(control)));
        }
        let now = unix_now();
        let change = Change {
            child_pid: Some(pid),
            pgid: Some(pid),
            child_start_time: spawned.start,
            ..Change::default()
        };
        let recorded = inner
            .store
            .set_state(id, State::Spawning, change, now)
            .and_then(|_| {
                inner
                    .store
                    .set_state(id, State::Running, Change::default(), now)
            });
        let started = recorded
            .as_ref()
            .ok()
            .and_then(|meta| meta.started_at)
            .unwrap_or(now);
        let max_secs = inner
            .operator
            .as_ref()
            .filter(|active| active.id == id)
            .and_then(|active| self.config.operator_jobs.get(&active.job))
            .and_then(|declared| declared.max_secs);
        if let Some(Active {
            phase: Phase::Live { since, .. },
            ..
        }) = inner.operator.as_mut().filter(|active| active.id == id)
        {
            *since = max_secs.map(|max| started.saturating_add(max));
        }
        match recorded {
            Ok(meta) => self.audit.write(
                "operator-job-started",
                json!({
                    "id": id.to_string(),
                    "holder": meta.holder,
                    "pid": pid,
                    "pgid": pid,
                    "start": spawned.start,
                    "stop_offered": spawned.control.is_some(),
                }),
            ),
            Err(e) => {
                let what = format!("recording the start of operator job run {id}");
                self.error(&what, &e);
            }
        }
        self.changed.notify_all();
    }

    /// Records the end of job `job`'s run `id`. An exit whose output closed and whose marker,
    /// if any, is gone lifts the hold on admission; any other end keeps it, recorded on the run,
    /// with the evidence it waits for.
    fn job_ended(&self, id: RunId, job: &str, end: JobEnd) {
        let mut guard = self.lock();
        self.job_ended_locked(&mut guard, id, job, end);
    }

    /// [`Shared::job_ended`], under the service's lock the caller holds.
    fn job_ended_locked(&self, inner: &mut Inner, id: RunId, job: &str, end: JobEnd) {
        self.unmark_job_start(id);
        if inner.job_control.as_ref().is_some_and(|(of, _)| *of == id) {
            inner.job_control = None;
        }
        // After a stop a started run is left to the next start's recovery; one that never
        // started is ended now, as it leaves nothing to find.
        if self.stopping.load(Ordering::SeqCst) && !matches!(end, JobEnd::NotStarted(_)) {
            return;
        }
        let marker = self.job_marker(job);
        let shown = marker
            .as_ref()
            .map_or_else(|| "none".to_string(), |m| m.display().to_string());
        let Ending {
            code,
            reason,
            held,
            error,
            stopped,
            killed,
        } = ending(&end, marker);
        let state = job_state(code, stopped);
        let kept = held.as_ref().map(|held| held.record_text(job));
        // A late end, as after a panic on the job's thread, never touches another job's hold.
        let theirs = matches!(&inner.operator, Some(active) if active.id != id);
        if !theirs {
            let form = match &inner.operator {
                Some(active) => active.form.clone(),
                None => self.job_form(job),
            };
            // A hold its limit lifted while the program ran stays lifted.
            let lifted = inner
                .operator
                .as_ref()
                .is_some_and(|active| active.phase.lifted_at_limit());
            inner.operator = held.map(|held| Active {
                id,
                job: job.to_string(),
                phase: Phase::Held(Held {
                    expired: lifted,
                    ..held
                }),
                form,
            });
        }
        let now = unix_now();
        let recorded = self.record_job_end(inner, id, state, code, reason, kept.clone());
        // The limit's clock comes from the end the record took, so a restart finds the same one.
        let declared = self.config.operator_jobs.get(job);
        let max_secs = declared.and_then(|d| d.max_secs);
        let since = inner.store.meta(id).ok().flatten().map_or(now, |meta| {
            hold_since(meta.started_at, meta.ended_at, max_secs, now)
        });
        if let Some(Active {
            id: held_id,
            phase: Phase::Held(held),
            ..
        }) = &mut inner.operator
            && *held_id == id
            && !theirs
        {
            held.since = since;
            held.limit_secs =
                declared.map_or(operator_job::DEFAULT_HELD_LIMIT_SECS, |d| d.held_limit_secs);
        }
        self.audit.write(
            "operator-job-ended",
            json!({
                "id": id.to_string(),
                "operator_job": job,
                "state": state.as_str(),
                "code": code,
                "proof": matches!(end, JobEnd::Exited { .. }).then_some(reason),
                "stopped_by": stopped.map(StopBy::word),
                "sigkill_sent": killed,
                "marker": shown,
                "held": kept.as_deref().map(|held| cut_to(held, AUDIT_DETAIL_MAX)),
                "error": error.map(|why| cut_to(why, AUDIT_DETAIL_MAX)),
                "recorded": recorded,
            }),
        );
        self.changed.notify_all();
    }

    /// Clears the start mark of job run `id`, if the mark is that run's.
    fn unmark_job_start(&self, id: RunId) {
        let mut mark = self.job_starting.lock().unwrap_or_else(|e| e.into_inner());
        if *mark == Some(id) {
            *mark = None;
        }
    }

    /// The form job `job` has, strict when it is not configured.
    fn job_form(&self, job: &str) -> Form {
        self.config
            .operator_jobs
            .get(job)
            .map_or(Form::Strict, OperatorJob::form)
    }

    /// The marker job `job` declares, if it is configured and declares one.
    fn job_marker(&self, job: &str) -> Option<PathBuf> {
        let declared = self.config.operator_jobs.get(job)?;
        declared.marker.clone()
    }

    /// Records that output a process of job run `id` holds open did not close within its bound:
    /// the hold waits for the job's process group `pgid` to read empty as well, and this service's
    /// thread no longer keeps the attested clear closed, though it waits on for end of file.
    fn job_output_overdue(&self, id: RunId, pgid: Option<i32>) {
        let mut guard = self.lock();
        let inner = &mut *guard;
        if inner.job_thread == Some(id) {
            inner.job_thread = None;
        }
        if let Some(Active {
            id: held_id,
            phase: Phase::Held(held),
            ..
        }) = &mut inner.operator
            && *held_id == id
            && held.group == Group::Reaped
        {
            held.group = group_of(pgid);
        }
        self.audit.write(
            "operator-output-overdue",
            json!({ "id": id.to_string(), "pgid": pgid }),
        );
        self.changed.notify_all();
    }

    /// Records that the output of job run `id`, held open past its program's end, reached end of
    /// file (`eof`), or that its reader stopped: then the hold waits for the job's process group
    /// `pgid` to read empty instead.
    fn job_output_closed(&self, id: RunId, eof: bool, pgid: Option<i32>) {
        let mut guard = self.lock();
        let inner = &mut *guard;
        if self.stopping.load(Ordering::SeqCst) {
            return;
        }
        let Some(Active {
            id: held_id,
            phase: Phase::Held(held),
            ..
        }) = &mut inner.operator
        else {
            return;
        };
        if *held_id != id {
            return;
        }
        held.output_open = false;
        if !eof {
            held.group = group_of(pgid);
        }
        self.audit.write(
            "operator-output-closed",
            json!({ "id": id.to_string(), "eof": eof }),
        );
        self.refresh_operator(inner);
        self.changed.notify_all();
    }

    /// Writes a job's end to its record, its slotless hold kept as `held`, then audits it as any
    /// run's end and records its ended notice. Whether the store recorded it.
    fn record_job_end(
        &self,
        inner: &mut Inner,
        id: RunId,
        state: State,
        code: Option<i32>,
        reason: &str,
        held: Option<String>,
    ) -> bool {
        let now = unix_now();
        let meta = match inner.store.meta(id) {
            Ok(Some(meta)) => meta,
            Ok(None) => {
                let what = format!("ending operator job run {id}");
                self.error(&what, &anyhow!("no meta"));
                return false;
            }
            Err(e) => {
                self.unrecorded_end(inner, id, state, code, Some(reason.into()), &e);
                return false;
            }
        };
        if meta.state.is_finished() {
            return true;
        }
        // Only a running run may end ok, so a spawn whose record failed is moved there first.
        if meta.state == State::Spawning && code.is_some() {
            let moved = inner
                .store
                .set_state(id, State::Running, Change::default(), now);
            if let Err(e) = moved {
                self.unrecorded_end(inner, id, state, code, Some(reason.into()), &e);
                return false;
            }
        }
        let change = Change {
            code,
            reason: Some(reason.into()),
            held,
            ..Change::default()
        };
        match inner.store.set_state(id, state, change, now) {
            Ok(meta) => {
                self.record_end(inner, &meta, now);
                true
            }
            Err(e) => {
                self.unrecorded_end(inner, id, state, code, Some(reason.into()), &e);
                false
            }
        }
    }

    /// Lifts a kept hold once all the evidence it waits for is in, and marks the run's record
    /// free. A record that cannot be marked keeps the hold, tried again next time.
    pub(super) fn refresh_operator(&self, inner: &mut Inner) {
        let Some(Active {
            id,
            job,
            phase: Phase::Held(held),
            ..
        }) = &inner.operator
        else {
            return;
        };
        if !held.lifts(command_runner::group_is_empty) {
            return;
        }
        let (id, job, evidence) = (*id, job.clone(), held.waits_on());
        match inner.store.mark_released(id, unix_now()) {
            Ok(()) => {
                self.audit.write(
                    "operator-hold-lifted",
                    json!({ "id": id.to_string(), "operator_job": job, "evidence": evidence }),
                );
                inner.operator = None;
                self.changed.notify_all();
            }
            Err(e) => {
                let what = format!("recording that run {id}'s hold lifted");
                self.error(&what, &e);
            }
        }
    }

    /// The hold an operator job puts on every session's admission, if one does now: a strict job
    /// from its request until its hold lifts, with [`operator_job::JOB_RUNS`], or
    /// [`operator_job::drain_hold`] while it waits on live runs to end; a beside job only
    /// while its marker stands, with [`operator_job::JOB_MARKER_HOLDS`]. A kept hold, or a job
    /// live past its `max_secs`, holds no more once its limit passes. The scheduler and the list
    /// ask this before the slots' hold, so when the marker is also the gate's, this text wins.
    pub(super) fn operator_hold(&self, inner: &mut Inner) -> Option<Hold> {
        self.operator_hold_at(inner, unix_now())
    }

    /// [`Shared::operator_hold`] at unix second `now`, which the limit is measured on, so a test
    /// passes a moment past the limit and sleeps for none.
    pub(super) fn operator_hold_at(&self, inner: &mut Inner, now: u64) -> Option<Hold> {
        self.refresh_operator(inner);
        self.expire_operator_hold_at(inner, now);
        let active = inner.operator.as_ref()?;
        if active.phase.lifted_at_limit() {
            return None;
        }
        let reason = match (&active.form, &active.phase) {
            (Form::Strict, Phase::Pending { drains, .. }) if !drains.is_empty() => {
                operator_job::drain_hold(drains.len())
            }
            (Form::Strict, _) => operator_job::JOB_RUNS.to_string(),
            (Form::Beside(_), _) => operator_job::JOB_MARKER_HOLDS.to_string(),
        };
        active
            .form
            .holds_admission()
            .then(|| Hold::with_detail(reason, active.detail()))
    }

    /// The run limit while a beside operator job is live ([`Active::beside_live`]): the config's
    /// `max_runs_beside_job`; `None` while none is. Asked after [`Shared::operator_hold`], which
    /// brings the job's phase up to date.
    pub(super) fn beside_cap(&self, inner: &Inner) -> Option<u32> {
        inner
            .operator
            .as_ref()
            .filter(|active| active.beside_live())
            .map(|_| self.config.max_runs_beside_job())
    }

    /// The hold on every session's admission while a beside operator job is live and the slots
    /// count [`Shared::beside_cap`] runs or more, with [`operator_job::beside_job_hold`]. A count
    /// that cannot be read holds too, with [`operator_job::beside_job_uncounted`], so doubt never
    /// admits a run and its own audit line names why; slots that do not count hold
    /// nothing here. Only new admissions wait: no live run is stopped. Asked after
    /// [`Shared::operator_hold`]. A count that panics is an error, as the slots' hold check's is.
    pub(super) fn beside_hold(&self, inner: &Inner) -> std::result::Result<Option<Hold>, String> {
        let Some(cap) = self.beside_cap(inner) else {
            return Ok(None);
        };
        let live = panic::catch_unwind(AssertUnwindSafe(|| self.slots.beside_live()))
            .map_err(|_| "the slots' live count panicked".to_string())?;
        let detail = |what: String| match inner.operator.as_ref() {
            Some(active) => format!("{what}; {}", active.detail()),
            None => what,
        };
        Ok(match live {
            None => None,
            Some(Ok(live)) if live < cap => None,
            Some(Ok(live)) => Some(Hold::with_detail(
                operator_job::beside_job_hold(cap),
                detail(format!(
                    "live={live}/{} max_runs_beside_job={cap}",
                    self.config.max_runs
                )),
            )),
            Some(Err(e)) => Some(Hold::with_detail(
                operator_job::beside_job_uncounted(cap),
                detail(format!("the live runs cannot be counted: {e}")),
            )),
        })
    }

    /// The hold on queued run `id` when it is a run on a Tauri crate and a job of
    /// [`operator_job::GATE_JOBS`] waits, runs or keeps its hold, with
    /// [`operator_job::TAURI_WAITS_FOR_GATE`]: its test apps and the job's would share ids. A hold
    /// its limit lifted holds no Tauri run either. Asked after [`Shared::operator_hold`], which
    /// brings the job's phase up to date.
    pub(super) fn tauri_hold(&self, inner: &Inner, id: RunId) -> Option<Hold> {
        let tauri = inner
            .admitted
            .get(&id)
            .is_some_and(|queued| queued.admitted.tauri);
        let active = inner.operator.as_ref()?;
        let gate = operator_job::GATE_JOBS.contains(&active.job.as_str());
        if !tauri || !gate || active.phase.lifted_at_limit() {
            return None;
        }
        Some(Hold::with_detail(
            operator_job::TAURI_WAITS_FOR_GATE,
            active.detail(),
        ))
    }

    /// Lifts the hold on ordinary admission of a kept hold, or of a job live past its
    /// `max_secs`, once its limit has passed at unix second `now`, and audits that once with what
    /// the hold still waited on and what the service reads now. Nothing is signalled and nothing
    /// removed, and the service keeps the job, so its next request is still refused and its
    /// evidence or a clear still frees its record. The scheduler calls it on every tick, so the
    /// line comes at the limit with no run queued.
    pub(super) fn expire_operator_hold_at(&self, inner: &mut Inner, now: u64) {
        let Some(active) = inner.operator.as_mut() else {
            return;
        };
        let Some((since, secs)) = active.phase.limit() else {
            return;
        };
        if now < since.saturating_add(secs) {
            return;
        }
        active.phase.lift_at_limit();
        let (id, job) = (active.id, active.job.clone());
        let live = matches!(active.phase, Phase::Live { .. });
        let (form, unproven) = (active.form.word(), active.phase.unproven());
        let held_admission = active.form.holds_admission();
        let readings = clear_evidence(inner, id);
        self.audit.write(
            "operator-hold-expired",
            json!({
                "id": id.to_string(),
                "operator_job": job,
                "form": form,
                "held_admission": held_admission,
                "held_limit_secs": secs,
                "since": since,
                "still_live": live,
                "unproven": cut_to(&unproven, AUDIT_DETAIL_MAX),
                "readings": readings,
            }),
        );
        self.changed.notify_all();
    }
}

/// A job's end state: ok only for exit 0 of a job no stop signalled.
fn job_state(code: Option<i32>, stopped: Option<StopBy>) -> State {
    match (code, stopped) {
        (Some(0), None) => State::Ok,
        _ => State::Failed,
    }
}

/// The job's own thread: starts the program, records its start and its end, then waits for output
/// still held open. It holds `shared` until the start is recorded, so a stop that begins meanwhile
/// still finds the group in the store; after that it reaches the service only while the service
/// lives. A panic here keeps the hold, recorded as an end not known.
fn run_job(shared: Arc<Shared>, id: RunId, job: &str, prepared: &Prepared, output: &Path) {
    let weak = Arc::downgrade(&shared);
    let held = RefCell::new(Some(shared));
    let pgid = Cell::new(None);
    let ran = panic::catch_unwind(AssertUnwindSafe(|| {
        // Nothing starts once a stop has begun.
        let stopping = held
            .borrow()
            .as_ref()
            .is_some_and(|shared| shared.stopping.load(Ordering::SeqCst));
        if stopping {
            let shared = held.borrow_mut().take();
            if let Some(shared) = shared {
                shared.job_ended(id, job, JobEnd::NotStarted(STOPPING.to_string()));
            }
            return;
        }
        let (end, open) = operator_job::run_to_end(
            prepared,
            output,
            command_runner::OutputBound::RUN,
            |spawned| {
                pgid.set(Some(spawned.pid));
                let shared = held.borrow_mut().take();
                if let Some(shared) = shared {
                    shared.job_spawned(id, &spawned);
                }
            },
            |by, stop| {
                if let Some(shared) = weak.upgrade() {
                    let intent = json!({ "by": by.word(), "confirmed": null });
                    shared.audit_stop(id, intent, stop, None);
                }
            },
            |kill| {
                if let Some(shared) = weak.upgrade() {
                    shared.audit_kill(id, kill);
                }
            },
        );
        // A program that never started leaves the service still held here.
        let shared = held.borrow_mut().take().or_else(|| weak.upgrade());
        if let Some(shared) = shared {
            shared.job_ended(id, job, end);
        }
        if let Some(open) = open {
            let eof = open.wait(prepared.marker_wait, || {
                if let Some(shared) = weak.upgrade() {
                    shared.job_output_overdue(id, pgid.get());
                }
            });
            if let Some(shared) = weak.upgrade() {
                shared.job_output_closed(id, eof, pgid.get());
            }
        }
    }));
    let shared = held.borrow_mut().take().or_else(|| weak.upgrade());
    let Some(shared) = shared else {
        return;
    };
    if ran.is_err() {
        let end = JobEnd::Unknown {
            why: THREAD_PANICKED.to_string(),
            pgid: pgid.get(),
        };
        shared.job_ended(id, job, end);
    }
    shared.job_thread_ended(id);
}

/// What a stop of an operator job came to.
pub(super) enum Stopped {
    /// The one SIGTERM was sent now.
    Sent,
    /// The one SIGTERM was sent before; nothing was sent now.
    Already(Repeat),
    /// Nothing was sent, with why.
    Refused(String),
}

/// A stop that found the job's one SIGTERM sent before.
pub(super) struct Repeat {
    /// Who sent the SIGTERM.
    pub(super) by: StopBy,
    /// Where the job's one SIGKILL stands, read once after this stop.
    pub(super) kill: KillState,
    /// Whether this stop armed it.
    pub(super) armed_now: bool,
    /// The grace, in milliseconds.
    pub(super) grace_ms: u64,
}

/// A clear of an operator job that went ahead: the console's line, and whether it changed
/// anything.
pub(super) struct Cleared {
    pub(super) line: String,
    pub(super) changed: bool,
}

/// The console's line for a stop of run `id` that came to `stopped`.
pub(super) fn stop_line(id: RunId, stopped: &Stopped) -> String {
    match stopped {
        Stopped::Sent => format!("{id}: sent its group one SIGTERM"),
        Stopped::Already(Repeat {
            by,
            kill,
            armed_now,
            grace_ms,
        }) => {
            let when = "if it is still this service's unreaped child";
            let again = "it will not be tried again";
            // An act that armed the SIGKILL never reads it unarmed: only the job's thread takes
            // the arm, and it marks the SIGKILL tried as it does (`JobControl::kill_if_due`).
            let kill = match (*armed_now, kill) {
                (true, KillState::Sent) => format!(
                    "; this act armed one SIGKILL, which was sent to its group after the grace of \
                     {grace_ms} ms"
                ),
                (true, KillState::Withheld) => format!(
                    "; this act armed one SIGKILL, which was tried after the grace of {grace_ms} \
                     ms and withheld; {again}"
                ),
                (true, KillState::Armed | KillState::Unarmed) => format!(
                    "; this act armed one SIGKILL, which follows after the grace of {grace_ms} ms \
                     {when}"
                ),
                (false, KillState::Armed) => {
                    format!("; one SIGKILL is already armed and follows after the grace {when}")
                }
                (false, KillState::Sent) => "; its one SIGKILL was already sent".to_string(),
                (false, KillState::Withheld) => {
                    format!("; its one SIGKILL was tried and withheld; {again}")
                }
                (false, KillState::Unarmed) => String::new(),
            };
            format!(
                "{id}: one SIGTERM was already sent, by the {}; no second SIGTERM was sent{kill}",
                by.word()
            )
        }
        Stopped::Refused(why) => format!("{id}: refused, nothing sent: {why}"),
    }
}

/// The console's line for a clear of run `id` that came to `cleared`.
pub(super) fn clear_line(id: RunId, cleared: &std::result::Result<Cleared, String>) -> String {
    match cleared {
        Ok(cleared) => cleared.line.clone(),
        Err(why) => format!("{id}: refused, nothing changed: {why}"),
    }
}

/// What a clear says of a job run whose hold is already lifted and whose record is free.
const ALREADY_CLEARED: &str = "it holds nothing; its hold is already lifted and its record free";

/// What a confirmed `clear-job` may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Clear {
    /// The job waits to start, so a clear cancels it: nothing of it started.
    Pending,
    /// All the evidence the hold waits for is in.
    Evidence,
    /// No evidence can come, and the operator gives his word that no process of the job remains.
    Attested,
}

impl Shared {
    /// Records that the job thread of run `id` has ended, so an attested clear no longer waits
    /// for it.
    fn job_thread_ended(&self, id: RunId) {
        let mut inner = self.lock();
        if inner.job_thread == Some(id) {
            inner.job_thread = None;
        }
        self.changed.notify_all();
    }

    /// The three audit lines of one stop of run `id`: its `intent` (who stopped it, and whether
    /// it was confirmed), what it read, and what it did. `already` names who sent the one SIGTERM
    /// before, when that is why nothing was sent now.
    pub(super) fn audit_stop(
        &self,
        id: RunId,
        intent: Value,
        stop: &Stop,
        already: Option<StopBy>,
    ) {
        let id = id.to_string();
        self.audit
            .write("job-stop-intent", with(&json!({ "id": id }), intent));
        self.audit.write(
            "job-stop-evidence",
            with(&json!({ "id": id }), stop.evidence.clone()),
        );
        let (outcome, reason) = match &stop.sent {
            Ok(()) => ("sigterm-sent", None),
            Err(why) if already.is_some() => ("already-sent", Some(why)),
            Err(why) if stop.tried => ("kill-failed", Some(why)),
            Err(why) => ("refused", Some(why)),
        };
        self.audit.write(
            "job-stop-outcome",
            json!({
                "id": id,
                "outcome": outcome,
                "reason": reason.map(|why| cut_to(why, AUDIT_DETAIL_MAX)),
            }),
        );
    }

    /// The one `job-kill` audit line of the job thread's try at the SIGKILL an operator's stop of
    /// run `id` armed: the proof it was sent on, read with the program unreaped, or why its checks
    /// sent nothing; and the act that armed it, with the operator's name and whole reason.
    fn audit_kill(&self, id: RunId, kill: &Kill) {
        let fields = match &kill.sent {
            Ok(proof) => json!({
                "id": id.to_string(),
                "outcome": "sigkill-sent",
                "pid": proof.pid,
                "pgid": proof.pgid,
                "recorded_start": proof.recorded_start,
                "start_now": proof.start_now,
                "ppid": proof.ppid,
                "reaped": false,
            }),
            Err(why) => json!({
                "id": id.to_string(),
                "outcome": "refused",
                "why": cut_to(why, AUDIT_DETAIL_MAX),
            }),
        };
        self.audit
            .write("job-kill", with(&fields, kill.asker.clone()));
    }

    /// What the console shows before it asks for the run id again: the job and its group, or why
    /// no stop is offered.
    pub(super) fn stop_preview(&self, id: RunId) -> String {
        let inner = self.lock();
        match stop_plan(&inner, id) {
            Ok((job, control)) => format!(
                "run {id} is operator job {job}, pid {pid}, group {pid}",
                pid = control.pid()
            ),
            Err(why) => format!("run {id}: no stop is offered: {why}"),
        }
    }

    /// Sends the running operator job `id`'s group its one SIGTERM for `actor`, or says why not.
    /// An operator's act also arms the job's one SIGKILL after the grace
    /// ([`Shared::stop_job_armed`]); the console's typed `stop-job` arms none.
    pub(super) fn stop_job_by(&self, id: RunId, actor: Actor<'_>) -> Stopped {
        self.stop_job_armed(id, actor, matches!(actor, Actor::Operator(_)))
    }

    /// [`Shared::stop_job_by`], which with `kill` also arms the job's one SIGKILL after the
    /// grace, once the program has had its one SIGTERM
    /// ([`JobControl::terminate_for_operator`]): an operator's act, and the console's force
    /// quit, which leaves no job running with no service to own it. It takes the service's lock,
    /// then the job's, and audits after it lets both go.
    pub(super) fn stop_job_armed(&self, id: RunId, actor: Actor<'_>, kill: bool) -> Stopped {
        let inner = self.lock();
        let (stop, control) = match stop_plan(&inner, id) {
            Ok((_, control)) => {
                let stop = if kill {
                    control.terminate_for_operator(actor.intent(json!({})))
                } else {
                    control.terminate(actor.stop_by())
                };
                (stop, Some(control))
            }
            Err(why) => (Stop::refused(why), None),
        };
        drop(inner);
        let control = control.as_deref();
        // A stop refused before its signal by a control that has sent its SIGTERM is a repeat.
        let already = control
            .and_then(|control| control.signalled())
            .filter(|_| stop.sent.is_err() && !stop.tried);
        let intent = actor.intent(json!({ "confirmed": true }));
        self.audit_stop(id, intent, &stop, already);
        // This stop's evidence, read under the job's lock, says whether this act armed the
        // SIGKILL; one read of the control says where it stands now.
        let kill = control.map_or(KillState::Unarmed, JobControl::kill_state);
        let armed_now = stop.evidence["sigkill_armed_now"] == true;
        let grace_ms = stop.evidence["sigkill_grace_ms"].as_u64().unwrap_or(0);
        match (stop.sent, already) {
            (Ok(()), _) => Stopped::Sent,
            (Err(_), Some(by)) => Stopped::Already(Repeat {
                by,
                kill,
                armed_now,
                grace_ms,
            }),
            (Err(why), None) => Stopped::Refused(why),
        }
    }

    /// What the console shows before it asks for the run id again: whether a clear of `id` may
    /// go ahead, and for an attested one, what the process table shows of the job's group.
    pub(super) fn clear_preview(&self, id: RunId, attest: bool) -> Vec<String> {
        let inner = self.lock();
        if self.job_already_cleared(&inner, id) {
            return vec![format!("run {id}: {ALREADY_CLEARED}")];
        }
        let mut lines = vec![match assess_clear(&inner, id, attest) {
            Ok(Clear::Pending) => {
                format!("run {id}: it has not started; a clear cancels it and lifts the hold")
            }
            Ok(Clear::Evidence) => format!("run {id}: its evidence is in"),
            Ok(Clear::Attested) => format!(
                "run {id}: nothing here shows that its work ended; clear it only once you have \
                 checked by hand that no process of it remains"
            ),
            Err(why) => format!("run {id}: refused: {why}"),
        }];
        let Some(Active {
            job,
            phase: Phase::Held(held),
            ..
        }) = inner.operator.as_ref().filter(|active| active.id == id)
        else {
            return lines;
        };
        if !attest {
            return lines;
        }
        match held.group {
            Group::Empty(pgid) => {
                lines.push(format!(
                    "  its recorded process group {pgid}; check it with: ps -A -o \
                     pid,ppid,pgid,lstart,command, the rows whose pgid is {pgid}"
                ));
                lines.push(format!(
                    "  the run's recorded start: {}; a leader with another start is not the job's",
                    recorded_start(&inner, id)
                ));
                match command_runner::group_members(pgid) {
                    Some(members) if members.is_empty() => {
                        lines.push("  the group lists no member now".to_string());
                    }
                    Some(members) => {
                        for (pid, info) in members {
                            lines.push(match info {
                                Ok(info) => {
                                    let (ppid, start) = (info.ppid, info.start);
                                    format!("  member pid {pid} ppid {ppid} start {start}")
                                }
                                Err(errno) => format!("  member pid {pid} unreadable ({errno})"),
                            });
                        }
                    }
                    None => lines.push("  the group cannot be listed whole".to_string()),
                }
            }
            Group::Unknown => {
                let (argv, cwd) = match self.config.operator_jobs.get(job) {
                    Some(declared) => (declared.argv.join(" "), declared.cwd.display().to_string()),
                    None => ("its argv".to_string(), "its folder".to_string()),
                };
                lines.push(format!(
                    "  no process group was recorded. Find its processes by hand: ps -A -o \
                     pid,pgid,command, for {argv} in {cwd}"
                ));
            }
            Group::Reaped => {}
        }
        lines
    }

    /// Lifts operator job `id`'s kept hold for `actor`: on its evidence, or on the operator's
    /// word when `attest`. A job that waits to start is cancelled instead, in either form. A job
    /// run that holds nothing any more, its record free, is already cleared. It never removes a
    /// file and never sends a signal. Runs under the service's lock.
    pub(super) fn clear_job_by(
        &self,
        id: RunId,
        attest: bool,
        actor: Actor<'_>,
    ) -> std::result::Result<Cleared, String> {
        let mut guard = self.lock();
        let inner = &mut *guard;
        self.clear_intent(id, attest, Some(true), actor);
        let evidence = clear_evidence(inner, id);
        self.audit.write(
            "job-clear-evidence",
            with(&json!({ "id": id.to_string() }), evidence),
        );
        if self.job_already_cleared(inner, id) {
            self.clear_outcome(id, "already-cleared", ALREADY_CLEARED);
            return Ok(Cleared {
                line: format!("{id}: {ALREADY_CLEARED}; nothing changed"),
                changed: false,
            });
        }
        let cleared = match assess_clear(inner, id, attest) {
            Err(why) => {
                self.clear_outcome(id, "refused", &why);
                return Err(why);
            }
            Ok(Clear::Pending) => {
                self.cancel_pending(inner, id, actor.job_cleared(), &actor.by());
                self.clear_outcome(id, "cancelled-pending", "it had not started");
                format!("{id}: it had not started; cancelled, and the hold lifted")
            }
            Ok(Clear::Evidence) => {
                self.refresh_operator(inner);
                if matches!(&inner.operator, Some(active) if active.id == id) {
                    let why = format!("recording the clear failed; clear-job {id} again");
                    self.clear_outcome(id, "failed", &why);
                    return Err(why);
                }
                self.clear_outcome(id, "lifted", "its evidence is in");
                format!("{id}: its evidence is in; the hold lifted")
            }
            Ok(Clear::Attested) => {
                if let Err(e) = inner.store.mark_released(id, unix_now()) {
                    let why = format!("recording the clear failed: {e:#}; clear-job {id} again");
                    self.clear_outcome(id, "failed", &why);
                    return Err(why);
                }
                inner.operator = None;
                self.clear_outcome(id, "cleared-attested", ATTESTED);
                format!("{id}: cleared on your word; the hold lifted")
            }
        };
        self.changed.notify_all();
        Ok(Cleared {
            line: cleared,
            changed: true,
        })
    }

    /// Whether operator job run `id` holds nothing any more: it is not the job the service keeps,
    /// and its record ended and is recorded free. The slotless test covers a job run freed with
    /// no hold text on its record, as one cancelled while it waited (by `clear-job`,
    /// `max_wait_secs`, `max_drain_secs`, a stopped scheduler, or a job no longer declared, all
    /// through `cancel_pending`), one whose admitting or spawning write failed, or one a restart
    /// found admitting, spawning or running and freed on its evidence. Such a record has no slot
    /// and no lock line, so the slotless test covers it whatever marks
    /// its record carries. It holds nothing, so a repeated clear says so; an ordinary run it also
    /// matches is ended and free too, so the answer stays true for it.
    fn job_already_cleared(&self, inner: &Inner, id: RunId) -> bool {
        if matches!(&inner.operator, Some(active) if active.id == id) {
            return false;
        }
        match inner.store.meta(id) {
            Ok(Some(meta)) => {
                let slotless = meta.slot.is_none() && meta.lock_line.is_none();
                meta.state.is_finished()
                    && meta.lock_released_at.is_some()
                    && (slotless || self.operator_run(inner, &meta))
            }
            _ => false,
        }
    }

    /// The first audit line of a clear: who asked, and whether the retyped id confirmed it.
    pub(super) fn clear_intent(
        &self,
        id: RunId,
        attest: bool,
        confirmed: Option<bool>,
        actor: Actor<'_>,
    ) {
        let fields = json!({
            "id": id.to_string(),
            "attest": attest,
            "confirmed": confirmed,
        });
        self.audit.write("job-clear-intent", actor.intent(fields));
    }

    fn clear_outcome(&self, id: RunId, outcome: &str, reason: &str) {
        self.audit.write(
            "job-clear-outcome",
            json!({
                "id": id.to_string(),
                "outcome": outcome,
                "reason": cut_to(reason, AUDIT_DETAIL_MAX),
            }),
        );
    }

    /// The console's `held` lines for the operator job the service keeps, if one: its hold, its
    /// form, and whether a stop or a clear is offered.
    pub(super) fn operator_lines(&self, inner: &Inner) -> Vec<String> {
        let Some(active) = &inner.operator else {
            return vec!["operator job: none holds admission".to_string()];
        };
        let id = active.id;
        let offered = |result: std::result::Result<String, String>| match result {
            Ok(may) => may,
            Err(why) => format!("refused: {why}"),
        };
        let stop = stop_plan(inner, id)
            .map(|(_, control)| format!("may send group {} one SIGTERM", control.pid()));
        let may = |clear: Clear, otherwise: &str| match clear {
            Clear::Pending => "may cancel it".to_string(),
            Clear::Evidence | Clear::Attested => otherwise.to_string(),
        };
        let clear = assess_clear(inner, id, false).map(|clear| may(clear, "may lift it"));
        let attest = assess_clear(inner, id, true).map(|clear| may(clear, "may clear it"));
        let (job, detail) = (&active.job, active.detail());
        let mut lines = vec![
            format!("operator job {job} run {id}: {detail}"),
            format!("  form: {}", active.form.describe()),
        ];
        if active.phase.lifted_at_limit() {
            lines.push(
                "  limit: its hold on ordinary admission lifted at its held_limit_secs; nothing \
                 was signalled or removed"
                    .to_string(),
            );
        } else if let Some((since, secs)) = active.phase.limit() {
            let left = since.saturating_add(secs).saturating_sub(unix_now());
            lines.push(format!(
                "  limit: its hold on ordinary admission lifts by itself in {left}s, its \
                 held_limit_secs of {secs}s"
            ));
        }
        if let Phase::Pending { drains, paused, .. } = &active.phase
            && !drains.is_empty()
        {
            let ids: Vec<String> = drains.iter().map(RunId::to_string).collect();
            let limit = self.config.operator_jobs.get(job).map_or_else(
                || "its max_drain_secs is not known".to_string(),
                |declared| {
                    let left = declared.max_drain_secs.saturating_sub(paused.as_secs());
                    format!(
                        "its max_drain_secs of {}s cancels the job {left}s after the last look if \
                         they still run",
                        declared.max_drain_secs
                    )
                },
            );
            lines.push(format!(
                "  drains: {} live runs: {}; {limit}; nothing new is admitted and the wait limit \
                 does not count until they end; the operator's stop-run ends a hung one whose record \
                 parses, and the drain limit ends the wait on any other",
                drains.len(),
                ids.join(", ")
            ));
        }
        lines.extend([
            format!("  stop-job: {}", offered(stop)),
            format!("  clear-job: {}", offered(clear)),
            format!("  clear-job attest: {}", offered(attest)),
        ]);
        lines
    }
}

/// The job and the one stop of run `id`, the operator job this service runs now, or why no stop
/// is offered.
fn stop_plan(inner: &Inner, id: RunId) -> std::result::Result<(&str, Arc<JobControl>), String> {
    let not_ours = || match inner.store.meta(id) {
        Err(e) => set_aside_act(id, &e),
        Ok(_) => format!("run {id} is not a running operator job of this service"),
    };
    let active = inner
        .operator
        .as_ref()
        .filter(|active| active.id == id)
        .ok_or_else(not_ours)?;
    match &active.phase {
        Phase::Pending { .. } => Err(format!("it has not started; clear-job {id} cancels it")),
        Phase::Live { .. } => match &inner.job_control {
            Some((of, control)) if *of == id => Ok((active.job.as_str(), Arc::clone(control))),
            _ => Err(
                "its program has not started, or its identity was not proven at its start"
                    .to_string(),
            ),
        },
        Phase::Held(_) if inner.job_thread == Some(id) => {
            Err("its program has ended and was reaped".to_string())
        }
        Phase::Held(held) => Err(match held.group {
            Group::Empty(pgid) => format!(
                "this service did not start it or no longer runs it, so group {pgid} is not proven \
                 the job's: the kernel may have given its number to new processes. The run's \
                 recorded start is {}; clear-job {id} attest lists the group's members with their \
                 start times, to compare before anything is done by hand{}",
                recorded_start(inner, id),
                attested_stop_offered(inner, id)
            ),
            Group::Reaped | Group::Unknown => {
                "this service did not start it or no longer runs it, and no process group was \
                 recorded"
                    .to_string()
            }
        }),
    }
}

/// The words that name the attested stop for operator job run `id` when a restart found it live,
/// or nothing.
fn attested_stop_offered(inner: &Inner, id: RunId) -> String {
    let left_live = inner
        .store
        .meta(id)
        .ok()
        .flatten()
        .is_some_and(|meta| matches!(meta.interrupted, Some(State::Spawning | State::Running)));
    if left_live {
        format!(
            "; a restart found it live, so stop-job {id} attest sends its group one SIGTERM on \
             your word while its leader still has its recorded start time"
        )
    } else {
        String::new()
    }
}

/// Run `id`'s recorded start time in microseconds since the epoch, as the process table gave it
/// at the spawn, or that none was recorded.
fn recorded_start(inner: &Inner, id: RunId) -> String {
    let start = inner
        .store
        .meta(id)
        .ok()
        .flatten()
        .and_then(|meta| meta.child_start_time);
    start.map_or_else(|| "not recorded".to_string(), |start| start.to_string())
}

/// Whether a confirmed clear of run `id` may go ahead, on its evidence or, when `attest`, on the
/// operator's word, or why not. It reads the job's marker and group and changes nothing.
fn assess_clear(inner: &Inner, id: RunId, attest: bool) -> std::result::Result<Clear, String> {
    if !matches!(&inner.operator, Some(active) if active.id == id)
        && let Err(e) = inner.store.meta(id)
    {
        return Err(set_aside_act(id, &e));
    }
    let active = match &inner.operator {
        Some(active) if active.id == id => active,
        Some(active) => {
            return Err(format!(
                "run {id} is not the operator job that holds admission; that is {}",
                active.id
            ));
        }
        None => {
            return Err(format!(
                "run {id} is not the operator job that holds admission; none does"
            ));
        }
    };
    let held = match &active.phase {
        Phase::Pending { .. } => return Ok(Clear::Pending),
        Phase::Live { .. } => {
            return Err(format!(
                "the job runs; use stop-job {id}, then wait for its end"
            ));
        }
        Phase::Held(held) => held,
    };
    if inner.job_thread == Some(id) {
        return Err(
            "this service's thread for the job still runs, waiting for its output to close; \
             the hold lifts at its end of file"
                .to_string(),
        );
    }
    if let Some(marker) = &held.marker
        && operator_job::marker_stands(marker)
    {
        return Err(format!(
            "its marker {} stands; check that no process of the job remains, remove the marker \
             by hand, and the hold lifts by itself; clear-job never removes a file",
            marker.display()
        ));
    }
    if attest {
        return Ok(Clear::Attested);
    }
    if held.marker_unknown {
        return Err(format!(
            "its job left the config, so its marker is not known and nothing here shows the job \
             ended; check by hand that no process or marker of it remains, then type clear-job \
             {id} attest"
        ));
    }
    if held.output_open {
        return Err("a process still holds the job's output open".to_string());
    }
    match held.group {
        Group::Reaped => Ok(Clear::Evidence),
        Group::Empty(pgid) => match command_runner::group_is_empty(pgid) {
            Some(true) => Ok(Clear::Evidence),
            Some(false) => Err(format!(
                "process group {pgid} still has members. If none is the job's (the kernel may \
                 have given its number to new processes), check them by hand, then type \
                 clear-job {id} attest"
            )),
            None => Err(format!(
                "process group {pgid} cannot be read whole; check it by hand, then type \
                 clear-job {id} attest"
            )),
        },
        Group::Unknown => Err(format!(
            "no process group was recorded, so nothing here shows the job ended; find its \
             processes by hand, then type clear-job {id} attest"
        )),
    }
}

/// What a clear of run `id` reads, for its evidence audit line.
fn clear_evidence(inner: &Inner, id: RunId) -> Value {
    let meta = inner.store.meta(id).ok().flatten();
    let active = inner.operator.as_ref().filter(|active| active.id == id);
    let held = active.and_then(|active| match &active.phase {
        Phase::Held(held) => Some(held),
        Phase::Pending { .. } | Phase::Live { .. } => None,
    });
    let pgid = held.and_then(|held| match held.group {
        Group::Empty(pgid) => Some(pgid),
        Group::Reaped | Group::Unknown => None,
    });
    json!({
        "job": active.map(|active| active.job.as_str()),
        "phase": active.map(|active| match active.phase {
            Phase::Pending { .. } => "pending",
            Phase::Live { .. } => "live",
            Phase::Held(_) => "held",
        }),
        "marker": held.and_then(|held| held.marker.as_ref()).map(|m| m.to_string_lossy()),
        "marker_stands": held
            .and_then(|held| held.marker.as_deref())
            .map(operator_job::marker_stands),
        "marker_unknown": held.map(|held| held.marker_unknown),
        "group": held.map(|held| format!("{:?}", held.group)),
        "group_empty": pgid.and_then(command_runner::group_is_empty),
        "leader_start_now": pgid.and_then(|pgid| process_start_time(pgid).ok()),
        "recorded_start": meta.as_ref().and_then(|meta| meta.child_start_time),
        "output_open": held.map(|held| held.output_open),
        "thread_live": inner.job_thread == Some(id),
        "store_state": meta.as_ref().map(|meta| meta.state.as_str()),
        "child_pid": meta.as_ref().and_then(|meta| meta.child_pid),
    })
}

/// A job's end as the service records it: the code, the record's reason, the hold kept if any,
/// and the error, who sent the one SIGTERM and whether an operator's SIGKILL followed, which only
/// the audit keeps.
struct Ending<'a> {
    code: Option<i32>,
    reason: &'static str,
    held: Option<Held>,
    error: Option<&'a str>,
    stopped: Option<StopBy>,
    killed: bool,
}

/// How `end` ends a job that declares `marker`. A kept hold's limit is not known here: the caller
/// sets its clock and its length from the run's record and the job's config.
fn ending(end: &JobEnd, marker: Option<PathBuf>) -> Ending<'_> {
    match end {
        JobEnd::NotStarted(why) => Ending {
            code: None,
            reason: operator_job::JOB_NOT_STARTED,
            held: None,
            error: Some(why.as_str()),
            stopped: None,
            killed: false,
        },
        JobEnd::Exited {
            code,
            pgid,
            marker_stands,
            output,
            stopped,
            killed,
        } => {
            // The SIGKILL ended the job, whoever sent the SIGTERM before it.
            let reason = if *killed {
                operator_job::KILLED_BY_OPERATOR
            } else if let Some(by) = stopped {
                by.reason()
            } else if *marker_stands {
                operator_job::MARKER_STANDS
            } else if *output != Output::Closed {
                operator_job::OUTPUT_OPEN
            } else {
                operator_job::ENDED_BY_EXIT_AND_MARKER
            };
            // A reader that failed leaves no end of file to wait for, so the group stands in.
            let group = match output {
                Output::Unknown => group_of(*pgid),
                Output::Closed | Output::Open => Group::Reaped,
            };
            let held = if *marker_stands || *output != Output::Closed {
                Some(Held {
                    marker,
                    marker_unknown: false,
                    group,
                    output_open: *output == Output::Open,
                    // No limit passes before the caller sets the clock.
                    since: u64::MAX,
                    limit_secs: operator_job::DEFAULT_HELD_LIMIT_SECS,
                    expired: false,
                })
            } else {
                None
            };
            Ending {
                code: Some(*code),
                reason,
                held,
                error: None,
                stopped: *stopped,
                killed: *killed,
            }
        }
        JobEnd::Unknown { why, pgid } => Ending {
            code: None,
            reason: operator_job::JOB_END_UNKNOWN,
            held: Some(Held {
                marker,
                marker_unknown: false,
                group: group_of(*pgid),
                output_open: false,
                since: u64::MAX,
                limit_secs: operator_job::DEFAULT_HELD_LIMIT_SECS,
                expired: false,
            }),
            error: Some(why.as_str()),
            stopped: None,
            killed: false,
        },
    }
}

/// The unix second a kept hold's limit counts from, read from a run's recorded `started` and
/// `ended` times: its end, or, when the job declares `max_secs`, its start plus `max_secs` if
/// that came first. A record with no end yet, as when its end write failed, counts from `now`.
fn hold_since(started: Option<u64>, ended: Option<u64>, max_secs: Option<u64>, now: u64) -> u64 {
    let ended = ended.unwrap_or(now);
    match (started, max_secs) {
        (Some(started), Some(max)) => ended.min(started.saturating_add(max)),
        _ => ended,
    }
}

/// What a hold needs of the group `pgid` a job led, if one was recorded.
fn group_of(pgid: Option<i32>) -> Group {
    pgid.map_or(Group::Unknown, Group::Empty)
}

/// The operator job run that waits to start, if one does.
pub(super) fn pending_job(inner: &Inner) -> Option<RunId> {
    match &inner.operator {
        Some(Active {
            id,
            phase: Phase::Pending { .. },
            ..
        }) => Some(*id),
        _ => None,
    }
}

/// What the requester of the operator job that waits to start sees of it, by the job's form.
pub(super) fn pending_waits(inner: &Inner) -> &'static str {
    inner
        .operator
        .as_ref()
        .map_or(operator_job::JOB_WAITS, |active| active.form.waits())
}

/// Whether run `meta`, which keeps a strict operator job from starting, drains: it is recorded
/// running and its end is not yet heard, so its runner holds a process that ends by itself or by
/// the operator's `stop-run`. A run still admitting or spawning may have no process yet, and
/// `stop-run` cannot reach it, so it is waited on with the limit's clock running.
fn run_drains(inner: &Inner, meta: &Meta) -> bool {
    meta.state == State::Running && !inner.unrecorded.contains_key(&meta.id)
}

/// Whether run `meta` keeps a strict operator job from starting: it is admitted and its end is
/// not yet heard, or its record still holds a slot claim, whatever its state.
fn run_is_live(inner: &Inner, meta: &Meta) -> bool {
    let claim = meta.lock_open() || (meta.slot.is_some() && meta.lock_released_at.is_none());
    let admitted = matches!(
        meta.state,
        State::Admitting | State::Spawning | State::Running
    );
    claim || (admitted && !inner.unrecorded.contains_key(&meta.id))
}

/// Why job `declared`'s floor keeps it from starting now, if it declares one: its volume has less
/// free than the floor, or its free space cannot be read.
fn floor_wait(declared: &OperatorJob) -> Option<String> {
    let (Some(volume), Some(gib)) = (&declared.floor_volume, declared.floor_gib) else {
        return None;
    };
    match volume_free_bytes(volume) {
        Ok(free) if free >= gib.saturating_mul(GIB) => None,
        Ok(free) => Some(format!(
            "{} has {} GiB free, below the job's floor of {gib} GiB",
            volume.display(),
            free / GIB
        )),
        Err(e) => Some(format!(
            "the free space on {} cannot be read: {e}",
            volume.display()
        )),
    }
}

/// The hold a restart keeps for an operator job's run it found live, or ended with its hold kept.
/// A restart cannot see the program's exit or its output, so the hold waits for the run's recorded
/// process group to read empty and for the job's marker to go. A run found admitting started no
/// program. A run whose evidence is in now is marked free, so no later restart lists it again.
/// The job is the configured one whose folder and argv the run recorded. A slotless run whose
/// holder is neither a holder nor an operator counts as an operator job's run too when its record
/// marks it a job's, it was found spawning or running, or it ended with a hold its record names as
/// a job's: an operator taken out of the config keeps the hold of a job it left running or
/// holding, and a job it left admitting is freed. With its job gone too,
/// no marker is known, so a run that started holds until the console's attested clear, whatever
/// its process group shows. The hold is beside only when the run's record says it started beside
/// and the matched job is beside in the config now, the same config its marker comes from; any
/// other run holds strictly, so a config changed since the start never releases a run that
/// started strict. The kept hold is written on its run's record, so the store's sweep keeps the
/// record and a later clear finds it. Every such run is audited.
///
/// One hold is kept, the first found; one job runs at a time, so a second is not expected.
/// Whether leftover `left`, with its record `meta`, is an operator job whose operator left the
/// config. An ordinary run past its admission has its slot recorded, so a run with no slot and no
/// lock line that is marked a job's, was found spawning or running, or ended with a job's hold is
/// such a job. Its job mark comes with its admitting write, and its spawn comes only after its
/// spawning write, so one found admitting has no child: [`recovered`] frees it as a run that
/// started nothing. An unmarked run found admitting is not one: an ordinary admission may hold a
/// lock its record does not name yet, so freeing it as a job is unsafe. Such a run stays an
/// ordinary claim that `reconcile` frees once it finds no lock of its line; until then every
/// strict job waits on it, each up to its `max_wait_secs`. The start's leftover lines name only
/// runs this is false for, so a leftover is either a job [`recovered`] takes or a claim the
/// console frees, never both.
pub(super) fn orphan_job(left: &Leftover, meta: Option<&Meta>) -> bool {
    let job_hold = meta
        .and_then(|meta| meta.held.as_deref())
        .is_some_and(Held::is_record_text);
    let job_mark = meta.is_some_and(|meta| meta.job);
    left.slot.is_none()
        && left.lock_line.is_none()
        && (job_mark || job_hold || matches!(left.interrupted, State::Spawning | State::Running))
}

pub(super) fn recovered(
    config: &Config,
    store: &mut Store,
    leftovers: &[Leftover],
    audit: &Audit,
    now: u64,
) -> Option<Active> {
    let mut kept = None;
    for left in leftovers {
        let meta = store.meta(left.id).ok().flatten();
        let orphan = orphan_job(left, meta.as_ref());
        if !orphan && !config.operators.contains_key(&left.holder) {
            continue;
        }
        let job = meta.as_ref().and_then(|meta| {
            config
                .operator_jobs
                .iter()
                .find(|(_, job)| job.cwd == meta.checkout && job.argv == meta.argv)
        });
        // Only the spawning write comes before a start, so a run found admitting started nothing.
        let started = left.interrupted != State::Admitting;
        let marker = job.and_then(|(_, declared)| declared.marker.clone());
        let max_secs = job.and_then(|(_, declared)| declared.max_secs);
        let held = Held {
            marker: marker.filter(|_| started),
            // With its job gone, nothing names its marker, so the group alone never lifts the hold.
            marker_unknown: started && job.is_none(),
            group: if started {
                group_of(left.pgid)
            } else {
                Group::Reaped
            },
            output_open: false,
            // The record's own times, so a later restart counts from the same moment.
            since: meta.as_ref().map_or(now, |meta| {
                hold_since(meta.started_at, meta.ended_at, max_secs, now)
            }),
            limit_secs: job.map_or(operator_job::DEFAULT_HELD_LIMIT_SECS, |(_, declared)| {
                declared.held_limit_secs
            }),
            expired: false,
        };
        let started_beside = meta.as_ref().is_some_and(|meta| meta.beside);
        let form = match job {
            Some((_, declared)) if started_beside => declared.form(),
            _ => Form::Strict,
        };
        let lifts = held.lifts(command_runner::group_is_empty);
        let freed = lifts && store.mark_released(left.id, now).is_ok();
        let holds = !freed && kept.is_none();
        let name = job.map_or_else(|| UNLISTED.to_string(), |(name, _)| name.clone());
        // A kept hold with none on its record, as a run found live has, would be swept in time.
        let recorded = if !holds || meta.as_ref().is_some_and(|meta| meta.held.is_some()) {
            None
        } else {
            Some(match store.hold_lock(left.id, held.record_text(&name)) {
                Ok(_) => "ok".to_string(),
                Err(e) => cut_to(&format!("{e:#}"), AUDIT_DETAIL_MAX),
            })
        };
        audit.write(
            "operator-job-leftover",
            json!({
                "id": left.id.to_string(),
                "holder": left.holder,
                "operator_job": name,
                "interrupted": left.interrupted.as_str(),
                "pgid": left.pgid,
                "waits_on": held.waits_on(),
                "form": form.word(),
                "held": holds,
                "freed": freed,
                "operator_listed": config.operators.contains_key(&left.holder),
                "hold_recorded": recorded,
            }),
        );
        if holds {
            kept = Some(Active {
                id: left.id,
                job: name,
                phase: Phase::Held(held),
                form,
            });
        }
    }
    kept
}

/// The start's line for the operator job's run whose hold a restart kept: what it holds, until
/// what, and the way out. While the job's marker stands every clear is refused, so the line names
/// the marker then, not the attested clear.
pub(super) fn recovered_line(active: &Active) -> String {
    let id = active.id;
    let standing = match &active.phase {
        Phase::Held(held) => held
            .marker
            .as_deref()
            .filter(|marker| operator_job::marker_stands(marker)),
        Phase::Pending { .. } | Phase::Live { .. } => None,
    };
    let way = match standing {
        Some(marker) => format!(
            "once no process of it remains, remove its marker {} by hand; clear-job never \
             removes it",
            marker.display()
        ),
        None => format!(
            "clear-job {id} attest lifts it on your word once you have checked by hand that no \
             process of it remains"
        ),
    };
    format!(
        "heavy: a restart kept an operator job's hold: {}. `held` at the console shows it; {way}",
        active.detail()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_the_output_bound_stopped_ends_failed_with_its_reason() {
        let end = JobEnd::Exited {
            code: 143,
            pgid: Some(4321),
            marker_stands: false,
            output: Output::Closed,
            stopped: Some(StopBy::OutputBound),
            killed: false,
        };
        let ending = ending(&end, None);
        assert_eq!(ending.reason, operator_job::STOPPED_AT_OUTPUT_BOUND);
        assert_eq!(ending.code, Some(143));
        assert!(ending.held.is_none(), "a closed output keeps no hold");
        assert_eq!(job_state(ending.code, ending.stopped), State::Failed);
    }

    #[test]
    fn a_job_an_operators_sigkill_ended_says_so_whoever_sent_its_sigterm() {
        for by in [
            StopBy::Console,
            StopBy::MaxSecs,
            StopBy::Operator,
            StopBy::OutputBound,
        ] {
            let end = JobEnd::Exited {
                code: 137,
                pgid: Some(4321),
                marker_stands: false,
                output: Output::Closed,
                stopped: Some(by),
                killed: true,
            };
            let ending = ending(&end, None);
            assert_eq!(ending.reason, operator_job::KILLED_BY_OPERATOR, "{by:?}");
            assert_eq!(
                ending.stopped,
                Some(by),
                "the audit keeps who sent the SIGTERM"
            );
            assert!(ending.killed);
            assert_eq!(job_state(ending.code, ending.stopped), State::Failed);
        }
    }

    #[test]
    fn a_repeated_stop_says_whether_it_armed_the_sigkill() {
        let id = RunId(7);
        let line = |kill, armed_now| {
            let repeat = Repeat {
                by: StopBy::MaxSecs,
                kill,
                armed_now,
                grace_ms: 30_000,
            };
            stop_line(id, &Stopped::Already(repeat))
        };
        let here = "this act armed one SIGKILL, which follows after the grace of 30000 ms \
                    if it is still this service's unreaped child";
        let fired = "this act armed one SIGKILL, which was sent to its group after the grace of \
                     30000 ms";
        let refused = "this act armed one SIGKILL, which was tried after the grace of 30000 ms \
                       and withheld; it will not be tried again";
        let before = "one SIGKILL is already armed";
        let sent = "its one SIGKILL was already sent";
        let withheld = "its one SIGKILL was tried and withheld; it will not be tried again";
        // (name, the SIGKILL's state, armed_now, the SIGKILL clause, or none). This act armed
        // it and reads it unarmed never happens: only `JobControl::kill_if_due` takes the arm,
        // and it marks the SIGKILL tried as it does.
        use KillState::{Armed, Sent, Unarmed, Withheld};
        let cases = [
            ("armed here, waits", Armed, true, Some(here)),
            ("armed here, then sent", Sent, true, Some(fired)),
            ("armed here, then withheld", Withheld, true, Some(refused)),
            ("armed before", Armed, false, Some(before)),
            ("sent before", Sent, false, Some(sent)),
            ("withheld before", Withheld, false, Some(withheld)),
            ("no SIGKILL", Unarmed, false, None),
        ];
        for (name, kill, armed_now, clause) in cases {
            let got = line(kill, armed_now);
            let by = "already sent, by the max-secs";
            assert!(got.contains(by), "{name}: {got}");
            match clause {
                Some(clause) => {
                    assert!(got.contains(clause), "{name}: {got}");
                    if clause != here && clause != before {
                        assert!(!got.contains("follows"), "{name}: {got}");
                    }
                    for other in [here, fired, refused, before, sent, withheld] {
                        assert!(other == clause || !got.contains(other), "{name}: {got}");
                    }
                }
                None => assert!(!got.contains("SIGKILL"), "{name}: {got}"),
            }
        }
    }

    #[test]
    fn a_kept_holds_limit_counts_from_its_end_or_its_max_secs_moment_whichever_came_first() {
        const S: u64 = 1_000;
        assert_eq!(
            hold_since(Some(S), Some(S + 900), Some(600), 5_000),
            S + 600
        );
        assert_eq!(
            hold_since(Some(S), Some(S + 300), Some(600), 5_000),
            S + 300
        );
        assert_eq!(hold_since(Some(S), Some(S + 900), None, 5_000), S + 900);
        assert_eq!(hold_since(Some(S), None, None, 5_000), 5_000);
        assert_eq!(hold_since(None, Some(S + 900), Some(600), 5_000), S + 900);
    }
}
