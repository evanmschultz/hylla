//! Workflow engine executor (WAVE2 W5).
//!
//! Drives a frozen [`WorkflowDefinition`] to a terminal [`RunReport`] under the
//! load-bearing invariants:
//!
//! - **Readiness = incoming edges satisfied.** Each [`Graph`] scope runs by
//!   in-degree: a node is scheduled once every edge-predecessor completed. Ready
//!   siblings run CONCURRENTLY (fan-out), bounded by ONE shared [`Semaphore`]
//!   (`max_concurrency`) across the whole nested run — never an unbounded
//!   fire-and-forget.
//! - **Bounded concurrency + join-all-only.** Steps run in a [`JoinSet`]; on the
//!   first step failure (or external cancel) the run stops SCHEDULING new steps
//!   and cancels the shared token (tree-kill for in-flight agent spawns) but
//!   still DRAINS every in-flight task before returning — no orphaned tasks.
//! - **Durable resume cache keyed `(run_id, step_key, input_hash)`.** A
//!   SUCCESSFUL leaf result is fsync'd (write-temp → fsync → atomic rename) to a
//!   content-addressed file BEFORE the next step runs, so a fresh [`Engine`]
//!   over the same cache dir (= process state lost to a `kill -9`) resumes:
//!   completed steps are cache HITS (zero re-spawns), only incomplete steps run
//!   (crash-recovery universal ruling). `input_hash` folds the resolved upstream
//!   inputs + the node's `step_def_hash`, so ANY upstream-output change ⇒ a new
//!   hash ⇒ a cache MISS (never a stale reuse).
//! - **Def snapshot pinned at run start.** [`Engine::run`] takes the definition
//!   BY VALUE; the engine never re-reads `settings.db`, so editing the stored def
//!   mid-run cannot perturb an in-flight run (`content_hash` is stamped into the
//!   `run_started` event).
//! - **Agent steps route through the spawner seam.**
//!   Every `agent`/`judge`/`fusion` leaf resolves to ONE [`AgentSpawner::spawn`]
//!   carrying the run's pinned `branch` + `snapshot` — the seam a hylla-harness
//!   `RunDir` + lagom policy impl plugs into. This crate holds NO hylla-harness
//!   dependency: the port keeps the spawn path single + swappable, and the
//!   enrichment/concept crates spawn NOTHING directly (grep-locked in tests).
//!
//! Cache home rationale: a caller-supplied fsync'd file store (dir resolved by
//! `hylla-config`, mirroring `RunDir`'s injected base) is the SMALLEST correct
//! durable substrate for `(run_id, step_key, input_hash) → result`; a
//! `settings.db`-backed repo is a valid future alternative but needs a
//! `hylla-settings` migration (a separate unit), so W5 stays self-contained.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use thiserror::Error;
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinSet;
use xxhash_rust::xxh64::xxh64;

use hylla_settings::{GateOpen, GateRow, GateStatus, SettingsDb, SettingsError};

use crate::def::{
    Arm, ForEach, Gate, GateExpiry, Graph, Inputs, Node, PromptKey, Subscription,
    WorkflowDefinition, conditional_input_hash, expiry_targets, input_hash,
};
use crate::event::{Event, EventEmitter, EventError, EventId, EventName};
use crate::hooks::{
    HookError, HookKindError, HookKindRegistry, HookLimits, HookRuntime, JsonShape,
    SHIPPED_PREDICATE_KIND,
};
use crate::selector::{Selector, StepKey, StepSeg};
use crate::validate::{ValidationError, validate};

/// A cooperative cancellation token (own type — this crate carries no
/// `tokio-util` dep). Backed by a `watch<bool>`: [`Self::cancel`] flips the flag,
/// [`Self::cancelled`] awaits it, [`Self::is_cancelled`] polls it. Clone-shared
/// across every run task; a real hylla-harness spawner bridges it to that crate's
/// `CancellationToken` (spawn a task: `tok.cancelled().await; harness.cancel()`)
/// for process-group tree-kill.
#[derive(Clone)]
pub struct CancelToken {
    rx: watch::Receiver<bool>,
    tx: Arc<watch::Sender<bool>>,
    /// The same request as a plain flag, for sync code that cannot await the
    /// channel: a hook's interrupt handler reads it.
    flag: Arc<AtomicBool>,
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancelToken {
    /// A fresh, un-cancelled token.
    pub fn new() -> Self {
        let (tx, rx) = watch::channel(false);
        Self {
            rx,
            tx: Arc::new(tx),
            flag: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Request cancellation (idempotent). The `send` can only fail if every
    /// receiver dropped; the token holds one `rx` for its whole lifetime, so
    /// that is unreachable — ignored deliberately.
    pub fn cancel(&self) {
        let _ = self.tx.send(true);
        // Raised after the send: whoever sees the flag also sees the channel
        // cancelled, so a hook halted by it is never mistaken for a hook failure.
        self.flag.store(true, std::sync::atomic::Ordering::Release);
    }

    /// The cancel request as a flag a sync interrupt handler can read.
    fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.flag)
    }

    /// Whether cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        *self.rx.borrow()
    }

    /// Resolves once cancellation is requested (returns immediately if already).
    pub async fn cancelled(&self) {
        let mut rx = self.rx.clone();
        if *rx.borrow() {
            return;
        }
        // `changed()` errs only when the sender dropped; the token keeps `tx`
        // alive, so a spurious wake just re-checks the flag and re-waits.
        while rx.changed().await.is_ok() {
            if *rx.borrow() {
                return;
            }
        }
    }
}

/// Retry/backoff policy for a failing agent spawn. Backoff is exponential
/// (`base * 2^(attempt-1)`) clamped to `max_backoff_ms` (an explicit, reported
/// ceiling — never a silent unbounded sleep).
#[derive(Debug, Clone)]
pub struct RetryPolicy {
    /// Extra attempts after the first (`0` = try once, never retry).
    pub max_retries: u32,
    /// First-retry backoff in ms; doubles each subsequent retry.
    pub base_backoff_ms: u64,
    /// Hard ceiling on any single backoff sleep.
    pub max_backoff_ms: u64,
}

impl RetryPolicy {
    /// No retries — a single attempt per step.
    pub fn none() -> Self {
        Self {
            max_retries: 0,
            base_backoff_ms: 0,
            max_backoff_ms: 0,
        }
    }

    /// Backoff duration before retry `attempt` (`attempt` ≥ 1).
    fn backoff(&self, attempt: u32) -> Duration {
        let factor = 2u64.saturating_pow(attempt.saturating_sub(1));
        let ms = self
            .base_backoff_ms
            .saturating_mul(factor)
            .min(self.max_backoff_ms);
        Duration::from_millis(ms)
    }
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 0,
            base_backoff_ms: 50,
            max_backoff_ms: 5_000,
        }
    }
}

/// A cached, durable step result. Only SUCCESSFUL steps are cached — a failed
/// step leaves no entry, so a resume re-runs exactly the incomplete steps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepResult {
    /// The step's output value (referenced by downstream selectors).
    pub output: Value,
    /// Replay seed pinning the hook rng/clock when this result came from a
    /// predicate-gated `conditional` completion (W9-D). `None` for
    /// agent/judge/fusion leaves (no hook ran). Part of a conditional's cache
    /// identity — folded into the entry's `input_hash` via
    /// [`conditional_input_hash`] — so a re-seeded run MISSES (never reuses a
    /// stale branch, AC6). `#[serde(default)]` keeps pre-W9-D leaf cache files
    /// (no field) decodable as `None`.
    #[serde(default)]
    pub hook_seed: Option<u64>,
}

/// Content-addressed durable step-result cache keyed `(run_id, step_key,
/// input_hash)`. Files live under `<base>/<xxh64(run_id)>/…`; a write is
/// crash-safe (temp file → fsync → atomic rename → dir fsync) so a completed
/// result is durable before the engine advances (AC4).
#[derive(Debug, Clone)]
pub struct StepCache {
    base: PathBuf,
}

impl StepCache {
    /// A cache rooted at a caller-supplied (hylla-config-resolved) directory.
    pub fn new(base: impl Into<PathBuf>) -> Self {
        Self { base: base.into() }
    }

    /// Per-run subdir (`xxh64(run_id)` — sidesteps any path meta-char in a
    /// caller-supplied run id).
    fn run_dir(&self, run_id: &str) -> PathBuf {
        self.base
            .join(format!("{:016x}", xxh64(run_id.as_bytes(), 0)))
    }

    /// Cache-entry path. Filename = `xxh64(step_key)_input_hash.json`; a
    /// different `input_hash` (⇐ any upstream-input change) is a different file,
    /// so the miss is structural (AC3).
    fn entry_path(&self, run_id: &str, step_key: &str, input_hash: u64) -> PathBuf {
        self.run_dir(run_id).join(format!(
            "{:016x}_{:016x}.json",
            xxh64(step_key.as_bytes(), 0),
            input_hash
        ))
    }

    /// Reads a cached result; a missing file (never-run OR different
    /// `input_hash`) = `Ok(None)`.
    pub async fn get(
        &self,
        run_id: &str,
        step_key: &str,
        input_hash: u64,
    ) -> Result<Option<StepResult>, EngineError> {
        let path = self.entry_path(run_id, step_key, input_hash);
        match tokio::fs::read(&path).await {
            Ok(bytes) => {
                let result = serde_json::from_slice(&bytes).map_err(EngineError::CacheDecode)?;
                Ok(Some(result))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(EngineError::Cache { path, source }),
        }
    }

    /// Durably persists a successful result: write a unique temp file → fsync → atomic
    /// rename → fsync the dir, so a reader never observes a half-written entry
    /// and a completed step survives a `kill -9` (AC4).
    pub async fn put(
        &self,
        run_id: &str,
        step_key: &str,
        input_hash: u64,
        result: &StepResult,
    ) -> Result<(), EngineError> {
        let dir = self.run_dir(run_id);
        let path = self.entry_path(run_id, step_key, input_hash);
        let bytes = serde_json::to_vec(result).map_err(EngineError::CacheDecode)?;
        // The write→fsync→rename→dir-fsync sequence is short blocking `std::fs`
        // (no tokio `io-util` dep); run it on a blocking thread so the async
        // runtime is never stalled, matching hylla-harness's durable-write style.
        let joined = path.clone();
        tokio::task::spawn_blocking(move || durable_write(&dir, &path, &bytes))
            .await
            .map_err(|e| EngineError::Cache {
                path: joined,
                source: std::io::Error::other(e),
            })?
    }
}

/// Crash-safe blocking write: create the dir, write a unique temp file, fsync it,
/// atomic-rename to `file`, then fsync the dir — so a reader never sees a
/// half-written entry and a completed step survives a `kill -9` (AC4).
fn durable_write(dir: &Path, path: &Path, bytes: &[u8]) -> Result<(), EngineError> {
    use std::io::Write;
    std::fs::create_dir_all(dir).map_err(|source| EngineError::Cache {
        path: dir.to_path_buf(),
        source,
    })?;
    // A temp name unique per write: two writers of one entry (two engines
    // driving the same run, a resume racing a re-drive) must never share a temp
    // file, or one renames it away and the other's rename fails. Last rename
    // wins; both carry the same content-addressed result.
    let tmp = path.with_extension(format!(
        "json.{}.{}.tmp",
        std::process::id(),
        next_tmp_seq()
    ));
    let cache_err = |p: &Path| {
        let p = p.to_path_buf();
        move |source| EngineError::Cache {
            path: p.clone(),
            source,
        }
    };
    let mut f = File::create(&tmp).map_err(cache_err(&tmp))?;
    f.write_all(bytes).map_err(cache_err(&tmp))?;
    f.sync_all().map_err(cache_err(&tmp))?;
    std::fs::rename(&tmp, path).map_err(cache_err(path))?;
    fsync_dir(dir)
}

/// Process-wide temp-file sequence; with the pid it makes each temp name unique.
fn next_tmp_seq() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    SEQ.fetch_add(1, Ordering::Relaxed)
}

/// fsync a directory's own metadata so the rename above is durable (POSIX: open
/// the dir as a file descriptor, `sync_all`). Short blocking syscall — negligible
/// from an async caller, no `spawn_blocking` ceremony warranted (mirrors
/// hylla-harness `rundir`).
fn fsync_dir(dir: &Path) -> Result<(), EngineError> {
    let f = File::open(dir).map_err(|source| EngineError::Cache {
        path: dir.to_path_buf(),
        source,
    })?;
    f.sync_all().map_err(|source| EngineError::Cache {
        path: dir.to_path_buf(),
        source,
    })
}

/// The workflow + artifact identity a real spawner CANNOT infer from a bare
/// branch+snapshot (G14-D): which workflow definition owns this run and which
/// pinned artifact the lagom policy scopes it to (for authority and audit
/// linkage). Atomic — an `artifact_id` is only meaningful UNDER
/// its owning workflow, so both travel as ONE unit rather than as separable
/// fields a spawner could receive half of. Every dispatch route — engine step,
/// standalone audit, fusion sub-agent — supplies one; none may INVENT an artifact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnAuthority {
    /// Owning workflow definition id.
    pub workflow_id: String,
    /// Pinned artifact id the run is lagom-scoped to (mandatory within a run).
    pub artifact_id: String,
}

/// The destination declared by a typed step, never inferred from the running app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedStepTarget {
    /// The project that owns the space.
    pub project: String,
    /// The declared space; `None` leaves the core to choose the project's default space.
    pub space: Option<String>,
    /// The declared start folder, if any.
    pub start_folder: Option<String>,
}

/// The resolved request one agent step hands the spawner. Carries the run's
/// PINNED `branch` + `snapshot` (lagom authority: the real impl mints a
/// policy pinning these as fixed tool args, so the agent structurally cannot read
/// or write another branch/snapshot), the [`SpawnAuthority`] (workflow + artifact
/// identity the spawner cannot infer, G14-D), plus the resolved upstream `inputs`.
///
/// Authority is REQUIRED BY TYPE: a request without one cannot be constructed, so
/// no spawner can receive an unauthorized request and none needs a runtime refusal
/// for it.
///
/// ```
/// use hylla_workflow::{AgentSpawnRequest, SpawnAuthority};
/// let _ = AgentSpawnRequest {
///     run_id: "r".into(),
///     step_key: "s".into(),
///     agent_type: "a".into(),
///     name: None,
///     target: None,
///     branch: "main".into(),
///     snapshot: 1,
///     authority: SpawnAuthority { workflow_id: "w".into(), artifact_id: "a".into() },
///     prompt: None,
///     inputs: serde_json::Value::Null,
///     for_each: None,
/// };
/// ```
///
/// ```compile_fail,E0308
/// use hylla_workflow::AgentSpawnRequest;
/// let _ = AgentSpawnRequest {
///     run_id: "r".into(),
///     step_key: "s".into(),
///     agent_type: "a".into(),
///     name: None,
///     target: None,
///     branch: "main".into(),
///     snapshot: 1,
///     authority: None,
///     prompt: None,
///     inputs: serde_json::Value::Null,
///     for_each: None,
/// };
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct AgentSpawnRequest {
    /// Owning run id.
    pub run_id: String,
    /// This step's `/`-joined instance path.
    pub step_key: String,
    /// Typed agent kind (`enrichment`/`concept_map`/a role) — always a
    /// DECLARED string, never a kind the engine names for itself.
    pub agent_type: String,
    /// Launch name declared by an `agent_of_type` step; route requests carry none.
    pub name: Option<String>,
    /// Present for typed starts; absent for routes.
    pub target: Option<TypedStepTarget>,
    /// Pinned branch — lagom policy bound.
    pub branch: String,
    /// Pinned snapshot — lagom policy bound.
    pub snapshot: i64,
    /// Workflow + artifact identity (G14-D) — mandatory, so a spawn with no
    /// workflow context has no way to reach a spawner.
    pub authority: SpawnAuthority,
    /// The prompt key the step DECLARED. `Some` on every request built from a
    /// definition step, and on every entry point whose caller names one; `None`
    /// for a spawn nothing declares, which a spawner rendering task text from
    /// the key must refuse rather than fill.
    pub prompt: Option<PromptKey>,
    /// Resolved upstream inputs (a JSON object; also the `input_hash` preimage).
    pub inputs: Value,
    /// The step's declared fan-out, if any. A spawner that cannot run one
    /// refuses it rather than running the step as one agent.
    pub for_each: Option<ForEach>,
}

/// A successful agent run's normalized result (the harness `RunOutcome` folded to
/// the one value the workflow reasons over).
#[derive(Debug, Clone, PartialEq)]
pub struct AgentOutcome {
    /// The step's output value.
    pub output: Value,
    /// The child audit run id the HARNESS minted (UUIDv7 per RunMeta) and
    /// promoted its transcript under. The workflow TRANSPORTS this
    /// id and does not substitute the workflow run id, which many steps share.
    /// `Some` ⇒ the engine emits one [`EventName::AgentPromotedToAudit`];
    /// `None` ⇒ no promotion.
    pub audit_run_id: Option<String>,
}

/// Agent-spawn failure — a run that could not reach a successful outcome (infra
/// error OR the agent reported failure). Typed (never string-matched); a real
/// impl maps hylla-harness `SpawnError`/non-`Success` `OutcomeStatus` here.
#[derive(Debug, Error)]
pub enum AgentSpawnError {
    /// The agent run reached a terminal non-success disposition (no promoted
    /// transcript — e.g. the run failed before audit promotion).
    #[error("agent run failed: {0}")]
    Failed(String),
    /// A terminal non-success run whose transcript WAS promoted to `audit.db`
    /// (the harness minted + returned the child audit run id). Distinct from
    /// [`Self::Failed`] — kept as a NEW variant (not a field on `Failed`) so the
    /// existing `Failed(String)` constructor in sibling fusion code stays
    /// untouched — and matched by the engine to emit exactly one
    /// [`EventName::AgentPromotedToAudit`] for the returned promotion.
    #[error("agent run failed (audit {audit_run_id}): {detail}")]
    FailedAudited {
        /// Terminal-failure detail.
        detail: String,
        /// The promoted child audit run id (harness-minted UUIDv7).
        audit_run_id: String,
    },
    /// The spawn itself failed (exec/io) before a terminal disposition.
    #[error("agent spawn error: {0}")]
    Spawn(String),
    /// The attempt's end is unknown: its process is not proven gone (its wait failed, or the
    /// bounded reap ran out). Never retried, because a second agent could run beside the first.
    #[error("agent end unknown, its process is not proven gone: {0}")]
    EndUnknown(String),
    /// This spawner cannot start an agent of a type, and refused before any process started.
    /// Never retried, because the same spawner refuses again, and never marked as an unknown
    /// end, because nothing runs.
    #[error("agent of a type not startable here: {0}")]
    KindNotStartable(String),
}

/// The promoted child audit run id carried by a spawn RETURN (success or a
/// terminal promoted failure), or `None` when nothing was promoted. Single source
/// the engine consults to emit exactly one [`EventName::AgentPromotedToAudit`] per
/// returned promotion (AC3) — a `Spawn` error (no run) never promotes, and neither does an
/// unknown end: its child may still run, so the port names no promotion as returned.
fn returned_audit_run_id(res: &Result<AgentOutcome, AgentSpawnError>) -> Option<&str> {
    match res {
        Ok(o) => o.audit_run_id.as_deref(),
        Err(AgentSpawnError::FailedAudited { audit_run_id, .. }) => Some(audit_run_id),
        Err(_) => None,
    }
}

/// The single agent-spawn seam. The engine models
/// an `agent`/`judge`/`fusion` leaf as ONE call here; the real impl resolves
/// it to a hylla-harness `RunDir` spawn under a lagom policy pinning
/// `req.branch` + `req.snapshot`. Returns an `impl Future + Send` (RPITIT with an
/// explicit `Send` bound) so the engine can drive spawns inside a `JoinSet` with
/// no `async-trait` dependency.
pub trait AgentSpawner: Send + Sync {
    /// Drive one agent step to an outcome, cancellable via `cancel` (tree-kill in
    /// the real impl).
    fn spawn(
        &self,
        req: AgentSpawnRequest,
        cancel: CancelToken,
    ) -> impl Future<Output = Result<AgentOutcome, AgentSpawnError>> + Send;

    /// Start one agent of the agent type `req.agent_type` names for one task, and drive it to
    /// an outcome, cancellable via `cancel`. `req.agent_type` is a type's NAME, never a route
    /// name, so an implementation must not answer it through [`Self::spawn`].
    ///
    /// The default refuses with [`AgentSpawnError::KindNotStartable`] before any process
    /// starts, so a spawner that knows no agent types never runs the step as something else.
    fn start_of_type(
        &self,
        req: AgentSpawnRequest,
        _cancel: CancelToken,
    ) -> impl Future<Output = Result<AgentOutcome, AgentSpawnError>> + Send {
        std::future::ready(Err(AgentSpawnError::KindNotStartable(format!(
            "this spawner starts no agent of a type (step {:?}, type {:?})",
            req.step_key, req.agent_type
        ))))
    }
}

/// The admission PROOF a [`RunSpec`] is minted from — the run's identity and its
/// whole corpus scope, read off the proof rather than re-supplied.
///
/// Exists because `hylla-runtime` depends on THIS crate, so the seal cannot be
/// spelled as `Engine::new` taking `AdmittedRun` (dependency cycle). Inverting it
/// into a trait lets the unforgeable proof stay in `hylla-runtime` while the
/// constructor that consumes it stays here.
///
/// COVERAGE LIMIT, stated because a docstring claiming more would stop the search
/// for the hole: this trait is `pub` and NOT sealed — a private supertrait would
/// lock out `hylla-runtime` too, which is the one crate that must implement it.
/// So an outside crate CAN implement it. What that buys is not nothing and is not
/// everything: driving a run becomes an explicit type-level assertion that
/// something was admitted, instead of a struct literal over a definition that
/// asserts nothing. The unforgeability lives on `hylla_runtime::run::AdmittedRun`,
/// whose fields are private and whose sole mint is `admit_run`.
pub trait RunAdmission {
    /// Stable run id — the admitted workflow run, never an agent run.
    fn run_id(&self) -> &str;
    /// The definition the capability was checked against.
    fn definition(&self) -> &WorkflowDefinition;
    /// Artifact the capability was granted over.
    fn artifact_id(&self) -> &str;
    /// Branch within that artifact.
    fn branch(&self) -> &str;
    /// Snapshot the grant is pinned to.
    fn snapshot(&self) -> i64;
}

/// One workflow run's frozen inputs. `definition` is taken BY VALUE and never
/// re-read — the def-snapshot pin (AC6).
///
/// EVERY FIELD IS PRIVATE AND [`RunSpec::admitted`] IS THE ONLY CONSTRUCTOR, so
/// from outside this crate a run cannot be DRIVEN from a definition alone — an
/// unadmitted run must be unexpressible, not merely refused by whichever entry
/// point happens to ask. Restoring a public field, or adding a proof-free
/// constructor, makes the two `compile_fail` locks below COMPILE and therefore
/// fail.
///
/// The types are nameable from outside, so those locks cannot pass merely because
/// a path is wrong:
///
/// ```
/// fn nameable<A: hylla_workflow::engine::RunAdmission>(
///     admission: &A,
///     _: &hylla_workflow::WorkflowDefinition,
/// ) -> hylla_workflow::RunSpec {
///     hylla_workflow::RunSpec::admitted(admission, 0)
/// }
/// ```
///
/// No struct literal: the fields are private.
///
/// ```compile_fail
/// fn forge(definition: hylla_workflow::WorkflowDefinition) -> hylla_workflow::RunSpec {
///     hylla_workflow::RunSpec {
///         run_id: "r".to_string(),
///         definition,
///         artifact_id: "a".to_string(),
///         branch: "main".to_string(),
///         snapshot: 1,
///         hook_seed: 0,
///         caused_by: None,
///     }
/// }
/// ```
///
/// No proof-free constructor: an admission is the only way in.
///
/// ```compile_fail
/// fn forge(definition: hylla_workflow::WorkflowDefinition) -> hylla_workflow::RunSpec {
///     hylla_workflow::RunSpec::new(
///         "r".to_string(),
///         definition,
///         "a".to_string(),
///         "main".to_string(),
///         1,
///         0,
///     )
/// }
/// ```
///
/// COVERAGE LIMIT: this binds callers OUTSIDE this crate only — in-crate code can
/// still name the private fields — and it constrains EXPRESSIBILITY, not whether
/// the admission decision itself was correct, which the admission suite owns.
#[derive(Debug, Clone)]
pub struct RunSpec {
    /// Stable run id (cache namespace + event `run_id`).
    run_id: String,
    /// The frozen definition to execute (its `id` is the run's `workflow_id`).
    definition: WorkflowDefinition,
    /// Pinned artifact id every spawn is lagom-scoped to (G14-D). MANDATORY — a
    /// workflow run always pins ONE artifact; the engine folds it (with the
    /// definition id) into each spawn's [`SpawnAuthority`], never inventing one.
    artifact_id: String,
    /// Pinned branch handed to every agent spawn.
    branch: String,
    /// Pinned snapshot handed to every agent spawn.
    snapshot: i64,
    /// Explicit replay seed pinning EVERY conditional predicate's deterministic
    /// clock/rng for this run (W9-D AC5). Explicit (not derived) so a run can be
    /// byte-replayed by reusing the seed, and a fresh seed forces a conditional
    /// cache miss (AC6/AC7). Threaded into each [`HookRuntime`]; leaf steps ignore
    /// it (no hook).
    hook_seed: u64,
    /// The logged event this run was driven by, e.g. the answer that resumed a
    /// suspended run. Recorded on `run_started` and on every step the run
    /// activates before any of its own completions takes over as the cause.
    caused_by: Option<EventId>,
}

impl RunSpec {
    /// Records `cause` as the logged event this run is driven by — the answer
    /// or resume event a resumed run exists because of. Scope stays exactly as
    /// admitted; a cause adds provenance, never authority.
    pub fn resumed_by(mut self, cause: EventId) -> Self {
        self.caused_by = Some(cause);
        self
    }

    /// Mint the frozen run inputs from an admission proof.
    ///
    /// Every scope field is CARRIED THROUGH VERBATIM, never defaulted or
    /// substituted: a placeholder here would lagom-pin every spawn to a scope no
    /// capability was minted for, and would also hide an empty declaration from the
    /// engine door that exists to fail loud on it. `hook_seed` is the one field
    /// admission has nothing to say about, so it is the only argument.
    pub fn admitted<A: RunAdmission + ?Sized>(admission: &A, hook_seed: u64) -> Self {
        Self {
            run_id: admission.run_id().to_string(),
            definition: admission.definition().clone(),
            artifact_id: admission.artifact_id().to_string(),
            branch: admission.branch().to_string(),
            snapshot: admission.snapshot(),
            hook_seed,
            caused_by: None,
        }
    }
}

/// Whether one drive logged its run's `run_started`. A caller accounting for a drive that returned
/// an error needs this, because only a drive that started the run ended it: every error before
/// `run_started` leaves the run as the drive found it.
///
/// It is the DRIVE's own account, never read back from the log, so another drive of the same run
/// and the order event ids sort in cannot change it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStart {
    /// Refused before `run_started` was logged.
    NotStarted,
    /// This drive logged `run_started` as this event.
    Started(EventId),
    /// Logging `run_started` failed, so whether the log holds it is not known.
    Unknown,
}

/// One drive's result together with whether it started its run.
#[derive(Debug)]
pub struct Driven {
    /// Whether this drive logged `run_started`.
    pub start: RunStart,
    /// What [`Engine::run`] or [`Engine::resume`] returns.
    pub result: Result<RunReport, EngineError>,
}

/// Terminal disposition of a workflow run (mirrors the harness
/// success/failure/cancel split — infra errors are `Err(EngineError)`, run
/// dispositions are `Ok(RunReport)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    /// Every step completed.
    Completed,
    /// A step failed (retries exhausted) — steps completed before it stay cached.
    Failed,
    /// The run was cancelled cooperatively before completion.
    Cancelled,
    /// The run is waiting at a declared human gate. NOT terminal: its
    /// continuation state is durable, and [`Engine::resume`] (an answer) or a
    /// re-drive past the declared timeout (the expiry action) continues it.
    Suspended,
}

/// Where a suspended run is waiting: the gate a [`Engine::resume`] answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SuspendedGate {
    /// The gated step's `/`-joined instance path — the `gate` argument to
    /// [`Engine::resume`].
    pub step_key: String,
    /// Declared recipient.
    pub recipient: String,
    /// Absolute Unix-ms deadline; past it, a re-drive takes the declared
    /// expiry action and an answer is refused.
    pub deadline_ms: i64,
    /// The `human_gate_waiting` event that opened the gate.
    pub waiting_event: EventId,
}

impl SuspendedGate {
    fn from_row(row: &GateRow) -> Self {
        Self {
            step_key: row.open.step_key.clone(),
            recipient: row.open.recipient.clone(),
            deadline_ms: row.open.deadline_ms,
            waiting_event: EventId(row.open.waiting_event.clone()),
        }
    }
}

/// The outcome of [`Engine::run`]: disposition + the root graph's aggregate
/// output + the pinned `content_hash` (hex) proving which def snapshot ran.
#[derive(Debug, Clone)]
pub struct RunReport {
    /// Run id.
    pub run_id: String,
    /// Terminal disposition.
    pub status: RunStatus,
    /// Root-scope outputs (`{node_id: output}`), when the run completed.
    pub output: Value,
    /// Pinned definition `content_hash` (16-hex) — the run's frozen identity.
    pub content_hash: String,
    /// Failure detail when `status == Failed` (never the sole discriminant).
    pub error: Option<String>,
    /// The gate the run waits at; `Some` exactly when `status == Suspended`.
    pub suspended: Option<SuspendedGate>,
}

/// Engine (infra) failures — distinct from a run DISPOSITION ([`RunReport`]).
/// Typed variants, branched never string-matched.
#[derive(Debug, Error)]
pub enum EngineError {
    /// The definition failed static validation before the run started.
    #[error("workflow definition is invalid: {0:?}")]
    Invalid(Vec<ValidationError>),
    /// A cache file operation failed.
    #[error("step cache io at {path}: {source}")]
    Cache {
        /// The path that failed.
        path: PathBuf,
        /// The underlying io error.
        #[source]
        source: std::io::Error,
    },
    /// A cached entry failed to (de)serialize.
    #[error("step cache (de)serialization failed: {0}")]
    CacheDecode(#[source] serde_json::Error),
    /// Emitting a workflow event failed.
    #[error("event emit failed: {0}")]
    Event(#[from] EventError),
    /// A selector referenced a step whose output is not available at run time
    /// (must be backed by a dependency edge).
    #[error("selector {selector:?} at step {step_key:?} did not resolve to a completed step")]
    SelectorUnresolved {
        /// The step whose input failed to resolve.
        step_key: String,
        /// The offending selector's target step id.
        selector: String,
    },
    /// A run field the `ArtifactRef` mandatory-non-empty invariant forbids to be
    /// empty (`artifact_id`/`branch`) was empty at the engine door (W9-C rider) —
    /// fail-loud BEFORE any step spawns, surfacing the mandatory-non-empty
    /// contract at the engine boundary, not only the downstream harness.
    #[error("run field {field} must be non-empty (ArtifactRef mandatory-non-empty)")]
    EmptyRunField {
        /// The offending field name (`artifact_id` or `branch`).
        field: &'static str,
    },
    /// A `conditional` arm's inline-JS predicate hook failed —
    /// construction/script/schema(non-boolean)/resource-cap trip (W9-D AC4).
    /// Carries the step key + 0-based arm index so the operator sees WHICH
    /// predicate broke; fail-loud — a broken predicate NEVER silently falls
    /// through to the default arm.
    #[error("conditional {step_key:?} arm {arm_index} predicate failed: {source}")]
    ConditionalHook {
        /// The conditional node's step key.
        step_key: String,
        /// The 0-based index of the arm whose predicate tripped.
        arm_index: usize,
        /// The underlying typed hook failure.
        #[source]
        source: HookError,
    },
    /// The definition's hook-kind declaration was refused, or a hook site named
    /// a kind no declaration carries. Refused at the run door with zero steps run.
    #[error("hook kind declaration refused: {0}")]
    HookKinds(#[from] HookKindError),
    /// A conditional arm named a declared kind admitting a shape other than
    /// boolean. The arm branches on `true`/`false`, so any other shape would be
    /// read as "no match" — refused loudly instead, naming the arm's kind.
    #[error(
        "conditional {node_id:?} arm {arm_index} names hook kind {kind:?}, which admits \
         {expected}; an arm branches on boolean only"
    )]
    ArmHookKindNotBoolean {
        /// The conditional node's declared id.
        node_id: String,
        /// The 0-based index of the offending arm.
        arm_index: usize,
        /// The kind the arm named.
        kind: String,
        /// The shapes that kind's declaration admits.
        expected: String,
    },
    /// A conditional arm named a hook kind but declares no predicate for it to
    /// run. Nothing would ever evaluate under that kind, so the declaration
    /// says something the run would silently not do.
    #[error(
        "conditional {node_id:?} arm {arm_index} names hook kind {kind:?} but has no \
         predicate for it to run"
    )]
    ArmHookKindWithoutPredicate {
        /// The conditional node's declared id.
        node_id: String,
        /// The 0-based index of the offending arm.
        arm_index: usize,
        /// The kind the arm named.
        kind: String,
    },
    /// A spawned step task panicked.
    #[error("step task panicked: {0}")]
    Task(String),
    /// Reading or writing a gate's durable continuation state failed.
    #[error("gate continuation store failed: {0}")]
    GateStore(#[source] SettingsError),
    /// Reading the run's event log before a drive failed. The drive is refused: a log that
    /// cannot be read cannot show that no agent of the run may still be running.
    #[error("reading the workflow event log failed: {0}")]
    EventLog(#[source] SettingsError),
    /// The run has a step whose agent's end is unknown: that agent may still run, so the run
    /// is not driven again, neither fresh nor by a resume.
    #[error(
        "run {run_id:?} has a step whose agent's end is unknown (step {step_key:?}, event \
         {event}), so the run is not driven again"
    )]
    EndUnknown {
        /// The refused run.
        run_id: String,
        /// The step whose agent's end is unknown.
        step_key: Option<String>,
        /// The `step_failed` event that recorded it.
        event: String,
    },
    /// [`Engine::resume`] named a gate that is not waiting — never opened, or
    /// already answered or expired. Refused, never re-armed.
    #[error("run {run_id:?} has no waiting gate at step {step_key:?} (gate is {state})")]
    GateNotWaiting {
        /// The run the answer was for.
        run_id: String,
        /// The step key the answer named.
        step_key: String,
        /// `absent`, `answered`, `expired`, or `settled concurrently`.
        state: &'static str,
    },
    /// [`Engine::resume`] arrived after the gate's declared timeout. The
    /// declared expiry action owns the run from the deadline on, so a late
    /// answer is refused rather than racing it.
    #[error("gate at step {step_key:?} of run {run_id:?} expired at {deadline_ms} ms")]
    GateExpired {
        /// The run.
        run_id: String,
        /// The gated step.
        step_key: String,
        /// The deadline that passed.
        deadline_ms: i64,
    },
    /// [`Engine::resume`] was driven under a definition other than the one the
    /// gate was opened by.
    #[error(
        "gate at step {step_key:?} of run {run_id:?} was opened by workflow {recorded:?}, \
         resumed under {driven:?}"
    )]
    GateWorkflowMismatch {
        /// The run.
        run_id: String,
        /// The gated step.
        step_key: String,
        /// Workflow id recorded when the gate opened.
        recorded: String,
        /// Workflow id of the resuming spec.
        driven: String,
    },
    /// A graph scope finished scheduling with nodes that NEVER became ready
    /// (in-degree never reached 0). The residue is unexecutable under
    /// readiness-by-in-degree — e.g. a back-edge cycle the validator permits
    /// only INSIDE a loop body (the loop "supplies the iteration") but the
    /// engine gives no back-edge iteration semantics. Fail-loud
    /// instead of silently returning a partial scope as success.
    #[error("scope {scope_key:?} left unexecutable residue: {unexecuted:?} never became ready")]
    UnexecutableResidue {
        /// The `/`-joined scope key whose nodes stalled.
        scope_key: String,
        /// Node ids that never reached in-degree 0 (declaration-sorted).
        unexecuted: Vec<String>,
    },
    /// A subscription names an event the declared vocabulary does not hold.
    /// Refused BEFORE `run_started`, so an undeclared name activates nothing and
    /// leaves no half-run behind. Own variant so a definition editor can pin the
    /// refusal to the subscription that wrote the name.
    #[error(
        "subscription {subscription:?} names event {event:?}, which is not declared in the \
         workflow event vocabulary"
    )]
    UndeclaredSubscriptionEvent {
        /// The offending subscription's id.
        subscription: String,
        /// The undeclared name it wrote.
        event: String,
    },
    /// The pinned definition violated a post-validation invariant at run time
    /// (e.g. a `loop` with no `max_iterations`, which [`validate`] guarantees is
    /// `Some(>=1)`). Own variant — NOT [`Self::Task`] (a panicked step task) —
    /// so callers branch on the type, never the message.
    #[error("corrupt definition at {step_key:?}: {detail}")]
    CorruptDefinition {
        /// The offending node's step key.
        step_key: String,
        /// What invariant broke.
        detail: String,
    },
    /// A workflow admission carrying no [`SpawnLineage`]. WHY its own variant
    /// rather than a defaulted depth: an unlineaged run treated as a NEW top-level
    /// run at depth 0 IS the containment hole, because a Hylla-spawned agent that
    /// shells `hylla workflow run` gets a fresh process and its restarted chain
    /// then looks exactly like a genuine root. Reports ABSENT lineage; carries no
    /// depth and expresses no bound.
    ///
    /// [`SpawnLineage`]: crate::lineage::SpawnLineage
    #[error(
        "workflow run {run_id:?} (definition {definition_id:?}) reached admission with no spawn \
         lineage: containment cannot be established and admitting it would silently reset depth \
         to 0 — recover the bound lineage from durable state or refuse the run"
    )]
    MissingSpawnLineage {
        /// The `RunSpec.run_id` that arrived unlineaged.
        run_id: String,
        /// The definition it tried to enter (the ancestry entry never appended).
        definition_id: String,
    },
}

/// A single step-failure disposition surfaced out of graph execution (mapped to
/// [`RunStatus::Failed`] at the run boundary — NOT an [`EngineError`]).
#[derive(Debug, Clone)]
struct StepFailure {
    step_key: String,
    attempts: u32,
    detail: String,
}

/// The logged event a node's activation or completion is attributed to.
type Cause = Option<EventId>;

/// The outcome of executing one graph/node: its value plus the event that
/// completed it (what a successor made ready by it records as its cause), a
/// step-level failure, or an infra error.
type NodeResult = Result<(Value, Cause), StepOrEngine>;

/// Union of the three ways a node/graph stops: a run-level step failure, an infra
/// error, or cooperative cancellation. A real error (`Step`/`Engine`) always
/// outranks `Cancelled` (fail-fast cancels the token, so sibling subtrees also
/// report `Cancelled` — the ORIGINAL failure must still surface).
///
/// `Suspended` ranks lowest: a run that also failed or was cancelled reports
/// that, while its already-durable gate row simply stays waiting.
#[derive(Debug)]
enum StepOrEngine {
    Step(StepFailure),
    Engine(EngineError),
    Cancelled,
    Suspended(SuspendedGate),
}

impl StepOrEngine {
    fn rank(&self) -> u8 {
        match self {
            StepOrEngine::Suspended(_) => 0,
            StepOrEngine::Cancelled => 1,
            StepOrEngine::Step(_) | StepOrEngine::Engine(_) => 2,
        }
    }
}

impl From<EngineError> for StepOrEngine {
    fn from(e: EngineError) -> Self {
        StepOrEngine::Engine(e)
    }
}

/// Record `e` as the graph's outcome, preferring a real error over `Cancelled`
/// over `Suspended`; the first of equal rank is kept (see [`StepOrEngine`]).
fn set_err(slot: &mut Option<StepOrEngine>, e: StepOrEngine) {
    let replace = match slot.as_ref() {
        None => true,
        Some(held) => e.rank() > held.rank(),
    };
    if replace {
        *slot = Some(e);
    }
}

/// Boxed, `Send` future — the recursion boundary for nested graph execution.
type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Immutable per-run shared state, cloned (as an `Arc`) into every step task.
struct RunCtx<S> {
    run_id: String,
    workflow_id: String,
    artifact_id: String,
    branch: String,
    snapshot: i64,
    hook_seed: u64,
    /// The run's hook-kind vocabulary: shipped seeds plus what the definition
    /// declared, resolved once at the run door.
    hook_kinds: Arc<HookKindRegistry>,
    spawner: Arc<S>,
    cache: StepCache,
    emitter: Arc<EventEmitter>,
    sem: Arc<Semaphore>,
    retry: RetryPolicy,
    cancel: CancelToken,
    clock: Clock,
}

impl<S> RunCtx<S> {
    /// Emit one workflow event with no recorded cause (run + workflow ids
    /// auto-filled).
    async fn emit(
        &self,
        name: EventName,
        step_key: Option<String>,
        payload: Value,
    ) -> Result<EventId, EngineError> {
        self.emit_caused(name, None, step_key, payload).await
    }

    /// Emit one workflow event recording `cause` — every activation the engine
    /// performs names the event that made it happen.
    async fn emit_caused(
        &self,
        name: EventName,
        cause: Cause,
        step_key: Option<String>,
        payload: Value,
    ) -> Result<EventId, EngineError> {
        let event = self
            .emitter
            .emit_caused(
                name,
                cause,
                Some(self.run_id.clone()),
                Some(self.workflow_id.clone()),
                step_key,
                payload,
            )
            .await?;
        Ok(event.id)
    }
}

/// The workflow engine executor. Cheap to hold; [`Engine::run`] drives one run.
pub struct Engine<S> {
    spawner: Arc<S>,
    cache: StepCache,
    emitter: Arc<EventEmitter>,
    max_concurrency: usize,
    retry: RetryPolicy,
    clock: Clock,
}

impl<S: AgentSpawner + 'static> Engine<S> {
    /// Build an engine. `max_concurrency` bounds concurrent agent spawns across
    /// the WHOLE nested run (must be ≥ 1 — `0` would deadlock every step, a
    /// programmer error, so it panics rather than silently coercing).
    pub fn new(
        spawner: S,
        cache: StepCache,
        emitter: Arc<EventEmitter>,
        max_concurrency: usize,
        retry: RetryPolicy,
    ) -> Self {
        assert!(max_concurrency >= 1, "max_concurrency must be >= 1");
        Self {
            spawner: Arc::new(spawner),
            cache,
            emitter,
            max_concurrency,
            retry,
            clock: Arc::new(now_unix_ms),
        }
    }

    /// The same engine reading gate time from `clock` instead of the wall clock.
    #[cfg(test)]
    fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    /// Execute one run to a terminal [`RunReport`].
    ///
    /// Validates the pinned def, emits `run_started` (stamping `content_hash`),
    /// executes the root graph by readiness with bounded concurrency, then emits
    /// EXACTLY ONE terminal run event — `workflow_completed`, `run_failed`, or
    /// `run_cancelled` — on EVERY exit path (a step failure AND an infra error
    /// both emit `run_failed`, the latter with `infra: true`, so a board/FE fold
    /// never leaves a phantom forever-in-flight run). `Err` is reserved for INFRA
    /// failures (cache io, event persist, invalid def); a failed/cancel run is a
    /// successful `Ok(RunReport)` with the matching [`RunStatus`].
    ///
    /// # Errors
    /// Infra failures as above; [`EngineError::EndUnknown`] when the run's log holds a step
    /// whose agent's end is unknown, and [`EngineError::EventLog`] when the log cannot be read
    /// to tell: both refuse the drive before `run_started`, so nothing is logged or spawned.
    pub async fn run(&self, spec: RunSpec, cancel: CancelToken) -> Result<RunReport, EngineError> {
        self.drive(spec, cancel).await.result
    }

    /// [`Self::run`], also reporting whether THIS drive logged the run's `run_started`.
    ///
    /// # Errors
    /// In [`Driven::result`], as [`Self::run`]; the [`EngineError::EndUnknown`] and
    /// [`EngineError::EventLog`] refusals report [`RunStart::NotStarted`].
    pub async fn drive(&self, spec: RunSpec, cancel: CancelToken) -> Driven {
        let mut start = RunStart::NotStarted;
        let result = self.drive_inner(spec, cancel, &mut start).await;
        Driven { start, result }
    }

    async fn drive_inner(
        &self,
        spec: RunSpec,
        cancel: CancelToken,
        start: &mut RunStart,
    ) -> Result<RunReport, EngineError> {
        validate(&spec.definition).map_err(EngineError::Invalid)?;
        // W9-C rider: the ArtifactRef mandatory-non-empty invariant must hold at
        // the ENGINE door, before any step spawns — a spawner minting a lagom
        // policy off an empty branch/artifact is a structural authority hole. Fail
        // loud here, not only at the harness boundary.
        if spec.artifact_id.is_empty() {
            return Err(EngineError::EmptyRunField {
                field: "artifact_id",
            });
        }
        if spec.branch.is_empty() {
            return Err(EngineError::EmptyRunField { field: "branch" });
        }
        // Resolve the definition's subscribers BEFORE `run_started`: an
        // undeclared event name refuses the run outright rather than leaving a
        // started run whose subscriber can never match.
        let subscriber = Subscriber::resolve(&spec.definition.subscriptions, &self.emitter).await?;
        // Same door, same reason: a hook site naming an undeclared kind refuses
        // the run outright rather than failing mid-run at the arm that names it.
        let hook_kinds = Arc::new(HookKindRegistry::with_shipped(&spec.definition.hook_kinds)?);
        check_arm_hook_kinds(&spec.definition.graph, &hook_kinds)?;
        // Last door: a run with an agent of unknown end may still have that agent running, so
        // nothing of this drive is logged and no step is spawned.
        refuse_unknown_end(self.emitter.settings(), &spec.run_id).await?;
        let content_hash = format!("{:016x}", spec.definition.content_hash());
        let resumed_by = spec.caused_by.clone();

        let ctx = Arc::new(RunCtx {
            run_id: spec.run_id.clone(),
            workflow_id: spec.definition.id.clone(),
            artifact_id: spec.artifact_id,
            branch: spec.branch,
            snapshot: spec.snapshot,
            hook_seed: spec.hook_seed,
            hook_kinds,
            spawner: self.spawner.clone(),
            cache: self.cache.clone(),
            emitter: self.emitter.clone(),
            sem: Arc::new(Semaphore::new(self.max_concurrency)),
            retry: self.retry.clone(),
            cancel,
            clock: self.clock.clone(),
        });

        // A failed append may or may not have stored the row, so until it returns the drive
        // cannot say whether it started the run.
        *start = RunStart::Unknown;
        let run_started = ctx
            .emit_caused(
                EventName::RunStarted,
                resumed_by.clone(),
                None,
                json!({ "content_hash": content_hash }),
            )
            .await?;
        *start = RunStart::Started(run_started.clone());

        // A resumed run's first activations exist because of the resume event
        // itself, so they name it directly; a fresh run's name its start.
        let root_cause = resumed_by.or(Some(run_started));
        // Execute the ROOT graph (an owned clone — the def is never re-read).
        let graph = spec.definition.graph.clone();
        let outcome = run_graph(
            ctx.clone(),
            graph,
            StepKey::new(),
            false,
            Arc::new(Vec::new()),
            root_cause,
            subscriber,
        )
        .await;

        match outcome {
            Ok((output, _)) => {
                ctx.emit(EventName::WorkflowCompleted, None, json!({}))
                    .await?;
                Ok(RunReport {
                    run_id: ctx.run_id.clone(),
                    status: RunStatus::Completed,
                    output,
                    content_hash,
                    error: None,
                    suspended: None,
                })
            }
            // Not terminal, so no terminal event: the gate's `human_gate_waiting`
            // is the run's last word until an answer or the deadline.
            Err(StepOrEngine::Suspended(gate)) => Ok(RunReport {
                run_id: ctx.run_id.clone(),
                status: RunStatus::Suspended,
                output: Value::Null,
                content_hash,
                error: None,
                suspended: Some(gate),
            }),
            Err(StepOrEngine::Step(fail)) => {
                ctx.emit(
                    EventName::RunFailed,
                    Some(fail.step_key.clone()),
                    json!({ "attempts": fail.attempts, "error": fail.detail }),
                )
                .await?;
                Ok(RunReport {
                    run_id: ctx.run_id.clone(),
                    status: RunStatus::Failed,
                    output: Value::Null,
                    content_hash,
                    error: Some(format!("step {} failed: {}", fail.step_key, fail.detail)),
                    suspended: None,
                })
            }
            Err(StepOrEngine::Cancelled) => {
                ctx.emit(EventName::RunCancelled, None, json!({})).await?;
                Ok(RunReport {
                    run_id: ctx.run_id.clone(),
                    status: RunStatus::Cancelled,
                    output: Value::Null,
                    content_hash,
                    error: None,
                    suspended: None,
                })
            }
            // A real infra error propagates (never masked by the fail-fast
            // cancel). Emit a TERMINAL `run_failed` FIRST so board/FE consumers
            // never see a phantom forever-in-flight run: after `run_started` an
            // engine error (unexecutable residue, conditional-hook trip, cache
            // io, corrupt def) is still a run-FAILURE disposition on the board.
            // `infra: true` distinguishes it from a step-level failure. The emit
            // is best-effort — the ORIGINAL infra error `e` MUST be the value
            // that propagates, so a secondary event-persist error cannot mask
            // the root cause (swallowed with this why-comment;
            // if the emit failed the durable log still holds `run_started` +
            // every prior `step_*`, and the caller gets the typed `e`).
            Err(StepOrEngine::Engine(e)) => {
                let _ = ctx
                    .emit(
                        EventName::RunFailed,
                        None,
                        json!({ "error": e.to_string(), "infra": true }),
                    )
                    .await;
                Err(e)
            }
        }
    }

    /// Answer the human gate a suspended run waits at, then continue the run.
    ///
    /// The answer is appended to the log as `human_gate_resumed` (caused by the
    /// gate's `human_gate_waiting`), the durable gate row is settled to it, and
    /// the run re-drives under [`RunSpec::resumed_by`] that event: every step
    /// that completed before the gate replays from the step cache with zero
    /// re-spawns, and the gated step's successors receive the answer as the
    /// gated step's `answer` field and record the answer event as their cause.
    ///
    /// Works across a restart: everything it needs is in `settings.db` and the
    /// step cache, none of it in the process that suspended the run.
    ///
    /// # Errors
    /// [`EngineError::Invalid`] for an invalid definition (checked before the
    /// answer is recorded); [`EngineError::GateNotWaiting`] when `gate` names no
    /// waiting gate of this run; [`EngineError::GateExpired`] past the declared
    /// deadline; [`EngineError::GateWorkflowMismatch`] under another definition;
    /// [`EngineError::EndUnknown`] when the run has a step whose agent's end is unknown and
    /// [`EngineError::EventLog`] when the log cannot be read to tell, both checked before the
    /// answer is recorded, so the gate stays waiting; otherwise as [`Self::run`].
    pub async fn resume(
        &self,
        spec: RunSpec,
        gate: &str,
        answer: Value,
        cancel: CancelToken,
    ) -> Result<RunReport, EngineError> {
        self.drive_resume(spec, gate, answer, cancel).await.result
    }

    /// [`Self::resume`], also reporting whether THIS drive logged the run's `run_started`. A
    /// resume refused at the gate — including one that lost the answer to a concurrent resume —
    /// reports [`RunStart::NotStarted`], whatever that other drive went on to log.
    ///
    /// # Errors
    /// In [`Driven::result`], as [`Self::resume`]. The [`EngineError::EndUnknown`] and
    /// [`EngineError::EventLog`] refusals come first, before the gate is read or answered, and
    /// report [`RunStart::NotStarted`].
    pub async fn drive_resume(
        &self,
        spec: RunSpec,
        gate: &str,
        answer: Value,
        cancel: CancelToken,
    ) -> Driven {
        // Before the answer: a refused resume must leave the waiting gate and its answer unspent.
        if let Err(refused) = refuse_unknown_end(self.emitter.settings(), &spec.run_id).await {
            return Driven {
                start: RunStart::NotStarted,
                result: Err(refused),
            };
        }
        match self.answer_gate(&spec, gate, answer).await {
            Ok(answered) => self.drive(spec.resumed_by(answered), cancel).await,
            Err(refused) => Driven {
                start: RunStart::NotStarted,
                result: Err(refused),
            },
        }
    }

    /// Record `answer` at the waiting gate and settle it, returning the answer event.
    async fn answer_gate(
        &self,
        spec: &RunSpec,
        gate: &str,
        answer: Value,
    ) -> Result<EventId, EngineError> {
        validate(&spec.definition).map_err(EngineError::Invalid)?;
        let db = self.emitter.settings();
        let not_waiting = |state| EngineError::GateNotWaiting {
            run_id: spec.run_id.clone(),
            step_key: gate.to_string(),
            state,
        };
        let row = db
            .gate_get(&spec.run_id, gate)
            .await
            .map_err(EngineError::GateStore)?
            .ok_or_else(|| not_waiting("absent"))?;
        if row.open.workflow_id != spec.definition.id {
            return Err(EngineError::GateWorkflowMismatch {
                run_id: spec.run_id.clone(),
                step_key: gate.to_string(),
                recorded: row.open.workflow_id,
                driven: spec.definition.id.clone(),
            });
        }
        match row.status {
            GateStatus::Waiting => {}
            GateStatus::Answered => return Err(not_waiting("answered")),
            GateStatus::Expired => return Err(not_waiting("expired")),
        }
        if (self.clock)() >= row.open.deadline_ms {
            return Err(EngineError::GateExpired {
                run_id: spec.run_id.clone(),
                step_key: gate.to_string(),
                deadline_ms: row.open.deadline_ms,
            });
        }
        let answered = self
            .emitter
            .emit_caused(
                EventName::HumanGateResumed,
                Some(EventId(row.open.waiting_event.clone())),
                Some(spec.run_id.clone()),
                Some(spec.definition.id.clone()),
                Some(gate.to_string()),
                json!({ "answer": answer }),
            )
            .await?;
        if !db
            .gate_settle(
                &spec.run_id,
                gate,
                GateStatus::Answered,
                Some(&answer),
                answered.id.as_str(),
            )
            .await
            .map_err(EngineError::GateStore)?
        {
            return Err(not_waiting("settled concurrently"));
        }
        Ok(answered.id)
    }
}

/// The `step_failed` payload key the leaf runner sets to `true` when an agent is not proven
/// gone. Written by the leaf runner and read by [`refuse_unknown_end`].
const END_UNKNOWN_KEY: &str = "end_unknown";

/// The `step_failed` payload key the leaf runner sets to `true` when an agent of a type ended
/// and its result could not be written. Read by [`logged_end`]: the step never runs again in
/// that run, and the run is not refused at the door.
const RESULT_LOST_KEY: &str = "result_lost";

/// Refuses a drive of `run_id` when its log holds a `step_failed` marked `end_unknown: true`:
/// that agent may still run, and another drive would start a second one beside it. A failed
/// read refuses too.
///
/// # Errors
/// [`EngineError::EndUnknown`] naming the first such step and event; [`EngineError::EventLog`]
/// when the log cannot be read.
pub async fn refuse_unknown_end(settings: &SettingsDb, run_id: &str) -> Result<(), EngineError> {
    let marked = settings
        .event_first_marked(run_id, EventName::StepFailed.wire(), END_UNKNOWN_KEY)
        .await
        .map_err(EngineError::EventLog)?;
    match marked {
        None => Ok(()),
        Some(found) => Err(EngineError::EndUnknown {
            run_id: run_id.to_string(),
            step_key: found.step_key,
            event: found.event_id,
        }),
    }
}

/// The payload key, and its value, that mark the `step_started` and `agent_spawned` of an agent
/// of a type. An `agent` step's payloads carry no such key, so their bytes stay as they were.
const KIND_KEY: &str = "kind";
const AGENT_OF_TYPE_KIND: &str = "agent_of_type";

/// The attempt index an agent of a type's `step_started`, `agent_spawned` and `step_completed`
/// name, and every `step_retrying` names. `step_failed` names the count of attempts made instead.
const ATTEMPT_KEY: &str = "attempt";

/// What `run_id`'s log says about the earlier attempts of an agent of a type at one step: read
/// on a cache miss, before either port is called.
enum LoggedEnd {
    /// No attempt is open and none lost its result: the step may start.
    Clear,
    /// The earliest attempt that started with no logged end, and the id of its `agent_spawned`.
    Open { attempt: u64, spawned: String },
    /// An attempt finished its task, after this many attempts, and the cache holds no result of
    /// it: it could not be saved, or the saved entry is gone.
    ResultLost { attempts: u64 },
}

/// What `run_id`'s log shows of the agent of a type at `step_key`, from one read of its events.
///
/// [`LoggedEnd::Open`] comes first. Attempt `a` opens at its `agent_spawned` marked
/// [`AGENT_OF_TYPE_KIND`], the last event before the port is called: a `step_started` alone (a
/// cancel before the permit or the port) opens nothing. Only a later event of the same step that
/// names attempt `a` ends it: a `step_completed` with attempt `a`, a `step_failed` with `a + 1`
/// attempts (a cancelled one too), or the `step_retrying` that queues attempt `a + 1`. An end of
/// another attempt never closes it. A cached `step_completed` closes every attempt open before
/// it: the replayed result proves the agent that wrote it ended.
///
/// With no attempt open, a `step_completed` of this step, or a `step_failed` marked
/// [`RESULT_LOST_KEY`], gives [`LoggedEnd::ResultLost`] with the attempts of the first such
/// row: that agent ran its task and the cache holds no result of it now (this is read on a cache
/// miss), so this run never starts the step again, and no later event clears that. A cancelled
/// `step_failed` and an unmarked final one only end their attempt, so a later drive of the same
/// run may start the step again.
///
/// The read is this step's events alone, in log order ([`SettingsDb::events_of_step`]): another
/// step's events never open or end an attempt here.
///
/// # Errors
/// [`EngineError::EventLog`] when the log cannot be read.
async fn logged_end(
    settings: &SettingsDb,
    run_id: &str,
    step_key: &str,
) -> Result<LoggedEnd, EngineError> {
    let rows = settings
        .events_of_step(run_id, step_key)
        .await
        .map_err(EngineError::EventLog)?;
    let mut open: BTreeMap<u64, String> = BTreeMap::new();
    let mut lost: Option<u64> = None;
    for row in rows {
        let number = |key: &str| row.payload.get(key).and_then(Value::as_u64);
        let name = row.name.as_str();
        let cached = row.payload.get("cached").and_then(Value::as_bool) == Some(true);
        if cached && name == EventName::StepCompleted.wire() {
            open.clear();
            // A replayed result was this step's work: at least one attempt finished it.
            lost.get_or_insert(1);
            continue;
        }
        if name == EventName::AgentSpawned.wire() {
            let marked = row.payload.get(KIND_KEY).and_then(Value::as_str);
            if let (Some(AGENT_OF_TYPE_KIND), Some(attempt)) = (marked, number(ATTEMPT_KEY)) {
                open.insert(attempt, row.id.clone());
            }
            continue;
        }
        let ended = if name == EventName::StepCompleted.wire() {
            let attempt = number(ATTEMPT_KEY);
            if let Some(attempt) = attempt {
                lost.get_or_insert(attempt.saturating_add(1));
            }
            attempt
        } else if name == EventName::StepFailed.wire() {
            let made = number("attempts");
            let marked = row.payload.get(RESULT_LOST_KEY).and_then(Value::as_bool);
            if marked == Some(true) && lost.is_none() {
                lost = Some(made.unwrap_or(0));
            }
            made.and_then(|made| made.checked_sub(1))
        } else if name == EventName::StepRetrying.wire() {
            number(ATTEMPT_KEY).and_then(|next| next.checked_sub(1))
        } else {
            None
        };
        if let Some(attempt) = ended {
            open.remove(&attempt);
        }
    }
    Ok(match (open.into_iter().next(), lost) {
        (Some((attempt, spawned)), _) => LoggedEnd::Open { attempt, spawned },
        (None, Some(attempts)) => LoggedEnd::ResultLost { attempts },
        (None, None) => LoggedEnd::Clear,
    })
}

/// The source of Unix milliseconds that gate deadlines are stated in and
/// checked against; the wall clock outside tests.
type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// Wall-clock Unix milliseconds — the clock gate deadlines are stated in.
fn now_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// A scope's completed-step outputs (`node_id → output`), shared for concurrent
/// sibling reads/writes. `std::sync::Mutex` (never held across `.await`).
type Outputs = Arc<Mutex<BTreeMap<String, Value>>>;

/// One definition-supplied subscription with its event names already resolved
/// against the declared vocabulary — so a name reaching the matcher is a name
/// that exists, and an undeclared one never got this far.
#[derive(Debug, Clone)]
struct ResolvedSub {
    id: String,
    on: HashSet<String>,
    activate: String,
}

/// The definition-supplied subscriber: the engine's WHOLE knowledge of what an
/// event means. It matches names and nothing else — no process concept, no
/// event→action table of its own.
#[derive(Debug, Default)]
struct Subscriber {
    subs: Vec<ResolvedSub>,
    /// `(subscription id, event id)` pairs already activated, so re-reading the
    /// log cannot fire one match twice.
    fired: HashSet<(String, String)>,
    /// Handlers already activated this drive. A handler is ONE step instance
    /// per run — one step key, one cache entry — so a second matching event
    /// cannot run it again; activating it twice would only race two spawns of
    /// the same step. The first match is its recorded cause; later matches stay
    /// in the durable log.
    activated: HashSet<String>,
}

impl Subscriber {
    /// Resolves every declared name, refusing an undeclared one by subscription.
    async fn resolve(
        subs: &[Subscription],
        emitter: &EventEmitter,
    ) -> Result<Subscriber, EngineError> {
        let mut resolved = Vec::with_capacity(subs.len());
        for sub in subs {
            let mut on = HashSet::new();
            for name in &sub.on {
                match emitter.resolve(name).await {
                    Ok(declared) => {
                        on.insert(declared.wire().to_string());
                    }
                    Err(EventError::UnknownName(name)) => {
                        return Err(EngineError::UndeclaredSubscriptionEvent {
                            subscription: sub.id.clone(),
                            event: name,
                        });
                    }
                    Err(e) => return Err(EngineError::Event(e)),
                }
            }
            resolved.push(ResolvedSub {
                id: sub.id.clone(),
                on,
                activate: sub.activate.clone(),
            });
        }
        Ok(Subscriber {
            subs: resolved,
            fired: HashSet::new(),
            activated: HashSet::new(),
        })
    }

    fn is_empty(&self) -> bool {
        self.subs.is_empty()
    }

    /// Every not-yet-fired match in `events`, as `(handler id, cause)`. The
    /// cause is the MATCHED event's id — never the log position — so an
    /// activation answers *which* event it exists because of.
    fn matches(&mut self, events: &[Event]) -> Vec<(String, Cause)> {
        let mut out = Vec::new();
        for event in events {
            for sub in &self.subs {
                if !sub.on.contains(event.name.wire()) {
                    continue;
                }
                if !self.fired.insert((sub.id.clone(), event.id.0.clone())) {
                    continue;
                }
                if !self.activated.insert(sub.activate.clone()) {
                    continue;
                }
                out.push((sub.activate.clone(), Some(event.id.clone())));
            }
        }
        out
    }
}

/// Reads the run's durable log past `cursor`, advancing it. Reads the LOG, not
/// the broadcast channel: the match set is then a function of what is durable,
/// so a restart replays the same matches.
async fn drain_run_log(
    emitter: &EventEmitter,
    run_id: &str,
    cursor: &mut Option<String>,
) -> Result<Vec<Event>, EngineError> {
    let listing = emitter
        .events_after(cursor.as_deref(), Some(run_id), None)
        .await?;
    if let Some(last) = listing.items.last() {
        *cursor = Some(last.id.0.clone());
    }
    Ok(listing.items)
}

/// Execute one graph scope by readiness. Ready nodes (in-degree 0) run
/// concurrently in a `JoinSet` bounded by the shared semaphore; completing a node
/// decrements its successors and enqueues newly-ready ones. On the first
/// step-failure or cancel, scheduling stops + the token is cancelled, but every
/// in-flight task is drained (join-all-only). Returns the scope's aggregate
/// output `{node_id: output}`.
///
/// Causes: a node ready at scope entry is activated by `cause`; a node made
/// ready later is activated by the completion that dropped its in-degree to 0;
/// a node a `subscriber` match activates is activated by the MATCHED EVENT.
/// The scope completes with the last node that completed.
///
/// `subscriber` is the definition's own, and only the ROOT scope carries one —
/// subscriptions name root-graph handlers, so a nested scope gets an empty one.
///
/// SCOPE LIMIT, stated rather than implied: the log is read at scope entry and
/// after each completion, so a match is seen only while the run still has work
/// in flight. An event logged after the last step completes activates nothing in
/// that run; re-driving the run sees it.
fn run_graph<S: AgentSpawner + 'static>(
    ctx: Arc<RunCtx<S>>,
    graph: Graph,
    base_key: StepKey,
    sequential: bool,
    ancestors: Arc<Vec<Outputs>>,
    cause: Cause,
    mut subscriber: Subscriber,
) -> BoxFut<'static, NodeResult> {
    Box::pin(async move {
        if ctx.cancel.is_cancelled() {
            return Err(StepOrEngine::Cancelled);
        }

        let scope: Outputs = Arc::new(Mutex::new(BTreeMap::new()));
        let scopes: Arc<Vec<Outputs>> = {
            let mut v = (*ancestors).clone();
            v.push(scope.clone());
            Arc::new(v)
        };

        // Dormant handlers run only when their gate expires or a subscription
        // matches, so they are held apart from the scheduled set (and from its
        // completeness check).
        let mut dormant = expiry_targets(&graph);
        dormant.extend(subscriber.subs.iter().map(|s| s.activate.clone()));
        let (handlers, nodes): (HashMap<String, Node>, HashMap<String, Node>) = graph
            .nodes
            .iter()
            .map(|n| (n.id().to_string(), n.clone()))
            .partition(|(id, _)| dormant.contains(id));
        let handlers = Arc::new(handlers);
        let edges = effective_edges(&graph, sequential);

        // In-degree + successor adjacency over the effective edges.
        let mut indeg: HashMap<String, usize> = nodes.keys().map(|k| (k.clone(), 0)).collect();
        let mut succ: HashMap<String, Vec<String>> = HashMap::new();
        for e in &edges {
            if let Some(d) = indeg.get_mut(&e.to) {
                *d += 1;
            }
            succ.entry(e.from.clone()).or_default().push(e.to.clone());
        }
        // Ready set in declaration order (deterministic scheduling), each with
        // the event that activated it.
        let mut ready: Vec<(String, Cause)> = graph
            .nodes
            .iter()
            .map(|n| n.id().to_string())
            .filter(|id| nodes.contains_key(id) && indeg.get(id).copied().unwrap_or(0) == 0)
            .map(|id| (id, cause.clone()))
            .collect();
        let mut completed_by = cause;

        let mut set: JoinSet<Result<(String, Value, Cause), StepOrEngine>> = JoinSet::new();
        let mut first_err: Option<StepOrEngine> = None;
        // The subscriber's read position in this run's durable log.
        let mut log_cursor: Option<String> = None;
        if !subscriber.is_empty() {
            let logged = drain_run_log(&ctx.emitter, &ctx.run_id, &mut log_cursor).await?;
            ready.extend(subscriber.matches(&logged));
        }

        loop {
            // Schedule every ready node unless we are already failing/cancelling.
            if first_err.is_none() && !ctx.cancel.is_cancelled() {
                for (id, activated_by) in ready.drain(..) {
                    let node = nodes
                        .get(&id)
                        .or_else(|| handlers.get(&id))
                        .expect("ready id is a node or a dormant handler")
                        .clone();
                    let ctx2 = ctx.clone();
                    let key = base_key.clone();
                    let scopes2 = scopes.clone();
                    let handlers2 = handlers.clone();
                    set.spawn(async move {
                        let (out, done) =
                            run_node(ctx2, node.clone(), key, scopes2, handlers2, activated_by)
                                .await?;
                        Ok((node.id().to_string(), out, done))
                    });
                }
            } else {
                ready.clear();
            }

            if set.is_empty() {
                break;
            }

            match set.join_next().await {
                Some(Ok(Ok((id, out, done)))) => {
                    scope.lock().expect("scope mutex").insert(id.clone(), out);
                    if let Some(children) = succ.get(&id) {
                        for c in children {
                            if let Some(d) = indeg.get_mut(c) {
                                *d = d.saturating_sub(1);
                                if *d == 0 {
                                    ready.push((c.clone(), done.clone()));
                                }
                            }
                        }
                    }
                    completed_by = done;
                }
                Some(Ok(Err(e))) => {
                    // Fail-fast: cancel so in-flight agent spawns tree-kill, but
                    // keep draining the set (join-all-only). A real error outranks
                    // any placeholder `Cancelled` from a sibling subtree. A
                    // suspension only stops scheduling: in-flight siblings finish
                    // and cache, so the resume does not pay for them twice.
                    let real = matches!(e, StepOrEngine::Step(_) | StepOrEngine::Engine(_));
                    set_err(&mut first_err, e);
                    if real {
                        ctx.cancel.cancel();
                    }
                }
                Some(Err(join_err)) => {
                    set_err(
                        &mut first_err,
                        StepOrEngine::Engine(EngineError::Task(join_err.to_string())),
                    );
                    ctx.cancel.cancel();
                }
                None => break,
            }

            // Re-read the log each time work completes: an event logged while
            // this scope was running can still activate its handler.
            if !subscriber.is_empty() && first_err.is_none() && !ctx.cancel.is_cancelled() {
                let logged = drain_run_log(&ctx.emitter, &ctx.run_id, &mut log_cursor).await?;
                ready.extend(subscriber.matches(&logged));
            }
        }

        if let Some(e) = first_err {
            return Err(e);
        }
        if ctx.cancel.is_cancelled() {
            return Err(StepOrEngine::Cancelled);
        }

        // Fail-loud on unexecutable residue: with no error/cancel, EVERY node in
        // a fully-drained scope must have completed. A leftover node (in-degree
        // never hit 0 — e.g. a validator-sanctioned intra-loop-body back-edge
        // cycle readiness cannot drive) would otherwise be silently skipped and
        // the scope returned as success (fail-loud; W5 readiness =
        // incoming edges satisfied is broken for that def class).
        // Compared by MEMBERSHIP, not count: an activated dormant handler also
        // lands in `map`, so a length check would read its presence as residue.
        let map = scope.lock().expect("scope mutex").clone();
        let mut unexecuted: Vec<String> = nodes
            .keys()
            .filter(|k| !map.contains_key(*k))
            .cloned()
            .collect();
        if !unexecuted.is_empty() {
            unexecuted.sort();
            return Err(StepOrEngine::Engine(EngineError::UnexecutableResidue {
                scope_key: base_key.render(),
                unexecuted,
            }));
        }
        Ok((
            Value::Object(map.into_iter().collect::<Map<_, _>>()),
            completed_by,
        ))
    })
}

/// Dispatch one node by kind: an `agent` leaf spawns an agent through its route, an
/// `agent_of_type` leaf starts an agent of its type through [`AgentSpawner::start_of_type`],
/// containers recurse.
/// `handlers` are the dormant expiry handlers of `node`'s own scope.
async fn run_node<S: AgentSpawner + 'static>(
    ctx: Arc<RunCtx<S>>,
    node: Node,
    base_key: StepKey,
    scopes: Arc<Vec<Outputs>>,
    handlers: Arc<HashMap<String, Node>>,
    cause: Cause,
) -> NodeResult {
    // Compute the def hash BEFORE destructuring (leaf cache-key half).
    let step_def_hash = node.step_def_hash();
    match node {
        Node::Agent {
            id,
            agent_type,
            prompt,
            inputs,
            gate,
            for_each,
        } => {
            let key = base_key.clone().push(StepSeg::Step(id));
            let leaf = Leaf {
                agent_type,
                prompt,
                inputs,
                supplied: None,
                step_def_hash,
                for_each: for_each.map(|f| *f),
                kind: LeafKind::Route,
            };
            let (output, done) =
                run_leaf(ctx.clone(), key.clone(), leaf, scopes.clone(), cause).await?;
            match gate {
                None => Ok((output, done)),
                Some(gate) => {
                    let site = GateSite {
                        key,
                        gate,
                        scope_key: base_key,
                        handlers,
                    };
                    settle_gate(ctx, site, scopes, output, done).await
                }
            }
        }
        // The cache key holds the step's definition and resolved inputs, not the agent type's
        // settings row, so a finished attempt replays for its run even after that row is edited.
        Node::AgentOfType {
            id,
            agent_type,
            name,
            project,
            space,
            start_folder,
            task,
            inputs,
        } => {
            let key = base_key.push(StepSeg::Step(id));
            let target = project.map(|project| TypedStepTarget {
                project,
                space,
                start_folder,
            });
            let leaf = Leaf {
                agent_type,
                prompt: task,
                inputs,
                supplied: None,
                step_def_hash,
                for_each: None,
                kind: LeafKind::OfType { name, target },
            };
            run_leaf(ctx, key, leaf, scopes, cause).await
        }
        Node::Parallel { id, body } => {
            let key = base_key.push(StepSeg::Step(id));
            run_graph(ctx, body, key, false, scopes, cause, Subscriber::default()).await
        }
        Node::Pipeline { id, body } => {
            let key = base_key.push(StepSeg::Step(id));
            run_graph(ctx, body, key, true, scopes, cause, Subscriber::default()).await
        }
        Node::Loop {
            id,
            body,
            max_iterations,
        } => {
            // `max_iterations` is validator-guaranteed `Some(>=1)`; a `None` here
            // is a corrupt-post-validate invariant break — fail loud (own typed
            // variant, not the panic channel), never silent.
            let max = max_iterations.ok_or_else(|| {
                StepOrEngine::Engine(EngineError::CorruptDefinition {
                    step_key: base_key.clone().push(StepSeg::Step(id.clone())).render(),
                    detail: "loop missing max_iterations post-validate".into(),
                })
            })?;
            // Each iteration is activated by the completion of the one before.
            let mut last = Value::Null;
            let mut iteration_cause = cause;
            for n in 0..max {
                let key = base_key.clone().push(StepSeg::LoopInstance(id.clone(), n));
                let (value, done) = run_graph(
                    ctx.clone(),
                    body.clone(),
                    key,
                    false,
                    scopes.clone(),
                    iteration_cause,
                    Subscriber::default(),
                )
                .await?;
                last = value;
                iteration_cause = done;
            }
            Ok((last, iteration_cause))
        }
        Node::Conditional { id, inputs, arms } => {
            let key = base_key.push(StepSeg::Step(id));
            let decl = ConditionalDecl {
                inputs,
                arms,
                step_def_hash,
            };
            run_conditional(ctx, key, decl, scopes, cause).await
        }
    }
}

/// Resolve every conditional arm's hook kind against the run's declared registry
/// before the run starts: an undeclared name, or one admitting a non-boolean
/// result the arm could not branch on, refuses the run with zero steps executed.
///
/// An arm branches on `true`/`false`, so this SITE pins the result shape: what a
/// declaration supplies here is the kind's NAME. A site with wider result
/// freedom carries its own door. An arm naming a kind but declaring no
/// predicate is refused too: nothing would ever run under that kind.
fn check_arm_hook_kinds(graph: &Graph, kinds: &HookKindRegistry) -> Result<(), EngineError> {
    for node in &graph.nodes {
        match node {
            Node::Conditional { id, arms, .. } => {
                for (arm_index, arm) in arms.iter().enumerate() {
                    if let (None, Some(kind)) = (&arm.predicate, &arm.hook_kind) {
                        return Err(EngineError::ArmHookKindWithoutPredicate {
                            node_id: id.clone(),
                            arm_index,
                            kind: kind.clone(),
                        });
                    }
                    if arm.predicate.is_some() {
                        let name = arm.hook_kind.as_deref().unwrap_or(SHIPPED_PREDICATE_KIND);
                        let kind = kinds.resolve(name)?;
                        if !kind.allows_only(JsonShape::Boolean) {
                            return Err(EngineError::ArmHookKindNotBoolean {
                                node_id: id.clone(),
                                arm_index,
                                kind: name.to_string(),
                                expected: kind.expected(),
                            });
                        }
                    }
                    check_arm_hook_kinds(&arm.body, kinds)?;
                }
            }
            Node::Parallel { body, .. } | Node::Pipeline { body, .. } | Node::Loop { body, .. } => {
                check_arm_hook_kinds(body, kinds)?;
            }
            Node::Agent { .. } | Node::AgentOfType { .. } => {}
        }
    }
    Ok(())
}

/// Evaluate a conditional's predicate arms in declaration order (W9-D AC3): the
/// FIRST arm whose inline-JS predicate returns `true` wins; a `None` (default)
/// arm matches unconditionally. Runs a FRESH sandboxed [`HookRuntime`] invoke per
/// predicate (hooks.rs isolation invariant), short-circuiting on the first match.
///
/// `Ok(Some(i))` = arm `i` selected; `Ok(None)` = no arm matched (only reachable
/// if the validator-guaranteed final default is absent — a corrupt def the caller
/// fails loud on); `Err((i, e))` = arm `i`'s predicate hook tripped (AC4). Pure +
/// sync (CPU-bound quickjs) so the caller drives it on `spawn_blocking`.
fn select_conditional_arm(
    rt: &HookRuntime,
    arms: &[Arm],
    input: &Value,
) -> Result<Option<usize>, (usize, HookError)> {
    for (i, arm) in arms.iter().enumerate() {
        match &arm.predicate {
            None => return Ok(Some(i)),
            Some(expr) => {
                let kind = arm.hook_kind.as_deref().unwrap_or(SHIPPED_PREDICATE_KIND);
                let verdict = rt.invoke(kind, expr, input).map_err(|e| (i, e))?;
                // The declared kind admits boolean ONLY (enforced at the run door),
                // and `invoke` schema-checked the result, so any non-boolean
                // surfaced as `Err` above; here it is `true`/`false`.
                if verdict == Value::Bool(true) {
                    return Ok(Some(i));
                }
            }
        }
    }
    Ok(None)
}

/// Pick a conditional's arm on a blocking thread, raced against `cancel`. The
/// blocking task is JOINED on both legs, so no quickjs thread outlives the step.
async fn select_arm_or_cancel(
    rt: HookRuntime,
    arms: Vec<Arm>,
    input: Value,
    cancel: &CancelToken,
) -> Result<Result<Option<usize>, (usize, HookError)>, StepOrEngine> {
    // The flag halts the predicate at its next interrupt tick, so the join below
    // returns at once instead of waiting out the hook deadline.
    let rt = rt.with_cancel(cancel.flag());
    let mut handle =
        tokio::task::spawn_blocking(move || select_conditional_arm(&rt, &arms, &input));
    tokio::select! {
        biased;
        _ = cancel.cancelled() => {
            // Reap the blocking task before leaving scope; its result is unused
            // because the run is aborting.
            let _ = handle.await;
            Err(StepOrEngine::Cancelled)
        }
        r = &mut handle => r.map_err(|e| StepOrEngine::Engine(EngineError::Task(e.to_string()))),
    }
}

/// Execute one `conditional` node: resolve its explicit `inputs` → cache-check
/// (folding the hook seed, AC6) → on miss, pick the arm by predicate under the
/// sandboxed hook runtime → run ONLY that arm's body → cache the completion.
///
/// Determinism + isolation (AC5): predicate evaluation runs on `spawn_blocking`
/// (quickjs is sync + CPU-bound, deadline-guarded), RACED against cancel but the
/// blocking task is JOINED before this scope exits — never a detached quickjs
/// thread outliving the run. [`HookRuntime`] is config-only (a fresh runtime is
/// built inside each `invoke`), seeded by the run's `hook_seed` so identical
/// (inputs, seed) → byte-identical branch selection across replays.
async fn run_conditional<S: AgentSpawner + 'static>(
    ctx: Arc<RunCtx<S>>,
    key: StepKey,
    decl: ConditionalDecl,
    scopes: Arc<Vec<Outputs>>,
    cause: Cause,
) -> NodeResult {
    let ConditionalDecl {
        inputs,
        arms,
        step_def_hash,
    } = decl;
    let key_str = key.render();
    let resolved = resolve_inputs(&inputs, &scopes, &key_str)?;
    let seed = ctx.hook_seed;
    let ih = conditional_input_hash(&resolved, step_def_hash, seed);

    // Cache hit → the selected arm's output is durable; skip predicate eval AND
    // arm re-execution entirely (AC6 conditional-completion cache). The seed is
    // folded into `ih`, so a re-seeded run misses (never reuses a stale branch).
    if let Some(cached) = ctx.cache.get(&ctx.run_id, &key_str, ih).await? {
        return replay_cached(&ctx, key_str, cached.output, cause).await;
    }

    if ctx.cancel.is_cancelled() {
        return Err(StepOrEngine::Cancelled);
    }

    // Logged before the predicate runs, so a watcher knows the check has begun.
    ctx.emit_caused(
        EventName::ConditionalEvaluating,
        cause.clone(),
        Some(key_str.clone()),
        json!({}),
    )
    .await?;

    let rt = HookRuntime::with_kinds(HookLimits::default(), seed, (*ctx.hook_kinds).clone());
    let selected = select_arm_or_cancel(rt, arms.clone(), resolved.clone(), &ctx.cancel).await?;

    let arm_index = match selected {
        Ok(Some(i)) => i,
        // Validator guarantees exactly one final default arm; its absence at run
        // time is a corrupt-post-validate invariant — own typed variant, never
        // silently returning an empty scope as success.
        Ok(None) => {
            return Err(StepOrEngine::Engine(EngineError::CorruptDefinition {
                step_key: key_str,
                detail: "conditional matched no arm and has no default post-validate".into(),
            }));
        }
        Err((arm_index, source)) => {
            return Err(StepOrEngine::Engine(EngineError::ConditionalHook {
                step_key: key_str,
                arm_index,
                source,
            }));
        }
    };

    // Observability: which arm the predicate gate selected (reuses the existing
    // `GatePassed` variant — no closed-set change). The selection is what
    // activates the arm, so the arm's first steps name it.
    let gate = ctx
        .emit_caused(
            EventName::GatePassed,
            cause,
            Some(key_str.clone()),
            json!({ "arm_index": arm_index }),
        )
        .await?;

    // Every step an unselected arm declares at its top level is logged as
    // skipped, caused by the selection — so a board shows it settled, not
    // pending forever. Steps nested inside a skipped container are never
    // instantiated and have no key to log.
    for (i, arm) in arms.iter().enumerate() {
        if i == arm_index {
            continue;
        }
        for node in &arm.body.nodes {
            let skipped = key.clone().push(StepSeg::Step(node.id().to_string()));
            ctx.emit_caused(
                EventName::StepSkipped,
                Some(gate.clone()),
                Some(skipped.render()),
                json!({ "arm_index": i, "selected_arm": arm_index }),
            )
            .await?;
        }
    }

    // ONLY the selected arm's body spawns (AC3). Its nested leaves cache
    // individually; the conditional's own completion is cached below, so a resume
    // skips predicate re-eval + arm re-entry.
    let body = arms
        .into_iter()
        .nth(arm_index)
        .expect("selected arm index in range")
        .body;
    let (output, done) = run_graph(
        ctx.clone(),
        body,
        key,
        false,
        scopes,
        Some(gate),
        Subscriber::default(),
    )
    .await?;

    let result = StepResult {
        output: output.clone(),
        hook_seed: Some(seed),
    };
    ctx.cache.put(&ctx.run_id, &key_str, ih, &result).await?;
    Ok((output, done))
}

/// A cache hit re-drives no work, so it originates no new cause: the replayed
/// `step_scheduled` names the event that reached this step, and that same
/// cause flows on to whatever the step makes ready. That is what lets a
/// resumed run's first real activation name the resume event itself.
async fn replay_cached<S>(
    ctx: &RunCtx<S>,
    key_str: String,
    output: Value,
    cause: Cause,
) -> NodeResult {
    ctx.emit_caused(
        EventName::StepScheduled,
        cause.clone(),
        Some(key_str.clone()),
        json!({ "cached": true }),
    )
    .await?;
    ctx.emit(
        EventName::StepCompleted,
        Some(key_str),
        json!({ "cached": true }),
    )
    .await?;
    Ok((output, cause))
}

/// One conditional step's declared payload, carried into [`run_conditional`]
/// as a unit.
struct ConditionalDecl {
    inputs: Inputs,
    arms: Vec<Arm>,
    step_def_hash: u64,
}

/// One agent step's declared payload, carried into [`run_leaf`] as a unit.
/// `supplied` replaces selector resolution for a step whose inputs the engine
/// hands it — a dormant expiry handler, which declares none.
struct Leaf {
    agent_type: String,
    prompt: PromptKey,
    inputs: Inputs,
    supplied: Option<Value>,
    step_def_hash: u64,
    for_each: Option<ForEach>,
    kind: LeafKind,
}

/// Which port call starts a leaf's agent.
enum LeafKind {
    /// An `agent` step: [`AgentSpawner::spawn`] answers its route.
    Route,
    /// An `agent_of_type` step: [`AgentSpawner::start_of_type`] starts an agent of its type.
    OfType {
        name: Option<String>,
        target: Option<TypedStepTarget>,
    },
}

/// A gated step that has completed, plus what settling its gate needs.
struct GateSite {
    key: StepKey,
    gate: Gate,
    scope_key: StepKey,
    handlers: Arc<HashMap<String, Node>>,
}

/// The value a gated step presents downstream: its own output and the answer
/// that released it, each addressable as a selector field.
fn gated_value(output: Value, answer: Value) -> Value {
    json!({ "output": output, "answer": answer })
}

/// A declared gate field the validator guarantees, read back at run time.
fn declared<T: Clone>(v: &Option<T>, key: &str, field: &str) -> Result<T, StepOrEngine> {
    v.clone().ok_or_else(|| {
        StepOrEngine::Engine(EngineError::CorruptDefinition {
            step_key: key.to_string(),
            detail: format!("gate missing {field} post-validate"),
        })
    })
}

/// Settle the gate of a step that has just completed (or replayed).
///
/// No gate row: open one — log `human_gate_waiting`, persist the continuation
/// row, and SUSPEND. Waiting and before the deadline: stay suspended. Waiting
/// past the deadline: log `human_gate_expired` and take the declared expiry
/// action. Answered: release the step with the recorded answer, attributed to
/// the answer event. Expired on an earlier drive: re-take the expiry action,
/// whose handler replays from the step cache.
async fn settle_gate<S: AgentSpawner + 'static>(
    ctx: Arc<RunCtx<S>>,
    site: GateSite,
    scopes: Arc<Vec<Outputs>>,
    output: Value,
    done: Cause,
) -> NodeResult {
    let key_str = site.key.render();
    let db = ctx.emitter.settings();
    let row = db
        .gate_get(&ctx.run_id, &key_str)
        .await
        .map_err(EngineError::GateStore)?;
    let Some(row) = row else {
        return open_gate(&ctx, &site.gate, key_str, done).await;
    };
    match row.status {
        GateStatus::Answered => Ok((
            gated_value(output, row.answer.unwrap_or(Value::Null)),
            row.settled_event.map(EventId),
        )),
        GateStatus::Expired => {
            let cause = row.settled_event.map(EventId);
            take_expiry(ctx, site, scopes, output, cause).await
        }
        GateStatus::Waiting if (ctx.clock)() < row.open.deadline_ms => {
            Err(StepOrEngine::Suspended(SuspendedGate::from_row(&row)))
        }
        GateStatus::Waiting => {
            let expired = ctx
                .emit_caused(
                    EventName::HumanGateExpired,
                    Some(EventId(row.open.waiting_event.clone())),
                    Some(key_str.clone()),
                    json!({
                        "recipient": row.open.recipient,
                        "deadline_ms": row.open.deadline_ms,
                        "on_expiry": row.open.on_expiry,
                    }),
                )
                .await?;
            let settled = db
                .gate_settle(
                    &ctx.run_id,
                    &key_str,
                    GateStatus::Expired,
                    None,
                    expired.as_str(),
                )
                .await
                .map_err(EngineError::GateStore)?;
            if settled {
                return take_expiry(ctx, site, scopes, output, Some(expired)).await;
            }
            // An answer landed between the read and the settle: it won.
            let raced = db
                .gate_get(&ctx.run_id, &key_str)
                .await
                .map_err(EngineError::GateStore)?;
            match raced {
                Some(r) if r.status == GateStatus::Answered => Ok((
                    gated_value(output, r.answer.unwrap_or(Value::Null)),
                    r.settled_event.map(EventId),
                )),
                _ => Err(StepOrEngine::Engine(EngineError::GateNotWaiting {
                    run_id: ctx.run_id.clone(),
                    step_key: key_str,
                    state: "settled concurrently",
                })),
            }
        }
    }
}

/// Open a gate: log the wait, then persist the continuation row the run
/// resumes from, then suspend. The row is written before the suspension is
/// reported, so a caller told "suspended" can always resume.
async fn open_gate<S>(ctx: &RunCtx<S>, gate: &Gate, key_str: String, done: Cause) -> NodeResult {
    let recipient = declared(&gate.recipient, &key_str, "recipient")?;
    let timeout_ms = declared(&gate.timeout_ms, &key_str, "timeout_ms")?;
    let on_expiry = declared(&gate.on_expiry, &key_str, "on_expiry")?;
    let timeout = i64::try_from(timeout_ms).map_err(|_| {
        StepOrEngine::Engine(EngineError::CorruptDefinition {
            step_key: key_str.clone(),
            detail: format!("gate timeout_ms {timeout_ms} exceeds the i64 millisecond range"),
        })
    })?;
    let on_expiry = serde_json::to_value(&on_expiry).expect("GateExpiry serializes infallibly");
    let waiting = ctx
        .emit_caused(
            EventName::HumanGateWaiting,
            done,
            Some(key_str.clone()),
            json!({
                "recipient": recipient,
                "timeout_ms": timeout_ms,
                "on_expiry": on_expiry,
            }),
        )
        .await?;
    let deadline_ms = (ctx.clock)().saturating_add(timeout);
    ctx.emitter
        .settings()
        .gate_open(&GateOpen {
            run_id: ctx.run_id.clone(),
            step_key: key_str.clone(),
            workflow_id: ctx.workflow_id.clone(),
            recipient: recipient.clone(),
            timeout_ms: timeout,
            deadline_ms,
            on_expiry,
            waiting_event: waiting.as_str().to_string(),
        })
        .await
        .map_err(EngineError::GateStore)?;
    Err(StepOrEngine::Suspended(SuspendedGate {
        step_key: key_str,
        recipient,
        deadline_ms,
        waiting_event: waiting,
    }))
}

/// Take a lapsed gate's declared expiry action, attributed to `cause` (the
/// `human_gate_expired` event). `fail` fails the run naming the gate; a step
/// target runs as the recipient's stand-in and its output becomes the answer.
async fn take_expiry<S: AgentSpawner + 'static>(
    ctx: Arc<RunCtx<S>>,
    site: GateSite,
    scopes: Arc<Vec<Outputs>>,
    output: Value,
    cause: Cause,
) -> NodeResult {
    let key_str = site.key.render();
    let recipient = declared(&site.gate.recipient, &key_str, "recipient")?;
    let timeout_ms = declared(&site.gate.timeout_ms, &key_str, "timeout_ms")?;
    let target = match declared(&site.gate.on_expiry, &key_str, "on_expiry")? {
        GateExpiry::Fail => {
            return Err(StepOrEngine::Step(StepFailure {
                step_key: key_str,
                attempts: 0,
                detail: format!(
                    "human gate expired: {recipient:?} did not answer within {timeout_ms} ms"
                ),
            }));
        }
        GateExpiry::Step(target) => target,
    };
    let Some(Node::Agent {
        id,
        agent_type,
        prompt,
        for_each,
        ..
    }) = site.handlers.get(&target).cloned()
    else {
        return Err(StepOrEngine::Engine(EngineError::CorruptDefinition {
            step_key: key_str,
            detail: format!("on_expiry step {target:?} is not a dormant agent step post-validate"),
        }));
    };
    let handler_def_hash = site.handlers[&target].step_def_hash();
    let leaf = Leaf {
        agent_type,
        prompt,
        inputs: Inputs::new(),
        supplied: Some(json!({
            "gate": key_str,
            "recipient": recipient,
            "timeout_ms": timeout_ms,
        })),
        step_def_hash: handler_def_hash,
        for_each: for_each.map(|f| *f),
        kind: LeafKind::Route,
    };
    let key = site.scope_key.push(StepSeg::Step(id));
    let (answer, handled) = run_leaf(ctx, key, leaf, scopes, cause).await?;
    Ok((gated_value(output, answer), handled))
}

/// Execute one leaf (agent/judge/fusion): resolve inputs → cache-check → (on
/// miss) retryable agent spawn → cache the success. Emits the step lifecycle
/// events (a cache HIT emits `step_scheduled` + `step_completed` with NO
/// `agent_spawned` — the zero-respawn signal for resume, AC2).
async fn run_leaf<S: AgentSpawner + 'static>(
    ctx: Arc<RunCtx<S>>,
    key: StepKey,
    leaf: Leaf,
    scopes: Arc<Vec<Outputs>>,
    cause: Cause,
) -> NodeResult {
    let Leaf {
        agent_type,
        prompt,
        inputs,
        supplied,
        step_def_hash,
        for_each,
        kind,
    } = leaf;
    let key_str = key.render();
    let resolved = match supplied {
        Some(v) => v,
        None => resolve_inputs(&inputs, &scopes, &key_str)?,
    };
    let ih = input_hash(&resolved, step_def_hash);

    // Cache hit → skip the spawn entirely.
    if let Some(cached) = ctx.cache.get(&ctx.run_id, &key_str, ih).await? {
        return replay_cached(&ctx, key_str, cached.output, cause).await;
    }

    ctx.emit_caused(
        EventName::StepScheduled,
        cause.clone(),
        Some(key_str.clone()),
        json!({}),
    )
    .await?;

    // An agent of a type whose start this run logged with no end may still run: its process is
    // not proven gone, so the step fails with the unknown-end mark and starts no second agent.
    // One whose end this run logged with its result lost already ran its task, so the step fails
    // with the result-lost mark and starts nothing. A cache hit returned above, so a result
    // written before the end was logged replays instead.
    if let LeafKind::OfType { target, .. } = &kind {
        let failure = match logged_end(ctx.emitter.settings(), &ctx.run_id, &key_str).await? {
            LoggedEnd::Clear if target.as_ref().is_none_or(|t| t.project.trim().is_empty()) => {
                let detail = "a typed agent start requires a nonblank project".to_string();
                let failed = json!({ "attempts": 0, "error": detail });
                Some((0, detail, failed))
            }
            LoggedEnd::Clear => None,
            LoggedEnd::Open { attempt, spawned } => {
                let attempts = u32::try_from(attempt.saturating_add(1)).unwrap_or(u32::MAX);
                let detail = format!(
                    "agent end unknown, its process is not proven gone: attempt {attempt} of this \
                     step started (event {spawned}) and its end was never logged"
                );
                let failed =
                    json!({ "attempts": attempts, "error": detail, END_UNKNOWN_KEY: true });
                Some((attempts, detail, failed))
            }
            LoggedEnd::ResultLost { attempts } => {
                let attempts = u32::try_from(attempts).unwrap_or(u32::MAX);
                let detail = "result lost: an earlier attempt of this run finished and its result \
                              could not be saved or is no longer saved, so the step is not run \
                              again"
                    .to_string();
                let failed =
                    json!({ "attempts": attempts, "error": detail, RESULT_LOST_KEY: true });
                Some((attempts, detail, failed))
            }
        };
        if let Some((attempts, detail, failed)) = failure {
            ctx.emit(EventName::StepFailed, Some(key_str.clone()), failed)
                .await?;
            return Err(StepOrEngine::Step(StepFailure {
                step_key: key_str,
                attempts,
                detail,
            }));
        }
    }

    // The first attempt is started by whatever reached this step; each retry
    // by the `step_retrying` that re-queued it.
    let mut start_cause = cause;
    let mut attempt: u32 = 0;
    loop {
        if ctx.cancel.is_cancelled() {
            return Err(StepOrEngine::Cancelled);
        }
        let started_payload = match kind {
            LeafKind::Route => json!({ ATTEMPT_KEY: attempt }),
            LeafKind::OfType { .. } => {
                json!({ ATTEMPT_KEY: attempt, KIND_KEY: AGENT_OF_TYPE_KIND })
            }
        };
        let started = ctx
            .emit_caused(
                EventName::StepStarted,
                start_cause.clone(),
                Some(key_str.clone()),
                started_payload,
            )
            .await?;

        // Bounded concurrency: hold a permit across the spawn. RACE the acquire
        // against cancel — a step queued on a full semaphore when cancel fires
        // must NOT wake, take the freed permit, and spawn its agent: the real
        // harness would launch a fresh isolated process + spend tokens + write
        // audit rows AFTER the user cancelled (every task
        // cancellable; run_graph's "stops scheduling new steps" contract).
        let _permit = tokio::select! {
            biased;
            _ = ctx.cancel.cancelled() => return Err(StepOrEngine::Cancelled),
            permit = ctx.sem.clone().acquire_owned() => {
                permit.expect("engine semaphore never closed")
            }
        };
        // Re-check AFTER acquiring: `biased` prefers cancel, but a cancel that
        // lands in the window between the permit resolving and here still must
        // abort before emitting `agent_spawned` / calling the spawner — never a
        // post-cancel spawn.
        if ctx.cancel.is_cancelled() {
            return Err(StepOrEngine::Cancelled);
        }
        // For an agent of a type this marks the attempt open: [`logged_end`] reads it.
        let spawned = match kind {
            LeafKind::Route => json!({ "agent_type": agent_type }),
            LeafKind::OfType { .. } => json!({
                "agent_type": agent_type,
                KIND_KEY: AGENT_OF_TYPE_KIND,
                ATTEMPT_KEY: attempt,
            }),
        };
        ctx.emit_caused(
            EventName::AgentSpawned,
            Some(started.clone()),
            Some(key_str.clone()),
            spawned,
        )
        .await?;

        let req = AgentSpawnRequest {
            run_id: ctx.run_id.clone(),
            step_key: key_str.clone(),
            agent_type: agent_type.clone(),
            name: match &kind {
                LeafKind::Route => None,
                LeafKind::OfType { name, .. } => name.clone(),
            },
            target: match &kind {
                LeafKind::Route => None,
                LeafKind::OfType { target, .. } => target.clone(),
            },
            branch: ctx.branch.clone(),
            snapshot: ctx.snapshot,
            // The SAME frozen authority for every spawn of this run (AC4): the
            // definition id + the run's pinned artifact.
            authority: SpawnAuthority {
                workflow_id: ctx.workflow_id.clone(),
                artifact_id: ctx.artifact_id.clone(),
            },
            prompt: Some(prompt.clone()),
            inputs: resolved.clone(),
            for_each: for_each.clone(),
        };
        let res = match kind {
            LeafKind::Route => ctx.spawner.spawn(req, ctx.cancel.clone()).await,
            LeafKind::OfType { .. } => ctx.spawner.start_of_type(req, ctx.cancel.clone()).await,
        };
        drop(_permit);

        // Transport the harness-returned promotion: exactly ONE
        // `agent_promoted_to_audit` per spawn RETURN that carries an audit run id
        // — success OR a terminal promoted failure. A cache hit returns earlier
        // (no spawn), so it can never reach here ⇒ NONE for cache hits (AC3).
        if let Some(audit_run_id) = returned_audit_run_id(&res) {
            let promoted = ctx
                .emit(
                    EventName::AgentPromotedToAudit,
                    Some(key_str.clone()),
                    json!({ "audit_run_id": audit_run_id }),
                )
                .await;
            if let Err(e) = promoted {
                let lost = res.is_ok();
                return Err(end_after_failed_write(&ctx, kind, &key_str, attempt, lost, e).await);
            }
        }

        match res {
            Ok(outcome) => {
                let result = StepResult {
                    output: outcome.output,
                    // Leaf steps run no hook — seed-independent identity.
                    hook_seed: None,
                };
                if let Err(e) = ctx.cache.put(&ctx.run_id, &key_str, ih, &result).await {
                    let ended = end_after_failed_write(&ctx, kind, &key_str, attempt, true, e);
                    return Err(ended.await);
                }
                let completed_payload = match kind {
                    LeafKind::Route => json!({}),
                    LeafKind::OfType { .. } => json!({ ATTEMPT_KEY: attempt }),
                };
                let completed = ctx
                    .emit(
                        EventName::StepCompleted,
                        Some(key_str.clone()),
                        completed_payload,
                    )
                    .await?;
                return Ok((result.output, Some(completed)));
            }
            // Terminal before the cancel check and before any retry. An unknown end: a retry
            // could start a second agent beside one that may still run, and a cancel does not
            // make the first one's end known, so this diagnosis outranks a plain cancellation.
            // A kind this spawner cannot start: the same spawner refuses again, and nothing
            // started, so the end is known and the step carries no unknown-end mark.
            Err(e @ (AgentSpawnError::EndUnknown(_) | AgentSpawnError::KindNotStartable(_))) => {
                let detail = e.to_string();
                let mut failed = json!({ "attempts": attempt + 1, "error": detail });
                if matches!(e, AgentSpawnError::EndUnknown(_)) {
                    failed[END_UNKNOWN_KEY] = json!(true);
                }
                ctx.emit(EventName::StepFailed, Some(key_str.clone()), failed)
                    .await?;
                return Err(StepOrEngine::Step(StepFailure {
                    step_key: key_str,
                    attempts: attempt + 1,
                    detail,
                }));
            }
            Err(e) => {
                // A cancel that raced the spawn surfaces as a spawn `Err`; that
                // is a CANCELLATION, not a retryable failure — never burn a
                // retry (or a full backoff sleep) on it.
                if ctx.cancel.is_cancelled() {
                    // The port returned, so the agent's end is known. An agent of a type needs
                    // that end logged: [`logged_end`] holds a marked `agent_spawned` with
                    // no end open, and a later drive fails the step as an unknown end.
                    if matches!(kind, LeafKind::OfType { .. }) {
                        let error = e.to_string();
                        let failed =
                            json!({ "attempts": attempt + 1, "error": error, "cancelled": true });
                        ctx.emit(EventName::StepFailed, Some(key_str.clone()), failed)
                            .await?;
                    }
                    return Err(StepOrEngine::Cancelled);
                }
                if attempt < ctx.retry.max_retries {
                    let ended = attempt;
                    attempt += 1;
                    let retrying = ctx
                        .emit_caused(
                            EventName::StepRetrying,
                            Some(started),
                            Some(key_str.clone()),
                            json!({ "attempt": attempt }),
                        )
                        .await;
                    let retrying = match retrying {
                        Ok(retrying) => retrying,
                        Err(e) => {
                            return Err(end_after_failed_write(
                                &ctx, kind, &key_str, ended, false, e,
                            )
                            .await);
                        }
                    };
                    start_cause = Some(retrying);
                    // Cancel-aware backoff: a cancel during the sleep aborts the
                    // retry at once rather than stalling up to `max_backoff_ms`
                    // (every task cancellable).
                    tokio::select! {
                        _ = tokio::time::sleep(ctx.retry.backoff(attempt)) => {}
                        _ = ctx.cancel.cancelled() => return Err(StepOrEngine::Cancelled),
                    }
                    continue;
                }
                ctx.emit(
                    EventName::StepFailed,
                    Some(key_str.clone()),
                    json!({ "attempts": attempt + 1, "error": e.to_string() }),
                )
                .await?;
                return Err(StepOrEngine::Step(StepFailure {
                    step_key: key_str,
                    attempts: attempt + 1,
                    detail: e.to_string(),
                }));
            }
        }
    }
}

/// The error a leaf returns when a record write failed after its port returned. The agent's end
/// is proven, so an agent of a type logs a `step_failed` for `attempt`. When the port returned
/// a result (`result_lost`), that row is marked [`RESULT_LOST_KEY`]: the agent did its task, so
/// the step is failed for good in this run and a later drive fails it again without calling
/// either port. When the port returned an error there is no result to lose, and the row is the
/// plain final failure of any failed agent. If that write fails too, the attempt stays open and a
/// later drive fails the step as an unknown end, which is safe.
async fn end_after_failed_write<S>(
    ctx: &RunCtx<S>,
    kind: LeafKind,
    key_str: &str,
    attempt: u32,
    result_lost: bool,
    err: EngineError,
) -> StepOrEngine {
    if matches!(kind, LeafKind::OfType { .. }) {
        let mut failed = json!({ "attempts": attempt + 1, "error": err.to_string() });
        if result_lost {
            failed[RESULT_LOST_KEY] = json!(true);
        }
        let _ = ctx
            .emit(EventName::StepFailed, Some(key_str.to_string()), failed)
            .await;
    }
    StepOrEngine::Engine(err)
}

/// Resolve a leaf's `inputs` selectors into a JSON object by looking up completed
/// step outputs innermost→outermost (lexical scope). A selector backed by no
/// completed step is fail-loud [`EngineError::SelectorUnresolved`] (it must be
/// backed by a dependency edge that ordered it after its source).
fn resolve_inputs(
    inputs: &Inputs,
    scopes: &[Outputs],
    step_key: &str,
) -> Result<Value, StepOrEngine> {
    let mut obj = Map::new();
    for (name, sel) in inputs {
        let val = lookup(sel, scopes).ok_or_else(|| {
            StepOrEngine::Engine(EngineError::SelectorUnresolved {
                step_key: step_key.to_string(),
                selector: sel.step.clone(),
            })
        })?;
        obj.insert(name.clone(), val);
    }
    Ok(Value::Object(obj))
}

/// Look up a selector's value in the scope chain (inner→outer); `field` narrows
/// to one output field (absent field → `null`, never a hard error — a partial
/// upstream is a data shape, not an engine fault).
fn lookup(sel: &Selector, scopes: &[Outputs]) -> Option<Value> {
    for scope in scopes.iter().rev() {
        let map = scope.lock().expect("scope mutex");
        if let Some(v) = map.get(&sel.step) {
            return Some(match &sel.field {
                Some(f) => v.get(f).cloned().unwrap_or(Value::Null),
                None => v.clone(),
            });
        }
    }
    None
}

/// The edges to run a graph by. A non-sequential scope (root / `parallel` body)
/// runs by its declared edges verbatim. A `pipeline` body is ALWAYS a total order
/// in declaration order (def.rs `Pipeline` = "Sequential sub-DAG"): synthesize the
/// consecutive-pair chain and UNION it with any declared edges (deduped). A
/// PARTIAL edge set on a pipeline (e.g. only `a->b` for `[a,b,c]`) therefore never
/// silently drops the chain and lets a later step race an earlier one — the
/// falsifier-proven defect (a `c` running concurrent with `a`). Dedup is
/// load-bearing: a duplicated edge would double-count an in-degree and schedule
/// the successor twice.
///
/// `pub(crate)` so [`mod@crate::validate`] can single-source the SAME edge set the
/// engine schedules by — a validator that consulted only DECLARED edges would
/// contradict the runtime (accept a pipeline the engine cycles on, or reject a
/// pipeline the engine runs race-free).
pub(crate) fn effective_edges(graph: &Graph, sequential: bool) -> Vec<crate::def::Edge> {
    if !sequential {
        return graph.edges.clone();
    }
    // A dormant expiry handler is never scheduled, so chaining through it
    // would stall every pipeline step declared after it.
    let dormant = expiry_targets(graph);
    let chain: Vec<&Node> = graph
        .nodes
        .iter()
        .filter(|n| !dormant.contains(n.id()))
        .collect();
    let mut edges: Vec<crate::def::Edge> = chain
        .windows(2)
        .map(|w| crate::def::Edge {
            from: w[0].id().to_string(),
            to: w[1].id().to_string(),
        })
        .collect();
    for e in &graph.edges {
        if !edges.iter().any(|x| x.from == e.from && x.to == e.to) {
            edges.push(e.clone());
        }
    }
    edges
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Board, Column};
    use crate::def::{DEFINITION_SCHEMA_VERSION, Edge};
    use crate::event::EventScope;
    use crate::hooks::HookKindDecl;
    use hylla_settings::SettingsDb;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// AC2: `MissingSpawnLineage` is constructible and its `Display` names the
    /// REAL cause (absent lineage + the depth-0 reset it would cause), carrying
    /// the offending run/definition — never a generic string.
    #[test]
    fn missing_spawn_lineage_display_names_the_real_cause() {
        let err = EngineError::MissingSpawnLineage {
            run_id: "run-77".into(),
            definition_id: "wf.child".into(),
        };
        let msg = err.to_string();
        for needle in [
            "run-77",
            "wf.child",
            "no spawn lineage",
            "containment",
            "depth to 0",
        ] {
            assert!(msg.contains(needle), "Display must name {needle:?}: {msg}");
        }
    }

    // ---- fake-harness AgentSpawner: a REAL subprocess echoing scripted NDJSON
    // (`sh -c` that sleeps then `printf`s a `{"output": …}` line), or a step the
    // test holds and releases, never a mock object. Counts spawns + tracks peak
    // concurrency + records every request. ----

    /// Scripted behavior for one spawn, chosen per request.
    #[derive(Clone)]
    enum Behavior {
        /// Emit `{"output": value}` after `sleep_ms`, succeed.
        Ok(Value, u64),
        /// Succeed IMMEDIATELY carrying a promoted child audit run id (harness
        /// transported it) — the AC3 promotion path, no subprocess needed (a
        /// real-data provider of the harness's returned id, not a behavioral mock).
        OkAudit(Value, String),
        /// A real subprocess that exits nonzero → spawn error.
        Fail,
        /// A terminal promoted failure carrying an audit run id (AC3 failure leg).
        FailAudit(String),
        /// Count in as started, then wait until the test releases the step through its
        /// [`Hold`] (then succeed with the value) or the run is cancelled (then fail, as a
        /// reaped agent does). The test, never the clock, decides when the step ends.
        Held(Value, Hold),
    }

    /// Bound on every wait of a test that drives held steps or reads live events: reached only
    /// when the behaviour under test is broken, so a broken run fails instead of hanging.
    const HOLD_WAIT: Duration = Duration::from_secs(20);

    /// The test's side of [`Behavior::Held`]: it sees how many held steps started and
    /// releases them.
    #[derive(Clone)]
    struct Hold {
        started: Arc<watch::Sender<usize>>,
        release: Arc<Semaphore>,
    }

    impl Hold {
        fn new() -> Self {
            Self {
                started: Arc::new(watch::channel(0).0),
                release: Arc::new(Semaphore::new(0)),
            }
        }

        /// Wait until `n` held steps have started.
        async fn started(&self, n: usize) {
            let mut seen = self.started.subscribe();
            let reached = tokio::time::timeout(HOLD_WAIT, seen.wait_for(|s| *s >= n)).await;
            let reached = reached.unwrap_or_else(|_| panic!("{n} held steps not started"));
            drop(reached.expect("the hold keeps its sender"));
        }

        /// Let `n` held steps go on.
        fn release(&self, n: usize) {
            self.release.add_permits(n);
        }
    }

    /// Wait until `n` live events named `name` have arrived on `live`.
    async fn await_events(
        live: &mut tokio::sync::broadcast::Receiver<Event>,
        name: EventName,
        n: usize,
    ) {
        let mut seen = 0;
        while seen < n {
            let event = tokio::time::timeout(HOLD_WAIT, live.recv())
                .await
                .unwrap_or_else(|_| panic!("{seen} of {n} {name:?} events arrived"))
                .expect("live event stream");
            if event.name == name {
                seen += 1;
            }
        }
    }

    struct FakeHarness {
        spawns: Arc<AtomicUsize>,
        live: Arc<AtomicUsize>,
        max_live: Arc<AtomicUsize>,
        received: Arc<Mutex<Vec<AgentSpawnRequest>>>,
        decide: Arc<dyn Fn(&AgentSpawnRequest) -> Behavior + Send + Sync>,
    }

    impl FakeHarness {
        fn new(decide: impl Fn(&AgentSpawnRequest) -> Behavior + Send + Sync + 'static) -> Self {
            Self {
                spawns: Arc::new(AtomicUsize::new(0)),
                live: Arc::new(AtomicUsize::new(0)),
                max_live: Arc::new(AtomicUsize::new(0)),
                received: Arc::new(Mutex::new(Vec::new())),
                decide: Arc::new(decide),
            }
        }
    }

    /// Run a real `sh -c` subprocess; `$1` carries the payload verbatim (no
    /// shell-escaping needed — it rides a distinct argv slot).
    async fn run_sh(script: &str, arg: &str) -> std::io::Result<std::process::Output> {
        let script = script.to_string();
        let arg = arg.to_string();
        tokio::task::spawn_blocking(move || {
            std::process::Command::new("sh")
                .arg("-c")
                .arg(&script)
                .arg("sh") // $0
                .arg(&arg) // $1
                .output()
        })
        .await
        .expect("spawn_blocking join")
    }

    impl AgentSpawner for FakeHarness {
        fn spawn(
            &self,
            req: AgentSpawnRequest,
            cancel: CancelToken,
        ) -> impl Future<Output = Result<AgentOutcome, AgentSpawnError>> + Send {
            let behavior = (self.decide)(&req);
            let spawns = self.spawns.clone();
            let live = self.live.clone();
            let max_live = self.max_live.clone();
            let received = self.received.clone();
            async move {
                received.lock().expect("received").push(req.clone());
                match behavior {
                    Behavior::OkAudit(output, audit_run_id) => {
                        spawns.fetch_add(1, Ordering::SeqCst);
                        Ok(AgentOutcome {
                            output,
                            audit_run_id: Some(audit_run_id),
                        })
                    }
                    Behavior::FailAudit(audit_run_id) => {
                        spawns.fetch_add(1, Ordering::SeqCst);
                        Err(AgentSpawnError::FailedAudited {
                            detail: "scripted terminal failure".into(),
                            audit_run_id,
                        })
                    }
                    Behavior::Fail => {
                        spawns.fetch_add(1, Ordering::SeqCst);
                        let out = run_sh("exit 3", "")
                            .await
                            .map_err(|e| AgentSpawnError::Spawn(e.to_string()))?;
                        Err(AgentSpawnError::Failed(format!(
                            "subprocess exit {:?}",
                            out.status.code()
                        )))
                    }
                    Behavior::Held(output, hold) => {
                        spawns.fetch_add(1, Ordering::SeqCst);
                        let n = live.fetch_add(1, Ordering::SeqCst) + 1;
                        max_live.fetch_max(n, Ordering::SeqCst);
                        hold.started.send_modify(|s| *s += 1);
                        let released = tokio::select! {
                            permit = hold.release.acquire() => {
                                permit.expect("the hold never closes").forget();
                                true
                            }
                            () = cancel.cancelled() => false,
                        };
                        live.fetch_sub(1, Ordering::SeqCst);
                        if !released {
                            return Err(AgentSpawnError::Failed("reaped on cancel".into()));
                        }
                        Ok(AgentOutcome {
                            output,
                            audit_run_id: None,
                        })
                    }
                    Behavior::Ok(output, sleep_ms) => {
                        spawns.fetch_add(1, Ordering::SeqCst);
                        let n = live.fetch_add(1, Ordering::SeqCst) + 1;
                        max_live.fetch_max(n, Ordering::SeqCst);
                        let ndjson = json!({ "output": output }).to_string();
                        let secs = sleep_ms as f64 / 1000.0;
                        let res =
                            run_sh(&format!("sleep {secs}; printf '%s\\n' \"$1\""), &ndjson).await;
                        live.fetch_sub(1, Ordering::SeqCst);
                        let out = res.map_err(|e| AgentSpawnError::Spawn(e.to_string()))?;
                        let text = String::from_utf8_lossy(&out.stdout);
                        let parsed: Value = text
                            .lines()
                            .find(|l| !l.trim().is_empty())
                            .and_then(|l| serde_json::from_str(l).ok())
                            .ok_or_else(|| AgentSpawnError::Spawn("no NDJSON line".into()))?;
                        Ok(AgentOutcome {
                            output: parsed.get("output").cloned().unwrap_or(Value::Null),
                            audit_run_id: None,
                        })
                    }
                }
            }
        }
    }

    // ---- helpers ----

    async fn emitter() -> Arc<EventEmitter> {
        let db = SettingsDb::open_in_memory().await.expect("settings db");
        Arc::new(EventEmitter::new(db, 4096))
    }

    fn agent(id: &str, ty: &str, inputs: Inputs) -> Node {
        Node::Agent {
            id: id.into(),
            agent_type: ty.into(),
            prompt: PromptKey::new("g", ty, "act"),
            inputs,
            gate: None,
            for_each: None,
        }
    }

    fn sel(step: &str, field: Option<&str>) -> Selector {
        Selector {
            step: step.into(),
            field: field.map(String::from),
        }
    }

    fn def(id: &str, graph: Graph) -> WorkflowDefinition {
        WorkflowDefinition {
            id: id.into(),
            name: "t".into(),
            schema_version: DEFINITION_SCHEMA_VERSION,
            graph,
            subscriptions: Vec::new(),
            hook_kinds: Vec::new(),
            board: None,
        }
    }

    fn spec(run_id: &str, definition: WorkflowDefinition) -> RunSpec {
        RunSpec {
            run_id: run_id.into(),
            definition,
            artifact_id: "github.com/acme/repo".into(),
            branch: "main".into(),
            snapshot: 7,
            hook_seed: 0x00C0_FFEE,
            caused_by: None,
        }
    }

    /// A proof standing in for `hylla_runtime::run::AdmittedRun`, so the door test
    /// can drive the real mint without this crate depending on the one above it.
    /// Carries whatever scope the test declares, INCLUDING an empty one — that is
    /// the case the door exists to refuse.
    struct StubAdmission {
        run_id: String,
        definition: WorkflowDefinition,
        artifact_id: String,
        branch: String,
        snapshot: i64,
    }

    impl RunAdmission for StubAdmission {
        fn run_id(&self) -> &str {
            &self.run_id
        }
        fn definition(&self) -> &WorkflowDefinition {
            &self.definition
        }
        fn artifact_id(&self) -> &str {
            &self.artifact_id
        }
        fn branch(&self) -> &str {
            &self.branch
        }
        fn snapshot(&self) -> i64 {
            self.snapshot
        }
    }

    /// A std-only tempdir guard (no `tempfile` dev-dep): unique per (pid, nanos,
    /// counter); removed on drop.
    struct TmpDir(PathBuf);

    impl TmpDir {
        fn new() -> Self {
            static N: AtomicUsize = AtomicUsize::new(0);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let p = std::env::temp_dir().join(format!(
                "hylla-wf-{}-{}-{}",
                std::process::id(),
                nanos,
                N.fetch_add(1, Ordering::SeqCst)
            ));
            std::fs::create_dir_all(&p).expect("create tempdir");
            TmpDir(p)
        }
    }

    impl Drop for TmpDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0); // best-effort cleanup
        }
    }

    fn cache_dir() -> (TmpDir, StepCache) {
        let tmp = TmpDir::new();
        let cache = StepCache::new(tmp.0.clone());
        (tmp, cache)
    }

    /// A pipeline `s0 → s1 → … → s{n-1}` where each step reads its predecessor.
    fn chain_def(n: usize) -> WorkflowDefinition {
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        for i in 0..n {
            let inputs: Inputs = if i == 0 {
                Inputs::new()
            } else {
                BTreeMap::from([("prev".to_string(), sel(&format!("s{}", i - 1), Some("v")))])
            };
            nodes.push(agent(&format!("s{i}"), "enrichment", inputs));
            if i > 0 {
                edges.push(Edge {
                    from: format!("s{}", i - 1),
                    to: format!("s{i}"),
                });
            }
        }
        def("wf-chain", Graph { nodes, edges })
    }

    /// Cache-level miss on a different `input_hash` (structural key sensitivity).
    #[tokio::test]
    async fn cache_key_input_hash_sensitivity() {
        let (_tmp, cache) = cache_dir();
        let r = StepResult {
            output: json!({ "x": 1 }),
            hook_seed: None,
        };
        cache.put("run", "s0", 111, &r).await.expect("put");
        assert_eq!(cache.get("run", "s0", 111).await.expect("get"), Some(r));
        assert_eq!(cache.get("run", "s0", 222).await.expect("get"), None);
        assert_eq!(cache.get("run", "s9", 111).await.expect("get"), None);
    }

    /// AC3 (failure leg): a TERMINAL promoted failure still emits exactly one
    /// `agent_promoted_to_audit` (the transcript was promoted even though the run
    /// failed), then the run reports `Failed`.
    #[tokio::test]
    async fn ac3_promoted_failure_emits_one_audit_event() {
        let (_tmp, cache) = cache_dir();
        let fake = FakeHarness::new(|_| Behavior::FailAudit("audit-f".into()));
        let g = Graph {
            nodes: vec![agent("x", "enrichment", Inputs::new())],
            edges: vec![],
        };
        let db = SettingsDb::open_in_memory().await.expect("db");
        let emitter = Arc::new(EventEmitter::new(db, 4096));
        let engine = Engine::new(fake, cache, emitter.clone(), 4, RetryPolicy::none());
        let r = engine
            .run(spec("run-fpromo", def("wf-fpromo", g)), CancelToken::new())
            .await
            .expect("run");
        assert_eq!(r.status, RunStatus::Failed);
        let evs = emitter
            .events_after(Some("0"), Some("run-fpromo"), None)
            .await
            .expect("evs");
        let promos: Vec<&Event> = evs
            .items
            .iter()
            .filter(|e| e.name == EventName::AgentPromotedToAudit)
            .collect();
        assert_eq!(promos.len(), 1, "one promotion for the terminal failure");
        assert_eq!(promos[0].payload["audit_run_id"], json!("audit-f"));
    }

    /// AC3 (cache leg): a resumed run whose steps are all cache HITS re-spawns
    /// nothing, so it emits ZERO `agent_promoted_to_audit` (no double-promotion on
    /// resume). Runs the promoted step once (1 event), then re-runs the same
    /// (run_id, def) over the same cache dir (0 new events).
    #[tokio::test]
    async fn ac3_cache_hit_emits_no_audit_event() {
        let (_tmp, cache) = cache_dir();
        let g = || Graph {
            nodes: vec![agent("p", "enrichment", Inputs::new())],
            edges: vec![],
        };
        let db = SettingsDb::open_in_memory().await.expect("db");
        let emitter = Arc::new(EventEmitter::new(db, 4096));

        let fake1 = FakeHarness::new(|_| Behavior::OkAudit(json!({ "v": 1 }), "audit-p".into()));
        let e1 = Engine::new(
            fake1,
            cache.clone(),
            emitter.clone(),
            4,
            RetryPolicy::none(),
        );
        e1.run(spec("run-cache", def("wf-cache", g())), CancelToken::new())
            .await
            .expect("run1");

        // Second run: same run_id + def ⇒ cache hit, no spawn. Any spawn here is a
        // bug (would double-promote); assert the spawner is never called.
        let fake2 = FakeHarness::new(|_| panic!("cache hit must not re-spawn"));
        let e2 = Engine::new(fake2, cache, emitter.clone(), 4, RetryPolicy::none());
        e2.run(spec("run-cache", def("wf-cache", g())), CancelToken::new())
            .await
            .expect("run2");

        let promos = emitter
            .events_after(Some("0"), Some("run-cache"), None)
            .await
            .expect("evs")
            .items
            .into_iter()
            .filter(|e| e.name == EventName::AgentPromotedToAudit)
            .count();
        assert_eq!(promos, 1, "cache-hit resume emits no new promotion event");
    }

    /// Spawner-seam source-scan lock: over every `.rs` file under
    /// `crates/hylla-enrich/src` and `crates/hylla-concept/src` this test asserts
    /// none contains `Command::new(`, `std::process::Command`, `tokio::process`
    /// or `process::Command`, and neither manifest names `hylla-harness`.
    /// A textual scan over four patterns, not a proof about spawn paths in
    /// general — it regresses loudly if either crate grows one of those four.
    #[test]
    fn ac5_enrich_concept_have_no_direct_spawn_paths() {
        let package = std::env::var("CARGO_MANIFEST_DIR").expect("runtime test package");
        let root = Path::new(&package).parent().expect("crates dir");
        let forbidden = [
            "Command::new(",
            "std::process::Command",
            "tokio::process",
            "process::Command",
        ];
        for crate_name in ["hylla-enrich", "hylla-concept"] {
            let src = root.join(crate_name).join("src");
            let mut files = Vec::new();
            collect_rs(&src, &mut files);
            assert!(!files.is_empty(), "no sources scanned for {crate_name}");
            for f in &files {
                let text = std::fs::read_to_string(f).expect("read source");
                for pat in forbidden {
                    assert!(
                        !text.contains(pat),
                        "{crate_name} has a direct spawn path ({pat}) in {}: the spawner seam alone spawns",
                        f.display()
                    );
                }
            }
            // No hylla-harness dependency edge either.
            let manifest = std::fs::read_to_string(root.join(crate_name).join("Cargo.toml"))
                .expect("read manifest");
            assert!(
                !manifest.contains("hylla-harness"),
                "{crate_name} must not depend on hylla-harness"
            );
        }
    }

    /// AC5: `hylla-workflow` itself holds ZERO `hylla-harness` dependency — the
    /// harness spawner is injected THROUGH the [`AgentSpawner`] port, never a
    /// compile-time edge (keeps the provider-not-decider crate boundary; the
    /// manifest-guard pattern mirrors [`ac5_enrich_concept_have_no_direct_spawn_paths`]).
    #[test]
    fn ac5_workflow_has_no_hylla_harness_dep() {
        let manifest = std::fs::read_to_string(
            Path::new(&std::env::var("CARGO_MANIFEST_DIR").expect("runtime test package"))
                .join("Cargo.toml"),
        )
        .expect("read manifest");
        assert!(
            !manifest.contains("hylla-harness"),
            "hylla-workflow must not depend on hylla-harness (spawner is a port)"
        );
    }

    /// Recursively collect `.rs` files under `dir`.
    fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                collect_rs(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }

    // ---- W9-D: conditional predicate execution ----

    /// A conditional arm gating a single-agent body `<id>`.
    fn arm(pred: Option<&str>, body_id: &str) -> Arm {
        Arm {
            predicate: pred.map(String::from),
            hook_kind: None,
            body: Graph {
                nodes: vec![agent(body_id, "enrichment", Inputs::new())],
                edges: vec![],
            },
        }
    }

    /// Root graph = one conditional node `c` with the given inputs + arms.
    fn cond_def(inputs: Inputs, arms: Vec<Arm>) -> WorkflowDefinition {
        def(
            "wf-cond",
            Graph {
                nodes: vec![Node::Conditional {
                    id: "c".into(),
                    inputs,
                    arms,
                }],
                edges: vec![],
            },
        )
    }

    /// A run spec with an explicit hook seed (W9-D replay identity).
    fn seeded_spec(run_id: &str, d: WorkflowDefinition, seed: u64) -> RunSpec {
        RunSpec {
            run_id: run_id.into(),
            definition: d,
            artifact_id: "github.com/acme/repo".into(),
            branch: "main".into(),
            snapshot: 7,
            hook_seed: seed,
            caused_by: None,
        }
    }

    /// An arm naming an UNDECLARED kind refuses the run at the door, naming the
    /// kind — zero steps spawned.
    #[tokio::test]
    async fn undeclared_arm_hook_kind_refuses_the_run() {
        let (_tmp, cache) = cache_dir();
        let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
        let keys_src = fake.received.clone();
        let d = cond_def(
            Inputs::new(),
            vec![
                Arm {
                    predicate: Some("true".into()),
                    hook_kind: Some("gate_check".into()),
                    ..arm(None, "t")
                },
                arm(None, "d"),
            ],
        );
        let engine = Engine::new(fake, cache, emitter().await, 4, RetryPolicy::none());
        let err = engine
            .run(seeded_spec("r", d, 1), CancelToken::new())
            .await
            .expect_err("undeclared kind must refuse the run");
        assert!(
            matches!(err, EngineError::HookKinds(HookKindError::Unknown { ref name, .. })
                if name == "gate_check"),
            "got {err:?}"
        );
        assert!(keys_src.lock().unwrap().is_empty(), "no step may spawn");
    }

    /// A declared kind admitting a non-boolean cannot gate an arm: refused at the
    /// door rather than read as "no match".
    #[tokio::test]
    async fn non_boolean_arm_hook_kind_refused() {
        let (_tmp, cache) = cache_dir();
        let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
        let mut d = cond_def(
            Inputs::new(),
            vec![
                Arm {
                    predicate: Some("1".into()),
                    hook_kind: Some("truthy".into()),
                    ..arm(None, "t")
                },
                arm(None, "d"),
            ],
        );
        d.hook_kinds = vec![HookKindDecl::new(
            "truthy",
            &[JsonShape::Boolean, JsonShape::Number],
        )];
        let engine = Engine::new(fake, cache, emitter().await, 4, RetryPolicy::none());
        let err = engine
            .run(seeded_spec("r", d, 1), CancelToken::new())
            .await
            .expect_err("non-boolean arm kind must refuse the run");
        assert!(
            matches!(err, EngineError::ArmHookKindNotBoolean { ref kind, arm_index, .. }
                if kind == "truthy" && arm_index == 0),
            "got {err:?}"
        );
    }

    /// The door descends into COMPOSITE BODIES: a conditional buried in a
    /// `parallel` body is checked exactly like a top-level one.
    #[tokio::test]
    async fn nested_in_parallel_arm_hook_kind_refused() {
        let (_tmp, cache) = cache_dir();
        let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
        let keys_src = fake.received.clone();
        let inner = Node::Conditional {
            id: "c".into(),
            inputs: Inputs::new(),
            arms: vec![
                Arm {
                    predicate: Some("1".into()),
                    hook_kind: Some("truthy".into()),
                    ..arm(None, "t")
                },
                arm(None, "d"),
            ],
        };
        let mut d = def(
            "wf-nested-par",
            Graph {
                nodes: vec![Node::Parallel {
                    id: "p".into(),
                    body: Graph {
                        nodes: vec![inner],
                        edges: vec![],
                    },
                }],
                edges: vec![],
            },
        );
        d.hook_kinds = vec![HookKindDecl::new(
            "truthy",
            &[JsonShape::Boolean, JsonShape::Number],
        )];
        let engine = Engine::new(fake, cache, emitter().await, 4, RetryPolicy::none());
        let err = engine
            .run(seeded_spec("r", d, 1), CancelToken::new())
            .await
            .expect_err("a nested non-boolean arm kind must refuse the run");
        assert!(
            matches!(err, EngineError::ArmHookKindNotBoolean { ref node_id, ref kind, .. }
                if node_id == "c" && kind == "truthy"),
            "got {err:?}"
        );
        assert!(keys_src.lock().unwrap().is_empty(), "no step may spawn");
    }

    /// The door descends into ARM BODIES: a conditional inside another
    /// conditional's arm is checked, undeclared name included.
    #[tokio::test]
    async fn nested_in_arm_body_hook_kind_refused() {
        let (_tmp, cache) = cache_dir();
        let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
        let keys_src = fake.received.clone();
        let inner = Node::Conditional {
            id: "inner".into(),
            inputs: Inputs::new(),
            arms: vec![
                Arm {
                    predicate: Some("true".into()),
                    hook_kind: Some("gate_check".into()),
                    ..arm(None, "t")
                },
                arm(None, "d"),
            ],
        };
        let d = cond_def(
            Inputs::new(),
            vec![Arm {
                predicate: None,
                hook_kind: None,
                body: Graph {
                    nodes: vec![inner],
                    edges: vec![],
                },
            }],
        );
        let engine = Engine::new(fake, cache, emitter().await, 4, RetryPolicy::none());
        let err = engine
            .run(seeded_spec("r", d, 1), CancelToken::new())
            .await
            .expect_err("a nested undeclared kind must refuse the run");
        assert!(
            matches!(err, EngineError::HookKinds(HookKindError::Unknown { ref name, .. })
                if name == "gate_check"),
            "got {err:?}"
        );
        assert!(keys_src.lock().unwrap().is_empty(), "no step may spawn");
    }

    /// AC4 (invalid result shape): a predicate returning a NON-boolean is a typed
    /// [`EngineError::ConditionalHook`] carrying the step key + arm index — never
    /// a silent fall-through to the default.
    #[tokio::test]
    async fn conditional_invalid_result_shape_is_typed() {
        let (_tmp, cache) = cache_dir();
        let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
        let d = cond_def(Inputs::new(), vec![arm(Some("42"), "t"), arm(None, "d")]);
        let engine = Engine::new(fake, cache, emitter().await, 4, RetryPolicy::none());
        let err = engine
            .run(seeded_spec("r", d, 1), CancelToken::new())
            .await
            .unwrap_err();
        match err {
            EngineError::ConditionalHook {
                step_key,
                arm_index,
                source,
            } => {
                assert_eq!(step_key, "c");
                assert_eq!(arm_index, 0);
                assert!(
                    matches!(source, HookError::ResultSchema { .. }),
                    "{source:?}"
                );
            }
            other => panic!("expected ConditionalHook, got {other:?}"),
        }
    }

    /// AC4 (resource error): a predicate that blows the memory cap is a typed
    /// [`EngineError::ConditionalHook`] (the sandbox trip surfaces WITH the arm
    /// index) — the host survives and NO arm silently runs.
    #[tokio::test]
    async fn conditional_resource_error_is_typed() {
        let (_tmp, cache) = cache_dir();
        let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
        // Grow large strings until the default 8 MiB hook cap trips.
        let hog = "(() => { const a = []; for (let i = 0; i < 100000; i++) { a.push('x'.repeat(200000)); } return true; })()";
        let d = cond_def(Inputs::new(), vec![arm(Some(hog), "t"), arm(None, "d")]);
        let engine = Engine::new(fake, cache, emitter().await, 4, RetryPolicy::none());
        let err = engine
            .run(seeded_spec("r", d, 1), CancelToken::new())
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                EngineError::ConditionalHook {
                    arm_index: 0,
                    source: HookError::MemoryExceeded { .. },
                    ..
                }
            ),
            "got {err:?}"
        );
    }

    /// AC5 (cancellation): a cancel halts a busy-looping predicate at once, long
    /// before its 30 s hook deadline, and the blocking task is JOINED before the
    /// step returns: with a SINGLE blocking thread, a probe queued after the
    /// return runs. Fails without the cancel flag in the hook runtime: the
    /// predicate keeps the thread until its deadline and the 10 s bound trips.
    #[test]
    fn a_cancel_halts_a_running_predicate_and_joins_its_thread() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(1)
            .enable_all()
            .build()
            .expect("runtime");
        rt.block_on(async {
            let limits = HookLimits {
                ops_budget: u64::MAX,
                deadline: Duration::from_secs(30),
                ..HookLimits::default()
            };
            let arms = vec![
                arm(Some("(() => { while (true) {} })()"), "t"),
                arm(None, "d"),
            ];
            let cancel = CancelToken::new();
            cancel.cancel();
            let selected = tokio::time::timeout(
                Duration::from_secs(10),
                select_arm_or_cancel(HookRuntime::new(limits, 1), arms, json!({}), &cancel),
            )
            .await
            .expect("the cancel halts the predicate before its deadline");
            assert!(matches!(selected, Err(StepOrEngine::Cancelled)));

            let probe = tokio::task::spawn_blocking(|| 7);
            let probed = tokio::time::timeout(Duration::from_secs(10), probe)
                .await
                .expect("the sole blocking thread is free: the predicate was joined")
                .expect("probe join");
            assert_eq!(probed, 7);
        });
    }

    /// A cancel that arrives while a conditional checks its predicate ends the
    /// run as cancelled, through `Engine::run`. The test cancels on the
    /// `conditional_evaluating` event, never on the clock. The predicate never
    /// ends by itself, so without the cancel the run fails at the hook deadline
    /// instead.
    #[tokio::test]
    async fn a_cancel_during_a_predicate_cancels_the_run() {
        let (_tmp, cache) = cache_dir();
        let emitter = emitter().await;
        let d = cond_def(
            Inputs::new(),
            vec![
                arm(Some("(() => { while (true) {} })()"), "t"),
                arm(None, "d"),
            ],
        );
        let fake = FakeHarness::new(|_| panic!("a cancelled conditional runs no arm"));
        let mut live = emitter.subscribe();
        let engine = Engine::new(fake, cache, emitter.clone(), 4, RetryPolicy::none());
        let cancel = CancelToken::new();
        let run = engine.run(seeded_spec("r", d, 1), cancel.clone());
        let drive = async {
            await_events(&mut live, EventName::ConditionalEvaluating, 1).await;
            cancel.cancel();
        };
        let (r, ()) = tokio::time::timeout(HOLD_WAIT, async { tokio::join!(run, drive) })
            .await
            .expect("the run ends once cancelled");
        let r = r.expect("a cancel is a run outcome, not an error");
        assert_eq!(r.status, RunStatus::Cancelled);

        let names: Vec<(String, Option<String>)> = emitter
            .events_after(Some("0"), Some("r"), None)
            .await
            .expect("evs")
            .items
            .into_iter()
            .map(|e| (e.name.wire().to_owned(), e.step_key))
            .collect();
        assert_eq!(
            names,
            [
                ("run_started".to_owned(), None),
                ("conditional_evaluating".to_owned(), Some("c".to_owned())),
                ("run_cancelled".to_owned(), None),
            ],
        );
    }

    /// AC0 (W9-C rider): the engine door fail-louds on an empty `artifact_id` or
    /// empty `branch` BEFORE any step executes — the ArtifactRef mandatory-
    /// non-empty invariant surfaces at the engine, not only the harness.
    #[tokio::test]
    async fn empty_run_fields_rejected_at_engine_door() {
        // Driven through the PRODUCTION mint, not a struct literal: the door can
        // only refuse what the mint carries through, so a mint that substituted a
        // placeholder for an absent declaration would be invisible to a literal.
        let mk = |artifact: &str, branch: &str| {
            RunSpec::admitted(
                &StubAdmission {
                    run_id: "r".into(),
                    definition: def(
                        "wf",
                        Graph {
                            nodes: vec![agent("a", "enrichment", Inputs::new())],
                            edges: vec![],
                        },
                    ),
                    artifact_id: artifact.into(),
                    branch: branch.into(),
                    snapshot: 7,
                },
                1,
            )
        };
        // A spawner that must NEVER be reached (rejection precedes any step).
        let (_t1, c1) = cache_dir();
        let e1 = Engine::new(
            FakeHarness::new(|_| panic!("unreachable")),
            c1,
            emitter().await,
            4,
            RetryPolicy::none(),
        );
        let err = e1
            .run(mk("", "main"), CancelToken::new())
            .await
            .unwrap_err();
        assert!(
            matches!(err, EngineError::EmptyRunField { field } if field == "artifact_id"),
            "empty artifact_id rejected: {err:?}"
        );

        let (_t2, c2) = cache_dir();
        let e2 = Engine::new(
            FakeHarness::new(|_| panic!("unreachable")),
            c2,
            emitter().await,
            4,
            RetryPolicy::none(),
        );
        let err = e2
            .run(mk("github.com/acme/repo", ""), CancelToken::new())
            .await
            .unwrap_err();
        assert!(
            matches!(err, EngineError::EmptyRunField { field } if field == "branch"),
            "empty branch rejected: {err:?}"
        );
    }

    #[tokio::test]
    async fn infra_error_emits_terminal_run_failed_event() {
        // An infra error (here: a ConditionalHook trip — a predicate returning a
        // non-boolean) after `run_started` must still emit a TERMINAL `run_failed`
        // so no phantom forever-in-flight run survives on the board/FE. The typed
        // error still propagates via `Err`.
        let (_tmp, cache) = cache_dir();
        let db = SettingsDb::open_in_memory().await.expect("db");
        let emitter = Arc::new(EventEmitter::new(db, 4096));
        let d = def(
            "wf-infra",
            Graph {
                nodes: vec![Node::Conditional {
                    id: "c".into(),
                    inputs: Inputs::new(),
                    arms: vec![
                        crate::def::Arm {
                            predicate: Some("42".into()),
                            hook_kind: None,
                            body: Graph {
                                nodes: vec![agent("x", "enrichment", Inputs::new())],
                                edges: vec![],
                            },
                        },
                        crate::def::Arm {
                            predicate: None,
                            hook_kind: None,
                            body: Graph {
                                nodes: vec![],
                                edges: vec![],
                            },
                        },
                    ],
                }],
                edges: vec![],
            },
        );
        let fake = FakeHarness::new(|_| Behavior::Ok(json!({}), 0));
        let engine = Engine::new(fake, cache, emitter.clone(), 2, RetryPolicy::none());
        let err = engine
            .run(spec("run-infra", d), CancelToken::new())
            .await
            .unwrap_err();
        assert!(
            matches!(err, EngineError::ConditionalHook { .. }),
            "typed infra error still propagates: {err:?}"
        );
        // The board never sees a phantom run: a terminal run_failed is durable,
        // marked infra, with NO trailing workflow_completed.
        let evs = emitter
            .events_after(Some("0"), Some("run-infra"), None)
            .await
            .expect("evs");
        let failed = evs
            .items
            .iter()
            .find(|e| e.name == EventName::RunFailed)
            .expect("terminal run_failed emitted on infra error");
        assert_eq!(failed.payload["infra"], json!(true));
        assert!(
            !evs.items
                .iter()
                .any(|e| e.name == EventName::WorkflowCompleted),
            "no workflow_completed on an infra-error run"
        );
        // Exactly ONE terminal run event (run_failed) closes the run — a fold
        // consumer sees a closed run, never a phantom forever-in-flight one.
        let terminals = evs
            .items
            .iter()
            .filter(|e| {
                [
                    EventName::RunFailed,
                    EventName::RunCancelled,
                    EventName::WorkflowCompleted,
                ]
                .contains(&e.name)
            })
            .count();
        assert_eq!(terminals, 1, "exactly one terminal run event");
    }

    /// Returns an unknown end on every call, firing the run's own cancel token first when
    /// `cancel_first` is set, and counts its calls.
    struct EndUnknownSpawner {
        calls: Arc<AtomicUsize>,
        cancel_first: bool,
    }

    impl AgentSpawner for EndUnknownSpawner {
        async fn spawn(
            &self,
            _req: AgentSpawnRequest,
            cancel: CancelToken,
        ) -> Result<AgentOutcome, AgentSpawnError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.cancel_first {
                cancel.cancel();
            }
            Err(AgentSpawnError::EndUnknown(
                "the bounded reap ran out".into(),
            ))
        }
    }

    /// Runs one step under `EndUnknownSpawner` with two retries left; gives the report, the
    /// spawner's call count and the run's events.
    async fn run_end_unknown(run_id: &str, cancel_first: bool) -> (RunReport, usize, Vec<Event>) {
        let (_tmp, cache) = cache_dir();
        let calls = Arc::new(AtomicUsize::new(0));
        let spawner = EndUnknownSpawner {
            calls: calls.clone(),
            cancel_first,
        };
        let d = def(
            "wf-end-unknown",
            Graph {
                nodes: vec![agent("s", "enrichment", Inputs::new())],
                edges: vec![],
            },
        );
        let emitter = emitter().await;
        let engine = Engine::new(
            spawner,
            cache,
            emitter.clone(),
            2,
            RetryPolicy {
                max_retries: 2,
                base_backoff_ms: 1,
                max_backoff_ms: 4,
            },
        );
        let report = engine
            .run(spec(run_id, d), CancelToken::new())
            .await
            .expect("run");
        let evs = emitter
            .events_after(Some("0"), Some(run_id), None)
            .await
            .expect("evs");
        (report, calls.load(Ordering::SeqCst), evs.items)
    }

    /// The unknown end fails the step at once, marked as such. Fails if the variant is treated
    /// as an ordinary error: the spawner is called three times and `step_retrying` appears.
    #[tokio::test]
    async fn an_unknown_end_is_never_retried() {
        let (report, calls, evs) = run_end_unknown("run-end-unknown", false).await;
        assert_eq!(report.status, RunStatus::Failed);
        assert_eq!(calls, 1, "one agent only, though two retries were left");
        assert!(
            !evs.iter().any(|e| e.name == EventName::StepRetrying),
            "no retry is scheduled"
        );
        let failed = evs
            .iter()
            .find(|e| e.name == EventName::StepFailed)
            .expect("step_failed emitted");
        assert_eq!(failed.payload["end_unknown"], json!(true));
        assert_eq!(failed.payload["attempts"], json!(1));
        let error = failed.payload["error"].as_str().expect("error text");
        assert!(error.contains("the bounded reap ran out"), "{error}");
    }

    /// A cancel that raced the unknown end does not hide it. Fails if the cancel check runs
    /// first: the run reads `Cancelled` and no `step_failed` carries the mark.
    #[tokio::test]
    async fn an_unknown_end_outranks_a_racing_cancel() {
        let (report, calls, evs) = run_end_unknown("run-end-unknown-cancel", true).await;
        assert_eq!(calls, 1);
        assert_eq!(report.status, RunStatus::Failed, "{report:?}");
        let error = report.error.expect("failure detail");
        assert!(error.contains("not proven gone"), "{error}");
        assert!(!evs.iter().any(|e| e.name == EventName::StepRetrying));
        let failed = evs
            .iter()
            .find(|e| e.name == EventName::StepFailed)
            .expect("step_failed emitted");
        assert_eq!(failed.payload["end_unknown"], json!(true));
    }

    // ---- A run with an agent of unknown end is never driven again ----

    /// One settings store and one step cache that outlive the engines driving over them, so a
    /// second drive sees exactly what the first one left, as a restarted process would.
    struct SharedStores {
        _tmp: TmpDir,
        cache: StepCache,
        db: SettingsDb,
        emitter: Arc<EventEmitter>,
    }

    impl SharedStores {
        async fn new() -> Self {
            let (tmp, cache) = cache_dir();
            let db = SettingsDb::open_in_memory().await.expect("settings db");
            let emitter = Arc::new(EventEmitter::new(db.clone(), 4096));
            Self {
                _tmp: tmp,
                cache,
                db,
                emitter,
            }
        }

        /// A fresh engine over these stores, with `max_retries` retries left.
        fn engine<S: AgentSpawner + 'static>(&self, spawner: S, max_retries: u32) -> Engine<S> {
            Engine::new(
                spawner,
                self.cache.clone(),
                self.emitter.clone(),
                2,
                RetryPolicy {
                    max_retries,
                    base_backoff_ms: 1,
                    max_backoff_ms: 4,
                },
            )
        }

        /// How many rows of `run_id` carry each of `names`, in that order.
        async fn counts(&self, run_id: &str, names: &[&str]) -> Vec<usize> {
            let rows = all_rows(&self.db, run_id).await;
            names
                .iter()
                .map(|name| rows.iter().filter(|r| r.name == *name).count())
                .collect()
        }

        /// Appends a `step_failed` of `run_id` at `step` marked as an agent of unknown end.
        async fn mark_unknown_end(&self, run_id: &str, workflow: &str, step: &str) -> Event {
            self.emitter
                .emit_caused(
                    EventName::StepFailed,
                    None,
                    Some(run_id.to_string()),
                    Some(workflow.to_string()),
                    Some(step.to_string()),
                    json!({ "attempts": 1, "error": "reap ran out", END_UNKNOWN_KEY: true }),
                )
                .await
                .expect("append the marked step_failed")
        }
    }

    /// The events a started drive logs before any step ends.
    const DRIVE_ROWS: [&str; 4] = [
        "run_started",
        "step_scheduled",
        "step_started",
        "agent_spawned",
    ];

    fn one_step_def(id: &str) -> WorkflowDefinition {
        def(
            id,
            Graph {
                nodes: vec![agent("s", "enrichment", Inputs::new())],
                edges: vec![],
            },
        )
    }

    /// A second drive of a run whose agent's end is unknown is refused before it logs or spawns
    /// anything. Fails without the refusal in `drive_inner`: the second drive reports
    /// `Started` and the spawner is called a second time.
    #[tokio::test]
    async fn a_run_with_an_unknown_end_is_not_driven_again() {
        let stores = SharedStores::new().await;
        let run_id = "run-unknown-end-again";
        let calls = Arc::new(AtomicUsize::new(0));
        let spawner = || EndUnknownSpawner {
            calls: calls.clone(),
            cancel_first: false,
        };
        let first = stores
            .engine(spawner(), 2)
            .run(
                spec(run_id, one_step_def("wf-unknown-end")),
                CancelToken::new(),
            )
            .await
            .expect("first drive");
        assert_eq!(first.status, RunStatus::Failed);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let failed = row_for(&all_rows(&stores.db, run_id).await, "step_failed", "s").clone();
        let before = stores.counts(run_id, &DRIVE_ROWS).await;

        let second = stores
            .engine(spawner(), 2)
            .drive(
                spec(run_id, one_step_def("wf-unknown-end")),
                CancelToken::new(),
            )
            .await;
        assert_eq!(second.start, RunStart::NotStarted, "{:?}", second.result);
        match second.result {
            Err(EngineError::EndUnknown {
                run_id: refused,
                step_key,
                event,
            }) => {
                assert_eq!(refused, run_id);
                assert_eq!(step_key.as_deref(), Some("s"));
                assert_eq!(event, failed.id, "the refusal names the marked step_failed");
            }
            other => panic!("expected the unknown-end refusal, got {other:?}"),
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1, "no second agent");
        assert_eq!(
            stores.counts(run_id, &DRIVE_ROWS).await,
            before,
            "nothing logged"
        );
    }

    #[tokio::test]
    async fn loop_body_cycle_is_unexecutable_residue() {
        // The validator sanctions a back-edge cycle INSIDE a loop body ("the loop
        // supplies the iteration"), but the readiness pass gives no back-edge
        // iteration semantics: a↔b ⇒ indeg{a:1,b:1} ⇒ nothing ever ready. That
        // must fail LOUD (UnexecutableResidue), never silently return an empty
        // scope as a completed run.
        let (_tmp, cache) = cache_dir();
        let body = Graph {
            nodes: vec![
                agent("a", "enrichment", Inputs::new()),
                agent("b", "enrichment", Inputs::new()),
            ],
            edges: vec![
                Edge {
                    from: "a".into(),
                    to: "b".into(),
                },
                Edge {
                    from: "b".into(),
                    to: "a".into(),
                },
            ],
        };
        let d = def(
            "wf-loopcycle",
            Graph {
                nodes: vec![Node::Loop {
                    id: "l".into(),
                    body,
                    max_iterations: Some(2),
                }],
                edges: vec![],
            },
        );
        // Guard: the def is validator-legal (else this would test nothing).
        validate(&d).expect("loop-body cycle validates Ok");
        let fake = FakeHarness::new(|_| Behavior::Ok(json!({}), 0));
        let spawns = fake.spawns.clone();
        let engine = Engine::new(fake, cache, emitter().await, 2, RetryPolicy::none());
        let err = engine
            .run(spec("run-loopcycle", d), CancelToken::new())
            .await
            .unwrap_err();
        match err {
            EngineError::UnexecutableResidue { unexecuted, .. } => {
                assert_eq!(unexecuted, vec!["a".to_string(), "b".to_string()]);
            }
            other => panic!("expected UnexecutableResidue, got {other:?}"),
        }
        assert_eq!(
            spawns.load(Ordering::SeqCst),
            0,
            "no body step ever ran (fail-loud before any spawn)"
        );
    }

    /// Counts both port calls of the tests below and keeps every request. `start_of_type`
    /// succeeds, or gives an unknown end when `end_unknown` is set; `spawn` always succeeds.
    struct OfTypeSpawner {
        counts: OfTypeCounts,
        end_unknown: bool,
    }

    /// The counters several engines in one test share.
    #[derive(Clone, Default)]
    struct OfTypeCounts {
        starts: Arc<AtomicUsize>,
        spawns: Arc<AtomicUsize>,
        started: Arc<Mutex<Vec<AgentSpawnRequest>>>,
        spawned: Arc<Mutex<Vec<AgentSpawnRequest>>>,
    }

    impl OfTypeCounts {
        fn spawner(&self, end_unknown: bool) -> OfTypeSpawner {
            OfTypeSpawner {
                counts: self.clone(),
                end_unknown,
            }
        }

        fn starts(&self) -> usize {
            self.starts.load(Ordering::SeqCst)
        }

        fn spawns(&self) -> usize {
            self.spawns.load(Ordering::SeqCst)
        }

        fn keys(list: &Mutex<Vec<AgentSpawnRequest>>) -> Vec<String> {
            let list = list.lock().expect("requests");
            list.iter().map(|r| r.step_key.clone()).collect()
        }
    }

    impl AgentSpawner for OfTypeSpawner {
        async fn spawn(
            &self,
            req: AgentSpawnRequest,
            _cancel: CancelToken,
        ) -> Result<AgentOutcome, AgentSpawnError> {
            self.counts.spawns.fetch_add(1, Ordering::SeqCst);
            self.counts.spawned.lock().expect("spawned").push(req);
            Ok(AgentOutcome {
                output: json!({ "routed": true }),
                audit_run_id: None,
            })
        }

        async fn start_of_type(
            &self,
            req: AgentSpawnRequest,
            _cancel: CancelToken,
        ) -> Result<AgentOutcome, AgentSpawnError> {
            self.counts.starts.fetch_add(1, Ordering::SeqCst);
            self.counts.started.lock().expect("started").push(req);
            if self.end_unknown {
                return Err(AgentSpawnError::EndUnknown(
                    "the started agent was not seen to end".into(),
                ));
            }
            Ok(AgentOutcome {
                output: json!({ "built": true }),
                audit_run_id: None,
            })
        }
    }

    fn of_type(id: &str, ty: &str) -> Node {
        Node::AgentOfType {
            id: id.into(),
            agent_type: ty.into(),
            name: None,
            project: Some("alpha".into()),
            space: None,
            start_folder: None,
            task: PromptKey::new("g", ty, "build"),
            inputs: Inputs::new(),
        }
    }

    /// One `agent_of_type` step `build` of the type `researcher`.
    fn of_type_def(id: &str) -> WorkflowDefinition {
        def(
            id,
            Graph {
                nodes: vec![of_type("build", "researcher")],
                edges: vec![],
            },
        )
    }

    fn typed_launch_definition(
        name: Option<&str>,
        project: Option<&str>,
        space: Option<&str>,
        folder: Option<&str>,
    ) -> WorkflowDefinition {
        let mut wire = json!({
            "id": "wf-launch", "name": "Launch", "schema_version": 3,
            "graph": {"nodes": [{
                "kind": "agent_of_type", "id": "build", "agent_type": "researcher",
                "task": {"group": "g", "node_type": "researcher", "action": "build"}
            }], "edges": []}
        });
        for (field, value) in [
            ("name", name),
            ("project", project),
            ("space", space),
            ("start_folder", folder),
        ] {
            if let Some(value) = value {
                wire["graph"]["nodes"][0][field] = json!(value);
            }
        }
        crate::def::CompositeLibrary::new()
            .resolve(&wire)
            .expect("decode version 3 typed step")
    }

    #[tokio::test]
    async fn a_typed_start_requires_a_nonblank_project_before_dispatch() {
        let stores = SharedStores::new().await;
        for (run_id, project, space, folder) in [
            ("legacy", None, None, None),
            ("space-only", None, Some("review"), None),
            ("folder-only", None, None, Some("/work/partial")),
            ("partial", None, Some("review"), Some("/work/partial")),
            ("empty", Some(""), None, None),
            ("whitespace", Some(" \t "), None, None),
        ] {
            let definition = typed_launch_definition(None, project, space, folder);
            let counts = OfTypeCounts::default();
            let report = stores
                .engine(counts.spawner(false), 0)
                .run(spec(run_id, definition), CancelToken::new())
                .await
                .expect("drive decoded definition");
            assert_eq!(counts.starts(), 0, "{run_id} reached the typed spawner");
            assert_eq!(counts.spawns(), 0, "{run_id} fell back to a route");
            let rows = all_rows(&stores.db, run_id).await;
            assert!(
                !rows
                    .iter()
                    .any(|row| matches!(row.name.as_str(), "step_started" | "agent_spawned")),
                "{run_id} recorded an attempt that never happened"
            );
            assert_eq!(
                row_for(&rows, "step_failed", "build").payload["attempts"],
                json!(0)
            );
            assert_eq!(report.status, RunStatus::Failed, "{run_id}: {report:?}");
            let error = report.error.expect("target failure detail");
            assert!(error.contains("project"), "{run_id}: {error}");
        }
    }

    #[tokio::test]
    async fn an_agent_of_type_request_carries_its_declared_name_and_target() {
        let stores = SharedStores::new().await;
        for (run_id, name, project, space, folder) in [
            (
                "atlas",
                Some("atlas"),
                Some("alpha"),
                Some("review"),
                Some("/work/a"),
            ),
            (
                "nova",
                Some("nova"),
                Some("beta"),
                Some("review"),
                Some("/work/b"),
            ),
            ("build", None, Some("alpha"), Some("build"), Some("/work/a")),
            ("alpha-default", None, Some("alpha"), None, None),
            (
                "alpha-named-default",
                None,
                Some("alpha"),
                Some("default"),
                None,
            ),
            ("beta-default", None, Some("beta"), None, Some("/work/beta")),
        ] {
            let definition = typed_launch_definition(name, project, space, folder);
            let encoded = serde_json::to_value(&definition).expect("encode definition");
            assert_eq!(
                encoded["graph"]["nodes"][0].get("name"),
                name.map(|s| json!(s)).as_ref()
            );

            let counts = OfTypeCounts::default();
            let report = stores
                .engine(counts.spawner(false), 0)
                .run(spec(run_id, definition), CancelToken::new())
                .await
                .expect("drive decoded definition");
            let started = counts.started.lock().expect("started");
            let [request] = started.as_slice() else {
                panic!("expected one typed start, got {started:?}");
            };
            assert_eq!(request.name.as_deref(), name);
            assert_eq!(
                request.target.as_ref().map(|target| (
                    target.project.as_str(),
                    target.space.as_deref(),
                    target.start_folder.as_deref(),
                )),
                match run_id {
                    "atlas" => Some(("alpha", Some("review"), Some("/work/a"))),
                    "nova" => Some(("beta", Some("review"), Some("/work/b"))),
                    "build" => Some(("alpha", Some("build"), Some("/work/a"))),
                    // An omitted space stays omitted: the core alone names the default space.
                    "alpha-default" => Some(("alpha", None, None)),
                    "alpha-named-default" => Some(("alpha", Some("default"), None)),
                    "beta-default" => Some(("beta", None, Some("/work/beta"))),
                    _ => unreachable!(),
                }
            );
            assert_eq!(report.output["build"], json!({ "built": true }));
        }
    }

    /// An `agent_of_type` step starts one agent through `start_of_type`, and a second drive of
    /// the same run reuses the cached result. Fails without the arm that builds the leaf: the
    /// run fails and nothing starts. Fails without the dispatch by kind: `spawn` is called.
    /// Fails without the kind in `agent_spawned`: the payload holds no `kind`.
    #[tokio::test]
    async fn an_agent_of_type_step_starts_once_and_a_resume_reuses_it() {
        let stores = SharedStores::new().await;
        let counts = OfTypeCounts::default();
        let run_id = "run-of-type-once";
        let first = stores
            .engine(counts.spawner(false), 0)
            .run(spec(run_id, of_type_def("wf-of-type")), CancelToken::new())
            .await
            .expect("first drive");
        assert_eq!(first.status, RunStatus::Completed, "{first:?}");
        assert_eq!(first.output["build"], json!({ "built": true }));
        {
            let started = counts.started.lock().expect("started");
            assert_eq!(started.len(), 1);
            assert_eq!(
                started[0].agent_type, "researcher",
                "the type's name is passed on"
            );
            assert_eq!(started[0].step_key, "build");
            assert_eq!(
                started[0].prompt,
                Some(PromptKey::new("g", "researcher", "build"))
            );
        }
        let rows = all_rows(&stores.db, run_id).await;
        let started = row_for(&rows, "step_started", "build");
        assert_eq!(
            started.payload,
            json!({ "attempt": 0, "kind": "agent_of_type" })
        );
        let spawned = row_for(&rows, "agent_spawned", "build");
        assert_eq!(
            spawned.payload,
            json!({ "agent_type": "researcher", "kind": "agent_of_type", "attempt": 0 })
        );

        let second = stores
            .engine(counts.spawner(false), 0)
            .run(spec(run_id, of_type_def("wf-of-type")), CancelToken::new())
            .await
            .expect("second drive");
        assert_eq!(second.status, RunStatus::Completed, "{second:?}");
        assert_eq!(counts.starts(), 1, "the resume starts no second agent");
        assert_eq!(counts.spawns(), 0, "no route is ever called");
        let rows = all_rows(&stores.db, run_id).await;
        let completed: Vec<_> = rows
            .iter()
            .filter(|r| r.name == "step_completed" && r.step_key.as_deref() == Some("build"))
            .collect();
        assert_eq!(completed.len(), 2, "{completed:?}");
        assert_eq!(completed[0].payload, json!({ "attempt": 0 }));
        assert_eq!(completed[1].payload, json!({ "cached": true }));
    }

    /// Another run id misses the cache and starts its own agent. Fails if the cache key drops
    /// the run id: the second run reuses the first run's result and `starts` stays 1.
    #[tokio::test]
    async fn another_run_of_an_agent_of_type_step_starts_its_own_agent() {
        let stores = SharedStores::new().await;
        let counts = OfTypeCounts::default();
        for run_id in ["run-of-type-a", "run-of-type-b"] {
            let report = stores
                .engine(counts.spawner(false), 0)
                .run(spec(run_id, of_type_def("wf-of-type")), CancelToken::new())
                .await
                .expect("drive");
            assert_eq!(report.status, RunStatus::Completed, "{report:?}");
        }
        assert_eq!(counts.starts(), 2);
        assert_eq!(counts.spawns(), 0);
    }

    /// An unknown end from `start_of_type` fails the step at once, marked as such, and the run
    /// is not driven again. Fails if that end is retried: three retries start four agents and
    /// log `step_retrying`.
    #[tokio::test]
    async fn an_unknown_end_of_an_agent_of_type_is_never_retried_or_driven_again() {
        let stores = SharedStores::new().await;
        let counts = OfTypeCounts::default();
        let run_id = "run-of-type-end-unknown";
        let first = stores
            .engine(counts.spawner(true), 3)
            .run(spec(run_id, of_type_def("wf-of-type")), CancelToken::new())
            .await
            .expect("first drive");
        assert_eq!(first.status, RunStatus::Failed, "{first:?}");
        assert_eq!(
            counts.starts(),
            1,
            "one agent only, though three retries were left"
        );
        let rows = all_rows(&stores.db, run_id).await;
        assert!(!rows.iter().any(|r| r.name == "step_retrying"), "{rows:?}");
        let failed = row_for(&rows, "step_failed", "build");
        assert_eq!(failed.payload["end_unknown"], json!(true));
        assert_eq!(failed.payload["attempts"], json!(1));

        let second = stores
            .engine(counts.spawner(false), 3)
            .drive(spec(run_id, of_type_def("wf-of-type")), CancelToken::new())
            .await;
        assert_eq!(second.start, RunStart::NotStarted, "{:?}", second.result);
        assert!(
            matches!(
                &second.result,
                Err(EngineError::EndUnknown { event, .. }) if *event == failed.id
            ),
            "{:?}",
            second.result
        );
        assert_eq!(counts.starts(), 1, "no second agent");
    }

    /// Appends one event of `run_id` at `step`, as an earlier engine would have logged it.
    async fn log_step_event(
        stores: &SharedStores,
        run_id: &str,
        name: EventName,
        step: &str,
        payload: Value,
    ) -> Event {
        stores
            .emitter
            .emit_caused(
                name,
                None,
                Some(run_id.to_string()),
                Some("wf-of-type".to_string()),
                Some(step.to_string()),
                payload,
            )
            .await
            .expect("append the event")
    }

    /// Logs attempt `attempt` of the step `build` started and its agent of a type spawned, as an
    /// engine that stopped before the agent's end leaves them.
    async fn log_open_start(stores: &SharedStores, run_id: &str, attempt: u32) {
        let kind = AGENT_OF_TYPE_KIND;
        let started = json!({ "attempt": attempt, "kind": kind });
        log_step_event(stores, run_id, EventName::StepStarted, "build", started).await;
        let spawned = json!({ "agent_type": "researcher", "kind": kind, "attempt": attempt });
        log_step_event(stores, run_id, EventName::AgentSpawned, "build", spawned).await;
    }

    /// Drives `run_id` over `of_type_def` with a fresh engine on `stores`.
    async fn drive_of_type(stores: &SharedStores, counts: &OfTypeCounts, run_id: &str) -> Driven {
        stores
            .engine(counts.spawner(false), 3)
            .drive(spec(run_id, of_type_def("wf-of-type")), CancelToken::new())
            .await
    }

    /// Asserts `driven` started and ended with `status`.
    fn assert_driven(driven: &Driven, status: RunStatus) {
        assert!(
            matches!(driven.start, RunStart::Started(_)),
            "{:?}",
            driven.result
        );
        match &driven.result {
            Ok(report) => assert_eq!(report.status, status, "{report:?}"),
            Err(e) => panic!("expected a {status:?} run, got {e:?}"),
        }
    }

    /// Asserts the log of `run_id` holds one unknown-end `step_failed` for `build` with
    /// `attempts`, and that the next drive is refused at the door naming it, starting nothing.
    async fn assert_unknown_end_then_refused(
        stores: &SharedStores,
        counts: &OfTypeCounts,
        run_id: &str,
        attempts: u32,
        definition: WorkflowDefinition,
    ) {
        let rows = all_rows(&stores.db, run_id).await;
        let marked: Vec<_> = rows
            .iter()
            .filter(|r| r.name == "step_failed" && r.step_key.as_deref() == Some("build"))
            .filter(|r| r.payload[END_UNKNOWN_KEY] == json!(true))
            .collect();
        assert_eq!(marked.len(), 1, "{rows:?}");
        let failed = marked[0].clone();
        assert_eq!(failed.payload["attempts"], json!(attempts), "{failed:?}");
        let again = stores
            .engine(counts.spawner(false), 3)
            .drive(spec(run_id, definition), CancelToken::new())
            .await;
        assert_eq!(again.start, RunStart::NotStarted, "{:?}", again.result);
        assert!(
            matches!(
                &again.result,
                Err(EngineError::EndUnknown { step_key, event, .. })
                    if step_key.as_deref() == Some("build") && *event == failed.id
            ),
            "{:?}",
            again.result
        );
        assert_eq!(counts.starts(), 0, "no agent starts beside the open one");
    }

    /// A logged start of an agent of a type with no end and no cached result fails its step as
    /// an unknown end without calling the port, and the next drive is refused at the door.
    /// Fails without the open-start read in `run_leaf`: the drive starts an agent and completes.
    #[tokio::test]
    async fn an_open_start_of_an_agent_of_type_fails_its_step_and_refuses_the_next_drive() {
        let stores = SharedStores::new().await;
        let counts = OfTypeCounts::default();
        let run_id = "run-of-type-open";
        let mut legacy = typed_launch_definition(None, None, None, None);
        legacy.id = "wf-of-type".into();
        log_open_start(&stores, run_id, 0).await;
        let driven = stores
            .engine(counts.spawner(false), 3)
            .drive(spec(run_id, legacy.clone()), CancelToken::new())
            .await;
        assert_driven(&driven, RunStatus::Failed);
        assert_eq!(counts.starts(), 0);
        assert_unknown_end_then_refused(&stores, &counts, run_id, 1, legacy).await;
    }

    /// An open start whose result reached the cache (an engine stopped after the cache write and
    /// before `step_completed`) replays that result: nothing starts, the step completes cached,
    /// and the run is not refused after. Once the cache entry is gone the finished task is not
    /// run again: the step fails as a lost result, with no unknown-end mark. Fails if the
    /// open-start read runs before the cache lookup: the step fails as an unknown end and the
    /// third drive is refused. Fails if a cached `step_completed` closes no open attempt: the
    /// drive after the cache entry is removed fails the step as an unknown end. Fails if a
    /// completed step may start again on a cache miss: that drive starts a second agent.
    #[tokio::test]
    async fn an_open_start_with_a_cached_result_replays_it_and_starts_nothing() {
        let stores = SharedStores::new().await;
        let counts = OfTypeCounts::default();
        let run_id = "run-of-type-open-cached";
        // Another engine, over its own log and the same cache, writes the leaf's cache entry.
        let other_db = SettingsDb::open_in_memory()
            .await
            .expect("other settings db");
        let other = Engine::new(
            counts.spawner(false),
            stores.cache.clone(),
            Arc::new(EventEmitter::new(other_db, 4096)),
            2,
            RetryPolicy::none(),
        );
        let written = other
            .run(spec(run_id, of_type_def("wf-of-type")), CancelToken::new())
            .await
            .expect("the run that writes the cache");
        assert_eq!(written.status, RunStatus::Completed, "{written:?}");
        assert_eq!(counts.starts(), 1);
        log_open_start(&stores, run_id, 0).await;

        let driven = drive_of_type(&stores, &counts, run_id).await;
        assert_driven(&driven, RunStatus::Completed);
        assert_eq!(
            counts.starts(),
            1,
            "the cached result replays; no agent starts"
        );
        let rows = all_rows(&stores.db, run_id).await;
        let completed = row_for(&rows, "step_completed", "build");
        assert_eq!(completed.payload, json!({ "cached": true }));
        assert!(!rows.iter().any(|r| r.name == "step_failed"), "{rows:?}");

        let again = drive_of_type(&stores, &counts, run_id).await;
        assert_driven(&again, RunStatus::Completed);
        assert_eq!(counts.starts(), 1);

        // A miss after the replay (the entry gone): the finished task is not run again.
        std::fs::remove_dir_all(stores.cache.run_dir(run_id)).expect("remove the cache entry");
        let missed = drive_of_type(&stores, &counts, run_id).await;
        assert_driven(&missed, RunStatus::Failed);
        assert_eq!(counts.starts(), 1);
        let rows = all_rows(&stores.db, run_id).await;
        let failed = row_for(&rows, "step_failed", "build");
        assert_eq!(failed.payload[RESULT_LOST_KEY], json!(true), "{failed:?}");
        assert!(
            !rows
                .iter()
                .any(|r| r.payload.get(END_UNKNOWN_KEY).is_some()),
            "{rows:?}"
        );
    }

    /// A step that completed and whose cache entry is gone is not run again in that run: its
    /// task was done. Fails if a logged `step_completed` leaves the step free to start: the
    /// second drive starts a second agent and completes.
    #[tokio::test]
    async fn a_completed_agent_of_type_whose_result_is_gone_is_not_run_again() {
        let stores = SharedStores::new().await;
        let counts = OfTypeCounts::default();
        let run_id = "run-of-type-completed-gone";
        let first = drive_of_type(&stores, &counts, run_id).await;
        assert_driven(&first, RunStatus::Completed);
        assert_eq!(counts.starts(), 1);
        std::fs::remove_dir_all(stores.cache.run_dir(run_id)).expect("remove the cache entry");
        let again = drive_of_type(&stores, &counts, run_id).await;
        assert_driven(&again, RunStatus::Failed);
        assert_eq!(counts.starts(), 1);
        let rows = all_rows(&stores.db, run_id).await;
        let failed = row_for(&rows, "step_failed", "build");
        assert_eq!(failed.payload[RESULT_LOST_KEY], json!(true), "{failed:?}");
        assert!(
            !rows
                .iter()
                .any(|r| r.payload.get(END_UNKNOWN_KEY).is_some()),
            "{rows:?}"
        );
    }

    /// An `agent` step's unmatched `agent_spawned` carries no kind and opens nothing. Fails if
    /// the open-start read takes an unmarked `agent_spawned` as a start: the step fails as an
    /// unknown end and nothing starts.
    #[tokio::test]
    async fn a_route_steps_open_spawn_does_not_refuse_an_agent_of_type() {
        let stores = SharedStores::new().await;
        let counts = OfTypeCounts::default();
        let run_id = "run-of-type-route-open";
        let started = json!({ "attempt": 0 });
        log_step_event(&stores, run_id, EventName::StepStarted, "build", started).await;
        let spawned = json!({ "agent_type": "researcher" });
        log_step_event(&stores, run_id, EventName::AgentSpawned, "build", spawned).await;
        let driven = drive_of_type(&stores, &counts, run_id).await;
        assert_driven(&driven, RunStatus::Completed);
        assert_eq!(counts.starts(), 1);
    }

    /// The end of an earlier attempt does not close a later one: attempt 0 ended by the
    /// `step_retrying` that queued attempt 1, attempt 1 has no end, and a late `step_failed` of
    /// attempt 0 comes after attempt 1's start. Fails if ends are not matched by attempt (one
    /// open state per step, or any end closing every start): the late end closes attempt 1, and
    /// the drive starts an agent and completes.
    #[tokio::test]
    async fn an_earlier_attempts_end_does_not_close_a_later_open_start() {
        let stores = SharedStores::new().await;
        let counts = OfTypeCounts::default();
        let run_id = "run-of-type-open-retry";
        log_open_start(&stores, run_id, 0).await;
        let retrying = json!({ "attempt": 1 });
        log_step_event(&stores, run_id, EventName::StepRetrying, "build", retrying).await;
        log_open_start(&stores, run_id, 1).await;
        let late_end = json!({ "attempts": 1, "error": "attempt 0 failed" });
        log_step_event(&stores, run_id, EventName::StepFailed, "build", late_end).await;
        let driven = drive_of_type(&stores, &counts, run_id).await;
        assert_driven(&driven, RunStatus::Failed);
        assert_eq!(counts.starts(), 0);
        assert_unknown_end_then_refused(&stores, &counts, run_id, 2, of_type_def("wf-of-type"))
            .await;
    }

    /// Another step's events between this step's start and its end neither open nor end an
    /// attempt here: `build` attempt 0 starts, another step logs a marked `agent_spawned` of
    /// attempt 1 and a `step_completed` of attempt 0, then `build` attempt 0 ends cancelled, and
    /// the next drive starts `build`'s agent and completes. Fails if the read takes events of
    /// another step: the other step's spawn holds attempt 1 open, the step fails as an unknown
    /// end and nothing starts.
    #[tokio::test]
    async fn another_steps_events_between_a_start_and_its_end_do_not_count() {
        let stores = SharedStores::new().await;
        let counts = OfTypeCounts::default();
        let run_id = "run-of-type-other-step-between";
        log_open_start(&stores, run_id, 0).await;
        let kind = AGENT_OF_TYPE_KIND;
        let spawned = json!({ "agent_type": "researcher", "kind": kind, "attempt": 1 });
        log_step_event(&stores, run_id, EventName::AgentSpawned, "other", spawned).await;
        let done = json!({ "attempt": 0 });
        log_step_event(&stores, run_id, EventName::StepCompleted, "other", done).await;
        let cancelled = json!({ "attempts": 1, "cancelled": true, "error": "cancelled" });
        log_step_event(&stores, run_id, EventName::StepFailed, "build", cancelled).await;
        let driven = drive_of_type(&stores, &counts, run_id).await;
        assert_driven(&driven, RunStatus::Completed);
        assert_eq!(counts.starts(), 1);
    }

    /// A `step_started` of an agent of a type with no `agent_spawned` (a cancel before the port)
    /// opens nothing: the next drive starts the agent. Fails if a marked `step_started` opens
    /// an attempt: the step fails as an unknown end and nothing starts.
    #[tokio::test]
    async fn a_start_cancelled_before_the_port_does_not_refuse_the_next_drive() {
        let stores = SharedStores::new().await;
        let counts = OfTypeCounts::default();
        let run_id = "run-of-type-started-only";
        let started = json!({ "attempt": 0, "kind": AGENT_OF_TYPE_KIND });
        log_step_event(&stores, run_id, EventName::StepStarted, "build", started).await;
        let driven = drive_of_type(&stores, &counts, run_id).await;
        assert_driven(&driven, RunStatus::Completed);
        assert_eq!(counts.starts(), 1);
    }

    /// Its first `start_of_type` holds the run's only permit until the other step of `p` has
    /// logged its `step_started`, then cancels the run: that other step is cancelled while it
    /// waits for the permit, before its port is called.
    struct CancelBeforePortSpawner {
        events: Mutex<Option<tokio::sync::broadcast::Receiver<Event>>>,
        starts: Arc<AtomicUsize>,
    }

    impl AgentSpawner for CancelBeforePortSpawner {
        async fn spawn(
            &self,
            _req: AgentSpawnRequest,
            _cancel: CancelToken,
        ) -> Result<AgentOutcome, AgentSpawnError> {
            Err(AgentSpawnError::Failed(
                "this test has no route step".into(),
            ))
        }

        async fn start_of_type(
            &self,
            req: AgentSpawnRequest,
            cancel: CancelToken,
        ) -> Result<AgentOutcome, AgentSpawnError> {
            self.starts.fetch_add(1, Ordering::SeqCst);
            let events = self.events.lock().expect("events").take();
            if let Some(mut events) = events {
                let other = if req.step_key == "p/a" { "p/b" } else { "p/a" };
                let seen = async {
                    while let Ok(event) = events.recv().await {
                        let other_started = event.name == EventName::StepStarted
                            && event.step_key.as_deref() == Some(other);
                        if other_started {
                            break;
                        }
                    }
                };
                // Bounded: a step_started that never comes still cancels, and the asserts
                // catch it.
                let _ = tokio::time::timeout(Duration::from_secs(10), seen).await;
                cancel.cancel();
            }
            Err(AgentSpawnError::Failed("reaped on cancel".into()))
        }
    }

    /// Gives a cache folder back its write permission when dropped, so a failed assert does not
    /// leave a read-only folder behind for the temporary folder's removal.
    #[cfg(unix)]
    struct Writable(std::path::PathBuf);

    #[cfg(unix)]
    impl Drop for Writable {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700));
        }
    }

    /// The agent's end is proven but its result cannot be written: the step fails for good in
    /// this run with the result-lost mark. Once the fault clears, each later drive of the same run
    /// is started, fails the step with that mark and starts no agent; no step carries the
    /// unknown-end mark. Another run of the same definition starts its own agent. Fails without
    /// the mark: the second drive starts the agent again. Fails without the `step_failed` in
    /// `end_after_failed_write`: the attempt stays open and the second drive is refused.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_proven_end_whose_result_cannot_be_written_fails_its_run_for_good() {
        use std::os::unix::fs::PermissionsExt;
        let stores = SharedStores::new().await;
        let counts = OfTypeCounts::default();
        let run_id = "run-of-type-unwritable";
        let dir = stores.cache.run_dir(run_id);
        std::fs::create_dir_all(&dir).expect("run dir");
        let writable = Writable(dir.clone());
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500))
            .expect("read-only run dir");
        let first = stores
            .engine(counts.spawner(false), 0)
            .run(spec(run_id, of_type_def("wf-of-type")), CancelToken::new())
            .await;
        drop(writable);
        assert!(matches!(first, Err(EngineError::Cache { .. })), "{first:?}");
        assert_eq!(counts.starts(), 1);
        let rows = all_rows(&stores.db, run_id).await;
        let failed = row_for(&rows, "step_failed", "build");
        assert_eq!(failed.payload["attempts"], json!(1), "{failed:?}");
        assert_eq!(failed.payload[RESULT_LOST_KEY], json!(true), "{failed:?}");
        assert_eq!(failed.payload.get(END_UNKNOWN_KEY), None, "{failed:?}");

        for drive in 2..=3 {
            let again = drive_of_type(&stores, &counts, run_id).await;
            assert_driven(&again, RunStatus::Failed);
            let error = again.result.as_ref().ok().and_then(|r| r.error.clone());
            let error = error.expect("failure detail");
            assert!(
                error.contains("could not be saved"),
                "drive {drive}: {error}"
            );
            assert_eq!(counts.starts(), 1, "drive {drive} starts no agent");
            let rows = all_rows(&stores.db, run_id).await;
            let failed: Vec<_> = rows
                .iter()
                .filter(|r| r.name == "step_failed" && r.step_key.as_deref() == Some("build"))
                .collect();
            assert_eq!(failed.len(), drive, "{rows:?}");
            for row in &failed {
                assert_eq!(row.payload[RESULT_LOST_KEY], json!(true), "{row:?}");
                assert_eq!(row.payload["attempts"], json!(1), "{row:?}");
            }
            assert!(
                !rows
                    .iter()
                    .any(|r| r.payload.get(END_UNKNOWN_KEY).is_some()),
                "{rows:?}"
            );
        }

        let other = drive_of_type(&stores, &counts, "run-of-type-unwritable-other").await;
        assert_driven(&other, RunStatus::Completed);
        assert_eq!(counts.starts(), 2, "another run starts its own agent");
    }

    /// A spawner that does not override `start_of_type` refuses the step before anything
    /// starts, and that refusal is never retried. The route step before it still ran, and the
    /// logged `step_failed` ends the step, so a later drive is not refused. Fails if the refusal
    /// is retried (`step_retrying` appears), if it carries the unknown-end mark, or if the step
    /// is sent to `spawn` (a third request reaches the route).
    #[tokio::test]
    async fn a_spawner_that_starts_no_agent_of_a_type_refuses_the_step_once() {
        let stores = SharedStores::new().await;
        let run_id = "run-of-type-default";
        let d = || {
            def(
                "wf-of-type-default",
                Graph {
                    nodes: vec![Node::Pipeline {
                        id: "p".into(),
                        body: Graph {
                            nodes: vec![
                                agent("route", "enrichment", Inputs::new()),
                                of_type("build", "builder"),
                            ],
                            edges: vec![],
                        },
                    }],
                    edges: vec![],
                },
            )
        };
        let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
        let received = fake.received.clone();
        let report = stores
            .engine(fake, 3)
            .run(spec(run_id, d()), CancelToken::new())
            .await
            .expect("drive");
        assert_eq!(report.status, RunStatus::Failed, "{report:?}");
        let error = report.error.expect("failure detail");
        assert!(error.contains("not startable"), "{error}");
        assert_eq!(
            OfTypeCounts::keys(&received),
            ["p/route"],
            "only the route step reaches spawn"
        );
        let rows = all_rows(&stores.db, run_id).await;
        assert!(!rows.iter().any(|r| r.name == "step_retrying"), "{rows:?}");
        let failed = row_for(&rows, "step_failed", "p/build");
        assert_eq!(failed.payload["attempts"], json!(1));
        assert_eq!(failed.payload.get("end_unknown"), None);

        let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
        let again = stores
            .engine(fake, 0)
            .drive(spec(run_id, d()), CancelToken::new())
            .await;
        assert!(
            matches!(again.start, RunStart::Started(_)),
            "{:?}",
            again.result
        );
    }

    /// A route named like the step's agent type is never asked to start that step. Fails if an
    /// `agent_of_type` step goes to `spawn`: `p/build` appears among the route's requests.
    #[tokio::test]
    async fn an_agent_of_type_step_never_calls_a_route_of_the_same_name() {
        let stores = SharedStores::new().await;
        let counts = OfTypeCounts::default();
        let d = def(
            "wf-of-type-route",
            Graph {
                nodes: vec![Node::Pipeline {
                    id: "p".into(),
                    body: Graph {
                        nodes: vec![
                            agent("route", "researcher", Inputs::new()),
                            of_type("build", "researcher"),
                        ],
                        edges: vec![],
                    },
                }],
                edges: vec![],
            },
        );
        let report = stores
            .engine(counts.spawner(false), 0)
            .run(spec("run-of-type-route", d), CancelToken::new())
            .await
            .expect("drive");
        assert_eq!(report.status, RunStatus::Completed, "{report:?}");
        assert_eq!(OfTypeCounts::keys(&counts.spawned), ["p/route"]);
        assert_eq!(OfTypeCounts::keys(&counts.started), ["p/build"]);
    }

    /// Its `start_of_type` runs until the run is cancelled; its `spawn` fails once that agent
    /// runs, so the failure cancels the run while the agent of a type is in flight.
    struct SiblingFailSpawner {
        running: Arc<tokio::sync::Notify>,
        starts: Arc<AtomicUsize>,
    }

    impl AgentSpawner for SiblingFailSpawner {
        async fn spawn(
            &self,
            _req: AgentSpawnRequest,
            _cancel: CancelToken,
        ) -> Result<AgentOutcome, AgentSpawnError> {
            // Bounded: a start that never comes still fails the route, and the asserts catch it.
            let _ = tokio::time::timeout(Duration::from_secs(10), self.running.notified()).await;
            Err(AgentSpawnError::Failed("the route failed".into()))
        }

        async fn start_of_type(
            &self,
            _req: AgentSpawnRequest,
            cancel: CancelToken,
        ) -> Result<AgentOutcome, AgentSpawnError> {
            self.starts.fetch_add(1, Ordering::SeqCst);
            self.running.notify_one();
            let _ = tokio::time::timeout(Duration::from_secs(10), cancel.cancelled()).await;
            Err(AgentSpawnError::Failed("reaped on cancel".into()))
        }
    }

    // ---- W5-fix / AC4 (real kill): re-exec self as a child, SIGKILL it mid-run
    // after early steps fsync, then resume EXACTLY the remaining steps ----

    /// Child-role spawner: early steps return at once (the engine fsync-caches
    /// them); `s2` parks forever so the parent can SIGKILL the child while s0,s1
    /// are already durable. Pure in-process — a SIGKILL orphans no grandchild.
    struct BlockingChildSpawner;

    impl AgentSpawner for BlockingChildSpawner {
        async fn spawn(
            &self,
            req: AgentSpawnRequest,
            _cancel: CancelToken,
        ) -> Result<AgentOutcome, AgentSpawnError> {
            if req.step_key == "s2" {
                // Park until the parent kills us; s0,s1 are already fsync'd.
                std::future::pending::<()>().await;
            }
            Ok(AgentOutcome {
                output: json!({ "v": 1 }),
                audit_run_id: None,
            })
        }
    }

    /// Count completed `*.json` cache entries under `base` (the `.json.tmp`
    /// write-ahead files are excluded, so this never counts a half-written step).
    fn count_cache_files(base: &Path) -> usize {
        fn rec(dir: &Path, n: &mut usize) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    rec(&p, n);
                } else if p.extension().is_some_and(|x| x == "json") {
                    *n += 1;
                }
            }
        }
        let mut n = 0;
        rec(base, &mut n);
        n
    }

    /// Child-role spawner for the conditional crash test: parks on the
    /// arm-body-prefixed `c/s2` (the conditional wraps the chain).
    struct CondBlockingChildSpawner;

    impl AgentSpawner for CondBlockingChildSpawner {
        async fn spawn(
            &self,
            req: AgentSpawnRequest,
            _cancel: CancelToken,
        ) -> Result<AgentOutcome, AgentSpawnError> {
            if req.step_key == "c/s2" {
                std::future::pending::<()>().await;
            }
            Ok(AgentOutcome {
                output: json!({ "v": 1 }),
                audit_run_id: None,
            })
        }
    }

    /// A conditional whose FIRST arm (`predicate = "true"`) wraps the 4-chain body,
    /// plus a default arm. Steps run as `c/s0..c/s3`.
    fn cond_chain_def() -> WorkflowDefinition {
        let body = chain_def(4).graph;
        def(
            "wf-cond-crash",
            Graph {
                nodes: vec![Node::Conditional {
                    id: "c".into(),
                    inputs: Inputs::new(),
                    arms: vec![
                        Arm {
                            predicate: Some("true".into()),
                            hook_kind: None,
                            body,
                        },
                        Arm {
                            predicate: None,
                            hook_kind: None,
                            body: Graph {
                                nodes: vec![],
                                edges: vec![],
                            },
                        },
                    ],
                }],
                edges: vec![],
            },
        )
    }

    // ---- Every activation durably records the event that caused it ----

    /// The rows one run emitted after `after`, read back from settings.db itself.
    async fn rows_after(
        db: &SettingsDb,
        after: &EventId,
        run_id: &str,
    ) -> Vec<hylla_settings::EventRow> {
        db.events_after(Some(after.as_str()), Some(run_id), None)
            .await
            .expect("read back")
            .items
    }

    /// The one row named `name` for step `step`.
    fn row_for<'a>(
        rows: &'a [hylla_settings::EventRow],
        name: &str,
        step: &str,
    ) -> &'a hylla_settings::EventRow {
        let mut hits = rows
            .iter()
            .filter(|r| r.name == name && r.step_key.as_deref() == Some(step));
        let hit = hits
            .next()
            .unwrap_or_else(|| panic!("no {name} row for {step}"));
        assert!(hits.next().is_none(), "more than one {name} row for {step}");
        hit
    }

    /// A run over `chain_def(3)` whose `s1` fails, then an answer and an
    /// unrelated event logged between the answer and the resume. Returns the
    /// db, the answer, the neighbour, and the resumed run's rows.
    async fn fail_answer_neighbour_resume(
        run_id: &str,
    ) -> (SettingsDb, Event, Event, Vec<hylla_settings::EventRow>) {
        let db = SettingsDb::open_in_memory().await.expect("settings db");
        let emitter = Arc::new(EventEmitter::new(db.clone(), 4096));
        let (_tmp, cache) = cache_dir();

        let failing = FakeHarness::new(|req| {
            if req.step_key == "s1" {
                Behavior::Fail
            } else {
                Behavior::Ok(json!({ "v": 1 }), 0)
            }
        });
        let first = Engine::new(
            failing,
            cache.clone(),
            emitter.clone(),
            4,
            RetryPolicy::none(),
        )
        .run(spec(run_id, chain_def(3)), CancelToken::new())
        .await
        .expect("first run");
        assert_eq!(first.status, RunStatus::Failed);

        let answer = emitter
            .emit(
                EventName::HumanGateResumed,
                Some(run_id.into()),
                Some("wf-chain".into()),
                Some("s1".into()),
                json!({ "answer": "approve" }),
            )
            .await
            .expect("answer");
        let neighbour = emitter
            .emit(
                EventName::AuditDiscrepancy,
                Some(run_id.into()),
                None,
                None,
                json!({}),
            )
            .await
            .expect("neighbour");

        let healthy = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
        let resumed = Engine::new(healthy, cache, emitter, 4, RetryPolicy::none())
            .run(
                spec(run_id, chain_def(3)).resumed_by(answer.id.clone()),
                CancelToken::new(),
            )
            .await
            .expect("resumed run");
        assert_eq!(resumed.status, RunStatus::Completed);

        let rows = rows_after(&db, &neighbour.id, run_id).await;
        (db, answer, neighbour, rows)
    }

    // ---- A declared human gate suspends, survives a restart,
    // and resumes on an answer or its declared expiry ----

    /// A gate clock that moves only when a test advances it.
    struct FakeClock(Arc<std::sync::atomic::AtomicI64>);

    impl FakeClock {
        fn new() -> Self {
            Self(Arc::new(std::sync::atomic::AtomicI64::new(
                1_700_000_000_000,
            )))
        }

        fn clock(&self) -> Clock {
            let now = Arc::clone(&self.0);
            Arc::new(move || now.load(Ordering::SeqCst))
        }

        fn advance(&self, ms: i64) {
            self.0.fetch_add(ms, Ordering::SeqCst);
        }
    }

    /// `s0 → ask(gated) → next`, where `next` reads the gate's answer as a
    /// declared input. `fallback` is the dormant expiry handler when `expiry`
    /// names it.
    fn gate_def(timeout_ms: u64, expiry: GateExpiry) -> WorkflowDefinition {
        let mut nodes = vec![
            agent("s0", "enrichment", Inputs::new()),
            Node::Agent {
                id: "ask".into(),
                agent_type: "enrichment".into(),
                prompt: PromptKey::new("g", "enrichment", "act"),
                inputs: BTreeMap::from([("prev".to_string(), sel("s0", Some("v")))]),
                for_each: None,
                gate: Some(Gate {
                    recipient: Some("developer".into()),
                    timeout_ms: Some(timeout_ms),
                    on_expiry: Some(expiry.clone()),
                }),
            },
            agent(
                "next",
                "enrichment",
                BTreeMap::from([("answer".to_string(), sel("ask", Some("answer")))]),
            ),
        ];
        if let GateExpiry::Step(target) = &expiry {
            nodes.push(agent(target, "enrichment", Inputs::new()));
        }
        let edges = vec![
            Edge {
                from: "s0".into(),
                to: "ask".into(),
            },
            Edge {
                from: "ask".into(),
                to: "next".into(),
            },
        ];
        def("wf-gate", Graph { nodes, edges })
    }

    async fn all_rows(db: &SettingsDb, run_id: &str) -> Vec<hylla_settings::EventRow> {
        db.events_after(None, Some(run_id), None)
            .await
            .expect("read back")
            .items
    }

    /// A drive whose `run_started` append fails cannot say whether the log holds it, and says
    /// exactly that; a drive refused before the append says it never started.
    #[tokio::test]
    async fn a_drive_says_when_it_cannot_tell_whether_it_started() {
        let db = SettingsDb::open_in_memory().await.expect("settings db");
        let emitter = Arc::new(EventEmitter::new(db.clone(), 4096));
        let (_tmp, cache) = cache_dir();
        let definition = gate_def(600_000, GateExpiry::Fail);
        let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
        let spawns = fake.spawns.clone();
        let engine = Engine::new(fake, cache, emitter, 4, RetryPolicy::none());

        // The store refuses a cause that is not in the log, so the append fails.
        let unlogged = spec("run-start-unknown", definition.clone())
            .resumed_by(EventId("0000-not-in-the-log".to_owned()));
        let driven = engine.drive(unlogged, CancelToken::new()).await;
        assert_eq!(driven.start, RunStart::Unknown);
        assert!(driven.result.is_err(), "{:?}", driven.result);
        assert_eq!(spawns.load(Ordering::SeqCst), 0, "nothing ran");

        let refused = engine
            .drive_resume(
                spec("run-never-suspended", definition),
                "ask",
                json!("an answer to no gate"),
                CancelToken::new(),
            )
            .await;
        assert_eq!(refused.start, RunStart::NotStarted);
        assert!(
            matches!(refused.result, Err(EngineError::GateNotWaiting { .. })),
            "{:?}",
            refused.result
        );
    }

    // ---- A definition-supplied subscriber ----

    /// `s0` plus a DORMANT `handler` no edge touches. The only thing that can
    /// start `handler` is a subscription match, so its presence in the log is
    /// evidence the subscriber matched — never evidence the scheduler ran it.
    fn sub_def(on: &[&str]) -> WorkflowDefinition {
        let mut d = def(
            "wf-sub",
            Graph {
                nodes: vec![
                    agent("s0", "enrichment", Inputs::new()),
                    agent("handler", "enrichment", Inputs::new()),
                ],
                edges: vec![],
            },
        );
        d.subscriptions = vec![Subscription {
            id: "on-answer".into(),
            on: on.iter().map(|s| (*s).to_string()).collect(),
            activate: "handler".into(),
        }];
        d
    }

    fn ok_engine(emitter: Arc<EventEmitter>, cache: StepCache) -> Engine<FakeHarness> {
        Engine::new(
            FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0)),
            cache,
            emitter,
            4,
            RetryPolicy::none(),
        )
    }

    /// An undeclared event name is refused LOUDLY, naming the subscription and
    /// the name, BEFORE the run starts — so nothing reaches the log.
    #[tokio::test]
    async fn a_subscription_on_an_undeclared_event_refuses_the_run() {
        let db = SettingsDb::open_in_memory().await.expect("settings db");
        let emitter = Arc::new(EventEmitter::new(db.clone(), 4096));
        let (_tmp, cache) = cache_dir();

        let err = ok_engine(emitter, cache)
            .run(
                spec("run-undeclared", sub_def(&["qa_failed_repeatedly"])),
                CancelToken::new(),
            )
            .await
            .expect_err("an undeclared name must refuse the run");
        assert!(
            matches!(
                &err,
                EngineError::UndeclaredSubscriptionEvent { subscription, event }
                    if subscription == "on-answer" && event == "qa_failed_repeatedly"
            ),
            "{err:?}"
        );
        assert!(
            db.events_after(None, Some("run-undeclared"), None)
                .await
                .expect("read back")
                .items
                .is_empty(),
            "a refused run must log nothing, not even run_started"
        );
    }

    /// Many writers of ONE cache entry at once all succeed and leave exactly
    /// the entry behind: no writer's temp file is another writer's.
    #[tokio::test]
    async fn concurrent_puts_of_one_entry_all_succeed() {
        let (tmp, cache) = cache_dir();
        let result = StepResult {
            output: json!({ "v": 1 }),
            hook_seed: None,
        };
        let mut set = JoinSet::new();
        for _ in 0..64 {
            let cache = cache.clone();
            let result = result.clone();
            set.spawn(async move { cache.put("run-race", "s", 7, &result).await });
        }
        while let Some(joined) = set.join_next().await {
            joined
                .expect("task")
                .expect("every concurrent put succeeds");
        }
        assert_eq!(
            cache.get("run-race", "s", 7).await.expect("get"),
            Some(result)
        );
        let run_dir = cache.run_dir("run-race");
        let left: Vec<_> = std::fs::read_dir(&run_dir)
            .expect("run dir")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(
            left.len(),
            1,
            "only the entry remains, no temp file: {left:?}"
        );
        assert_eq!(count_cache_files(&tmp.0), 1);
    }

    /// A kind named on an arm with NO predicate would never run: refused at
    /// the door, naming the arm and the kind, with zero steps spawned.
    #[tokio::test]
    async fn an_arm_hook_kind_without_predicate_refuses_the_run() {
        let (_tmp, cache) = cache_dir();
        let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
        let keys_src = fake.received.clone();
        let mut d = cond_def(
            Inputs::new(),
            vec![
                arm(Some("true"), "t"),
                Arm {
                    hook_kind: Some("gate_check".into()),
                    ..arm(None, "d")
                },
            ],
        );
        d.hook_kinds = vec![HookKindDecl::new("gate_check", &[JsonShape::Boolean])];
        let engine = Engine::new(fake, cache, emitter().await, 4, RetryPolicy::none());
        let err = engine
            .run(seeded_spec("r", d, 1), CancelToken::new())
            .await
            .expect_err("a kind with no predicate must refuse the run");
        assert!(
            matches!(err, EngineError::ArmHookKindWithoutPredicate { ref node_id, arm_index, ref kind }
                if node_id == "c" && arm_index == 1 && kind == "gate_check"),
            "got {err:?}"
        );
        assert!(keys_src.lock().unwrap().is_empty(), "no step may spawn");
    }

    /// A conditional whose first arm names an undeclared kind, wrapped in the
    /// given container.
    fn undeclared_kind_inside(wrap: impl FnOnce(Graph) -> Node) -> WorkflowDefinition {
        let inner = Node::Conditional {
            id: "c".into(),
            inputs: Inputs::new(),
            arms: vec![
                Arm {
                    predicate: Some("true".into()),
                    hook_kind: Some("gate_check".into()),
                    ..arm(None, "t")
                },
                arm(None, "d"),
            ],
        };
        def(
            "wf-nested",
            Graph {
                nodes: vec![wrap(Graph {
                    nodes: vec![inner],
                    edges: vec![],
                })],
                edges: vec![],
            },
        )
    }

    async fn refuses_undeclared_kind(d: WorkflowDefinition) {
        let (_tmp, cache) = cache_dir();
        let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
        let keys_src = fake.received.clone();
        let engine = Engine::new(fake, cache, emitter().await, 4, RetryPolicy::none());
        let err = engine
            .run(seeded_spec("r", d, 1), CancelToken::new())
            .await
            .expect_err("a nested undeclared kind must refuse the run");
        assert!(
            matches!(err, EngineError::HookKinds(HookKindError::Unknown { ref name, .. })
                if name == "gate_check"),
            "got {err:?}"
        );
        assert!(keys_src.lock().unwrap().is_empty(), "no step may spawn");
    }

    /// The door descends into a `pipeline` body.
    #[tokio::test]
    async fn nested_in_pipeline_arm_hook_kind_refused() {
        refuses_undeclared_kind(undeclared_kind_inside(|body| Node::Pipeline {
            id: "p".into(),
            body,
        }))
        .await;
    }

    /// The door descends into a `loop` body.
    #[tokio::test]
    async fn nested_in_loop_arm_hook_kind_refused() {
        refuses_undeclared_kind(undeclared_kind_inside(|body| Node::Loop {
            id: "l".into(),
            body,
            max_iterations: Some(1),
        }))
        .await;
    }

    mod real_wait {
        use super::*;

        // ---- AC1: fan-out ordering + concurrency cap with held steps ----

        #[tokio::test]
        async fn ac1_fanout_is_bounded_by_max_concurrency() {
            // Root graph = 5 INDEPENDENT agent nodes (no edges) → all ready at once.
            let nodes: Vec<Node> = (0..5)
                .map(|i| agent(&format!("f{i}"), "enrichment", Inputs::new()))
                .collect();
            let d = def(
                "wf-fanout",
                Graph {
                    nodes,
                    edges: vec![],
                },
            );

            // Every step is held until the test releases it, so the two steps the cap admits are
            // in flight together on any machine.
            let hold = Hold::new();
            let held = hold.clone();
            let fake = FakeHarness::new(move |_| Behavior::Held(json!({ "v": 1 }), held.clone()));
            let spawns = fake.spawns.clone();
            let max_live = fake.max_live.clone();

            let (_tmp, cache) = cache_dir();
            let emitter = emitter().await;
            let mut live = emitter.subscribe();
            let engine = Engine::new(fake, cache, emitter, 2, RetryPolicy::none());
            let run = engine.run(spec("run-fanout", d), CancelToken::new());
            let drive = async {
                // Two steps are held and all five have started: the other three wait on the cap
                // while the first two cannot end.
                hold.started(2).await;
                await_events(&mut live, EventName::StepStarted, 5).await;
                hold.release(5);
            };
            let (report, ()) = tokio::join!(run, drive);
            let report = report.expect("run");

            assert_eq!(report.status, RunStatus::Completed);
            assert_eq!(spawns.load(Ordering::SeqCst), 5, "every step spawned once");
            let peak = max_live.load(Ordering::SeqCst);
            assert!(peak <= 2, "concurrency cap breached: peak {peak} > 2");
            assert!(peak >= 2, "fan-out never overlapped: peak {peak} < 2");
        }

        #[tokio::test]
        async fn cancel_stops_the_run() {
            // Four held steps; cancel while all four are in flight → the run reports Cancelled and
            // drains (join-all-only, no orphaned tasks). A held step ends only on the cancel.
            let (_tmp, cache) = cache_dir();
            let nodes: Vec<Node> = (0..4)
                .map(|i| agent(&format!("s{i}"), "enrichment", Inputs::new()))
                .collect();
            let d = def(
                "wf-cancel",
                Graph {
                    nodes,
                    edges: vec![],
                },
            );
            let hold = Hold::new();
            let held = hold.clone();
            let fake = FakeHarness::new(move |_| Behavior::Held(json!({ "v": 1 }), held.clone()));
            let spawns = fake.spawns.clone();
            let live = fake.live.clone();
            let engine = Engine::new(fake, cache, emitter().await, 4, RetryPolicy::none());
            let cancel = CancelToken::new();
            let run = engine.run(spec("run-cancel", d), cancel.clone());
            let drive = async {
                hold.started(4).await;
                cancel.cancel();
            };
            let (r, ()) = tokio::join!(run, drive);
            assert_eq!(r.expect("run").status, RunStatus::Cancelled);
            assert_eq!(spawns.load(Ordering::SeqCst), 4, "every step was in flight");
            assert_eq!(
                live.load(Ordering::SeqCst),
                0,
                "every in-flight step returned before the run did"
            );
        }

        // ---- W5-fix: a step QUEUED on a full semaphore when cancel fires must not
        // wake, take the freed permit, and spawn its agent (post-cancel spawn) ----

        #[tokio::test]
        async fn cancel_while_queued_on_permit_never_spawns() {
            // cap=1 + two held steps: one holds the only permit + runs, the other
            // BLOCKS on `acquire_owned`. Cancel once both have started; the held step
            // ends only on that cancel, so its permit frees after it. The queued step
            // must abort WITHOUT spawning — pre-fix it woke on the freed permit and
            // launched a real agent AFTER cancel (spends tokens + writes audit rows).
            let (_tmp, cache) = cache_dir();
            let db = SettingsDb::open_in_memory().await.expect("db");
            let emitter = Arc::new(EventEmitter::new(db, 4096));
            let d = def(
                "wf-cancel-permit",
                Graph {
                    nodes: vec![
                        agent("s0", "enrichment", Inputs::new()),
                        agent("s1", "enrichment", Inputs::new()),
                    ],
                    edges: vec![],
                },
            );
            let hold = Hold::new();
            let held = hold.clone();
            let fake = FakeHarness::new(move |_| Behavior::Held(json!({ "v": 1 }), held.clone()));
            let spawns = fake.spawns.clone();
            let mut live = emitter.subscribe();
            let engine = Engine::new(fake, cache, emitter.clone(), 1, RetryPolicy::none());
            let cancel = CancelToken::new();
            let run = engine.run(spec("run-cancel-permit", d), cancel.clone());
            let drive = async {
                hold.started(1).await;
                await_events(&mut live, EventName::StepStarted, 2).await;
                cancel.cancel();
            };
            let (r, ()) = tokio::join!(run, drive);
            let r = r.expect("run");
            assert_eq!(r.status, RunStatus::Cancelled);
            // Exactly ONE step ever reached the spawner (the permit holder); the
            // queued sibling never spawned post-cancel.
            assert_eq!(
                spawns.load(Ordering::SeqCst),
                1,
                "a step queued on the permit must not spawn after cancel"
            );

            // Durable-log proof: exactly one `agent_spawned`, and none AFTER the
            // terminal `run_cancelled`.
            let evs = emitter
                .events_after(Some("0"), Some("run-cancel-permit"), None)
                .await
                .expect("evs");
            let spawned_idxs: Vec<usize> = evs
                .items
                .iter()
                .enumerate()
                .filter(|(_, e)| e.name == EventName::AgentSpawned)
                .map(|(i, _)| i)
                .collect();
            assert_eq!(
                spawned_idxs.len(),
                1,
                "exactly one agent_spawned in the durable log"
            );
            let cancelled_at = evs
                .items
                .iter()
                .position(|e| e.name == EventName::RunCancelled)
                .expect("run_cancelled emitted");
            assert!(
                spawned_idxs.iter().all(|&i| i < cancelled_at),
                "no agent_spawned after run_cancelled"
            );
        }

        #[tokio::test]
        async fn recovery_after_an_interrupted_typed_start_reports_unknown_without_restarting() {
            use tokio::sync::{mpsc, oneshot};
            use tokio::time::timeout;

            struct InterruptedStart {
                counts: OfTypeCounts,
                calls: mpsc::UnboundedSender<oneshot::Sender<AgentOutcome>>,
            }

            impl AgentSpawner for InterruptedStart {
                async fn spawn(
                    &self,
                    _: AgentSpawnRequest,
                    _: CancelToken,
                ) -> Result<AgentOutcome, AgentSpawnError> {
                    panic!("typed step called the route spawner")
                }

                async fn start_of_type(
                    &self,
                    _: AgentSpawnRequest,
                    _: CancelToken,
                ) -> Result<AgentOutcome, AgentSpawnError> {
                    self.counts.starts.fetch_add(1, Ordering::SeqCst);
                    let (reply, result) = oneshot::channel();
                    self.calls.send(reply).expect("observer still present");
                    Ok(result.await.expect("no result before interruption"))
                }
            }

            let stores = SharedStores::new().await;
            let counts = OfTypeCounts::default();
            let run_id = "run-interrupted-typed-start";
            let (calls, mut observed) = mpsc::unbounded_channel();
            let limit = Duration::from_secs(10);
            let mut reply = {
                let spawner = InterruptedStart {
                    counts: counts.clone(),
                    calls,
                };
                let engine = stores.engine(spawner, 0);
                let drive =
                    engine.drive(spec(run_id, of_type_def("wf-of-type")), CancelToken::new());
                tokio::select! {
                    driven = drive => panic!("first drive returned before interruption: {:?}", driven.result),
                    call = timeout(limit, observed.recv()) => call.expect("typed start timed out").expect("typed start"),
                }
            };
            // Dropping the drive aborts its JoinSet. Wait for the leaf to drop its result receiver
            // before recovery, so the first engine cannot still finish the step.
            timeout(limit, reply.closed()).await.expect("leaf stopped");

            let recovered = timeout(limit, drive_of_type(&stores, &counts, run_id))
                .await
                .expect("recovery returned");
            assert_eq!(counts.starts(), 1, "recovery started a second agent");
            assert_eq!(counts.spawns(), 0, "recovery called the route spawner");
            assert_driven(&recovered, RunStatus::Failed);
            let rows = all_rows(&stores.db, run_id).await;
            let failed = row_for(&rows, "step_failed", "build");
            assert_eq!(failed.payload[END_UNKNOWN_KEY], json!(true), "{failed:?}");
        }

        /// A run cancelled while an agent of a type waits for its permit leaves that step started
        /// with no `agent_spawned`, and a second drive of the run is not refused for it: both steps
        /// start again. Fails if a cancel before the port leaves an open attempt: the second drive
        /// fails that step as an unknown end.
        #[tokio::test]
        async fn a_run_cancelled_before_the_port_can_be_driven_again() {
            let stores = SharedStores::new().await;
            let run_id = "run-of-type-cancel-before-port";
            let d = || {
                def(
                    "wf-of-type",
                    Graph {
                        nodes: vec![Node::Parallel {
                            id: "p".into(),
                            body: Graph {
                                nodes: vec![of_type("a", "builder"), of_type("b", "builder")],
                                edges: vec![],
                            },
                        }],
                        edges: vec![],
                    },
                )
            };
            let starts = Arc::new(AtomicUsize::new(0));
            let spawner = CancelBeforePortSpawner {
                events: Mutex::new(Some(stores.emitter.subscribe())),
                starts: starts.clone(),
            };
            let one_permit = Engine::new(
                spawner,
                stores.cache.clone(),
                stores.emitter.clone(),
                1,
                RetryPolicy::none(),
            );
            let first = one_permit
                .run(spec(run_id, d()), CancelToken::new())
                .await
                .expect("first drive");
            assert_eq!(first.status, RunStatus::Cancelled, "{first:?}");
            assert_eq!(starts.load(Ordering::SeqCst), 1, "one port call only");
            let rows = all_rows(&stores.db, run_id).await;
            let spawned: Vec<_> = rows.iter().filter(|r| r.name == "agent_spawned").collect();
            assert_eq!(spawned.len(), 1, "{rows:?}");
            let ran = spawned[0].step_key.as_deref().expect("step key");
            let waited = if ran == "p/a" { "p/b" } else { "p/a" };
            let started = row_for(&rows, "step_started", waited);
            assert_eq!(started.payload["kind"], json!(AGENT_OF_TYPE_KIND));
            assert_eq!(
                row_for(&rows, "step_failed", ran).payload["cancelled"],
                json!(true)
            );

            let counts = OfTypeCounts::default();
            let again = stores
                .engine(counts.spawner(false), 0)
                .drive(spec(run_id, d()), CancelToken::new())
                .await;
            assert_driven(&again, RunStatus::Completed);
            assert_eq!(counts.starts(), 2, "both steps start again");
        }

        /// A sibling's failure cancels an agent of a type in flight. Its port returned, so its end
        /// is known and logged, and the run can be driven again. Fails without the `step_failed` on
        /// the cancelled path: the attempt of `p/build` stays open, and the next drive fails that
        /// step as an unknown end and starts nothing.
        #[tokio::test]
        async fn a_cancelled_agent_of_type_logs_its_end_and_the_run_can_be_driven_again() {
            let stores = SharedStores::new().await;
            let run_id = "run-of-type-sibling-fails";
            let d = || {
                def(
                    "wf-of-type-sibling",
                    Graph {
                        nodes: vec![Node::Parallel {
                            id: "p".into(),
                            body: Graph {
                                nodes: vec![
                                    agent("route", "enrichment", Inputs::new()),
                                    of_type("build", "builder"),
                                ],
                                edges: vec![],
                            },
                        }],
                        edges: vec![],
                    },
                )
            };
            let starts = Arc::new(AtomicUsize::new(0));
            let spawner = SiblingFailSpawner {
                running: Arc::new(tokio::sync::Notify::new()),
                starts: starts.clone(),
            };
            let report = stores
                .engine(spawner, 0)
                .run(spec(run_id, d()), CancelToken::new())
                .await
                .expect("first drive");
            assert_eq!(report.status, RunStatus::Failed, "{report:?}");
            assert_eq!(starts.load(Ordering::SeqCst), 1);
            let rows = all_rows(&stores.db, run_id).await;
            let failed = row_for(&rows, "step_failed", "p/build");
            assert_eq!(failed.payload["cancelled"], json!(true));
            assert_eq!(failed.payload.get(END_UNKNOWN_KEY), None);

            let counts = OfTypeCounts::default();
            let again = stores
                .engine(counts.spawner(false), 0)
                .drive(spec(run_id, d()), CancelToken::new())
                .await;
            assert!(
                matches!(again.start, RunStart::Started(_)),
                "{:?}",
                again.result
            );
            assert_eq!(
                counts.starts(),
                1,
                "the known end lets the step start again"
            );
        }
    }

    mod real_program {
        use super::*;

        /// Each spawn request carries the prompt key ITS step declared — including a
        /// step nested in a container — never a sibling's and never none.
        #[tokio::test]
        async fn each_spawn_request_carries_its_own_steps_declared_prompt_key() {
            let d = def(
                "wf-prompt",
                Graph {
                    nodes: vec![
                        agent("top", "enrichment", Inputs::new()),
                        Node::Pipeline {
                            id: "pipe".into(),
                            body: Graph {
                                nodes: vec![agent("inner", "critic", Inputs::new())],
                                edges: vec![],
                            },
                        },
                    ],
                    edges: vec![],
                },
            );
            let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
            let received = fake.received.clone();
            let (_tmp, cache) = cache_dir();
            let engine = Engine::new(fake, cache, emitter().await, 2, RetryPolicy::none());
            let report = engine
                .run(spec("run-prompt", d), CancelToken::new())
                .await
                .expect("run");
            assert_eq!(report.status, RunStatus::Completed);

            let mut seen: Vec<(String, Option<PromptKey>)> = received
                .lock()
                .expect("received")
                .iter()
                .map(|r| (r.step_key.clone(), r.prompt.clone()))
                .collect();
            seen.sort();
            assert_eq!(
                seen,
                vec![
                    (
                        "pipe/inner".to_string(),
                        Some(PromptKey::new("g", "critic", "act"))
                    ),
                    (
                        "top".to_string(),
                        Some(PromptKey::new("g", "enrichment", "act"))
                    ),
                ]
            );
        }

        // ---- AC2: resume replays cached steps with ZERO harness spawns ----

        #[tokio::test]
        async fn ac2_resume_replays_cache_zero_respawns() {
            // Fail step s3 on the FIRST run so s0..s2 cache but the run fails at s3.
            let (_tmp, cache) = cache_dir();
            let fake1 = FakeHarness::new(|req| {
                if req.step_key == "s3" {
                    Behavior::Fail
                } else {
                    Behavior::Ok(json!({ "v": 1 }), 0)
                }
            });
            let spawns1 = fake1.spawns.clone();
            let engine1 = Engine::new(
                fake1,
                cache.clone(),
                emitter().await,
                4,
                RetryPolicy::none(),
            );
            let r1 = engine1
                .run(spec("run-resume", chain_def(5)), CancelToken::new())
                .await
                .expect("run1");
            assert_eq!(r1.status, RunStatus::Failed);
            // s0,s1,s2 succeeded + s3 attempted (failed) = 4 spawns.
            assert_eq!(spawns1.load(Ordering::SeqCst), 4, "run1 spawn count");

            // Resume: SAME run_id + cache dir, spawner now succeeds everywhere.
            let fake2 = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
            let spawns2 = fake2.spawns.clone();
            let received2 = fake2.received.clone();
            let engine2 = Engine::new(
                fake2,
                cache.clone(),
                emitter().await,
                4,
                RetryPolicy::none(),
            );
            let r2 = engine2
                .run(spec("run-resume", chain_def(5)), CancelToken::new())
                .await
                .expect("run2");
            assert_eq!(r2.status, RunStatus::Completed);
            // ONLY s3 + s4 re-run; s0..s2 are cache hits.
            assert_eq!(spawns2.load(Ordering::SeqCst), 2, "resume respawn count");
            let keys: Vec<String> = received2
                .lock()
                .unwrap()
                .iter()
                .map(|r| r.step_key.clone())
                .collect();
            assert_eq!(keys, vec!["s3".to_string(), "s4".to_string()]);
        }

        // ---- AC3: upstream input mutation ⇒ cache miss ----

        #[tokio::test]
        async fn ac3_upstream_mutation_is_a_cache_miss() {
            // Two-step chain a→b (b reads a.v). Run 1 with a.agent_type="alpha";
            // resume with a.agent_type="beta" (a's step_def_hash + output change) ⇒
            // a misses + re-spawns, and b's resolved input (a's output) changes ⇒ b
            // misses + re-spawns too.
            let (_tmp, cache) = cache_dir();

            fn two_step(a_ty: &str, a_out: i64) -> (WorkflowDefinition, i64) {
                let g = Graph {
                    nodes: vec![
                        agent("a", a_ty, Inputs::new()),
                        agent(
                            "b",
                            "enrichment",
                            BTreeMap::from([("src".to_string(), sel("a", Some("v")))]),
                        ),
                    ],
                    edges: vec![Edge {
                        from: "a".into(),
                        to: "b".into(),
                    }],
                };
                (def("wf-mut", g), a_out)
            }

            // Run 1: a outputs {v:1}.
            let (d1, _) = two_step("alpha", 1);
            let fake1 = FakeHarness::new(|req| {
                let v = if req.step_key == "a" { 1 } else { 9 };
                Behavior::Ok(json!({ "v": v }), 0)
            });
            let spawns1 = fake1.spawns.clone();
            let e1 = Engine::new(
                fake1,
                cache.clone(),
                emitter().await,
                2,
                RetryPolicy::none(),
            );
            e1.run(spec("run-mut", d1), CancelToken::new())
                .await
                .expect("r1");
            assert_eq!(spawns1.load(Ordering::SeqCst), 2, "run1 spawns a+b");

            // Run 2 (same run_id): a's def changed → a output {v:2}; both must miss.
            let (d2, _) = two_step("beta", 2);
            let fake2 = FakeHarness::new(|req| {
                let v = if req.step_key == "a" { 2 } else { 99 };
                Behavior::Ok(json!({ "v": v }), 0)
            });
            let spawns2 = fake2.spawns.clone();
            let received2 = fake2.received.clone();
            let e2 = Engine::new(
                fake2,
                cache.clone(),
                emitter().await,
                2,
                RetryPolicy::none(),
            );
            e2.run(spec("run-mut", d2), CancelToken::new())
                .await
                .expect("r2");
            assert_eq!(
                spawns2.load(Ordering::SeqCst),
                2,
                "both re-spawn on mutation"
            );
            let keys: Vec<String> = received2
                .lock()
                .unwrap()
                .iter()
                .map(|r| r.step_key.clone())
                .collect();
            assert!(keys.contains(&"a".to_string()) && keys.contains(&"b".to_string()));
        }

        // ---- AC4: crash → fresh engine over durable cache resumes ----

        #[tokio::test]
        async fn ac4_crash_recovery_from_durable_cache() {
            // A `kill -9` loses ALL in-memory state but keeps fsync'd cache files.
            // Model it: engine1 completes s0,s1 then FAILS s2 (durable s0,s1); build a
            // BRAND-NEW engine (fresh spawner, fresh emitter/db) over the SAME cache
            // dir and resume — s0,s1 are hits (zero respawn), s2+ run.
            let (_tmp, cache) = cache_dir();
            let fake1 = FakeHarness::new(|req| {
                if req.step_key == "s2" {
                    Behavior::Fail
                } else {
                    Behavior::Ok(json!({ "v": 1 }), 0)
                }
            });
            let spawns1 = fake1.spawns.clone();
            let engine1 = Engine::new(
                fake1,
                cache.clone(),
                emitter().await,
                4,
                RetryPolicy::none(),
            );
            let r1 = engine1
                .run(spec("run-crash", chain_def(4)), CancelToken::new())
                .await
                .expect("run1");
            assert_eq!(r1.status, RunStatus::Failed);
            assert_eq!(spawns1.load(Ordering::SeqCst), 3, "s0,s1 ok + s2 fail");
            drop(engine1); // simulate process death.

            // Fresh process: new engine, new spawner, new event db, same cache dir.
            let fake2 = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
            let spawns2 = fake2.spawns.clone();
            let received2 = fake2.received.clone();
            let engine2 = Engine::new(
                fake2,
                cache.clone(),
                emitter().await,
                4,
                RetryPolicy::none(),
            );
            let r2 = engine2
                .run(spec("run-crash", chain_def(4)), CancelToken::new())
                .await
                .expect("run2");
            assert_eq!(r2.status, RunStatus::Completed);
            assert_eq!(spawns2.load(Ordering::SeqCst), 2, "only s2,s3 after crash");
            let keys: Vec<String> = received2
                .lock()
                .unwrap()
                .iter()
                .map(|r| r.step_key.clone())
                .collect();
            assert_eq!(keys, vec!["s2".to_string(), "s3".to_string()]);
        }

        // ---- AC5: agent steps carry pinned branch+snapshot; enrich/concept hold no
        // direct spawn path ----

        #[tokio::test]
        async fn ac5_every_spawn_pins_branch_and_snapshot() {
            let (_tmp, cache) = cache_dir();
            let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
            let received = fake.received.clone();
            // agent_types cover the internal-agent kinds the spawner seam binds.
            let g = Graph {
                nodes: vec![
                    agent("e", "enrichment", Inputs::new()),
                    agent("c", "concept_map", Inputs::new()),
                ],
                edges: vec![],
            };
            let engine = Engine::new(fake, cache, emitter().await, 4, RetryPolicy::none());
            engine
                .run(
                    RunSpec {
                        run_id: "run-pin".into(),
                        definition: def("wf-pin", g),
                        artifact_id: "github.com/acme/pinned".into(),
                        branch: "feature/x".into(),
                        snapshot: 42,
                        hook_seed: 1,
                        caused_by: None,
                    },
                    CancelToken::new(),
                )
                .await
                .expect("run");
            let reqs = received.lock().unwrap();
            assert_eq!(reqs.len(), 2);
            // AC4: EVERY spawn receives the SAME frozen workflow/artifact/branch/
            // snapshot authority — the run's identity, not a per-step invention.
            let want_authority = SpawnAuthority {
                workflow_id: "wf-pin".into(),
                artifact_id: "github.com/acme/pinned".into(),
            };
            for r in reqs.iter() {
                assert_eq!(r.branch, "feature/x", "every spawn pins the run branch");
                assert_eq!(r.snapshot, 42, "every spawn pins the run snapshot");
                assert_eq!(
                    r.authority, want_authority,
                    "every spawn carries the run's frozen workflow+artifact authority"
                );
            }
        }

        /// AC3 (success leg): a spawn returning a promoted audit run id ⇒ EXACTLY ONE
        /// `agent_promoted_to_audit` in the durable log, carrying that id; a plain
        /// success (no promotion) emits NONE.
        #[tokio::test]
        async fn ac3_promoted_success_emits_one_audit_event() {
            let (_tmp, cache) = cache_dir();
            let fake = FakeHarness::new(|req: &AgentSpawnRequest| {
                if req.step_key == "p" {
                    Behavior::OkAudit(json!({ "v": 1 }), "audit-p".into())
                } else {
                    Behavior::Ok(json!({ "v": 1 }), 0)
                }
            });
            let g = Graph {
                nodes: vec![
                    agent("p", "enrichment", Inputs::new()),
                    agent("q", "enrichment", Inputs::new()),
                ],
                edges: vec![],
            };
            let db = SettingsDb::open_in_memory().await.expect("db");
            let emitter = Arc::new(EventEmitter::new(db, 4096));
            let engine = Engine::new(fake, cache, emitter.clone(), 4, RetryPolicy::none());
            engine
                .run(spec("run-promo", def("wf-promo", g)), CancelToken::new())
                .await
                .expect("run");
            let evs = emitter
                .events_after(Some("0"), Some("run-promo"), None)
                .await
                .expect("evs");
            let promos: Vec<&Event> = evs
                .items
                .iter()
                .filter(|e| e.name == EventName::AgentPromotedToAudit)
                .collect();
            assert_eq!(promos.len(), 1, "exactly one promotion event (only step p)");
            assert_eq!(promos[0].step_key.as_deref(), Some("p"));
            assert_eq!(promos[0].payload["audit_run_id"], json!("audit-p"));
        }

        // ---- AC6: the def snapshot is pinned at run start ----

        #[tokio::test]
        async fn ac6_run_pins_the_def_snapshot() {
            // The engine runs the def VALUE it was handed; a different def persisted
            // to settings.db mid-run is irrelevant (never re-read). Assert the run
            // executed the passed def (its unique node) + stamped its content_hash.
            let (_tmp, cache) = cache_dir();
            let db = SettingsDb::open_in_memory().await.expect("db");
            let emitter = Arc::new(EventEmitter::new(db.clone(), 4096));

            let passed = def(
                "wf-pin6",
                Graph {
                    nodes: vec![agent("only_in_passed", "enrichment", Inputs::new())],
                    edges: vec![],
                },
            );
            // Persist a DIFFERENT def under the same id, to prove it is ignored.
            let stored = def(
                "wf-pin6",
                Graph {
                    nodes: vec![agent("only_in_stored", "enrichment", Inputs::new())],
                    edges: vec![],
                },
            );
            stored.persist(&db).await.expect("persist stored");

            let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
            let received = fake.received.clone();
            let engine = Engine::new(fake, cache, emitter.clone(), 2, RetryPolicy::none());
            let report = engine
                .run(spec("run-pin6", passed.clone()), CancelToken::new())
                .await
                .expect("run");

            assert_eq!(report.status, RunStatus::Completed);
            assert_eq!(
                report.content_hash,
                format!("{:016x}", passed.content_hash())
            );
            let keys: Vec<String> = received
                .lock()
                .unwrap()
                .iter()
                .map(|r| r.step_key.clone())
                .collect();
            assert_eq!(
                keys,
                vec!["only_in_passed".to_string()],
                "ran the PASSED def"
            );

            // The run_started event carries the pinned content_hash.
            let evs = emitter
                .events_after(Some("0"), Some("run-pin6"), None)
                .await
                .expect("evs");
            let started = evs
                .items
                .iter()
                .find(|e| e.name == EventName::RunStarted)
                .expect("run_started");
            assert_eq!(started.payload["content_hash"], json!(report.content_hash));
        }

        // ---- loop bound + conditional fail-loud + cancel + board fold ----

        #[tokio::test]
        async fn loop_runs_exactly_max_iterations() {
            let (_tmp, cache) = cache_dir();
            let body = Graph {
                nodes: vec![agent("w", "enrichment", Inputs::new())],
                edges: vec![],
            };
            let d = def(
                "wf-loop",
                Graph {
                    nodes: vec![Node::Loop {
                        id: "l".into(),
                        body,
                        max_iterations: Some(3),
                    }],
                    edges: vec![],
                },
            );
            let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
            let spawns = fake.spawns.clone();
            let received = fake.received.clone();
            let engine = Engine::new(fake, cache, emitter().await, 2, RetryPolicy::none());
            let r = engine
                .run(spec("run-loop", d), CancelToken::new())
                .await
                .expect("run");
            assert_eq!(r.status, RunStatus::Completed);
            assert_eq!(
                spawns.load(Ordering::SeqCst),
                3,
                "bounded loop = 3 iterations"
            );
            let keys: Vec<String> = received
                .lock()
                .unwrap()
                .iter()
                .map(|r| r.step_key.clone())
                .collect();
            assert_eq!(keys, vec!["l#0/w", "l#1/w", "l#2/w"]);
        }

        /// AC3: the FIRST arm whose predicate is `true` wins; ONLY its body spawns.
        #[tokio::test]
        async fn conditional_true_arm_selected() {
            let (_tmp, cache) = cache_dir();
            let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
            let d = cond_def(Inputs::new(), vec![arm(Some("true"), "t"), arm(None, "d")]);
            let engine = Engine::new(fake, cache, emitter().await, 4, RetryPolicy::none());
            let r = engine
                .run(seeded_spec("r", d, 1), CancelToken::new())
                .await
                .expect("run");
            assert_eq!(r.status, RunStatus::Completed);
        }

        /// A hook kind NO compiled list carries steers a real run, because the
        /// DEFINITION declared it — the production path, not a unit probe.
        #[tokio::test]
        async fn declared_hook_kind_steers_a_real_run() {
            let (_tmp, cache) = cache_dir();
            let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
            let keys_src = fake.received.clone();
            let mut d = cond_def(
                Inputs::new(),
                vec![
                    Arm {
                        predicate: Some("false".into()),
                        hook_kind: Some("gate_check".into()),
                        ..arm(None, "t")
                    },
                    arm(None, "d"),
                ],
            );
            d.hook_kinds = vec![HookKindDecl::new("gate_check", &[JsonShape::Boolean])];
            let engine = Engine::new(fake, cache, emitter().await, 4, RetryPolicy::none());
            let r = engine
                .run(seeded_spec("r", d, 1), CancelToken::new())
                .await
                .expect("run");
            assert_eq!(r.status, RunStatus::Completed);
            let keys: Vec<String> = keys_src
                .lock()
                .unwrap()
                .iter()
                .map(|r| r.step_key.clone())
                .collect();
            assert_eq!(keys, vec!["c/d"], "the declared kind evaluated to false");
        }

        /// AC3: a `false` predicate falls through; the FINAL default arm runs.
        #[tokio::test]
        async fn conditional_false_falls_to_default() {
            let (_tmp, cache) = cache_dir();
            let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
            let keys_src = fake.received.clone();
            let d = cond_def(Inputs::new(), vec![arm(Some("false"), "t"), arm(None, "d")]);
            let engine = Engine::new(fake, cache, emitter().await, 4, RetryPolicy::none());
            engine
                .run(seeded_spec("r", d, 1), CancelToken::new())
                .await
                .expect("run");
            let keys: Vec<String> = keys_src
                .lock()
                .unwrap()
                .iter()
                .map(|r| r.step_key.clone())
                .collect();
            assert_eq!(keys, vec!["c/d"], "only the default arm body spawned");
        }

        /// AC3: declaration-order — a LATER `true` arm never runs once an earlier one
        /// matches, and neither does the default. First-true-wins.
        #[tokio::test]
        async fn conditional_first_true_wins_ordering() {
            let (_tmp, cache) = cache_dir();
            let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
            let keys_src = fake.received.clone();
            let d = cond_def(
                Inputs::new(),
                vec![
                    arm(Some("false"), "t0"),
                    arm(Some("true"), "t1"),
                    arm(Some("true"), "t2"),
                    arm(None, "d"),
                ],
            );
            let engine = Engine::new(fake, cache, emitter().await, 4, RetryPolicy::none());
            engine
                .run(seeded_spec("r", d, 1), CancelToken::new())
                .await
                .expect("run");
            let keys: Vec<String> = keys_src
                .lock()
                .unwrap()
                .iter()
                .map(|r| r.step_key.clone())
                .collect();
            assert_eq!(keys, vec!["c/t1"], "only the first true arm (t1) ran");
        }

        /// AC3 (selector input): the conditional's explicit `inputs` feed the
        /// predicate as `hylla.input` — a predicate reading an upstream field steers
        /// the branch. Upstream `up` → edge → conditional reading `up.n`.
        #[tokio::test]
        async fn conditional_selector_input_feeds_predicate() {
            let (_tmp, cache) = cache_dir();
            let fake = FakeHarness::new(|req: &AgentSpawnRequest| {
                if req.step_key == "up" {
                    Behavior::Ok(json!({ "n": 5 }), 0)
                } else {
                    Behavior::Ok(json!({ "v": 1 }), 0)
                }
            });
            let keys_src = fake.received.clone();
            let d = def(
                "wf-cond",
                Graph {
                    nodes: vec![
                        agent("up", "enrichment", Inputs::new()),
                        Node::Conditional {
                            id: "c".into(),
                            inputs: BTreeMap::from([("up".into(), sel("up", None))]),
                            arms: vec![
                                arm(Some("hylla.input.up.n === 5"), "hit"),
                                arm(None, "miss"),
                            ],
                        },
                    ],
                    edges: vec![Edge {
                        from: "up".into(),
                        to: "c".into(),
                    }],
                },
            );
            let engine = Engine::new(fake, cache, emitter().await, 4, RetryPolicy::none());
            engine
                .run(seeded_spec("r", d, 1), CancelToken::new())
                .await
                .expect("run");
            let keys: Vec<String> = keys_src
                .lock()
                .unwrap()
                .iter()
                .map(|r| r.step_key.clone())
                .collect();
            assert_eq!(keys, vec!["up".to_string(), "c/hit".to_string()]);
        }

        /// A conditional logs `conditional_evaluating` once per predicate check,
        /// before the `gate_passed` naming its arm; a completion-cache hit checks
        /// no predicate and logs none.
        #[tokio::test]
        async fn conditional_evaluating_is_logged_per_check_and_not_on_a_cache_hit() {
            let (_tmp, cache) = cache_dir();
            let emitter = emitter().await;
            let d = || cond_def(Inputs::new(), vec![arm(Some("true"), "t"), arm(None, "d")]);
            for (case, fake) in [
                (
                    "a miss checks",
                    FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0)),
                ),
                (
                    "a hit checks nothing",
                    FakeHarness::new(|_| panic!("a hit runs no arm")),
                ),
            ] {
                Engine::new(fake, cache.clone(), emitter.clone(), 4, RetryPolicy::none())
                    .run(seeded_spec("r", d(), 1), CancelToken::new())
                    .await
                    .unwrap_or_else(|e| panic!("{case}: {e}"));
            }
            let at_c: Vec<String> = emitter
                .events_after(Some("0"), Some("r"), None)
                .await
                .expect("evs")
                .items
                .into_iter()
                .filter(|e| e.step_key.as_deref() == Some("c"))
                .map(|e| e.name.wire().to_owned())
                .filter(|n| n == "conditional_evaluating" || n == "gate_passed")
                .collect();
            assert_eq!(at_c, ["conditional_evaluating", "gate_passed"]);
        }

        /// AC6/AC7 (same-seed byte replay): two fresh runs (distinct run ids, distinct
        /// caches) with the SAME seed pick the SAME rng-driven arm and produce
        /// byte-identical output — deterministic replay.
        #[tokio::test]
        async fn conditional_same_seed_byte_replay() {
            let run_once = |run_id: &'static str, seed: u64| async move {
                let (_tmp, cache) = cache_dir();
                let fake = FakeHarness::new(|req: &AgentSpawnRequest| {
                    // Distinct per-arm outputs so a different branch = different bytes.
                    Behavior::Ok(json!({ "arm": req.step_key }), 0)
                });
                let keys = fake.received.clone();
                let d = cond_def(
                    Inputs::new(),
                    vec![arm(Some("Math.random() < 0.5"), "lo"), arm(None, "hi")],
                );
                let engine = Engine::new(fake, cache, emitter().await, 4, RetryPolicy::none());
                let r = engine
                    .run(seeded_spec(run_id, d, seed), CancelToken::new())
                    .await
                    .expect("run");
                let branch: Vec<String> = keys
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|q| q.step_key.clone())
                    .collect();
                (serde_json::to_string(&r.output).unwrap(), branch)
            };
            let (out_a, branch_a) = run_once("ra", 0xABCD).await;
            let (out_b, branch_b) = run_once("rb", 0xABCD).await;
            assert_eq!(branch_a, branch_b, "same seed ⇒ same arm selected");
            assert_eq!(out_a, out_b, "same seed ⇒ byte-identical output");
        }

        /// AC6/AC7 (seed = conditional cache identity): the folded `hook_seed` gates
        /// the CONDITIONAL-completion cache. Same (run_id, def, seed) re-run HITS the
        /// completion cache (predicate NOT re-evaluated ⇒ no new `GatePassed`); a
        /// DIFFERENT seed MISSES it (predicate re-evaluated ⇒ a new `GatePassed`), so a
        /// re-seeded run can never reuse a prior branch's cached completion. Observed
        /// via the durable `GatePassed` (arm-selection) event — not inner leaf
        /// respawns, which are seed-independent by design (a resume must not re-spend
        /// tokens on an already-cached arm-body leaf).
        #[tokio::test]
        async fn conditional_seed_is_cache_identity() {
            let (_tmp, cache) = cache_dir();
            let db = SettingsDb::open_in_memory().await.expect("db");
            let emitter = Arc::new(EventEmitter::new(db, 4096));
            let d = || cond_def(Inputs::new(), vec![arm(Some("true"), "t"), arm(None, "d")]);
            async fn gate_count(emitter: &EventEmitter) -> usize {
                emitter
                    .events_after(Some("0"), Some("r"), None)
                    .await
                    .expect("evs")
                    .items
                    .iter()
                    .filter(|e| e.name == EventName::GatePassed)
                    .count()
            }

            // Run 1 (seed 1): conditional runs, arm selected once ⇒ 1 GatePassed.
            let fake1 = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
            Engine::new(
                fake1,
                cache.clone(),
                emitter.clone(),
                4,
                RetryPolicy::none(),
            )
            .run(seeded_spec("r", d(), 1), CancelToken::new())
            .await
            .expect("run1");
            assert_eq!(gate_count(&emitter).await, 1, "arm selected once");

            // Run 2 (SAME seed, SAME run_id/cache): conditional completion HIT — the
            // predicate is NOT re-evaluated (the spawner would panic if the body ran).
            let fake2 = FakeHarness::new(|_| panic!("same-seed resume must hit cache"));
            Engine::new(
                fake2,
                cache.clone(),
                emitter.clone(),
                4,
                RetryPolicy::none(),
            )
            .run(seeded_spec("r", d(), 1), CancelToken::new())
            .await
            .expect("run2");
            assert_eq!(
                gate_count(&emitter).await,
                1,
                "same seed ⇒ no re-eval (cache hit)"
            );

            // Run 3 (DIFFERENT seed): the folded seed changes the completion cache
            // identity ⇒ MISS ⇒ predicate re-evaluated ⇒ a second GatePassed.
            let fake3 = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
            Engine::new(
                fake3,
                cache.clone(),
                emitter.clone(),
                4,
                RetryPolicy::none(),
            )
            .run(seeded_spec("r", d(), 2), CancelToken::new())
            .await
            .expect("run3");
            assert_eq!(
                gate_count(&emitter).await,
                2,
                "different seed ⇒ cache miss re-evaluates predicate"
            );
        }

        #[tokio::test]
        async fn retry_then_success() {
            // First attempt fails, retry succeeds → the step (and run) completes.
            let (_tmp, cache) = cache_dir();
            let attempts = Arc::new(AtomicUsize::new(0));
            let a2 = attempts.clone();
            let fake = FakeHarness::new(move |_| {
                if a2.fetch_add(1, Ordering::SeqCst) == 0 {
                    Behavior::Fail
                } else {
                    Behavior::Ok(json!({ "v": 1 }), 0)
                }
            });
            let d = def(
                "wf-retry",
                Graph {
                    nodes: vec![agent("s", "enrichment", Inputs::new())],
                    edges: vec![],
                },
            );
            let engine = Engine::new(
                fake,
                cache,
                emitter().await,
                2,
                RetryPolicy {
                    max_retries: 2,
                    base_backoff_ms: 1,
                    max_backoff_ms: 4,
                },
            );
            let r = engine
                .run(spec("run-retry", d), CancelToken::new())
                .await
                .expect("run");
            assert_eq!(r.status, RunStatus::Completed);
            assert_eq!(attempts.load(Ordering::SeqCst), 2, "one fail + one success");
        }

        /// Control: an ordinary failure with retries left is retried. Fails if the unknown-end path
        /// also catches ordinary errors: the spawner is called once and the run fails.
        #[tokio::test]
        async fn an_ordinary_failure_is_still_retried() {
            let (_tmp, cache) = cache_dir();
            let fake = FakeHarness::new(|_| Behavior::Fail);
            let spawns = fake.spawns.clone();
            let d = def(
                "wf-retry-count",
                Graph {
                    nodes: vec![agent("s", "enrichment", Inputs::new())],
                    edges: vec![],
                },
            );
            let emitter = emitter().await;
            let engine = Engine::new(
                fake,
                cache,
                emitter.clone(),
                2,
                RetryPolicy {
                    max_retries: 2,
                    base_backoff_ms: 1,
                    max_backoff_ms: 4,
                },
            );
            let r = engine
                .run(spec("run-retry-count", d), CancelToken::new())
                .await
                .expect("run");
            assert_eq!(r.status, RunStatus::Failed);
            assert_eq!(
                spawns.load(Ordering::SeqCst),
                3,
                "one attempt plus two retries"
            );
            let evs = emitter
                .events_after(Some("0"), Some("run-retry-count"), None)
                .await
                .expect("evs");
            let failed = evs
                .items
                .iter()
                .find(|e| e.name == EventName::StepFailed)
                .expect("step_failed emitted");
            assert_eq!(failed.payload.get("end_unknown"), None);
        }

        /// A refused resume leaves the waiting gate and its answer unspent. Fails without the
        /// refusal in `drive_resume`: the answer is logged as `human_gate_resumed` and the gate row
        /// is settled `answered`, although the drive after it is refused.
        #[tokio::test]
        async fn a_refused_resume_does_not_spend_the_waiting_gate() {
            let stores = SharedStores::new().await;
            let run_id = "run-unknown-end-resume";
            let definition = gate_def(600_000, GateExpiry::Fail);
            let first = stores
                .engine(FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0)), 0)
                .run(spec(run_id, definition.clone()), CancelToken::new())
                .await
                .expect("first drive");
            assert_eq!(first.status, RunStatus::Suspended);
            stores
                .mark_unknown_end(run_id, &definition.id, "elsewhere")
                .await;
            let gate_before = stores.db.gate_get(run_id, "ask").await.expect("get");
            assert_eq!(
                gate_before.as_ref().map(|g| g.status),
                Some(GateStatus::Waiting)
            );

            let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 2 }), 0));
            let spawns = fake.spawns.clone();
            let refused = stores
                .engine(fake, 0)
                .drive_resume(
                    spec(run_id, definition),
                    "ask",
                    json!("ship it"),
                    CancelToken::new(),
                )
                .await;
            assert_eq!(refused.start, RunStart::NotStarted);
            assert!(
                matches!(refused.result, Err(EngineError::EndUnknown { .. })),
                "{:?}",
                refused.result
            );
            let gate_after = stores.db.gate_get(run_id, "ask").await.expect("get");
            assert_eq!(gate_after, gate_before, "the gate row is untouched");
            let gate_after = gate_after.expect("the gate row stays");
            assert_eq!(gate_after.answer, None);
            assert_eq!(gate_after.settled_event, None);
            assert_eq!(
                stores.counts(run_id, &["human_gate_resumed"]).await,
                [0_usize]
            );
            assert_eq!(spawns.load(Ordering::SeqCst), 0);
        }

        /// A refused plain drive does not expire a gate past its deadline. Fails without the
        /// refusal in `drive_inner`: the drive reaches the gate, logs `human_gate_expired` and
        /// settles the row `expired`.
        #[tokio::test]
        async fn a_refused_drive_does_not_expire_the_waiting_gate() {
            let stores = SharedStores::new().await;
            let run_id = "run-unknown-end-expiry";
            let definition = gate_def(600_000, GateExpiry::Fail);
            let clock = FakeClock::new();
            let first = stores
                .engine(FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0)), 0)
                .with_clock(clock.clock())
                .run(spec(run_id, definition.clone()), CancelToken::new())
                .await
                .expect("first drive");
            assert_eq!(first.status, RunStatus::Suspended);
            stores
                .mark_unknown_end(run_id, &definition.id, "elsewhere")
                .await;
            clock.advance(600_001);
            let gate_before = stores.db.gate_get(run_id, "ask").await.expect("get");
            assert_eq!(
                gate_before.as_ref().map(|g| g.status),
                Some(GateStatus::Waiting)
            );

            let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 2 }), 0));
            let spawns = fake.spawns.clone();
            let refused = stores
                .engine(fake, 0)
                .with_clock(clock.clock())
                .drive(spec(run_id, definition), CancelToken::new())
                .await;
            assert_eq!(refused.start, RunStart::NotStarted);
            assert!(
                matches!(refused.result, Err(EngineError::EndUnknown { .. })),
                "{:?}",
                refused.result
            );
            let gate_after = stores.db.gate_get(run_id, "ask").await.expect("get");
            assert_eq!(gate_after, gate_before, "the gate row is untouched");
            assert_eq!(
                stores.counts(run_id, &["human_gate_expired"]).await,
                [0_usize]
            );
            assert_eq!(spawns.load(Ordering::SeqCst), 0);
        }

        /// Control: a run that failed in the ordinary way is driven again and spawns again. Fails if
        /// the refusal catches every `step_failed`: the second drive is refused unstarted.
        #[tokio::test]
        async fn a_run_that_failed_in_the_ordinary_way_is_driven_again() {
            let stores = SharedStores::new().await;
            let run_id = "run-ordinary-failure-again";
            let first_fake = FakeHarness::new(|_| Behavior::Fail);
            let first_spawns = first_fake.spawns.clone();
            let first = stores
                .engine(first_fake, 0)
                .run(
                    spec(run_id, one_step_def("wf-ordinary")),
                    CancelToken::new(),
                )
                .await
                .expect("first drive");
            assert_eq!(first.status, RunStatus::Failed);
            assert_eq!(first_spawns.load(Ordering::SeqCst), 1);

            let second_fake = FakeHarness::new(|_| Behavior::Fail);
            let second_spawns = second_fake.spawns.clone();
            let second = stores
                .engine(second_fake, 0)
                .drive(
                    spec(run_id, one_step_def("wf-ordinary")),
                    CancelToken::new(),
                )
                .await;
            assert!(
                matches!(second.start, RunStart::Started(_)),
                "{:?}",
                second.result
            );
            let report = second.result.expect("the second drive runs");
            assert_eq!(report.status, RunStatus::Failed);
            assert_eq!(
                second_spawns.load(Ordering::SeqCst),
                1,
                "the step spawns again"
            );
        }

        /// Control: on the same shared stores, a resume of an unmarked waiting gate settles it
        /// `answered` and drives the run on. Fails if the refusal fires without a marked row.
        #[tokio::test]
        async fn an_unmarked_waiting_gate_still_resumes() {
            let stores = SharedStores::new().await;
            let run_id = "run-unmarked-resume";
            let definition = gate_def(600_000, GateExpiry::Fail);
            let first = stores
                .engine(FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0)), 0)
                .run(spec(run_id, definition.clone()), CancelToken::new())
                .await
                .expect("first drive");
            assert_eq!(first.status, RunStatus::Suspended);

            let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 2 }), 0));
            let spawns = fake.spawns.clone();
            let resumed = stores
                .engine(fake, 0)
                .drive_resume(
                    spec(run_id, definition),
                    "ask",
                    json!("ship it"),
                    CancelToken::new(),
                )
                .await;
            assert!(
                matches!(resumed.start, RunStart::Started(_)),
                "{:?}",
                resumed.result
            );
            let report = resumed.result.expect("the resume drives the run");
            assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
            let gate = stores
                .db
                .gate_get(run_id, "ask")
                .await
                .expect("get")
                .expect("row");
            assert_eq!(gate.status, GateStatus::Answered);
            assert_eq!(
                spawns.load(Ordering::SeqCst),
                1,
                "only the step after the gate"
            );
        }

        #[tokio::test]
        async fn cancel_aborts_retry_backoff_promptly() {
            // A retrying step in its backoff sleep must abort on cancel at once, not
            // stall the whole run up to `max_backoff_ms` (every task
            // cancellable). Always-fail spawn + 5s backoff; cancel once the step is
            // retrying, so the cancel lands in the backoff.
            let (_tmp, cache) = cache_dir();
            let d = def(
                "wf-cancel-backoff",
                Graph {
                    nodes: vec![agent("s", "enrichment", Inputs::new())],
                    edges: vec![],
                },
            );
            let fake = FakeHarness::new(|_| Behavior::Fail);
            let emitter = emitter().await;
            let mut live = emitter.subscribe();
            let engine = Engine::new(
                fake,
                cache,
                emitter,
                2,
                RetryPolicy {
                    max_retries: 5,
                    base_backoff_ms: 5_000,
                    max_backoff_ms: 5_000,
                },
            );
            let cancel = CancelToken::new();
            let c2 = cancel.clone();
            let handle =
                tokio::spawn(async move { engine.run(spec("run-cancel-backoff", d), c2).await });
            await_events(&mut live, EventName::StepRetrying, 1).await;
            cancel.cancel();
            // Far below the 5s backoff: a backoff that ignores the cancel fails here.
            let r = tokio::time::timeout(Duration::from_secs(2), handle)
                .await
                .expect("the cancel ended the 5s backoff at once")
                .expect("join")
                .expect("run");
            assert_eq!(r.status, RunStatus::Cancelled);
        }

        #[tokio::test]
        async fn engine_events_fold_into_board() {
            // The W4 kanban board is a pure fold of the engine's emitted events.
            let (_tmp, cache) = cache_dir();
            let db = SettingsDb::open_in_memory().await.expect("db");
            let emitter = Arc::new(EventEmitter::new(db, 4096));
            let d = chain_def(3);
            let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
            let engine = Engine::new(fake, cache, emitter.clone(), 2, RetryPolicy::none());
            engine
                .run(spec("run-board", d), CancelToken::new())
                .await
                .expect("run");

            let evs = emitter
                .events_after(Some("0"), Some("run-board"), None)
                .await
                .expect("evs");
            let board = Board::fold(&evs.items);
            for step in ["s0", "s1", "s2"] {
                assert_eq!(board.column_of(step), Some(Column::Done), "{step} not Done");
            }
        }

        // ---- W5-fix: a pipeline with a PARTIAL edge set stays a total order ----

        #[tokio::test]
        async fn pipeline_with_partial_edges_stays_sequential() {
            // Pipeline `[a,b,c]` declaring ONLY `a->b`. Pre-fix `effective_edges`
            // returned the declared edges verbatim (chain synthesized only when
            // edges were EMPTY), so `c` had in-degree 0 and ran concurrent with `a`
            // (peak 2) — violating def.rs `Pipeline` = "Sequential sub-DAG". The
            // engine now unions the declaration chain, so peak concurrency == 1.
            let (_tmp, cache) = cache_dir();
            let pipeline = Node::Pipeline {
                id: "p".into(),
                body: Graph {
                    nodes: vec![
                        agent("a", "enrichment", Inputs::new()),
                        agent("b", "enrichment", Inputs::new()),
                        agent("c", "enrichment", Inputs::new()),
                    ],
                    edges: vec![Edge {
                        from: "a".into(),
                        to: "b".into(),
                    }],
                },
            };
            let d = def(
                "wf-pipeline-partial",
                Graph {
                    nodes: vec![pipeline],
                    edges: vec![],
                },
            );
            // cap=4 so the concurrency cap cannot MASK a sequencing bug.
            let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 150));
            let spawns = fake.spawns.clone();
            let max_live = fake.max_live.clone();
            let engine = Engine::new(fake, cache, emitter().await, 4, RetryPolicy::none());
            let r = engine
                .run(spec("run-pipeline-partial", d), CancelToken::new())
                .await
                .expect("run");
            assert_eq!(r.status, RunStatus::Completed);
            assert_eq!(spawns.load(Ordering::SeqCst), 3, "all three body steps ran");
            assert_eq!(
                max_live.load(Ordering::SeqCst),
                1,
                "pipeline peak intra-concurrency must be 1 (total order)"
            );
        }

        #[tokio::test]
        async fn ac4_real_sigkill_crash_recovery() {
            // CHILD role (re-exec'd with the marker env): run a 4-chain over the
            // SHARED cache dir; s0,s1 fsync then s2 parks → the parent SIGKILLs us.
            if std::env::var("HYLLA_WF_CRASH_CHILD").is_ok() {
                // Orphan self-reap: if the parent dies before SIGKILLing us (or a
                // test harness loses track of this re-exec'd process), a detached
                // watchdog thread hard-exits so we never hold an inherited output
                // pipe open — the CI-hang failure mode nextest cannot reap for us.
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_secs(60));
                    std::process::exit(70);
                });
                let base = PathBuf::from(std::env::var("HYLLA_WF_CRASH_CACHE").expect("cache env"));
                let run_id = std::env::var("HYLLA_WF_CRASH_RUNID").expect("runid env");
                let cache = StepCache::new(base);
                let db = SettingsDb::open_in_memory().await.expect("child db");
                let emitter = Arc::new(EventEmitter::new(db, 4096));
                let engine =
                    Engine::new(BlockingChildSpawner, cache, emitter, 4, RetryPolicy::none());
                let spec = RunSpec {
                    run_id,
                    definition: chain_def(4),
                    artifact_id: "github.com/acme/repo".into(),
                    branch: "main".into(),
                    snapshot: 7,
                    hook_seed: 0x00C0_FFEE,
                    caused_by: None,
                };
                // Blocks in s2 until the parent SIGKILLs this process.
                let _ = engine.run(spec, CancelToken::new()).await;
                return;
            }

            // PARENT role: a shared cache dir the child writes to (kept alive here).
            let tmp = TmpDir::new();
            let base = tmp.0.clone();
            let run_id = "run-crash-real";
            let exe = std::env::current_exe().expect("current_exe");
            let mut child = std::process::Command::new(exe)
                .env("HYLLA_WF_CRASH_CHILD", "1")
                .env("HYLLA_WF_CRASH_CACHE", &base)
                .env("HYLLA_WF_CRASH_RUNID", run_id)
                .args([
                    "--exact",
                    "engine::tests::real_program::ac4_real_sigkill_crash_recovery",
                    "--nocapture",
                ])
                // Detach the child's std streams from OUR inherited handles. Under
                // nextest the parent test's stdout is a captured pipe; an inherited
                // child that outlives its reap keeps that pipe open and the harness
                // blocks reading it forever (the CI "Run tests" hang, 2026-07-14).
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("spawn child test process");

            // Wait until s0 AND s1 are durably fsync'd (2 cache files), then SIGKILL
            // the child mid-run (parked in s2). Bounded poll — never hangs CI.
            let start = std::time::Instant::now();
            loop {
                if count_cache_files(&base) >= 2 {
                    break;
                }
                if start.elapsed() > Duration::from_secs(30) {
                    let _ = child.kill();
                    panic!("child never durably cached s0,s1 within 30s");
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            child.kill().expect("SIGKILL child"); // real SIGKILL on Unix
            let status = child.wait().expect("reap child");
            assert!(!status.success(), "child was killed, not a clean exit");

            // FRESH engine, SAME cache dir (= a new process after the crash). Resume
            // must HIT s0,s1 (zero respawn) and run EXACTLY the remaining s2,s3.
            let cache = StepCache::new(base);
            let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
            let spawns = fake.spawns.clone();
            let received = fake.received.clone();
            let engine = Engine::new(fake, cache, emitter().await, 4, RetryPolicy::none());
            let r = engine
                .run(spec(run_id, chain_def(4)), CancelToken::new())
                .await
                .expect("resume");
            assert_eq!(r.status, RunStatus::Completed);
            assert_eq!(
                spawns.load(Ordering::SeqCst),
                2,
                "only s2,s3 re-run after the SIGKILL"
            );
            let keys: Vec<String> = received
                .lock()
                .unwrap()
                .iter()
                .map(|r| r.step_key.clone())
                .collect();
            assert_eq!(keys, vec!["s2".to_string(), "s3".to_string()]);
        }

        /// AC7 (crash/resume INSIDE a selected arm): SIGKILL the process while a
        /// predicate-selected arm body is mid-run (s0,s1 durably cached, s2 parked).
        /// A fresh engine over the same cache resumes: the predicate re-selects the
        /// SAME arm (deterministic under the pinned seed), the completed arm leaves are
        /// HITS (zero respawn), and EXACTLY s2,s3 re-run — extends the real-SIGKILL
        /// fixture over a conditional.
        #[tokio::test]
        async fn ac7_sigkill_inside_conditional_arm() {
            // CHILD role: run the conditional-chain over the SHARED cache; the arm
            // body's s0,s1 fsync then c/s2 parks → the parent SIGKILLs us.
            if std::env::var("HYLLA_WF_COND_CRASH_CHILD").is_ok() {
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_secs(60));
                    std::process::exit(70);
                });
                let base =
                    PathBuf::from(std::env::var("HYLLA_WF_COND_CRASH_CACHE").expect("cache env"));
                let run_id = std::env::var("HYLLA_WF_COND_CRASH_RUNID").expect("runid env");
                let cache = StepCache::new(base);
                let db = SettingsDb::open_in_memory().await.expect("child db");
                let emitter = Arc::new(EventEmitter::new(db, 4096));
                let engine = Engine::new(
                    CondBlockingChildSpawner,
                    cache,
                    emitter,
                    4,
                    RetryPolicy::none(),
                );
                // `spec` pins a fixed hook_seed → the child + parent select the same arm.
                let _ = engine
                    .run(spec(&run_id, cond_chain_def()), CancelToken::new())
                    .await;
                return;
            }

            // PARENT role.
            let tmp = TmpDir::new();
            let base = tmp.0.clone();
            let run_id = "run-cond-crash-real";
            let exe = std::env::current_exe().expect("current_exe");
            let mut child = std::process::Command::new(exe)
                .env("HYLLA_WF_COND_CRASH_CHILD", "1")
                .env("HYLLA_WF_COND_CRASH_CACHE", &base)
                .env("HYLLA_WF_COND_CRASH_RUNID", run_id)
                .args([
                    "--exact",
                    "engine::tests::real_program::ac7_sigkill_inside_conditional_arm",
                    "--nocapture",
                ])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("spawn child test process");

            // Wait until the arm body's c/s0 AND c/s1 are durably fsync'd (2 cache
            // files) — the conditional `c` itself is NOT cached yet (body incomplete).
            let start = std::time::Instant::now();
            loop {
                if count_cache_files(&base) >= 2 {
                    break;
                }
                if start.elapsed() > Duration::from_secs(30) {
                    let _ = child.kill();
                    panic!("child never durably cached c/s0,c/s1 within 30s");
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            child.kill().expect("SIGKILL child");
            let status = child.wait().expect("reap child");
            assert!(!status.success(), "child was killed, not a clean exit");

            // FRESH engine, SAME cache dir: resume re-evaluates the predicate (same
            // seed ⇒ same arm), HITS c/s0,c/s1, runs EXACTLY c/s2,c/s3, then caches the
            // conditional completion.
            let cache = StepCache::new(base);
            let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
            let spawns = fake.spawns.clone();
            let received = fake.received.clone();
            let engine = Engine::new(fake, cache, emitter().await, 4, RetryPolicy::none());
            let r = engine
                .run(spec(run_id, cond_chain_def()), CancelToken::new())
                .await
                .expect("resume");
            assert_eq!(r.status, RunStatus::Completed);
            assert_eq!(
                spawns.load(Ordering::SeqCst),
                2,
                "only c/s2,c/s3 re-run after the SIGKILL"
            );
            let keys: Vec<String> = received
                .lock()
                .unwrap()
                .iter()
                .map(|r| r.step_key.clone())
                .collect();
            assert_eq!(keys, vec!["c/s2".to_string(), "c/s3".to_string()]);
        }

        /// THE ORACLE: the step the answer re-activated records the answer's id, in
        /// the durable row, and the caused-by query on that id returns it.
        #[tokio::test]
        async fn resumed_step_started_records_the_answer_event_as_its_cause() {
            let (db, answer, _neighbour, rows) = fail_answer_neighbour_resume("run-cause").await;

            let started = row_for(&rows, "step_started", "s1");
            assert_eq!(started.caused_by.as_deref(), Some(answer.id.as_str()));

            let caused: Vec<String> = db
                .events_caused_by(answer.id.as_str())
                .await
                .expect("caused-by query")
                .into_iter()
                .map(|r| r.id)
                .collect();
            assert!(
                caused.contains(&started.id),
                "caused-by({}) = {caused:?} lacks the resumed step_started {}",
                answer.id.as_str(),
                started.id
            );
        }

        /// Ordering is not causality: the event logged BETWEEN the answer and the
        /// resume immediately precedes every resumed row, yet caused none of them,
        /// and the typed caused-by query on the answer does not return it.
        #[tokio::test]
        async fn an_ordering_only_neighbour_is_not_returned_as_caused() {
            let (db, answer, neighbour, rows) = fail_answer_neighbour_resume("run-neighbour").await;
            assert!(
                answer.id < neighbour.id,
                "the neighbour sits after the answer"
            );
            assert!(
                rows.iter().all(|r| r.id > neighbour.id.0),
                "every resumed row follows the neighbour"
            );

            assert!(
                db.events_caused_by(neighbour.id.as_str())
                    .await
                    .expect("query")
                    .is_empty(),
                "the neighbour caused nothing"
            );

            let emitter = EventEmitter::new(db, 16);
            let caused = emitter.caused_by(&answer.id).await.expect("typed query");
            assert!(!caused.is_empty(), "the answer caused the resume");
            assert!(
                caused.iter().all(|e| e.id != neighbour.id),
                "the ordering-only neighbour came back as caused: {caused:?}"
            );
            assert!(
                caused
                    .iter()
                    .all(|e| e.caused_by.as_ref() == Some(&answer.id)),
                "every returned event names the answer: {caused:?}"
            );
        }

        /// A step made ready by an upstream step's completion records THAT
        /// completion, not the answer that resumed the run and not its neighbour.
        #[tokio::test]
        async fn a_step_started_by_an_upstream_completion_records_that_completion() {
            let (_db, answer, _neighbour, rows) =
                fail_answer_neighbour_resume("run-upstream").await;
            let completed = row_for(&rows, "step_completed", "s1");
            let started = row_for(&rows, "step_started", "s2");
            assert_eq!(started.caused_by.as_deref(), Some(completed.id.as_str()));
            assert_ne!(started.caused_by.as_deref(), Some(answer.id.as_str()));
        }

        /// THE ORACLE (a): a gated run suspends and says so durably; after a
        /// restart — engine, emitter and settings handle all dropped, settings.db
        /// reopened from its file — the answer resumes it: the step after the gate
        /// receives the answer as its declared input and records the answer event
        /// as its cause, and no step before the gate spawns again.
        #[tokio::test]
        async fn a_gated_run_suspends_survives_a_restart_and_resumes_on_the_answer() {
            let tmp = TmpDir::new();
            let db_path = tmp
                .0
                .join("settings.db")
                .to_str()
                .expect("utf8")
                .to_string();
            let cache_root = tmp.0.join("cache");
            let run_id = "run-gate";
            let definition = gate_def(600_000, GateExpiry::Fail);

            let waiting_event = {
                let db = SettingsDb::open(&db_path).await.expect("open settings.db");
                let emitter = Arc::new(EventEmitter::new(db.clone(), 4096));
                let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
                let spawns = fake.spawns.clone();
                let engine = Engine::new(
                    fake,
                    StepCache::new(cache_root.clone()),
                    emitter,
                    4,
                    RetryPolicy::none(),
                );
                let report = engine
                    .run(spec(run_id, definition.clone()), CancelToken::new())
                    .await
                    .expect("first drive");
                assert_eq!(report.status, RunStatus::Suspended);
                let gate = report.suspended.expect("the suspended gate is reported");
                assert_eq!(gate.step_key, "ask");
                assert_eq!(gate.recipient, "developer");
                assert_eq!(spawns.load(Ordering::SeqCst), 2, "s0 and ask ran");

                let rows = all_rows(&db, run_id).await;
                let waiting = row_for(&rows, "human_gate_waiting", "ask");
                assert_eq!(waiting.id, gate.waiting_event.0);
                let ask_done = row_for(&rows, "step_completed", "ask");
                assert_eq!(waiting.caused_by.as_deref(), Some(ask_done.id.as_str()));
                assert!(
                    rows.iter().all(|r| !matches!(
                        r.name.as_str(),
                        "workflow_completed" | "run_failed" | "run_cancelled"
                    )),
                    "a suspended run is not terminal"
                );
                gate.waiting_event
            };
            let db = SettingsDb::open(&db_path)
                .await
                .expect("reopen settings.db");
            let emitter = Arc::new(EventEmitter::new(db.clone(), 4096));
            let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 2 }), 0));
            let spawns = fake.spawns.clone();
            let received = fake.received.clone();
            let engine = Engine::new(
                fake,
                StepCache::new(cache_root),
                emitter,
                4,
                RetryPolicy::none(),
            );

            let still = engine
                .run(spec(run_id, definition.clone()), CancelToken::new())
                .await
                .expect("re-drive before any answer");
            assert_eq!(still.status, RunStatus::Suspended);
            assert_eq!(
                still.suspended.map(|g| g.waiting_event),
                Some(waiting_event),
                "the restarted process finds the same gate"
            );
            assert_eq!(spawns.load(Ordering::SeqCst), 0);

            let resumed = engine
                .resume(
                    spec(run_id, definition),
                    "ask",
                    json!("ship it"),
                    CancelToken::new(),
                )
                .await
                .expect("resume");
            assert_eq!(resumed.status, RunStatus::Completed, "{:?}", resumed.error);

            let requests = received.lock().expect("received").clone();
            let keys: Vec<&str> = requests.iter().map(|r| r.step_key.as_str()).collect();
            assert_eq!(keys, ["next"], "steps before the gate spawn zero times");
            assert_eq!(requests[0].inputs, json!({ "answer": "ship it" }));

            let rows = all_rows(&db, run_id).await;
            let answer = row_for(&rows, "human_gate_resumed", "ask");
            assert_eq!(answer.payload, json!({ "answer": "ship it" }));
            let started = row_for(&rows, "step_started", "next");
            assert_eq!(started.caused_by.as_deref(), Some(answer.id.as_str()));
            row_for(&rows, "human_gate_waiting", "ask");
        }

        /// Two resumes race for one gate. Each drive reports only what IT did: the one whose answer
        /// settled the gate started the run, under a `run_started` caused by its own answer; the one
        /// that lost reports it never started, although the log now holds the winner's
        /// `run_started`.
        #[tokio::test]
        async fn a_resume_that_loses_its_gate_to_another_reports_it_never_started() {
            let db = SettingsDb::open_in_memory().await.expect("settings db");
            let emitter = Arc::new(EventEmitter::new(db.clone(), 4096));
            let (_tmp, cache) = cache_dir();
            let run_id = "run-gate-race";
            let definition = gate_def(600_000, GateExpiry::Fail);
            let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
            let engine = Engine::new(fake, cache, emitter, 4, RetryPolicy::none());
            let first = engine
                .run(spec(run_id, definition.clone()), CancelToken::new())
                .await
                .expect("first drive");
            assert_eq!(first.status, RunStatus::Suspended);

            let (a, b) = tokio::join!(
                engine.drive_resume(
                    spec(run_id, definition.clone()),
                    "ask",
                    json!("from a"),
                    CancelToken::new()
                ),
                engine.drive_resume(
                    spec(run_id, definition),
                    "ask",
                    json!("from b"),
                    CancelToken::new()
                ),
            );
            let (won, lost) = match (&a.start, &b.start) {
                (RunStart::Started(_), RunStart::NotStarted) => (a, b),
                (RunStart::NotStarted, RunStart::Started(_)) => (b, a),
                other => panic!("exactly one drive starts the run: {other:?}"),
            };
            assert!(
                matches!(lost.result, Err(EngineError::GateNotWaiting { .. })),
                "{:?}",
                lost.result
            );
            let report = won.result.expect("the winner drives the run");
            assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

            let RunStart::Started(started) = won.start else {
                unreachable!("matched above")
            };
            let rows = all_rows(&db, run_id).await;
            let logged = rows
                .iter()
                .find(|r| r.id == started.0)
                .expect("the reported run_started is logged");
            assert_eq!(logged.name, "run_started");
            let settled = db
                .gate_get(run_id, "ask")
                .await
                .expect("read the gate")
                .expect("the gate row stays");
            let answer = rows
                .iter()
                .find(|r| Some(r.id.as_str()) == logged.caused_by.as_deref())
                .expect("the winner's run_started names its cause");
            assert_eq!(answer.name, "human_gate_resumed");
            assert_eq!(
                Some(answer.id.as_str()),
                settled.settled_event.as_deref(),
                "the cause is the answer that settled the gate"
            );
        }

        /// THE ORACLE (b): a gate whose declared timeout lapses unanswered
        /// fires its declared `on_expiry` step, which stands in for the recipient:
        /// its output is the answer the next step receives, and it records the
        /// expiry event as its cause. A late answer is refused.
        #[tokio::test]
        async fn an_unanswered_gate_fires_its_declared_expiry_step_after_the_timeout() {
            let db = SettingsDb::open_in_memory().await.expect("settings db");
            let emitter = Arc::new(EventEmitter::new(db.clone(), 4096));
            let (_tmp, cache) = cache_dir();
            let run_id = "run-expiry";
            let definition = gate_def(600_000, GateExpiry::Step("fallback".into()));
            let fake = FakeHarness::new(|req| {
                if req.step_key == "fallback" {
                    Behavior::Ok(json!("auto-approved"), 0)
                } else {
                    Behavior::Ok(json!({ "v": 1 }), 0)
                }
            });
            let received = fake.received.clone();
            let clock = FakeClock::new();
            let engine =
                Engine::new(fake, cache, emitter, 4, RetryPolicy::none()).with_clock(clock.clock());

            let first = engine
                .run(spec(run_id, definition.clone()), CancelToken::new())
                .await
                .expect("first drive");
            assert_eq!(first.status, RunStatus::Suspended);
            clock.advance(600_000);

            let late = engine
                .resume(
                    spec(run_id, definition.clone()),
                    "ask",
                    json!("too late"),
                    CancelToken::new(),
                )
                .await;
            assert!(
                matches!(late, Err(EngineError::GateExpired { .. })),
                "{late:?}"
            );

            received.lock().expect("received").clear();
            let driven = engine
                .run(spec(run_id, definition), CancelToken::new())
                .await
                .expect("re-drive past the deadline");
            assert_eq!(driven.status, RunStatus::Completed, "{:?}", driven.error);

            let requests = received.lock().expect("received").clone();
            let keys: Vec<&str> = requests.iter().map(|r| r.step_key.as_str()).collect();
            assert_eq!(keys, ["fallback", "next"]);
            assert_eq!(requests[1].inputs, json!({ "answer": "auto-approved" }));

            let rows = all_rows(&db, run_id).await;
            let expired = row_for(&rows, "human_gate_expired", "ask");
            let started = row_for(&rows, "step_started", "fallback");
            assert_eq!(started.caused_by.as_deref(), Some(expired.id.as_str()));
            let gate = db.gate_get(run_id, "ask").await.expect("get").expect("row");
            assert_eq!(gate.status, GateStatus::Expired);
            assert_eq!(gate.settled_event.as_deref(), Some(expired.id.as_str()));
        }

        /// A gate declaring `on_expiry: fail` fails the run, naming the gate, once
        /// its timeout lapses unanswered.
        #[tokio::test]
        async fn an_unanswered_fail_gate_fails_the_run_after_the_timeout() {
            let (_tmp, cache) = cache_dir();
            let clock = FakeClock::new();
            let engine = Engine::new(
                FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0)),
                cache,
                emitter().await,
                4,
                RetryPolicy::none(),
            )
            .with_clock(clock.clock());
            let definition = gate_def(600_000, GateExpiry::Fail);
            let first = engine
                .run(
                    spec("run-fail-gate", definition.clone()),
                    CancelToken::new(),
                )
                .await
                .expect("first drive");
            assert_eq!(first.status, RunStatus::Suspended);
            clock.advance(600_000);
            let driven = engine
                .run(spec("run-fail-gate", definition), CancelToken::new())
                .await
                .expect("re-drive");
            assert_eq!(driven.status, RunStatus::Failed);
            let error = driven.error.expect("failure detail");
            assert!(
                error.contains("ask") && error.contains("developer"),
                "{error}"
            );
        }

        /// THE ORACLE for "ordering is not causality". Two events are logged before
        /// the run: the one the subscription names, and then a NON-matching one
        /// strictly after it. The activation follows BOTH — so log position cannot
        /// tell them apart — and the recorded cause names the MATCH, in the durable
        /// row and in the caused-by query, in both directions.
        #[tokio::test]
        async fn a_subscribed_activation_records_the_matched_event_not_the_later_one() {
            let db = SettingsDb::open_in_memory().await.expect("settings db");
            let emitter = Arc::new(EventEmitter::new(db.clone(), 4096));
            let (_tmp, cache) = cache_dir();

            let matched = emitter
                .emit(
                    EventName::HumanGateResumed,
                    Some("run-sub".into()),
                    Some("wf-sub".into()),
                    None,
                    json!({ "answer": "go" }),
                )
                .await
                .expect("matched");
            let later = emitter
                .emit(
                    EventName::AuditDiscrepancy,
                    Some("run-sub".into()),
                    None,
                    None,
                    json!({}),
                )
                .await
                .expect("later");
            assert!(matched.id < later.id, "the non-match is logged LATER");

            let report = ok_engine(emitter, cache)
                .run(
                    spec("run-sub", sub_def(&["human_gate_resumed"])),
                    CancelToken::new(),
                )
                .await
                .expect("run");
            assert_eq!(report.status, RunStatus::Completed);

            let rows = rows_after(&db, &later.id, "run-sub").await;
            let started = row_for(&rows, "step_started", "handler");
            assert!(
                started.id > later.id.0,
                "the activation must FOLLOW the non-matching event for this to prove anything"
            );
            assert_eq!(started.caused_by.as_deref(), Some(matched.id.as_str()));
            assert_ne!(started.caused_by.as_deref(), Some(later.id.as_str()));

            let caused: Vec<String> = db
                .events_caused_by(matched.id.as_str())
                .await
                .expect("caused-by")
                .into_iter()
                .map(|r| r.id)
                .collect();
            assert!(
                caused.contains(&started.id),
                "caused-by({}) = {caused:?} lacks the activation {}",
                matched.id.as_str(),
                started.id
            );
            assert!(
                db.events_caused_by(later.id.as_str())
                    .await
                    .expect("caused-by")
                    .is_empty(),
                "the immediately-preceding non-match caused nothing"
            );
        }

        /// The positive control on the matcher: the same definition, the same run,
        /// the SAME non-matching event — and with no match logged the handler never
        /// activates. Without this the test above would pass on a subscriber that
        /// activates on everything.
        #[tokio::test]
        async fn an_unmatched_event_activates_nothing() {
            let db = SettingsDb::open_in_memory().await.expect("settings db");
            let emitter = Arc::new(EventEmitter::new(db.clone(), 4096));
            let (_tmp, cache) = cache_dir();

            emitter
                .emit(
                    EventName::AuditDiscrepancy,
                    Some("run-nomatch".into()),
                    None,
                    None,
                    json!({}),
                )
                .await
                .expect("non-match");

            let report = ok_engine(emitter, cache)
                .run(
                    spec("run-nomatch", sub_def(&["human_gate_resumed"])),
                    CancelToken::new(),
                )
                .await
                .expect("run");
            assert_eq!(report.status, RunStatus::Completed);

            let rows = db
                .events_after(None, Some("run-nomatch"), None)
                .await
                .expect("read back")
                .items;
            assert!(
                rows.iter().any(|r| r.step_key.as_deref() == Some("s0")),
                "the scheduled step did run"
            );
            assert!(
                rows.iter()
                    .all(|r| r.step_key.as_deref() != Some("handler")),
                "a dormant handler with no match must never activate: {:?}",
                rows.iter().map(|r| &r.name).collect::<Vec<_>>()
            );
        }

        /// A name that IS declared but was never seeded — the open registry — works
        /// exactly like a seeded one. Nothing about the engine knows either name.
        #[tokio::test]
        async fn a_user_declared_event_name_drives_a_subscription() {
            let db = SettingsDb::open_in_memory().await.expect("settings db");
            let emitter = Arc::new(EventEmitter::new(db.clone(), 4096));
            let (_tmp, cache) = cache_dir();

            let name = emitter
                .declare_event("tillsyn_escalated", EventScope::Verification, None)
                .await
                .expect("declare");
            let matched = emitter
                .emit(name, Some("run-open".into()), None, None, json!({}))
                .await
                .expect("emit");

            let report = ok_engine(emitter, cache)
                .run(
                    spec("run-open", sub_def(&["tillsyn_escalated"])),
                    CancelToken::new(),
                )
                .await
                .expect("run");
            assert_eq!(report.status, RunStatus::Completed);

            let rows = rows_after(&db, &matched.id, "run-open").await;
            let started = row_for(&rows, "step_started", "handler");
            assert_eq!(started.caused_by.as_deref(), Some(matched.id.as_str()));
        }

        /// Two matching events logged before the run: the handler is one step, so
        /// it spawns ONCE, caused by the first match — never two racing spawns of
        /// one step key.
        #[tokio::test]
        async fn two_matching_events_activate_the_handler_once() {
            let db = SettingsDb::open_in_memory().await.expect("settings db");
            let emitter = Arc::new(EventEmitter::new(db.clone(), 4096));
            let (_tmp, cache) = cache_dir();
            let mut ids = Vec::new();
            for answer in ["go", "go again"] {
                let e = emitter
                    .emit(
                        EventName::HumanGateResumed,
                        Some("run-twice".into()),
                        Some("wf-sub".into()),
                        None,
                        json!({ "answer": answer }),
                    )
                    .await
                    .expect("matched");
                ids.push(e.id);
            }
            let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 30));
            let received = fake.received.clone();
            let engine = Engine::new(fake, cache, emitter, 4, RetryPolicy::none());
            let report = engine
                .run(
                    spec("run-twice", sub_def(&["human_gate_resumed"])),
                    CancelToken::new(),
                )
                .await
                .expect("run");
            assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

            let handler_spawns = received
                .lock()
                .expect("received")
                .iter()
                .filter(|r| r.step_key == "handler")
                .count();
            assert_eq!(handler_spawns, 1, "one handler step, one spawn");
            let rows = rows_after(&db, &ids[1], "run-twice").await;
            let started = row_for(&rows, "step_started", "handler");
            assert_eq!(started.caused_by.as_deref(), Some(ids[0].as_str()));
        }

        /// Each step an unselected arm declares is logged `step_skipped`, caused by
        /// the selection, and folds to the Skipped column; the selected arm's step
        /// is never logged skipped.
        #[tokio::test]
        async fn an_unselected_arms_steps_are_logged_skipped() {
            let db = SettingsDb::open_in_memory().await.expect("settings db");
            let emitter = Arc::new(EventEmitter::new(db.clone(), 4096));
            let (_tmp, cache) = cache_dir();
            let d = cond_def(Inputs::new(), vec![arm(Some("false"), "t"), arm(None, "d")]);
            let fake = FakeHarness::new(|_| Behavior::Ok(json!({ "v": 1 }), 0));
            let engine = Engine::new(fake, cache, emitter.clone(), 4, RetryPolicy::none());
            let r = engine
                .run(seeded_spec("run-skip", d, 1), CancelToken::new())
                .await
                .expect("run");
            assert_eq!(r.status, RunStatus::Completed);

            let rows = all_rows(&db, "run-skip").await;
            let gate = row_for(&rows, "gate_passed", "c");
            let skipped = row_for(&rows, "step_skipped", "c/t");
            assert_eq!(skipped.caused_by.as_deref(), Some(gate.id.as_str()));
            assert_eq!(
                skipped.payload,
                json!({ "arm_index": 0, "selected_arm": 1 })
            );
            assert!(
                rows.iter()
                    .all(|r| !(r.name == "step_skipped" && r.step_key.as_deref() == Some("c/d"))),
                "the selected arm's step is not skipped"
            );

            let evs = emitter
                .events_after(None, Some("run-skip"), None)
                .await
                .expect("evs");
            let board = Board::fold(&evs.items);
            assert_eq!(board.column_of("c/t"), Some(Column::Skipped));
            assert_eq!(board.column_of("c/d"), Some(Column::Done));
        }
    }
}
