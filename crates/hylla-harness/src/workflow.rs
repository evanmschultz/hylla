//! Production [`AgentSpawner`] — the workflow→harness keystone (unit W9-E).
//!
//! [`WorkflowAgentSpawner`] is the ONE concrete impl of `hylla-workflow`'s
//! [`AgentSpawner`] port: every `agent`/`judge`/`fusion`/`audit` leaf the engine
//! drives resolves HERE to a real isolated `RunDir` spawn under a per-spawn lagom
//! authority mint, then promotes its transcript to `audit.db` before returning.
//! The dependency edge is one-way (`hylla-harness → hylla-workflow`): the engine
//! never sees this crate (its manifest-guard tests stay green), so provider-purity
//! of the workflow crate holds and the spawner is injected through the port.
//!
//! ## Per-call lifecycle (each is fail-loud, typed, pre-process where it can be)
//!
//! 1. **Route** — look the [`AgentRoute`] up by `agent_type`; a miss is a typed
//!    failure BEFORE any process/dir is created (DF-4: this crate reads no
//!    settings/env — the route table is fully resolved by the caller). The
//!    request's [`SpawnAuthority`] needs no check: it is non-optional, so an
//!    unauthorized request cannot be built.
//! 2. **Fresh child run id** — a unique UUIDv7 (the audit `run_id`), seeding its
//!    OWN [`RunDir`] (zero parent-config inheritance).
//! 3. **Authority mint** — [`compile_authority_overlay`] pins
//!    `artifact_id`+`branch`+`version_pin=snapshot:<N>` on every kept tool;
//!    [`mint_and_seed`] persists the [`MintRecord`] + a `.mcp.json` seed
//!    referencing ONLY that record; [`verify_authority_pins`] re-checks the pins
//!    against the PERSISTED record. Widening is typed [`GateError::Widen`].
//! 4. **Isolated spawn** — cwd + every config/auth target forced under the seeded
//!    tree; seeds materialized durably (incl. [`SensitiveCopy`] legs); the real
//!    [`SpawnEngine`] drives the selected adapter's [`PreparedSpawn`] under the
//!    mode's parser. The engine's `CancelToken` bridges to the harness
//!    `CancellationToken` inside ONE `select!` — no leaked relay task.
//! 5. **Promote-before-return** — EVERY terminal [`RunOutcome`]
//!    (success/failed/timed-out/cancelled) is promoted to `audit.db` (real
//!    transcript xxHash64, marker→audit→GC ordering) BEFORE the outcome is
//!    returned; only THEN is the rundir GC'd.
//! 6. **Disposition** — success: terminal text parsed as JSON (else `String`);
//!    missing text = typed failure (DF-5). Non-success: the promoted child
//!    `audit_run_id` rides [`AgentSpawnError::FailedAudited`]. The spawner and
//!    `spawn_route` give [`AgentSpawnError::EndUnknown`] for a child not proven gone, whatever
//!    the run returned.
//!
//! [`WorkflowAgentSpawner::prepare_route`] stops after step 4 and hands back a
//! [`PreparedAgentRun`]; [`PreparedAgentRun::run`] does steps 5 and 6 and also says what
//! became of the child ([`ChildFate`]).
//!
//! Startup crash recovery runs [`WorkflowAgentSpawner::recover`] once
//! ([`recover_pending_promotions`]); every per-run recovery error is surfaced in
//! the returned report, never silently dropped.
//!
//! [`MintRecord`]: crate::gate::MintRecord
//! [`SensitiveCopy`]: crate::seed::SensitiveCopy
//! [`PreparedSpawn`]: crate::adapters::PreparedSpawn

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::time::{SystemTime, UNIX_EPOCH};

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::Value;
use thiserror::Error;
use tokio::io::AsyncWriteExt;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use xxhash_rust::xxh64::xxh64;

use hylla_audit::{AuditDb, RunMeta};
use hylla_llm::fence_untrusted;
use hylla_workflow::{
    AgentOutcome, AgentSpawnError, AgentSpawnRequest, AgentSpawner, CancelToken, SpawnAuthority,
};

use crate::adapters::{AdapterError, HarnessKind, SeedFile, adapter_for};
use crate::deny::BuiltinDenySet;
use crate::gate::{
    CardScope, GateError, NodeScope, Policy, RouteScope, SnapshotPin, SpawnScope, ToolDef,
    UpstreamCommand, compile_authority_overlay, load_mint, materialize_authority_upstream,
    mint_and_seed, verify_authority_pins, verify_upstream_authority,
};
use crate::lagom_gate::GateProgram;
use crate::outcome::{OutcomeStatus, RunOutcome};
use crate::parse::parser_for_mode;
use crate::profile::{HarnessProfile, OutputMode};
use crate::promote::{
    PromoteError, RecoveryReport, promote_on_completion, recover_pending_promotions,
};
use crate::rundir::{ExtraSeedError, ExtraSeedFile, RunDir, RunDirError, SeededRunDir};
use crate::seed::{SensitiveCopyError, SpawnCredentials};
use crate::spawn::{ChildFate, SpawnEngine, SpawnError, SpawnRequest, TracedRun};

/// The lagom `.mcp.json` server key every seeded spawn uses (matches the isolated
/// server name the adapters render into their generated config).
const SERVER_NAME: &str = "hylla";

/// One fully-resolved spawn recipe, keyed by `agent_type` in the route table. The
/// caller (a wiring/service crate) resolves EVERYTHING from `settings.db`/env
/// up-front and hands it in whole — this crate reads no settings/env itself
/// (DF-4), so a route carries the harness profile, the trusted task text, the
/// model/agent identity, the sealed base policy, the pin-tool schema list, the
/// upstream launch command, and the (non-serialized) spawn credentials.
#[derive(Debug, Clone)]
pub struct AgentRoute {
    /// Which harness drives this agent type.
    pub kind: HarnessKind,
    /// The validated 10-field profile (cwd + config targets are re-forced under
    /// the per-run tree at spawn; `mcp_seed` is replaced by the minted gate seed).
    pub profile: HarnessProfile,
    /// The TRUSTED prompt/task text handed to the harness (final positional arg).
    pub task_text: String,
    /// Model id recorded on the audit run.
    pub model: String,
    /// Isolated agent id recorded on the audit run.
    pub agent_id: String,
    /// Sealed capability CEILING — the lagom policy the route names, resolved from
    /// `settings.db`; the per-spawn overlay only ever NARROWS it.
    pub base_policy: Policy,
    /// The route's DECLARED builtin-tool deny set, the one its `deny_set_ref`
    /// names. Reaches the adapter verbatim.
    ///
    /// This is a SECOND, WEAKER mechanism than [`Self::base_policy`], and the two
    /// must not be read as one. The sealed policy governs Hylla's OWN MCP tools
    /// and is enforced server-side with pinned arguments; this list governs the
    /// harness's BUILTIN tools, which never reach Hylla at all, and is enforced
    /// only by the harness itself refusing the call.
    pub deny_tools: BuiltinDenySet,
    /// Live `tools/list` [`ToolDef`]s the authority compiler reads to detect the
    /// authority shape and lagom `validate` confirms pins against.
    pub pin_tools: Vec<ToolDef>,
    /// The upstream command the minted refire seed wraps (e.g. `hylla serve`). The
    /// per-request authority tuple is APPENDED to it at spawn
    /// ([`materialize_authority_upstream`]) — a route that hand-writes an authority
    /// flag here is a fail-loud [`GateError::UpstreamAuthorityPresent`].
    pub upstream: UpstreamCommand,
    /// Opt-in (WFAUTH-3): bind a FIXED GDD write identity on the upstream —
    /// `--session-id <child_run_id>`. REQUIRED for any route whose sealed base keeps
    /// a `WgS` write tool: `hylla-mcp::authority_gate::enforce_write_authority`
    /// refuses a bound write whose serve-side identity is absent
    /// (`McpError::WriteIdentityRequired`). Left `false` for read-only routes so a
    /// researcher/enrichment spawn pins no session band.
    ///
    /// The id is the fresh per-spawn `child_run_id`, so each spawn owns its OWN
    /// working band; a band another still-pinned session owns is a fail-loud
    /// `SessionIdentityMismatch` (cleared only by `hylla_gdd_resume`/`_abandon`) —
    /// never a silent adoption.
    pub bind_gdd_identity: bool,
    /// The ONE work card this spawn may reach. `Some` pins it, with [`Self::agent_id`] as
    /// the author, on every kept card tool AND on the serve argv; `None` binds no card,
    /// and a ceiling keeping a card tool then refuses ([`GateError::UnboundCardTool`]).
    pub card_id: Option<String>,
    /// The ONE node this spawn may write. `Some` pins it, with its claim holder, on
    /// every kept tool declaring them, and a ceiling keeping no `node_id` tool then
    /// refuses ([`GateError::UnpinnableNodeScope`]); `None` binds no node.
    pub node: Option<NodeScope>,
    /// The route's DECLARED reasoning effort, handed to the adapter verbatim. `None` declares
    /// none and the harness runs its own default.
    pub effort: Option<String>,
    /// Spawn-time auth (NON-serialized; redacted Debug) reconciled by the adapter.
    pub credentials: SpawnCredentials,
    /// Extra OPAQUE files seeded into the run tree BEFORE spawn (usage-skills wiring):
    /// rendered onboarding/agent-protocol skills the caller (a wiring crate that
    /// MAY dep `hylla-mcp`) rendered and handed down as bytes. This crate stays content-agnostic
    /// (no `hylla-mcp` edge). Empty = no extra seeds. Each dest is RunDir-relative and
    /// containment-checked at [`SeededRunDir::seed_extra`].
    pub extra_seed_files: Vec<ExtraSeedFile>,
}

/// Typed spawner failures across the mint→seed→spawn→promote lifecycle. Each is
/// branch-able (never string-matched); the trait boundary folds the infra
/// variants into [`AgentSpawnError::Spawn`] and the terminal-disposition path
/// constructs [`AgentSpawnError::FailedAudited`] directly (it carries the audit id).
#[derive(Debug, Error)]
pub enum WorkflowSpawnError {
    /// No [`AgentRoute`] registered for the request's `agent_type` — refused
    /// BEFORE any process/dir creation (DF-4).
    #[error("no route registered for agent_type `{0}`")]
    UnknownAgentType(String),
    /// The per-spawn authority mint/verify failed (widening, partial tuple,
    /// schema drift, pin drift, …).
    #[error("authority gate: {0}")]
    Gate(#[from] GateError),
    /// Seeding the isolated run dir failed.
    #[error("run dir: {0}")]
    RunDir(#[from] RunDirError),
    /// The selected adapter refused to build a spawn plan (isolation/auth/output
    /// contract unmet).
    #[error("adapter: {0}")]
    Adapter(#[from] AdapterError),
    /// A generated seed file / transcript read failed.
    #[error("io at {path}: {source}")]
    Io {
        /// The path whose fs op failed.
        path: Utf8PathBuf,
        /// The underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// Materializing a credential copy failed.
    #[error("credential copy: {0}")]
    Credential(#[from] SensitiveCopyError),
    /// Seeding an extra opaque file (usage skill) into the run tree failed — a containment
    /// reject (absolute/`..`-escaping dest) or an I/O error, fail-loud BEFORE spawn.
    #[error("extra seed: {0}")]
    ExtraSeed(#[from] ExtraSeedError),
    /// The spawn engine failed before a terminal disposition (exec/io/teardown).
    #[error("spawn engine: {0}")]
    Engine(#[from] SpawnError),
    /// Promoting the finished run's transcript to `audit.db` failed.
    #[error("audit promotion: {0}")]
    Promote(#[from] PromoteError),
    /// The minted MCP seed has no object entry for the server the host environment is for, or
    /// that entry already names an environment — refused rather than spawn a server reading a
    /// store nobody chose.
    #[error("minted MCP seed has no `{server}` entry free to take the host environment")]
    ServerEntryMissing {
        /// The server key looked for.
        server: String,
    },
    /// The route's harness has no MCP-config reference to a variable of its own environment, so
    /// a server secret could reach its server only by writing the value to disk.
    #[error(
        "harness {kind:?} cannot pass the server secret(s) {names:?} by reference; \
         refusing to write their values into its MCP config"
    )]
    ServerSecretUnsupported {
        /// The route's harness.
        kind: HarnessKind,
        /// The secret variable names, never their values.
        names: Vec<String>,
    },
    /// A server secret names a variable the harness's own environment, or the server's plain
    /// environment, already sets; either choice would hand one side a value nobody chose.
    #[error("server secret `{name}` collides with a variable already set for the spawn")]
    ServerSecretCollision {
        /// The colliding variable name.
        name: String,
    },
    /// A SUCCESS-disposition run produced no terminal text (DF-5) — the run WAS
    /// promoted, so the caller receives this via [`AgentSpawnError::FailedAudited`].
    #[error("successful run produced no terminal text (DF-5)")]
    MissingTerminalText,
    /// A POST-TERMINAL infra failure (engine teardown drain/reap timeout, or the
    /// transcript could not be read for promotion) struck AFTER the child produced
    /// output but BEFORE promotion. The rundir tree is RETAINED (Drop-GC disarmed)
    /// so the audit trail is not lost — recovery re-drives it where a durable marker
    /// exists, else this RETAINED `rundir` path IS the surface. NO DATA LOSS.
    #[error("post-terminal infra failure; rundir retained at {rundir}: {cause}")]
    RetainedAfterTerminal {
        /// The retained rundir root (fsync'd transcript + configs intact).
        rundir: Utf8PathBuf,
        /// The underlying failure that forced retention (boxed to keep the enum small).
        #[source]
        cause: Box<WorkflowSpawnError>,
    },
}

/// Fold an infra failure into the port's [`AgentSpawnError::Spawn`] (the run never
/// reached a promoted terminal disposition, so no audit id rides).
fn as_spawn<E: Into<WorkflowSpawnError>>(e: E) -> AgentSpawnError {
    AgentSpawnError::Spawn(e.into().to_string())
}

/// Fold a POST-TERMINAL infra failure into the port error while RETAINING the run
/// tree: `rundir` (Drop-GC already disarmed by the caller via `into_kept`) carries
/// the fsync'd transcript + configs so recovery/inspection can pick the run up — NO
/// DATA LOSS. Surfaces through [`AgentSpawnError::Spawn`] (no promoted audit id yet —
/// the failure PREVENTED promotion; the retained path names where the trail lives).
fn as_spawn_retained(rundir: Utf8PathBuf, cause: WorkflowSpawnError) -> AgentSpawnError {
    as_spawn(WorkflowSpawnError::RetainedAfterTerminal {
        rundir,
        cause: Box::new(cause),
    })
}

/// The concrete [`AgentSpawner`]: a resolved route table + shared spawn engine +
/// open `audit.db` + the run-tree base dir + the environment every agent's MCP
/// server is launched with + the Hylla binary that gates it (all caller-resolved
/// — no env reads here).
///
/// No `Debug`: [`AuditDb`] is a live db handle that does not implement it. Cheap
/// to [`Clone`] (engine semaphore + audit handle are `Arc`-shared).
#[derive(Clone)]
pub struct WorkflowAgentSpawner {
    routes: HashMap<String, AgentRoute>,
    engine: SpawnEngine,
    audit: AuditDb,
    base: Utf8PathBuf,
    server: ServerEnv,
    gate: GateProgram,
}

/// What every agent's MCP server is launched with: plain variables written into its config, and
/// secrets the config only references.
#[derive(Clone, Default)]
struct ServerEnv {
    plain: BTreeMap<String, String>,
    secrets: BTreeMap<String, String>,
}

impl WorkflowAgentSpawner {
    /// Build the spawner from a fully-resolved route table (keyed by `agent_type`),
    /// a bounded [`SpawnEngine`], an open [`AuditDb`], the run-tree `base`
    /// directory, `server_env` and `gate` (all resolved by the caller — DF-4).
    ///
    /// `server_env` is what the SPAWNING host hands every agent's MCP server — its own
    /// resolved state root, so an agent reads and writes the store its run does. It lands in
    /// the generated MCP config's server entry and nowhere else: not the harness process's
    /// environment, not the persisted mint. A route cannot reach it.
    ///
    /// `gate` is the Hylla binary every agent's MCP entry launches to serve its minted record;
    /// the host passes its own.
    pub fn new(
        routes: HashMap<String, AgentRoute>,
        engine: SpawnEngine,
        audit: AuditDb,
        base: impl Into<Utf8PathBuf>,
        server_env: BTreeMap<String, String>,
        gate: GateProgram,
    ) -> Self {
        Self {
            routes,
            engine,
            audit,
            base: base.into(),
            server: ServerEnv {
                plain: server_env,
                secrets: BTreeMap::new(),
            },
            gate,
        }
    }

    /// Secret variables every agent's MCP server needs, name to value. The MCP config names
    /// each one only as a reference the harness expands from its own environment, and the value
    /// rides that environment alone, so no file in the run tree ever holds it. A harness with no
    /// such reference refuses the spawn.
    #[must_use]
    pub fn with_server_secrets(mut self, secrets: BTreeMap<String, String>) -> Self {
        self.server.secrets = secrets;
        self
    }

    /// Startup crash recovery: re-drive every owed transcript promotion under the
    /// run-tree base ([`recover_pending_promotions`]). Errors ride in the returned
    /// report (per-dir isolation) — call once at startup and surface every one.
    pub async fn recover(&self) -> Result<RecoveryReport, PromoteError> {
        recover_pending_promotions(&self.audit, &self.base).await
    }

    /// Drive ONE spawn under a route the CALLER built for this request, bypassing
    /// the table. For a caller whose route varies per step instance (task text,
    /// agent identity, spawn-time credentials) — values a per-`agent_type` table
    /// cannot hold without collapsing every step onto one.
    pub fn spawn_route(
        &self,
        route: AgentRoute,
        req: AgentSpawnRequest,
        cancel: CancelToken,
    ) -> impl Future<Output = Result<AgentOutcome, AgentSpawnError>> + Send + 'static {
        spawn_one(self.host(), route, req, cancel)
    }

    /// Make ONE run ready under a route the CALLER built, as [`Self::spawn_route`] does, and
    /// stop before its process starts. It gives the errors `spawn_route` gives before then.
    /// Drive the result with [`PreparedAgentRun::run`], or drop it to remove its tree.
    pub fn prepare_route(
        &self,
        route: AgentRoute,
        req: AgentSpawnRequest,
    ) -> impl Future<Output = Result<PreparedAgentRun, AgentSpawnError>> + Send + 'static {
        prepare_one(self.host(), route, req)
    }

    fn host(&self) -> SpawnHost {
        SpawnHost {
            engine: self.engine.clone(),
            audit: self.audit.clone(),
            base: self.base.clone(),
            server: self.server.clone(),
            gate: self.gate.clone(),
        }
    }

    /// Closes, as killed, every server run `agent_id` still holds open. For a caller that has
    /// just ended every process serving that agent: a killed server cannot close its own run.
    ///
    /// # Errors
    /// The audit write failed; the runs stay open.
    pub async fn close_killed_serves(
        &self,
        agent_id: &str,
    ) -> Result<Vec<String>, hylla_audit::AuditError> {
        close_killed_serves(&self.audit, agent_id).await
    }

    /// Records on `audit_run_id` why its caller judged a run failed that ended well — `verdict`,
    /// then the end of the agent's own final text — and returns that reason, so the audit row and
    /// the surfaced error say the same thing.
    ///
    /// # Errors
    /// The audit write failed or was refused; the reason is not recorded.
    pub async fn record_caller_verdict(
        &self,
        audit_run_id: &str,
        verdict: &str,
        output: &Value,
    ) -> Result<String, hylla_audit::AuditError> {
        let detail = caller_verdict_detail(verdict, output);
        self.audit
            .record_failure_detail(audit_run_id, &detail)
            .await?;
        Ok(detail)
    }
}

/// The spawner's shared state, owned by one spawn's future.
struct SpawnHost {
    engine: SpawnEngine,
    audit: AuditDb,
    base: Utf8PathBuf,
    server: ServerEnv,
    gate: GateProgram,
}

/// `verdict`, then the end of the agent's final text: the words it finished on.
fn caller_verdict_detail(verdict: &str, output: &Value) -> String {
    let text = match output {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    if text.trim().is_empty() {
        format!("{verdict}\nresult: empty")
    } else {
        format!(
            "{verdict}\n{}",
            failure_section("result", text.as_bytes(), 0)
        )
    }
}

/// The outcome a run gets when its server was killed rather than let close it.
const KILLED_SERVE_OUTCOME: &str = "killed";

/// Closes `agent_id`'s still-open server runs as killed. A server keeps no transcript file, so
/// the digest is that of the empty stream, as its own close records.
async fn close_killed_serves(
    audit: &AuditDb,
    agent_id: &str,
) -> Result<Vec<String>, hylla_audit::AuditError> {
    audit
        .close_abandoned_live_runs(
            agent_id,
            &hylla_audit::LiveRunFinish {
                ended_ms: now_ms(),
                outcome: KILLED_SERVE_OUTCOME.to_owned(),
                usage_json: "{}".to_owned(),
                transcript_xxh64: format!("{:016x}", xxh64(b"", 0)),
            },
        )
        .await
}

impl AgentSpawner for WorkflowAgentSpawner {
    fn spawn(
        &self,
        req: AgentSpawnRequest,
        cancel: CancelToken,
    ) -> impl Future<Output = Result<AgentOutcome, AgentSpawnError>> + Send {
        // Sync prelude clones everything the future owns, so the returned future is
        // `'static` + `Send` (drivable inside the engine's `JoinSet`, no `&self`).
        let host = self.host();
        let route = self.routes.get(&req.agent_type).cloned();
        async move {
            let route = route.ok_or_else(|| {
                as_spawn(WorkflowSpawnError::UnknownAgentType(req.agent_type.clone()))
            })?;
            spawn_one(host, route, req, cancel).await
        }
    }
}

/// Drive ONE routed agent spawn end-to-end (owned args ⇒ `'static` future): prepare it, run it,
/// and hand back its result, read with its child's fate by [`AgentRunEnd::into_port_result`].
/// See the module docs for the six-step lifecycle.
async fn spawn_one(
    host: SpawnHost,
    route: AgentRoute,
    req: AgentSpawnRequest,
    cancel: CancelToken,
) -> Result<AgentOutcome, AgentSpawnError> {
    let prepared = prepare_one(host, route, req).await?;
    prepared.run(cancel, None).await.into_port_result()
}

/// One agent run made ready and not yet started: its own seeded tree, its minted and verified
/// authority, and its spawn plan with every seed on disk. Made by
/// [`WorkflowAgentSpawner::prepare_route`] and driven by [`Self::run`].
///
/// It owns its seeded tree, so dropping it unrun removes the tree, as a refused spawn does, and
/// no process ever starts. No `Debug`: it holds the audit handle, which has none.
pub struct PreparedAgentRun {
    engine: SpawnEngine,
    request: SpawnRequest,
    output_mode: OutputMode,
    promotion: Promotion,
}

/// What the promote leg needs once the engine has returned. It holds the seeded tree, whose
/// Drop removes the tree on every path that neither promotes nor keeps it.
struct Promotion {
    audit: AuditDb,
    seeded: SeededRunDir,
    child_run_id: String,
    authority: SpawnAuthority,
    route: AgentRoute,
    req: AgentSpawnRequest,
}

/// How one prepared run ended: its result, and what became of its child.
#[derive(Debug)]
pub struct AgentRunEnd {
    /// What [`WorkflowAgentSpawner::spawn_route`] returns for the same run, except that the
    /// spawner gives [`AgentSpawnError::EndUnknown`] in its place when [`Self::fate`] is
    /// [`ChildFate::Unconfirmed`].
    pub result: Result<AgentOutcome, AgentSpawnError>,
    /// What the engine says became of the child process. A transcript, promotion, audit or
    /// parse error after the engine returned changes [`Self::result`], never this.
    pub fate: ChildFate,
}

impl AgentRunEnd {
    /// The result to hand a workflow engine for this run, read with its child's fate.
    ///
    /// A caller that drives [`PreparedAgentRun::run`] itself uses this, so its engine sees what
    /// [`WorkflowAgentSpawner`] would return for the same run. A child whose end is not proven
    /// ([`ChildFate::Unconfirmed`]) gives [`AgentSpawnError::EndUnknown`], whatever the run
    /// returned: the engine never retries it, so no second agent starts beside a child that may
    /// still live. A reaped or never-started child gives the result as it is, its audit run id
    /// intact.
    ///
    /// An unconfirmed child after a timeout, a cancel or a failed wait, or after a normal exit
    /// whose output drain then failed or ran out (a helper left in the group may hold a pipe),
    /// comes with an engine error, which the promote leg returns before it promotes anything. A
    /// leader that exited normally, whose output drained, and whose group was not seen empty
    /// comes with `Ok`: the audit says the run completed, since its output and exit were
    /// recorded, yet the group was not seen empty, so the answer is still an unknown end. Its
    /// text names the audit run.
    pub fn into_port_result(self) -> Result<AgentOutcome, AgentSpawnError> {
        match (self.fate, self.result) {
            (ChildFate::Unconfirmed, Err(err)) => Err(AgentSpawnError::EndUnknown(err.to_string())),
            (ChildFate::Unconfirmed, Ok(outcome)) => Err(AgentSpawnError::EndUnknown(format!(
                "the run returned (audit {}), but its child was not seen to end",
                outcome.audit_run_id.as_deref().unwrap_or("none")
            ))),
            (ChildFate::LeaderReaped | ChildFate::NeverSpawned, result) => result,
        }
    }
}

impl PreparedAgentRun {
    /// The folder the child will start in: this run's own workspace inside its seeded tree,
    /// never the spawner's base.
    pub fn workspace(&self) -> &Utf8Path {
        &self.request.cwd
    }

    /// The child run id, which is also the audit run id the run is promoted under.
    pub fn run_id(&self) -> &str {
        &self.promotion.child_run_id
    }

    /// Drive the run to its end, promote it, and say what became of its child.
    ///
    /// `spawned` is fired once, right after the program starts; when no process starts it is
    /// dropped unfired, so only a received value means "did spawn". The future owns
    /// everything it touches, so it is `Send` and `'static`.
    pub fn run(
        self,
        cancel: CancelToken,
        spawned: Option<oneshot::Sender<()>>,
    ) -> impl Future<Output = AgentRunEnd> + Send + 'static {
        run_prepared(self, cancel, spawned)
    }
}

/// The first half of one spawn: everything before the engine is driven. It starts no process.
/// Every early return leaves the seeded tree to its Drop-GC.
async fn prepare_one(
    host: SpawnHost,
    route: AgentRoute,
    req: AgentSpawnRequest,
) -> Result<PreparedAgentRun, AgentSpawnError> {
    let SpawnHost {
        engine,
        audit,
        base,
        server,
        gate: gate_program,
    } = host;
    // (1) Authority — carried by type, so there is nothing to refuse here.
    let authority: SpawnAuthority = req.authority.clone();

    // (2) Fresh child run id + its own isolated seeded tree.
    let child_run_id = Uuid::now_v7().to_string();
    let seeded = RunDir::new(&base, child_run_id.clone())
        .seed()
        .await
        .map_err(as_spawn)?;

    // (2b) Seed the route's extra OPAQUE files (rendered usage skills) into the run tree
    // DURABLY, still in the seed leg BEFORE any process is spawned. A containment reject
    // (absolute/`..`-escaping dest) returns early ⇒ `seeded` Drop-GCs (no process ever ran).
    seeded
        .seed_extra(&route.extra_seed_files)
        .await
        .map_err(as_spawn)?;

    // (3) Compile + mint + persist + verify the per-spawn authority. Any failure
    // returns early ⇒ `seeded` Drop-GCs (no process ever spawned).
    let scope = SpawnScope {
        workflow_id: authority.workflow_id.clone(),
        artifact_id: authority.artifact_id.clone(),
        branch: req.branch.clone(),
        snapshot: SnapshotPin::Concrete(req.snapshot),
        card: route.card_id.clone().map(|card_id| CardScope {
            card_id,
            agent_id: route.agent_id.clone(),
        }),
        node: route.node.clone(),
        route: Some(RouteScope {
            agent_type: req.agent_type.clone(),
            model: route.model.clone(),
        }),
    };
    let compiled = compile_authority_overlay(&scope, &route.base_policy, &route.pin_tools)
        .map_err(as_spawn)?;
    // (3b) WFAUTH-2: materialize THIS request's authority into the UPSTREAM argv, so
    // the wrapped `hylla serve` binds its own server-side authority instead of
    // serving unrestricted. The route's `upstream` is STATIC (one recipe, every
    // spawn); the scope is per-request, so the bound argv is minted here and the
    // refire seed carries it (`seed_mcp_config` reads `record.resolved.upstream`).
    // A GDD route additionally binds THIS spawn's fixed write identity (WFAUTH-3);
    // read-only routes bind none.
    let session_id = route.bind_gdd_identity.then_some(child_run_id.as_str());
    let bound_upstream =
        materialize_authority_upstream(&scope, &route.upstream, session_id).map_err(as_spawn)?;
    let gate = mint_and_seed(
        &seeded,
        child_run_id.clone(),
        &route.base_policy,
        Some(&compiled.overlay),
        bound_upstream,
        SERVER_NAME,
        &gate_program,
    )
    .await
    .map_err(as_spawn)?;
    // Verify pins AND the bound upstream argv against the PERSISTED record (loaded
    // from disk, not the in-memory return) — a tampered/drifted mint never serves
    // trusted-as-is, on either the agent-visible pins or the server-side binding.
    let persisted = load_mint(&gate.record_path).await.map_err(as_spawn)?;
    verify_authority_pins(&scope, &route.base_policy, &route.pin_tools, &persisted)
        .map_err(as_spawn)?;
    verify_upstream_authority(&scope, &route.upstream, session_id, &persisted).map_err(as_spawn)?;

    // (4) Build the spawn plan: cwd + every config/auth target forced under the
    // seeded tree; the minted lagom seed replaces the route's placeholder mcp_seed.
    let mut profile = route.profile.clone();
    profile.cwd = None; // ⇒ adapters resolve cwd to the seeded workspace
    profile.config_seed.mcp_seed = with_server_env(
        gate.mcp_seed.clone(),
        SERVER_NAME,
        &server.plain,
        &server.secrets,
        route.kind,
    )
    .map_err(as_spawn)?;
    profile.config_seed.config_dir = run_config_dir(route.kind, &seeded);
    let output_mode = profile.output_mode;

    // Compose the delivered prompt: trusted task_text + (when present) the fenced
    // untrusted upstream inputs, so judge/fusion nodes actually receive their
    // candidates (FINDING 1). Empty inputs ⇒ task_text unchanged.
    let prompt = compose_prompt(&route.task_text, &req.inputs);

    // Adapter is dropped BEFORE any await (it is not `Send`); `PreparedSpawn` is
    // fully owned, so the future stays `Send`.
    let mut prepared = {
        let adapter = adapter_for(route.kind);
        adapter
            .prepare_spawn(
                &profile,
                &seeded,
                &prompt,
                &route.deny_tools,
                &route.credentials,
                route.effort.as_deref(),
            )
            .map_err(as_spawn)?
    };
    add_server_secrets(&mut prepared.request.env, &server.secrets).map_err(as_spawn)?;

    // Materialize seeds durably (credential-free files then the sensitive copies).
    for f in &prepared.seed_files {
        write_seed(f).await.map_err(as_spawn)?;
    }
    for c in &prepared.sensitive_copies {
        c.materialize().map_err(as_spawn)?;
    }
    Ok(PreparedAgentRun {
        engine,
        request: prepared.request,
        output_mode,
        promotion: Promotion {
            audit,
            seeded,
            child_run_id,
            authority,
            route,
            req,
        },
    })
}

/// The second half of one spawn: drive the engine, then promote. The engine's fate is kept
/// apart from the result, so a later error changes only the result.
async fn run_prepared(
    run: PreparedAgentRun,
    cancel: CancelToken,
    spawned: Option<oneshot::Sender<()>>,
) -> AgentRunEnd {
    let PreparedAgentRun {
        engine,
        request,
        output_mode,
        promotion,
    } = run;
    // (5) Drive the real engine, bridging cancel WITHOUT a leaked relay task: the
    // engine's `CancelToken` and the harness `CancellationToken` are joined inside
    // ONE `select!` — when the workflow token fires we cancel the harness token
    // (once) and keep awaiting the same run future (tree-kill happens inside it).
    let parser = parser_for_mode(output_mode);
    let harness_cancel = CancellationToken::new();
    let started_ms = now_ms();
    let drive = engine.run_traced(request, parser, harness_cancel.clone(), spawned);
    let mut run_fut = std::pin::pin!(drive);
    let mut bridged = false;
    let traced = loop {
        tokio::select! {
            biased;
            res = &mut run_fut => break res,
            _ = cancel.cancelled(), if !bridged => {
                harness_cancel.cancel();
                bridged = true;
            }
        }
    };
    let ended_ms = now_ms();
    let TracedRun { result, fate } = traced;
    let result = finish(promotion, result, fate, started_ms, ended_ms).await;
    AgentRunEnd { result, fate }
}

/// Everything after the engine returned: retain or promote the tree, close the agent's killed
/// server runs when its group is known gone, and read the disposition. A teardown timeout, a
/// transcript read failure or a promote that fails after its marker keeps the tree for recovery.
/// A successful promote removes it; every other path leaves it to its Drop-GC.
///
/// The promoted row says the run completed: the leader's own output and exit were recorded.
/// That is a different fact from the group being seen empty, which `fate` carries. Only a
/// group known gone lets an open server run be closed as killed.
async fn finish(
    promotion: Promotion,
    outcome: Result<RunOutcome, SpawnError>,
    fate: ChildFate,
    started_ms: i64,
    ended_ms: i64,
) -> Result<AgentOutcome, AgentSpawnError> {
    let Promotion {
        audit,
        seeded,
        child_run_id,
        authority,
        route,
        req,
    } = promotion;
    // Engine outcome. A teardown TIMEOUT (drain/reap) struck AFTER the child produced
    // a transcript ⇒ RETAIN the tree so its audit trail is not lost (FINDING 2, NO
    // DATA LOSS). Pre-terminal engine errors (empty argv, zero timeout, exec failure)
    // precede any output ⇒ their tree is worthless, Drop-GC as before.
    let outcome: RunOutcome = match outcome {
        Ok(outcome) => outcome,
        Err(e @ (SpawnError::DrainTimeout | SpawnError::ReapTimeout { .. })) => {
            let kept = seeded.into_kept();
            return Err(as_spawn_retained(kept.root().to_path_buf(), e.into()));
        }
        Err(e) => return Err(as_spawn(e)),
    };

    // Real transcript xxHash64 (read BEFORE `promote_on_completion` consumes the
    // rundir); the promote path fsyncs + markers + promotes + GCs.
    let transcript = seeded.transcript();
    let transcript_bytes = match tokio::fs::read(transcript.as_std_path()).await {
        Ok(bytes) => bytes,
        // Post-terminal read failure: RETAIN the tree (its fsync'd transcript is the
        // audit trail) rather than Drop-GC it — the retained path names the surface
        // (FINDING 2, NO DATA LOSS).
        Err(source) => {
            let io = WorkflowSpawnError::Io {
                path: transcript.clone(),
                source,
            };
            let kept = seeded.into_kept();
            return Err(as_spawn_retained(kept.root().to_path_buf(), io));
        }
    };
    let transcript_xxh64 = format!("{:016x}", xxh64(&transcript_bytes, 0));

    // FINDING 3: a SUCCESS disposition with NO terminal text is returned as a failure
    // (DF-5, below) — stamp the PROMOTED audit outcome "missing_result" so the audit
    // truth matches the returned failure instead of a dishonest "ok".
    let missing_result =
        matches!(outcome.status, OutcomeStatus::Success) && outcome.result_text.is_none();
    let outcome_str = if missing_result {
        "missing_result".to_string()
    } else {
        outcome_label(outcome.status).to_string()
    };
    let failure_detail = failure_detail(&outcome, &transcript_bytes, missing_result);

    let run_meta = RunMeta {
        run_id: child_run_id.clone(),
        workflow_id: Some(authority.workflow_id.clone()),
        agent_id: route.agent_id.clone(),
        run_kind: req.agent_type.clone(),
        step_key: Some(req.step_key.clone()),
        harness: harness_label(route.kind).to_string(),
        model: route.model.clone(),
        started_ms,
        ended_ms: Some(ended_ms),
        outcome: outcome_str,
        usage_json: usage_json(&outcome),
        transcript_xxh64,
        // The whole floor the adapter just stamped, never a reference: the asset
        // stays editable, so a pointer would later describe a policy that never
        // ran. Always `Some`: every route names its floor (`BuiltinDenySet` has
        // no `Default`), so an empty one is the floor this spawn ran under.
        applied_deny_json: Some(route.deny_tools.audit_json()),
        failure_detail: failure_detail.clone(),
        workflow_run_id: Some(req.run_id.clone()),
        output_bytes: Some(output_bytes(outcome.result_text.as_deref())),
    };

    // Promote EVERY terminal disposition BEFORE returning — success OR failure.
    // No per-agent contribution rows: one spawn cannot see its share of the run.
    // The run's shares are computed once the run ends, from every agent's
    // `output_bytes`, into the run's `workflow_audits` report.
    promote_on_completion(&audit, seeded, run_meta, Vec::new(), &outcome.events)
        .await
        .map_err(as_spawn)?;
    // A reaped leader means its group was seen empty after a normal exit, or was sent the kill
    // at a timeout or cancel. A server run still open then is closed as killed by rule: a server
    // in that group could not close it. Nobody watched a server die, and a server that left the
    // group may still live. An unconfirmed fate means a helper, the MCP server among them, may
    // still live in the group: its run stays open, which is all anyone knows of it, and the port
    // answer is an unknown end. Closing such a row later is owned by card
    // unsafe-an-agent-record-left-starting-or-living-is-never-cleaned-2026-11-21. A
    // never-started child left no server: the close finds no run of its fresh agent id.
    if fate != ChildFate::Unconfirmed {
        close_killed_serves(&audit, &route.agent_id)
            .await
            .map_err(|err| AgentSpawnError::FailedAudited {
                detail: format!("close the agent's killed server runs: {err}"),
                audit_run_id: child_run_id.clone(),
            })?;
    }

    // (6) Disposition. Success ⇒ parse terminal text (DF-5: missing = failure,
    // audited). Non-success ⇒ FailedAudited carrying the promoted child audit id.
    let with_reason = |head: String| match &failure_detail {
        Some(reason) => format!("{head}\n{reason}"),
        None => head,
    };
    match outcome.status {
        OutcomeStatus::Success => match outcome.result_text {
            Some(text) => Ok(AgentOutcome {
                output: parse_output(text),
                audit_run_id: Some(child_run_id),
            }),
            None => Err(AgentSpawnError::FailedAudited {
                detail: with_reason(WorkflowSpawnError::MissingTerminalText.to_string()),
                audit_run_id: child_run_id,
            }),
        },
        other => Err(AgentSpawnError::FailedAudited {
            detail: with_reason(format!(
                "agent run terminal disposition: {}",
                outcome_label(other)
            )),
            audit_run_id: child_run_id,
        }),
    }
}

/// Bytes of the terminal answer an agent returned, `0` when it returned none: the size an
/// end-of-run audit shares contribution by. Saturates rather than wraps, which no answer a
/// process can hold reaches.
fn output_bytes(result_text: Option<&str>) -> i64 {
    result_text.map_or(0, |text| i64::try_from(text.len()).unwrap_or(i64::MAX))
}

/// The most of any one source of a failed run's reason that is kept. The END is kept, where a
/// process states its cause; the text says how much was cut.
const FAILURE_SECTION_LIMIT: usize = 4 * 1024;

/// Why a run that did not succeed stopped, in the agent's own words: its exit code, its terminal
/// result, its stderr, and — only when both of those are empty — the end of its transcript.
/// `None` for a run that succeeded with a result.
fn failure_detail(outcome: &RunOutcome, transcript: &[u8], missing_result: bool) -> Option<String> {
    if matches!(outcome.status, OutcomeStatus::Success) && !missing_result {
        return None;
    }
    let mut lines = Vec::new();
    if let Some(code) = outcome.exit_code {
        lines.push(format!("exit code: {code}"));
    }
    let result = outcome
        .result_text
        .as_deref()
        .filter(|t| !t.trim().is_empty());
    if let Some(text) = result {
        lines.push(failure_section("result", text.as_bytes(), 0));
    }
    let stderr = &outcome.stderr;
    if !stderr.text.trim().is_empty() {
        lines.push(failure_section(
            "stderr",
            stderr.text.as_bytes(),
            stderr.truncated_bytes,
        ));
    }
    if result.is_none() && stderr.text.trim().is_empty() {
        if transcript.iter().all(u8::is_ascii_whitespace) {
            lines.push("stdout and stderr were both empty".to_owned());
        } else {
            lines.push(failure_section("transcript", transcript, 0));
        }
    }
    Some(lines.join("\n"))
}

/// The last [`FAILURE_SECTION_LIMIT`] bytes of `bytes` under `name`, naming every byte cut —
/// `already_cut` plus whatever this bound drops.
fn failure_section(name: &str, bytes: &[u8], already_cut: u64) -> String {
    let from = bytes.len().saturating_sub(FAILURE_SECTION_LIMIT);
    let tail = String::from_utf8_lossy(&bytes[from..]);
    let tail = tail.trim_end();
    let cut = already_cut + from as u64;
    if cut == 0 {
        format!("{name}: {tail}")
    } else {
        format!(
            "{name} (last {} bytes; {cut} earlier bytes cut): {tail}",
            bytes.len() - from
        )
    }
}

/// `seed` with `env` set as the `server` entry's `env` table — the MCP-config channel a harness
/// launches that server with — and each of `secrets` named there only as `${NAME}`, which Claude
/// Code expands from its own environment when it starts the server
/// (code.claude.com/docs/en/mcp, "Environment variable expansion"). The values never enter the
/// seed. Codex and omp get no such reference here, so a secret on either is refused rather than
/// written to disk. Nothing to add leaves the seed as it was. A seed with no object entry under
/// `server`, or one already carrying `env`, is refused: either would hand the server an
/// environment nobody chose.
fn with_server_env(
    mut seed: Value,
    server: &str,
    env: &BTreeMap<String, String>,
    secrets: &BTreeMap<String, String>,
    kind: HarnessKind,
) -> Result<Value, WorkflowSpawnError> {
    if env.is_empty() && secrets.is_empty() {
        return Ok(seed);
    }
    if !secrets.is_empty() && kind != HarnessKind::Claude {
        return Err(WorkflowSpawnError::ServerSecretUnsupported {
            kind,
            names: secrets.keys().cloned().collect(),
        });
    }
    let missing = || WorkflowSpawnError::ServerEntryMissing {
        server: server.to_owned(),
    };
    let entry = seed
        .get_mut("mcpServers")
        .and_then(|servers| servers.get_mut(server))
        .and_then(Value::as_object_mut)
        .ok_or_else(missing)?;
    if entry.contains_key("env") {
        return Err(missing());
    }
    if let Some(name) = secrets.keys().find(|k| env.contains_key(*k)) {
        return Err(WorkflowSpawnError::ServerSecretCollision { name: name.clone() });
    }
    let literal = env
        .iter()
        .map(|(k, v)| (k.clone(), Value::String(v.clone())));
    let referenced = secrets
        .keys()
        .map(|k| (k.clone(), Value::String(format!("${{{k}}}"))));
    entry.insert(
        "env".to_owned(),
        Value::Object(literal.chain(referenced).collect()),
    );
    Ok(seed)
}

/// Puts each server secret's value into the harness process environment, where the reference
/// [`with_server_env`] wrote resolves.
fn add_server_secrets(
    env: &mut BTreeMap<String, String>,
    secrets: &BTreeMap<String, String>,
) -> Result<(), WorkflowSpawnError> {
    for (name, value) in secrets {
        match env.get(name) {
            Some(own) if own != value => {
                return Err(WorkflowSpawnError::ServerSecretCollision { name: name.clone() });
            }
            _ => {
                env.insert(name.clone(), value.clone());
            }
        }
    }
    Ok(())
}

/// Parse a success run's terminal text as JSON when it is valid, else preserve it
/// verbatim as a JSON string (DF-5) — never fail-loud on non-JSON agent text.
fn parse_output(text: String) -> Value {
    serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text))
}

/// Compose the child's final prompt (W9-E FINDING 1): the route's TRUSTED `task_text`
/// ALONE when the request carries no upstream `inputs`, else `task_text` with the
/// serde-serialized `inputs` wrapped in the canonical hylla-llm ⟪HYLLA_DATA⟫
/// injection fence. Upstream agent outputs are UNTRUSTED — without this a judge/fusion
/// node never SEES its candidates (they were resolved into `req.inputs` upstream but
/// dropped here). The clause-before-data fence contract lives in
/// [`hylla_llm::fence_untrusted`] (canonical); reused verbatim, never forked.
fn compose_prompt(task_text: &str, inputs: &Value) -> String {
    if inputs_is_empty(inputs) {
        return task_text.to_string();
    }
    // `to_string_pretty` on a `Value` is infallible in practice; the compact
    // `to_string` fallback keeps this total without an `unwrap` panic vector.
    let serialized = serde_json::to_string_pretty(inputs).unwrap_or_else(|_| inputs.to_string());
    fence_untrusted(task_text, &serialized)
}

/// Whether resolved `inputs` carry nothing to deliver: JSON `null`, an empty object,
/// or an empty array. A non-empty scalar/object/array is real upstream data ⇒ fenced.
fn inputs_is_empty(inputs: &Value) -> bool {
    match inputs {
        Value::Null => true,
        Value::Object(m) => m.is_empty(),
        Value::Array(a) => a.is_empty(),
        _ => false,
    }
}

/// The seeded per-harness config dir forced onto the profile (all config targets
/// live under the run tree — isolation).
fn run_config_dir(kind: HarnessKind, run: &SeededRunDir) -> Utf8PathBuf {
    match kind {
        HarnessKind::Claude => run.claude(),
        HarnessKind::Codex => run.codex_home(),
        HarnessKind::Omp => run.omp_profile(),
    }
}

/// Audit `harness` label for a [`HarnessKind`].
fn harness_label(kind: HarnessKind) -> &'static str {
    match kind {
        HarnessKind::Claude => "claude",
        HarnessKind::Codex => "codex",
        HarnessKind::Omp => "omp",
    }
}

/// Audit `outcome` label for a terminal [`OutcomeStatus`].
fn outcome_label(status: OutcomeStatus) -> &'static str {
    match status {
        OutcomeStatus::Success => "ok",
        OutcomeStatus::Failed => "error",
        OutcomeStatus::SchemaInvalid => "schema_invalid",
        OutcomeStatus::McpInjectionFailed => "mcp_injection_failed",
        OutcomeStatus::TimedOut => "timed_out",
        OutcomeStatus::Killed => "killed",
        OutcomeStatus::Cancelled => "cancelled",
    }
}

/// Opaque `usage_json` for the audit run (verbatim; never parsed by audit).
fn usage_json(outcome: &RunOutcome) -> String {
    match &outcome.usage {
        Some(u) => serde_json::to_string(u).unwrap_or_else(|_| "{}".to_string()),
        None => "{}".to_string(),
    }
}

/// Wall clock as epoch-millis `i64` (the audit crate takes caller-supplied
/// timestamps; reading the clock is not an env read — DF-4 unaffected).
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

/// Write one generated [`SeedFile`] durably (create parents, write, fsync) BEFORE
/// spawn so the harness reads a complete config. The parent config dirs are
/// already seeded (unit H2); `create_dir_all` covers any nested seed path.
async fn write_seed(f: &SeedFile) -> Result<(), WorkflowSpawnError> {
    let io = |source: std::io::Error| WorkflowSpawnError::Io {
        path: f.path.clone(),
        source,
    };
    if let Some(parent) = f.path.parent() {
        tokio::fs::create_dir_all(parent.as_std_path())
            .await
            .map_err(io)?;
    }
    let mut file = tokio::fs::File::create(f.path.as_std_path())
        .await
        .map_err(io)?;
    file.write_all(f.contents.as_bytes()).await.map_err(io)?;
    file.sync_all().await.map_err(io)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A caller's verdict carries the END of the agent's final text, bounded, naming what was
    /// cut; JSON output is quoted as the agent wrote it.
    #[test]
    fn a_caller_verdict_keeps_the_end_of_the_agents_final_text() {
        let verdict = "the agent finished without an accepted submit";
        let said = serde_json::json!({ "submitted": true, "summary": "prices a quote" });
        let detail = caller_verdict_detail(verdict, &said);
        assert_eq!(detail, format!("{verdict}\nresult: {said}"));

        let long = format!("{}TAIL", "x".repeat(FAILURE_SECTION_LIMIT * 2));
        let detail = caller_verdict_detail(verdict, &Value::String(long.clone()));
        assert!(detail.starts_with(verdict), "{detail}");
        assert!(detail.ends_with("TAIL"), "the end is kept");
        assert!(
            detail.len() < verdict.len() + FAILURE_SECTION_LIMIT + 100,
            "bounded: {}",
            detail.len()
        );
        assert!(
            detail.contains(&format!(
                "{} earlier bytes cut",
                long.len() - FAILURE_SECTION_LIMIT
            )),
            "{detail}"
        );

        assert_eq!(
            caller_verdict_detail(verdict, &Value::String("  ".into())),
            format!("{verdict}\nresult: empty")
        );
    }

    /// The host environment lands on the named server's entry, and a seed with nowhere free to
    /// take it is refused rather than spawned without it.
    #[test]
    fn server_env_lands_on_the_named_entry_or_refuses() {
        let seed = serde_json::json!({ "mcpServers": { "hylla": { "command": "lagom" } } });
        let env = BTreeMap::from([("K".to_owned(), "/v".to_owned())]);
        let none = BTreeMap::new();
        let out = with_server_env(seed.clone(), "hylla", &env, &none, HarnessKind::Codex)
            .expect("entry present");
        assert_eq!(
            out["mcpServers"]["hylla"]["env"],
            serde_json::json!({ "K": "/v" })
        );
        assert_eq!(out["mcpServers"]["hylla"]["command"], "lagom");

        assert_eq!(
            with_server_env(seed.clone(), "hylla", &none, &none, HarnessKind::Claude)
                .expect("empty"),
            seed
        );
        for refused in [
            serde_json::json!({ "mcpServers": {} }),
            serde_json::json!({ "mcpServers": { "hylla": "lagom" } }),
            serde_json::json!({ "mcpServers": { "hylla": { "env": {} } } }),
        ] {
            assert!(matches!(
                with_server_env(refused, "hylla", &env, &none, HarnessKind::Claude),
                Err(WorkflowSpawnError::ServerEntryMissing { .. })
            ));
        }
    }

    /// A secret reaches the seed as a `${NAME}` reference and never as its value; the value
    /// joins the harness process environment only.
    #[test]
    fn a_server_secret_is_written_by_reference_and_rides_the_process_env() {
        const VALUE: &str = "never-on-disk-5d1";
        let seed = serde_json::json!({ "mcpServers": { "hylla": { "command": "lagom" } } });
        let env = BTreeMap::from([("K".to_owned(), "/v".to_owned())]);
        let secrets = BTreeMap::from([("EMBED_KEY".to_owned(), VALUE.to_owned())]);
        let out = with_server_env(seed, "hylla", &env, &secrets, HarnessKind::Claude)
            .expect("claude expands references");
        assert_eq!(
            out["mcpServers"]["hylla"]["env"],
            serde_json::json!({ "K": "/v", "EMBED_KEY": "${EMBED_KEY}" })
        );
        assert!(!out.to_string().contains(VALUE), "{out}");

        let mut process = BTreeMap::from([("OTHER".to_owned(), "x".to_owned())]);
        add_server_secrets(&mut process, &secrets).expect("no collision");
        assert_eq!(process.get("EMBED_KEY").map(String::as_str), Some(VALUE));

        let mut clash = BTreeMap::from([("EMBED_KEY".to_owned(), "other".to_owned())]);
        assert!(matches!(
            add_server_secrets(&mut clash, &secrets),
            Err(WorkflowSpawnError::ServerSecretCollision { name }) if name == "EMBED_KEY"
        ));
        let shadow = BTreeMap::from([("EMBED_KEY".to_owned(), "/v".to_owned())]);
        let seed = serde_json::json!({ "mcpServers": { "hylla": { "command": "lagom" } } });
        assert!(matches!(
            with_server_env(seed, "hylla", &shadow, &secrets, HarnessKind::Claude),
            Err(WorkflowSpawnError::ServerSecretCollision { .. })
        ));
    }

    /// A harness with no reference syntax refuses a secret, naming it, instead of writing it.
    #[test]
    fn a_harness_without_references_refuses_a_server_secret() {
        let secrets = BTreeMap::from([("EMBED_KEY".to_owned(), "v".to_owned())]);
        for kind in [HarnessKind::Codex, HarnessKind::Omp] {
            let seed = serde_json::json!({ "mcpServers": { "hylla": { "command": "lagom" } } });
            match with_server_env(seed, "hylla", &BTreeMap::new(), &secrets, kind) {
                Err(WorkflowSpawnError::ServerSecretUnsupported { names, .. }) => {
                    assert_eq!(names, ["EMBED_KEY"]);
                }
                other => panic!("{kind:?}: expected a refusal, got {other:?}"),
            }
        }
    }

    /// DF-5 JSON branch: valid JSON terminal text becomes that JSON value.
    #[test]
    fn parse_output_uses_json_when_valid() {
        assert_eq!(
            parse_output(r#"{"summary":"ok","n":2}"#.to_string()),
            serde_json::json!({ "summary": "ok", "n": 2 })
        );
    }

    /// DF-5 fallback branch: non-JSON terminal text is preserved as a string.
    #[test]
    fn parse_output_falls_back_to_string() {
        assert_eq!(
            parse_output("just plain text".to_string()),
            Value::String("just plain text".to_string())
        );
    }

    /// FINDING 1 (c): empty inputs (null / `{}` / `[]`) ⇒ task_text ALONE, no fence.
    #[test]
    fn compose_prompt_empty_inputs_is_task_text_alone() {
        for empty in [Value::Null, serde_json::json!({}), serde_json::json!([])] {
            let got = compose_prompt("do the task", &empty);
            assert_eq!(
                got, "do the task",
                "empty inputs {empty:?} ⇒ task_text alone"
            );
            assert!(
                !got.contains(hylla_llm::HYLLA_DATA_OPEN),
                "no fence for {empty:?}"
            );
        }
    }

    /// FINDING 1 (b): non-empty inputs ⇒ the canonical hylla-llm fence, task_text
    /// OUTSIDE (before) the fenced block, the untrusted inputs INSIDE it. Locked to
    /// `fence_untrusted` output so the format is never silently forked.
    #[test]
    fn compose_prompt_fences_nonempty_inputs_via_hylla_llm_contract() {
        let inputs = serde_json::json!({ "candidate": "alpha" });
        let got = compose_prompt("judge these", &inputs);
        let serialized = serde_json::to_string_pretty(&inputs).unwrap();
        assert_eq!(
            got,
            fence_untrusted("judge these", &serialized),
            "reuses the contract"
        );
        // task_text is trusted instruction text and precedes the (last) fence block.
        let open = got.rfind(hylla_llm::HYLLA_DATA_OPEN).expect("fence open");
        let close = got.rfind(hylla_llm::HYLLA_DATA_CLOSE).expect("fence close");
        assert!(
            got.find("judge these").unwrap() < open,
            "task_text precedes the fence"
        );
        assert!(open < close, "open precedes close");
        assert!(
            got[open..close].contains("\"alpha\""),
            "untrusted inputs sit inside the fence"
        );
    }

    /// Every terminal disposition maps to a distinct, stable audit label.
    #[test]
    fn outcome_labels_are_distinct_and_stable() {
        assert_eq!(outcome_label(OutcomeStatus::Success), "ok");
        assert_eq!(outcome_label(OutcomeStatus::Failed), "error");
        assert_eq!(outcome_label(OutcomeStatus::TimedOut), "timed_out");
        assert_eq!(outcome_label(OutcomeStatus::Cancelled), "cancelled");
        assert_eq!(outcome_label(OutcomeStatus::Killed), "killed");
    }

    /// `as_spawn` folds an infra error into the port's `Spawn` variant (no audit
    /// id — the run never reached a promoted terminal disposition).
    #[test]
    fn as_spawn_folds_to_spawn_variant() {
        let e = as_spawn(WorkflowSpawnError::UnknownAgentType("x".into()));
        assert!(matches!(e, AgentSpawnError::Spawn(_)), "got {e:?}");
    }

    fn outcome() -> AgentOutcome {
        AgentOutcome {
            output: Value::String("done".into()),
            audit_run_id: Some("audit-1".into()),
        }
    }

    /// A child not proven gone reads as an unknown end, carrying the run's own error. Fails if
    /// the fold passes the error through as an ordinary, retryable one.
    #[test]
    fn an_unconfirmed_child_with_an_error_is_an_unknown_end() {
        let end = AgentRunEnd {
            result: Err(AgentSpawnError::Spawn("reap timed out".into())),
            fate: ChildFate::Unconfirmed,
        };
        match end.into_port_result() {
            Err(AgentSpawnError::EndUnknown(detail)) => {
                assert!(detail.contains("reap timed out"), "{detail}");
            }
            other => panic!("expected EndUnknown, got {other:?}"),
        }
    }

    /// Even a result that reads well is an unknown end while the child is not proven gone.
    /// Fails if the fold trusts the result over the fate, or drops the run's audit id.
    #[test]
    fn an_unconfirmed_child_with_an_outcome_is_an_unknown_end() {
        let end = AgentRunEnd {
            result: Ok(outcome()),
            fate: ChildFate::Unconfirmed,
        };
        match end.into_port_result() {
            Err(AgentSpawnError::EndUnknown(detail)) => {
                assert!(detail.contains("audit-1"), "{detail}");
            }
            other => panic!("expected EndUnknown, got {other:?}"),
        }
    }

    /// A reaped or never-started child leaves the result untouched. Fails if the fold marks
    /// these ends unknown, or changes their result.
    #[test]
    fn a_known_child_fate_keeps_the_result() {
        for fate in [ChildFate::LeaderReaped, ChildFate::NeverSpawned] {
            let ok = AgentRunEnd {
                result: Ok(outcome()),
                fate,
            }
            .into_port_result();
            assert_eq!(ok.expect("an outcome"), outcome(), "{fate:?}");
            let err = AgentRunEnd {
                result: Err(AgentSpawnError::Spawn("exec failed".into())),
                fate,
            }
            .into_port_result();
            match err {
                Err(AgentSpawnError::Spawn(m)) => assert_eq!(m, "exec failed", "{fate:?}"),
                other => panic!("{fate:?}: expected Spawn, got {other:?}"),
            }
            let audited = AgentRunEnd {
                result: Err(AgentSpawnError::FailedAudited {
                    detail: "agent failed".into(),
                    audit_run_id: "audit-2".into(),
                }),
                fate,
            }
            .into_port_result();
            match audited {
                Err(AgentSpawnError::FailedAudited { audit_run_id, .. }) => {
                    assert_eq!(audit_run_id, "audit-2", "{fate:?}");
                }
                other => panic!("{fate:?}: expected FailedAudited, got {other:?}"),
            }
        }
    }
}
