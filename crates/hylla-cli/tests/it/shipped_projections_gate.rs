//! Every lagom ceiling Hylla ships, projected for one spawn and served through the gate built
//! into `hylla` in front of a real `hylla serve`: in-slice reads answer, and every call outside
//! the slice is refused by the gate before the server sees it.
//!
//! The ceilings come from `shipped_lagom_policies()` and the tool surface from the served
//! `tools/list`, so a ceiling or a tool added later is covered without editing this file. The mint
//! is the runtime spawner's sequence (compile, materialize, mint, verify against the persisted
//! record); the gate and the server are the real binary, launched with an empty `PATH` so no
//! separately installed `lagom` can be what answers.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_harness::{
    CardScope, GateProgram, NodeScope, Policy, RouteScope, RunDir, SnapshotPin, SpawnScope,
    ToolDef, UpstreamCommand, compile_authority_overlay, kept_tools, load_mint,
    materialize_authority_upstream, mint_and_seed, verify_authority_pins, verify_narrows,
    verify_upstream_authority,
};
use hylla_mcp::AuthorityClass;
use hylla_model::{ArtifactRef, NodeId, Scope, Snapshot};
use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind};
use serde_json::{Value, json};

const ARTIFACT: &str = "github.com/hylla-io/shipped-projections-fixture";
const BRANCH: &str = "main";
const FUNCTION: &str = "projectedtarget";
const CARD: &str = "kc-projection-card";
const OTHER_CARD: &str = "kc-projection-other-card";
const COMMENT: &str = "kc-projection-comment";

/// The comment on [`CARD`], by its work id.
fn entry_id() -> String {
    format!("hylla.work@main/comment/{COMMENT}")
}
const AGENT: &str = "projection-agent";
const CALLER: &str = "projection-caller";
const SERVER_NAME: &str = "hylla";
/// The code lagom answers a refused call with, in the server-defined JSON-RPC range: distinct from
/// every error `hylla serve` itself raises, so a refusal cannot be mistaken for a server answer.
const LAGOM_REFUSAL: i64 = -32001;

/// The ingested function, by its path id.
fn node_id() -> String {
    format!("{ARTIFACT}@{BRANCH}/lib.rs/{FUNCTION}")
}

/// The first ingest of a fresh corpus commits ingest-count 1, a committed band boundary.
fn snapshot() -> i64 {
    Snapshot::committed(1).expect("band 1").value()
}

use crate::settings_rows;

/// A corpus holding one node and a work graph holding one card, under a temp data root.
struct Fixture {
    dir: tempfile::TempDir,
    /// The data root every server here opens.
    state: PathBuf,
}

impl Fixture {
    async fn new() -> Self {
        assert!(
            std::env::var_os("HYLLA_DATA_DIR").is_none(),
            "HYLLA_DATA_DIR must be unset for this test to be hermetic"
        );
        let dir = tempfile::tempdir().expect("tempdir");
        let state = dir.path().join("state");
        std::fs::create_dir_all(&state).expect("state dir");
        std::fs::create_dir_all(dir.path().join("home")).expect("home dir");
        // A live endpoint, so a read that embeds its query answers rather than failing on the
        // provider.
        let embed = hylla_test_support::fixture_server::spawn_echo_embeddings_server(
            hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM,
        );
        settings_rows::declare_embedding_at(&state, &format!("{embed}/v1"));

        // A real ingest, so reads that route a node's language see the nodes production writes.
        hylla_workflow::seed_shipped_defaults(
            &hylla_settings::SettingsDb::open(state.join("settings.db").to_str().expect("utf8"))
                .await
                .expect("open settings.db"),
        )
        .await
        .expect("seed the shipped defaults");
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).expect("create repo");
        hylla_test_support::fixtures::write_rust_crate(
            &repo,
            &format!("pub fn {FUNCTION}() -> u32 {{\n    7\n}}\n"),
        );
        // The gate is the subject, not the edges a language server finds.
        settings_rows::declare_no_language_server(&state).await;
        let out = settings_rows::command_without_login_shell(env!("CARGO_BIN_EXE_hylla"))
            .env("HYLLA_DATA_DIR", &state)
            .args(["ingest", "repo", repo.to_str().expect("utf8")])
            .args(["--mode", "embeddings", "--artifact-id", ARTIFACT])
            .args(["--type", "code", "--prompt-profile", "default"])
            .output()
            .expect("run hylla ingest");
        assert!(
            out.status.success(),
            "ingest failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        // Precondition: every pin below names the snapshot the function was committed at.
        let committed = hylla_storage_sqlite::SqliteStorage::open_local(&state.join("hylla.db"))
            .await
            .expect("reopen the corpus")
            .get_node(
                &Scope::Artifact(ArtifactRef::new(ARTIFACT, BRANCH).expect("ref")),
                &serde_json::from_value::<NodeId>(json!(node_id())).expect("node id"),
            )
            .await
            .expect("the ingested function");
        assert_eq!(
            committed.version.snapshot_start.0,
            snapshot(),
            "the ingest committed elsewhere"
        );

        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        let work = WorkGraph::open_at(
            &Utf8PathBuf::from_path_buf(state.join("work.db")).expect("utf8"),
            &cascade,
        )
        .await
        .expect("open work graph");
        // A second card, so a pinned agent naming one it does not own names one that exists.
        for key in [CARD, OTHER_CARD] {
            work.create(
                NewWorkNode {
                    kind: WorkNodeKind::Card,
                    key: key.to_owned(),
                    author: Author::new("developer").expect("author"),
                    body: "prove every projection".to_owned(),
                    to: Vec::new(),
                },
                &[],
            )
            .await
            .expect("card");
        }
        // An entry on the pinned card, so a kept entry read has one to answer with.
        let card = work.id_for(WorkNodeKind::Card, CARD).expect("card id");
        let comment = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: COMMENT.to_owned(),
                    author: Author::new("developer").expect("author"),
                    body: "an entry to read alone".to_owned(),
                    to: Vec::new(),
                },
                &[(WorkEdgeKind::On, card)],
            )
            .await
            .expect("comment");
        assert_eq!(comment.id.to_string(), entry_id(), "work ids changed shape");
        Self { dir, state }
    }

    fn path(&self, leaf: &str) -> PathBuf {
        self.dir.path().join(leaf)
    }

    /// `hylla serve` as every route names it: this binary, no authority flags. The root it
    /// serves comes from the environment it is started in.
    fn serve(&self) -> UpstreamCommand {
        UpstreamCommand {
            command: env!("CARGO_BIN_EXE_hylla").to_owned(),
            args: vec!["serve".to_owned()],
            env: Vec::new(),
        }
    }

    /// [`Self::serve`] as the probe starts it, from an empty environment naming only the root.
    fn probed(&self) -> UpstreamCommand {
        UpstreamCommand {
            env: vec![(
                "HYLLA_DATA_DIR".to_owned(),
                self.state.to_str().expect("utf8").to_owned(),
            )],
            ..self.serve()
        }
    }

    /// Mints `ceiling` for one spawn the way the runtime spawner does, and returns the printed
    /// `mcpServers` entry and the persisted record.
    ///
    /// The scope binds a card or a node only when a kept tool declares one, because the compiler
    /// refuses an unbound card tool and a node no kept tool can carry. A ceiling keeping an
    /// orchestrator-only tool is served unbound, the only serve that answers that class.
    async fn mint(
        &self,
        name: &str,
        ceiling: &Policy,
        tools: &[ToolDef],
    ) -> Result<(Value, Value), String> {
        let kept = kept_tools(tools, ceiling);
        let declares = |arg: &str| {
            tools
                .iter()
                .filter(|t| kept.contains(&t.name))
                .any(|t| t.input_schema["properties"].get(arg).is_some())
        };
        let scope = SpawnScope {
            workflow_id: format!("projection-{name}"),
            artifact_id: ARTIFACT.to_owned(),
            branch: BRANCH.to_owned(),
            snapshot: SnapshotPin::Concrete(snapshot()),
            card: (declares("card_id") || declares("agent_id")).then(|| CardScope {
                card_id: CARD.to_owned(),
                agent_id: AGENT.to_owned(),
            }),
            node: declares("node_id").then(|| NodeScope {
                node_id: node_id(),
                caller_id: CALLER.to_owned(),
            }),
            route: (declares("spawn_agent_type") || declares("spawn_model")).then(|| RouteScope {
                agent_type: format!("projection-{name}"),
                model: "projection-model".to_owned(),
            }),
        };
        let unbound = kept.iter().any(|tool| {
            hylla_mcp::registry::find(tool).is_some_and(|spec| spec.authority == AuthorityClass::Sm)
        });
        let upstream = self.serve();
        let compiled = compile_authority_overlay(&scope, ceiling, tools)
            .map_err(|e| format!("compile: {e}"))?;
        let served = if unbound {
            upstream.clone()
        } else {
            materialize_authority_upstream(&scope, &upstream, None)
                .map_err(|e| format!("materialize: {e}"))?
        };
        let runs = Utf8PathBuf::from_path_buf(self.path("runs")).expect("utf8");
        let run = RunDir::new(&runs, format!("projection-{name}"))
            .seed()
            .await
            .map_err(|e| format!("seed the run dir: {e}"))?;
        let gate = mint_and_seed(
            &run,
            format!("projection-{name}"),
            ceiling,
            Some(&compiled.overlay),
            served,
            SERVER_NAME,
            &GateProgram::new(env!("CARGO_BIN_EXE_hylla")).expect("gate program"),
        )
        .await
        .map_err(|e| format!("mint: {e}"))?;
        let persisted = load_mint(&gate.record_path)
            .await
            .map_err(|e| format!("load: {e}"))?;
        verify_narrows(tools, ceiling, &persisted.resolved.policy)
            .map_err(|e| format!("narrows: {e}"))?;
        verify_authority_pins(&scope, ceiling, tools, &persisted)
            .map_err(|e| format!("pins: {e}"))?;
        if !unbound {
            verify_upstream_authority(&scope, &upstream, None, &persisted)
                .map_err(|e| format!("upstream: {e}"))?;
        }
        // Kept: the gate reads the record after this function returns.
        let _ = run.into_kept();
        let record: Value = serde_json::from_slice(
            &std::fs::read(gate.record_path.as_std_path())
                .map_err(|e| format!("read record: {e}"))?,
        )
        .map_err(|e| format!("record JSON: {e}"))?;
        Ok((gate.mcp_seed["mcpServers"][SERVER_NAME].clone(), record))
    }
}

/// One session through a minted entry, driven in lock-step.
struct Gated {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    stdout: BufReader<std::process::ChildStdout>,
    stderr: PathBuf,
    next_id: i64,
}

impl Drop for Gated {
    fn drop(&mut self) {
        drop(self.stdin.take());
        // Reaped so no gate or server outlives the test; its status carries nothing asserted.
        let _ = self.child.wait();
    }
}

impl Gated {
    /// Launches `entry` exactly as a harness would, with an EMPTY `PATH` and `HOME` in the
    /// sandbox, so nothing named `lagom` resolves and no real cache is touched.
    fn start(entry: &Value, sandbox: &Path, name: &str) -> Result<Self, String> {
        let args: Vec<&str> = entry["args"]
            .as_array()
            .ok_or_else(|| format!("entry has no args: {entry}"))?
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let no_path = sandbox.join("no-path");
        std::fs::create_dir_all(&no_path).expect("empty PATH dir");
        let stderr = sandbox.join(format!("gate-{name}.stderr"));
        let program = entry["command"].as_str().ok_or("entry has no command")?;
        let mut child = settings_rows::command_without_login_shell(program)
            .args(args)
            .env("PATH", &no_path)
            .env("HOME", sandbox.join("home"))
            // The harness names the root its session serves, as `hylla policy mint` prints it.
            .env("HYLLA_DATA_DIR", sandbox.join("state"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(std::fs::File::create(&stderr).expect("stderr file"))
            .spawn()
            .map_err(|e| format!("spawn the entry: {e}"))?;
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().expect("stdout"));
        let mut session = Self {
            child,
            stdin,
            stdout,
            stderr,
            next_id: 1,
        };
        session.request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "shipped-projections-test", "version": "0.1.0"},
            }),
        )?;
        session.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        Ok(session)
    }

    fn send(&mut self, message: &Value) {
        let stdin = self.stdin.as_mut().expect("stdin open");
        writeln!(stdin, "{message}").expect("write");
        stdin.flush().expect("flush");
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let mut line = String::new();
        loop {
            line.clear();
            let read = self.stdout.read_line(&mut line).expect("read");
            if read == 0 {
                return Err(format!(
                    "the gate closed stdout before answering {method}: {}",
                    std::fs::read_to_string(&self.stderr).unwrap_or_default()
                ));
            }
            if let Ok(value) = serde_json::from_str::<Value>(line.trim())
                && value.get("id") == Some(&json!(id))
            {
                return Ok(value);
            }
        }
    }

    fn call(&mut self, name: &str, arguments: Value) -> Result<Value, String> {
        self.request("tools/call", json!({"name": name, "arguments": arguments}))
    }
}

fn is_lagom_refusal(answer: &Value) -> bool {
    answer["error"]["code"] == json!(LAGOM_REFUSAL)
        && answer["error"]["message"]
            .as_str()
            .is_some_and(|m| m.starts_with("rejected by lagom"))
}

/// A value for each argument a read may take, keyed by argument NAME so a new read tool whose
/// arguments are already known is covered unedited, and one requiring an unknown argument fails
/// loud.
fn fixture_arg(arg: &str, skills: &[String]) -> Option<Value> {
    Some(match arg {
        "id" | "node_id" | "start" | "from" | "to" => json!(node_id()),
        "seeds" => json!([node_id()]),
        "query" => json!(FUNCTION),
        "keyword" => json!({ "text": FUNCTION }),
        "import_name" => json!("std"),
        "limit" => json!(5),
        "max_hops" => json!(1),
        "card_id" | "card_key" => json!(CARD),
        "entry_id" => json!(entry_id()),
        "skill_name" => json!(skills.first()?),
        _ => return None,
    })
}

/// Arguments for `tool` from the schema the GATE advertises: every property the projection still
/// shows that has a fixture value, and nothing it hid. Optional ones are filled too, because a
/// read may demand one of several optional arguments.
fn read_arguments(tool: &Value, skills: &[String]) -> Result<Value, String> {
    let name = tool["name"].as_str().unwrap_or_default();
    let schema = &tool["inputSchema"];
    let mut arguments = serde_json::Map::new();
    for arg in schema["properties"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, _)| k)
    {
        if let Some(value) = fixture_arg(arg, skills) {
            arguments.insert(arg.clone(), value);
        }
    }
    for arg in schema["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !arguments.contains_key(arg) {
            return Err(format!("{name}: no fixture value for required `{arg}`"));
        }
    }
    Ok(Value::Object(arguments))
}

/// What an agent must read wherever a board write takes links: how to write one, that a file link
/// attaches the file pinned to the commit HEAD is at, who is asked before it is shown, that a tag
/// sends nothing, and that a card may link itself. Which read gives that key is [`SELF_LINK_READ`]'s
/// to say, per ceiling.
const LINK_DOC: [&str; 6] = [
    "[label](./ref/<key>)",
    "attaches the file",
    "pinned to the commit HEAD is at",
    "whoever opens it in Hylla is asked first whether they trust the file",
    "sends nothing",
    "a card may link itself",
];

/// The read a ceiling keeps that gives a card's key, and the phrase its link text must use to
/// name it, in order of preference: a card-pinned agent has no `hylla_board_get`, so naming a
/// read the ceiling drops sends an agent to a tool it cannot call.
const SELF_LINK_READ: [(&str, &str); 2] = [
    ("hylla_card_get", "the card_id hylla_card_get returns"),
    ("hylla_board_get", "the card_id hylla_board_get returns"),
];

/// What the listed `hylla_card_get` must say, so a card-pinned agent learns the key a link to its
/// own card names.
const CARD_GET_DOC: &str = "card_id is your own card's key";

/// Each ceiling keeping `hylla_card_get` lists it saying its reply's `card_id` is the agent's own
/// card's key. Each ceiling checked is noted in `checked`.
fn check_card_get_doc(
    name: &str,
    offered: &BTreeMap<String, Value>,
    checked: &mut BTreeSet<String>,
    fail: &mut impl FnMut(String),
) {
    let Some(listed) = offered.get("hylla_card_get") else {
        return;
    };
    checked.insert(name.to_owned());
    let description = listed["description"].as_str().unwrap_or_default();
    if !description.contains(CARD_GET_DOC) {
        fail(format!(
            "hylla_card_get's description does not say {CARD_GET_DOC:?}: {description}"
        ));
    }
}

/// Every node in `work.db` a board write could add, by id: what "nothing was written" is checked
/// against, on every card at once.
async fn written_nodes(fixture: &Fixture) -> BTreeSet<String> {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
    let work = WorkGraph::open_at(
        &Utf8PathBuf::from_path_buf(fixture.state.join("work.db")).expect("utf8"),
        &cascade,
    )
    .await
    .expect("open work graph");
    let mut ids = BTreeSet::new();
    for kind in [
        WorkNodeKind::Card,
        WorkNodeKind::Comment,
        WorkNodeKind::Question,
        WorkNodeKind::Answer,
        WorkNodeKind::Outcome,
        WorkNodeKind::Attachment,
    ] {
        for node in work.nodes_of(kind).await.expect("read work nodes") {
            ids.insert(node.id.as_str().to_owned());
        }
    }
    ids
}

/// Every call a card-pinned agent might make with an argument only the orchestrator may give: it
/// is refused, and `work.db` holds the same nodes after as before, on every card, and the pinned
/// card reads the same, so nothing was written.
async fn check_pinned_refusals(
    fixture: &Fixture,
    session: &mut Gated,
    fail: &mut impl FnMut(String),
) {
    let read = |session: &mut Gated| -> Result<Value, String> {
        let answer = session.call("hylla_card_get", json!({"include_threads": true}))?;
        let card = answer["result"]["structuredContent"].clone();
        if card.is_object() {
            Ok(card)
        } else {
            Err(format!("the pinned card read failed: {answer}"))
        }
    };
    let before = match read(session) {
        Ok(card) => card,
        Err(e) => return fail(e),
    };
    let nodes_before = written_nodes(fixture).await;
    if nodes_before.len() < 2 {
        return fail(format!(
            "precondition: two cards, the pinned one and another: {nodes_before:?}"
        ));
    }
    // `to` names developer, a recipient the server always knows, so only the orchestrator-only
    // recipients guard can refuse it; a session name nobody binds would be refused as unknown.
    // The `hylla_card_ask` cases are refused by deserialization alone: its input declares neither
    // `card_key` nor `to`, so no guard of the server's own is reached by them.
    let calls = [
        (
            "hylla_card_comment",
            json!({ "body": "x", "to": ["developer"] }),
        ),
        (
            "hylla_card_comment",
            json!({ "body": "x", "escalate": true }),
        ),
        (
            "hylla_card_comment",
            json!({ "body": "x", "card_key": OTHER_CARD }),
        ),
        (
            "hylla_card_outcome",
            json!({ "body": "x", "card_key": OTHER_CARD }),
        ),
        (
            "hylla_card_ask",
            json!({ "body": "x", "card_key": OTHER_CARD }),
        ),
        (
            "hylla_card_ask",
            json!({ "body": "x", "to": ["developer"] }),
        ),
    ];
    for (tool, arguments) in calls {
        match session.call(tool, arguments.clone()) {
            Ok(answer)
                if answer.get("error").is_some() || answer["result"]["isError"] == json!(true) => {}
            Ok(answer) => fail(format!(
                "a pinned agent's {tool}({arguments}) was accepted: {answer}"
            )),
            Err(e) => fail(format!("{tool}: {e}")),
        }
    }
    match read(session) {
        Ok(after) if after == before => {}
        Ok(after) => fail(format!(
            "a refused call changed the card:\nbefore {before}\nafter {after}"
        )),
        Err(e) => fail(e),
    }
    let nodes_after = written_nodes(fixture).await;
    if nodes_after != nodes_before {
        fail(format!(
            "a refused call wrote to work.db: {:?}",
            nodes_after.difference(&nodes_before).collect::<Vec<_>>()
        ));
    }
}

/// The description of every `links` argument anywhere in `schema`, batch items included; one with
/// none is an empty one, so it fails every check.
fn links_descriptions(schema: &Value, out: &mut Vec<String>) {
    match schema {
        Value::Object(map) => {
            if let Some(links) = map.get("properties").and_then(|p| p.get("links")) {
                out.push(links["description"].as_str().unwrap_or_default().to_owned());
            }
            for value in map.values() {
                links_descriptions(value, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                links_descriptions(item, out);
            }
        }
        _ => {}
    }
}

/// Each kept tool the server's own schema says takes `links`, checked as the gate lists it: its
/// description and every `links` argument's description teach linking, naming the key of a card
/// by a read the ceiling keeps, and the description, which the ceiling writes, names no card read
/// it drops. Each tool checked is noted in `checked` as `(ceiling, tool)`.
fn check_link_docs(
    name: &str,
    tools: &[ToolDef],
    offered: &BTreeMap<String, Value>,
    checked: &mut BTreeSet<(String, String)>,
    fail: &mut impl FnMut(String),
) {
    let self_link = SELF_LINK_READ
        .into_iter()
        .find(|(read, _)| offered.contains_key(*read));
    for tool in tools {
        let mut served = Vec::new();
        links_descriptions(&tool.input_schema, &mut served);
        let Some(listed) = offered.get(&tool.name) else {
            continue;
        };
        if served.is_empty() {
            continue;
        }
        checked.insert((name.to_owned(), tool.name.clone()));
        let description = listed["description"].as_str().unwrap_or_default();
        let mut arguments = Vec::new();
        links_descriptions(&listed["inputSchema"], &mut arguments);
        if arguments.is_empty() {
            fail(format!(
                "{} takes links but the gate lists no links argument",
                tool.name
            ));
        }
        let Some((_, by_read)) = self_link else {
            fail(format!(
                "{} takes links but the ceiling keeps no read giving a card's key",
                tool.name
            ));
            continue;
        };
        for (read, _) in SELF_LINK_READ {
            if !offered.contains_key(read) && description.contains(read) {
                fail(format!(
                    "{}'s description names {read}, which the ceiling drops: {description}",
                    tool.name
                ));
            }
        }
        for said in LINK_DOC.into_iter().chain([by_read]) {
            if !description.contains(said) {
                fail(format!(
                    "{}'s description does not say {said:?}: {description}",
                    tool.name
                ));
            }
            if let Some(arg) = arguments.iter().find(|arg| !arg.contains(said)) {
                fail(format!(
                    "{}'s links argument does not say {said:?}: {arg:?}",
                    tool.name
                ));
            }
        }
    }
}

/// Proves one shipped ceiling; every failure is returned, each naming the ceiling.
async fn prove(
    fixture: &Fixture,
    name: &str,
    ceiling: &Policy,
    tools: &[ToolDef],
    link_docs: &mut BTreeSet<(String, String)>,
    card_get_docs: &mut BTreeSet<String>,
) -> Vec<String> {
    let mut failures = Vec::new();
    let mut fail = |what: String| failures.push(format!("[{name}] {what}"));
    let (entry, record) = match fixture.mint(name, ceiling, tools).await {
        Ok(minted) => minted,
        Err(e) => {
            fail(format!("the mint refused: {e}"));
            return failures;
        }
    };
    let mut session = match Gated::start(&entry, fixture.dir.path(), name) {
        Ok(session) => session,
        Err(e) => {
            fail(e);
            return failures;
        }
    };
    let kept = kept_tools(tools, ceiling);

    let listed = match session.request("tools/list", json!({})) {
        Ok(listed) => listed,
        Err(e) => {
            fail(e);
            return failures;
        }
    };
    let offered: BTreeMap<String, Value> = listed["result"]["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| (t["name"].as_str().unwrap_or_default().to_owned(), t.clone()))
        .collect();
    let offered_names: BTreeSet<String> = offered.keys().cloned().collect();
    if offered_names != kept {
        fail(format!(
            "the gate offers {offered_names:?}, the ceiling keeps {kept:?}"
        ));
    }
    if kept.is_empty() {
        fail("the ceiling keeps nothing the server serves".to_owned());
    }
    check_link_docs(name, tools, &offered, link_docs, &mut fail);
    check_card_get_doc(name, &offered, card_get_docs, &mut fail);
    if name == "workflow-step" {
        check_pinned_refusals(fixture, &mut session, &mut fail).await;
    }
    // The listing a card-pinned agent reads, kept for a probe that drives one by hand.
    if let Some(out) = std::env::var_os("HYLLA_TEST_SEALED_LISTING_OUT")
        && name == "workflow-step"
    {
        std::fs::write(
            out,
            serde_json::to_string_pretty(&listed).expect("a listing serializes"),
        )
        .expect("write the sealed listing");
    }
    if let Some(call) = std::env::var_os("HYLLA_TEST_PINNED_CALL")
        && name == "workflow-step"
    {
        probe_pinned_call(&mut session, Path::new(&call));
    }

    // In slice: every kept READ answers. `hylla_skill_list` first, since `hylla_skill_run`
    // names a skill it lists.
    let mut reads: Vec<&String> = kept
        .iter()
        .filter(|tool| hylla_mcp::registry::find(tool).is_some_and(|spec| !spec.mutating))
        .collect();
    reads.sort_by_key(|tool| tool.as_str() != "hylla_skill_list");
    let mut skills: Vec<String> = Vec::new();
    for tool in reads {
        let Some(advertised) = offered.get(tool) else {
            continue;
        };
        let arguments = match read_arguments(advertised, &skills) {
            Ok(arguments) => arguments,
            Err(e) => {
                fail(e);
                continue;
            }
        };
        match session.call(tool, arguments.clone()) {
            Ok(answer)
                if answer.get("error").is_none() && answer["result"]["isError"] != json!(true) =>
            {
                if tool == "hylla_skill_list" {
                    skills = answer["result"]["structuredContent"]["skills"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|s| s["name"].as_str().map(str::to_owned))
                        .collect();
                }
            }
            Ok(answer) if tool == "hylla_board_pending" || tool == "hylla_board_next" => {
                if answer["error"]["data"]["hylla_error"] != "board-channel-off" {
                    fail(format!(
                        "channel-only read {tool} returned unexpected refusal: {answer}"
                    ));
                }
            }
            // This harness's serve is not an agent Hylla started, so the tool's own check
            // refuses after the gate let it through.
            Ok(answer) if tool == "hylla_terminal_list" => {
                if answer["error"]["data"]["hylla_error"] != "terminal-not-allowed" {
                    fail(format!(
                        "terminal read {tool} returned unexpected refusal: {answer}"
                    ));
                }
            }
            Ok(answer) => fail(format!(
                "in-slice read {tool}({arguments}) did not answer: {answer}"
            )),
            Err(e) => fail(format!("{tool}: {e}")),
        }
    }

    // Out of slice: every tool the server serves and the ceiling does not keep.
    for tool in tools.iter().filter(|t| !kept.contains(&t.name)) {
        match session.call(&tool.name, json!({})) {
            Ok(answer) if is_lagom_refusal(&answer) && answer.to_string().contains(&tool.name) => {}
            Ok(answer) => fail(format!(
                "out-of-slice {} was not refused by the gate: {answer}",
                tool.name
            )),
            Err(e) => fail(format!("{}: {e}", tool.name)),
        }
    }

    // Out of slice: every argument the projection forbids, on the kept tool that forbids it.
    let policy_tools = record["resolved"]["policy"]["tools"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    for (tool, rule) in &policy_tools {
        if !kept.contains(tool) {
            continue;
        }
        for (arg, arg_rule) in rule["args"].as_object().into_iter().flatten() {
            if arg_rule != "forbid" {
                continue;
            }
            match session.call(tool, json!({ arg: "snapshot:1" })) {
                Ok(answer)
                    if is_lagom_refusal(&answer) && answer.to_string().contains(arg.as_str()) => {}
                Ok(answer) => fail(format!("{tool} forwarded forbidden `{arg}`: {answer}")),
                Err(e) => fail(format!("{tool}: {e}")),
            }
        }
    }
    failures
}

/// Sends the `{"name", "arguments"}` held in `call`, or each of an array of them, as the
/// card-pinned agent, then prints each answer and every item on the pinned card with its links and
/// attachments, each attachment with its pin, read back through the same sealed session. A probe
/// drives writes by hand this way, through the seal the runtime spawner mints for a workflow step,
/// against this test's fresh data root.
fn probe_pinned_call(session: &mut Gated, call: &Path) {
    let call: Value = serde_json::from_slice(&std::fs::read(call).expect("read the probe call"))
        .expect("the probe call is JSON");
    // An array is several calls in one session, so a probe can read before it writes.
    let calls = match call {
        Value::Array(calls) => calls,
        one => vec![one],
    };
    for call in calls {
        let answer = session
            .request("tools/call", call)
            .expect("the probe call answers");
        println!(
            "response:\n{}",
            serde_json::to_string_pretty(&answer).expect("JSON")
        );
    }
    let read = session
        .call("hylla_card_get", json!({"include_threads": true}))
        .expect("the pinned card reads");
    let card = &read["result"]["structuredContent"];
    assert!(card.is_object(), "the pinned card read failed: {read}");
    let mut items = vec![("card", card)];
    for (kind, list) in [("comment", "comments"), ("outcome", "outcomes")] {
        let entries = card[list].as_array().into_iter().flatten();
        items.extend(entries.map(|i| (kind, i)));
    }
    for question in card["questions"].as_array().into_iter().flatten() {
        items.push(("question", question));
        let answers = question["answers"].as_array().into_iter().flatten();
        items.extend(answers.map(|a| ("answer", a)));
    }
    println!("stored links:");
    for (kind, item) in items {
        let shown = json!({
            "item": kind,
            "node_id": item["node_id"],
            "links": item.get("links").cloned().unwrap_or_else(|| json!([])),
            "attachments": item.get("attachments").cloned().unwrap_or_else(|| json!([])),
        });
        println!("{}", serde_json::to_string_pretty(&shown).expect("JSON"));
    }
}

/// THE ORACLE: for every shipped ceiling, the gate offers exactly its slice, answers every read in
/// it, and refuses every tool and forbidden argument outside it.
#[tokio::test(flavor = "multi_thread")]
async fn every_shipped_projection_holds_through_the_built_in_gate() {
    let fixture = Fixture::new().await;
    let tools = hylla_runtime::upstream::probe_upstream_tools(
        &fixture.probed(),
        fixture.dir.path(),
        Duration::from_secs(60),
    )
    .expect("probe the served tools/list");
    assert!(!tools.is_empty(), "the server serves no tools");

    let shipped = hylla_settings::shipped_lagom_policies().expect("shipped ceilings");
    assert!(
        !shipped.is_empty(),
        "no ceiling ships, so nothing is proved"
    );
    let mut failures = Vec::new();
    let mut link_docs = BTreeSet::new();
    let mut card_get_docs = BTreeSet::new();
    for ceiling in &shipped {
        failures.extend(
            prove(
                &fixture,
                &ceiling.name,
                &ceiling.policy,
                &tools,
                &mut link_docs,
                &mut card_get_docs,
            )
            .await,
        );
    }
    assert!(
        card_get_docs.contains("workflow-step"),
        "workflow-step keeps hylla_card_get, yet it was not checked: {card_get_docs:?}"
    );
    // The population, so a range that matched nothing cannot pass: every shipped ceiling that
    // keeps a board write taking links.
    for (ceiling, tool) in [
        ("workflow-step", "hylla_card_comment"),
        ("workflow-step", "hylla_card_ask"),
        ("workflow-step", "hylla_card_outcome"),
        ("orchestrator", "hylla_card_edit"),
    ] {
        assert!(
            link_docs.contains(&(ceiling.to_owned(), tool.to_owned())),
            "{ceiling} keeps {tool}, which takes links, yet it was not checked: {link_docs:?}"
        );
    }
    let names: Vec<&str> = shipped.iter().map(|c| c.name.as_str()).collect();
    assert!(
        failures.is_empty(),
        "{} of {} shipped projections failed ({names:?}):\n{}",
        failures
            .iter()
            .filter_map(|f| f.split(']').next())
            .collect::<BTreeSet<_>>()
            .len(),
        shipped.len(),
        failures.join("\n")
    );
}
