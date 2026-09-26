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
    AgentRoute, NodeScope, SnapshotPin, SpawnScope, UpstreamCommand, WorkflowAgentSpawner,
    materialize_authority_upstream,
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
pub(crate) async fn run_for_each(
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
        card: None,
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
