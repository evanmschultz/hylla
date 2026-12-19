//! Wiring layer: DECLARED definitions in `settings.db` → an executable run.
//!
//! # Why a separate crate
//!
//! `hylla-harness` refuses a `hylla-settings` dependency by **layering ruling**, not by compile
//! constraint: `Cargo.toml:3-4` ("no hylla-settings dep — typed serde boundary instead") and
//! `settings_boundary.rs:1-33`. `hylla-settings` carries no `hylla-harness` edge, so that
//! dependency WOULD compile — the ban is architectural. That boundary names a caller "sitting
//! above both" that reads the declaration and injects it downward. This crate is that caller,
//! and it is the only place the four seams (`hylla-settings`, `hylla-harness`,
//! `hylla-workflow`, `hylla-audit`) are permitted to meet.
//!
//! Layering held here: this crate depends on those; none depends back. Compare the one-way
//! edges harness already documents (`hylla-harness/Cargo.toml:22` `lagom-core`, :33
//! `hylla-workflow`).
//!
//! # HARDCODE NOTHING (supreme)
//!
//! Every module below RESOLVES and ENFORCES a user declaration; none may embed one. No workflow,
//! route, fusion, judge, hook, isolation policy, or failure taxonomy may be compiled in. `judge`
//! and `fusion` are shipped DEFINITIONS composed from the six `hylla_workflow::def::Node`
//! variants — never primitives, never a match arm here. A missing or malformed declaration is a
//! typed [`RuntimeError`] surfacing the real cause upward; never a default, never a fallback.

pub use hylla_sessions::fork_lock;

pub mod admission;

/// Agent end: an ended agent's record is ended, then its unfinished duties are marked.
pub mod agent_end;

/// Agent start: one agent program started headless for one prompt, recorded, and ended.
mod agent_start;
pub use agent_start::{
    AdmissionAnswer, AdmissionRead, AgentStartError, DrawAgent, DrawnAgent, TakenBy,
    board_admission, check_agent_hosts, draw_agent,
};

/// Audit retention: the core's pass that prunes `audit.db` by the declared window, at start and
/// once a day.
pub mod audit_retention;

/// Board connection: an agent's MCP entry to the board, minted from its agent type's lagom limit.
pub mod board_connection;
pub mod board_watch;
pub use board_connection::{
    FolderLeft, MintSaved, MintSavedError, RecordLeft, SavedConnection, mint_saved,
};
pub mod command_run;
mod graph_connection;
mod graph_target;

/// Launch: one agent program started in this terminal under one saved record that holds its name
/// and short id, bound living while it runs and ended when it exits.
#[cfg(unix)]
pub mod launch;
#[cfg(unix)]
pub use launch::{
    AGENT_NAME_VAR, AGENT_TYPE_VAR, BOARD_SERVER, ChildEnd, ChildSpec, LaunchAsk, LaunchCalls,
    LaunchError, LaunchFault, LaunchListError, LaunchPreview, LaunchStep, LaunchType, LaunchWho,
    Launched, PreviewProgram, PromptFileError, PromptFileFault, PromptFrom, RecordState, Starting,
    StopSignal, TerminalSignals, TookOver, child_spec, launch_agent, launch_preview, launch_types,
    save_call, start_scope,
};

/// Launch rows: the start profiles and start components a launch in one folder may pick from.
#[cfg(unix)]
pub mod launch_rows;
#[cfg(unix)]
pub use launch_rows::{LaunchRows, RowComponent, RowProfile, launch_rows};

/// Settings ready: the shipped agent types and start rows seeded before a host reads one.
pub mod settings_ready;
pub use settings_ready::{ReadyError, SettingsReady, settings_ready};
pub mod one_line;

/// Core host: the functions the core calls at its start and on each tick, the real host that calls them, and a host for tests.
pub mod core_host;

/// End decision: whether Hylla may end an agent by itself, from facts the caller passes in.
pub mod end_decision;

/// Start folder: the folder an agent starts in, made or given, holding only its chosen files.
pub mod start_folder;

/// The gate every spawned agent's MCP entry launches runs inside the host's own Hylla binary.
/// Re-exported so a host names its program and answers the gate argv without a harness edge.
pub use hylla_harness::{
    GATE_SUBCOMMAND, GateInvocation, GateProgram, LagomGateError, gate_invocation,
};
mod board_gate_deadline;
pub use board_gate_deadline::serve_gate;

/// Generation prompt: the declared `(group, node_type, action)` key → a spawn's task text.
///
/// Owns the only route from a persisted `prompt_templates` body to `SpawnInputs.task_text`.
/// `hylla-harness` cannot read `hylla-settings`, so the delivery belongs above both — here. An
/// undeclared group and an undeclared template are DISTINCT typed refusals; neither is defaulted.
pub mod generation_prompt;

/// Upstream: the LIVE `tools/list` probe supplying a route's real tool definitions.
///
/// Owns the only production `ToolDef` producer. The in-process MCP registry cannot serve here —
/// it carries no input schema, and a schema-less definition loses its argument pins to a printed
/// gap rather than a refusal.
pub mod upstream;

/// Routes: declared agent kind → the harness tuple that runs it.
///
/// Owns resolution of `hylla_workflow::def::Node::Agent` kinds against `settings.db` harness
/// profiles, producing `hylla_harness::AgentRoute`s. The named D2.5 gap: engine and spawner both
/// exist, nothing maps between them. Unknown kind = fail loud, never a default route.
pub mod routes;

/// Serve binding: what the RUN hands every `hylla serve` it starts — its own resolved state root
/// and the prompt profile its artifact was ingested under. Never a route's to declare.
pub mod serve_binding;

/// Step spawning: one declared step instance → one fully-formed harness spawn.
///
/// Owns the join of a route's row-derived half with each step instance's own task text, identity
/// and spawn-time credentials.
pub mod step;

/// One-node dispatch: Hylla reads the ready feed and each node's context, and hands each agent
/// ONE node with its grounding in its prompt and a write pinned to that node.
mod node_dispatch;

/// Run audit: a finished run's agents → the deterministic audit report, recorded in `audit.db`.
///
/// Called by the hosts that hold `audit.db` once a drive returns a terminal disposition; the drive
/// leg itself is handed no route to `audit.db`.
pub mod run_audit;

/// Work projection: a run's events → run and card nodes in `work.db`.
///
/// The board is a projection of the work graph; the event log stays the causal record. Columns
/// come from the declared vocabulary, and every move is a versioned write.
pub mod work_projection;

/// Run: compose the resolved pieces and execute.
///
/// Owns assembly of `hylla_workflow::Engine` + `hylla_harness::WorkflowAgentSpawner` + the
/// `hylla_audit` lifecycle into one entry point — the assembly site the engine has never had.
/// Wiring only, so a workflow's shape stays entirely in the user's definition.
pub mod run {
    use std::collections::{BTreeMap, HashMap};
    use std::path::PathBuf;
    use std::sync::Arc;

    use hylla_audit::{AdmissionLineage, AdmissionRecord, AuditDb};
    use hylla_config::providers::{EnvVarName, resolve_secret_from_env};
    use hylla_config::{Cascade, DataDirs};
    use hylla_harness::{AuthMode, GateProgram, HarnessProfile, SpawnEngine, WorkflowAgentSpawner};
    use hylla_settings::{GateStatus, ReplayBinding, SettingsDb};
    use hylla_work::Author;
    use hylla_workflow::engine::RunAdmission;
    use hylla_workflow::{
        CancelToken, Engine, EventEmitter, RetryPolicy, RunReport, RunSpec, RunStart, StepCache,
        WorkflowDefinition,
    };

    use crate::RuntimeError;
    use crate::admission::{AdmissionError, admit, check_ancestry, mint_resume_child};
    use crate::routes::{RouteInputs, lower_route};
    use crate::step::{RenderedPrompts, StepSpawner, declared_routes, resolve_step_credentials};
    use crate::work_projection::{ProjectionError, WorkProjection};

    /// Declaration-site label for a NAME that came from a `settings.db` harness row rather than
    /// the config cascade. Not an env-var name and never resolved — it only tells an operator
    /// WHERE the rejected declaration lives, and it must stay inside the canonical config-key
    /// domain or [`EnvVarName::parse`] replaces it wholesale.
    const DECLARED_BY: &str = "harness_profile";

    /// Injects the DECLARED api-key variable's value into a LOCAL CLONE, at spawn time.
    ///
    /// WHY A CLONE: the value must reach `profile.env` for the adapter's api-key gate and reach
    /// nothing else. A settings-sourced row carries an EMPTY `env` because settings refuses a
    /// declared VALUE at persist; resolving onto a caller-owned clone keeps that refusal intact —
    /// the resolved map is spawn-scoped and no write path can see it.
    ///
    /// WHY HERE: `hylla-harness` may read neither `hylla-settings` (layering ruling) nor the
    /// process environment (`xtask env-guard`), so the caller sitting above both owns the join.
    ///
    /// HARDCODES NOTHING: the variable NAME is whatever `api.key_env_var` declares. A
    /// non-api-key profile is returned unchanged — synthesizing a key for it would invent auth
    /// the user did not declare.
    ///
    /// # Errors
    /// [`RuntimeError::Config`] carrying `InvalidProviderKeyEnvVar` when the declared NAME is
    /// name-shaped-but-refused, or `SecretEnvVarUnset` naming the variable when the environment
    /// holds nothing usable — distinct from the adapter's own absent-value refusal, so the two
    /// absences never collapse.
    pub fn with_resolved_api_key(profile: &HarnessProfile) -> Result<HarnessProfile, RuntimeError> {
        let mut resolved = profile.clone();
        if resolved.api.auth_mode != AuthMode::ApiKey {
            return Ok(resolved);
        }
        let var = EnvVarName::parse(DECLARED_BY, resolved.api.key_env_var.clone())?;
        let value = resolve_secret_from_env(&var)?;
        resolved.env.insert(var.as_str().to_owned(), value);
        Ok(resolved)
    }

    /// PROOF that a run was admitted, and the only argument [`run_admitted`] accepts.
    ///
    /// Both fields are PRIVATE and the module exposes no other constructor, so from outside this
    /// crate [`admit_run`] is the sole way a value of this type comes into existence. That is the
    /// whole point: an unadmitted run is not merely rejected at assembly, it cannot be EXPRESSED.
    /// A public constructor — or a public field — would demote a structural guarantee to a
    /// convention nobody re-checks.
    ///
    /// The type is nameable from outside, so the two `compile_fail` locks below cannot pass merely
    /// because a path is wrong:
    ///
    /// ```
    /// fn nameable(
    ///     _: &hylla_runtime::run::AdmittedRun,
    ///     _: &hylla_audit::AdmissionRecord,
    ///     _: &hylla_workflow::WorkflowDefinition,
    /// ) {
    /// }
    /// ```
    ///
    /// No struct literal: the fields are private.
    ///
    /// ```compile_fail
    /// fn forge(
    ///     record: hylla_audit::AdmissionRecord,
    ///     definition: hylla_workflow::WorkflowDefinition,
    /// ) -> hylla_runtime::run::AdmittedRun {
    ///     hylla_runtime::run::AdmittedRun { definition, record }
    /// }
    /// ```
    ///
    /// No bypassing constructor: admission is the only mint.
    ///
    /// ```compile_fail
    /// fn forge(
    ///     record: hylla_audit::AdmissionRecord,
    ///     definition: hylla_workflow::WorkflowDefinition,
    /// ) -> hylla_runtime::run::AdmittedRun {
    ///     hylla_runtime::run::AdmittedRun::new(definition, record)
    /// }
    /// ```
    #[derive(Debug)]
    pub struct AdmittedRun {
        /// The definition the capability was checked against — carried, never re-supplied at
        /// assembly, so the run cannot execute a definition other than the admitted one.
        definition: WorkflowDefinition,
        /// The lineage the capability resolved to. Its scope IS the run's scope.
        record: AdmissionRecord,
        /// The run this admission drives. The record's own id for a root admission; the PARENT's
        /// for a resume child, whose row needs an id of its own while the run it continues keeps
        /// its identity.
        run_id: String,
    }

    impl AdmittedRun {
        /// The admitted lineage — scope and ancestry, for a caller that must report them.
        pub fn record(&self) -> &AdmissionRecord {
            &self.record
        }

        /// The admitted definition.
        pub fn definition(&self) -> &WorkflowDefinition {
            &self.definition
        }

        /// The run this admission drives.
        pub fn run_id(&self) -> &str {
            &self.run_id
        }
    }

    /// The proof `hylla-workflow` mints a [`RunSpec`] from. This impl is the seam:
    /// `hylla-workflow` cannot depend on this crate, so the unforgeable half stays here and
    /// only the accessor obligation crosses.
    ///
    /// Every value is read off the admission record, so a run cannot execute at a scope its
    /// capability was not minted for.
    impl RunAdmission for AdmittedRun {
        fn run_id(&self) -> &str {
            &self.run_id
        }

        fn definition(&self) -> &WorkflowDefinition {
            &self.definition
        }

        fn artifact_id(&self) -> &str {
            &self.record.artifact_id
        }

        fn branch(&self) -> &str {
            &self.record.branch
        }

        fn snapshot(&self) -> i64 {
            self.record.snapshot
        }
    }

    /// Spend a capability token on `definition` at one corpus scope, yielding the assembly proof.
    ///
    /// Thin over [`admit`] by design: the check stays in one place, and this adds only the
    /// structural half — binding the admitted lineage to the definition it was checked against, so
    /// assembly cannot later be handed a different one.
    ///
    /// # Errors
    /// Whatever [`admit`] refuses — an unminted, ambiguous, out-of-scope or out-of-ancestry
    /// capability. No mutation on any refusal path.
    pub async fn admit_run(
        audit: &AuditDb,
        token: &str,
        definition: WorkflowDefinition,
        artifact_id: &str,
        branch: &str,
        snapshot: i64,
    ) -> Result<AdmittedRun, AdmissionError> {
        let record = admit(audit, token, &definition.id, artifact_id, branch, snapshot).await?;
        Ok(AdmittedRun {
            run_id: record.workflow_run_id.clone(),
            definition,
            record,
        })
    }

    /// SHA-256 hex of `definition`'s canonical JSON — the exact definition a run executed, as
    /// its replay binding pins it. Canonical so key order cannot move it; over the RESOLVED
    /// definition so a changed composite moves it too.
    pub fn definition_hash(definition: &WorkflowDefinition) -> String {
        use sha2::{Digest, Sha256};
        let value = serde_json::to_value(definition)
            .expect("a workflow definition of strings, ints, maps and vecs always serializes");
        Sha256::digest(hylla_workflow::canonical_json(&value).as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// Record `presented` as `run_id`'s replay binding unless one exists, and refuse when the
    /// binding on record is not the presented one.
    ///
    /// # Errors
    /// [`RuntimeError::DefinitionChanged`] or [`RuntimeError::SeedMismatch`] naming the run and
    /// `gate`; [`RuntimeError::Settings`] when the store fails.
    async fn bind_replay(
        settings: &SettingsDb,
        run_id: &str,
        workflow_id: &str,
        presented: &ReplayBinding,
    ) -> Result<(), RuntimeError> {
        let on_record = settings.run_replay_bind(run_id, presented).await?;
        replay_matches(&on_record, presented, run_id, None, workflow_id)
    }

    /// Refuse a presented replay binding that differs from the one on record. The definition is
    /// compared first: a changed definition is the wider divergence.
    fn replay_matches(
        on_record: &ReplayBinding,
        presented: &ReplayBinding,
        run_id: &str,
        gate: Option<&str>,
        workflow_id: &str,
    ) -> Result<(), RuntimeError> {
        if on_record.definition_hash != presented.definition_hash {
            return Err(RuntimeError::DefinitionChanged {
                run_id: run_id.to_owned(),
                gate: gate.map(str::to_owned),
                workflow_id: workflow_id.to_owned(),
            });
        }
        if on_record.hook_seed != presented.hook_seed {
            return Err(RuntimeError::SeedMismatch {
                run_id: run_id.to_owned(),
                gate: gate.map(str::to_owned),
            });
        }
        Ok(())
    }

    /// Everything the SPAWNER needs — every field a caller-resolved DECLARATION, never a value
    /// this crate picks.
    ///
    /// THE AUDIT WRITE CAPABILITY ENTERS THE RUN LEG HERE AND NOWHERE ELSE. [`resolve_spawner`]
    /// consumes this and yields a [`StepSpawner`] over a [`WorkflowAgentSpawner`], whose own
    /// `audit` field is private with no accessor — so the handle is reachable by the promote leg
    /// that must write and by nothing downstream. A forgery placed here returns a spawner, not a
    /// run report, which is why the capability legitimately lives at this end of the split.
    pub struct SpawnerComposition {
        /// Open `settings.db` — the route declarations.
        pub settings: SettingsDb,
        /// Every step's task text, rendered by [`crate::step::render_step_prompts`] before any
        /// upstream was probed.
        pub prompts: RenderedPrompts,
        /// Open `audit.db` — the spawner promotes each finished agent transcript into it.
        pub audit: AuditDb,
        /// Run-tree base every isolated agent RunDir is minted under.
        pub run_root: String,
        /// Per-`agent_type` half of each route that is the same for every step instance (live
        /// tool schemas, identity binding, seeded files). Absent for a route a step names = a typed
        /// refusal, never a synthesized spawn. Task text, identity and credentials are per step
        /// instance and are not supplied here.
        pub route_inputs: HashMap<String, RouteInputs>,
        /// Concurrent harness SPAWNS. Declared separately from [`RunComposition::step_concurrency`]
        /// because the two bound different resources; folding them into one constant would compile
        /// in a coupling the user never declared.
        pub spawn_concurrency: usize,
        /// What every agent's server is bound to: this run's own state root and its artifact's
        /// recorded prompt profile. The SAME binding [`crate::step::probe_route_inputs`] took.
        pub serve: crate::serve_binding::RunServe,
        /// The host's own Hylla binary, which every agent's MCP entry launches to serve its
        /// minted gate. Resolved by the host; this crate reads no environment.
        pub gate: GateProgram,
    }

    /// Resolve every route the admitted definition's steps name, check every declared credential
    /// variable, and build the spawner over them and the rendered prompts.
    ///
    /// All of it happens BEFORE the run: a prompt the supplied renderings lack, a step whose kind
    /// no route declares, a missing route input or an unset credential is refused by name with
    /// nothing driven, rather than discovered when a step reaches it after earlier agents already
    /// ran. Credentials are checked here and read again at each spawn; no value is kept.
    ///
    /// Separate from [`run_admitted`] so the audit handle stops at the spawner.
    ///
    /// # Errors
    /// [`RuntimeError::AgentOfTypeNotStartable`] naming an `agent_of_type` step, which nothing
    /// starts yet, [`RuntimeError::StepPrompt`] naming the step and key,
    /// [`RuntimeError::UnroutedStep`] naming the step and kind,
    /// [`RuntimeError::MissingSpawnInputs`] naming the route, [`RuntimeError::Config`] naming an
    /// unset credential variable, [`RuntimeError::Settings`], and whatever lowering a route
    /// refuses.
    pub async fn resolve_spawner(
        admitted: &AdmittedRun,
        composition: SpawnerComposition,
    ) -> Result<StepSpawner, RuntimeError> {
        let definition = admitted.definition();
        composition.prompts.cover(definition)?;

        let mut routes = BTreeMap::new();
        for (kind, row) in declared_routes(&composition.settings, definition).await? {
            let inputs = composition
                .route_inputs
                .get(&kind)
                .cloned()
                .ok_or_else(|| RuntimeError::MissingSpawnInputs {
                    agent_type: kind.clone(),
                })?;
            let declared = lower_route(&composition.settings, &row).await?;
            resolve_step_credentials(&declared)?;
            routes.insert(kind, (declared, inputs));
        }

        // The step spawner dispatches every spawn with its own per-instance route, so the inner
        // spawner's per-kind table is never consulted.
        let inner = WorkflowAgentSpawner::new(
            HashMap::new(),
            SpawnEngine::new(composition.spawn_concurrency),
            composition.audit,
            composition.run_root,
            composition.serve.server_env(),
            composition.gate,
        )
        .with_server_secrets(composition.serve.server_secrets().await);
        let claim_units = u32::try_from(composition.spawn_concurrency).map_err(|_| {
            RuntimeError::SpawnBoundTooLarge {
                spawn_concurrency: composition.spawn_concurrency,
            }
        })?;
        Ok(StepSpawner::new(
            inner,
            routes,
            composition.prompts,
            claim_units,
            composition.serve,
        ))
    }

    /// Everything the ENGINE needs that is not the admission itself — every field a caller-resolved
    /// DECLARATION, never a value this crate picks.
    ///
    /// Taken as one struct so the entry point's signature stays readable as the seams meet; the
    /// alternative is a seven-argument call whose positional mistakes type-check.
    ///
    /// NO ROUTE TO AN [`AuditDb`]. The audit handle is confined to [`SpawnerComposition`] and to
    /// the private field [`WorkflowAgentSpawner`] keeps it in, so the drive leg cannot promote an
    /// audit row of its own. An oracle over a promoted row is therefore asserting something the
    /// code under test cannot write — a compile property, not an unasserted possibility.
    ///
    /// TWO INSTRUMENTS, AND THE `compile_fail` LOCKS ARE THE NARROWER ONE: each is pinned to the
    /// exact member spelling it writes out, so a member bearing an audit handle under any other
    /// name leaves both green. What ranges over spellings is
    /// `tests/it/drive_leg_audit_route.rs`, which derives the declared members of this type, of
    /// [`StepSpawner`] and of [`WorkflowAgentSpawner`] at run time and reddens when any externally
    /// reachable one YIELDS an
    /// [`AuditDb`] — whatever it is called, field or method, `pub` or trait-provided. A
    /// `Wrapper<AuditDb>` names the token and IS caught. Its limits, being a syntax recogniser: an
    /// OPAQUE named wrapper or alias it does not follow, a `Deref`/`AsRef` impl, a macro-generated
    /// member, and a route through a third crate — each an exclusion only where the local declared
    /// text does not itself name the token.
    ///
    /// Nameable from outside, so the two `compile_fail` locks below cannot pass merely because a
    /// path is wrong:
    ///
    /// ```
    /// fn nameable(_: &hylla_runtime::run::RunComposition, _: &hylla_audit::AuditDb) {}
    /// ```
    ///
    /// No field on the composition:
    ///
    /// ```compile_fail
    /// fn reach(composition: hylla_runtime::run::RunComposition) -> hylla_audit::AuditDb {
    ///     composition.audit
    /// }
    /// ```
    ///
    /// No accessor through the spawner it holds:
    ///
    /// ```compile_fail
    /// fn reach(composition: hylla_runtime::run::RunComposition) -> hylla_audit::AuditDb {
    ///     composition.spawner.audit
    /// }
    /// ```
    pub struct RunComposition {
        /// The resolved spawner, built by [`resolve_spawner`]. Carries the audit handle privately,
        /// inside the [`WorkflowAgentSpawner`] it wraps.
        pub spawner: StepSpawner,
        /// Step-result cache root. Distinct from [`SpawnerComposition::run_root`]: cache survives a
        /// run, a RunDir does not.
        pub step_cache_root: PathBuf,
        /// Concurrent STEPS the engine schedules.
        pub step_concurrency: usize,
        /// THE emitter for `settings`. Its lifetime is the DATABASE's, not this run's, so the
        /// caller that opened the database owns it and multiplexes every run through it.
        ///
        /// Assembly cannot mint one: an [`EventEmitter`] namespaces its ids by generator alone —
        /// milliseconds plus a per-generator counter, carrying no run or emitter identity — so two
        /// emitters over one database whose first emits share a millisecond both mint counter zero
        /// and collide on the log's primary key. Concurrent runs against one database are the
        /// normal working state, which makes that collision reachable rather than narrow. The
        /// emitter's own docs state the rule: never one-emitter-per-run on a shared database.
        ///
        /// Shared as an [`Arc`] because the engine keeps it for the run's whole duration while the
        /// caller keeps it for the database's.
        pub emitter: Arc<EventEmitter>,
        /// Replay seed pinning every conditional predicate's deterministic clock/rng.
        pub hook_seed: u64,
        /// Backoff for a failing spawn.
        pub retry: RetryPolicy,
    }

    /// THE ASSEMBLY SITE: build the engine over the resolved spawner and the caller's emitter, and
    /// drive the admitted run to a terminal disposition.
    ///
    /// This is the production caller the engine has never had. Composition is wiring ONLY — the
    /// run's shape is entirely the user's definition, and every bound above is declared.
    ///
    /// The run's identity and scope are read off the admission record rather than re-supplied, so
    /// a run cannot execute at a scope its capability was not minted for. `hook_seed` is the one
    /// spec field admission has nothing to say about.
    ///
    /// Takes no [`AuditDb`]: see [`RunComposition`] for why the drive leg is handed no route to
    /// one.
    ///
    /// A returned [`RunReport`] carries a run DISPOSITION; an infrastructure fault is an `Err`.
    /// The durable evidence a run happened is the settings event log the emitter writes, not this
    /// return value.
    ///
    /// The run's REPLAY BINDING — `hook_seed` and [`definition_hash`] — is recorded before
    /// anything is driven, so every gate the run opens is resumable against it; a re-drive
    /// presenting another seed or definition is refused, never allowed to re-key the run.
    ///
    /// # Errors
    /// [`RuntimeError::SeedMismatch`] or [`RuntimeError::DefinitionChanged`] when the run is
    /// already bound to another; [`RuntimeError::Engine`] when the run cannot be driven at all.
    pub async fn run_admitted(
        admitted: &AdmittedRun,
        composition: RunComposition,
        cancel: CancelToken,
    ) -> Result<RunReport, RuntimeError> {
        run_admitted_started(admitted, composition, cancel).await.1
    }

    /// [`run_admitted`], also reporting whether the drive logged the run's `run_started`.
    async fn run_admitted_started(
        admitted: &AdmittedRun,
        composition: RunComposition,
        cancel: CancelToken,
    ) -> (RunStart, Result<RunReport, RuntimeError>) {
        if let Err(refused) = bind_replay(
            composition.emitter.settings(),
            admitted.run_id(),
            &admitted.definition().id,
            &ReplayBinding {
                hook_seed: composition.hook_seed,
                definition_hash: definition_hash(admitted.definition()),
            },
        )
        .await
        {
            return (RunStart::NotStarted, Err(refused));
        }
        let engine = Engine::new(
            composition.spawner,
            StepCache::new(composition.step_cache_root),
            composition.emitter,
            composition.step_concurrency,
            composition.retry,
        );

        let spec = RunSpec::admitted(admitted, composition.hook_seed);
        let driven = engine.drive(spec, cancel).await;
        (driven.start, driven.result.map_err(RuntimeError::from))
    }

    /// [`run_admitted`], with the run projected into the work graph as its events arrive.
    ///
    /// Subscribes before the engine emits anything, so the live tail begins at the run's first
    /// event; once the engine returns, the durable log is drained so nothing the channel dropped
    /// is lost. The projection is handed back for the caller to read.
    ///
    /// # Errors
    /// [`RuntimeError::Projection`] when the projection follows another run or fails, and
    /// whatever [`run_admitted`] returns. An engine infrastructure error wins over a projection
    /// error: a run that could not be driven leaves a partial board by construction.
    pub async fn run_admitted_projected(
        admitted: &AdmittedRun,
        composition: RunComposition,
        projection: WorkProjection,
        cancel: CancelToken,
    ) -> Result<(RunReport, WorkProjection), RuntimeError> {
        drive_projected(admitted, composition, projection, cancel)
            .await
            .into_result()
    }

    /// Both legs of a projected drive, kept apart: a run that finished is audited even when its
    /// board projection failed, and an error the drive ended on is audited when it ended the run.
    pub struct ProjectedDrive {
        /// The run's disposition, or the error the drive ended on.
        pub report: Result<RunReport, RuntimeError>,
        /// The board the drive left, or why projecting it failed.
        pub projection: Result<WorkProjection, RuntimeError>,
        /// Whether this drive logged the run's `run_started`, which decides whether an error it
        /// ended on ended the run.
        pub start: RunStart,
    }

    impl ProjectedDrive {
        /// A drive refused before anything ran: the projection comes back as it was handed in.
        fn refused(err: RuntimeError, projection: WorkProjection) -> Self {
            Self {
                report: Err(err),
                projection: Ok(projection),
                start: RunStart::NotStarted,
            }
        }

        /// How the drive ended, as the end-of-run audit reads it.
        pub fn end<'a>(&'a self, run_id: &'a str) -> crate::run_audit::DriveEnd<'a> {
            match &self.report {
                Ok(report) => crate::run_audit::DriveEnd::Returned(report),
                Err(_) => crate::run_audit::DriveEnd::Errored {
                    run_id,
                    start: &self.start,
                },
            }
        }

        /// One result, as [`run_admitted_projected`] documents: the drive's error wins over the
        /// projection's.
        ///
        /// # Errors
        /// The drive's error, else the projection's.
        pub fn into_result(self) -> Result<(RunReport, WorkProjection), RuntimeError> {
            let report = self.report?;
            Ok((report, self.projection?))
        }
    }

    /// Whether a drive may have logged events of its own, so its projection drains the log at
    /// the end. A start whose append failed may have stored the row, so it counts as started.
    pub(crate) fn started_run(start: &RunStart) -> bool {
        !matches!(start, RunStart::NotStarted)
    }

    /// [`run_admitted_projected`], handing back both legs rather than one result.
    ///
    /// A drive refused before it started the run projects nothing: the log then holds only
    /// what earlier drives wrote, and their own projection already placed it.
    pub async fn drive_projected(
        admitted: &AdmittedRun,
        composition: RunComposition,
        mut projection: WorkProjection,
        cancel: CancelToken,
    ) -> ProjectedDrive {
        let driven = admitted.run_id();
        if projection.run_id() != driven {
            let foreign = ProjectionError::ForeignRun {
                projection: projection.run_id().to_owned(),
                driven: driven.to_owned(),
            };
            return ProjectedDrive::refused(foreign.into(), projection);
        }
        let emitter = composition.emitter.clone();
        let rx = emitter.subscribe();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        let drive = async {
            let driven = run_admitted_started(admitted, composition, cancel).await;
            // A closed receiver means the projection already failed; that error is returned below.
            let _ = done_tx.send(started_run(&driven.0));
            driven
        };
        let ((start, report), projected) =
            tokio::join!(drive, projection.follow(&emitter, rx, done_rx));
        ProjectedDrive {
            report,
            projection: projected.map(|_| projection).map_err(RuntimeError::from),
            start,
        }
    }

    /// Spend a capability token on RESUMING `run_id` under `definition`, yielding the assembly
    /// proof.
    ///
    /// The scope is the one the run was admitted at, read off its own lineage: a resume continues
    /// a run and never widens or moves it. What the caller must prove is that the token binds THIS
    /// run and that its ancestry grants `definition`, which [`admit`] then checks.
    ///
    /// # Errors
    /// [`AdmissionError::NotAdmitted`] or [`AdmissionError::AmbiguousLineage`] as [`admit`];
    /// [`AdmissionError::ScopeMismatch`] naming `workflow_run_id` when the token was minted for
    /// another run; otherwise whatever [`admit`] refuses. No mutation on any refusal path.
    pub async fn admit_resume(
        audit: &AuditDb,
        token: &str,
        run_id: &str,
        definition: WorkflowDefinition,
    ) -> Result<AdmittedRun, AdmissionError> {
        let lineage = lineage_of_run(audit, token, run_id).await?;
        let mut admitted = admit_run(
            audit,
            token,
            definition,
            &lineage.artifact_id,
            &lineage.branch,
            lineage.snapshot,
        )
        .await?;
        run_id.clone_into(&mut admitted.run_id);
        Ok(admitted)
    }

    /// Admit the DEVELOPER's resume of `parent`'s run, which presents no capability: mint a
    /// CHILD admission descending from `parent`, record it in `audit.db` BEFORE it is spent, then
    /// spend it through [`admit`] like any other — so the resume is attributable and passes the
    /// one admission check.
    ///
    /// The child's token is used once, here, and dropped: nothing outside this call can present
    /// it.
    ///
    /// # Errors
    /// Whatever [`mint_resume_child`] or [`admit`] refuses; [`AdmissionError::Audit`] when the
    /// child cannot be recorded.
    async fn admit_developer_resume(
        audit: &AuditDb,
        parent: &AdmissionRecord,
        definition: WorkflowDefinition,
        created_ms: i64,
    ) -> Result<AdmittedRun, AdmissionError> {
        let child = mint_resume_child(parent, &definition.id, created_ms)?;
        audit.record_admission(&child.record).await?;
        let record = admit(
            audit,
            &child.token,
            &definition.id,
            &parent.artifact_id,
            &parent.branch,
            parent.snapshot,
        )
        .await?;
        Ok(AdmittedRun {
            definition,
            record,
            run_id: parent.workflow_run_id.clone(),
        })
    }

    /// The lineage `token` binds, refused unless it is `run_id`'s. Read-only.
    async fn lineage_of_run(
        audit: &AuditDb,
        token: &str,
        run_id: &str,
    ) -> Result<AdmissionRecord, AdmissionError> {
        // Exhaustive, NO wildcard: the default a wildcard would pick is "admit".
        match audit
            .admission_by_capability_hash(&crate::admission::capability_hash(token.as_bytes()))
            .await?
        {
            AdmissionLineage::Unique(record) if record.workflow_run_id == run_id => Ok(record),
            AdmissionLineage::Unique(_) => Err(AdmissionError::ScopeMismatch {
                column: "workflow_run_id",
            }),
            AdmissionLineage::Absent => Err(AdmissionError::NotAdmitted),
            AdmissionLineage::Ambiguous { workflow_run_ids } => {
                Err(AdmissionError::AmbiguousLineage { workflow_run_ids })
            }
        }
    }

    /// [`run_admitted_projected`] for a run suspended at a declared gate: the answer is recorded
    /// and the run continues through [`Engine::resume`], projected onto the board the suspended
    /// drive left.
    ///
    /// Everything the continuation needs is read from `settings.db`, the step cache and `work.db`,
    /// so the process that suspended the run need not be the one resuming it. Completed steps
    /// replay from the cache without a spawn.
    ///
    /// Private: reached only through [`resume_run`], whose checks against the run's replay
    /// binding a direct caller would skip.
    ///
    /// The report leg carries [`RuntimeError::Engine`] with `GateNotWaiting`, `GateExpired` or
    /// `GateWorkflowMismatch` when the gate cannot take this answer — refused before the answer
    /// is recorded; otherwise as [`drive_projected`].
    async fn resume_admitted_projected(
        admitted: &AdmittedRun,
        composition: RunComposition,
        mut projection: WorkProjection,
        gate: &str,
        answer: serde_json::Value,
        cancel: CancelToken,
    ) -> ProjectedDrive {
        let driven = admitted.run_id();
        if projection.run_id() != driven {
            let foreign = ProjectionError::ForeignRun {
                projection: projection.run_id().to_owned(),
                driven: driven.to_owned(),
            };
            return ProjectedDrive::refused(foreign.into(), projection);
        }
        let emitter = composition.emitter.clone();
        // Subscribed BEFORE the log is read, so an event landing between the two is either in the
        // read (and skipped as applied) or on the channel — never neither.
        let rx = emitter.subscribe();
        if let Err(err) = projection.continue_logged(&emitter).await {
            return ProjectedDrive::refused(err.into(), projection);
        }
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        let drive = async {
            let engine = Engine::new(
                composition.spawner,
                StepCache::new(composition.step_cache_root),
                composition.emitter,
                composition.step_concurrency,
                composition.retry,
            );
            let spec = RunSpec::admitted(admitted, composition.hook_seed);
            let driven = engine.drive_resume(spec, gate, answer, cancel).await;
            // A closed receiver means the projection already failed; that error is returned below.
            let _ = done_tx.send(started_run(&driven.start));
            driven
        };
        let (driven, projected) = tokio::join!(drive, projection.follow(&emitter, rx, done_rx));
        ProjectedDrive {
            report: driven.result.map_err(RuntimeError::from),
            projection: projected.map(|_| projection).map_err(RuntimeError::from),
            start: driven.start,
        }
    }

    /// A serving process's standing handles for driving DECLARED workflows: the stores, the one
    /// event emitter the settings database gets, and the cascade every run's bounds resolve from
    /// at call time.
    ///
    /// Bounds resolve per run rather than at construction, so a process that never drives a
    /// workflow is not refused for a declaration only a run needs.
    ///
    /// The audit handle is private with no accessor: it reaches a run only through
    /// [`SpawnerComposition`].
    pub struct DeclaredRunHost {
        settings: SettingsDb,
        audit: AuditDb,
        dirs: DataDirs,
        cascade: Cascade,
        author: Author,
        gate: GateProgram,
        probe: crate::step::Probe,
        gate_time: Arc<dyn Fn() -> i64 + Send + Sync>,
        #[cfg(test)]
        child: Option<Answer>,
        emitter: tokio::sync::OnceCell<Arc<EventEmitter>>,
    }

    impl DeclaredRunHost {
        /// A host over the process's open stores. `author` is who the board records as writing
        /// each projected row; `gate` is this process's own Hylla binary, which every spawned
        /// agent's MCP entry launches as its gate and a `{hylla}` route launches as its server.
        pub fn new(
            settings: SettingsDb,
            audit: AuditDb,
            dirs: DataDirs,
            cascade: Cascade,
            author: Author,
            gate: GateProgram,
        ) -> Self {
            Self {
                settings,
                audit,
                dirs,
                cascade,
                author,
                gate,
                probe: crate::upstream::probe_upstream_tools,
                gate_time: Arc::new(now_unix_ms),
                #[cfg(test)]
                child: None,
                emitter: tokio::sync::OnceCell::new(),
            }
        }

        /// The ONE emitter this process gives `settings.db`, minted at the declared capacity on
        /// first use.
        async fn emitter(&self, capacity: usize) -> Arc<EventEmitter> {
            self.emitter
                .get_or_init(|| async {
                    Arc::new(EventEmitter::new(self.settings.clone(), capacity))
                })
                .await
                .clone()
        }
    }

    /// Why a declared run could not be driven or resumed. Every refusal names what it refused.
    #[derive(Debug, thiserror::Error)]
    pub enum DeclaredRunError {
        /// The presented capability does not authorize this run.
        #[error(transparent)]
        Admission(#[from] AdmissionError),
        /// A developer resume named a run with no admission, so there is no lineage for its
        /// child admission to descend from.
        #[error("run {run_id:?} was never admitted")]
        RunNotAdmitted {
            /// The run that resolved to no admission.
            run_id: String,
        },
        /// No definition is declared under the id.
        #[error("no workflow declared under id {workflow_id:?}")]
        UnknownDefinition {
            /// The id that resolved to nothing.
            workflow_id: String,
        },
        /// The stored declaration failed a read gate, including an unusable stored composite or an
        /// unresolvable composite reference. Boxed so this variant does not size every `Result`.
        #[error(transparent)]
        Definition(Box<hylla_workflow::WorkflowPersistError>),
        /// A run bound is undeclared or invalid.
        #[error(transparent)]
        Config(#[from] hylla_config::ConfigError),
        /// A declared bound does not fit this host's `usize`; narrowing would schedule less work
        /// than declared.
        #[error("declared workflow.run.{key} = {value} exceeds this host's usize")]
        BoundOverflow {
            /// The bound's key under `workflow.run`.
            key: &'static str,
            /// The declared value.
            value: u64,
        },
        /// `work.db` could not be opened for the run's projection.
        #[error(transparent)]
        Work(#[from] hylla_work::WorkError),
        /// Composing or driving the run failed, including a gate that cannot take the answer.
        #[error(transparent)]
        Runtime(Box<RuntimeError>),
        /// The run FINISHED, but its audit report was not recorded. The run's own report is
        /// carried here: the drive is over, and a caller told only "failed" could re-run work
        /// that already completed.
        #[error(
            "workflow run {} finished {:?} but its audit report was not recorded",
            .report.run_id,
            .report.status
        )]
        Unaudited {
            /// What the drive returned.
            report: Box<RunReport>,
            /// Why the audit was not recorded.
            #[source]
            source: crate::run_audit::RunAuditError,
        },
        /// The drive, or its board projection, ended on an error AND the run's audit report was
        /// not recorded. Both are carried: neither failure may hide the other.
        #[error(
            "workflow run {run_id} ended in error ({drive}) and its audit report was not recorded"
        )]
        FailedUnaudited {
            /// The run that ended.
            run_id: String,
            /// What the drive returned, when it returned before the projection failed: the drive
            /// is over, and a caller told only "failed" could re-run work that already completed.
            report: Option<Box<RunReport>>,
            /// The error the drive ended on.
            drive: Box<RuntimeError>,
            /// Why the audit was not recorded. Boxed so this variant does not size every
            /// `Result`.
            #[source]
            source: Box<crate::run_audit::RunAuditError>,
        },
        /// The run ended on a report and was audited, but projecting it onto the board failed.
        /// The report is carried: the drive is over, and a caller told only "failed" could re-run
        /// work that already completed.
        #[error(transparent)]
        Unprojected(Box<UnprojectedRun>),
    }

    /// A run with a report whose board projection failed. It reads as the projection's error
    /// alone, so every reader of that error sees the words it always did.
    #[derive(Debug)]
    pub struct UnprojectedRun {
        /// What the drive returned.
        pub report: RunReport,
        /// Why the board could not follow it.
        pub error: RuntimeError,
    }

    impl std::fmt::Display for UnprojectedRun {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            std::fmt::Display::fmt(&self.error, f)
        }
    }

    impl std::error::Error for UnprojectedRun {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            std::error::Error::source(&self.error)
        }
    }

    impl From<RuntimeError> for DeclaredRunError {
        fn from(err: RuntimeError) -> Self {
            Self::Runtime(Box::new(err))
        }
    }

    impl From<hylla_workflow::WorkflowPersistError> for DeclaredRunError {
        fn from(err: hylla_workflow::WorkflowPersistError) -> Self {
            Self::Definition(Box::new(err))
        }
    }

    impl From<hylla_settings::SettingsError> for DeclaredRunError {
        fn from(err: hylla_settings::SettingsError) -> Self {
            RuntimeError::from(err).into()
        }
    }

    fn bound(value: u64, key: &'static str) -> Result<usize, DeclaredRunError> {
        usize::try_from(value).map_err(|_| DeclaredRunError::BoundOverflow { key, value })
    }

    async fn load_definition(
        settings: &SettingsDb,
        workflow_id: &str,
    ) -> Result<WorkflowDefinition, DeclaredRunError> {
        WorkflowDefinition::load_stored(settings, workflow_id)
            .await?
            .ok_or_else(|| DeclaredRunError::UnknownDefinition {
                workflow_id: workflow_id.to_owned(),
            })
    }

    /// Everything an admitted run needs beyond its admission, resolved from the host's
    /// declarations: prompts rendered, routes probed, spawner built, board opened.
    async fn compose(
        host: &DeclaredRunHost,
        admitted: &AdmittedRun,
        hook_seed: u64,
    ) -> Result<(RunComposition, WorkProjection), DeclaredRunError> {
        let bounds = hylla_config::resolve_workflow_run_bounds(&host.cascade)?;
        // Prompts first: a registry read refuses a bad key before the probe starts a process per
        // route.
        let prompts =
            crate::step::render_step_prompts(&host.settings, admitted.definition()).await?;
        let serve = crate::serve_binding::RunServe::resolve(
            &host.settings,
            &host.dirs,
            &host.cascade,
            &admitted.record().artifact_id,
            &admitted.record().branch,
            host.gate.clone(),
        )
        .await?;
        let run_root = host.dirs.agent_runs().path.into_string();
        let route_inputs = crate::step::probe_routes(
            &host.settings,
            admitted.definition(),
            std::time::Duration::from_millis(bounds.upstream_probe_ms.value),
            &serve,
            &run_root,
            host.probe,
        )
        .await?;
        let spawner = resolve_spawner(
            admitted,
            SpawnerComposition {
                settings: host.settings.clone(),
                prompts,
                audit: host.audit.clone(),
                run_root,
                route_inputs,
                spawn_concurrency: bound(bounds.spawn_concurrency.value, "spawn_concurrency")?,
                serve,
                gate: host.gate.clone(),
            },
        )
        .await?;
        #[cfg(test)]
        let spawner = {
            let mut spawner = spawner;
            spawner.child.clone_from(&host.child);
            spawner
        };
        // Opened before anything is driven: a run the board cannot follow is refused up front.
        let work = hylla_work::WorkGraph::open(&host.dirs, &host.cascade).await?;
        let projection = WorkProjection::new(
            work,
            host.settings.clone(),
            host.author.clone(),
            admitted.run_id().to_owned(),
        );
        let emitter = host
            .emitter(bound(bounds.emitter_capacity.value, "emitter_capacity")?)
            .await;
        let composition = RunComposition {
            spawner,
            step_cache_root: host.dirs.step_cache().path.into_std_path_buf(),
            step_concurrency: bound(bounds.step_concurrency.value, "step_concurrency")?,
            emitter,
            hook_seed,
            retry: RetryPolicy {
                max_retries: bounds.max_retries.value,
                base_backoff_ms: bounds.base_backoff_ms.value,
                max_backoff_ms: bounds.max_backoff_ms.value,
            },
        };
        Ok((composition, projection))
    }

    /// Admit, resolve and drive the workflow DECLARED under `workflow_id` at one corpus scope,
    /// projected into the work graph, until it completes, fails, or suspends at a declared gate.
    ///
    /// Authority is checked before `settings.db` is read, so an unauthorized caller cannot learn
    /// from the refusal whether a definition exists.
    ///
    /// # Errors
    /// [`DeclaredRunError`] naming the refusal. A run that was driven and FAILED is an `Ok` report
    /// carrying that disposition. A run that finished but could not be audited is
    /// [`DeclaredRunError::Unaudited`], which carries the report, and one the board could not
    /// follow is [`DeclaredRunError::Unprojected`], which carries it too. A drive that ends on an
    /// error after starting the run is audited too, and that error is returned; when its audit
    /// also fails, [`DeclaredRunError::FailedUnaudited`] carries both. A run whose log holds a
    /// step whose agent's end is unknown is [`DeclaredRunError::Runtime`] carrying `EndUnknown`
    /// (or `EventLog` when the log cannot be read to tell), refused before anything is composed.
    pub async fn run_declared(
        host: &DeclaredRunHost,
        token: &str,
        workflow_id: &str,
        artifact_id: &str,
        branch: &str,
        snapshot: i64,
        hook_seed: u64,
    ) -> Result<RunReport, DeclaredRunError> {
        crate::serve_binding::refuse_corpus_override(&host.dirs)?;
        admit(
            &host.audit,
            token,
            workflow_id,
            artifact_id,
            branch,
            snapshot,
        )
        .await?;
        let definition = load_definition(&host.settings, workflow_id).await?;
        let admitted = admit_run(
            &host.audit,
            token,
            definition,
            artifact_id,
            branch,
            snapshot,
        )
        .await?;
        // After authority and ancestry, before compose: a run whose agent's end is unknown
        // starts no route probe, builds no spawner and opens no board.
        hylla_workflow::refuse_unknown_end(&host.settings, admitted.run_id())
            .await
            .map_err(RuntimeError::from)?;
        let (composition, projection) = compose(host, &admitted, hook_seed).await?;
        let drive = drive_projected(&admitted, composition, projection, CancelToken::new()).await;
        audit_drive(host, &admitted, drive).await
    }

    /// Audit the run a drive just ended — on a disposition, or on an error once the drive had
    /// started the run — then hand back what the drive returned. See [`crate::run_audit`].
    ///
    /// # Errors
    /// The drive's own error; [`DeclaredRunError::Unprojected`], carrying the report, for a
    /// returned run whose projection failed; [`DeclaredRunError::Unaudited`], carrying the report,
    /// for a returned run whose audit was not recorded;
    /// [`DeclaredRunError::FailedUnaudited`] for an error whose run's audit was not recorded or
    /// could not be decided, carrying the report when the run returned one.
    async fn audit_drive(
        host: &DeclaredRunHost,
        admitted: &AdmittedRun,
        drive: ProjectedDrive,
    ) -> Result<RunReport, DeclaredRunError> {
        let run_id = admitted.run_id();
        let audited = crate::run_audit::audit_drive_end(
            &host.audit,
            drive.end(run_id),
            &admitted.definition().id,
            now_unix_ms(),
        )
        .await;
        match (drive.report, drive.projection, audited) {
            (Ok(report), Ok(_), Ok(_)) => Ok(report),
            (Ok(report), Ok(_), Err(source)) => Err(DeclaredRunError::Unaudited {
                report: Box::new(report),
                source,
            }),
            (Err(err), _, Ok(_)) => Err(err.into()),
            (Ok(report), Err(error), Ok(_)) => {
                Err(DeclaredRunError::Unprojected(Box::new(UnprojectedRun {
                    report,
                    error,
                })))
            }
            (Err(err), _, Err(source)) => Err(DeclaredRunError::FailedUnaudited {
                run_id: run_id.to_owned(),
                report: None,
                drive: Box::new(err),
                source: Box::new(source),
            }),
            (Ok(report), Err(err), Err(source)) => Err(DeclaredRunError::FailedUnaudited {
                run_id: run_id.to_owned(),
                report: Some(Box::new(report)),
                drive: Box::new(err),
                source: Box::new(source),
            }),
        }
    }

    /// Answer the gate `gate` of the suspended run `run_id` with a CAPABILITY minted for that
    /// run — the orchestrator's resume. Shares every check and the drive with
    /// [`resume_as_developer`] through [`resume_run`].
    ///
    /// Authority is checked before `settings.db` is read. `hook_seed` must be the seed the run was
    /// driven with: a different one re-keys every conditional's cache and is refused.
    ///
    /// # Errors
    /// As [`resume_run`]; [`DeclaredRunError::Admission`] when the token does not bind this run.
    pub async fn resume_declared(
        host: &DeclaredRunHost,
        token: &str,
        run_id: &str,
        gate: &str,
        answer: serde_json::Value,
        hook_seed: u64,
    ) -> Result<RunReport, DeclaredRunError> {
        resume_run(
            host,
            run_id,
            gate,
            answer,
            ResumeAuthority::Capability { token, hook_seed },
        )
        .await
    }

    /// Answer the gate `gate` of the suspended run `run_id` as the DEVELOPER, by run id alone: no
    /// capability is presented. Shares every check and the drive with [`resume_declared`] through
    /// [`resume_run`].
    ///
    /// The resume is attributed to a CHILD admission, recorded in `audit.db` with lineage to the
    /// run's own admission, and minted only once every check below has passed — a refused resume
    /// leaves no admission behind. The seed is the one the run was driven with, read off its
    /// replay binding.
    ///
    /// # Errors
    /// As [`resume_run`]; [`DeclaredRunError::RunNotAdmitted`] when the run has no admission.
    pub async fn resume_as_developer(
        host: &DeclaredRunHost,
        run_id: &str,
        gate: &str,
        answer: serde_json::Value,
    ) -> Result<RunReport, DeclaredRunError> {
        resume_run(host, run_id, gate, answer, ResumeAuthority::Developer).await
    }

    /// Who is resuming, and what they present.
    enum ResumeAuthority<'a> {
        /// A capability minted for the run, and the seed the caller claims the run was driven
        /// with.
        Capability {
            /// The presented bearer token.
            token: &'a str,
            /// The presented seed, checked against the binding on record.
            hook_seed: u64,
        },
        /// The developer: no token, the run's own admission as the grant, the recorded seed.
        Developer,
    }

    /// THE ONE RESUME PATH. Every check runs BEFORE admission, in this order: the grant (the
    /// token's lineage, or the run's own admission), the gate row, its definition, the grant's
    /// ancestry, the gate's state and deadline, the run's replay binding. Only then is the resume
    /// admitted and driven.
    ///
    /// # Errors
    /// [`DeclaredRunError::Admission`] for a token that does not bind this run or a gate naming a
    /// workflow the grant never admitted; [`DeclaredRunError::UnknownDefinition`];
    /// [`DeclaredRunError::Runtime`] carrying `EndUnknown` for a run with a step whose agent's
    /// end is unknown (or `EventLog` when the log cannot be read to tell), `GateNotWaiting`
    /// (absent, answered, expired), `GateExpired`, [`RuntimeError::ReplayUnbound`],
    /// [`RuntimeError::DefinitionChanged`] or [`RuntimeError::SeedMismatch`];
    /// [`DeclaredRunError::Unaudited`], carrying the report, for a
    /// run that finished but could not be audited; [`DeclaredRunError::Unprojected`], carrying the
    /// report, for one the board could not follow; [`DeclaredRunError::FailedUnaudited`] as
    /// [`run_declared`]; otherwise the refusal named.
    async fn resume_run(
        host: &DeclaredRunHost,
        run_id: &str,
        gate: &str,
        answer: serde_json::Value,
        authority: ResumeAuthority<'_>,
    ) -> Result<RunReport, DeclaredRunError> {
        crate::serve_binding::refuse_corpus_override(&host.dirs)?;
        let (grant, presented_seed) = match &authority {
            ResumeAuthority::Capability { token, hook_seed } => (
                lineage_of_run(&host.audit, token, run_id).await?,
                Some(*hook_seed),
            ),
            ResumeAuthority::Developer => (
                host.audit
                    .admission_by_run_id(run_id)
                    .await
                    .map_err(AdmissionError::from)?
                    .ok_or_else(|| DeclaredRunError::RunNotAdmitted {
                        run_id: run_id.to_owned(),
                    })?,
                None,
            ),
        };
        let (definition, hook_seed) = resumable(
            &host.settings,
            &grant,
            run_id,
            gate,
            presented_seed,
            &*host.gate_time,
        )
        .await?;
        let admitted = match authority {
            ResumeAuthority::Capability { token, .. } => {
                admit_resume(&host.audit, token, run_id, definition).await?
            }
            ResumeAuthority::Developer => {
                admit_developer_resume(&host.audit, &grant, definition, now_unix_ms()).await?
            }
        };
        let (composition, projection) = compose(host, &admitted, hook_seed).await?;
        let drive = resume_admitted_projected(
            &admitted,
            composition,
            projection,
            gate,
            answer,
            CancelToken::new(),
        )
        .await;
        audit_drive(host, &admitted, drive).await
    }

    /// Every pre-admission check of [`resume_run`] past the grant. Read-only, so a refusal costs
    /// no durable state. Returns the gate's definition and the seed to drive with.
    ///
    /// The gate's state and deadline, and the run's unknown agent end, are checked here although
    /// the engine re-checks them at the answer: a developer resume mints an admission, and a
    /// refusal must come before the mint.
    async fn resumable(
        settings: &SettingsDb,
        grant: &AdmissionRecord,
        run_id: &str,
        gate: &str,
        presented_seed: Option<u64>,
        now: &(dyn Fn() -> i64 + Send + Sync),
    ) -> Result<(WorkflowDefinition, u64), DeclaredRunError> {
        let not_waiting = |state| {
            RuntimeError::from(hylla_workflow::EngineError::GateNotWaiting {
                run_id: run_id.to_owned(),
                step_key: gate.to_owned(),
                state,
            })
        };
        let row = settings
            .gate_get(run_id, gate)
            .await?
            .ok_or_else(|| not_waiting("absent"))?;
        let definition = load_definition(settings, &row.open.workflow_id).await?;
        check_ancestry(grant, &definition.id)?;
        // After the grant's reach is proven, so a grant outside this gate's ancestry reads its own
        // refusal and nothing of the run; before every effect, as a run whose agent's end is
        // unknown is never resumed.
        hylla_workflow::refuse_unknown_end(settings, run_id)
            .await
            .map_err(RuntimeError::from)?;
        match row.status {
            GateStatus::Waiting => {}
            GateStatus::Answered => return Err(not_waiting("answered").into()),
            GateStatus::Expired => return Err(not_waiting("expired").into()),
        }
        if now() >= row.open.deadline_ms {
            return Err(
                RuntimeError::from(hylla_workflow::EngineError::GateExpired {
                    run_id: run_id.to_owned(),
                    step_key: gate.to_owned(),
                    deadline_ms: row.open.deadline_ms,
                })
                .into(),
            );
        }
        let on_record =
            settings
                .run_replay_get(run_id)
                .await?
                .ok_or_else(|| RuntimeError::ReplayUnbound {
                    run_id: run_id.to_owned(),
                    gate: gate.to_owned(),
                })?;
        let presented = ReplayBinding {
            hook_seed: presented_seed.unwrap_or(on_record.hook_seed),
            definition_hash: definition_hash(&definition),
        };
        replay_matches(&on_record, &presented, run_id, Some(gate), &definition.id)?;
        Ok((definition, presented.hook_seed))
    }

    /// Wall-clock Unix milliseconds — the clock gate deadlines and admission rows are stated in.
    fn now_unix_ms() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
            .unwrap_or(0)
    }

    #[cfg(test)]
    pub(crate) use tests::developer_resume::Answer;

    #[cfg(test)]
    mod tests {
        pub(crate) mod developer_resume;

        use hylla_harness::{HarnessKind, RunDir, adapter_for};
        use hylla_settings::SettingsDb;
        use serde_json::json;

        /// Synthetic NAME + VALUE. The name is DECLARED by the row, never compiled into
        /// production; the value is shaped so no real credential can be confused for it.
        const VAR: &str = "D25_CRED_TEST_KEY";
        const VALUE: &str = "synthetic-not-a-real-key-d25cred";

        /// A real on-disk `settings.db` row, api-key auth, seeded `mcp_seed` so the omp
        /// isolation gate cannot mask the auth refusal being observed.
        async fn settings_sourced_api_key_profile(
            db: &SettingsDb,
        ) -> hylla_harness::HarnessProfile {
            db.seed_default_harness_profiles()
                .await
                .expect("seed defaults");
            let mut row = db
                .harness_get("omp")
                .await
                .expect("read omp row")
                .expect("omp default ships");
            row.api_key_env_var = Some(VAR.to_string());
            row.mcp_seed = Some(json!({ "mcpServers": {} }));
            db.harness_upsert(&row).await.expect("row carries no value");
            let stored = db
                .harness_get("omp")
                .await
                .expect("re-read omp row")
                .expect("omp row persists");
            assert!(stored.env.is_empty(), "settings.db stores no value");
            crate::routes::to_harness_profile(&stored).expect("row lowers")
        }

        /// The SHIPPED omp floor. An empty `BuiltinDenySet` vouches no argv at all, so the
        /// vouch gate refuses a spawn at its own program name — which is the gate working, and
        /// not what this oracle is about.
        async fn shipped_omp_floor() -> hylla_harness::BuiltinDenySet {
            let db = SettingsDb::open_in_memory().await.expect("open settings");
            crate::routes::resolve_deny_set(&db, "test", "omp-default")
                .await
                .expect("the shipped omp floor resolves")
        }

        async fn seeded_run() -> hylla_harness::SeededRunDir {
            let base = std::env::temp_dir();
            let base = base.to_str().expect("temp dir must be utf8");
            RunDir::new(base, format!("d25-cred-{}", uuid::Uuid::new_v4()))
                .seed()
                .await
                .expect("seed run dir")
        }

        /// REPRODUCTION: the refusal is a NEVER-READ failure, not a missing-secret one — the
        /// variable is SET in this process and the unresolved profile still refuses.
        #[tokio::test]
        async fn unresolved_api_key_profile_refuses_even_with_the_variable_set() {
            // SAFETY: nextest runs each test in its own process, so no other test observes this.
            unsafe { std::env::set_var(VAR, VALUE) };
            let db = SettingsDb::open_in_memory().await.expect("open settings");
            let profile = settings_sourced_api_key_profile(&db).await;
            let run = seeded_run().await;

            let err = adapter_for(HarnessKind::Omp)
                .prepare(
                    &profile,
                    &run,
                    "task",
                    &hylla_harness::BuiltinDenySet::new(Vec::new()),
                )
                .expect_err("unresolved profile cannot authenticate");

            assert!(
                matches!(
                    err,
                    hylla_harness::AdapterError::MissingApiKeyValue { ref env_var } if env_var == VAR
                ),
                "expected MissingApiKeyValue naming {VAR}, got {err:?}"
            );
        }

        /// ORACLE: the same settings-sourced row spawns once the declared variable is resolved,
        /// and the value reaches `profile.env` without ever entering `settings.db` — proved
        /// against the RAW database bytes, not against the read-back row.
        #[tokio::test]
        async fn resolved_api_key_profile_spawns_and_settings_db_holds_no_value() {
            // SAFETY: nextest runs each test in its own process.
            unsafe { std::env::set_var(VAR, VALUE) };
            let dir = tempfile::tempdir().expect("temp dir");
            let path = dir.path().join("settings.db");
            let path = path.to_str().expect("temp path is utf8").to_owned();
            let db = SettingsDb::open(path.as_str())
                .await
                .expect("open settings.db");
            let profile = settings_sourced_api_key_profile(&db).await;
            let run = seeded_run().await;

            let resolved =
                super::with_resolved_api_key(&profile).expect("declared variable resolves");
            let prepared = adapter_for(HarnessKind::Omp)
                .prepare(&resolved, &run, "task", &shipped_omp_floor().await)
                .expect("resolved profile spawns");

            assert_eq!(resolved.env.get(VAR).map(String::as_str), Some(VALUE));
            assert!(!prepared.request.argv.is_empty(), "argv is well formed");
            // Renderings of the profile and the spawn request must stay value-free.
            let rendered = format!("{resolved:?} {:?}", prepared.request);
            assert!(rendered.contains(VAR), "vacuous rendering: {rendered}");
            assert!(!rendered.contains(VALUE), "value leaked: {rendered}");

            drop(db);
            let bytes = std::fs::read(&path).expect("read raw settings.db");
            assert!(
                !bytes
                    .windows(VALUE.len())
                    .any(|window| window == VALUE.as_bytes()),
                "resolved value found in raw settings.db bytes"
            );
            assert!(
                bytes
                    .windows(VAR.len())
                    .any(|window| window == VAR.as_bytes()),
                "positive control: the declared NAME must be present on disk"
            );
        }

        /// NEGATIVE CONTROL: an absent variable is a DISTINCT loud failure naming the variable,
        /// never the adapter's own `MissingApiKeyValue` and never a silent proceed.
        #[tokio::test]
        async fn unset_variable_fails_loud_and_distinct_from_the_adapter_refusal() {
            // SAFETY: nextest runs each test in its own process.
            unsafe { std::env::remove_var(VAR) };
            let db = SettingsDb::open_in_memory().await.expect("open settings");
            let profile = settings_sourced_api_key_profile(&db).await;

            let err = super::with_resolved_api_key(&profile)
                .expect_err("an unset declared variable must refuse");

            match err {
                crate::RuntimeError::Config(hylla_config::ConfigError::SecretEnvVarUnset {
                    ref var,
                }) => assert_eq!(var, VAR),
                other => panic!("expected SecretEnvVarUnset naming {VAR}, got {other:?}"),
            }
        }

        /// A subscription profile is returned UNCHANGED: resolution never invents auth the user
        /// did not declare, and never reads an environment the declaration did not name.
        #[tokio::test]
        async fn subscription_profile_is_returned_without_an_injected_env() {
            let db = SettingsDb::open_in_memory().await.expect("open settings");
            db.seed_default_harness_profiles()
                .await
                .expect("seed defaults");
            let row = db
                .harness_get("claude")
                .await
                .expect("read claude row")
                .expect("claude default ships");
            let profile = crate::routes::to_harness_profile(&row).expect("row lowers");

            let resolved =
                super::with_resolved_api_key(&profile).expect("subscription needs no secret");

            assert!(resolved.env.is_empty(), "no env synthesized: {resolved:?}");
        }

        /// The seeded enrichment route, lowered against the shipped definitions.
        async fn seeded_enrichment_route(db: &SettingsDb) -> crate::routes::DeclaredRoute {
            db.seed_default_agent_routes().await.expect("seed routes");
            let row = db
                .routes_get("enrichment")
                .await
                .expect("read route")
                .expect("the enrichment route ships");
            crate::routes::lower_route(db, &row)
                .await
                .expect("the seeded route lowers")
        }

        /// The spawn carries exactly the variables the profile passes, read now, and nothing
        /// else the process holds: a variable set here but undeclared stays out.
        #[tokio::test]
        async fn a_spawn_passes_exactly_the_declared_variables() {
            // SAFETY: nextest runs each test in its own process.
            unsafe {
                std::env::set_var("PATH", "/declared/path");
                std::env::set_var("HOME", "/declared/home");
                std::env::set_var("USER", "declared-user");
                std::env::set_var("UNDECLARED_PASS_TEST_VAR", "must-not-pass");
            }
            let db = SettingsDb::open_in_memory().await.expect("open settings");
            let route = seeded_enrichment_route(&db).await;

            let (profile, _) =
                crate::step::resolve_step_credentials(&route).expect("declared variables resolve");

            let passed: Vec<(&str, &str)> = profile
                .env
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            assert_eq!(
                passed,
                vec![
                    ("HOME", "/declared/home"),
                    ("PATH", "/declared/path"),
                    ("USER", "declared-user")
                ]
            );
            assert!(
                route.profile().env.is_empty(),
                "the lowered route keeps no value; only the spawn-scoped clone does"
            );
        }

        /// A declared variable the spawning environment does not hold refuses the spawn, naming
        /// it, rather than passing an empty value the harness would misread.
        #[tokio::test]
        async fn a_declared_variable_absent_from_the_environment_refuses_naming_it() {
            // SAFETY: nextest runs each test in its own process.
            unsafe {
                std::env::set_var("PATH", "/declared/path");
                std::env::remove_var("HOME");
            }
            let db = SettingsDb::open_in_memory().await.expect("open settings");
            let route = seeded_enrichment_route(&db).await;

            match crate::step::resolve_step_credentials(&route) {
                Err(crate::RuntimeError::Config(
                    hylla_config::ConfigError::SecretEnvVarUnset { var },
                )) => assert_eq!(var, "HOME"),
                other => panic!("expected the unset HOME named, got {other:?}"),
            }
        }

        /// ORACLE for the RUN's resolution source: `load_definition` resolves a declaration's
        /// composite reference against the ROWS in `settings.db`, so a replaced `judge` is what
        /// the run would execute and a DELETED one refuses.
        ///
        /// The arms discriminate against both wrong sources. Against the shipped set the replaced
        /// body would still be `judge` and the deleted name would still resolve; against an EMPTY
        /// library the accept arm could not resolve at all.
        #[tokio::test]
        async fn load_definition_resolves_composites_from_settings_rows() {
            const WF: &str = "wf-runtime-composite-4e1a";
            let db = SettingsDb::open_in_memory().await.expect("open settings");
            hylla_workflow::seed_shipped_defaults(&db)
                .await
                .expect("seed");
            db.workflow_upsert(
                WF,
                "review",
                hylla_workflow::DEFINITION_SCHEMA_VERSION,
                &json!({
                    "id": WF,
                    "name": "review",
                    "schema_version": hylla_workflow::DEFINITION_SCHEMA_VERSION,
                    "graph": {
                        "nodes": [
                            { "kind": "agent", "id": "draft", "agent_type": "writer",
                              "prompt": { "group": "workflow", "node_type": "writer",
                                          "action": "run" },
                              "inputs": {} },
                            { "kind": "composite", "id": "review", "composite": "judge",
                              "inputs": { "candidates": { "step": "draft", "field": null } } }
                        ],
                        "edges": [ { "from": "draft", "to": "review" } ]
                    }
                }),
            )
            .await
            .expect("store the declaration");

            let agent_types = |def: &hylla_workflow::WorkflowDefinition| -> Vec<String> {
                let scope = def
                    .graph
                    .nodes
                    .iter()
                    .find(|n| n.id() == "review")
                    .expect("review scope");
                let hylla_workflow::Node::Parallel { body, .. } = scope else {
                    panic!("a composite reference lowers to a parallel scope, got {scope:?}");
                };
                body.nodes
                    .iter()
                    .map(|n| match n {
                        hylla_workflow::Node::Agent { agent_type, .. } => agent_type.clone(),
                        other => panic!("unexpected node {other:?}"),
                    })
                    .collect()
            };

            // Accept control: the seeded row resolves.
            let shipped = super::load_definition(&db, WF)
                .await
                .expect("the seeded judge resolves");
            assert_eq!(agent_types(&shipped), vec!["judge"]);

            // The user REPLACES the row; the run must execute the replacement.
            db.composite_upsert(
                "judge",
                &json!({
                    "name": "judge",
                    "schema_version": hylla_workflow::DEFINITION_SCHEMA_VERSION,
                    "body": {
                        "nodes": [ { "kind": "agent", "id": "score",
                                     "agent_type": "strict-judge",
                                     "prompt": { "group": "workflow", "node_type": "judge",
                                                 "action": "score" },
                                     "inputs": { "candidates": { "step": "candidates",
                                                                 "field": null } } } ],
                        "edges": []
                    }
                }),
            )
            .await
            .expect("replace judge");
            let replaced = super::load_definition(&db, WF)
                .await
                .expect("the replaced judge resolves");
            assert_eq!(
                agent_types(&replaced),
                vec!["strict-judge"],
                "the run resolved a source other than settings.db"
            );

            // The user DELETES the row; the run must refuse, not fall back.
            assert!(db.composite_delete("judge").await.expect("delete"));
            let err = super::load_definition(&db, WF)
                .await
                .expect_err("a deleted composite must refuse the run");
            assert!(
                matches!(
                    err,
                    super::DeclaredRunError::Definition(ref inner)
                        if matches!(**inner, hylla_workflow::WorkflowPersistError::Composite(
                            hylla_workflow::CompositeError::UnknownComposite { .. }))
                ),
                "got {err:?}"
            );
        }
    }
}

/// Typed failure of resolving a declaration into a run.
///
/// Transparent-only: each variant carries the ORIGINATING crate's error unchanged so callers
/// branch on the real cause instead of a re-worded string. Adding a variant that describes a
/// *policy* outcome rather than a *mechanism* failure would compile policy in, which is forbidden.
#[derive(Debug, thiserror::Error)]
pub enum RuntimeError {
    /// Reading the persisted declaration (workflow def, harness tuple, prompt) failed.
    #[error(transparent)]
    Settings(#[from] hylla_settings::SettingsError),
    /// Spawning a declared agent route through the harness failed.
    #[error(transparent)]
    Spawn(#[from] hylla_harness::WorkflowSpawnError),
    /// Executing the declared DAG failed.
    #[error(transparent)]
    Engine(#[from] hylla_workflow::EngineError),
    /// Projecting the run into the work graph failed. Boxed so this variant does not size every
    /// `Result` the crate returns.
    #[error(transparent)]
    Projection(Box<crate::work_projection::ProjectionError>),
    /// Recording the run's tool-call lifecycle to `audit.db` failed.
    #[error(transparent)]
    Audit(#[from] hylla_audit::AuditError),
    /// A declared harness tuple failed the harness's own structural `validate()`.
    #[error(transparent)]
    Profile(#[from] hylla_harness::HarnessProfileError),
    /// Resolving a DECLARED secret variable NAME through the sole env reader failed — the name
    /// was refused, or the environment holds nothing usable under it. Carries the NAME only.
    #[error(transparent)]
    Config(#[from] hylla_config::ConfigError),
    /// A route names a lagom ceiling that neither a `settings.db` row nor a shipped definition
    /// declares. Refused, never substituted: an open or borrowed ceiling would spawn the agent
    /// under authority its declaration never granted.
    #[error(
        "route {agent_type:?}: lagom policy {name:?} is not declared; \
         `hylla settings list` shows the declared names. Policy files are not read: \
         store one with `hylla settings set lagom.policy.<name>` and name it in the route"
    )]
    UnknownLagomPolicy {
        /// `agent_routes` primary key of the offending declaration.
        agent_type: String,
        /// The `base_policy_ref` that resolved to nothing.
        name: String,
    },
    /// A route persists no `deny_set_ref`, so which builtin tools its agent loses was never
    /// declared. Refused, never defaulted: substituting a compiled list breaks the hardcode-nothing
    /// rule, and substituting an EMPTY one hands the agent a full
    /// shell.
    #[error("route {agent_type:?}: no deny_set_ref declared; name a deny set")]
    MissingDenySetRef {
        /// `agent_routes` primary key of the offending declaration.
        agent_type: String,
    },
    /// A route names a deny set that neither a row nor a shipped definition declares.
    #[error(
        "route {agent_type:?}: deny set {name:?} is not declared; \
         `hylla settings list` shows the declared names. Deny-set files are not read: \
         store one with `hylla settings set deny_set.<name>` and name it in the route"
    )]
    UnknownDenySet {
        /// `agent_routes` primary key of the offending declaration.
        agent_type: String,
        /// The `deny_set_ref` that resolved to nothing.
        name: String,
    },
    /// The harness's own env rule refused a resolved deny set. Names the VARIABLE, never a value.
    #[error("deny set {name:?}: {source}")]
    DenySetFloor {
        /// The deny set's name.
        name: String,
        /// The harness's refusal.
        #[source]
        source: hylla_harness::FloorEnvError,
    },
    /// A route's declared `kind` names no harness adapter this build ships. Never substituted: an
    /// agent spawned through the wrong harness runs its declaration under a contract it was not
    /// written against. Carries the route key and the vocabulary LABEL — neither is caller content.
    #[error("route {agent_type:?}: no harness adapter for declared kind {kind:?}")]
    UnknownHarnessKind {
        /// `agent_routes` primary key of the offending declaration.
        agent_type: String,
        /// The declared harness label this build has no adapter for.
        kind: String,
    },
    /// A route's `profile_name` resolves to no `harness_profiles` row. The foreign key refuses a
    /// dangling name at WRITE, so this is the read-side guard against a row lowered against a
    /// different database — a substituted profile would spawn the wrong argv under the right key.
    #[error("route {agent_type:?}: harness profile {profile_name:?} is not declared")]
    UnknownProfile {
        /// `agent_routes` primary key of the offending declaration.
        agent_type: String,
        /// The `harness_profiles` key that resolved to nothing — a row key, not user content.
        profile_name: String,
    },
    /// A route declares a model its profile's `argv` has no place for. Refused rather than
    /// spawned: the audit row records the route's model, so an argv that never carries it runs
    /// whatever the harness defaults to while the audit names a model that never ran.
    #[error(
        "route {agent_type:?}: harness profile {profile_name:?} has no {placeholder} in its argv, \
         so the declared model cannot reach the harness; add it where the harness takes a model \
         (e.g. `--model {placeholder}`)"
    )]
    ModelHasNoPlace {
        /// `agent_routes` primary key of the offending declaration.
        agent_type: String,
        /// The `harness_profiles` key whose argv lacks the placeholder.
        profile_name: String,
        /// The placeholder token the argv must carry.
        placeholder: &'static str,
    },
    /// A route's declared model is blank. Substituting it would hand the harness an empty model
    /// argument, and the audit would record a model nobody named.
    #[error("route {agent_type:?}: declared model is blank")]
    BlankModel {
        /// `agent_routes` primary key of the offending declaration.
        agent_type: String,
    },
    /// A route's declared effort is blank or holds whitespace: it would reach the harness as a
    /// level nobody named.
    #[error("route {agent_type:?}: declared effort is blank or holds whitespace")]
    MalformedEffort {
        /// `agent_routes` primary key of the offending declaration.
        agent_type: String,
    },
    /// The run's corpus db is overridden by `storage.db_path`. Every server the run starts is
    /// handed only the data root, so an agent would open `<root>/hylla.db` while the run reads
    /// the override: two corpora, and nothing would fail. Refused before any process starts.
    #[error(
        "this run's corpus db is overridden by storage.db_path ({source_layer}), so its agents \
         would open a different corpus under the data dir; unset storage.db_path to run a workflow"
    )]
    CorpusDbOverridden {
        /// Where the override came from: `env:<NAME>`, `file:<path>`, or `:memory:`.
        source_layer: String,
    },
    /// A route's upstream argv names a flag the RUN binds for every server it starts. Refused
    /// rather than let the route's value and the run's race on argv order.
    #[error(
        "route {agent_type:?}: upstream_args names `{flag}`, which the run binds itself; remove it"
    )]
    UpstreamRunBinding {
        /// `agent_routes` primary key of the offending declaration.
        agent_type: String,
        /// The flag the run binds.
        flag: &'static str,
    },
    /// A route's `{hylla}` upstream does not start with `serve`. The desktop app answers only that
    /// argv as a server; anything else opens a second app window under the probe, which then
    /// waits on a server that never answers.
    #[error(
        "route {agent_type:?}: upstream_command `{{hylla}}` runs this Hylla host, which serves MCP \
         only when upstream_args starts with `serve` (put options after it: `serve --config \
         <path>`); they start with {first:?}"
    )]
    HostUpstreamNotServe {
        /// `agent_routes` primary key of the offending declaration.
        agent_type: String,
        /// The declared first argument, `None` for no arguments.
        first: Option<String>,
    },
    /// A profile's declared `output_mode` and its argv disagree: the parser the mode selects
    /// would read output the argv never asks the harness to write, so every run would fail
    /// after spending its tokens, or pass on a misread stream.
    #[error(
        "route {agent_type:?}: profile {profile_name:?} declares output_mode {output_mode} for a \
         {kind} harness, but its argv {problem}"
    )]
    OutputModeDisagreesWithArgv {
        /// `agent_routes` primary key of the offending declaration.
        agent_type: String,
        /// The `harness_profiles` key whose argv disagrees.
        profile_name: String,
        /// The declared mode's on-disk spelling.
        output_mode: &'static str,
        /// The route's declared harness kind.
        kind: String,
        /// What the argv lacks or carries.
        problem: &'static str,
    },
    /// A persisted route has no caller-supplied [`crate::routes::SpawnInputs`]. The six spawn-scoped
    /// fields are deliberately absent from the row, so a route resolved without them could only be
    /// completed by synthesizing prompt text, identity and credentials — compiled-in policy,
    /// which is forbidden — and a silently half-populated route would spawn an agent under a
    /// declaration nobody wrote. Carries the route key, which is a row key and not caller content.
    #[error("route {agent_type:?}: no spawn inputs supplied for the declared route")]
    MissingSpawnInputs {
        /// `agent_routes` primary key the caller supplied nothing for.
        agent_type: String,
    },
    /// The declared spawn bound is larger than a one-node dispatch can ask the ready feed for
    /// in one claim. Refused rather than clamped, so the bound in force is the one declared.
    #[error("declared spawn concurrency {spawn_concurrency} exceeds the largest claim size")]
    SpawnBoundTooLarge {
        /// The declared bound.
        spawn_concurrency: usize,
    },
    /// A step's DECLARED prompt key renders to no body. Never substituted: a borrowed or empty
    /// body runs the wrong prompt under the step's name. Carries the step id and every half of
    /// the key — registry coordinates, not caller content.
    #[error(
        "step {step:?}: prompt (group {:?}, node type {:?}, action {:?}) does not render",
        key.group,
        key.node_type,
        key.action
    )]
    StepPrompt {
        /// Id of the step that declared the key.
        step: String,
        /// The declared key. Boxed, with the fault, so this rare variant does not size every
        /// `Result` the crate returns.
        key: Box<hylla_workflow::PromptKey>,
        /// Which half of the resolution refused.
        #[source]
        source: Box<crate::step::StepPromptFault>,
    },
    /// A step names an agent kind no `agent_routes` row declares. Never substituted: a borrowed
    /// route spawns the step under a harness and ceiling nobody declared for it. Carries the step
    /// id and the kind — declaration coordinates, not caller content.
    #[error("step {step:?}: no route declares its agent kind {agent_type:?}")]
    UnroutedStep {
        /// Id of the first step, in declaration order, naming the kind.
        step: String,
        /// The agent kind nothing routes.
        agent_type: String,
    },
    /// A step of kind `agent_of_type`: it names an agent type to start for one task, and
    /// nothing starts one yet. Refused before the run, so no route is looked up under its agent
    /// type and nothing is spawned. Carries the step id and the agent type — declaration
    /// coordinates, not caller content.
    #[error(
        "step {step:?}: a step of kind agent_of_type (agent type {agent_type:?}) cannot be \
         started yet"
    )]
    AgentOfTypeNotStartable {
        /// Id of the first such step, in declaration order.
        step: String,
        /// The agent type the step names.
        agent_type: String,
    },
    /// Declared `argv` was empty — no program to exec, so no split can be produced.
    #[error("harness profile {name:?}: declared argv is empty")]
    EmptyArgv {
        /// Settings primary key of the offending declaration.
        name: String,
    },
    /// Declared `api_base_url` is not a URL. The REJECTED VALUE IS NEVER CARRIED: a base URL may
    /// legally embed credentials (`https://user:pass@host`), so echoing it through `Display`/
    /// `Debug` leaks a secret. Errors name VARIABLES, never values.
    /// `url::ParseError` describes the structural fault only, so it is safe as `#[source]`.
    #[error("harness profile {name:?}: api_base_url is not a valid URL")]
    InvalidBaseUrl {
        /// Settings primary key of the offending declaration — a row key, not user content.
        name: String,
        /// `url`'s own typed parse fault; callers branch on it, never on a string.
        #[source]
        source: url::ParseError,
    },
    /// A drive or resume presented a `hook_seed` other than the one the run was driven with.
    /// Refused, never re-keyed: another seed re-keys every conditional's cache, and the run would
    /// silently diverge from the one it claims to continue. Names the run and, on a resume, the
    /// gate; neither seed is rendered.
    #[error("run {run_id:?}{}: hook_seed is not the seed the run was driven with", gate_suffix(.gate))]
    SeedMismatch {
        /// The run.
        run_id: String,
        /// The gate being answered; `None` for a re-drive.
        gate: Option<String>,
    },
    /// The definition declared under the run's workflow id is no longer the exact definition the
    /// run executed. Refused: continuing would run steps nobody suspended.
    #[error(
        "run {run_id:?}{}: workflow {workflow_id:?} changed since the run was driven",
        gate_suffix(.gate)
    )]
    DefinitionChanged {
        /// The run.
        run_id: String,
        /// The gate being answered; `None` for a re-drive.
        gate: Option<String>,
        /// The workflow id whose declaration changed.
        workflow_id: String,
    },
    /// The run carries no replay binding, so nothing can show a resume continues it rather than
    /// re-keying it. Refused rather than trusted.
    #[error("run {run_id:?} gate {gate:?}: no replay binding is recorded for the run")]
    ReplayUnbound {
        /// The run.
        run_id: String,
        /// The gate being answered.
        gate: String,
    },
    /// Probing a declared upstream for its live tool definitions failed. Carries the declared
    /// PROGRAM only — never `env`, whose values are secrets — plus the typed stage that
    /// broke, so an operator sees whether the server was missing, silent, or malformed.
    #[error("upstream probe {command:?} failed{}", host_hint(.command, .fault))]
    UpstreamProbe {
        /// The declared executable that was probed. `argv` is stored as declared and never
        /// content-screened, so the program name is safe to render.
        command: String,
        /// The mechanism stage that failed; callers branch on it, never on a message.
        #[source]
        fault: crate::upstream::UpstreamProbeFault,
    },
    /// The RunDir a server Hylla starts for itself runs in could not be made, so no server was
    /// started: one started anyway would run in this process's working dir.
    #[error("make the run dir an upstream server runs in")]
    UpstreamRunDir(#[source] hylla_harness::RunDirError),
}

/// The fix for a route that still names a bare `hylla` no `PATH` holds: a route edited before the
/// placeholder shipped keeps its old value, and a desktop-only install has no `hylla` to find.
fn host_hint(command: &str, fault: &crate::upstream::UpstreamProbeFault) -> &'static str {
    match fault {
        crate::upstream::UpstreamProbeFault::Spawn(err)
            if command == "hylla" && err.kind() == std::io::ErrorKind::NotFound =>
        {
            "; no `hylla` is on PATH — to run the Hylla starting this run, set the route's \
             upstream_command to `{hylla}`"
        }
        _ => "",
    }
}

/// ` gate "<key>"` when a gate is named, nothing otherwise.
fn gate_suffix(gate: &Option<String>) -> String {
    gate.as_ref()
        .map(|gate| format!(" gate {gate:?}"))
        .unwrap_or_default()
}

impl From<crate::work_projection::ProjectionError> for RuntimeError {
    fn from(err: crate::work_projection::ProjectionError) -> Self {
        Self::Projection(Box::new(err))
    }
}

impl RuntimeError {
    /// Attach the declared program to a probe fault.
    fn probe(
        upstream: &hylla_harness::UpstreamCommand,
        fault: crate::upstream::UpstreamProbeFault,
    ) -> Self {
        Self::UpstreamProbe {
            command: upstream.command.clone(),
            fault,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only a drive refused before `run_started` skips the final drain; a start whose append
    /// failed may have stored the row, so its events are drained like a started one's.
    #[test]
    fn only_a_drive_that_did_not_start_skips_the_drain() {
        use hylla_workflow::{EventId, RunStart};
        assert!(!run::started_run(&RunStart::NotStarted));
        assert!(run::started_run(&RunStart::Unknown));
        assert!(run::started_run(&RunStart::Started(EventId(
            "started".to_owned()
        ))));
    }

    /// Error must cross task/thread boundaries (engine runs on tokio) and be usable as a source.
    #[test]
    fn runtime_error_is_send_sync_static() {
        fn assert_bounds<E: std::error::Error + Send + Sync + 'static>() {}
        assert_bounds::<RuntimeError>();
    }
}
