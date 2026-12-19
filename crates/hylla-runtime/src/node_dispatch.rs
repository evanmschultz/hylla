//! A step's declared fan-out: one agent per item the declared feed tool yields.
//! Every tool name comes from the definition; this module knows none.
//!
//! HYLLA reads the feed and each item's context, not the agent. Each agent is handed ONE item
//! with its grounding already rendered into its prompt, and its mint pins the declared binding
//! to that item and the claim Hylla took for it. So the agent can read nothing and write one
//! item, and the same drive serves a model route that can only return text.
//!
//! An attempt is judged by the feed, never by the agent's own report: an item the whole frontier
//! still holds after its agent finished was not accepted, whatever the agent said. A failed
//! attempt is tried again as many times as the step declares, then routed as it declares
//! The drive ends when the feed offers nothing left to try, and reports every
//! item it could not get through, with the agent's own last words, and the feed's own counts.

use std::collections::{BTreeMap, BTreeSet};

use futures::future::join_all;
use hylla_harness::{
    AgentRoute, CardScope, NodeScope, SnapshotPin, SpawnScope, UpstreamCommand,
    WorkflowAgentSpawner, materialize_authority_upstream,
};
use hylla_workflow::{
    AgentOutcome, AgentSpawnError, AgentSpawnRequest, CancelToken, ForEach, ItemExhausted,
    ItemRetry,
};
use serde_json::{Value, json};

use crate::routes::RouteDriver;
use crate::upstream::{UpstreamCallFault, UpstreamSession, upstream_run_dir};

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

/// Why an attempt whose agent ended well is judged failed.
pub(crate) const NO_ACCEPTED_SUBMIT: &str = "the agent finished without an accepted submit";

/// One attempt, awaiting the feed's verdict.
struct Attempt {
    audit_run_id: Option<String>,
    /// The agent's final output, or why its run failed.
    result: Result<Value, String>,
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
    with_close(driven, closed)
}

/// The drive's result once its killed server runs are closed. A failed close joins the drive's
/// own error, and an unknown end stays an unknown end, so the engine never retries it.
fn with_close<T, E: std::fmt::Display>(
    driven: Result<AgentOutcome, AgentSpawnError>,
    closed: Result<T, E>,
) -> Result<AgentOutcome, AgentSpawnError> {
    match (driven, closed) {
        (driven, Ok(_)) => driven,
        (Err(AgentSpawnError::EndUnknown(driven)), Err(closed)) => {
            Err(AgentSpawnError::EndUnknown(format!(
                "{driven}; also, close the drive's killed server run: {closed}"
            )))
        }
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
        route: None,
    };
    let ForEach {
        feed_tool,
        context_tool,
        bind,
        retry,
    } = &drive.for_each;
    let max_attempts = max_attempts(*retry)?;
    let bound = materialize_authority_upstream(&scope, &drive.driver.upstream, None)
        .map_err(|e| AgentSpawnError::Spawn(format!("bind the drive's upstream: {e}")))?;
    // Declared before the session, so on every path the server is gone before its tree is.
    let server_dir = upstream_run_dir(&drive.driver.run_root)
        .await
        .map_err(|e| AgentSpawnError::Spawn(format!("open the drive's upstream: {e}")))?;
    let mut session = open(
        bound,
        server_dir.workspace().into_std_path_buf(),
        drive.driver.ceiling,
    )
    .await?;
    let on_exhausted = retry.map_or(ItemExhausted::FailStep, |r| r.on_exhausted);
    let authority = json!({
        "artifact_id": scope.artifact_id,
        "branch": scope.branch,
        "version_pin": format!("snapshot:{}", req.snapshot),
    });

    let mut attempts: BTreeMap<String, u32> = BTreeMap::new();
    // Last round's attempts, each still holding its item until the feed judges it.
    let mut awaiting: BTreeMap<String, Attempt> = BTreeMap::new();
    // Failed with attempts left: spawned again when the feed offers them.
    let mut retrying: BTreeSet<String> = BTreeSet::new();
    // Every attempt spent. The drive keeps holding these, and the feed offers a holder its own
    // claims again, so each claim asks for that many more units than it will spawn — a stuck
    // node can never starve a fresh one of its slot.
    let mut stuck: BTreeSet<String> = BTreeSet::new();
    let mut submitted: Vec<Value> = Vec::new();
    let mut retried: Vec<Value> = Vec::new();
    let mut failed: Vec<Value> = Vec::new();

    loop {
        if cancel.is_cancelled() {
            return Err(AgentSpawnError::Spawn(
                "cancelled mid-drive; submitted summaries stay durable".to_owned(),
            ));
        }
        if !awaiting.is_empty() {
            // The WHOLE frontier, unclaimed: an item it still holds was not accepted. A claim's
            // answer cannot judge this, since it may stop before reaching a held item.
            let (next, frontier) = call(session, feed_tool, authority.clone()).await;
            session = next;
            let pending: BTreeSet<String> =
                node_ids(&frontier.map_err(fault)?).into_iter().collect();
            for (node_id, attempt) in std::mem::take(&mut awaiting) {
                if !pending.contains(&node_id) {
                    submitted.push(json!({
                        "node_id": node_id,
                        "audit_run_id": attempt.audit_run_id,
                        "attempts": attempts[&node_id],
                    }));
                    continue;
                }
                let why = match (&attempt.result, &attempt.audit_run_id) {
                    (Ok(output), Some(run_id)) => inner
                        .record_caller_verdict(run_id, NO_ACCEPTED_SUBMIT, output)
                        .await
                        .map_err(|e| {
                            AgentSpawnError::Spawn(format!(
                                "record why node {node_id} failed on audit run {run_id}: {e}"
                            ))
                        })?,
                    (Ok(_), None) => NO_ACCEPTED_SUBMIT.to_owned(),
                    (Err(why), _) => why.clone(),
                };
                let entry = json!({
                    "node_id": node_id,
                    "attempt": attempts[&node_id],
                    "why": why,
                    "audit_run_id": attempt.audit_run_id,
                });
                if attempts[&node_id] < max_attempts {
                    retried.push(entry);
                    retrying.insert(node_id);
                } else {
                    failed.push(entry);
                    stuck.insert(node_id);
                }
            }
        }

        let mut claim = authority.clone();
        let held = stuck.len().saturating_add(retrying.len());
        claim["claim"] = json!({
            "caller_id": drive.caller_id,
            "max_units": drive.claim_units.saturating_add(u32::try_from(held).unwrap_or(u32::MAX)),
            "release": [],
        });
        let (next, offered) = call(session, feed_tool, claim).await;
        session = next;
        let offered = node_ids(&offered.map_err(fault)?);
        let to_try: Vec<String> = offered
            .into_iter()
            .filter(|id| !attempts.contains_key(id) || retrying.remove(id))
            .collect();
        if to_try.is_empty() {
            break;
        }

        let mut spawns = Vec::new();
        for node_id in to_try {
            // Below `max_attempts`, which fits a u32, so this cannot overflow.
            *attempts.entry(node_id.clone()).or_default() += 1;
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
            spawns.push(async move { (node_id, attempt_of(spawn.await)) });
        }
        if let Err(unknown) = sort_round(join_all(spawns).await, &mut awaiting) {
            // The unknown items stay claimed by this holder while their agents may still run;
            // the items known to have ended go back.
            let mut known = std::mem::take(&mut stuck);
            known.append(&mut retrying);
            let detail = format!(
                "{unknown}; left unjudged: {:?}; submitted before: {}",
                awaiting.keys().collect::<Vec<_>>(),
                submitted.len()
            );
            let err = end_unknown(
                session,
                feed_tool,
                &authority,
                &drive.caller_id,
                known,
                detail,
            );
            return Err(err.await);
        }
    }

    // Failed with attempts left, yet never offered again: nothing more can be tried, and the
    // drive still holds its claim.
    for node_id in std::mem::take(&mut retrying) {
        failed.push(json!({
            "node_id": node_id,
            "attempt": attempts[&node_id],
            "why": "failed, and the feed did not offer it again to retry",
        }));
        stuck.insert(node_id);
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
    let left = left.map_err(fault)?;
    let frontier_empty = node_ids(&left).is_empty();

    let report = json!({
        "counts": counts(&left, failed.len()),
        "submitted": submitted,
        "retried": retried,
        "failed": failed,
        "frontier_empty": frontier_empty,
    });
    if failed.is_empty() || on_exhausted == ItemExhausted::Release {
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

/// One item's spawn result as an attempt for the feed to judge, or the detail of an end that is
/// not proven. That stops the drive: trying the item again could start a second agent beside one
/// that may still run.
fn attempt_of(result: Result<AgentOutcome, AgentSpawnError>) -> Result<Attempt, String> {
    match result {
        Ok(outcome) => Ok(Attempt {
            audit_run_id: outcome.audit_run_id,
            result: Ok(outcome.output),
        }),
        Err(AgentSpawnError::EndUnknown(detail)) => Err(detail),
        Err(err) => Ok(Attempt {
            audit_run_id: match &err {
                AgentSpawnError::FailedAudited { audit_run_id, .. } => Some(audit_run_id.clone()),
                _ => None,
            },
            result: Err(err.to_string()),
        }),
    }
}

/// Files each item's attempt of one round in `awaiting`, or gives the details of every item whose
/// end is unknown, which stops the drive.
fn sort_round(
    ended: Vec<(String, Result<Attempt, String>)>,
    awaiting: &mut BTreeMap<String, Attempt>,
) -> Result<(), String> {
    let mut unknown = Vec::new();
    for (node_id, ended) in ended {
        match ended {
            Ok(attempt) => {
                awaiting.insert(node_id, attempt);
            }
            Err(detail) => unknown.push(format!("node {node_id}: {detail}")),
        }
    }
    if unknown.is_empty() {
        Ok(())
    } else {
        Err(unknown.join("; "))
    }
}

/// Hands back the items whose agents are known to have ended, closes the session, and gives the
/// unknown end with whatever the hand-back could not do.
async fn end_unknown(
    session: UpstreamSession,
    feed_tool: &str,
    authority: &Value,
    caller_id: &str,
    known: BTreeSet<String>,
    mut detail: String,
) -> AgentSpawnError {
    let session = if known.is_empty() {
        session
    } else {
        let mut give_back = authority.clone();
        give_back["claim"] = json!({
            "caller_id": caller_id,
            "max_units": 0,
            "release": known,
        });
        let (session, released) = call(session, feed_tool, give_back).await;
        if let Err(err) = released {
            detail = format!("{detail}; also, hand back the items known to have ended: {err}");
        }
        session
    };
    close(session).await;
    AgentSpawnError::EndUnknown(detail)
}

/// Every attempt an item gets. Validation refuses a count that overflows; a definition that
/// reached the drive unvalidated is refused here too, never wrapped to zero attempts.
fn max_attempts(retry: Option<ItemRetry>) -> Result<u32, AgentSpawnError> {
    match retry {
        None => Ok(1),
        Some(r) => r.max_attempts().ok_or_else(|| {
            AgentSpawnError::Spawn(format!(
                "for_each declares max_retries {}; one attempt plus that many retries does not \
                 fit the attempt count",
                r.max_retries
            ))
        }),
    }
}

/// The feed's own totals, as it names them, plus how many items this drive gave up on. A feed
/// that reports no totals yields the drive's count alone.
fn counts(frontier: &Value, failed: usize) -> Value {
    let mut counts = frontier
        .get("totals")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    counts.insert("failed".to_owned(), json!(failed));
    Value::Object(counts)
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
    cwd: std::path::PathBuf,
    ceiling: std::time::Duration,
) -> Result<UpstreamSession, AgentSpawnError> {
    tokio::task::spawn_blocking(move || UpstreamSession::open(&upstream, &cwd, ceiling))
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

    /// The node every retry test drives.
    const NODE: &str = "n1";

    /// What the fake agent says as it finishes: that it submitted, without calling anything.
    const AGENT_CLAIM: &str = r#"{"submitted":true,"summary":"prices a quote"}"#;

    /// Writes the shell script `body` to `path`, already started once, so the drive's ceiling
    /// times the drive and not the OS's check of a new file.
    fn executable(path: &str, body: &str) {
        hylla_test_support::warm_up::write_admitted_script(std::path::Path::new(path), body);
    }

    /// A feed holding one node that becomes accepted once its context has been rendered
    /// `accept_at` times — once per attempt — or never at `0`. Answers by order, as the session
    /// matches them. With `reoffer` false, a claim after the first offers nothing, though the
    /// unclaimed frontier still holds the node. Every release call is appended to `released`.
    fn feed_script(accept_at: u32, reoffer: bool, released: &str) -> String {
        let reply = |content: &str| {
            format!(
                "printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":0,\"result\":{{\"structuredContent\":{content},\"content\":[]}}}}'"
            )
        };
        let units = |pending: bool| {
            let (ids, done, ready) = if pending {
                (format!("[{{\"node_ids\":[\"{NODE}\"],\"level\":0}}]"), 0, 1)
            } else {
                ("[]".to_owned(), 1, 0)
            };
            reply(&format!(
                "{{\"units\":{ids},\"totals\":{{\"eligible\":1,\"done\":{done},\"ready\":{ready},\"blocked\":0}}}}"
            ))
        };
        format!(
            "#!/bin/sh\nctx=0\nclaims=0\nwhile IFS= read -r line; do\n\
             case \"$line\" in *'\"id\"'*) ;; *) continue ;; esac\n\
             case \"$line\" in\n\
             *'\"initialize\"'*) printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":0,\"result\":{{}}}}' ;;\n\
             *'\"name\":\"ctx\"'*) ctx=$((ctx+1)); {ctx_reply} ;;\n\
             *'\"max_units\":0'*) printf '%s\\n' \"$line\" >> '{released}'; {released_reply} ;;\n\
             *'\"claim\":'*) claims=$((claims+1));\n\
               if [ {reoffer} -eq 0 ] && [ \"$claims\" -gt 1 ]; then {withheld};\n\
               elif [ {accept_at} -gt 0 ] && [ \"$ctx\" -ge {accept_at} ]; then {done}; else {pending}; fi ;;\n\
             *) if [ {accept_at} -gt 0 ] && [ \"$ctx\" -ge {accept_at} ]; then {done}; else {pending}; fi ;;\n\
             esac\ndone\n",
            ctx_reply = reply("{\"prompt\":\"summarise n1\"}"),
            released_reply = reply("{\"units\":[],\"released\":[]}"),
            reoffer = u8::from(reoffer),
            withheld = reply(
                "{\"units\":[],\"totals\":{\"eligible\":1,\"done\":0,\"ready\":1,\"blocked\":0}}"
            ),
            done = units(false),
            pending = units(true),
        )
    }

    /// A route whose agent is `sh` printing a finished claude transcript: it ends well, says it
    /// submitted, and calls nothing.
    fn finishing_route() -> AgentRoute {
        let result = serde_json::to_string(AGENT_CLAIM).expect("quote");
        let lines = [
            r#"{"type":"system","subtype":"init","session_id":"s","model":"m","mcp_servers":[]}"#
                .to_owned(),
            format!(
                r#"{{"type":"result","subtype":"success","is_error":false,"result":{result}}}"#
            ),
        ];
        let script = lines
            .iter()
            .map(|l| format!("printf '%s\\n' '{l}'"))
            .collect::<Vec<_>>()
            .join("; ");
        let mut route = unspawned_route();
        route.profile.prefix = vec!["sh".into(), "-c".into(), script];
        route.profile.env =
            std::collections::BTreeMap::from([("PATH".to_owned(), "/usr/bin:/bin".to_owned())]);
        route.profile.timeout_ms = 30_000;
        let mut argv_allow = route.profile.prefix.clone();
        argv_allow.push(route.profile.cmd.clone());
        route.deny_tools = hylla_harness::DenySetDocument {
            deny: Vec::new(),
            allow: Vec::new(),
            args: Vec::new(),
            settings: serde_json::Map::new(),
            argv_allow,
            config_allow: Vec::new(),
        }
        .into();
        route.base_policy = serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": { "hylla_submit_summary": { "presence": "keep" } }
        }))
        .expect("policy");
        route.pin_tools = vec![hylla_harness::ToolDef::new(
            "hylla_submit_summary",
            None,
            json!({
                "type": "object",
                "properties": {
                    "artifact_id": {"type": "string"},
                    "branch": {"type": "string"},
                    "version_pin": {"type": "string"},
                    "node_id": {"type": ["string", "null"]},
                    "caller_id": {"type": ["string", "null"]},
                    "items": {"type": "array"}
                },
                "required": ["artifact_id", "branch", "version_pin", "items"]
            }),
        )];
        route.extra_seed_files = vec![hylla_harness::ExtraSeedFile {
            dest: hylla_agent_skill::SkillHarness::Claude.rundir_dest().into(),
            bytes: b"# protocol\n".to_vec(),
        }];
        route
    }

    /// Drives the one-node feed under `retry`, returning the step's outcome and every agent run
    /// the audit holds, oldest first.
    async fn drive_one(
        accept_at: u32,
        retry: Option<hylla_workflow::ItemRetry>,
    ) -> (
        Result<AgentOutcome, AgentSpawnError>,
        Vec<hylla_audit::RunMeta>,
    ) {
        let (outcome, runs, _) = drive_feed(accept_at, true, retry).await;
        (outcome, runs)
    }

    /// [`drive_one`] over a feed that may withhold the node from later claims, also returning
    /// every release call the feed received.
    async fn drive_feed(
        accept_at: u32,
        reoffer: bool,
        retry: Option<hylla_workflow::ItemRetry>,
    ) -> (
        Result<AgentOutcome, AgentSpawnError>,
        Vec<hylla_audit::RunMeta>,
        Vec<String>,
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = dir.path().to_str().expect("utf8").to_owned();
        let upstream = format!("{base}/feed.sh");
        let released = format!("{base}/released");
        executable(&upstream, &feed_script(accept_at, reoffer, &released));
        let audit = hylla_audit::AuditDb::open(
            format!("{base}/audit.db").as_str(),
            hylla_test_support::shipped_lock_policy(),
        )
        .await
        .expect("audit");
        let spawner = WorkflowAgentSpawner::new(
            std::collections::HashMap::new(),
            hylla_harness::SpawnEngine::new(1),
            audit.clone(),
            format!("{base}/runs"),
            std::collections::BTreeMap::new(),
            hylla_harness::GateProgram::new("/opt/hylla/bin/hylla").expect("absolute"),
        );
        let drive = Drive {
            driver: RouteDriver {
                upstream: UpstreamCommand {
                    command: upstream,
                    args: Vec::new(),
                    env: Vec::new(),
                },
                ceiling: std::time::Duration::from_secs(10),
                run_root: format!("{base}/runs"),
            },
            for_each: ForEach {
                feed_tool: "feed".to_owned(),
                context_tool: "ctx".to_owned(),
                bind: hylla_harness::NODE_PIN_ARG.to_owned(),
                retry,
            },
            claim_units: 1,
            caller_id: "run-1:enrich".to_owned(),
        };
        let req = AgentSpawnRequest {
            run_id: "run-1".to_owned(),
            step_key: "enrich".to_owned(),
            agent_type: "enrichment".to_owned(),
            name: None,
            target: None,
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
        let outcome =
            run_for_each(spawner, finishing_route(), drive, req, CancelToken::new()).await;
        let mut runs = audit
            .runs_by_workflow("wf", None)
            .await
            .expect("runs")
            .items;
        runs.sort_by(|a, b| a.run_id.cmp(&b.run_id));
        let released = match std::fs::read_to_string(&released) {
            Ok(log) => log.lines().map(str::to_owned).collect(),
            // The feed appends only on a release call; none was made.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => panic!("read the release log: {e}"),
        };
        (outcome, runs, released)
    }

    fn retry(max_retries: u32, on_exhausted: ItemExhausted) -> Option<hylla_workflow::ItemRetry> {
        Some(hylla_workflow::ItemRetry {
            max_retries,
            on_exhausted,
        })
    }

    /// Every attempt the feed rejected carries the verdict AND the agent's own last words, in
    /// audit and in the step's report.
    fn assert_judged(detail: Option<&str>) {
        let detail = detail.expect("a judged attempt records why");
        assert!(detail.starts_with(NO_ACCEPTED_SUBMIT), "{detail}");
        assert!(detail.contains("prices a quote"), "{detail}");
    }

    /// An item whose agent's end is unknown stops the drive instead of becoming an attempt to
    /// retry. Fails if the unknown end is judged and retried like any failed attempt.
    #[test]
    fn an_items_unknown_end_is_not_an_attempt() {
        let ended = attempt_of(Err(AgentSpawnError::EndUnknown("reap ran out".into())));
        assert!(
            matches!(&ended, Err(detail) if detail == "reap ran out"),
            "the unknown end stops the drive"
        );
        let Ok(attempt) = attempt_of(Err(AgentSpawnError::Spawn("exec failed".into()))) else {
            panic!("an ordinary failure is an attempt the feed judges");
        };
        assert_eq!(
            attempt.result.expect_err("a failed attempt"),
            "agent spawn error: exec failed"
        );
    }

    /// One unknown end among known ones stops the round, naming that item, while the known
    /// attempts still wait for the feed's verdict. Fails if the unknown item is dropped, filed as
    /// an attempt, or if the round goes on.
    #[test]
    fn a_round_with_an_unknown_end_stops_the_drive() {
        let known = || Attempt {
            audit_run_id: None,
            result: Ok(json!("done")),
        };
        let mut awaiting = BTreeMap::new();
        let round = vec![
            ("n1".to_owned(), Ok(known())),
            ("n2".to_owned(), Err("reap ran out".to_owned())),
            ("n3".to_owned(), Ok(known())),
        ];
        let stopped = sort_round(round, &mut awaiting);
        assert_eq!(stopped, Err("node n2: reap ran out".to_owned()));
        assert_eq!(awaiting.keys().collect::<Vec<_>>(), ["n1", "n3"]);

        let mut awaiting = BTreeMap::new();
        let round = vec![("n1".to_owned(), Ok(known()))];
        assert_eq!(sort_round(round, &mut awaiting), Ok(()));
        assert_eq!(awaiting.len(), 1);
    }

    /// An unknown end leaves the drive as an unknown end, whether its server runs closed or
    /// not. Fails if a failed close folds it into an ordinary, retryable error.
    #[test]
    fn the_drives_unknown_end_survives_the_close() {
        fn unknown() -> Result<AgentOutcome, AgentSpawnError> {
            Err(AgentSpawnError::EndUnknown("node n1: reap ran out".into()))
        }
        let closed: Result<(), String> = Ok(());
        let kept = with_close(unknown(), closed);
        assert!(
            matches!(&kept, Err(AgentSpawnError::EndUnknown(d)) if d == "node n1: reap ran out"),
            "{kept:?}"
        );
        let failed: Result<(), String> = Err("audit locked".into());
        match with_close(unknown(), failed) {
            Err(AgentSpawnError::EndUnknown(d)) => {
                assert!(
                    d.contains("reap ran out") && d.contains("audit locked"),
                    "{d}"
                );
            }
            other => panic!("expected EndUnknown, got {other:?}"),
        }
        let ordinary = with_close(
            Err(AgentSpawnError::Spawn("x".into())),
            Err::<(), _>("audit locked"),
        );
        assert!(
            matches!(ordinary, Err(AgentSpawnError::Spawn(_))),
            "{ordinary:?}"
        );
    }

    #[test]
    fn max_attempts_is_one_plus_the_declared_retries_and_never_wraps() {
        assert_eq!(max_attempts(None).expect("no retry"), 1);
        assert_eq!(
            max_attempts(retry(u32::MAX - 1, ItemExhausted::FailStep)).expect("fits"),
            u32::MAX
        );
        assert!(max_attempts(retry(u32::MAX, ItemExhausted::Release)).is_err());
    }

    mod real_program {
        use super::*;

        /// A drive whose server outlives EOF is killed when the session drops, and cannot close its
        /// own audit run. The drive closes it as killed, keyed to the holder its server was pinned to;
        /// another agent's open run is left alone.
        #[tokio::test(flavor = "multi_thread")]
        async fn a_killed_drive_server_leaves_no_run_open() {
            let dir = tempfile::tempdir().expect("tempdir");
            let base = dir.path().to_str().expect("utf8").to_owned();
            let argv_file = format!("{base}/argv");
            let cwd_file = format!("{base}/cwd");
            let upstream = format!("{base}/upstream.sh");
            let answer = r#"{"jsonrpc":"2.0","id":0,"result":{"structuredContent":{"units":[]},"content":[]}}"#;
            executable(
                &upstream,
                &format!(
                    "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{argv_file}'\npwd -P > '{cwd_file}'\n\
                 while IFS= read -r line; do case \"$line\" in *'\"id\"'*) printf '%s\\n' '{answer}';; esac; done\n\
                 exec /bin/sleep 30\n"
                ),
            );

            let audit = hylla_audit::AuditDb::open(
                format!("{base}/audit.db").as_str(),
                hylla_test_support::shipped_lock_policy(),
            )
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
                hylla_harness::GateProgram::new("/opt/hylla/bin/hylla").expect("absolute"),
            );
            let drive = Drive {
                driver: RouteDriver {
                    upstream: UpstreamCommand {
                        command: upstream.clone(),
                        args: vec!["serve".to_owned()],
                        env: Vec::new(),
                    },
                    ceiling: std::time::Duration::from_secs(5),
                    run_root: format!("{base}/runs"),
                },
                for_each: ForEach {
                    feed_tool: "feed".to_owned(),
                    context_tool: "ctx".to_owned(),
                    bind: hylla_harness::NODE_PIN_ARG.to_owned(),
                    retry: None,
                },
                claim_units: 1,
                caller_id: holder.to_owned(),
            };
            let req = AgentSpawnRequest {
                run_id: "run-1".to_owned(),
                step_key: "enrich".to_owned(),
                agent_type: "enrichment".to_owned(),
                name: None,
                target: None,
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

            // The drive's server ran in its own RunDir under the run root, never in this process's
            // working dir, and that tree is gone once the drive ends.
            let cwd = std::fs::read_to_string(&cwd_file).expect("the upstream recorded its cwd");
            let cwd = std::path::PathBuf::from(cwd.trim_end());
            let runs = std::path::Path::new(&base)
                .canonicalize()
                .expect("canonical base")
                .join("runs")
                .join("runs");
            assert!(
                cwd.starts_with(&runs),
                "{} is not under {}",
                cwd.display(),
                runs.display()
            );
            assert!(cwd.ends_with("workspace"), "{}", cwd.display());
            assert!(
                !cwd.exists(),
                "the drive's run dir outlived the drive: {}",
                cwd.display()
            );
        }

        /// An attempt the feed did not accept is tried again, and the item counts as
        /// done once an attempt is accepted.
        #[tokio::test(flavor = "multi_thread")]
        async fn a_rejected_attempt_is_retried_until_one_is_accepted() {
            let (outcome, runs) = drive_one(2, retry(2, ItemExhausted::FailStep)).await;
            let output = outcome.expect("the second attempt is accepted").output;
            assert_eq!(output["submitted"][0]["node_id"], json!(NODE));
            assert_eq!(output["submitted"][0]["attempts"], json!(2));
            assert_eq!(output["retried"].as_array().map(Vec::len), Some(1));
            assert_judged(output["retried"][0]["why"].as_str());
            assert_eq!(
                output["counts"],
                json!({"eligible": 1, "done": 1, "ready": 0, "blocked": 0, "failed": 0})
            );
            assert_eq!(runs.len(), 2, "two agents ran: {runs:?}");
            assert_judged(runs[0].failure_detail.as_deref());
            assert_eq!(
                runs[1].failure_detail, None,
                "the accepted attempt is not judged"
            );
        }

        /// Past the declared retries the item routes as declared: `fail_step` fails the step naming
        /// it; every attempt is audited with its reason.
        #[tokio::test(flavor = "multi_thread")]
        async fn exhausted_retries_fail_the_step_when_declared() {
            let (outcome, runs) = drive_one(0, retry(2, ItemExhausted::FailStep)).await;
            let err = outcome.expect_err("never accepted").to_string();
            assert!(err.contains("1 node(s) were not summarised"), "{err}");
            assert!(
                err.contains(NO_ACCEPTED_SUBMIT) && err.contains("prices a quote"),
                "{err}"
            );
            assert!(err.contains(r#""attempt":3"#), "{err}");
            assert!(err.contains(r#""failed":1"#), "the counts name it: {err}");
            assert_eq!(runs.len(), 3, "one attempt plus two retries: {runs:?}");
            for run in &runs {
                assert_judged(run.failure_detail.as_deref());
            }
        }

        /// `release` hands the exhausted item back and lets the step complete, still reporting it.
        #[tokio::test(flavor = "multi_thread")]
        async fn exhausted_retries_release_the_item_when_declared() {
            let (outcome, runs) = drive_one(0, retry(1, ItemExhausted::Release)).await;
            let output = outcome.expect("release completes the step").output;
            assert_eq!(output["failed"][0]["node_id"], json!(NODE));
            assert_eq!(output["failed"][0]["attempt"], json!(2));
            assert_eq!(output["counts"]["failed"], json!(1));
            assert_eq!(
                output["counts"]["ready"],
                json!(1),
                "handed back, so offered again"
            );
            assert_eq!(runs.len(), 2);
        }

        /// An item that failed with attempts left and that no later claim offers is still held by
        /// this drive; it is reported AND handed back, never left to its lease.
        #[tokio::test(flavor = "multi_thread")]
        async fn an_item_never_reoffered_for_retry_is_released() {
            let (outcome, runs, released) =
                drive_feed(0, false, retry(2, ItemExhausted::FailStep)).await;
            let err = outcome.expect_err("never accepted").to_string();
            assert!(err.contains("did not offer it again"), "{err}");
            assert_eq!(runs.len(), 1, "no later claim offered it: {runs:?}");
            assert_eq!(released.len(), 1, "one release call: {released:?}");
            assert!(
                released[0].contains(&format!(r#""release":["{NODE}"]"#)),
                "the held item is handed back: {released:?}"
            );
        }

        /// The exhausted item `release` hands back reaches the feed's release call.
        #[tokio::test(flavor = "multi_thread")]
        async fn an_exhausted_item_is_handed_back_to_the_feed() {
            let (outcome, _, released) =
                drive_feed(0, true, retry(0, ItemExhausted::Release)).await;
            outcome.expect("release completes the step");
            assert_eq!(released.len(), 1, "{released:?}");
            assert!(
                released[0].contains(&format!(r#""release":["{NODE}"]"#)),
                "{released:?}"
            );
        }

        /// A retry count whose attempt total overflows is refused before the feed is touched, never
        /// wrapped to zero attempts.
        #[tokio::test(flavor = "multi_thread")]
        async fn a_retry_count_past_the_attempt_counter_is_refused() {
            let (outcome, runs, released) =
                drive_feed(1, true, retry(u32::MAX, ItemExhausted::FailStep)).await;
            let err = outcome.expect_err("refused").to_string();
            assert!(err.contains(&format!("max_retries {}", u32::MAX)), "{err}");
            assert!(runs.is_empty(), "no agent ran: {runs:?}");
            assert!(released.is_empty());
        }

        /// No retry declared: one attempt, and its failure fails the step.
        #[tokio::test(flavor = "multi_thread")]
        async fn no_declared_retry_tries_once() {
            let (outcome, runs) = drive_one(2, None).await;
            let err = outcome.expect_err("one attempt, rejected").to_string();
            assert!(err.contains(r#""attempt":1"#), "{err}");
            assert_eq!(runs.len(), 1);
            assert_judged(runs[0].failure_detail.as_deref());
        }
    }

    #[test]
    fn counts_carry_the_feeds_totals_and_the_drives_failures() {
        let frontier =
            json!({"units": [], "totals": {"eligible": 69, "done": 63, "ready": 3, "blocked": 3}});
        assert_eq!(
            counts(&frontier, 3),
            json!({"eligible": 69, "done": 63, "ready": 3, "blocked": 3, "failed": 3})
        );
        assert_eq!(counts(&json!({"units": []}), 0), json!({"failed": 0}));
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
