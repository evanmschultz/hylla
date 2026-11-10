//! `hylla_settings_request` asks for several settings changes as one request,
//! and every settings change made over MCP waits for the person's yes in the
//! app (DL-483 item 3, DL-631 item 2), on the desktop and the phone alike.
//!
//! A call to a settings tool ([`needs_approval`](crate::tools::settings_request::needs_approval)) never reaches `settings.db`.
//! The call runs, with every check its tool makes, against a private copy of
//! the file; what it changed there becomes a question on the board that lists
//! every setting from and to, pushed like any question. The call returns at
//! once, saying it waits. Nothing is applied until the person approves in the
//! app, which applies the whole change in one write; a denial applies nothing
//! and its words go back to the agent as the question's answer.
//!
//! The caller is resumed by the decision, never held waiting for it: the
//! request and every row it would write live in `work.db`, so an approval
//! applies whether or not the asking session is still running, and an answer
//! reaches it over its board channel or `hylla_card_get` after a restart.
//!
//! Several calls asked together are ONE request: one decision, one write.
//!
//! The board's own columns are changed through `hylla_board_column_change`,
//! which takes the id of the person's yes to a question naming the change
//! (DL-574 item 6). It stays its own path: removing a column must hold the
//! column's cards in `work.db` while its declaration leaves `settings.db`,
//! which a write of `settings.db` rows alone cannot.

use hylla_work::{AskedChange, Author, NewCard, NewQuestion, SettingsCall, WorkNodeKind};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock as Content};
use rmcp::service::RequestContext;
use rmcp::{RoleServer, tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::HyllaServer;
use crate::registry::{self, ToolCategory};
use crate::tools::card::{ToAgent, log_raw_cas_refusal};

/// The tool that asks for several settings changes as one request.
pub const REQUEST_TOOL: &str = "hylla_settings_request";

/// Mutating tools filed under Settings that change nothing a person set, each
/// with why. Every other mutating Settings tool needs approval.
pub const NOT_A_SETTING: &[(&str, &str)] = &[(
    "hylla_terminal_close",
    "ends a terminal's processes; it stores nothing",
)];

/// What every gated tool's description says, so an agent knows before it
/// calls that the call asks rather than applies.
pub const WAITS_FOR_APPROVAL: &str = "Asks first: nothing changes until the person approves this in the Hylla app, and the call returns waiting_for_approval with a card_id whose answer brings their decision (see hylla_settings_request).";

/// Whether a call to `wire_name` must wait for the person's yes before it
/// changes anything: every mutating Settings tool, except the request tool
/// itself and the [`NOT_A_SETTING`] actions.
#[must_use]
pub fn needs_approval(wire_name: &str) -> bool {
    registry::find(wire_name).is_some_and(|spec| {
        spec.category == ToolCategory::Settings
            && spec.mutating
            && spec.wire_name != REQUEST_TOOL
            && !NOT_A_SETTING.iter().any(|(name, _)| *name == wire_name)
    })
}

/// One call within a request.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsCallParam {
    /// The settings tool, e.g. `hylla_admin_routes_set`.
    pub tool: String,
    /// The arguments that tool takes.
    pub arguments: serde_json::Map<String, serde_json::Value>,
}

/// `hylla_settings_request` input.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsRequestParams {
    /// Each change, as its own settings tool takes it, in order. Each runs
    /// after the ones before it, so a later call sees an earlier one's change.
    pub calls: Vec<SettingsCallParam>,
    /// Why, in one or two plain sentences the person reads first.
    #[serde(default)]
    pub reason: Option<String>,
}

/// A failure doing `what`, tagged for a client to branch on.
fn failed(what: &str, e: &dyn std::fmt::Display) -> rmcp::ErrorData {
    rmcp::ErrorData::internal_error(
        format!("{what}: {e}; nothing was changed"),
        Some(serde_json::json!({ "hylla_error": "settings-request-failed" })),
    )
}

/// A board write of this request that failed, in the words an agent reads.
pub(crate) fn board_failed(what: &str, e: &hylla_work::WorkError) -> rmcp::ErrorData {
    log_raw_cas_refusal(REQUEST_TOOL, e);
    if e.is_raw_cas_fault() {
        return rmcp::ErrorData::internal_error(
            format!("{what}: {}; nothing was changed", ToAgent(e)),
            Some(serde_json::json!({ "hylla_error": "read-cannot-complete" })),
        );
    }
    failed(what, &ToAgent(e))
}

/// A refusal before anything was asked, tagged for a client to branch on.
fn refused(code: &str, message: impl Into<String>) -> rmcp::ErrorData {
    rmcp::ErrorData::invalid_params(
        message.into(),
        Some(serde_json::json!({ "hylla_error": code })),
    )
}

/// Longest value a summary line shows before it says it was shortened.
const SHOWN_VALUE_CHARS: usize = 120;

fn shortened(value: Option<&str>, absent: &str) -> String {
    match value {
        None => absent.to_owned(),
        Some(v) if v.chars().count() > SHOWN_VALUE_CHARS => {
            let cut: String = v.chars().take(SHOWN_VALUE_CHARS).collect();
            format!("{cut}… (shortened; open the request for all of it)")
        }
        Some(v) => v.to_owned(),
    }
}

/// The question's text: the reason, then one line per change, within the
/// declared body limit. Lines that do not fit are counted, never dropped
/// silently; the request itself carries every one.
fn question_body(
    reason: Option<&str>,
    shown: &[hylla_settings::ShownChange],
    max_chars: usize,
) -> String {
    let mut body = String::new();
    if let Some(reason) = reason.map(str::trim).filter(|r| !r.is_empty()) {
        body.push_str(reason);
        body.push_str("\n\n");
    }
    body.push_str(&format!(
        "{} {} would change. Nothing changes until you approve.\n",
        shown.len(),
        if shown.len() == 1 {
            "setting"
        } else {
            "settings"
        }
    ));
    for (i, line) in shown.iter().enumerate() {
        let words = line.words();
        let next = format!(
            "\n- {}{}: {} → {}",
            words.name,
            words.place.map(|p| format!(" ({p})")).unwrap_or_default(),
            shortened(words.from.as_deref(), "not set"),
            shortened(words.to.as_deref(), "removed")
        );
        let rest = shown.len() - i;
        let tail = format!("\n\n…and {rest} more. Open the request to see every one.");
        if body.chars().count() + next.chars().count() + tail.chars().count() > max_chars {
            body.push_str(&tail);
            return body;
        }
        body.push_str(&next);
    }
    body
}

/// The settings `shown` changes, each once, by the name the Settings window
/// gives it, the first two named and the rest counted: "Largest attachment",
/// "A, B", "A, B and 2 more".
fn named_settings(shown: &[hylla_settings::ShownChange]) -> (usize, String) {
    let mut names: Vec<String> = Vec::new();
    for line in shown {
        let name = hylla_settings::setting_words(&line.setting).0;
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let said = match names.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [a, b] => format!("{a}, {b}"),
        [a, b, rest @ ..] => format!("{a}, {b} and {} more", rest.len()),
    };
    (names.len(), said)
}

/// The request card's title.
fn request_title(shown: &[hylla_settings::ShownChange]) -> String {
    match named_settings(shown) {
        (0, _) => "Change settings".to_owned(),
        (1, one) => format!("Change setting: {one}"),
        (n, named) => format!("Change {n} settings: {named}"),
    }
}

/// The question's title, which is also the line a push to the phone shows.
fn question_title(shown: &[hylla_settings::ShownChange]) -> String {
    match named_settings(shown) {
        (0, _) => "Approve this settings change?".to_owned(),
        (_, named) => format!("Approve changing {named}?"),
    }
}

/// `text` as one plain line within `max` characters; a cut says so with "…".
fn one_line(text: &str, max: usize) -> String {
    let line: String = text
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{2028}' | '\u{2029}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        })
        .collect();
    let line = line.trim();
    if line.chars().count() > max {
        let mut cut: String = line.chars().take(max.saturating_sub(1)).collect();
        cut.push('…');
        cut
    } else {
        line.to_owned()
    }
}

impl HyllaServer {
    /// Who asks, by the one name the person addresses them by on the board:
    /// this session's board name when it has a board channel, so the answer
    /// comes back over it, otherwise the client's own name; either taken to
    /// the session name it is an alias of. The request card's maker, the
    /// question's asker, its words and its "To" then all say the same name.
    async fn settings_asker(
        &self,
        context: &RequestContext<RoleServer>,
        settings: &hylla_settings::SettingsDb,
    ) -> Result<Author, rmcp::ErrorData> {
        let said = match self.board_channel.as_ref() {
            Some(channel) => channel.author().as_str().to_owned(),
            None => context
                .peer
                .peer_info()
                .ok_or_else(|| {
                    refused(
                        "settings-request-refused",
                        "the call arrived before the client said who it is",
                    )
                })?
                .client_info
                .name
                .clone(),
        };
        let names = settings.board_names().await.map_err(|e| {
            rmcp::ErrorData::internal_error(
                format!(
                    "could not read the board's names to sign the request: {e}; nothing was changed"
                ),
                Some(serde_json::json!({ "hylla_error": "settings-request-failed" })),
            )
        })?;
        let name = names.current(&said).to_owned();
        Author::named(name.clone()).map_err(|e| {
            refused(
                "settings-request-refused",
                format!(
                    "the name {name:?} cannot sign a board question ({e}); start the serve with --board-channel"
                ),
            )
        })
    }

    /// Runs `calls` against a copy of `settings.db` and asks the person to
    /// approve what they changed. Applies nothing.
    pub(crate) async fn ask_for_settings_change(
        &self,
        calls: Vec<SettingsCall>,
        reason: Option<String>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, rmcp::ErrorData> {
        if calls.is_empty() {
            return Err(refused(
                "settings-request-refused",
                "a settings request names at least one call",
            ));
        }
        for call in &calls {
            if !needs_approval(&call.tool) {
                return Err(refused(
                    "settings-request-refused",
                    format!(
                        "`{}` is not a settings tool this request can carry; it takes every mutating Settings tool except {REQUEST_TOOL} and {}",
                        call.tool,
                        NOT_A_SETTING
                            .iter()
                            .map(|(n, _)| *n)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                ));
            }
            self.scope().check_tool(&call.tool)?;
        }
        let settings = self.settings_db().map_err(rmcp::ErrorData::from)?.clone();
        let work = self
            .work_graph()
            .ok_or_else(|| refused("settings-request-refused", "this serve has no board, so a settings change cannot be asked; nothing was changed"))?;
        let limits = *self
            .work_limits()
            .ok_or_else(|| refused("settings-request-refused", "this serve has no declared board limits, so a settings change cannot be asked; nothing was changed"))?;
        let asker = self.settings_asker(&context, &settings).await?;

        let copy = settings
            .scratch_copy()
            .await
            .map_err(|e| failed("could not copy settings.db to try the change", &e))?;
        let trial = self.clone().with_settings(copy.db().clone());
        // What each call answered against the copy: what it will have done
        // once the person approves.
        let mut answered = Vec::with_capacity(calls.len());
        for call in &calls {
            let mut request = CallToolRequestParams::new(call.tool.clone());
            if let serde_json::Value::Object(arguments) = &call.arguments {
                request = request.with_arguments(arguments.clone());
            }
            let tcc =
                rmcp::handler::server::tool::ToolCallContext::new(&trial, request, context.clone());
            let tried = Self::route_call(tcc).await?;
            if tried.is_error == Some(true) {
                return Ok(tried);
            }
            answered.push(tried);
        }
        let changes = copy
            .changes()
            .await
            .map_err(|e| failed("could not read back what the change would do", &e))?;
        let shown = changes.shown();
        // Rows whose only change is when they were written change nothing a
        // person set.
        if changes.is_empty() || shown.is_empty() {
            // A call that changes nothing applies nothing, so its own answer
            // is the truth and no one need be asked.
            if answered.len() == 1 {
                return Ok(answered.remove(0));
            }
            return Ok(CallToolResult::error(vec![Content::text(
                serde_json::json!({
                    "status": "unchanged",
                    "hylla_error": "settings-unchanged",
                    "next": "Every setting is already what the call asks for, so nothing was asked and nothing changed.",
                })
                .to_string(),
            )]));
        }

        let columns = hylla_work::board_columns(&settings)
            .await
            .map_err(|e| failed("could not read the board's columns", &e))?;
        let Some(column) = columns
            .list()
            .iter()
            .find(|c| c.needs_human)
            .map(|c| c.name.clone())
        else {
            return Err(refused(
                "settings-request-refused",
                "no board column asks the person (needs_human), so a settings change has nowhere to wait for their yes; nothing was changed",
            ));
        };
        let declared = columns
            .declared()
            .map_err(|e| failed("could not read the board's columns", &e))?;
        let key = uuid::Uuid::new_v4().to_string();
        let max = limits.title_max_chars();
        let card = work
            .create_card_referencing(
                NewCard {
                    key: key.clone(),
                    author: asker.clone(),
                    title: one_line(&request_title(&shown), max),
                    column,
                    body: format!(
                        "{} asks to change settings. It waits for your Approve or Deny below.",
                        asker.as_str()
                    ),
                    to: Vec::new(),
                },
                &declared,
                &limits,
                Vec::new(),
                &[],
                None,
            )
            .await
            // Written into the column that asks the person, so it can lose that column's row.
            .map_err(|e| board_failed("could not put the request on the board", &e))?;
        let asked = work
            .ask_settings(
                &card.id,
                NewQuestion {
                    key: key.clone(),
                    author: asker,
                    title: one_line(&question_title(&shown), max),
                    body: question_body(reason.as_deref(), &shown, limits.body_max_chars()),
                    refs: Vec::new(),
                    to: Vec::new(),
                    terminal: self.terminal_identity().map(str::to_owned),
                },
                AskedChange {
                    reason,
                    calls,
                    changes,
                },
                &limits,
            )
            .await
            .map_err(|e| board_failed("could not ask the person on the board", &e))?;
        let pushed = match self.notify() {
            Some(notify) => serde_json::to_value(self.push_question(work, notify, &asked).await)
                .unwrap_or(serde_json::Value::Null),
            None => serde_json::json!({
                "status": "failed",
                "error": "this serve declares no notify sink, so the phone was not told; the request is on the board",
            }),
        };
        debug_assert_eq!(asked.kind, WorkNodeKind::Question);
        Ok(CallToolResult::error(vec![Content::text(
            serde_json::json!({
                "status": "waiting_for_approval",
                "hylla_error": "awaiting-approval",
                "applied": false,
                "card_id": key,
                "card_node_id": card.id.to_string(),
                "question_id": asked.id.to_string(),
                "changes": shown,
                // As the person reads them, so the agent can talk about them
                // in the same words.
                "changes_in_words": shown.iter().map(hylla_settings::ShownChange::words).collect::<Vec<_>>(),
                "once_approved": answered
                    .into_iter()
                    .map(|r| r.structured_content.unwrap_or(serde_json::Value::Null))
                    .collect::<Vec<_>>(),
                "notify": pushed,
                "next": "Nothing is changed yet. The person approves or denies this in the Hylla app, on the desktop or the phone. Their answer comes to you on the board, with their words when they deny it; read it with hylla_card_get on card_id. Calling again makes a second request.",
            })
            .to_string(),
        )]))
    }
}

#[tool_router(router = settings_request_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Asks the person to approve several settings changes as one request.
    #[tool(
        name = "hylla_settings_request",
        description = "Orch-only: asks the person to approve several settings changes as ONE request. calls lists each change as {tool, arguments}, exactly as that settings tool takes them, in order; reason says why, for the person. Every call is checked as its own tool checks it, then the person sees every setting from and to in the app, on the desktop and the phone, and approves or denies it all. Nothing changes before they approve; an approval applies everything in one write, a denial nothing, and their answer, with their words on a denial, comes back on the board. A single settings tool call asks the same way, as a request of one."
    )]
    async fn hylla_settings_request_tool(
        &self,
        Parameters(params): Parameters<SettingsRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, rmcp::ErrorData> {
        self.scope().check_tool(REQUEST_TOOL)?;
        let calls = params
            .calls
            .into_iter()
            .map(|c| SettingsCall {
                tool: c.tool,
                arguments: serde_json::Value::Object(c.arguments),
            })
            .collect();
        self.ask_for_settings_change(calls, params.reason, context)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{AuthorityClass, REGISTRY};

    async fn direct_route_approval_control(decision: &str) {
        direct_route_dispatch_control(decision, None).await;
    }

    async fn direct_route_dispatch_control(decision: &str, public_tool: Option<&str>) {
        use hylla_settings::{DirectRouteScope, SettingsDb, SettingsDecision, SettingsError};
        use hylla_work::{WorkError, WorkGraph, WorkLimits};
        use rmcp::ServiceExt as _;
        use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};

        let dir = tempfile::tempdir().expect("owned fixture");
        let settings = SettingsDb::open(
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).unwrap(),
        )
        .await
        .unwrap();
        let mut cascade = hylla_config::Cascade::new();
        hylla_config::push_shipped_defaults(&mut cascade).unwrap();
        let work_path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).unwrap();
        let work = WorkGraph::open_at(&work_path, &cascade).await.unwrap();
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let scope = if decision == "role-denied" {
            crate::ScopeBinding::unrestricted().with_authority(Some(
                crate::authority::AuthorityBinding {
                    artifact: hylla_model::ArtifactRef::new("fixture/approval", "main").unwrap(),
                    version_pin: crate::authority::VersionPin::Latest,
                    version_range: None,
                    identity: None,
                },
            ))
        } else {
            crate::ScopeBinding::unrestricted()
        };
        let server = HyllaServer::new(scope, std::sync::Arc::new(storage))
            .with_settings(settings.clone())
            .with_work(work)
            .with_work_limits(WorkLimits::resolve(&cascade).unwrap());
        let (mut writes, server_reads) = tokio::io::duplex(64 * 1024);
        let (server_writes, reads) = tokio::io::duplex(64 * 1024);
        let mut reads = BufReader::new(reads);
        let (running, ()) =
            tokio::join!(server.serve((server_reads, server_writes)), async {
                writes.write_all(concat!(
                "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{",
                "\"protocolVersion\":\"2025-11-25\",\"capabilities\":{},",
                "\"clientInfo\":{\"name\":\"approval-control\",\"version\":\"0.1.0\"}}}\n"
            ).as_bytes()).await.unwrap();
                let mut line = String::new();
                reads.read_line(&mut line).await.unwrap();
                let init: serde_json::Value = serde_json::from_str(&line).unwrap();
                assert_eq!(init["id"], 1, "{init}");
                writes
                    .write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n")
                    .await
                    .unwrap();
            });
        let running = running.expect("real MCP handshake");
        let provider = serde_json::json!({
            "base_url": "http://127.0.0.1:1/v1", "auth_mode": "api_key",
            "key_env_var": "HYLLA_APPROVAL_CONTROL_KEY_NAME", "timeout_ms": 30000,
            "connect_timeout_ms": 5000,
            "request_extra": "{\"provider\":{\"order\":[\"fixture\"]}}"
        });
        let mut request = serde_json::json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
                "name": REQUEST_TOOL, "arguments": {"calls": [
                    {"tool": "hylla_settings_provider_set", "arguments": {"provider_id": "fixture", "setting": provider}},
                    {"tool": "hylla_settings_direct_route_set", "arguments": {
                        "task": "summarize", "scope": "global", "model_algo_id": "summary_model"
                    }}
                ]}
            }
        });
        if let Some(tool) = public_tool {
            let call = request["params"]["arguments"]["calls"]
                .as_array()
                .unwrap()
                .iter()
                .find(|call| call["tool"] == tool)
                .unwrap()
                .clone();
            request["params"] = serde_json::json!({"name": tool, "arguments": call["arguments"]});
            if decision == "invalid" {
                if tool == "hylla_settings_provider_set" {
                    request["params"]["arguments"]["setting"]["request_extra"] =
                        serde_json::json!("not JSON");
                } else {
                    request["params"]["arguments"]["model_algo_id"] = serde_json::json!("");
                }
            }
        }
        writes
            .write_all(format!("{request}\n").as_bytes())
            .await
            .unwrap();
        let response = loop {
            let mut line = String::new();
            assert_ne!(reads.read_line(&mut line).await.unwrap(), 0);
            let value: serde_json::Value = serde_json::from_str(&line).unwrap();
            if value["id"] == 2 {
                break value;
            }
        };
        if matches!(decision, "invalid" | "role-denied") {
            assert!(
                response.get("error").is_some() || response["result"]["isError"] == true,
                "{response}"
            );
            assert!(
                !response.to_string().contains("waiting_for_approval"),
                "{response}"
            );
            if decision == "role-denied" {
                assert_eq!(
                    response["error"]["data"]["hylla_error"], "settings-admin-forbidden",
                    "{response}"
                );
            } else {
                let text = response.to_string();
                let field = if public_tool == Some("hylla_settings_provider_set") {
                    "request_extra"
                } else {
                    "algorithm id"
                };
                assert!(text.contains(field), "{response}");
            }
            assert!(settings.provider_get("fixture").await.unwrap().is_none());
            assert!(
                settings
                    .direct_route_get(&DirectRouteScope::Global, "summarize")
                    .await
                    .unwrap()
                    .is_none()
            );
            drop(writes);
            drop(reads);
            running.waiting().await.unwrap();
            return;
        }
        assert!(response.get("error").is_none(), "{response}");
        let body: serde_json::Value =
            serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(body["status"], "waiting_for_approval", "{body}");
        assert_eq!(body["applied"], false);
        assert!(settings.provider_get("fixture").await.unwrap().is_none());
        assert!(
            settings
                .direct_route_get(&DirectRouteScope::Global, "summarize")
                .await
                .unwrap()
                .is_none()
        );
        let question: hylla_model::NodeId =
            serde_json::from_value(body["question_id"].clone()).unwrap();
        let work = WorkGraph::open_at(&work_path, &cascade).await.unwrap();
        let pending = work.node(&question).await.unwrap();
        let Some(hylla_work::SettingsApproval::Request { calls, shown, .. }) =
            pending.settings_approval
        else {
            panic!("missing structured proposal");
        };
        let changes_provider = public_tool != Some("hylla_settings_direct_route_set");
        let changes_route = public_tool != Some("hylla_settings_provider_set");
        assert_eq!(calls.len(), if public_tool.is_some() { 1 } else { 2 });
        if let Some(tool) = public_tool {
            assert_eq!(calls[0].tool, tool);
            assert_eq!(calls[0].arguments, request["params"]["arguments"]);
        }
        if changes_provider {
            assert_eq!(calls[0].arguments["setting"], provider);
        }
        assert_eq!(
            shown
                .iter()
                .any(|row| row.setting == "settings · providers.fixture"),
            changes_provider
        );
        assert_eq!(
            shown
                .iter()
                .any(|row| row.setting == "settings · routes.direct.global.summarize"),
            changes_route
        );
        let expected_settings: std::collections::BTreeSet<&str> = [
            changes_provider.then_some("settings · providers.fixture"),
            changes_route.then_some("settings · routes.direct.global.summarize"),
        ]
        .into_iter()
        .flatten()
        .collect();
        assert_eq!(
            shown
                .iter()
                .map(|row| row.setting.as_str())
                .collect::<std::collections::BTreeSet<_>>(),
            expected_settings
        );
        assert_eq!(
            shown.len(),
            usize::from(changes_provider) * provider.as_object().unwrap().len()
                + usize::from(changes_route)
        );
        let developer = Author::new("developer").unwrap();
        if decision == "stale" {
            settings
                .setting_set(
                    if changes_route {
                        "routes.direct.global.summarize"
                    } else {
                        "providers.fixture"
                    },
                    &if changes_route {
                        serde_json::json!({"model_algo_id": "newer_model"})
                    } else {
                        let mut newer = provider.clone();
                        newer["timeout_ms"] = serde_json::json!(45000);
                        newer
                    },
                )
                .await
                .unwrap();
        }
        let answer = hylla_work::settings_request::decide(
            &work,
            &settings,
            &question,
            &developer,
            if decision == "deny" {
                SettingsDecision::Deny {
                    comment: Some("Keep the current route.".to_owned()),
                }
            } else {
                SettingsDecision::Approve
            },
            vec!["approval-control".to_owned()],
        )
        .await;
        match decision {
            "approve" => {
                let answered = answer.unwrap();
                assert!(answered.answer.body.starts_with("Approved."));
                let reopened = SettingsDb::open(
                    camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).unwrap(),
                )
                .await
                .unwrap();
                let stored = reopened.provider_get("fixture").await.unwrap();
                assert_eq!(stored.is_some(), changes_provider);
                if let Some(stored) = stored {
                    let stored = serde_json::to_value(stored).unwrap();
                    for (field, expected) in provider.as_object().unwrap() {
                        assert_eq!(&stored[field], expected, "{field}");
                    }
                }
                let route = reopened
                    .direct_route_get(&DirectRouteScope::Global, "summarize")
                    .await
                    .unwrap();
                assert_eq!(route.is_some(), changes_route);
                if let Some(route) = route {
                    assert_eq!(route.model_algo_id, "summary_model");
                }
                assert_eq!(answered.answer.to, vec!["approval-control".to_owned()]);
            }
            "deny" => {
                let answered = answer.unwrap();
                assert!(answered.answer.body.contains("Keep the current route."));
                assert!(settings.provider_get("fixture").await.unwrap().is_none());
                assert!(
                    settings
                        .direct_route_get(&DirectRouteScope::Global, "summarize")
                        .await
                        .unwrap()
                        .is_none()
                );
            }
            "stale" => {
                assert!(
                    matches!(&answer, Err(WorkError::SettingsDecision(e)) if matches!(**e, SettingsError::ChangeStale { .. })),
                    "{answer:?}"
                );
                if changes_route {
                    assert!(
                        settings.provider_get("fixture").await.unwrap().is_none(),
                        "the other batch row must roll back"
                    );
                    assert_eq!(
                        settings
                            .direct_route_get(&DirectRouteScope::Global, "summarize")
                            .await
                            .unwrap()
                            .unwrap()
                            .model_algo_id,
                        "newer_model"
                    );
                } else {
                    let stored = serde_json::to_value(
                        settings.provider_get("fixture").await.unwrap().unwrap(),
                    )
                    .unwrap();
                    assert_eq!(stored["timeout_ms"], 45000);
                    for (field, expected) in provider.as_object().unwrap() {
                        if field != "timeout_ms" {
                            assert_eq!(&stored[field], expected, "{field}");
                        }
                    }
                    assert!(
                        settings
                            .direct_route_get(&DirectRouteScope::Global, "summarize")
                            .await
                            .unwrap()
                            .is_none()
                    );
                }
                assert!(
                    settings
                        .settings_request_decision(question.as_str())
                        .await
                        .unwrap()
                        .is_none()
                );
            }
            _ => unreachable!(),
        }
        drop(writes);
        drop(reads);
        running.waiting().await.unwrap();
    }

    #[tokio::test]
    async fn direct_route_provider_proposal_approves_exact_rows() {
        direct_route_approval_control("approve").await;
    }

    #[tokio::test]
    async fn direct_route_provider_denial_keeps_settings_unchanged() {
        direct_route_approval_control("deny").await;
    }

    #[tokio::test]
    async fn direct_route_provider_stale_proposal_is_atomic() {
        direct_route_approval_control("stale").await;
    }

    #[tokio::test]
    async fn public_provider_set_approves_and_reopens() {
        direct_route_dispatch_control("approve", Some("hylla_settings_provider_set")).await;
    }

    #[tokio::test]
    async fn public_provider_set_denial_writes_nothing() {
        direct_route_dispatch_control("deny", Some("hylla_settings_provider_set")).await;
    }

    #[tokio::test]
    async fn public_provider_set_stale_keeps_newer_row() {
        direct_route_dispatch_control("stale", Some("hylla_settings_provider_set")).await;
    }

    #[tokio::test]
    async fn public_provider_set_invalid_extra_is_loud() {
        direct_route_dispatch_control("invalid", Some("hylla_settings_provider_set")).await;
    }

    #[tokio::test]
    async fn public_provider_set_role_bound_is_denied() {
        direct_route_dispatch_control("role-denied", Some("hylla_settings_provider_set")).await;
    }

    #[tokio::test]
    async fn public_direct_route_set_approves_and_reopens() {
        direct_route_dispatch_control("approve", Some("hylla_settings_direct_route_set")).await;
    }

    #[tokio::test]
    async fn public_direct_route_set_denial_writes_nothing() {
        direct_route_dispatch_control("deny", Some("hylla_settings_direct_route_set")).await;
    }

    #[tokio::test]
    async fn public_direct_route_set_stale_keeps_newer_row() {
        direct_route_dispatch_control("stale", Some("hylla_settings_direct_route_set")).await;
    }

    #[tokio::test]
    async fn public_direct_route_set_blank_model_is_loud() {
        direct_route_dispatch_control("invalid", Some("hylla_settings_direct_route_set")).await;
    }

    #[tokio::test]
    async fn public_direct_route_set_role_bound_is_denied() {
        direct_route_dispatch_control("role-denied", Some("hylla_settings_direct_route_set")).await;
    }

    /// Ranges over the WHOLE registry: a mutating Settings tool is gated or
    /// named as no setting with a reason, every gated tool is orch-only and
    /// routed, and a new settings writer is gated the moment it is registered.
    #[test]
    fn every_registered_settings_writer_needs_the_persons_yes() {
        let routed: std::collections::BTreeSet<String> = HyllaServer::combined_tool_router()
            .list_all()
            .into_iter()
            .map(|t| t.name.to_string())
            .collect();
        let mut gated = Vec::new();
        for spec in REGISTRY {
            let writes_settings = spec.category == ToolCategory::Settings && spec.mutating;
            let exempt = NOT_A_SETTING.iter().any(|(n, _)| *n == spec.wire_name)
                || spec.wire_name == REQUEST_TOOL;
            assert_eq!(
                needs_approval(spec.wire_name),
                writes_settings && !exempt,
                "{} is a settings writer that does not wait for approval, or the reverse",
                spec.wire_name
            );
            // A tool that writes a person's setting by name is filed so.
            if spec.mutating
                && (spec.wire_name.starts_with("hylla_settings_")
                    || spec.wire_name.starts_with("hylla_admin_"))
            {
                assert!(
                    needs_approval(spec.wire_name) || spec.wire_name == REQUEST_TOOL,
                    "{} writes settings by its name but is not gated",
                    spec.wire_name
                );
            }
            if needs_approval(spec.wire_name) {
                assert_eq!(spec.authority, AuthorityClass::Sm, "{}", spec.wire_name);
                assert!(
                    routed.contains(spec.wire_name),
                    "{} is not routed",
                    spec.wire_name
                );
                gated.push(spec.wire_name);
            }
        }
        assert!(
            gated.len() >= 20,
            "the gate ranges over the settings family: {gated:?}"
        );
        for (name, why) in NOT_A_SETTING {
            let spec = registry::find(name).unwrap_or_else(|| panic!("{name} is not registered"));
            assert!(spec.mutating && !why.trim().is_empty(), "{name}");
        }
    }

    /// Board search asks first, so its own words and the generated docs say
    /// the index is made at the person's yes, never before it.
    #[test]
    fn board_search_says_its_index_is_made_at_approval() {
        let tool = HyllaServer::combined_tool_router()
            .list_all()
            .into_iter()
            .find(|t| t.name == "hylla_settings_board_search_set")
            .expect("routed");
        let said = tool.description.as_deref().unwrap_or_default();
        assert!(said.contains("made when the person approves"), "{said}");
        assert!(!said.contains("before anything is written"), "{said}");
        let row = crate::view::generate_docs()
            .lines()
            .find(|l| l.starts_with("| `hylla_settings_board_search_set` |"))
            .expect("a docs row")
            .to_owned();
        assert!(row.contains("made when the person approves"), "{row}");
    }

    #[test]
    fn the_question_counts_what_does_not_fit_and_never_drops_it_silently() {
        let line = |i: usize| hylla_settings::ShownChange {
            setting: format!("agent routes · r{i}"),
            field: "argv".to_owned(),
            from: Some("x".repeat(500)),
            to: None,
        };
        let shown: Vec<_> = (0..50).map(line).collect();
        let body = question_body(Some("Because."), &shown, 1_000);
        assert!(body.chars().count() <= 1_000, "{}", body.chars().count());
        assert!(body.starts_with("Because.\n\n50 settings would change."));
        assert!(body.contains("(shortened; open the request for all of it)"));
        assert!(
            body.contains("more. Open the request to see every one."),
            "{body}"
        );
        let small = question_body(None, &shown[..1], 10_000);
        assert!(small.starts_with("1 setting would change."), "{small}");
        assert!(small.contains("Agent routes: r0 · argv: "), "{small}");
        assert!(small.ends_with("→ removed"), "{small}");
    }

    /// The question pushed to the phone and the card's title name each
    /// setting as the Settings window does, never by its stored key.
    #[test]
    fn the_question_and_the_title_name_settings_in_the_persons_words() {
        let line = |setting: &str, field: &str, from: Option<&str>, to: &str| {
            hylla_settings::ShownChange {
                setting: setting.to_owned(),
                field: field.to_owned(),
                from: from.map(str::to_owned),
                to: Some(to.to_owned()),
            }
        };
        let shown = vec![
            line(
                "settings · board.attachment_limits",
                "value.max_bytes",
                Some("20971520"),
                "7340032",
            ),
            line(
                "settings · board.search",
                "value.embeddings",
                Some("false"),
                "true",
            ),
            line(
                "settings · board.search",
                "value.embedding_model",
                None,
                "embed_content",
            ),
            line("settings · board.sessions", "value.shown_days", None, "9"),
        ];
        let body = question_body(None, &shown, 10_000);
        assert!(
            body.contains("\n- Largest attachment (Settings › Board): 20 MB → 7 MB"),
            "{body}"
        );
        assert!(
            body.contains("\n- Search by meaning (Settings › Board): Off → On"),
            "{body}"
        );
        assert!(
            body.contains("\n- Sessions listed for (Settings › Board): not set → 9 days"),
            "{body}"
        );
        for raw in ["board.", "value.", "max_bytes", "shown_days"] {
            assert!(!body.contains(raw), "{raw} in {body}");
        }
        assert_eq!(
            request_title(&shown),
            "Change 3 settings: Largest attachment, Search by meaning and 1 more"
        );
        assert_eq!(
            request_title(&shown[..1]),
            "Change setting: Largest attachment"
        );
        assert_eq!(
            request_title(&shown[1..3]),
            "Change setting: Search by meaning"
        );
        // The question's title is the line a push to the phone shows.
        assert_eq!(
            question_title(&shown[..1]),
            "Approve changing Largest attachment?"
        );
        assert_eq!(
            question_title(&shown),
            "Approve changing Largest attachment, Search by meaning and 1 more?"
        );
        assert_eq!(one_line("Approve changing a long name?", 10), "Approve c…");
        assert_eq!(one_line(" a\nb ", 10), "ab");
    }
}
