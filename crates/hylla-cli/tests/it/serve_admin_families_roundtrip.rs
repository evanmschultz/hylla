//! Integration test: drives the remaining `hylla_admin_*` families over the
//! REAL `hylla serve` stdio stream.
//!
//! The handlers resolve `settings_db()`, which is `pub(crate)` to `hylla-mcp`,
//! so only the full binary round-trip observes that a family reaches real
//! `settings.db` rows on the production `build_server` path. An unbound serve is
//! the orchestrator's own surface, so the Sm orch-only gate passes and the only
//! remaining failure mode is an unwired or stubbed handler.
//!
//! Each response is READ BEFORE the next request is written: the server
//! dispatches concurrently, so pipelined writes let a read race its own write.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Stdio};

use serde_json::{Value, json};

use crate::settings_approval;
use crate::settings_rows;

/// Writes one JSON-RPC line and drains stdout until that exact id answers.
fn request(
    stdin: &mut ChildStdin,
    stdout: &mut BufReader<ChildStdout>,
    id: i64,
    body: Value,
) -> Value {
    writeln!(stdin, "{body}").expect("write request");
    stdin.flush().expect("flush request");
    loop {
        let mut line = String::new();
        let read = stdout.read_line(&mut line).expect("read stdout");
        assert!(read > 0, "stdout closed before id={id} answered");
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if value.get("id") == Some(&json!(id)) {
            return value;
        }
    }
}

/// One live `hylla serve` child plus its initialized stdio pair.
struct Serve {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: i64,
    _config: tempfile::TempDir,
}

impl Serve {
    fn start(label: &str) -> Self {
        let config_dir = tempfile::tempdir().expect("tempdir");
        let data_dir = config_dir.path().join("state");
        // Serve RESOLVES the declaration; only an ingest would dial it.
        settings_rows::declare_serve(
            &data_dir,
            ":memory:",
            settings_rows::UNREACHABLE_EMBED_BASE_URL,
        );

        let mut child = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"))
            .env("HYLLA_DATA_DIR", &data_dir)
            .arg("serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn hylla serve");

        let mut stdin = child.stdin.take().expect("child stdin");
        let mut stdout = BufReader::new(child.stdout.take().expect("child stdout"));

        let init = request(
            &mut stdin,
            &mut stdout,
            1,
            json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {},
                    "clientInfo": {"name": label, "version": "0.1.0"},
                },
            }),
        );
        assert!(init.get("error").is_none(), "initialize failed: {init}");
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
        )
        .expect("write initialized");
        stdin.flush().expect("flush initialized");

        Self {
            child,
            stdin,
            stdout,
            next_id: 2,
            _config: config_dir,
        }
    }

    /// The data root this serve and the CLI share.
    fn data_dir(&self) -> PathBuf {
        self._config.path().join("state")
    }

    fn call(&mut self, name: &str, args: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        request(
            &mut self.stdin,
            &mut self.stdout,
            id,
            json!({
                "jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": {"name": name, "arguments": args},
            }),
        )
    }

    /// Calls and asserts success, returning `result.structuredContent`. A
    /// settings write waits for the person; it is approved as the app does,
    /// and what the call answered is what it then did.
    fn ok(&mut self, name: &str, args: Value) -> Value {
        let response = self.call(name, args);
        assert!(response.get("error").is_none(), "{name} failed: {response}");
        if hylla_mcp::tools::settings_request::needs_approval(name)
            && response.pointer("/result/isError") == Some(&json!(true))
        {
            return settings_approval::approve(&self.data_dir(), &response);
        }
        response
            .pointer("/result/structuredContent")
            .unwrap_or_else(|| panic!("{name} carried no structuredContent: {response}"))
            .clone()
    }

    /// Calls and asserts a typed JSON-RPC error carrying `tag`.
    fn refused(&mut self, name: &str, args: Value, tag: &str) -> Value {
        let response = self.call(name, args);
        assert!(
            response.get("result").is_none(),
            "{name}: typed refusal also carried a result: {response}"
        );
        assert_eq!(
            response
                .pointer("/error/data/hylla_error")
                .and_then(Value::as_str),
            Some(tag),
            "{name}: refusal tag is not {tag}: {response}"
        );
        response.pointer("/error").cloned().expect("error object")
    }

    /// The board's fresh-or-kept switch as the get tool reads it: `fresh`,
    /// `kept`, or `None` when no switch is declared.
    fn switch(&mut self) -> Option<String> {
        let got = self.ok(FRESH_OR_KEPT_GET, json!({}));
        match got.pointer("/switch/agents").and_then(Value::as_str) {
            Some(agents) => {
                assert_eq!(got.get("found"), Some(&json!(true)), "{got}");
                Some(agents.to_owned())
            }
            None => {
                assert_eq!(got.get("found"), Some(&json!(false)), "{got}");
                None
            }
        }
    }
}

const FRESH_OR_KEPT_SET: &str = "hylla_settings_board_fresh_or_kept_set";
const FRESH_OR_KEPT_GET: &str = "hylla_settings_board_fresh_or_kept_get";

impl Drop for Serve {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn serve_admin_group_round_trip() {
    let mut serve = Serve::start("admin-group-roundtrip");
    let name = json!({"name": "probe-group-7f3a"});

    serve.ok(
        "hylla_admin_group_create",
        json!({"name": "probe-group-7f3a", "description": "Probe prompts."}),
    );

    let got = serve.ok("hylla_admin_group_get", name.clone());
    assert_eq!(
        got.get("name").and_then(Value::as_str),
        Some("probe-group-7f3a"),
        "get must echo the declared group: {got}"
    );

    let listed = serve.ok("hylla_admin_group_list", json!({}));
    assert!(
        listed
            .get("groups")
            .and_then(Value::as_array)
            .is_some_and(|rows| rows.contains(&json!("probe-group-7f3a"))),
        "drained list must carry the created group: {listed}"
    );
    assert_eq!(
        listed.get("truncated"),
        Some(&json!(false)),
        "a limit-less list can never be truncated: {listed}"
    );

    // Names are unique, checked at creation: a second create is
    // refused and does not rewrite the description; the update tool does.
    let err = serve.refused(
        "hylla_admin_group_create",
        json!({"name": "probe-group-7f3a", "description": "Someone else's text."}),
        "group-already-exists",
    );
    assert_eq!(
        err.pointer("/data/name").and_then(Value::as_str),
        Some("probe-group-7f3a"),
        "the refusal must name the taken name: {err}"
    );
    serve.ok(
        "hylla_admin_group_update",
        json!({"name": "probe-group-7f3a", "description": "Probe prompts, renamed."}),
    );
    serve.refused(
        "hylla_admin_group_update",
        json!({"name": "probe-group-absent", "description": "Nothing here."}),
        "group-not-found",
    );
    serve.refused(
        "hylla_admin_group_get",
        json!({"name": "probe-group-absent"}),
        "group-not-found",
    );

    let deleted = serve.ok("hylla_admin_group_delete", name.clone());
    assert_eq!(
        deleted.get("deleted"),
        Some(&json!(true)),
        "delete must report the row it removed: {deleted}"
    );

    // After delete the group is GONE and the refusal is typed — never an empty
    // success a caller would read as "the group exists and is blank".
    let err = serve.refused("hylla_admin_group_get", name, "group-not-found");
    assert_eq!(
        err.pointer("/data/name").and_then(Value::as_str),
        Some("probe-group-7f3a"),
        "the refusal must name the key the lookup used: {err}"
    );
}

/// Both delete refusals keep their OWN code over the wire: templates keying on
/// a group is `group-in-use`, a saved profile naming it is
/// `group-named-by-profiles`. The profile case uses the shipped `default`
/// profile, which `hylla serve` seeds before it binds and which names the
/// shipped `default` component.
#[test]
fn serve_admin_group_delete_refuses_a_referenced_group() {
    let mut serve = Serve::start("admin-group-inuse");
    let group = "probe-group-inuse";
    serve.ok(
        "hylla_admin_group_create",
        json!({"name": group, "description": "Probe prompts."}),
    );
    serve.ok(
        "hylla_admin_prompt_upsert",
        json!({
            "prompt_group": group, "node_type": "code.fn",
            "action": "summarize", "template": "body",
        }),
    );

    let err = serve.refused(
        "hylla_admin_group_delete",
        json!({"name": group}),
        "group-in-use",
    );
    assert!(
        err.pointer("/data/templates")
            .and_then(Value::as_array)
            .is_some_and(|rows| !rows.is_empty()),
        "the refusal must name the referencing templates: {err}"
    );

    let err = serve.refused(
        "hylla_admin_group_delete",
        json!({"name": "default"}),
        "group-named-by-profiles",
    );
    assert_eq!(
        err.pointer("/data/profiles"),
        Some(&json!(["default"])),
        "the refusal must name the profiles that name the component: {err}"
    );
    serve.ok("hylla_admin_group_get", json!({"name": "default"}));
}

/// A component is never born without a description: a missing field and a
/// blank one are both refused, and neither creates the group.
#[test]
fn serve_admin_group_create_requires_a_description() {
    let mut serve = Serve::start("admin-group-description");
    let group = "probe-group-undescribed";

    let missing = serve.call("hylla_admin_group_create", json!({"name": group}));
    // rmcp reports a parameter the schema requires as a tool error result.
    assert_eq!(
        missing.pointer("/result/isError"),
        Some(&json!(true)),
        "a create with no description must be refused: {missing}"
    );
    assert!(
        missing
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .is_some_and(|m| m.contains("description")),
        "the refusal must name the missing description: {missing}"
    );
    for blank in ["", "   ", "\u{200B}"] {
        let err = serve.refused(
            "hylla_admin_group_create",
            json!({"name": group, "description": blank}),
            "invalid-description",
        );
        assert!(
            err.pointer("/message")
                .and_then(Value::as_str)
                .is_some_and(|m| m.contains("description")),
            "the refusal must say a description is needed: {err}"
        );
    }
    serve.refused(
        "hylla_admin_group_get",
        json!({"name": group}),
        "group-not-found",
    );
}

/// No keyed prompt call picks a component for the caller: without
/// `prompt_group` an upsert is refused naming the field and writes nothing,
/// and a body for a component that does not exist is refused naming it.
#[test]
fn serve_admin_prompt_upsert_names_its_component() {
    let mut serve = Serve::start("admin-prompt-group-required");
    let before = serve.ok("hylla_admin_prompt_list", json!({}));

    let missing = serve.call(
        "hylla_admin_prompt_upsert",
        json!({"node_type": "code.fn", "action": "summarize", "template": "body"}),
    );
    assert_eq!(
        missing.pointer("/result/isError"),
        Some(&json!(true)),
        "an upsert naming no component must be refused: {missing}"
    );
    assert!(
        missing
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .is_some_and(|m| m.contains("prompt_group")),
        "the refusal must name the missing field: {missing}"
    );

    let err = serve.refused(
        "hylla_admin_prompt_upsert",
        json!({
            "prompt_group": "probe-no-such-component", "node_type": "code.fn",
            "action": "summarize", "template": "body",
        }),
        "group-not-found",
    );
    assert_eq!(
        err.pointer("/data/name").and_then(Value::as_str),
        Some("probe-no-such-component"),
        "the refusal must name the component: {err}"
    );

    assert_eq!(
        serve.ok("hylla_admin_prompt_list", json!({})),
        before,
        "a refused upsert wrote a row"
    );
}

/// Truncation is REPORTED, never silent.
///
/// Counts are relative to whatever the serve already holds: `hylla serve` seeds
/// the shipped prompts before it binds, so an absolute count here would assert
/// the size of the shipped set rather than the truncation rule.
#[test]
fn serve_admin_prompt_list_reports_its_truncation() {
    let mut serve = Serve::start("admin-prompt-list");
    let group = "probe-prompt-list";
    let rows = |listed: &Value| {
        listed
            .get("templates")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or_else(|| panic!("list carried no templates array: {listed}"))
    };

    let before = rows(&serve.ok("hylla_admin_prompt_list", json!({})));
    serve.ok(
        "hylla_admin_group_create",
        json!({"name": group, "description": "Probe prompts."}),
    );
    for action in ["summarize", "extract"] {
        serve.ok(
            "hylla_admin_prompt_upsert",
            json!({
                "prompt_group": group, "node_type": "code.fn", "action": action,
                "template": format!("body for {action}"),
            }),
        );
    }

    let drained = serve.ok("hylla_admin_prompt_list", json!({}));
    assert_eq!(
        rows(&drained),
        before + 2,
        "a drained list must grow by exactly the two declared templates: {drained}"
    );
    assert_eq!(
        drained.get("truncated"),
        Some(&json!(false)),
        "a limit-less list can never be truncated: {drained}"
    );

    // The group filter is what makes the cut below independent of the shipped
    // set: exactly two rows are in scope, so `limit: 1` must cut one.
    let scoped = serve.ok("hylla_admin_prompt_list", json!({"prompt_group": group}));
    assert_eq!(rows(&scoped), 2, "the group filter must narrow: {scoped}");

    let capped = serve.ok(
        "hylla_admin_prompt_list",
        json!({"prompt_group": group, "limit": 1}),
    );
    assert_eq!(
        rows(&capped),
        1,
        "an explicit limit must cut the list: {capped}"
    );
    assert_eq!(
        capped.get("truncated"),
        Some(&json!(true)),
        "a cut list must REPORT the cut: {capped}"
    );
}

/// A complete declaration the storage leaf accepts, minus the `env` map it
/// refuses by design.
fn harness_profile(name: &str) -> Value {
    json!({
        "name": name,
        "argv": ["claude", "-p"],
        "env_names": ["PATH"],
        "config_dir": "/tmp/probe-config",
        "output_mode": "json",
        "timeout_ms": 60_000,
        "api_auth_mode": "subscription",
    })
}

#[test]
fn serve_admin_harness_round_trip() {
    let mut serve = Serve::start("admin-harness-roundtrip");
    let name = "probe-harness-7f3a";

    let upserted = serve.ok(
        "hylla_admin_harness_upsert",
        json!({"profile": harness_profile(name)}),
    );
    assert_eq!(
        upserted.get("name").and_then(Value::as_str),
        Some(name),
        "upsert must echo the key it landed on: {upserted}"
    );

    let listed = serve.ok("hylla_admin_harness_list", json!({}));
    let row = listed
        .get("profiles")
        .and_then(Value::as_array)
        .and_then(|rows| {
            rows.iter()
                .find(|row| row.get("name").and_then(Value::as_str) == Some(name))
        })
        .unwrap_or_else(|| panic!("list must carry the upserted profile: {listed}"));
    assert_eq!(
        row.get("argv"),
        Some(&json!(["claude", "-p"])),
        "argv must round-trip as declared, never joined or split: {row}"
    );
    assert_eq!(
        row.get("output_mode").and_then(Value::as_str),
        Some("json"),
        "the declared output mode must round-trip: {row}"
    );
    assert_eq!(
        row.get("env_names"),
        Some(&json!(["PATH"])),
        "the declared pass-through names must round-trip: {row}"
    );

    let deleted = serve.ok("hylla_admin_harness_delete", json!({"name": name}));
    assert_eq!(
        deleted.get("deleted"),
        Some(&json!(true)),
        "delete must report the row it removed: {deleted}"
    );

    // A second delete finds nothing and says so, rather than reporting a
    // removal that never happened.
    let again = serve.ok("hylla_admin_harness_delete", json!({"name": name}));
    assert_eq!(
        again.get("deleted"),
        Some(&json!(false)),
        "a delete of an absent profile must report false: {again}"
    );
}

#[test]
fn serve_admin_harness_upsert_refuses_a_declared_env_value() {
    let mut serve = Serve::start("admin-harness-env");
    let mut profile = harness_profile("probe-harness-env");
    profile["env"] = json!({"ANTHROPIC_API_KEY": "sk-live-do-not-store"});

    let err = serve.refused(
        "hylla_admin_harness_upsert",
        json!({"profile": profile}),
        "harness-env-values-not-persistable",
    );
    let rendered = err.to_string();
    assert!(
        rendered.contains("ANTHROPIC_API_KEY"),
        "the refusal must name the offending variable: {err}"
    );
    assert!(
        !rendered.contains("sk-live-do-not-store"),
        "the refusal must never echo the value it refused: {err}"
    );
}

/// A non-NAME `env_names` element is the caller's to fix, so it is a typed
/// invalid-declaration refusal that locates the element and never echoes it:
/// the element may be a pasted secret.
#[test]
fn serve_admin_harness_upsert_refuses_a_non_name_env_name() {
    let placeholder = "QZSYNTHETICPLACEHOLDERVALUE9X4TVB8";
    let mut serve = Serve::start("admin-harness-env-name");
    let mut profile = harness_profile("probe-harness-env-name");
    profile["env_names"] = json!(["PATH", placeholder]);

    let err = serve.refused(
        "hylla_admin_harness_upsert",
        json!({"profile": profile}),
        "invalid-declaration",
    );
    let rendered = err.to_string();
    assert!(rendered.contains("env_names"), "no column: {err}");
    assert!(rendered.contains("element 1"), "no position: {err}");
    assert!(!rendered.contains(placeholder), "echoed the element: {err}");

    let listed = serve.ok("hylla_admin_harness_list", json!({}));
    assert!(
        harness_row(&listed, "probe-harness-env-name").is_none(),
        "a refused declaration wrote a row: {listed}"
    );
}

/// The listed row named `name`, if any.
fn harness_row<'a>(listed: &'a Value, name: &str) -> Option<&'a Value> {
    listed
        .get("profiles")
        .and_then(Value::as_array)
        .and_then(|rows| {
            rows.iter()
                .find(|row| row.get("name").and_then(Value::as_str) == Some(name))
        })
}

/// An upsert omitting `env_names` is refused rather than read as "none": the
/// write replaces the row, so a default would silently strip the stored
/// pass-through.
#[test]
fn serve_admin_harness_upsert_refuses_an_omitted_env_names() {
    let name = "probe-harness-omit";
    let mut serve = Serve::start("admin-harness-omit");
    serve.ok(
        "hylla_admin_harness_upsert",
        json!({"profile": harness_profile(name)}),
    );
    let mut profile = harness_profile(name);
    profile
        .as_object_mut()
        .expect("object")
        .remove("env_names")
        .expect("declared");

    // rmcp reports a parameter that fails to deserialize as an `isError` tool
    // result, not a JSON-RPC error, so either shape counts as refused.
    let response = serve.call("hylla_admin_harness_upsert", json!({"profile": profile}));
    let refused = response.get("error").is_some()
        || response.pointer("/result/isError") == Some(&json!(true));
    assert!(refused, "an omitted env_names was accepted: {response}");
    assert!(
        response.to_string().contains("missing field `env_names`"),
        "refusal does not name it: {response}"
    );

    let listed = serve.ok("hylla_admin_harness_list", json!({}));
    assert_eq!(
        harness_row(&listed, name).and_then(|row| row.get("env_names")),
        Some(&json!(["PATH"])),
        "the stored pass-through changed: {listed}"
    );
}

#[test]
fn serve_admin_harness_upsert_refuses_an_undeclared_output_mode() {
    let mut serve = Serve::start("admin-harness-mode");
    let mut profile = harness_profile("probe-harness-mode");
    profile["output_mode"] = json!("yaml");

    let err = serve.refused(
        "hylla_admin_harness_upsert",
        json!({"profile": profile}),
        "invalid-harness-mode",
    );
    assert_eq!(
        err.pointer("/data/field").and_then(Value::as_str),
        Some("output_mode"),
        "the refusal must name the field it refused: {err}"
    );
}

/// `agent_routes.profile_name` is a LIVE foreign key and `hylla serve` seeds no
/// harness profiles, so the route's referent is minted through the harness tool
/// first — which also composes the two families over one stdio session.
#[test]
fn serve_admin_routes_round_trip() {
    let mut serve = Serve::start("admin-routes-roundtrip");
    serve.ok(
        "hylla_admin_harness_upsert",
        json!({"profile": harness_profile("probe-harness")}),
    );
    let route = json!({
        "agent_type": "probe-agent-7f3a",
        "kind": "claude",
        "profile_name": "probe-harness",
        "model": "claude-opus-5",
        "base_policy_ref": "researcher",
        "upstream_command": "claude",
        "upstream_args": ["-p"],
        "upstream_env_names": ["ANTHROPIC_BASE_URL"],
        "deny_set_ref": null,
            "effort": null,
    });

    let set = serve.ok("hylla_admin_routes_set", json!({"route": route}));
    assert_eq!(
        set.get("agent_type").and_then(Value::as_str),
        Some("probe-agent-7f3a"),
        "set must echo the key it landed on: {set}"
    );

    let listed = serve.ok("hylla_admin_routes_list", json!({}));
    let row = listed
        .get("routes")
        .and_then(Value::as_array)
        .and_then(|rows| {
            rows.iter().find(|row| {
                row.get("agent_type").and_then(Value::as_str) == Some("probe-agent-7f3a")
            })
        })
        .unwrap_or_else(|| panic!("list must carry the declared route: {listed}"));
    assert_eq!(
        row.get("upstream_env_names"),
        Some(&json!(["ANTHROPIC_BASE_URL"])),
        "env NAMES must round-trip: {row}"
    );
    assert_eq!(
        listed.get("truncated"),
        Some(&json!(false)),
        "a limit-less list can never be truncated: {listed}"
    );
    assert_eq!(
        row.get("deny_set_ref"),
        Some(&Value::Null),
        "an undeclared deny set reads ABSENT, never the empty-named asset: {row}"
    );
}

/// A complete agent type the storage leaf accepts.
fn agent_type(name: &str, lagom_limit: &str) -> Value {
    json!({
        "name": name,
        "constitutions": ["shared"],
        "lagom_limit": lagom_limit,
        "profile": "",
        "prompt_parts": ["role"],
        "skills": ["build"],
        "naming_rule": "builder-{n}",
        "start_folder_rule": "copy the ignored files from main",
        "working_folder_rule": "lanes/wt-{name}",
    })
}

/// The agent types serve seeds at start, by name, sorted.
const SHIPPED_AGENT_TYPES: [&str; 5] = ["builder", "orch", "planner", "researcher", "verifier"];

/// The names a list of agent types answers, sorted.
fn listed_names(listed: &Value) -> Vec<&str> {
    let mut names: Vec<&str> = listed
        .get("agent_types")
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("a list answers its agent types: {listed}"))
        .iter()
        .filter_map(|row| row.get("name").and_then(Value::as_str))
        .collect();
    names.sort_unstable();
    names
}

/// The four agent-type tools round-trip one type through the real serve:
/// create makes the id, get and list find it, delete removes it. The type
/// sends `offer`, the value that is not the default, so a dropped field shows.
#[test]
fn serve_admin_agent_type_round_trip() {
    let mut serve = Serve::start("admin-agent-type-roundtrip");
    let name = "probe-agent-type-7f3a";

    let mut declared = agent_type(name, "builder");
    declared["when_cut_off"] = json!("offer");
    let upserted = serve.ok(
        "hylla_admin_agent_type_upsert",
        json!({"agent_type": declared}),
    );
    let id = upserted
        .pointer("/agent_type/id")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("upsert must answer the id it made: {upserted}"))
        .to_owned();

    let got = serve.ok("hylla_admin_agent_type_get", json!({"id": id}));
    assert_eq!(
        got.pointer("/agent_type/name").and_then(Value::as_str),
        Some(name),
        "get by id must find the type: {got}"
    );
    assert_eq!(
        got.pointer("/agent_type/when_cut_off")
            .and_then(Value::as_str),
        Some("offer"),
        "when_cut_off must round-trip: {got}"
    );
    let by_name = serve.ok("hylla_admin_agent_type_get", json!({"name": name}));
    assert_eq!(
        by_name.pointer("/agent_type/id").and_then(Value::as_str),
        Some(id.as_str()),
        "get by name must find the same type: {by_name}"
    );

    let listed = serve.ok("hylla_admin_agent_type_list", json!({}));
    let row = listed
        .get("agent_types")
        .and_then(Value::as_array)
        .and_then(|rows| {
            rows.iter()
                .find(|row| row.get("id").and_then(Value::as_str) == Some(id.as_str()))
        })
        .unwrap_or_else(|| panic!("list must carry the type: {listed}"));
    assert_eq!(
        row.get("lagom_limit").and_then(Value::as_str),
        Some("builder"),
        "the lagom limit must round-trip: {row}"
    );

    let deleted = serve.ok("hylla_admin_agent_type_delete", json!({"id": id}));
    assert_eq!(
        deleted.get("deleted"),
        Some(&json!(true)),
        "delete must report the row it removed: {deleted}"
    );
    let gone = serve.ok("hylla_admin_agent_type_get", json!({"id": id}));
    assert_eq!(
        gone.get("agent_type"),
        Some(&Value::Null),
        "a deleted type must not be found: {gone}"
    );
}

/// An agent type naming an undeclared lagom ceiling is refused with its own
/// tag, naming the ceiling, and writes nothing.
#[test]
fn serve_admin_agent_type_upsert_refuses_an_unknown_lagom_limit() {
    let mut serve = Serve::start("admin-agent-type-lagom");
    let err = serve.refused(
        "hylla_admin_agent_type_upsert",
        json!({"agent_type": agent_type("probe-agent-type-lagom", "no-such-ceiling")}),
        "unknown-lagom-limit",
    );
    assert_eq!(
        err.pointer("/data/name").and_then(Value::as_str),
        Some("no-such-ceiling"),
        "the refusal must name the ceiling: {err}"
    );
    let listed = serve.ok("hylla_admin_agent_type_list", json!({}));
    assert_eq!(
        listed_names(&listed),
        SHIPPED_AGENT_TYPES,
        "only the shipped types, and no refused one: {listed}"
    );
}

/// An agent type whose naming rule has an unknown slot is refused with its
/// own tag, naming the field, and writes nothing.
#[test]
fn serve_admin_agent_type_upsert_refuses_a_naming_rule_that_does_not_parse() {
    let mut serve = Serve::start("admin-agent-type-naming-rule");
    let name = "probe-agent-type-naming";
    let mut declared = agent_type(name, "builder");
    declared["naming_rule"] = json!("{type}-{count}");
    let err = serve.refused(
        "hylla_admin_agent_type_upsert",
        json!({"agent_type": declared}),
        "invalid-agent-type-naming-rule",
    );
    assert_eq!(
        err.pointer("/data/field").and_then(Value::as_str),
        Some("naming_rule"),
        "the refusal must name the field: {err}"
    );
    let listed = serve.ok("hylla_admin_agent_type_list", json!({}));
    assert_eq!(
        listed_names(&listed),
        SHIPPED_AGENT_TYPES,
        "only the shipped types, and no refused one: {listed}"
    );
    let got = serve.ok("hylla_admin_agent_type_get", json!({"name": name}));
    assert_eq!(
        got.get("agent_type"),
        Some(&Value::Null),
        "a refused type must not be found: {got}"
    );
}

/// A new board reads fresh; a set to kept, once the person approves it, is
/// read back and survives a CLI open that reseeds the store; a spelling that
/// is neither is refused naming the field, never asked, and the switch stays;
/// the CLI's reset gives fresh again.
#[test]
fn serve_fresh_or_kept_the_board_switch_is_fresh_then_kept_then_reset_to_fresh() {
    let mut serve = Serve::start("fresh-or-kept-switch");
    assert_eq!(
        serve.switch().as_deref(),
        Some("fresh"),
        "a new board ships fresh"
    );

    let set = serve.ok(FRESH_OR_KEPT_SET, json!({"agents": "kept"}));
    assert_eq!(
        set.pointer("/switch/agents").and_then(Value::as_str),
        Some("kept"),
        "the set must answer what it stored: {set}"
    );
    assert_eq!(serve.switch().as_deref(), Some("kept"));

    // Any CLI write opens the store through the path that seeds every shipped
    // row; resetting another row is a harmless way to take that path.
    let reseed = settings_rows::hylla(&serve.data_dir())
        .args(["settings", "reset", "board.sessions"])
        .output()
        .expect("run hylla settings reset board.sessions");
    assert!(
        reseed.status.success(),
        "reseeding open refused: {}",
        String::from_utf8_lossy(&reseed.stderr)
    );
    assert_eq!(
        serve.switch().as_deref(),
        Some("kept"),
        "an edit must survive a reseed"
    );

    let err = serve.refused(
        FRESH_OR_KEPT_SET,
        json!({"agents": "warm"}),
        "invalid-board-fresh-or-kept",
    );
    assert_eq!(
        err.pointer("/data/field").and_then(Value::as_str),
        Some("agents"),
        "the refusal must name the field: {err}"
    );
    assert!(
        !err.to_string().contains("warm"),
        "the refusal must not echo the spelling: {err}"
    );
    assert_eq!(
        serve.switch().as_deref(),
        Some("kept"),
        "a refused set must leave the switch as it was"
    );

    let reset = settings_rows::hylla(&serve.data_dir())
        .args(["settings", "reset", "board.fresh_or_kept"])
        .output()
        .expect("run hylla settings reset");
    assert!(
        reset.status.success(),
        "reset refused: {}",
        String::from_utf8_lossy(&reset.stderr)
    );
    assert_eq!(
        serve.switch().as_deref(),
        Some("fresh"),
        "a reset gives the shipped value"
    );
}

/// An agent type created without the field reads follow the board; one
/// created kept reads kept, on the write and on a get.
#[test]
fn serve_fresh_or_kept_an_agent_type_reads_its_own_value_or_follows_the_board() {
    let mut serve = Serve::start("fresh-or-kept-agent-type");

    let plain = serve.ok(
        "hylla_admin_agent_type_upsert",
        json!({"agent_type": agent_type("probe-plain-type-7f3a", "builder")}),
    );
    assert_eq!(
        plain
            .pointer("/agent_type/fresh_or_kept")
            .and_then(Value::as_str),
        Some("follow_board"),
        "a create that leaves the field out follows the board: {plain}"
    );
    let plain_id = plain
        .pointer("/agent_type/id")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("upsert must answer the id it made: {plain}"))
        .to_owned();
    let got = serve.ok("hylla_admin_agent_type_get", json!({"id": plain_id}));
    assert_eq!(
        got.pointer("/agent_type/fresh_or_kept")
            .and_then(Value::as_str),
        Some("follow_board"),
        "{got}"
    );

    let mut declared = agent_type("probe-kept-type-7f3a", "builder");
    declared["fresh_or_kept"] = json!("kept");
    let kept = serve.ok(
        "hylla_admin_agent_type_upsert",
        json!({"agent_type": declared}),
    );
    assert_eq!(
        kept.pointer("/agent_type/fresh_or_kept")
            .and_then(Value::as_str),
        Some("kept"),
        "the write must answer the type's own value: {kept}"
    );
    let kept_id = kept
        .pointer("/agent_type/id")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("upsert must answer the id it made: {kept}"))
        .to_owned();
    let got = serve.ok("hylla_admin_agent_type_get", json!({"id": kept_id}));
    assert_eq!(
        got.pointer("/agent_type/fresh_or_kept")
            .and_then(Value::as_str),
        Some("kept"),
        "a type's own value must round-trip: {got}"
    );
}

/// A declared run the storage leaf accepts.
fn declared_run(name: &str, argv: Value) -> Value {
    json!({
        "name": name,
        "argv": argv,
        "folder_rule": "the asked folder",
    })
}

/// The four declared-run tools round-trip one entry through the real serve:
/// create makes the id, both gets and the list return every field, an update
/// keeps the id and changes argv, delete removes it, and a get then finds none.
#[test]
fn serve_admin_declared_run_round_trip() {
    let mut serve = Serve::start("admin-declared-run-roundtrip");
    let name = "probe-declared-run-7f3a";
    let argv = json!(["cargo", "test", "-p", "x"]);

    let upserted = serve.ok(
        "hylla_admin_declared_run_upsert",
        json!({"declared_run": declared_run(name, argv.clone())}),
    );
    let id = upserted
        .pointer("/declared_run/id")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("upsert must answer the id it made: {upserted}"))
        .to_owned();
    let stored = json!({
        "id": id, "name": name, "argv": argv, "folder_rule": "the asked folder",
    });

    let got = serve.ok("hylla_admin_declared_run_get", json!({"id": id}));
    assert_eq!(
        got.get("declared_run"),
        Some(&stored),
        "get by id must return every field unchanged: {got}"
    );
    let by_name = serve.ok("hylla_admin_declared_run_get", json!({"name": name}));
    assert_eq!(
        by_name.get("declared_run"),
        Some(&stored),
        "get by name must return every field unchanged: {by_name}"
    );

    let listed = serve.ok("hylla_admin_declared_run_list", json!({}));
    assert_eq!(
        listed.get("declared_runs"),
        Some(&json!([stored])),
        "list must carry the entry: {listed}"
    );

    let changed = serve.ok(
        "hylla_admin_declared_run_upsert",
        json!({"id": id, "declared_run": declared_run(name, json!(["cargo", "check"]))}),
    );
    assert_eq!(
        changed.pointer("/declared_run/id").and_then(Value::as_str),
        Some(id.as_str()),
        "an update keeps the id: {changed}"
    );
    let got = serve.ok("hylla_admin_declared_run_get", json!({"id": id}));
    assert_eq!(
        got.pointer("/declared_run/argv"),
        Some(&json!(["cargo", "check"])),
        "get must show the new argv: {got}"
    );

    let deleted = serve.ok("hylla_admin_declared_run_delete", json!({"id": id}));
    assert_eq!(
        deleted.get("deleted"),
        Some(&json!(true)),
        "delete must report the row it removed: {deleted}"
    );
    let gone = serve.ok("hylla_admin_declared_run_get", json!({"id": id}));
    assert_eq!(
        gone.get("declared_run"),
        Some(&Value::Null),
        "a deleted entry must not be found: {gone}"
    );
}

/// An empty argv and a blank program are each refused with their own tag and
/// reason, and write nothing.
#[test]
fn serve_admin_declared_run_upsert_refuses_a_blank_program() {
    let mut serve = Serve::start("admin-declared-run-argv");
    for (argv, reason) in [(json!([]), "empty"), (json!([""]), "blank program")] {
        let err = serve.refused(
            "hylla_admin_declared_run_upsert",
            json!({"declared_run": declared_run("probe-declared-run-argv", argv)}),
            "invalid-declared-run-argv",
        );
        assert_eq!(
            err.pointer("/data/reason").and_then(Value::as_str),
            Some(reason),
            "the refusal must say what is wrong: {err}"
        );
    }
    let listed = serve.ok("hylla_admin_declared_run_list", json!({}));
    assert_eq!(
        listed.get("declared_runs"),
        Some(&json!([])),
        "a refused entry wrote a row: {listed}"
    );
}

/// A route naming an undeclared harness profile is refused NAMING THAT PROFILE.
/// `agent_routes.profile_name` is a live foreign key, so without the typed arm
/// the driver's constraint failure reaches the caller as an untyped server
/// fault for what is plainly caller input.
#[test]
fn serve_admin_routes_set_names_an_undeclared_profile() {
    let mut serve = Serve::start("admin-routes-dangling");
    let err = serve.refused(
        "hylla_admin_routes_set",
        json!({"route": {
            "agent_type": "probe-agent-dangling",
            "kind": "claude",
            "profile_name": "no-such-profile",
            "model": "claude-opus-5",
            "base_policy_ref": "researcher",
            "upstream_command": "claude",
            "upstream_args": [],
            "upstream_env_names": [],
            "deny_set_ref": null,
            "effort": null,
        }}),
        "unknown-harness-profile",
    );
    assert_eq!(
        err.pointer("/data/profile_name").and_then(Value::as_str),
        Some("no-such-profile"),
        "the refusal must name the referent that missed: {err}"
    );

    // Positive control: the SAME route lands once its referent exists, so the
    // refusal is the missing profile and not a blanket rejection.
    serve.ok(
        "hylla_admin_harness_upsert",
        json!({"profile": harness_profile("no-such-profile")}),
    );
    serve.ok(
        "hylla_admin_routes_set",
        json!({"route": {
            "agent_type": "probe-agent-dangling",
            "kind": "claude",
            "profile_name": "no-such-profile",
            "model": "claude-opus-5",
            "base_policy_ref": "researcher",
            "upstream_command": "claude",
            "upstream_args": [],
            "upstream_env_names": [],
            "deny_set_ref": null,
            "effort": null,
        }}),
    );
}

/// A route set omitting any declared column is refused rather than read as
/// "none": the write replaces the row, so a default would silently strip what
/// is stored.
#[test]
fn serve_admin_routes_set_refuses_an_omitted_declared_column() {
    let mut serve = Serve::start("admin-routes-omit");
    serve.ok(
        "hylla_admin_harness_upsert",
        json!({"profile": harness_profile("probe-harness")}),
    );
    let route = json!({
        "agent_type": "probe-agent-omit",
        "kind": "claude",
        "profile_name": "probe-harness",
        "model": "claude-opus-5",
        "base_policy_ref": "researcher",
        "upstream_command": "claude",
        "upstream_args": ["-p", "b c"],
        "upstream_env_names": ["ANTHROPIC_BASE_URL"],
        "deny_set_ref": "claude-default",
        "effort": "low",
    });
    serve.ok("hylla_admin_routes_set", json!({"route": route}));

    for field in [
        "upstream_args",
        "upstream_env_names",
        "deny_set_ref",
        "effort",
    ] {
        let mut omitted = route.clone();
        omitted
            .as_object_mut()
            .expect("object")
            .remove(field)
            .expect("declared");

        // rmcp reports a parameter that fails to deserialize as an `isError`
        // tool result, not a JSON-RPC error, so either shape counts as refused.
        let response = serve.call("hylla_admin_routes_set", json!({"route": omitted}));
        let refused = response.get("error").is_some()
            || response.pointer("/result/isError") == Some(&json!(true));
        assert!(refused, "an omitted {field} was accepted: {response}");
        assert!(
            response
                .to_string()
                .contains(&format!("missing field `{field}`")),
            "refusal does not name {field}: {response}"
        );

        let listed = serve.ok("hylla_admin_routes_list", json!({}));
        let row = listed
            .get("routes")
            .and_then(Value::as_array)
            .and_then(|rows| {
                rows.iter().find(|row| {
                    row.get("agent_type").and_then(Value::as_str) == Some("probe-agent-omit")
                })
            })
            .unwrap_or_else(|| panic!("the stored route must survive: {listed}"));
        for kept in [
            "upstream_args",
            "upstream_env_names",
            "deny_set_ref",
            "effort",
        ] {
            assert_eq!(
                row.get(kept),
                route.get(kept),
                "omitting {field} changed stored {kept}: {row}"
            );
        }
    }
}

/// `upstream_env_names` holds variable NAMES. A pasted VALUE is refused before
/// serialization, the refusal names the COLUMN and the POSITION, and it never
/// echoes the rejected element — which may BE the secret.
#[test]
fn serve_admin_routes_set_refuses_a_pasted_env_value() {
    let mut serve = Serve::start("admin-routes-env");
    serve.ok(
        "hylla_admin_harness_upsert",
        json!({"profile": harness_profile("probe-harness")}),
    );
    // Synthetic paste, credential-SHAPED and credential-free.
    let pasted = "SK7QP2ZM9X4TVB8CNH3GLW6RYD1EJF5AU0KOI2PS9TXQ4MZV7BND8CGH3RLW6YEJ1F5A";
    let before = serve.ok("hylla_admin_routes_list", json!({}));

    let err = serve.refused(
        "hylla_admin_routes_set",
        json!({"route": {
            "agent_type": "probe-agent-env",
            "kind": "claude",
            "profile_name": "probe-harness",
            "model": "claude-opus-5",
            "base_policy_ref": "researcher",
            "upstream_command": "claude",
            "upstream_args": [],
            "upstream_env_names": ["ANTHROPIC_BASE_URL", pasted],
            "deny_set_ref": null,
            "effort": null,
        }}),
        "invalid-route-env-name",
    );
    assert_eq!(
        err.pointer("/data/position").and_then(Value::as_u64),
        Some(1),
        "the refusal must name the offending position: {err}"
    );
    assert!(
        !err.to_string().contains(pasted),
        "the refusal must never echo the element it rejected: {err}"
    );

    let listed = serve.ok("hylla_admin_routes_list", json!({}));
    assert!(
        !listed.to_string().contains("probe-agent-env"),
        "a refused declaration must leave no row: {listed}"
    );
    assert_eq!(listed, before, "a refused declaration must change no row");
}

#[test]
fn serve_admin_workflow_round_trip() {
    let mut serve = Serve::start("admin-workflow-roundtrip");
    let definition = json!({
        "id": "probe-wf-7f3a",
        "name": "Probe Workflow",
        "schema_version": 1,
        "graph": {"nodes": [], "edges": []},
    });

    let upserted = serve.ok(
        "hylla_admin_workflow_upsert",
        json!({"definition": definition}),
    );
    assert_eq!(
        upserted.get("id").and_then(Value::as_str),
        Some("probe-wf-7f3a"),
        "upsert must echo the id it landed on: {upserted}"
    );

    let got = serve.ok("hylla_admin_workflow_get", json!({"id": "probe-wf-7f3a"}));
    assert_eq!(
        got.get("definition"),
        Some(&definition),
        "get must echo the declared definition byte for byte: {got}"
    );

    let listed = serve.ok("hylla_admin_workflow_list", json!({}));
    assert!(
        listed
            .get("workflows")
            .and_then(Value::as_array)
            .is_some_and(|rows| rows
                .iter()
                .any(|row| row.get("id").and_then(Value::as_str) == Some("probe-wf-7f3a"))),
        "list must carry the upserted workflow: {listed}"
    );
}

#[test]
fn serve_admin_workflow_upsert_refuses_a_definition_with_no_id() {
    let mut serve = Serve::start("admin-workflow-invalid");
    let err = serve.refused(
        "hylla_admin_workflow_upsert",
        json!({"definition": {"name": "Nameless", "schema_version": 1}}),
        "workflow-definition-invalid",
    );
    assert_eq!(
        err.pointer("/data/field").and_then(Value::as_str),
        Some("id"),
        "the refusal must name the missing field: {err}"
    );
}
