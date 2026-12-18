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
    /// [`RuntimeError::AgentOfTypeNotStartable`] for a definition holding an `agent_of_type`
    /// step; [`RuntimeError::StepPrompt`] with [`StepPromptFault::NotRendered`].
    pub(crate) fn cover(&self, definition: &WorkflowDefinition) -> Result<(), RuntimeError> {
        refuse_agent_of_type(definition)?;
        self.cover_keys(&definition.graph)
    }

    fn cover_keys(&self, graph: &Graph) -> Result<(), RuntimeError> {
        match prompt_steps(graph)
            .into_iter()
            .find(|(_, key)| !self.0.contains_key(*key))
        {
            Some((step, key)) => Err(RuntimeError::StepPrompt {
                step: step.to_owned(),
                key: Box::new(key.clone()),
                source: Box::new(StepPromptFault::NotRendered),
            }),
            None => Ok(()),
        }
    }
}

/// Refuses a definition holding a step of kind `agent_of_type`, naming the first in declaration
/// order. Nothing starts an agent of a type yet, so the run is refused before it starts: before any
/// prompt renders, any route is looked up or any process is spawned. Such a step names an agent
/// type, never a route, so [`agent_steps`] leaves it out and no route is looked up under it.
///
/// # Errors
/// [`RuntimeError::AgentOfTypeNotStartable`] naming the step and its agent type.
pub(crate) fn refuse_agent_of_type(definition: &WorkflowDefinition) -> Result<(), RuntimeError> {
    match first_agent_of_type(&definition.graph) {
        Some((step, agent_type)) => Err(RuntimeError::AgentOfTypeNotStartable {
            step: step.to_owned(),
            agent_type: agent_type.to_owned(),
        }),
        None => Ok(()),
    }
}

fn first_agent_of_type(graph: &Graph) -> Option<(&str, &str)> {
    graph.nodes.iter().find_map(|node| match node {
        Node::AgentOfType { id, agent_type, .. } => Some((id.as_str(), agent_type.as_str())),
        Node::Agent { .. } => None,
        Node::Parallel { body, .. } | Node::Pipeline { body, .. } | Node::Loop { body, .. } => {
            first_agent_of_type(body)
        }
        Node::Conditional { arms, .. } => {
            arms.iter().find_map(|arm| first_agent_of_type(&arm.body))
        }
    })
}

/// Every agent step anywhere in `graph`, in declaration order: `(id, agent_type, prompt)`. An
/// `agent_of_type` step is not one: its `agent_type` names an agent type, never a route.
pub fn agent_steps(graph: &Graph) -> Vec<(&str, &str, &PromptKey)> {
    let mut out = Vec::new();
    visit_steps(graph, &mut |id, route, key| {
        if let Some(route) = route {
            out.push((id, route, key));
        }
    });
    out
}

fn prompt_steps(graph: &Graph) -> Vec<(&str, &PromptKey)> {
    let mut out = Vec::new();
    visit_steps(graph, &mut |id, _, key| out.push((id, key)));
    out
}

fn visit_steps<'a>(
    graph: &'a Graph,
    visit: &mut impl FnMut(&'a str, Option<&'a str>, &'a PromptKey),
) {
    for node in &graph.nodes {
        match node {
            Node::Agent {
                id,
                agent_type,
                prompt,
                ..
            } => visit(id, Some(agent_type), prompt),
            Node::AgentOfType { id, task, .. } => visit(id, None, task),
            Node::Parallel { body, .. } | Node::Pipeline { body, .. } | Node::Loop { body, .. } => {
                visit_steps(body, visit);
            }
            Node::Conditional { arms, .. } => {
                for arm in arms {
                    visit_steps(&arm.body, visit);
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
/// [`RuntimeError::AgentOfTypeNotStartable`] for a definition holding an `agent_of_type` step;
/// [`RuntimeError::StepPrompt`] naming the FIRST step, in declaration order, whose key does not
/// render, with every half of the key.
pub async fn render_step_prompts(
    db: &SettingsDb,
    definition: &WorkflowDefinition,
) -> Result<RenderedPrompts, RuntimeError> {
    refuse_agent_of_type(definition)?;
    render_prompt_keys(db, &definition.graph).await
}

async fn render_prompt_keys(
    db: &SettingsDb,
    graph: &Graph,
) -> Result<RenderedPrompts, RuntimeError> {
    let mut texts = HashMap::new();
    for (step, key) in prompt_steps(graph) {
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
/// [`RuntimeError::AgentOfTypeNotStartable`] for a definition holding an `agent_of_type` step,
/// before any route is read; [`RuntimeError::UnroutedStep`] naming the FIRST step, in
/// declaration order, whose kind no route declares; [`RuntimeError::Settings`] on the read.
pub async fn declared_routes(
    db: &SettingsDb,
    definition: &WorkflowDefinition,
) -> Result<BTreeMap<String, AgentRouteRow>, RuntimeError> {
    refuse_agent_of_type(definition)?;
    read_step_routes(db, &definition.graph).await
}

async fn read_step_routes(
    db: &SettingsDb,
    graph: &Graph,
) -> Result<BTreeMap<String, AgentRouteRow>, RuntimeError> {
    let mut rows = BTreeMap::new();
    for (step, kind, _) in agent_steps(graph) {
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
async fn declared_upstream(
    row: &AgentRouteRow,
    serve: &RunServe,
) -> Result<UpstreamCommand, RuntimeError> {
    // Before any variable is read: a shape refusal must not be masked by an unset one.
    let command =
        serve.upstream_program(&row.agent_type, &row.upstream_command, &row.upstream_args)?;
    // A process environment, never a file, so the secrets ride it by value.
    let mut server_env = serve.server_env();
    server_env.extend(serve.server_secrets().await);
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

pub(crate) type Probe =
    fn(&UpstreamCommand, &std::path::Path, Duration) -> Result<Vec<ToolDef>, RuntimeError>;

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
/// [`RuntimeError::AgentOfTypeNotStartable`] for a definition holding an `agent_of_type` step,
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
    probe_routes(
        db,
        definition,
        ceiling,
        serve,
        run_root,
        probe_upstream_tools,
    )
    .await
}

pub(crate) async fn probe_routes(
    db: &SettingsDb,
    definition: &WorkflowDefinition,
    ceiling: Duration,
    serve: &RunServe,
    run_root: &str,
    probe: Probe,
) -> Result<HashMap<String, RouteInputs>, RuntimeError> {
    let mut upstreams = Vec::new();
    for (kind, row) in declared_routes(db, definition).await? {
        upstreams.push((kind, declared_upstream(&row, serve).await?));
    }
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
            let probed = probe(&upstream, &cwd, ceiling);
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
    #[cfg(test)]
    pub(crate) child: Option<crate::run::Answer>,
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
            #[cfg(test)]
            child: None,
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
            #[cfg(test)]
            if let Some(child) = &self.child {
                assert!(drive.is_none(), "fixture does not handle fan-out");
                return child.spawn(req, cancel).await;
            }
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
    #[tokio::test]
    async fn the_hylla_side_upstream_carries_the_run_binding() {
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
        let upstream = declared_upstream(&row, &serve).await.expect("bound");
        assert_eq!(upstream.command, "/opt/hylla/bin/hylla");
        assert_eq!(
            upstream.env,
            [(
                hylla_config::DATA_DIR_VAR.to_owned(),
                "/scratch/root".to_owned()
            )]
        );
        assert_eq!(upstream.args, ["serve", "--prompt-profile", "math-books"]);
        let mut driver = RouteDriver {
            upstream,
            ceiling: Duration::from_secs(1),
            run_root: "/scratch".into(),
        };
        driver
            .upstream
            .env
            .push(("FX_KEY".into(), "fixture-only".into()));
        assert!(!format!("{driver:?}").contains("fixture-only"));
    }

    /// A pipeline holding one route step, then, when `with_agent_of_type`, an `agent_of_type`
    /// step naming an agent type no route declares.
    fn pipeline(with_agent_of_type: bool) -> WorkflowDefinition {
        let mut nodes = vec![Node::Agent {
            id: "summarize".into(),
            agent_type: "enrichment".into(),
            prompt: PromptKey::new("g", "enrichment", "act"),
            inputs: hylla_workflow::Inputs::new(),
            gate: None,
            for_each: None,
        }];
        if with_agent_of_type {
            nodes.push(Node::AgentOfType {
                id: "build".into(),
                agent_type: "builder".into(),
                name: None,
                project: None,
                space: None,
                start_folder: None,
                task: PromptKey::new("g", "index", "assemble"),
                inputs: hylla_workflow::Inputs::new(),
            });
        }
        WorkflowDefinition {
            id: "wf".into(),
            name: "n".into(),
            schema_version: hylla_workflow::DEFINITION_SCHEMA_VERSION,
            graph: Graph {
                nodes: vec![Node::Pipeline {
                    id: "p".into(),
                    body: Graph {
                        nodes,
                        edges: Vec::new(),
                    },
                }],
                edges: Vec::new(),
            },
            subscriptions: Vec::new(),
            hook_kinds: Vec::new(),
            board: None,
        }
    }

    /// A definition holding an `agent_of_type` step is refused before the run by every door a
    /// run passes first: the prompt render, the prompt cover and the route read. Each names the
    /// step and its agent type. No route exists for `builder`, so a lookup under it would have
    /// refused as an unrouted step instead; no spawner is built, so nothing spawns. The route
    /// collector leaves the step out, so no later door can look `builder` up as a route.
    /// Control: the same definition without that step reads its one route.
    #[tokio::test]
    async fn an_agent_of_type_step_is_refused_before_any_route_is_read() {
        let db = SettingsDb::open_in_memory().await.expect("open settings");
        db.seed_default_agent_routes().await.expect("seed routes");

        let rows = declared_routes(&db, &pipeline(false))
            .await
            .expect("control: the route step reads its route");
        assert_eq!(rows.keys().collect::<Vec<_>>(), ["enrichment"]);

        let held = pipeline(true);
        let route_steps: Vec<&str> = agent_steps(&held.graph)
            .into_iter()
            .map(|(_, route, _)| route)
            .collect();
        assert_eq!(
            route_steps,
            ["enrichment"],
            "an agent_of_type step is no route step"
        );
        let refusals = [
            render_step_prompts(&db, &held).await.err(),
            RenderedPrompts(HashMap::new()).cover(&held).err(),
            declared_routes(&db, &held).await.err(),
        ];
        for refused in refusals {
            assert!(
                matches!(
                    &refused,
                    Some(RuntimeError::AgentOfTypeNotStartable { step, agent_type })
                        if step == "build" && agent_type == "builder"
                ),
                "{refused:?}"
            );
            let text = refused.expect("refused").to_string();
            assert!(text.contains("cannot be started yet"), "{text}");
        }
    }

    #[tokio::test]
    async fn nested_typed_step_needs_its_task_prompt_but_no_headless_route() {
        let db = SettingsDb::open_in_memory().await.expect("open settings");
        db.seed_default_agent_routes().await.expect("seed routes");
        assert!(
            db.routes_get("builder")
                .await
                .expect("read routes")
                .is_none()
        );
        let group = ProfileName::parse("g").expect("group name");
        db.group_create(&group).await.expect("create group");
        db.prompt_upsert(&[], &group, "enrichment", "act", "Summarize the notes.")
            .await
            .expect("save ordinary prompt");
        db.prompt_upsert(&[], &group, "index", "assemble", "Build the index.")
            .await
            .expect("save typed task");

        let mixed = pipeline(true);
        let ordinary = render_prompt_keys(&db, &pipeline(false).graph)
            .await
            .expect("render ordinary step");
        let typed_key = PromptKey::new("g", "index", "assemble");
        assert!(matches!(
            ordinary.cover_keys(&mixed.graph),
            Err(RuntimeError::StepPrompt { step, key, source })
                if step == "build" && *key == typed_key && matches!(*source, StepPromptFault::NotRendered)
        ));

        let rendered = render_prompt_keys(&db, &mixed.graph)
            .await
            .expect("render both steps");
        rendered
            .cover_keys(&mixed.graph)
            .expect("both steps have prompts");
        assert_eq!(
            rendered.0[&PromptKey::new("g", "enrichment", "act")],
            "Summarize the notes."
        );
        assert_eq!(rendered.0[&typed_key], "Build the index.");
        let routes = read_step_routes(&db, &mixed.graph)
            .await
            .expect("read ordinary route");
        assert_eq!(routes.keys().collect::<Vec<_>>(), ["enrichment"]);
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
