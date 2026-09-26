//! A step's declared fan-out: one agent per item the declared feed tool yields (DL-387 item 1).
//! Every tool name comes from the definition; this module knows none (DL-311).
//!
//! HYLLA reads the feed and each item's context, not the agent. Each agent is handed ONE item
//! with its grounding already rendered into its prompt, and its mint pins the declared binding
//! to that item and the claim Hylla took for it. So the agent can read nothing and write one
//! item, and the same drive serves a model route that can only return text.
//!
//! The drive ends when the feed offers nothing it has not already tried. Every item it could
//! not get through is reported, and any agent failure fails the step, naming each item.

use std::collections::BTreeSet;

use futures::future::join_all;
use hylla_harness::{
    AgentRoute, CardScope, NodeScope, SnapshotPin, SpawnScope, UpstreamCommand,
    WorkflowAgentSpawner, materialize_authority_upstream,
};
use hylla_workflow::{AgentOutcome, AgentSpawnError, AgentSpawnRequest, CancelToken, ForEach};
use serde_json::{Value, json};

use crate::routes::RouteDriver;
use crate::upstream::{UpstreamCallFault, UpstreamSession};

/// What the drive needs beyond the per-instance route.
pub(crate) struct Drive {
    /// The route's declared upstream, env resolved, and its per-call ceiling.
    pub driver: RouteDriver,
    /// The step's declared feed, context tool and item binding.
    pub for_each: ForEach,
    /// How many nodes one claim takes: the declared spawn bound, so a claim never holds more
    /// nodes than can run at once.
    pub claim_units: u32,
    /// The claim holder every node is taken and submitted under.
    pub caller_id: String,
}

/// One node's result, as the step reports it.
struct NodeResult {
    node_id: String,
    outcome: Result<Option<String>, String>,
}

/// Runs the drive to its end and reports it as the step's output.
///
/// The drive's server is pinned to the claim holder as its agent, so its audit run is keyed to
/// it. Once the session is gone its server has exited or been killed, and a run still open was
/// killed before it could close itself; it is closed here.
pub(crate) async fn run_for_each(
    inner: WorkflowAgentSpawner,
    route: AgentRoute,
    drive: Drive,
    req: AgentSpawnRequest,
    cancel: CancelToken,
) -> Result<AgentOutcome, AgentSpawnError> {
    let holder = drive.caller_id.clone();
    let driven = drive_to_end(inner.clone(), route, drive, req, cancel).await;
    let closed = inner.close_killed_serves(&holder).await;
    match (driven, closed) {
        (driven, Ok(_)) => driven,
        (Err(driven), Err(closed)) => Err(AgentSpawnError::Spawn(format!(
            "{driven}; also, close the drive's killed server run: {closed}"
        ))),
        (Ok(_), Err(closed)) => Err(AgentSpawnError::Spawn(format!(
            "close the drive's killed server run: {closed}"
        ))),
    }
}

async fn drive_to_end(
    inner: WorkflowAgentSpawner,
    route: AgentRoute,
    drive: Drive,
    req: AgentSpawnRequest,
    cancel: CancelToken,
) -> Result<AgentOutcome, AgentSpawnError> {
    let scope = SpawnScope {
        workflow_id: req.authority.workflow_id.clone(),
        artifact_id: req.authority.artifact_id.clone(),
        branch: req.branch.clone(),
        snapshot: SnapshotPin::Concrete(req.snapshot),
        card: Some(CardScope {
            card_id: drive.caller_id.clone(),
            agent_id: drive.caller_id.clone(),
        }),
        node: None,
    };
    let bound = materialize_authority_upstream(&scope, &drive.driver.upstream, None)
        .map_err(|e| AgentSpawnError::Spawn(format!("bind the drive's upstream: {e}")))?;
    let mut session = open(bound, drive.driver.ceiling).await?;
    let ForEach {
        feed_tool,
        context_tool,
        bind,
    } = &drive.for_each;
    let authority = json!({
        "artifact_id": scope.artifact_id,
        "branch": scope.branch,
        "version_pin": format!("snapshot:{}", req.snapshot),
    });

    let mut tried: BTreeSet<String> = BTreeSet::new();
    // Tried and not accepted. The drive keeps holding these, and the feed offers a holder its own
    // claims again, so each claim asks for that many more units than it will spawn — a stuck
    // node can never starve a fresh one of its slot.
    let mut stuck: BTreeSet<String> = BTreeSet::new();
    let mut submitted: Vec<Value> = Vec::new();
    let mut failed: Vec<Value> = Vec::new();

    loop {
        if cancel.is_cancelled() {
            return Err(AgentSpawnError::Spawn(
                "cancelled mid-drive; submitted summaries stay durable".to_owned(),
            ));
        }
        let mut claim = authority.clone();
        claim["claim"] = json!({
            "caller_id": drive.caller_id,
            "max_units": drive.claim_units.saturating_add(u32::try_from(stuck.len()).unwrap_or(u32::MAX)),
            "release": [],
        });
        let (next, offered) = call(session, feed_tool, claim).await;
        session = next;
        let offered = node_ids(&offered.map_err(fault)?);
        let fresh: Vec<String> = offered
            .iter()
            .filter(|id| !tried.contains(*id))
            .cloned()
            .collect();
        // A node offered again after its agent reported success was never accepted.
        for id in offered.iter().filter(|id| tried.contains(*id)) {
            if let Some(at) = submitted.iter().position(|s| s["node_id"] == json!(id)) {
                let entry = submitted.remove(at);
                failed.push(json!({
                    "node_id": id,
                    "why": "the agent finished without an accepted submit",
                    "audit_run_id": entry["audit_run_id"],
                }));
                stuck.insert(id.clone());
            }
        }
        if fresh.is_empty() {
            break;
        }

        let mut spawns = Vec::new();
        for node_id in fresh {
            tried.insert(node_id.clone());
            let mut ask = authority.clone();
            ask[bind.as_str()] = json!(node_id);
            let (next, context) = call(session, context_tool, ask).await;
            session = next;
            let context = context.map_err(fault)?;
            // An item with no prompt is a missing declaration, never an item to hand an agent
            // with nothing to follow.
            let Some(prompt) = context.get("prompt").and_then(Value::as_str) else {
                failed.push(json!({
                    "node_id": node_id,
                    "why": format!("`{context_tool}` rendered no prompt for this item; declare one"),
                }));
                stuck.insert(node_id);
                continue;
            };
            let prompt = prompt.to_owned();
            let mut one = route.clone();
            one.agent_id = uuid::Uuid::new_v4().to_string();
            one.task_text = node_task(&route.task_text, &node_id, &prompt);
            one.node = Some(NodeScope {
                node_id: node_id.clone(),
                caller_id: drive.caller_id.clone(),
            });
            let spawn = inner.spawn_route(one, req.clone(), cancel.clone());
            spawns.push(async move {
                NodeResult {
                    node_id,
                    outcome: match spawn.await {
                        Ok(outcome) => Ok(outcome.audit_run_id),
                        Err(err) => Err(err.to_string()),
                    },
                }
            });
        }
        for result in join_all(spawns).await {
            match result.outcome {
                Ok(audit_run_id) => submitted.push(json!({
                    "node_id": result.node_id,
                    "audit_run_id": audit_run_id,
                })),
                Err(why) => {
                    stuck.insert(result.node_id.clone());
                    failed.push(json!({"node_id": result.node_id, "why": why}));
                }
            }
        }
    }

    // Hand back whatever this drive still holds, then look at the frontier WITHOUT claiming, so
    // the report says whether anything is left rather than assuming it.
    if !stuck.is_empty() {
        let mut give_back = authority.clone();
        give_back["claim"] = json!({
            "caller_id": drive.caller_id,
            "max_units": 0,
            "release": stuck,
        });
        let (next, released) = call(session, feed_tool, give_back).await;
        session = next;
        released.map_err(fault)?;
    }
    let (session, left) = call(session, feed_tool, authority).await;
    close(session).await;
    let frontier_empty = node_ids(&left.map_err(fault)?).is_empty();

    let report = json!({
        "submitted": submitted,
        "failed": failed,
        "frontier_empty": frontier_empty,
    });
    if failed.is_empty() {
        Ok(AgentOutcome {
            output: report,
            audit_run_id: None,
        })
    } else {
        Err(AgentSpawnError::Spawn(format!(
            "{} node(s) were not summarised: {report}",
            failed.len()
        )))
    }
}

/// The ONE-item task: the step's own trusted instructions, the item it may write, then the
/// item's prompt as the declared context tool rendered it, untrusted content fenced inside it.
fn node_task(instructions: &str, node_id: &str, prompt: &str) -> String {
    format!("{instructions}\n\nnode_id: {node_id}\n\n{prompt}")
}

/// Every node id a ready answer offers, in feed order.
fn node_ids(answer: &Value) -> Vec<String> {
    answer
        .get("units")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|unit| unit.get("node_ids").and_then(Value::as_array))
        .flatten()
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect()
}

fn fault(err: UpstreamCallFault) -> AgentSpawnError {
    AgentSpawnError::Spawn(format!("drive the declared feed: {err}"))
}

async fn open(
    upstream: UpstreamCommand,
    ceiling: std::time::Duration,
) -> Result<UpstreamSession, AgentSpawnError> {
    tokio::task::spawn_blocking(move || UpstreamSession::open(&upstream, ceiling))
        .await
        .map_err(|e| AgentSpawnError::Spawn(format!("open the drive's upstream: {e}")))?
        .map_err(|e| AgentSpawnError::Spawn(format!("open the drive's upstream: {e}")))
}

/// Ends the session off the async runtime: its drop waits, up to the ceiling, for the server to
/// exit on EOF.
async fn close(session: UpstreamSession) {
    // A panic here is a drop that panicked; the session is gone either way.
    let _ = tokio::task::spawn_blocking(move || drop(session)).await;
}

/// One blocking call, off the async runtime. The session moves in and back out so it is never
/// shared across threads.
async fn call(
    mut session: UpstreamSession,
    tool: &str,
    arguments: Value,
) -> (UpstreamSession, Result<Value, UpstreamCallFault>) {
    let tool = tool.to_owned();
    tokio::task::spawn_blocking(move || {
        let result = session.call_tool(&tool, arguments);
        (session, result)
    })
    .await
    .expect("a blocking upstream call does not panic")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A route the drive never spawns: the feed below offers nothing.
    fn unspawned_route() -> AgentRoute {
        let profile = hylla_harness::HarnessProfile {
            prefix: Vec::new(),
            cmd: "claude".to_owned(),
            headless_cmd: Vec::new(),
            args: Vec::new(),
            env: std::collections::BTreeMap::new(),
            cwd: None,
            config_seed: hylla_harness::ConfigSeed {
                config_dir: "/unused".into(),
                mcp_seed: json!({"mcpServers": {}}),
            },
            output_mode: hylla_harness::OutputMode::ClaudeJson,
            timeout_ms: 1_000,
            api: hylla_harness::ApiConfig {
                auth_mode: hylla_harness::AuthMode::None,
                key_env_var: String::new(),
                base_url: None,
            },
        };
        AgentRoute {
            kind: hylla_harness::HarnessKind::Claude,
            profile,
            task_text: String::new(),
            model: "m".to_owned(),
            agent_id: "unused".to_owned(),
            base_policy: serde_json::from_value(json!({"default_presence": "drop", "tools": {}}))
                .expect("policy"),
            deny_tools: hylla_harness::DenySetDocument {
                deny: Vec::new(),
                allow: Vec::new(),
                args: Vec::new(),
                settings: serde_json::Map::new(),
                argv_allow: Vec::new(),
                config_allow: Vec::new(),
            }
            .into(),
            pin_tools: Vec::new(),
            upstream: UpstreamCommand {
                command: "unused".to_owned(),
                args: Vec::new(),
                env: Vec::new(),
            },
            bind_gdd_identity: false,
            card_id: None,
            node: None,
            effort: None,
            credentials: hylla_harness::SpawnCredentials::None,
            extra_seed_files: Vec::new(),
        }
    }

    /// A drive whose server outlives EOF is killed when the session drops, and cannot close its
    /// own audit run. The drive closes it as killed, keyed to the holder its server was pinned to;
    /// another agent's open run is left alone.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_killed_drive_server_leaves_no_run_open() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = dir.path().to_str().expect("utf8").to_owned();
        let argv_file = format!("{base}/argv");
        let upstream = format!("{base}/upstream.sh");
        let answer =
            r#"{"jsonrpc":"2.0","id":0,"result":{"structuredContent":{"units":[]},"content":[]}}"#;
        std::fs::write(
            &upstream,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{argv_file}'\n\
                 while IFS= read -r line; do case \"$line\" in *'\"id\"'*) printf '%s\\n' '{answer}';; esac; done\n\
                 exec /bin/sleep 30\n"
            ),
        )
        .expect("write the upstream");
        let mut mode = std::fs::metadata(&upstream).expect("stat").permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut mode, 0o755);
        std::fs::set_permissions(&upstream, mode).expect("chmod");

        let audit = hylla_audit::AuditDb::open(format!("{base}/audit.db").as_str())
            .await
            .expect("audit");
        let holder = "run-1:enrich";
        for (run_id, agent_id) in [("drive-serve", holder), ("other-serve", "another-agent")] {
            audit
                .start_live_run(&hylla_audit::LiveRunStart {
                    run_id: run_id.to_owned(),
                    workflow_id: None,
                    agent_id: agent_id.to_owned(),
                    run_kind: "mcp-serve".to_owned(),
                    step_key: None,
                    harness: "hylla-runtime-driver/0.1.0".to_owned(),
                    model: String::new(),
                    started_ms: 1,
                })
                .await
                .expect("an open server run");
        }
        let spawner = WorkflowAgentSpawner::new(
            std::collections::HashMap::new(),
            hylla_harness::SpawnEngine::new(1),
            audit.clone(),
            format!("{base}/runs"),
            std::collections::BTreeMap::new(),
        );
        let drive = Drive {
            driver: RouteDriver {
                upstream: UpstreamCommand {
                    command: upstream.clone(),
                    args: vec!["serve".to_owned()],
                    env: Vec::new(),
                },
                ceiling: std::time::Duration::from_secs(5),
            },
            for_each: ForEach {
                feed_tool: "feed".to_owned(),
                context_tool: "ctx".to_owned(),
                bind: hylla_harness::NODE_PIN_ARG.to_owned(),
            },
            claim_units: 1,
            caller_id: holder.to_owned(),
        };
        let req = AgentSpawnRequest {
            run_id: "run-1".to_owned(),
            step_key: "enrich".to_owned(),
            agent_type: "enrichment".to_owned(),
            branch: "main".to_owned(),
            snapshot: 5,
            authority: hylla_workflow::SpawnAuthority {
                workflow_id: "wf".to_owned(),
                artifact_id: "github.com/me/foo".to_owned(),
            },
            prompt: None,
            inputs: json!({}),
            for_each: None,
        };

        let outcome = run_for_each(spawner, unspawned_route(), drive, req, CancelToken::new())
            .await
            .expect("an empty feed completes");
        assert_eq!(outcome.output["frontier_empty"], json!(true));

        let argv = std::fs::read_to_string(&argv_file).expect("the upstream ran");
        let argv: Vec<&str> = argv.lines().collect();
        let pinned = argv.windows(2).any(|pair| pair == ["--agent-id", holder]);
        assert!(
            pinned,
            "the drive's server is pinned to its holder: {argv:?}"
        );
        let closed = audit.run("drive-serve").await.expect("read").expect("row");
        assert_eq!(closed.outcome, "killed", "{closed:?}");
        assert!(closed.ended_ms.is_some());
        let other = audit.run("other-serve").await.expect("read").expect("row");
        assert_eq!(other.outcome, "running", "{other:?}");
    }

    #[test]
    fn node_ids_flattens_every_unit_in_order() {
        let answer = json!({"units": [
            {"node_ids": ["a"], "level": 0},
            {"node_ids": ["b", "c"], "level": 1},
        ]});
        assert_eq!(node_ids(&answer), ["a", "b", "c"]);
        assert!(node_ids(&json!({"units": []})).is_empty());
    }

    #[test]
    fn the_node_task_names_the_node_outside_the_fence() {
        let task = node_task(
            "Summarise ONE node.",
            "crate::f",
            "BODY ⟪HYLLA_DATA⟫x⟪/HYLLA_DATA⟫",
        );
        assert!(task.starts_with("Summarise ONE node."));
        let named = task.find("node_id: crate::f").expect("the node is named");
        let fenced = task.find('⟪').expect("the fence is carried");
        assert!(
            named < fenced,
            "the node id must sit outside the untrusted fence: {task}"
        );
    }
}
