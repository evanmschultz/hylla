//! Command steps: each `command` step of a definition → the saved command it names, checked
//! before the run, and run through the harness command runner (DL-725 item 1).
//!
//! Everything that can refuse without running anything refuses BEFORE the run: an unsaved
//! command, a program the user's policy denies, an env name the environment does not hold. Env
//! values are read again when each command runs and are kept nowhere else.
//!
//! A command never widens its caller's authority: it runs with the run's own scope, gets no MCP
//! server, and only a saved command runs.

use std::collections::BTreeMap;
use std::sync::Arc;

use hylla_audit::AuditDb;
use hylla_config::providers::{EnvVarName, resolve_secret_from_env};
use hylla_harness::{CommandRunMeta, CommandStepRunner, ResolvedCommand, SpawnEngine};
use hylla_settings::{CommandDefinition, SettingsDb};
use hylla_workflow::{
    CancelToken, CommandFuture, CommandRunError, CommandRunRequest, CommandRunner, Graph, Node,
    WorkflowDefinition,
};

use crate::RuntimeError;

/// Declaration-site label for an env NAME read off a saved command.
const COMMAND_DECLARED_BY: &str = "command_definition";

/// Every command step anywhere in `graph`, in declaration order: `(step id, saved command id)`.
pub fn command_steps(graph: &Graph) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    collect(graph, &mut out);
    out
}

fn collect<'a>(graph: &'a Graph, out: &mut Vec<(&'a str, &'a str)>) {
    for node in &graph.nodes {
        match node {
            Node::Command { id, command, .. } => out.push((id, command)),
            Node::Parallel { body, .. } | Node::Pipeline { body, .. } | Node::Loop { body, .. } => {
                collect(body, out)
            }
            Node::Conditional { arms, .. } => {
                for arm in arms {
                    collect(&arm.body, out);
                }
            }
            Node::Agent { .. } => {}
        }
    }
}

/// The saved commands one run's steps name, resolved before the run, and the runner they run
/// through. The audit handle lives inside the runner, privately.
///
/// Agents running a saved command by id over MCP use the same runner; that door is card
/// workflow-command-step-2026-11-05 (PR 5).
#[derive(Clone)]
pub struct StepCommands {
    runner: CommandStepRunner,
    saved: Arc<BTreeMap<String, CommandDefinition>>,
    policy_json: Arc<str>,
}

/// Resolve every command `definition`'s steps name; `None` when it names none.
///
/// # Errors
/// [`RuntimeError::UnsavedCommand`] naming the first step whose command is not saved;
/// [`RuntimeError::CommandDenied`] naming the step, command and program the policy denies;
/// [`RuntimeError::Config`] naming an env variable that is refused as a name or is unset;
/// [`RuntimeError::Settings`] on a read.
pub async fn resolve_commands(
    settings: &SettingsDb,
    definition: &WorkflowDefinition,
    audit: AuditDb,
    output_root: String,
    spawn_concurrency: usize,
) -> Result<Option<StepCommands>, RuntimeError> {
    let steps = command_steps(&definition.graph);
    if steps.is_empty() {
        return Ok(None);
    }
    let policy = settings.command_policy().await?;
    let mut saved = BTreeMap::new();
    for (step, id) in steps {
        if saved.contains_key(id) {
            continue;
        }
        let def =
            settings
                .command_def_get(id)
                .await?
                .ok_or_else(|| RuntimeError::UnsavedCommand {
                    step: step.to_owned(),
                    command: id.to_owned(),
                })?;
        let program = def.argv.first().map(String::as_str).unwrap_or_default();
        if policy.denies(program).is_some() {
            return Err(RuntimeError::CommandDenied {
                step: step.to_owned(),
                command: id.to_owned(),
                program: program.to_owned(),
            });
        }
        resolve_env(&def)?;
        saved.insert(id.to_owned(), def);
    }
    let policy_json = serde_json::to_string(&policy)
        .expect("a policy of strings always serializes: no map key, no fallible impl");
    Ok(Some(StepCommands {
        runner: CommandStepRunner::new(SpawnEngine::new(spawn_concurrency), audit, output_root),
        saved: Arc::new(saved),
        policy_json: policy_json.into(),
    }))
}

/// The command's declared variables with their values, read from the environment now.
fn resolve_env(def: &CommandDefinition) -> Result<BTreeMap<String, String>, RuntimeError> {
    def.env_names
        .iter()
        .map(|name| {
            let var = EnvVarName::parse(COMMAND_DECLARED_BY, name.clone())?;
            let value = resolve_secret_from_env(&var)?;
            Ok((var.as_str().to_owned(), value))
        })
        .collect()
}

impl CommandRunner for StepCommands {
    fn run(&self, req: CommandRunRequest, cancel: CancelToken) -> CommandFuture {
        let this = self.clone();
        Box::pin(async move {
            let def = this.saved.get(&req.command).ok_or_else(|| {
                CommandRunError::Refused(format!(
                    "step {:?}: command {:?} was not resolved for this run",
                    req.step_key, req.command
                ))
            })?;
            // Inputs order the step and key its cache entry; none is substituted into argv.
            // How inputs reach the process is card command-step-typed-inputs-2026-11-05.
            let env = resolve_env(def).map_err(|e| CommandRunError::Refused(e.to_string()))?;
            let command = ResolvedCommand {
                argv: def.argv.clone(),
                env,
                cwd: def.cwd.clone(),
                timeout_ms: req.timeout_ms,
            };
            let meta = CommandRunMeta {
                workflow_id: req.authority.workflow_id,
                workflow_run_id: req.run_id,
                step_key: req.step_key,
                command_id: req.command,
                applied_policy_json: this.policy_json.to_string(),
                attempt: req.attempt,
                prior_attempts: req.prior_attempts,
            };
            this.runner
                .run(command, meta, cancel)
                .await
                .map(|run| run.outcome)
        })
    }
}
