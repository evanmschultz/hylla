//! HG3-GATE: the registry-classified settings-admin family is refused by the
//! real MCP dispatcher before rmcp deserializes each tool's parameters.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::num::{NonZeroU32, NonZeroUsize};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use hylla_ingest::embedding::ContentEmbeddingRuntime;
use hylla_llm::{BatchLimits, FallbackPolicy, GuardConfig, OpenAiCompat, TokenCounter};
use hylla_mcp::{AuthorityBinding, AuthorityClass, HyllaServer, ScopeBinding, VersionPin};
use hylla_settings::SettingsDb;
use hylla_storage_sqlite::SqliteStorage;
use serde_json::{Map, Value, json};

mod settings_rows;

const HELPER_MODE_ENV: &str = "HYLLA_HG3_GATE_HELPER_MODE";
const HELPER_ENABLED: &str = "enabled";
const HELPER_DENIED: &str = "denied";
const LIST_WIRE: &str = "hylla_settings_model_list";
const RESPONSE_CEILING: Duration = Duration::from_secs(30);
const POLL_SLICE: Duration = Duration::from_millis(100);

#[derive(Clone, Copy)]
enum StdoutKind {
    JsonOnly,
    Libtest,
}

struct RpcChild {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: Receiver<String>,
    stderr: Arc<Mutex<String>>,
    stdout_reader: Option<JoinHandle<()>>,
    stderr_reader: Option<JoinHandle<()>>,
    stdout_kind: StdoutKind,
    reaped: bool,
}

impl RpcChild {
    fn spawn(command: &mut Command, stdout_kind: StdoutKind) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|error| panic!("spawn MCP child: {error}"));
        let stdin = child.stdin.take().expect("MCP child stdin");
        let child_stdout = child.stdout.take().expect("MCP child stdout");
        let child_stderr = child.stderr.take().expect("MCP child stderr");

        let (stdout_tx, stdout) = mpsc::channel();
        let stdout_reader = std::thread::spawn(move || {
            for line in BufReader::new(child_stdout).lines() {
                match line {
                    Ok(line) if !line.trim().is_empty() => {
                        if stdout_tx.send(line).is_err() {
                            return;
                        }
                    }
                    Ok(_) => {}
                    Err(_) => return,
                }
            }
        });

        let stderr = Arc::new(Mutex::new(String::new()));
        let stderr_sink = Arc::clone(&stderr);
        let stderr_reader = std::thread::spawn(move || {
            for line in BufReader::new(child_stderr).lines() {
                let Ok(line) = line else {
                    return;
                };
                let mut sink = stderr_sink.lock().expect("stderr sink");
                sink.push_str(&line);
                sink.push('\n');
            }
        });

        Self {
            child,
            stdin: Some(stdin),
            stdout,
            stderr,
            stdout_reader: Some(stdout_reader),
            stderr_reader: Some(stderr_reader),
            stdout_kind,
            reaped: false,
        }
    }

    fn send(&mut self, message: &Value) {
        let stdin = self.stdin.as_mut().expect("MCP child stdin remains open");
        serde_json::to_writer(&mut *stdin, message).expect("serialize JSON-RPC request");
        writeln!(stdin).expect("terminate JSON-RPC request");
        stdin.flush().expect("flush JSON-RPC request");
    }

    fn recv_id(&mut self, expected_id: u64) -> Value {
        let started = Instant::now();
        loop {
            let remaining = RESPONSE_CEILING
                .checked_sub(started.elapsed())
                .unwrap_or(Duration::ZERO);
            assert!(
                !remaining.is_zero(),
                "MCP child stayed alive without response id={expected_id}; stderr={}",
                self.stderr_text()
            );
            let line = match self.stdout.recv_timeout(remaining.min(POLL_SLICE)) {
                Ok(line) => line,
                Err(RecvTimeoutError::Disconnected) => panic!(
                    "MCP child closed stdout before response id={expected_id}; status={:?}; stderr={}",
                    self.child.try_wait().expect("poll MCP child"),
                    self.stderr_text()
                ),
                Err(RecvTimeoutError::Timeout) => {
                    if let Some(status) = self.child.try_wait().expect("poll MCP child") {
                        panic!(
                            "MCP child exited {status} before response id={expected_id}; stderr={}",
                            self.stderr_text()
                        );
                    }
                    continue;
                }
            };

            match serde_json::from_str::<Value>(&line) {
                Ok(response) => {
                    assert_eq!(
                        response.get("jsonrpc"),
                        Some(&json!("2.0")),
                        "response id={expected_id} has wrong JSON-RPC version: {response}"
                    );
                    assert_eq!(
                        response.get("id"),
                        Some(&json!(expected_id)),
                        "response correlation failed: wanted id={expected_id}, got {response}"
                    );
                    return response;
                }
                Err(_error) if self.is_known_libtest_line(&line) => continue,
                Err(error) => panic!(
                    "non-JSON output on MCP stdout is not an allowed libtest frame: {line:?}: {error}"
                ),
            }
        }
    }

    fn initialize_and_list(&mut self) -> Vec<Value> {
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "hg3-gate", "version": "0.1.0"}
            }
        }));
        let initialized = self.recv_id(1);
        assert!(
            initialized.get("result").is_some(),
            "initialize failed: {initialized}"
        );
        self.send(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }));
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        }));
        let response = self.recv_id(2);
        response
            .pointer("/result/tools")
            .and_then(Value::as_array)
            .unwrap_or_else(|| panic!("tools/list response has no result.tools array: {response}"))
            .clone()
    }

    fn call(&mut self, id: u64, wire_name: &str, arguments: Value) -> Value {
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {"name": wire_name, "arguments": arguments}
        }));
        self.recv_id(id)
    }

    fn finish(mut self) {
        self.stdin.take();
        let started = Instant::now();
        let status = loop {
            if let Some(status) = self.child.try_wait().expect("poll MCP child") {
                break status;
            }
            assert!(
                started.elapsed() < RESPONSE_CEILING,
                "MCP child did not exit after stdin EOF; stderr={}",
                self.stderr_text()
            );
            std::thread::sleep(POLL_SLICE);
        };
        self.reaped = true;
        self.join_readers();
        for line in self.stdout.try_iter() {
            if serde_json::from_str::<Value>(&line).is_ok() {
                panic!("unexpected trailing JSON-RPC response after stdin EOF: {line}");
            }
            assert!(
                self.is_known_libtest_line(&line),
                "unexpected non-JSON MCP stdout after stdin EOF: {line:?}"
            );
        }
        assert!(
            status.success(),
            "MCP child exited {status}; stderr={}",
            self.stderr_text()
        );
    }

    fn is_known_libtest_line(&self, line: &str) -> bool {
        if !matches!(self.stdout_kind, StdoutKind::Libtest) {
            return false;
        }
        line == "running 1 test"
            || line == "."
            || line == "test every_sm_op_refuses_before_deserialization ... ok"
            || (line.starts_with(
                "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in ",
            ) && line.ends_with('s'))
    }

    fn stderr_text(&self) -> String {
        let stderr = self.stderr.lock().expect("stderr sink");
        if stderr.trim().is_empty() {
            "<empty>".to_owned()
        } else {
            stderr.trim_end().to_owned()
        }
    }

    fn join_readers(&mut self) {
        if let Some(reader) = self.stdout_reader.take() {
            reader.join().expect("stdout reader thread");
        }
        if let Some(reader) = self.stderr_reader.take() {
            reader.join().expect("stderr reader thread");
        }
    }
}

impl Drop for RpcChild {
    fn drop(&mut self) {
        self.stdin.take();
        if !self.reaped {
            if self.child.try_wait().ok().flatten().is_none() {
                let _ = self.child.kill();
            }
            let _ = self.child.wait();
            self.reaped = true;
        }
        self.join_readers();
    }
}

#[derive(Clone)]
struct ToolProbe {
    wire_name: String,
    valid: Value,
    poison: Value,
}

fn resolve_schema<'a>(
    schema: &'a Value,
    root: &'a Value,
    wire_name: &str,
    path: &str,
    depth: usize,
) -> &'a Value {
    assert!(
        depth < 64,
        "{wire_name}: schema reference recursion exceeded 64 steps at {path}"
    );
    let Some(reference) = schema.get("$ref").and_then(Value::as_str) else {
        return schema;
    };
    let pointer = reference.strip_prefix('#').unwrap_or_else(|| {
        panic!("{wire_name}: non-local schema reference {reference:?} at {path}")
    });
    let target = root.pointer(pointer).unwrap_or_else(|| {
        panic!("{wire_name}: unresolved local schema reference {reference:?} at {path}")
    });
    resolve_schema(target, root, wire_name, path, depth + 1)
}

fn synthesize_valid(
    schema: &Value,
    root: &Value,
    wire_name: &str,
    path: &str,
    depth: usize,
) -> Value {
    let schema = resolve_schema(schema, root, wire_name, path, depth);
    if let Some(value) = schema.get("const") {
        return value.clone();
    }
    if let Some(value) = schema
        .get("enum")
        .and_then(Value::as_array)
        .and_then(|values| values.first())
    {
        return value.clone();
    }
    for union_key in ["anyOf", "oneOf"] {
        if let Some(branches) = schema.get(union_key).and_then(Value::as_array) {
            let branch = branches
                .iter()
                .find(|branch| {
                    !declared_types(branch, root, wire_name, path, depth + 1).contains("null")
                })
                .or_else(|| branches.first())
                .unwrap_or_else(|| panic!("{wire_name}: empty {union_key} at {path}"));
            return synthesize_valid(branch, root, wire_name, path, depth + 1);
        }
    }

    let type_name = match schema.get("type") {
        Some(Value::String(type_name)) => Some(type_name.as_str()),
        Some(Value::Array(type_names)) => type_names
            .iter()
            .filter_map(Value::as_str)
            .find(|type_name| *type_name != "null")
            .or(Some("null")),
        Some(other) => panic!("{wire_name}: schema type is not a string/array at {path}: {other}"),
        None if schema.get("properties").is_some() => Some("object"),
        None => None,
    }
    .unwrap_or_else(|| panic!("{wire_name}: schema has no constructible type at {path}: {schema}"));

    match type_name {
        "object" => {
            let properties = schema.get("properties").and_then(Value::as_object);
            let required = schema
                .get("required")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let mut object = Map::new();
            for required_name in required {
                let required_name = required_name.as_str().unwrap_or_else(|| {
                    panic!("{wire_name}: non-string required entry at {path}: {required_name}")
                });
                let property = properties
                    .and_then(|properties| properties.get(required_name))
                    .unwrap_or_else(|| {
                        panic!("{wire_name}: required property {required_name:?} absent at {path}")
                    });
                let property_path = format!("{path}.properties.{required_name}");
                object.insert(
                    required_name.to_owned(),
                    synthesize_valid(property, root, wire_name, &property_path, depth + 1),
                );
            }
            Value::Object(object)
        }
        "array" => {
            let count = schema.get("minItems").and_then(Value::as_u64).unwrap_or(0);
            let items = schema
                .get("items")
                .unwrap_or_else(|| panic!("{wire_name}: array has no items schema at {path}"));
            Value::Array(
                (0..count)
                    .map(|index| {
                        synthesize_valid(
                            items,
                            root,
                            wire_name,
                            &format!("{path}.items[{index}]"),
                            depth + 1,
                        )
                    })
                    .collect(),
            )
        }
        "string" => {
            let min_length = schema.get("minLength").and_then(Value::as_u64).unwrap_or(0);
            let mut value = "summaries".to_owned();
            while value.chars().count() < min_length as usize {
                value.push('x');
            }
            Value::String(value)
        }
        "integer" => {
            let minimum = schema.get("minimum").and_then(Value::as_i64).unwrap_or(1);
            Value::Number(minimum.max(1).into())
        }
        "number" => {
            let minimum = schema.get("minimum").and_then(Value::as_f64).unwrap_or(1.0);
            Value::Number(
                serde_json::Number::from_f64(minimum.max(1.0))
                    .unwrap_or_else(|| panic!("{wire_name}: non-finite minimum at {path}")),
            )
        }
        "boolean" => Value::Bool(true),
        "null" => Value::Null,
        other => panic!("{wire_name}: unsupported schema type {other:?} at {path}"),
    }
}

fn declared_types(
    schema: &Value,
    root: &Value,
    wire_name: &str,
    path: &str,
    depth: usize,
) -> BTreeSet<String> {
    let schema = resolve_schema(schema, root, wire_name, path, depth);
    let mut types = BTreeSet::new();
    match schema.get("type") {
        Some(Value::String(type_name)) => {
            types.insert(type_name.clone());
        }
        Some(Value::Array(type_names)) => {
            for type_name in type_names {
                let type_name = type_name.as_str().unwrap_or_else(|| {
                    panic!("{wire_name}: non-string union type at {path}: {type_name}")
                });
                types.insert(type_name.to_owned());
            }
        }
        Some(other) => panic!("{wire_name}: invalid type declaration at {path}: {other}"),
        None => {}
    }
    for union_key in ["anyOf", "oneOf"] {
        if let Some(branches) = schema.get(union_key).and_then(Value::as_array) {
            for branch in branches {
                types.extend(declared_types(branch, root, wire_name, path, depth + 1));
            }
        }
    }
    if schema.get("nullable") == Some(&Value::Bool(true)) {
        types.insert("null".to_owned());
    }
    if types.is_empty() && schema.get("properties").is_some() {
        types.insert("object".to_owned());
    }
    if types.is_empty()
        && let Some(first) = schema
            .get("enum")
            .and_then(Value::as_array)
            .and_then(|values| values.first())
    {
        types.insert(json_kind(first).to_owned());
    }
    types
}

fn json_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(number) if number.is_i64() || number.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// A key no parameterless op declares. Poisons only a schema that refuses what
/// it did not declare, which is the sole deserialization fault such an op has.
const UNDECLARED_POISON_KEY: &str = "hg3_undeclared_poison";

fn poison_candidates(wire_name: &str, schema: &Value, valid: &Value) -> Vec<(String, Value)> {
    let object_schema = resolve_schema(schema, schema, wire_name, "$", 0);
    let valid_object = valid
        .as_object()
        .unwrap_or_else(|| panic!("{wire_name}: synthesized root is not an object: {valid}"));
    // A parameterless op declares no property to mistype, so carving it out
    // here would exempt it from the ordering claim this test makes about EVERY
    // Sm op. An undeclared key is its one deserialization fault; an op that
    // accepts one calibrates nothing and fails loudly at the call site.
    let Some(properties) = object_schema.get("properties").and_then(Value::as_object) else {
        let mut poison = valid_object.clone();
        poison.insert(UNDECLARED_POISON_KEY.to_owned(), json!("poison"));
        return vec![("$.additionalProperties".to_owned(), Value::Object(poison))];
    };
    let incompatible_values = [
        json!({}),
        json!([]),
        json!(true),
        json!("poison"),
        json!(1),
        Value::Null,
    ];
    let mut candidates = Vec::new();
    for (property_name, property_schema) in properties {
        let property_path = format!("$.properties.{property_name}");
        let types = declared_types(property_schema, schema, wire_name, &property_path, 1);
        if types.is_empty() {
            continue;
        }
        let incompatible = incompatible_values.iter().find(|candidate| {
            let kind = json_kind(candidate);
            !types.contains(kind) && !(kind == "integer" && types.contains("number"))
        });
        if let Some(incompatible) = incompatible {
            let mut poison = valid_object.clone();
            poison.insert(property_name.clone(), incompatible.clone());
            candidates.push((property_path, Value::Object(poison)));
        }
    }
    assert!(
        !candidates.is_empty(),
        "{wire_name}: no declared typed property can supply an incompatible poison: {schema}"
    );
    candidates
}

fn tool_name(tool: &Value) -> &str {
    tool.get("name")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("advertised tool has no string name: {tool}"))
}

/// Refused by the HANDLER on authority a synthesized witness cannot carry: a capability no mint
/// issued. Reaching it proves the parameters deserialized.
const WITNESS_UNADMITTED: &str = "workflow-not-admitted";

/// Refused by the HANDLER after a store lookup: a synthesized key names no declared prompt
/// template. Reaching it proves the parameters deserialized.
const WITNESS_PROMPT_MISSING: &str = "prompt-not-found";

/// Refused by the HANDLER after a store lookup: a synthesized id names no declared workflow.
/// Reaching it proves the parameters deserialized.
const WITNESS_UNDECLARED: &str = "workflow-not-found";

/// Refused by the HANDLER after a store lookup: a synthesized name registers no prompt group.
/// Reaching it proves the parameters deserialized.
const WITNESS_GROUP_MISSING: &str = "group-not-found";

/// Refused by the HANDLER while VALIDATING a declaration whose shape deserialized but whose
/// CONTENT no registry admits — a schema-synthesized string is a valid `String` and is not a
/// declared mode token, group name, variable name, query key or workflow identity — nor a phone link a
/// synthesized `enabled: true` with no address could declare. Reaching any of these proves the
/// parameters deserialized. The board tools' card, column and question refusals come from the
/// same stage: a synthesized string names no declared column and no stored card or question. A
/// synthesized board search setting with embeddings on names no model, or weighs both legs 0.
///
/// ENUMERATED, never "any error": accepting an unnamed tag is how a re-stubbed handler would pass
/// this test. Each tag owes a nonempty `data` field naming WHAT it refused, asserted below.
const WITNESS_DECLARATION_REFUSED: [(&str, &str); 17] = [
    ("not-approved", "approved_by"),
    ("settings-request-refused", "hylla_error"),
    ("invalid-board-search", "field"),
    ("artifact-type-not-found", "name"),
    ("invalid-covers", "name"),
    ("invalid-query-setting", "key"),
    ("prompt-set-not-found", "name"),
    ("card-not-found", "card_id"),
    ("column-undeclared", "column"),
    ("question-not-found", "question_id"),
    ("invalid-harness-mode", "field"),
    ("invalid-phone-link", "refused"),
    ("invalid-prompt-group", "hylla_error"),
    ("invalid-route-env-name", "column"),
    ("no-such-terminal", "id"),
    ("unknown-harness-profile", "profile_name"),
    ("workflow-definition-invalid", "field"),
];

/// The one tag whose naming field is a LIST: a phone-link save reports every refusal at once.
/// Named, so a list anywhere else is still refused.
const WITNESS_NAMES_AS_LIST: &str = "invalid-phone-link";

/// Whether `tag`'s naming field names something: a nonempty string, or — for
/// [`WITNESS_NAMES_AS_LIST`] only — a nonempty list of them.
fn names_something(tag: &str, value: Option<&Value>) -> bool {
    let named = |v: &Value| v.as_str().is_some_and(|s| !s.is_empty());
    value.is_some_and(|v| {
        named(v)
            || (tag == WITNESS_NAMES_AS_LIST
                && v.as_array()
                    .is_some_and(|all| !all.is_empty() && all.iter().all(named)))
    })
}

/// A positive control on the oracle itself, run inside the one test this binary may hold:
/// the helper spawn pins `0 filtered out`, so a second `#[test]` here breaks it.
fn only_the_phone_link_refusal_may_name_what_it_refused_with_a_list() {
    let list = json!(["listen: set an address"]);
    assert_eq!(
        (
            names_something("invalid-phone-link", Some(&list)),
            names_something("invalid-harness-mode", Some(&list)),
            names_something("invalid-phone-link", Some(&json!([]))),
            names_something("invalid-harness-mode", Some(&json!("mode"))),
        ),
        (true, false, false, true)
    );
}

fn assert_unbound_valid_response(wire_name: &str, response: &Value) {
    if response.pointer("/error/data/hylla_error") == Some(&json!(WITNESS_UNDECLARED)) {
        assert!(
            response.get("result").is_none(),
            "{wire_name}: typed refusal also carried a result: {response}"
        );
        assert_eq!(
            response.pointer("/error/code"),
            Some(&json!(-32602)),
            "{wire_name}: undeclared-id refusal changed code: {response}"
        );
        assert!(
            response
                .pointer("/error/data/id")
                .and_then(Value::as_str)
                .is_some_and(|id| !id.is_empty()),
            "{wire_name}: undeclared-id refusal does not name the id: {response}"
        );
        return;
    }
    if response.pointer("/error/data/hylla_error") == Some(&json!(WITNESS_PROMPT_MISSING)) {
        assert!(
            response.get("result").is_none(),
            "{wire_name}: typed refusal also carried a result: {response}"
        );
        assert_eq!(
            response.pointer("/error/code"),
            Some(&json!(-32602)),
            "{wire_name}: undeclared-prompt refusal changed code: {response}"
        );
        // The refusal must name the key the lookup used, or a caller cannot tell
        // which registry missed.
        for field in ["prompt_group", "node_type", "action"] {
            assert!(
                response
                    .pointer(&format!("/error/data/{field}"))
                    .and_then(Value::as_str)
                    .is_some_and(|value| !value.is_empty()),
                "{wire_name}: undeclared-prompt refusal does not name {field}: {response}"
            );
        }
        return;
    }
    if response.pointer("/error/data/hylla_error") == Some(&json!(WITNESS_UNADMITTED)) {
        assert!(
            response.get("result").is_none(),
            "{wire_name}: typed refusal also carried a result: {response}"
        );
        assert_eq!(
            response.pointer("/error/code"),
            Some(&json!(-32602)),
            "{wire_name}: unadmitted witness refusal changed code: {response}"
        );
        assert!(
            response
                .pointer("/error/message")
                .and_then(Value::as_str)
                .is_some_and(|message| message.contains(wire_name)),
            "{wire_name}: unadmitted witness refusal does not name the wire: {response}"
        );
        return;
    }
    if response.pointer("/error/data/hylla_error") == Some(&json!(WITNESS_GROUP_MISSING)) {
        assert!(
            response.get("result").is_none(),
            "{wire_name}: typed refusal also carried a result: {response}"
        );
        assert_eq!(
            response.pointer("/error/code"),
            Some(&json!(-32602)),
            "{wire_name}: unregistered-group refusal changed code: {response}"
        );
        assert!(
            response
                .pointer("/error/data/name")
                .and_then(Value::as_str)
                .is_some_and(|name| !name.is_empty()),
            "{wire_name}: unregistered-group refusal does not name the key the lookup used: {response}"
        );
        return;
    }
    let refused = response
        .pointer("/error/data/hylla_error")
        .and_then(Value::as_str);
    if let Some((tag, names)) = WITNESS_DECLARATION_REFUSED
        .iter()
        .find(|(tag, _)| Some(*tag) == refused)
    {
        assert!(
            response.get("result").is_none(),
            "{wire_name}: typed refusal also carried a result: {response}"
        );
        assert_eq!(
            response.pointer("/error/code"),
            Some(&json!(-32602)),
            "{wire_name}: {tag} refusal changed code: {response}"
        );
        assert!(
            names_something(tag, response.pointer(&format!("/error/data/{names}"))),
            "{wire_name}: {tag} refusal does not name what it refused via {names}: {response}"
        );
        return;
    }
    // Every admin family reaches real storage, so the construction-stage
    // `admin-storage-unsupported` arm that stood here is gone. An error none of
    // the witnesses above name is a refusal nobody declared: fail rather than
    // accept it, since accepting an unmodelled error is exactly how a re-stubbed
    // handler would pass this test.
    assert!(
        response.get("error").is_none(),
        "{wire_name}: unbound valid witness reached an unmodelled JSON-RPC error: {response}"
    );

    let result = response
        .get("result")
        .unwrap_or_else(|| panic!("{wire_name}: valid witness has no result: {response}"));
    // A settings write that would change something asks the person and
    // changes nothing: the waiting answer is its accepted outcome, and no
    // other tool may answer that way.
    let waits = result
        .pointer("/content/0/text")
        .and_then(Value::as_str)
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .is_some_and(|body| body["status"] == json!("waiting_for_approval"));
    if waits {
        assert!(
            hylla_mcp::tools::settings_request::needs_approval(wire_name)
                || wire_name == hylla_mcp::tools::settings_request::REQUEST_TOOL,
            "{wire_name} is no settings write, yet it waits for approval: {response}"
        );
        assert_eq!(
            result.get("isError"),
            Some(&Value::Bool(true)),
            "{response}"
        );
        return;
    }
    // The reverse, over every registered tool: a settings write that answered
    // without waiting went around the person's yes (DL-631 item 2), unless the
    // witness asked for what each setting already is.
    if hylla_mcp::tools::settings_request::needs_approval(wire_name) {
        let unchanged = removed_nothing(result);
        assert!(
            unchanged,
            "{wire_name} is a settings write, yet a valid call answered without waiting for the person: {response}"
        );
    }
    assert_ne!(
        result.get("isError"),
        Some(&Value::Bool(true)),
        "{wire_name}: schema-derived valid witness was rejected by the unbound handler: {response}"
    );
}

/// Whether a settings write's own answer says it changed nothing: a delete of
/// a row the fresh data root does not hold reports `deleted: false`, and has
/// nothing to ask the person. Any other answer is a write that skipped them.
fn removed_nothing(result: &Value) -> bool {
    result.get("isError") != Some(&Value::Bool(true))
        && result.pointer("/structuredContent/deleted") == Some(&Value::Bool(false))
}

fn is_parameter_deserialization_result(response: &Value) -> bool {
    response.get("error").is_none()
        && response.pointer("/result/isError") == Some(&Value::Bool(true))
        && response
            .pointer("/result/content")
            .and_then(Value::as_array)
            .is_some_and(|content| {
                content.iter().any(|item| {
                    item.get("text")
                        .and_then(Value::as_str)
                        .is_some_and(|text| text.starts_with("failed to deserialize parameters:"))
                })
            })
}

fn assert_sm_refusal(wire_name: &str, response: &Value) {
    assert!(
        response.get("result").is_none(),
        "{wire_name}: Sm refusal returned a result instead of a JSON-RPC error: {response}"
    );
    assert_eq!(
        response.pointer("/error/code"),
        Some(&json!(-32602)),
        "{wire_name}: Sm refusal code changed: {response}"
    );
    // A board-state write names the board, not settings, in its refusal.
    let tag = if matches!(
        wire_name,
        "hylla_card_move"
            | "hylla_card_archive"
            | "hylla_card_unarchive"
            | "hylla_card_delete"
            | "hylla_card_pin"
            | "hylla_card_edit"
            | "hylla_card_style"
            | "hylla_board_column_change"
            | "hylla_board_batch"
    ) {
        "board-write-forbidden"
    } else {
        "settings-admin-forbidden"
    };
    assert_eq!(
        response.pointer("/error/data/hylla_error"),
        Some(&json!(tag)),
        "{wire_name}: Sm refusal tag changed: {response}"
    );
    assert!(
        response
            .pointer("/error/message")
            .and_then(Value::as_str)
            .is_some_and(|message| message.contains(wire_name)),
        "{wire_name}: Sm refusal message does not name the wire: {response}"
    );
}

fn assert_scope_refusal(wire_name: &str, response: &Value) {
    assert!(
        response.get("result").is_none(),
        "{wire_name}: denied-scope response unexpectedly has a result: {response}"
    );
    assert_eq!(
        response.pointer("/error/code"),
        Some(&json!(-32600)),
        "{wire_name}: check_tool must win before Sm refusal: {response}"
    );
    assert_eq!(
        response.pointer("/error/data/hylla_error"),
        Some(&json!("tool-not-enabled")),
        "{wire_name}: scope refusal tag changed: {response}"
    );
    assert!(
        response
            .pointer("/error/message")
            .and_then(Value::as_str)
            .is_some_and(|message| message.contains(wire_name)),
        "{wire_name}: scope refusal message does not name the wire: {response}"
    );
}

/// The data root a serve under `root` runs on. The corpus stays under it: a
/// workflow run refuses an overridden one.
fn write_cli_config(root: &tempfile::TempDir) -> std::path::PathBuf {
    let data_dir = root.path().join("state");
    settings_rows::declare_embedding(&data_dir);
    data_dir
}

fn spawn_cli(data_dir: &std::path::Path, bound: bool) -> RpcChild {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hylla"));
    command.env("HYLLA_DATA_DIR", data_dir).arg("serve");
    if bound {
        command.args([
            "--artifact-id",
            "github.com/hylla-io/hg3-gate",
            "--branch",
            "main",
            "--version-pin",
            "@LATEST",
        ]);
    }
    RpcChild::spawn(&mut command, StdoutKind::JsonOnly)
}

fn spawn_helper(mode: &str) -> RpcChild {
    let mut command = Command::new(std::env::current_exe().expect("current integration-test exe"));
    command
        .args([
            "--exact",
            "every_sm_op_refuses_before_deserialization",
            "--nocapture",
            "--quiet",
        ])
        .env(HELPER_MODE_ENV, mode);
    RpcChild::spawn(&mut command, StdoutKind::Libtest)
}

fn run_pipe_helper(mode: &str) {
    assert!(
        matches!(mode, HELPER_ENABLED | HELPER_DENIED),
        "unknown {HELPER_MODE_ENV}={mode:?}"
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("helper Tokio runtime");
    runtime.block_on(async {
        let storage = SqliteStorage::open_in_memory()
            .await
            .expect("helper in-memory storage");
        storage
            .ensure_schema()
            .await
            .expect("helper storage schema");
        let authority = AuthorityBinding::from_optional_parts(
            Some("github.com/hylla-io/hg3-gate".to_owned()),
            Some("main".to_owned()),
            Some(VersionPin::Latest),
            None,
            None,
        )
        .expect("valid helper authority tuple");
        let mut scope = ScopeBinding::unrestricted().with_authority(authority);
        if mode == HELPER_DENIED {
            scope.tools_deny.insert(LIST_WIRE.to_owned());
        }

        let model = "test/hg3-embedding";
        let embedder = OpenAiCompat::bounded(
            "http://127.0.0.1:1/v1",
            model,
            None,
            Duration::from_secs(1),
            Duration::from_secs(1),
            hylla_llm::DeclaredWidth {
                width: NonZeroU32::new(8).expect("nonzero embedding dimension"),
                request: false,
            },
        )
        .expect("bounded helper embedder");
        let embedding = ContentEmbeddingRuntime::new(
            embedder,
            GuardConfig {
                max_input_tokens: 32,
                margin: 0,
                batch: BatchLimits {
                    max_batch_tokens: NonZeroUsize::new(32).expect("nonzero token budget"),
                    max_batch_items: Some(NonZeroUsize::new(1).expect("nonzero item budget")),
                    max_batch_bytes: None,
                },
            },
            TokenCounter::resolve(hylla_llm::CL100K_BASE).expect("helper tokenizer"),
            model,
            NonZeroU32::new(8).expect("nonzero embedding dimension"),
            FallbackPolicy::Reject,
        )
        .expect("helper content embedding runtime");
        let wal = tempfile::tempdir().expect("helper WAL tempdir");
        let server = HyllaServer::with_gdd_wal(scope, Arc::new(storage), wal.path(), Ok(embedding));
        hylla_mcp::serve_stdio(server)
            .await
            .expect("helper MCP stdio service");
    });
}

#[test]
fn every_sm_op_refuses_before_deserialization() {
    if let Ok(mode) = std::env::var(HELPER_MODE_ENV) {
        run_pipe_helper(&mode);
        return;
    }
    only_the_phone_link_refusal_may_name_what_it_refused_with_a_list();

    let bound_root = tempfile::tempdir().expect("bound serve tempdir");
    let unbound_root = tempfile::tempdir().expect("unbound serve tempdir");
    let bound_config = write_cli_config(&bound_root);
    let unbound_config = write_cli_config(&unbound_root);

    let mut bound = spawn_cli(&bound_config, true);
    let advertised = bound.initialize_and_list();
    let joined: Vec<(&str, &Value)> = advertised
        .iter()
        .filter_map(|tool| {
            let wire_name = tool_name(tool);
            hylla_mcp::registry::find(wire_name)
                .filter(|spec| spec.authority == AuthorityClass::Sm && !spec.planned)
                .map(|_| (wire_name, tool))
        })
        .collect();
    let joined_names: BTreeSet<&str> = joined.iter().map(|(wire_name, _)| *wire_name).collect();
    assert!(
        !joined.is_empty(),
        "no advertised non-planned Sm tools joined REGISTRY"
    );
    for required in [
        "hylla_settings_model_set",
        "hylla_settings_model_get",
        LIST_WIRE,
    ] {
        assert!(
            joined_names.contains(required),
            "required Sm setup entry {required} did not join advertised tools to REGISTRY; joined={joined_names:?}"
        );
    }

    let mut unbound = spawn_cli(&unbound_config, false);
    let unbound_tools = unbound.initialize_and_list();
    let unbound_names: BTreeSet<&str> = unbound_tools.iter().map(tool_name).collect();
    for wire_name in &joined_names {
        assert!(
            unbound_names.contains(wire_name),
            "unbound calibration serve did not advertise joined Sm tool {wire_name}"
        );
    }

    let unknown = unbound.call(10, "hylla_hg3_unknown_tool", json!({}));
    assert_eq!(unknown.pointer("/error/code"), Some(&json!(-32602)));
    assert_eq!(
        unknown.pointer("/error/message"),
        Some(&json!("tool not found"))
    );
    assert!(unknown.get("result").is_none());
    assert!(
        unknown.pointer("/error/data").is_none_or(Value::is_null),
        "unknown-tool router response unexpectedly gained data: {unknown}"
    );

    let mut next_id = 20_u64;
    let mut probes = Vec::new();
    for (wire_name, advertised_tool) in joined {
        let schema = advertised_tool.get("inputSchema").unwrap_or_else(|| {
            panic!("{wire_name}: advertised tool has no inputSchema: {advertised_tool}")
        });
        let valid = synthesize_valid(schema, schema, wire_name, "$", 0);
        assert_unbound_valid_response(wire_name, &unbound.call(next_id, wire_name, valid.clone()));
        next_id += 1;

        let mut calibrated = None;
        for (schema_path, candidate) in poison_candidates(wire_name, schema, &valid) {
            let response = unbound.call(next_id, wire_name, candidate.clone());
            next_id += 1;
            if is_parameter_deserialization_result(&response) {
                calibrated = Some(candidate);
                break;
            }
            assert!(
                response.get("result").is_some() || response.get("error").is_some(),
                "{wire_name}: poison calibration at {schema_path} produced neither result nor \
                 error: {response}"
            );
        }
        let poison = calibrated.unwrap_or_else(|| {
            panic!(
                "{wire_name}: no schema-derived incompatible property value calibrated to \
                 rmcp's failed-to-deserialize result"
            )
        });
        probes.push(ToolProbe {
            wire_name: wire_name.to_owned(),
            valid,
            poison,
        });
    }

    for probe in &probes {
        for arguments in [json!({}), probe.valid.clone(), probe.poison.clone()] {
            let response = bound.call(next_id, &probe.wire_name, arguments);
            next_id += 1;
            assert_sm_refusal(&probe.wire_name, &response);
        }
    }
    unbound.finish();
    bound.finish();

    let settings_path = bound_root.path().join("state").join("settings.db");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("settings verification runtime");
    runtime.block_on(async {
        let settings = SettingsDb::open(
            settings_path
                .to_str()
                .expect("bound settings path is UTF-8"),
        )
        .await
        .expect("reopen bound settings.db");
        assert!(
            settings
                .setting_get("models.summaries")
                .await
                .expect("read refused-set row")
                .is_none(),
            "bound valid set refusal wrote models.summaries"
        );
    });

    let list_probe = probes
        .iter()
        .find(|probe| probe.wire_name == LIST_WIRE)
        .expect("joined list probe");
    let list_arguments = [
        json!({}),
        list_probe.valid.clone(),
        list_probe.poison.clone(),
    ];

    let mut enabled_helper = spawn_helper(HELPER_ENABLED);
    let enabled_tools = enabled_helper.initialize_and_list();
    assert!(
        enabled_tools
            .iter()
            .any(|tool| tool_name(tool) == LIST_WIRE),
        "enabled helper control does not advertise {LIST_WIRE}"
    );
    for (offset, arguments) in list_arguments.iter().cloned().enumerate() {
        let response = enabled_helper.call(100 + offset as u64, LIST_WIRE, arguments);
        assert_sm_refusal(LIST_WIRE, &response);
    }
    enabled_helper.finish();

    let mut denied_helper = spawn_helper(HELPER_DENIED);
    let denied_tools = denied_helper.initialize_and_list();
    assert!(
        denied_tools.iter().all(|tool| tool_name(tool) != LIST_WIRE),
        "denied helper unexpectedly advertises {LIST_WIRE}"
    );
    for (offset, arguments) in list_arguments.into_iter().enumerate() {
        let response = denied_helper.call(200 + offset as u64, LIST_WIRE, arguments);
        assert_scope_refusal(LIST_WIRE, &response);
    }
    denied_helper.finish();
}
