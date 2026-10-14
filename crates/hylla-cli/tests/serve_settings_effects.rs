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
//!
//! The oracle's own positive control runs it over a tool that writes
//! `settings.db` directly without asking, and it must go red naming that tool.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};

use serde_json::{Value, json};

mod common;
mod settings_rows;
mod witness;

use common::{ServeIo, response_ceiling, send_line};

/// Tools that change `settings.db` rows without asking the person, each with
/// why. Nothing else may.
const CHANGES_SETTINGS_WITHOUT_ASKING: &[(&str, &str)] = &[];

/// Rows any call may change, asked or not, because they record who or when
/// rather than what anyone set: `(file, table, row prefix, why)`. A table
/// ending in `*` names every table it begins. Each is matched on the row's
/// own content, so a setter writing anything else is still caught.
const BOOKKEEPING: &[(&str, &str, &str, &str)] = &[
    (
        "settings.db",
        "settings",
        r#"["board.author."#,
        "a board writer's name gets its id the first time it writes: who wrote, not a setting",
    ),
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

/// Whether a `tools/call` response is a settings request waiting for the
/// person's yes, and the ids it names when it is.
fn waiting_ids(response: &Value) -> Option<Vec<String>> {
    let body: Value = response
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .and_then(|t| serde_json::from_str(t).ok())?;
    if body["status"] != json!("waiting_for_approval") {
        return None;
    }
    Some(
        ["card_id", "card_node_id", "question_id"]
            .iter()
            .filter_map(|k| body[k].as_str().map(str::to_owned))
            .collect(),
    )
}

/// What the oracle found wrong with one call.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Violation {
    tool: String,
    what: String,
}

/// The oracle: calls each `(tool, arguments)` through `call` and judges it by
/// the rows it changed under `root`. Settings rows a call changed without
/// answering `waiting_for_approval` are a violation unless `exempt` names the
/// tool; a call that answered waiting may change no settings row, and in every
/// other database only rows that name its own request.
fn judge(
    root: &Path,
    tools: &[(String, Value)],
    exempt: &[(&str, &str)],
    call: &mut dyn FnMut(&str, &Value) -> Value,
) -> (Vec<Violation>, BTreeMap<String, &'static str>) {
    let mut violations = Vec::new();
    let mut outcomes = BTreeMap::new();
    for (tool, arguments) in tools {
        let before = snapshot(root);
        let response = call(tool, arguments);
        let after = snapshot(root);
        let settings: Vec<RowDiff> = diff_rows(before.get("settings.db"), after.get("settings.db"))
            .into_iter()
            .filter(|(table, line)| !bookkeeping("settings.db", table, line))
            .collect();
        let asked = waiting_ids(&response);
        let exempted = exempt.iter().any(|(n, _)| n == tool);
        let mut wrong = |what: String| {
            violations.push(Violation {
                tool: tool.clone(),
                what,
            })
        };
        match &asked {
            None if !settings.is_empty() && !exempted => wrong(format!(
                "changed settings.db without waiting for the person's yes: {settings:?}"
            )),
            Some(_) if !settings.is_empty() => wrong(format!(
                "answered waiting_for_approval, yet settings.db already changed: {settings:?}"
            )),
            _ => {}
        }
        if let Some(ids) = &asked {
            let files: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
            for file in files.into_iter().filter(|f| *f != "settings.db") {
                let stray: Vec<RowDiff> = diff_rows(before.get(file), after.get(file))
                    .into_iter()
                    .filter(|(table, line)| {
                        !bookkeeping(file, table, line)
                            && !ids.iter().any(|id| line.contains(id.as_str()))
                    })
                    .collect();
                if !stray.is_empty() {
                    wrong(format!(
                        "changed {file} before the person's yes, beyond its own request: {stray:?}"
                    ));
                }
            }
        }
        outcomes.insert(
            tool.clone(),
            match (&asked, settings.is_empty()) {
                (Some(_), _) => "asked",
                (None, true) => "changed no setting",
                (None, false) => "changed settings without asking",
            },
        );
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

/// Calls a schema witness cannot make act, so each named setter is seen
/// asking for a real change: board search turned on with the declared model,
/// and two plain limits.
fn acting_witnesses() -> Vec<(String, Value)> {
    vec![
        (
            "hylla_settings_board_search_set".to_owned(),
            json!({"embeddings": true, "embedding_model": "embed_content",
                   "similarity_threshold": 0.3, "keyword_weight": 1.0, "vector_weight": 1.0}),
        ),
        (
            "hylla_settings_attachment_limits_set".to_owned(),
            json!({"max_bytes": 7_340_032}),
        ),
        (
            "hylla_settings_board_sessions_set".to_owned(),
            json!({"shown_days": 9}),
        ),
    ]
}

#[test]
fn every_advertised_tool_that_changes_a_setting_waits_and_asking_touches_nothing_else() {
    let (embed, embed_hits) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(500, Vec::new());
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let root = root(&embed, &sink);
    let mut serve = Serve::spawn(&root.data, &root.cwd);
    let mut tools: Vec<(String, Value)> = serve
        .tools()
        .iter()
        .map(|tool| {
            let name = tool["name"].as_str().expect("name").to_owned();
            let schema = &tool["inputSchema"];
            let valid = witness::synthesize_valid(schema, schema, &name, "$", 0);
            (name, valid)
        })
        .collect();
    assert!(
        tools.len() >= 100,
        "the serve advertises its tools: {}",
        tools.len()
    );
    tools.extend(acting_witnesses());

    let (violations, outcomes) = judge(
        &root.data,
        &tools,
        CHANGES_SETTINGS_WITHOUT_ASKING,
        &mut |tool, arguments| serve.call(tool, arguments),
    );
    for (tool, outcome) in &outcomes {
        eprintln!("{tool}: {outcome}");
    }
    serve.finish();
    assert_eq!(
        violations,
        Vec::new(),
        "the oracle found settings writes that skip the person"
    );
    let asked = outcomes.values().filter(|o| **o == "asked").count();
    assert!(asked >= 3, "the acting witnesses asked: {outcomes:?}");
    assert_eq!(
        embed_hits.lock().expect("embedding log").len(),
        0,
        "no embedding model is called before the person's yes"
    );
    for (name, why) in CHANGES_SETTINGS_WITHOUT_ASKING {
        assert!(!why.trim().is_empty(), "{name} says why");
        assert!(
            outcomes.contains_key(*name),
            "{name} is exempt yet the serve does not advertise it"
        );
    }
}

/// The oracle's positive control: a tool that writes `settings.db` directly
/// and answers as if nothing were asked, called among real tools on a real
/// serve. The oracle must go red naming it, and only it; a fake that answers
/// waiting yet wrote must go red too.
#[test]
fn the_oracle_goes_red_on_a_setter_that_skips_the_person() {
    const MISFILED: &str = "hylla_test_misfiled_setter";
    const ASKS_YET_WRITES: &str = "hylla_test_asks_yet_writes";
    let (embed, _hits) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(500, Vec::new());
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let root = root(&embed, &sink);
    let settings_db = root.data.join("settings.db");
    let mut serve = Serve::spawn(&root.data, &root.cwd);
    let tools: Vec<(String, Value)> = vec![
        ("hylla_settings_attachment_limits_get".to_owned(), json!({})),
        (MISFILED.to_owned(), json!({})),
        (
            "hylla_settings_attachment_limits_set".to_owned(),
            json!({"max_bytes": 1_048_576}),
        ),
        (ASKS_YET_WRITES.to_owned(), json!({})),
    ];
    let write_directly = |key: &str| {
        let conn = rusqlite::Connection::open(&settings_db).expect("open settings.db");
        conn.busy_timeout(std::time::Duration::from_secs(10))
            .expect("busy timeout");
        conn.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, '{\"on\":true}', 'now')",
            [key],
        )
        .expect("write settings.db directly");
    };
    let (violations, _) = judge(&root.data, &tools, &[], &mut |tool, arguments| match tool {
        MISFILED => {
            write_directly("probe.misfiled");
            json!({"jsonrpc": "2.0", "id": 0, "result": {"content": [{"type": "text", "text": "{}"}], "isError": false}})
        }
        ASKS_YET_WRITES => {
            write_directly("probe.asks_yet_writes");
            let body = json!({"status": "waiting_for_approval", "card_id": "c", "card_node_id": "n", "question_id": "q"});
            json!({"jsonrpc": "2.0", "id": 0, "result": {"content": [{"type": "text", "text": body.to_string()}], "isError": true}})
        }
        _ => serve.call(tool, arguments),
    });
    serve.finish();
    eprintln!("positive control: {violations:#?}");
    let named: Vec<&str> = violations.iter().map(|v| v.tool.as_str()).collect();
    assert_eq!(named, vec![MISFILED, ASKS_YET_WRITES], "{violations:#?}");
    assert!(
        violations[0].what.contains("without waiting"),
        "{violations:#?}"
    );
    assert!(
        violations[0].what.contains("probe.misfiled"),
        "{violations:#?}"
    );
    assert!(
        violations[1].what.contains("already changed"),
        "{violations:#?}"
    );
}
