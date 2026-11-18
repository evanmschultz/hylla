//! Step spawning: one declared workflow step instance → one fully-formed harness spawn.
//!
//! The engine hands the spawner a request per step INSTANCE. A route table keyed by `agent_type`
//! cannot serve that alone: two steps sharing a kind declare different prompts, and every
//! instance is its own agent. So the row-derived half of each route and every step's rendered
//! prompt are resolved ONCE, before the run, and the per-instance half — task text by the step's
//! declared key, a freshly minted identity, credentials read from the environment at that moment —
//! is joined at spawn.
//!
//! HARDCODES NOTHING: the prompt is the body the step's declared key names, the
//! credential is the value under the variable NAME the profile declares, and a key or variable
//! that resolves to nothing is a refusal naming it. No body, identity or credential is invented.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::time::Duration;

use hylla_agent_skill::{SkillHarness, SkillTool, render_agent_protocol_skill};
use hylla_config::providers::{EnvVarName, resolve_secret_from_env};
use hylla_harness::{
    AuthMode, ExtraSeedFile, HarnessKind, HarnessProfile, NODE_PIN_ARG, SpawnCredentials, ToolDef,
    WorkflowAgentSpawner, WorkflowSpawnError, kept_tools,
};
use hylla_settings::{AgentRouteRow, ProfileName, ProfileNameError, SettingsDb};
use hylla_workflow::{
    AgentOutcome, AgentSpawnError, AgentSpawnRequest, AgentSpawner, CancelToken, ForEach, Graph,
    Node, PromptKey, WorkflowDefinition,
};

use crate::RuntimeError;
use crate::generation_prompt::{GenerationPromptError, GenerationPromptKey, resolve_task_text};
use crate::node_dispatch::{Drive, run_for_each};
use crate::routes::{DeclaredRoute, RouteDriver, RouteInputs, SpawnInputs};
use crate::run::with_resolved_api_key;
use crate::serve_binding::RunServe;
use crate::upstream::{
    UpstreamCommand, UpstreamProbeFault, probe_upstream_tools, upstream_run_dir,
};
use crate::work_projection::card_key;

/// Why a step's declared prompt key could not be rendered.
#[derive(Debug, thiserror::Error)]
pub enum StepPromptFault {
    /// The group half is not a well-formed profile name, so no registry row can carry it.
    #[error(transparent)]
    Group(ProfileNameError),
    /// The registry holds no body under the key, or could not be read.
    #[error(transparent)]
    Render(GenerationPromptError),
    /// The prompts handed to the spawner were rendered for a definition without this key.
    #[error("the rendered prompts supplied for this run do not carry the key")]
    NotRendered,
}

impl RenderedPrompts {
    /// Refuses a definition with any step whose key these prompts do not carry, naming the first
    /// in declaration order — so a mismatched pair is refused before the run, not at the step.
    ///
    /// # Errors
    /// [`RuntimeError::StepPrompt`] with [`StepPromptFault::NotRendered`].
    pub(crate) fn cover(&self, definition: &WorkflowDefinition) -> Result<(), RuntimeError> {
        match agent_steps(&definition.graph)
            .into_iter()
            .find(|(_, _, key)| !self.0.contains_key(*key))
        {
            Some((step, _, key)) => Err(RuntimeError::StepPrompt {
                step: step.to_owned(),
                key: Box::new(key.clone()),
                source: Box::new(StepPromptFault::NotRendered),
            }),
            None => Ok(()),
        }
    }
}

/// Every agent step anywhere in `graph`, in declaration order: `(id, agent_type, prompt)`.
pub fn agent_steps(graph: &Graph) -> Vec<(&str, &str, &PromptKey)> {
    let mut out = Vec::new();
    collect(graph, &mut out);
    out
}

fn collect<'a>(graph: &'a Graph, out: &mut Vec<(&'a str, &'a str, &'a PromptKey)>) {
    for node in &graph.nodes {
        match node {
            Node::Agent {
                id,
                agent_type,
                prompt,
                ..
            } => out.push((id, agent_type, prompt)),
            Node::Parallel { body, .. } | Node::Pipeline { body, .. } | Node::Loop { body, .. } => {
                collect(body, out)
            }
            Node::Conditional { arms, .. } => {
                for arm in arms {
                    collect(&arm.body, out);
                }
            }
        }
    }
}

/// Every step prompt of one definition, rendered. Built only by [`render_step_prompts`], so a
/// spawner cannot be handed task text that did not come out of the registry.
#[derive(Debug, Clone)]
pub struct RenderedPrompts(HashMap<PromptKey, String>);

/// Renders every step's declared prompt key to the body the registry holds under it.
///
/// Rendered before the run, and ALL of them: a key that resolves to nothing is found before any
/// agent spends a token, not when the run reaches that step. A registry read, so a caller runs it
/// BEFORE [`probe_route_inputs`], which starts a process per route.
///
/// # Errors
/// [`RuntimeError::StepPrompt`] naming the FIRST step, in declaration order, whose key does not
/// render, with every half of the key.
pub async fn render_step_prompts(
    db: &SettingsDb,
    definition: &WorkflowDefinition,
) -> Result<RenderedPrompts, RuntimeError> {
    let mut texts = HashMap::new();
    for (step, _, key) in agent_steps(&definition.graph) {
        if texts.contains_key(key) {
            continue;
        }
        let refused = |source| RuntimeError::StepPrompt {
            step: step.to_owned(),
            key: Box::new(key.clone()),
            source: Box::new(source),
        };
        let group = ProfileName::parse(&key.group)
            .map_err(StepPromptFault::Group)
            .map_err(refused)?;
        let text = resolve_task_text(
            db,
            &GenerationPromptKey {
                group,
                node_type: key.node_type.clone(),
                action: key.action.clone(),
            },
        )
        .await
        .map_err(StepPromptFault::Render)
        .map_err(refused)?;
        texts.insert(key.clone(), text);
    }
    Ok(RenderedPrompts(texts))
}

/// The profile a spawn runs under and the credential it presents, read from the environment NOW.
///
/// The spawn clears the child's environment, so exactly the variables the profile passes
/// ([`DeclaredRoute::passed_env`]) are copied onto a spawn-scoped clone, each read now; anything
/// undeclared stays out. An api-key profile then gets its declared variable's value
/// ([`with_resolved_api_key`]) and presents [`SpawnCredentials::ApiKey`]; every other declared
/// mode presents none and authenticates the way its harness does. Values are never stored here
/// and never rendered by any error, which carries the variable NAME only.
///
/// # Errors
/// [`RuntimeError::Config`] naming a passed variable that is refused as a name or that the
/// environment does not hold, and whatever [`with_resolved_api_key`] refuses.
pub fn resolve_step_credentials(
    route: &DeclaredRoute,
) -> Result<(HarnessProfile, SpawnCredentials), RuntimeError> {
    let mut passed = route.profile().clone();
    for name in route.passed_env() {
        let var = EnvVarName::parse(PROFILE_DECLARED_BY, name.clone())?;
        let value = resolve_secret_from_env(&var)?;
        passed.env.insert(var.as_str().to_owned(), value);
    }
    let resolved = with_resolved_api_key(&passed)?;
    let credentials = match resolved.api.auth_mode {
        AuthMode::ApiKey => SpawnCredentials::ApiKey,
        AuthMode::Subscription | AuthMode::None => SpawnCredentials::None,
    };
    Ok((resolved, credentials))
}

/// Declaration-site label for an upstream variable NAME read off an `agent_routes` row. Rendered
/// only in a refusal, and held to the canonical config-key domain by [`EnvVarName::parse`].
const ROUTE_DECLARED_BY: &str = "agent_route";

/// Declaration-site label for a passed variable NAME read off a `harness_profiles` row.
const PROFILE_DECLARED_BY: &str = "harness_profile";

/// The persisted route of every agent kind the definition's steps name, keyed by kind.
///
/// Every kind must have one: a step with nothing to spawn through would otherwise be found only
/// when the run reached it, after earlier steps had spent their tokens.
///
/// # Errors
/// [`RuntimeError::UnroutedStep`] naming the FIRST step, in declaration order, whose kind no
/// route declares; [`RuntimeError::Settings`] on the read.
pub async fn declared_routes(
    db: &SettingsDb,
    definition: &WorkflowDefinition,
) -> Result<BTreeMap<String, AgentRouteRow>, RuntimeError> {
    let mut rows = BTreeMap::new();
    for (step, kind, _) in agent_steps(&definition.graph) {
        if rows.contains_key(kind) {
            continue;
        }
        let row = db
            .routes_get(kind)
            .await?
            .ok_or_else(|| RuntimeError::UnroutedStep {
                step: step.to_owned(),
                agent_type: kind.to_owned(),
            })?;
        rows.insert(kind.to_owned(), row);
    }
    Ok(rows)
}

/// The upstream a route declares, carrying the values of exactly the variable NAMES it declares,
/// read from the environment now, plus the run's own [`RunServe`] binding. Spawn-scoped: the
/// result is never persisted.
///
/// # Errors
/// [`RuntimeError::Config`] naming a refused NAME or a variable the environment does not hold;
/// [`RuntimeError::UpstreamRunBinding`] for a route naming a flag the run binds;
/// [`RuntimeError::HostUpstreamNotServe`] for a `{hylla}` upstream not starting with `serve`.
fn declared_upstream(
    row: &AgentRouteRow,
    serve: &RunServe,
) -> Result<UpstreamCommand, RuntimeError> {
    // Before any variable is read: a shape refusal must not be masked by an unset one.
    let command =
        serve.upstream_program(&row.agent_type, &row.upstream_command, &row.upstream_args)?;
    // A process environment, never a file, so the secrets ride it by value.
    let mut server_env = serve.server_env();
    server_env.extend(serve.server_secrets());
    let mut env = row
        .upstream_env_names
        .iter()
        .map(|name| {
            let var = EnvVarName::parse(ROUTE_DECLARED_BY, name.clone())?;
            let value = resolve_secret_from_env(&var)?;
            Ok((var.as_str().to_owned(), value))
        })
        .filter(|entry| {
            entry
                .as_ref()
                .map_or(true, |(name, _)| !server_env.contains_key(name))
        })
        .collect::<Result<Vec<_>, RuntimeError>>()?;
    // A declared NAME is never the root (`RESERVED_ENV_NAMES` is refused above); one naming the
    // embedding key the run already passes would only repeat it.
    env.extend(server_env);
    let mut args = row.upstream_args.clone();
    serve.bind_args(&row.agent_type, &mut args)?;
    Ok(UpstreamCommand { command, args, env })
}

/// Probes the live upstream of every route the definition's steps name, yielding each route's
/// per-route spawn inputs.
///
/// Every refusal that needs no process comes first — an unrouted step, an unset declared
/// variable — so nothing is started for a run that could never be complete. Call it after
/// [`render_step_prompts`] for the same reason.
///
/// Bounded by `ceiling` per route: the probe is a synchronous stdio exchange, run on tokio's
/// blocking pool once per route before any step is scheduled.
///
/// Every probed server runs in a RunDir minted under `run_root`, never in this process's working
/// dir; each route's driver carries `run_root` so the server it drives gets one too.
///
/// No declaration carries a GDD write identity or rendered usage skills yet, so neither is bound
/// or seeded; a route whose ceiling keeps a write tool is refused server-side for want of the
/// identity, loudly, rather than served one nobody declared.
///
/// # Errors
/// [`RuntimeError::UnroutedStep`], [`RuntimeError::Config`] naming an unset upstream variable,
/// [`RuntimeError::Settings`] on the route read, [`RuntimeError::UpstreamRunDir`] when the probes'
/// RunDir cannot be made, [`RuntimeError::UpstreamProbe`] naming the declared program whose probe
/// failed.
pub async fn probe_route_inputs(
    db: &SettingsDb,
    definition: &WorkflowDefinition,
    ceiling: Duration,
    serve: &RunServe,
    run_root: &str,
) -> Result<HashMap<String, RouteInputs>, RuntimeError> {
    let upstreams = declared_routes(db, definition)
        .await?
        .into_iter()
        .map(|(kind, row)| Ok((kind, declared_upstream(&row, serve)?)))
        .collect::<Result<Vec<_>, RuntimeError>>()?;
    let mut inputs = HashMap::new();
    if upstreams.is_empty() {
        return Ok(inputs);
    }
    // Held to the end: the probed servers' working dir must exist for every probe.
    let probe_dir = upstream_run_dir(run_root).await?;
    for (kind, upstream) in upstreams {
        let command = upstream.command.clone();
        let cwd = probe_dir.workspace().as_std_path().to_path_buf();
        // A blocking stdio exchange: on the async worker it would stall every task sharing it
        // for as long as the server takes to answer.
        let (upstream, probed) = tokio::task::spawn_blocking(move || {
            let probed = probe_upstream_tools(&upstream, &cwd, ceiling);
            (upstream, probed)
        })
        .await
        .map_err(|err| RuntimeError::UpstreamProbe {
            command,
            fault: UpstreamProbeFault::Stopped(err),
        })?;
        let pin_tools = probed?;
        inputs.insert(
            kind,
            RouteInputs {
                pin_tools,
                bind_gdd_identity: false,
                extra_seed_files: Vec::new(),
                driver: Some(RouteDriver {
                    upstream,
                    ceiling,
                    run_root: run_root.to_owned(),
                }),
            },
        );
    }
    Ok(inputs)
}

/// The agent-protocol skill THIS spawn gets, as a RunDir-relative seed file (the skill is
/// seeded into every spawned RunDir).
///
/// Rendered from `pin_tools` — the same live `tools/list` inventory the authority compiler pins —
/// rather than from any list written here, so the skill names exactly the tools the spawn can
/// call and no name in it can rot when the registry changes. That is also why this
/// crate needs no `hylla-mcp` edge to render it: the inventory arrives as an argument,
/// and the body lives in `hylla-agent-skill`, below both.
///
/// A tool advertising no description contributes an empty summary rather than a synthesized one:
/// inventing agent-facing text for an upstream's tool would be exactly the compiled-in content
/// the first rule forbids.
fn agent_protocol_seed(kind: HarnessKind, pin_tools: &[ToolDef]) -> ExtraSeedFile {
    let harness = match kind {
        HarnessKind::Claude => SkillHarness::Claude,
        HarnessKind::Codex => SkillHarness::Codex,
        HarnessKind::Omp => SkillHarness::Omp,
    };
    let tools: Vec<SkillTool<'_>> = pin_tools
        .iter()
        .map(|t| SkillTool {
            wire_name: t.name.as_str(),
            summary: t.description.as_deref().unwrap_or_default(),
        })
        .collect();
    ExtraSeedFile {
        dest: harness.rundir_dest().into(),
        bytes: render_agent_protocol_skill(&tools, harness).into_bytes(),
    }
}

/// The run's [`AgentSpawner`]: every declared route resolved once, every step prompt rendered
/// once, and the per-instance half joined at each spawn.
///
/// The audit handle lives inside `inner`, privately; nothing here yields it.
#[derive(Clone)]
pub struct StepSpawner {
    inner: WorkflowAgentSpawner,
    routes: BTreeMap<String, (DeclaredRoute, RouteInputs)>,
    texts: RenderedPrompts,
    claim_units: u32,
    serve: RunServe,
}

impl StepSpawner {
    /// Built by `run::resolve_spawner`, which resolves everything this holds. `claim_units` is
    /// the declared spawn bound, which a one-node dispatch claims at a time; `serve` is bound on
    /// every agent's server.
    pub(crate) fn new(
        inner: WorkflowAgentSpawner,
        routes: BTreeMap<String, (DeclaredRoute, RouteInputs)>,
        texts: RenderedPrompts,
        claim_units: u32,
        serve: RunServe,
    ) -> Self {
        Self {
            inner,
            routes,
            texts,
            claim_units,
            serve,
        }
    }

    /// The drive a step's declared fan-out runs, or the refusal naming what is missing.
    fn drive(&self, req: &AgentSpawnRequest, for_each: ForEach) -> Result<Drive, String> {
        pinnable_bind(&req.step_key, &for_each)?;
        let driver = self
            .routes
            .get(&req.agent_type)
            .and_then(|(_, inputs)| inputs.driver.clone())
            .ok_or_else(|| {
                format!(
                    "step {:?} fans out over `{}`, but route `{}` carries no upstream for Hylla \
                     to read it through",
                    req.step_key, for_each.feed_tool, req.agent_type
                )
            })?;
        Ok(Drive {
            driver,
            for_each,
            claim_units: self.claim_units,
            caller_id: card_key(&req.run_id, &req.step_key),
        })
    }

    /// The per-instance route for `req`, or the refusal naming what is missing.
    fn instance(&self, req: &AgentSpawnRequest) -> Result<hylla_harness::AgentRoute, String> {
        let (declared, route_inputs) = self.routes.get(&req.agent_type).ok_or_else(|| {
            WorkflowSpawnError::UnknownAgentType(req.agent_type.clone()).to_string()
        })?;
        let key = req.prompt.as_ref().ok_or_else(|| {
            format!(
                "step {:?}: the request carries no declared prompt key",
                req.step_key
            )
        })?;
        let task_text = self.texts.0.get(key).cloned().ok_or_else(|| {
            format!(
                "step {:?}: prompt ({:?}, {:?}, {:?}) was not rendered for this run",
                req.step_key, key.group, key.node_type, key.action
            )
        })?;
        let (profile, credentials) =
            resolve_step_credentials(declared).map_err(|err| err.to_string())?;
        let mut extra_seed_files = route_inputs.extra_seed_files.clone();
        // The protocol names only what the ceiling keeps: a tool it names and the agent cannot
        // call is context spent sending the agent looking for it.
        let kept = kept_tools(&route_inputs.pin_tools, declared.base_policy());
        let callable: Vec<ToolDef> = route_inputs
            .pin_tools
            .iter()
            .filter(|tool| kept.contains(&tool.name))
            .cloned()
            .collect();
        extra_seed_files.push(agent_protocol_seed(declared.kind(), &callable));
        let mut route = declared.clone().with_spawn(SpawnInputs {
            task_text,
            agent_id: uuid::Uuid::new_v4().to_string(),
            pin_tools: route_inputs.pin_tools.clone(),
            bind_gdd_identity: route_inputs.bind_gdd_identity,
            credentials,
            extra_seed_files,
        });
        route.profile = profile;
        route.card_id = Some(card_key(&req.run_id, &req.step_key));
        route.upstream.command = self
            .serve
            .upstream_program(
                &req.agent_type,
                &route.upstream.command,
                &route.upstream.args,
            )
            .map_err(|err| err.to_string())?;
        self.serve
            .bind_args(&req.agent_type, &mut route.upstream.args)
            .map_err(|err| err.to_string())?;
        Ok(route)
    }
}

/// Refuses a declared binding the mint cannot pin: an unpinned item would leave each agent free
/// to write any item.
fn pinnable_bind(step_key: &str, for_each: &ForEach) -> Result<(), String> {
    if for_each.bind == NODE_PIN_ARG {
        Ok(())
    } else {
        Err(format!(
            "step {step_key:?} binds each item as `{}`, but a spawn can be pinned to one item \
             only through `{NODE_PIN_ARG}`",
            for_each.bind
        ))
    }
}

impl AgentSpawner for StepSpawner {
    fn spawn(
        &self,
        req: AgentSpawnRequest,
        cancel: CancelToken,
    ) -> impl Future<Output = Result<AgentOutcome, AgentSpawnError>> + Send {
        let route = self.instance(&req);
        let drive = req.for_each.clone().map(|f| self.drive(&req, f));
        let inner = self.inner.clone();
        async move {
            let route = route.map_err(AgentSpawnError::Spawn)?;
            match drive {
                None => inner.spawn_route(route, req, cancel).await,
                Some(drive) => {
                    let drive = drive.map_err(AgentSpawnError::Spawn)?;
                    run_for_each(inner, route, drive, req, cancel).await
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The probe and the drive start the route's upstream themselves; each gets the run's root
    /// in its environment and the run's profile on its argv, like every agent's server.
    #[test]
    fn the_hylla_side_upstream_carries_the_run_binding() {
        let row = AgentRouteRow {
            agent_type: "enrichment".into(),
            kind: "claude".into(),
            profile_name: Some("claude".into()),
            model: "m".into(),
            base_policy_ref: "summary".into(),
            upstream_command: hylla_settings::HYLLA_PLACEHOLDER.into(),
            upstream_args: vec!["serve".into()],
            upstream_env_names: Vec::new(),
            updated_at: time::OffsetDateTime::UNIX_EPOCH,
            deny_set_ref: None,
            effort: None,
            max_turns: None,
        };
        let serve = RunServe::new(
            "/scratch/root",
            Some(ProfileName::parse("math-books").expect("profile")),
            hylla_harness::GateProgram::new("/opt/hylla/bin/hylla").expect("absolute"),
        );
        let upstream = declared_upstream(&row, &serve).expect("bound");
        assert_eq!(upstream.command, "/opt/hylla/bin/hylla");
        assert_eq!(
            upstream.env,
            [(
                hylla_config::DATA_DIR_VAR.to_owned(),
                "/scratch/root".to_owned()
            )]
        );
        assert_eq!(upstream.args, ["serve", "--prompt-profile", "math-books"]);
    }

    #[test]
    fn only_the_pinnable_argument_may_bind_an_item() {
        let mut for_each = ForEach {
            feed_tool: "feed".into(),
            context_tool: "ctx".into(),
            bind: NODE_PIN_ARG.into(),
            retry: None,
        };
        assert_eq!(pinnable_bind("s", &for_each), Ok(()));
        for_each.bind = "item_id".into();
        let refusal = pinnable_bind("s", &for_each).unwrap_err();
        assert!(
            refusal.contains("`item_id`") && refusal.contains(NODE_PIN_ARG),
            "{refusal}"
        );
    }
}
