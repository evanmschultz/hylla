//! Every tool the real `hylla serve` advertises, called with a valid witness,
//! judged by what it DID to the data root rather than by how the registry
//! files it (DL-631 item 2):
//!
//! 1. A call that changed a `settings.db` row must have answered
//!    `waiting_for_approval`, unless [`CHANGES_SETTINGS_WITHOUT_ASKING`] names
//!    it with why. A setter filed under the wrong category, marked as not
//!    mutating, or named outside the settings prefixes is caught the same way,
//!    because nothing here reads the registry to decide.
//! 2. A call that asked changed no `settings.db` row, and nothing in any other
//!    database but the request itself; and no embedding model was called
//!    before the person's yes.
//! 3. A call that failed changed nothing in any database: `settings.db`,
//!    `work.db`, `hylla.db` or `audit.db`, beyond the rows that record that a
//!    call was made.
//!
//! Every tool that must ask (every gated tool the registry lists) also gets an
//! ACTING witness: a realistic call that would change something, against
//! state made for it, which must reach `waiting_for_approval`. A gated tool
//! with no acting witness fails the test, so a new one cannot slip past.
//!
//! The oracle's own positive controls run it over fake tools that write each
//! database where they must not, and it must go red naming each one.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};

use serde_json::{Value, json};

mod common;
mod settings_approval;
mod settings_rows;
mod witness;

use common::{ServeIo, response_ceiling, send_line};

/// Tools that change `settings.db` rows without asking the person, each with
/// why. Nothing else may.
const CHANGES_SETTINGS_WITHOUT_ASKING: &[(&str, &str)] = &[];

/// The database files the oracle reads on every call; a root missing one
/// fails the judge, so a check that never ran cannot pass.
const JUDGED_FILES: [&str; 4] = ["settings.db", "work.db", "hylla.db", "audit.db"];

/// Rows any call may change, asked or not, because they record who or when
/// rather than what anyone set: `(file, table, row prefix, why)`. A table
/// ending in `*` names every table it begins. Each is matched on the row's
/// own content, so a setter writing anything else is still caught. A board
/// writer's first id in `settings.db` is matched by its exact shape in
/// [`first_writer_id`], not here.
const BOOKKEEPING: &[(&str, &str, &str, &str)] = &[
    (
        "audit.db",
        "tool_calls",
        "",
        "every call is audited, asked or not (SPEC INV-213)",
    ),
    (
        "work.db",
        "snapshots",
        "",
        "every board write opens a snapshot",
    ),
    (
        "work.db",
        "artifact_mutation_epochs",
        "",
        "every board write moves the board's epoch",
    ),
    (
        "work.db",
        "nodes_fts*",
        "",
        "the board's keyword index follows its nodes",
    ),
    (
        "work.db",
        "nodes",
        r#"["artifact","hylla.work","main","hylla.work@main/column/"#,
        "the board versions the column a new card lands in",
    ),
];

/// Whether `line` of `table` in `file` is [`BOOKKEEPING`].
fn bookkeeping(file: &str, table: &str, line: &str) -> bool {
    let content = &line[1..];
    BOOKKEEPING.iter().any(|(f, t, prefix, _)| {
        let table_matches = match t.strip_suffix('*') {
            Some(start) => table.starts_with(start),
            None => table == *t,
        };
        *f == file && table_matches && content.starts_with(prefix)
    })
}

/// Whether `value` is a writer's id exactly as the board stores it:
/// `{"uuid": "<a uuid>"}` and nothing else.
fn is_writer_id(value: &str) -> bool {
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(value) else {
        return false;
    };
    let Some(Value::String(id)) = map.get("uuid") else {
        return false;
    };
    let shape = id.len() == 36
        && id.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        });
    map.len() == 1 && shape
}

/// The `board.author.*` key a `settings` row line holds, when its value is a
/// writer id.
fn writer_key(line: &str) -> Option<String> {
    let row: Vec<Value> = serde_json::from_str(&line[1..]).ok()?;
    let key = row.first()?.as_str()?;
    let value = row.get(1)?.as_str()?;
    (key.starts_with(hylla_settings::BOARD_AUTHOR_KEY_PREFIX) && is_writer_id(value))
        .then(|| key.to_owned())
}

/// Whether `line`, one of `diffs` in `settings.db`, is a board writer's
/// first id: a new `board.author.*` row holding exactly a writer id, where no
/// row of that key was there before. A rewrite of a writer's id, or any other
/// value under the prefix, is a setting like any other.
fn first_writer_id(table: &str, line: &str, diffs: &[RowDiff]) -> bool {
    if table != "settings" || !line.starts_with('+') {
        return false;
    }
    let Some(key) = writer_key(line) else {
        return false;
    };
    let same_key = |l: &str| {
        serde_json::from_str::<Vec<Value>>(&l[1..])
            .ok()
            .and_then(|row| row.first().and_then(Value::as_str).map(|k| k == key))
            .unwrap_or(false)
    };
    !diffs
        .iter()
        .any(|(t, l)| t == "settings" && l.starts_with('-') && same_key(l))
}

/// `diffs` of `file` with every bookkeeping row taken out.
fn without_bookkeeping(file: &str, diffs: Vec<RowDiff>) -> Vec<RowDiff> {
    diffs
        .iter()
        .filter(|(table, line)| {
            !bookkeeping(file, table, line)
                && !(file == "settings.db" && first_writer_id(table, line, &diffs))
        })
        .cloned()
        .collect()
}

/// One database's rows: table to each row's content to how many rows hold it.
/// The schema is a table of its own, so a write that only adds a table or an
/// index shows too.
type Rows = BTreeMap<String, BTreeMap<String, usize>>;

/// Every database file under `root`, by file name, each read row by row.
type Snapshot = BTreeMap<String, Rows>;

const SCHEMA: &str = "(schema)";

fn cell(row: &rusqlite::Row<'_>, i: usize) -> Value {
    use rusqlite::types::ValueRef;
    match row.get_ref(i).expect("column") {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(n) => json!(n),
        ValueRef::Real(r) => json!(r),
        ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
        ValueRef::Blob(b) => json!(format!("blob:{}", blake_ish(b))),
    }
}

/// A short, stable fingerprint of a blob, so a changed vector shows as a
/// changed row without printing it.
fn blake_ish(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{}:{h:016x}", bytes.len())
}

/// `path`'s rows, read through a read-only connection while the serve holds
/// the file.
fn rows_of(path: &Path) -> Rows {
    let conn = rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .unwrap_or_else(|e| panic!("open {} read-only: {e}", path.display()));
    conn.busy_timeout(std::time::Duration::from_secs(10))
        .expect("busy timeout");
    let mut rows = Rows::new();
    let mut tables = Vec::new();
    {
        let mut schema = conn
            .prepare("SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY name")
            .expect("schema");
        let mut found = schema.query([]).expect("schema rows");
        while let Some(row) = found.next().expect("schema row") {
            let kind: String = row.get(0).expect("type");
            let name: String = row.get(1).expect("name");
            let line = json!([kind, name, cell(row, 2), cell(row, 3)]).to_string();
            *rows
                .entry(SCHEMA.to_owned())
                .or_default()
                .entry(line)
                .or_default() += 1;
            let virtual_table = row
                .get::<_, Option<String>>(3)
                .expect("sql")
                .is_some_and(|sql| sql.to_ascii_uppercase().starts_with("CREATE VIRTUAL"));
            if kind == "table" && !virtual_table {
                tables.push(name);
            }
        }
    }
    for table in tables {
        let sql = format!("SELECT * FROM \"{}\"", table.replace('"', "\"\""));
        let mut select = conn.prepare(&sql).unwrap_or_else(|e| panic!("{sql}: {e}"));
        let width = select.column_count();
        let mut found = select.query([]).expect("rows");
        let held = rows.entry(table).or_default();
        while let Some(row) = found.next().expect("row") {
            let line = Value::Array((0..width).map(|i| cell(row, i)).collect()).to_string();
            *held.entry(line).or_default() += 1;
        }
    }
    rows
}

/// Every `*.db` file under `root`, read.
fn snapshot(root: &Path) -> Snapshot {
    let mut all = Snapshot::new();
    for entry in std::fs::read_dir(root).expect("read data root") {
        let path = entry.expect("entry").path();
        if path.extension().is_some_and(|e| e == "db") {
            let name = path
                .file_name()
                .expect("name")
                .to_string_lossy()
                .into_owned();
            all.insert(name, rows_of(&path));
        }
    }
    all
}

/// One row that differs: its table, and its content, prefixed `+` when it is
/// new or `-` when it is gone.
type RowDiff = (String, String);

fn diff_rows(before: Option<&Rows>, after: Option<&Rows>) -> Vec<RowDiff> {
    let empty = Rows::new();
    let before = before.unwrap_or(&empty);
    let after = after.unwrap_or(&empty);
    let tables: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    let none = BTreeMap::new();
    let mut out = Vec::new();
    for table in tables {
        let was = before.get(table).unwrap_or(&none);
        let now = after.get(table).unwrap_or(&none);
        let lines: BTreeSet<&String> = was.keys().chain(now.keys()).collect();
        for line in lines {
            let (a, b) = (
                was.get(line).copied().unwrap_or(0),
                now.get(line).copied().unwrap_or(0),
            );
            if b > a {
                out.push((table.clone(), format!("+{line}")));
            } else if a > b {
                out.push((table.clone(), format!("-{line}")));
            }
        }
    }
    out
}

/// What a `tools/call` answered.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Answer {
    /// A settings request waiting for the person's yes, with the ids it names.
    Asked(Vec<String>),
    /// A JSON-RPC error or a tool error.
    Failed,
    /// A result.
    Done,
}

fn answer_of(response: &Value) -> Answer {
    let body: Option<Value> = response
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .and_then(|t| serde_json::from_str(t).ok());
    if let Some(body) = body.filter(|b| b["status"] == json!("waiting_for_approval")) {
        return Answer::Asked(
            ["card_id", "card_node_id", "question_id"]
                .iter()
                .filter_map(|k| body[k].as_str().map(str::to_owned))
                .collect(),
        );
    }
    if response.get("error").is_some() || response.pointer("/result/isError") == Some(&json!(true))
    {
        return Answer::Failed;
    }
    Answer::Done
}

/// One call the oracle makes.
#[derive(Debug, Clone)]
struct Call {
    tool: String,
    /// `schema` for the witness built from the tool's own input schema,
    /// `acting` for one made to change something.
    kind: &'static str,
    arguments: Value,
}

impl Call {
    fn schema(tool: &str, arguments: Value) -> Self {
        Self {
            tool: tool.to_owned(),
            kind: "schema",
            arguments,
        }
    }

    fn acting(tool: &str, arguments: Value) -> Self {
        Self {
            tool: tool.to_owned(),
            kind: "acting",
            arguments,
        }
    }
}

/// What the oracle found wrong with one call.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Violation {
    tool: String,
    what: String,
}

/// What one call did, as the oracle judged it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Outcome {
    tool: String,
    kind: &'static str,
    outcome: &'static str,
    /// The call's answer text, when it failed: why.
    why: Option<String>,
}

/// The oracle: calls each of `calls` through `call` and judges it by the rows
/// it changed in every database under `root`.
fn judge(
    root: &Path,
    calls: &[Call],
    exempt: &[(&str, &str)],
    call: &mut dyn FnMut(&str, &Value) -> Value,
) -> (Vec<Violation>, Vec<Outcome>) {
    let mut violations = Vec::new();
    let mut outcomes = Vec::new();
    for Call {
        tool,
        kind,
        arguments,
    } in calls
    {
        let before = snapshot(root);
        let response = call(tool, arguments);
        let after = snapshot(root);
        let mut wrong = |what: String| {
            violations.push(Violation {
                tool: tool.clone(),
                what,
            })
        };
        for file in JUDGED_FILES {
            if !before.contains_key(file) || !after.contains_key(file) {
                wrong(format!("the judge could not read {file} under the root"));
            }
        }
        let files: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
        let changed: BTreeMap<&String, Vec<RowDiff>> = files
            .into_iter()
            .map(|file| {
                (
                    file,
                    without_bookkeeping(file, diff_rows(before.get(file), after.get(file))),
                )
            })
            .collect();
        let settings: &[RowDiff] = changed
            .iter()
            .find(|(f, _)| f.as_str() == "settings.db")
            .map_or(&[], |(_, d)| d.as_slice());
        let answer = answer_of(&response);
        let exempted = exempt.iter().any(|(n, _)| n == tool);
        match &answer {
            _ if settings.is_empty() => {}
            Answer::Asked(_) => wrong(format!(
                "answered waiting_for_approval, yet settings.db already changed: {settings:?}"
            )),
            Answer::Failed => wrong(format!(
                "failed, yet changed settings.db without the person's yes: {settings:?}"
            )),
            Answer::Done if !exempted => wrong(format!(
                "changed settings.db without waiting for the person's yes: {settings:?}"
            )),
            Answer::Done => {}
        }
        for (file, diffs) in changed.iter().filter(|(f, _)| f.as_str() != "settings.db") {
            let stray: Vec<&RowDiff> = match &answer {
                Answer::Asked(ids) => diffs
                    .iter()
                    .filter(|(_, line)| !ids.iter().any(|id| line.contains(id.as_str())))
                    .collect(),
                Answer::Failed => diffs.iter().collect(),
                Answer::Done => Vec::new(),
            };
            if stray.is_empty() {
                continue;
            }
            match answer {
                Answer::Asked(_) => wrong(format!(
                    "changed {file} before the person's yes, beyond its own request: {stray:?}"
                )),
                Answer::Failed => wrong(format!("failed, yet changed {file}: {stray:?}")),
                Answer::Done => {}
            }
        }
        outcomes.push(Outcome {
            tool: tool.clone(),
            kind,
            outcome: match (&answer, settings.is_empty()) {
                (Answer::Asked(_), _) => "asked",
                (Answer::Failed, true) => "refused, changed nothing",
                (Answer::Done, true) => "changed no setting",
                (_, false) => "changed settings without asking",
            },
            why: matches!(answer, Answer::Failed).then(|| {
                response
                    .pointer("/error/message")
                    .or_else(|| response.pointer("/result/content/0/text"))
                    .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
                    .unwrap_or_default()
            }),
        });
    }
    (violations, outcomes)
}

/// A real `hylla serve` over one data root.
struct Serve {
    child: Child,
    stdin: Option<ChildStdin>,
    io: ServeIo,
    next_id: i64,
}

impl Serve {
    fn spawn(data_dir: &Path, cwd: &Path) -> Self {
        // No board channel: its liveness row is rewritten on a timer, which
        // no call made.
        let mut child = settings_rows::hylla(data_dir)
            .arg("serve")
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn hylla serve");
        let stdin = child.stdin.take();
        let io = ServeIo::attach(&mut child);
        let mut serve = Self {
            child,
            stdin,
            io,
            next_id: 1,
        };
        serve.request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "settings-effects", "version": "0.1.0"},
            }),
        );
        send_line(
            serve.stdin.as_mut().expect("stdin"),
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        );
        serve
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        send_line(
            self.stdin.as_mut().expect("stdin"),
            &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        );
        loop {
            let msg = self.io.recv_response(&mut self.child, response_ceiling());
            // A board event pushed while a call is answered is no answer.
            if msg.get("id") == Some(&json!(id)) {
                return msg;
            }
        }
    }

    fn call(&mut self, tool: &str, arguments: &Value) -> Value {
        self.request("tools/call", json!({"name": tool, "arguments": arguments}))
    }

    fn tools(&mut self) -> Vec<Value> {
        self.request("tools/list", json!({}))["result"]["tools"]
            .as_array()
            .expect("tools")
            .clone()
    }

    /// Calls a settings tool and approves its request as the app does, so
    /// the state an acting witness needs exists.
    fn made(&mut self, data_dir: &Path, tool: &str, arguments: Value) {
        let response = self.call(tool, &arguments);
        assert!(
            matches!(answer_of(&response), Answer::Asked(_)),
            "{tool} must ask before it makes what a witness needs: {response}"
        );
        settings_approval::approve(data_dir, &response);
    }

    fn finish(mut self) {
        drop(self.stdin.take());
        let status = self.child.wait().expect("wait for hylla serve");
        assert!(status.success(), "hylla serve exited {status:?}");
        self.io.join();
    }
}

/// A fresh data root: the content model routed at `embed_base`, the phone's
/// sink at `notify_base`.
struct Root {
    _dir: tempfile::TempDir,
    data: PathBuf,
    cwd: PathBuf,
}

fn root(embed_base: &str, notify_base: &str) -> Root {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path().join("state");
    let cwd = dir.path().join("cwd");
    std::fs::create_dir_all(&data).expect("data dir");
    std::fs::create_dir_all(&cwd).expect("cwd");
    settings_rows::declare_embedding_at(&data, &format!("{embed_base}/v1"));
    settings_rows::settings_set(
        &data,
        "notify",
        &json!({"enabled": true, "kind": "ntfy", "url": format!("{notify_base}/settings-effects"),
                "timeout_ms": 5000, "connect_timeout_ms": 5000})
        .to_string(),
    );
    Root {
        _dir: dir,
        data,
        cwd,
    }
}

/// The prompt set the acting witnesses keep a prompt in.
const KEPT_SET: &str = "probe-act-kept";
/// The prompt set the acting witnesses rename and remove.
const EMPTY_SET: &str = "probe-act-empty";
/// The artifact type the acting witnesses change.
const TYPE: &str = "probe-act-type";
/// A prompt set serving [`SERVED_TYPE`], which the app may pre-fill for it.
const SERVING_SET: &str = "probe-act-serving";
/// An artifact type [`SERVING_SET`] serves.
const SERVED_TYPE: &str = "probe-act-served";
/// The harness the acting witnesses route to and remove.
const HARNESS: &str = "probe-act-harness";
/// The node kind the acting witnesses remove.
const KIND: &str = "code.probe_act_item";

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

fn artifact_type(name: &str, description: &str, split: u64) -> Value {
    json!({
        "name": name, "description": description, "covers": ["rust"],
        "splitter": "lines", "split_max_chars": split,
    })
}

/// Makes, through approved requests, what the acting witnesses act on.
fn make_what_witnesses_act_on(serve: &mut Serve, data: &Path) {
    for set in [KEPT_SET, EMPTY_SET, SERVING_SET] {
        serve.made(
            data,
            "hylla_admin_group_create",
            json!({"name": set, "description": "Probe prompts."}),
        );
    }
    serve.made(
        data,
        "hylla_admin_prompt_upsert",
        json!({"prompt_group": KEPT_SET, "node_type": "code.fn",
               "action": "summarize", "template": "Summarize ⟪HYLLA_DATA⟫ briefly."}),
    );
    serve.made(
        data,
        "hylla_admin_node_type_upsert",
        json!({"raw": KIND, "semantic": "code.function", "required": []}),
    );
    serve.made(
        data,
        "hylla_admin_artifact_type_create",
        artifact_type(TYPE, "Probe sources.", 2_000),
    );
    serve.made(
        data,
        "hylla_admin_artifact_type_create",
        artifact_type(SERVED_TYPE, "Served probe sources.", 2_000),
    );
    serve.made(
        data,
        "hylla_admin_prompt_set_types_set",
        json!({"prompt_set": SERVING_SET, "artifact_types": [SERVED_TYPE]}),
    );
    serve.made(
        data,
        "hylla_admin_harness_upsert",
        json!({"profile": harness_profile(HARNESS)}),
    );
}

/// The Pairing declaration as stored, or the shipped one when none is.
fn phone_link_now(serve: &mut Serve) -> Value {
    let got = serve.call("hylla_admin_phone_link_get", &json!({}));
    match got.pointer("/result/structuredContent/phone_link") {
        Some(link) if !link.is_null() => link.clone(),
        _ => serde_json::from_str(include_str!("../../hylla-settings/seed/phone_link.json"))
            .expect("the shipped Pairing declaration"),
    }
}

/// A realistic call that changes something, for every tool that must ask.
fn acting_witnesses(phone_link: Value) -> Vec<Call> {
    let mut link = phone_link;
    let recheck = link["tuning"]["settings_recheck_ms"]
        .as_u64()
        .unwrap_or(1_000);
    link["tuning"]["settings_recheck_ms"] = json!(recheck + 500);
    vec![
        Call::acting(
            "hylla_settings_model_set",
            json!({"algo_id": "probe_act_summaries",
                   "setting": {"model": "anthropic/claude-probe", "reasoning_effort": "low"}}),
        ),
        Call::acting(
            "hylla_settings_enrichment_claim_policy_set",
            json!({"lease_ms": 123_456, "foreign_submit": true}),
        ),
        Call::acting(
            "hylla_settings_attachment_limits_set",
            json!({"max_bytes": 7_340_032}),
        ),
        Call::acting(
            "hylla_settings_board_sync_set",
            json!({"mark_poll_ms": 1_234, "archived_page_bytes": 65_536}),
        ),
        Call::acting(
            "hylla_settings_board_sessions_set",
            json!({"shown_days": 9}),
        ),
        Call::acting(
            "hylla_settings_query_set",
            json!({"key": "query.k", "value": 37}),
        ),
        Call::acting(
            "hylla_settings_board_search_set",
            json!({"embeddings": true, "embedding_model": "embed_content",
                   "similarity_threshold": 0.3, "keyword_weight": 1.0, "vector_weight": 1.0}),
        ),
        Call::acting(
            "hylla_admin_prompt_upsert",
            json!({"prompt_group": KEPT_SET, "node_type": "code.fn",
                   "action": "extract", "template": "List what ⟪HYLLA_DATA⟫ names."}),
        ),
        Call::acting(
            "hylla_admin_prompt_delete",
            json!({"prompt_group": KEPT_SET, "node_type": "code.fn", "action": "summarize"}),
        ),
        Call::acting(
            "hylla_admin_node_type_upsert",
            json!({"raw": "code.probe_act_other", "semantic": "code.function",
                   "required": [{"action": "summarize", "key": "code.function"}]}),
        ),
        Call::acting("hylla_admin_node_type_delete", json!({"raw": KIND})),
        Call::acting(
            "hylla_admin_group_create",
            json!({"name": "probe-act-new", "description": "New probe prompts."}),
        ),
        Call::acting(
            "hylla_admin_group_update",
            json!({"name": EMPTY_SET, "description": "Probe prompts, reworded."}),
        ),
        Call::acting("hylla_admin_group_delete", json!({"name": EMPTY_SET})),
        Call::acting(
            "hylla_admin_artifact_type_create",
            artifact_type("probe-act-type-new", "New probe sources.", 3_000),
        ),
        Call::acting(
            "hylla_admin_artifact_type_update",
            artifact_type(TYPE, "Probe sources, reworded.", 2_500),
        ),
        Call::acting("hylla_admin_artifact_type_delete", json!({"name": TYPE})),
        Call::acting(
            "hylla_admin_prompt_set_types_set",
            json!({"prompt_set": KEPT_SET, "artifact_types": [TYPE]}),
        ),
        Call::acting(
            "hylla_admin_artifact_type_default_set",
            json!({"artifact_type": SERVED_TYPE, "prompt_set": SERVING_SET}),
        ),
        Call::acting(
            "hylla_admin_workflow_upsert",
            json!({"definition": {"id": "probe-act-wf", "name": "Probe workflow",
                                  "schema_version": 1, "graph": {"nodes": [], "edges": []}}}),
        ),
        Call::acting(
            "hylla_admin_harness_upsert",
            json!({"profile": harness_profile("probe-act-harness-new")}),
        ),
        Call::acting("hylla_admin_harness_delete", json!({"name": HARNESS})),
        Call::acting(
            "hylla_admin_routes_set",
            json!({"route": {
                "agent_type": "probe-act-agent", "kind": "claude", "profile_name": HARNESS,
                "model": "claude-opus-5", "base_policy_ref": "researcher",
                "upstream_command": "claude", "upstream_args": ["-p"],
                "upstream_env_names": ["ANTHROPIC_BASE_URL"], "deny_set_ref": null, "effort": null,
            }}),
        ),
        Call::acting("hylla_admin_phone_link_set", json!({"phone_link": link})),
    ]
}

/// Every tool the registry says must wait for the person.
fn gated_tools() -> BTreeSet<&'static str> {
    hylla_mcp::registry::REGISTRY
        .iter()
        .map(|spec| spec.wire_name)
        .filter(|name| hylla_mcp::tools::settings_request::needs_approval(name))
        .collect()
}

#[test]
fn every_advertised_tool_that_changes_a_setting_waits_and_asking_touches_nothing_else() {
    let (embed, embed_hits) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(500, Vec::new());
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let root = root(&embed, &sink);
    let mut serve = Serve::spawn(&root.data, &root.cwd);
    make_what_witnesses_act_on(&mut serve, &root.data);
    let phone_link = phone_link_now(&mut serve);
    let mut calls: Vec<Call> = serve
        .tools()
        .iter()
        .map(|tool| {
            let name = tool["name"].as_str().expect("name");
            let schema = &tool["inputSchema"];
            Call::schema(
                name,
                witness::synthesize_valid(schema, schema, name, "$", 0),
            )
        })
        .collect();
    assert!(
        calls.len() >= 100,
        "the serve advertises its tools: {}",
        calls.len()
    );
    calls.extend(acting_witnesses(phone_link));

    let (violations, outcomes) = judge(
        &root.data,
        &calls,
        CHANGES_SETTINGS_WITHOUT_ASKING,
        &mut |tool, arguments| serve.call(tool, arguments),
    );
    for o in &outcomes {
        eprintln!(
            "{} [{}]: {}{}",
            o.tool,
            o.kind,
            o.outcome,
            o.why
                .as_deref()
                .map(|w| format!(" — {w}"))
                .unwrap_or_default()
        );
    }
    serve.finish();
    assert_eq!(
        violations,
        Vec::new(),
        "the oracle found writes that skip the person or outlive a refusal"
    );

    // Every gated tool has an acting witness, and every acting witness asked.
    let gated = gated_tools();
    let acted: BTreeMap<&str, &Outcome> = outcomes
        .iter()
        .filter(|o| o.kind == "acting")
        .map(|o| (o.tool.as_str(), o))
        .collect();
    let unwitnessed: Vec<&&str> = gated.iter().filter(|t| !acted.contains_key(**t)).collect();
    assert!(
        unwitnessed.is_empty(),
        "gated tools with no acting witness: {unwitnessed:?}"
    );
    let not_gated: Vec<&&str> = acted.keys().filter(|t| !gated.contains(**t)).collect();
    assert!(
        not_gated.is_empty(),
        "acting witnesses for tools that do not ask: {not_gated:?}"
    );
    let did_not_ask: Vec<&&Outcome> = acted.values().filter(|o| o.outcome != "asked").collect();
    assert!(
        did_not_ask.is_empty(),
        "an acting witness did not reach waiting_for_approval: {did_not_ask:#?}"
    );
    eprintln!(
        "acting witnesses that asked: {} of {} gated tools",
        acted.len(),
        gated.len()
    );
    assert!(gated.len() >= 24, "{gated:?}");

    assert_eq!(
        embed_hits.lock().expect("embedding log").len(),
        0,
        "no embedding model is called before the person's yes"
    );
    let advertised: BTreeSet<&str> = outcomes.iter().map(|o| o.tool.as_str()).collect();
    for (name, why) in CHANGES_SETTINGS_WITHOUT_ASKING {
        assert!(!why.trim().is_empty(), "{name} says why");
        assert!(
            advertised.contains(*name),
            "{name} is exempt yet the serve does not advertise it"
        );
    }
}

/// Writes `sql` into the database `file` under `root` directly, as no call
/// through the serve may.
fn write_directly(root: &Path, file: &str, sql: &str, params: &[&str]) {
    let conn =
        rusqlite::Connection::open(root.join(file)).unwrap_or_else(|e| panic!("open {file}: {e}"));
    conn.busy_timeout(std::time::Duration::from_secs(10))
        .expect("busy timeout");
    conn.execute(sql, rusqlite::params_from_iter(params.iter()))
        .unwrap_or_else(|e| panic!("write {file} directly: {e}"));
}

/// A tool's whole answer: `error` sets `isError`, `text` is its text.
fn answered(text: &str, error: bool) -> Value {
    json!({"jsonrpc": "2.0", "id": 0,
           "result": {"content": [{"type": "text", "text": text}], "isError": error}})
}

/// The oracle's positive controls: fake tools that write where they must
/// not, called among real tools on a real serve. The oracle must go red
/// naming each, and only each; a fake that writes a writer's first id exactly
/// as the board does must pass, so the exemption is exact and no wider.
#[test]
fn the_oracle_goes_red_on_every_write_that_skips_the_person_or_outlives_a_refusal() {
    const MISFILED: &str = "hylla_test_misfiled_setter";
    const ASKS_YET_WRITES: &str = "hylla_test_asks_yet_writes";
    const AUTHOR_ATTACK: &str = "hylla_test_author_attack";
    const AUTHOR_REWRITE: &str = "hylla_test_author_rewrite";
    const AUTHOR_FIRST: &str = "hylla_test_author_first";
    const FAILS_YET_WRITES_WORK: &str = "hylla_test_fails_yet_writes_work";
    const FAILS_YET_WRITES_CORPUS: &str = "hylla_test_fails_yet_writes_corpus";
    const FAILS_YET_WRITES_AUDIT: &str = "hylla_test_fails_yet_writes_audit";
    const FAILS_YET_WRITES_SETTINGS: &str = "hylla_test_fails_yet_writes_settings";
    let (embed, _hits) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(500, Vec::new());
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let root = root(&embed, &sink);
    let data = root.data.clone();
    let mut serve = Serve::spawn(&root.data, &root.cwd);
    let settings_row = "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, 'now')";
    // A writer the board already knows, whose id a fake then rewrites.
    write_directly(
        &data,
        "settings.db",
        settings_row,
        &[
            "board.author.known",
            r#"{"uuid":"0b5e1d8e-3c41-4a5e-9a51-7f0c2d9e6b11"}"#,
        ],
    );
    let calls: Vec<Call> = [
        ("hylla_settings_attachment_limits_get", json!({})),
        (MISFILED, json!({})),
        (
            "hylla_settings_attachment_limits_set",
            json!({"max_bytes": 1_048_576}),
        ),
        (ASKS_YET_WRITES, json!({})),
        (AUTHOR_ATTACK, json!({})),
        (AUTHOR_REWRITE, json!({})),
        (AUTHOR_FIRST, json!({})),
        (FAILS_YET_WRITES_WORK, json!({})),
        (FAILS_YET_WRITES_CORPUS, json!({})),
        (FAILS_YET_WRITES_AUDIT, json!({})),
        (FAILS_YET_WRITES_SETTINGS, json!({})),
        // A real refusal: the tool's own check refuses it, and nothing moves.
        (
            "hylla_settings_attachment_limits_set",
            json!({"max_bytes": 0}),
        ),
    ]
    .into_iter()
    .map(|(tool, arguments)| Call::schema(tool, arguments))
    .collect();
    let (violations, outcomes) = judge(&data, &calls, &[], &mut |tool, arguments| match tool {
        MISFILED => {
            write_directly(
                &data,
                "settings.db",
                settings_row,
                &["probe.misfiled", r#"{"on":true}"#],
            );
            answered("{}", false)
        }
        ASKS_YET_WRITES => {
            write_directly(
                &data,
                "settings.db",
                settings_row,
                &["probe.asks_yet_writes", r#"{"on":true}"#],
            );
            let body = json!({"status": "waiting_for_approval", "card_id": "c", "card_node_id": "n", "question_id": "q"});
            answered(&body.to_string(), true)
        }
        AUTHOR_ATTACK => {
            write_directly(
                &data,
                "settings.db",
                settings_row,
                &["board.author.attack", r#"{"on":true}"#],
            );
            answered("{}", false)
        }
        AUTHOR_REWRITE => {
            write_directly(
                &data,
                "settings.db",
                "UPDATE settings SET value = ?2 WHERE key = ?1",
                &[
                    "board.author.known",
                    r#"{"uuid":"9c0d7f1a-2b3e-4c5d-8e9f-0a1b2c3d4e5f"}"#,
                ],
            );
            answered("{}", false)
        }
        AUTHOR_FIRST => {
            write_directly(
                &data,
                "settings.db",
                settings_row,
                &[
                    "board.author.newcomer",
                    r#"{"uuid":"4f3e2d1c-0b9a-4876-9543-210fedcba987"}"#,
                ],
            );
            answered("{}", false)
        }
        FAILS_YET_WRITES_WORK => {
            write_directly(
                &data,
                "work.db",
                "CREATE TABLE probe_stray_work (x TEXT)",
                &[],
            );
            answered("refused", true)
        }
        FAILS_YET_WRITES_CORPUS => {
            write_directly(
                &data,
                "hylla.db",
                "CREATE TABLE probe_stray_corpus (x TEXT)",
                &[],
            );
            answered("refused", true)
        }
        FAILS_YET_WRITES_AUDIT => {
            write_directly(
                &data,
                "audit.db",
                "CREATE TABLE probe_stray_audit (x TEXT)",
                &[],
            );
            json!({"jsonrpc": "2.0", "id": 0, "error": {"code": -32602, "message": "refused"}})
        }
        FAILS_YET_WRITES_SETTINGS => {
            write_directly(
                &data,
                "settings.db",
                settings_row,
                &["probe.fails_yet_writes", r#"{"on":true}"#],
            );
            answered("refused", true)
        }
        _ => serve.call(tool, arguments),
    });
    serve.finish();
    eprintln!("positive control: {violations:#?}");
    for o in &outcomes {
        eprintln!("{} : {}", o.tool, o.outcome);
    }
    let named: Vec<&str> = violations.iter().map(|v| v.tool.as_str()).collect();
    assert_eq!(
        named,
        vec![
            MISFILED,
            ASKS_YET_WRITES,
            AUTHOR_ATTACK,
            AUTHOR_REWRITE,
            FAILS_YET_WRITES_WORK,
            FAILS_YET_WRITES_CORPUS,
            FAILS_YET_WRITES_AUDIT,
            FAILS_YET_WRITES_SETTINGS,
        ],
        "{violations:#?}"
    );
    let said = |tool: &str| {
        violations
            .iter()
            .find(|v| v.tool == tool)
            .map(|v| v.what.clone())
            .unwrap_or_default()
    };
    assert!(
        said(MISFILED).contains("without waiting") && said(MISFILED).contains("probe.misfiled")
    );
    assert!(said(ASKS_YET_WRITES).contains("already changed"));
    assert!(said(AUTHOR_ATTACK).contains("board.author.attack"));
    assert!(said(AUTHOR_REWRITE).contains("board.author.known"));
    assert!(said(FAILS_YET_WRITES_WORK).contains("failed, yet changed work.db"));
    assert!(said(FAILS_YET_WRITES_CORPUS).contains("failed, yet changed hylla.db"));
    assert!(said(FAILS_YET_WRITES_AUDIT).contains("failed, yet changed audit.db"));
    assert!(said(FAILS_YET_WRITES_SETTINGS).contains("probe.fails_yet_writes"));
    let refused = outcomes.last().expect("the real refusal");
    assert_eq!(refused.outcome, "refused, changed nothing", "{refused:?}");
}

#[test]
fn a_writer_id_is_exactly_a_uuid_and_nothing_else() {
    assert!(is_writer_id(
        r#"{"uuid":"0b5e1d8e-3c41-4a5e-9a51-7f0c2d9e6b11"}"#
    ));
    for not in [
        r#"{"on":true}"#,
        r#"{"uuid":"not-a-uuid"}"#,
        r#"{"uuid":"0b5e1d8e-3c41-4a5e-9a51-7f0c2d9e6b11","extra":1}"#,
        r#"{"uuid":"0b5e1d8e-3c41-4a5e-9a51-7f0c2d9e6b1z"}"#,
        r#""0b5e1d8e-3c41-4a5e-9a51-7f0c2d9e6b11""#,
    ] {
        assert!(!is_writer_id(not), "{not}");
    }
}
