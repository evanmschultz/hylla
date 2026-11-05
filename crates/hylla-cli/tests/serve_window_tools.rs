//! Proposed wire contract: edge history returns `versions` of flat full edge rows;
//! changes returns `events` with `entity`, `event`, `snapshot` and a full `row`.
//! Both report `truncated: false` only after exhaustion. Nav adds row UUID/windows
//! only when `include_windows: true`; its default projection stays unchanged.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};

use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, Scope, Snapshot, SnapshotWindow,
};
use hylla_storage::SnapshotVersion;
use hylla_storage_sqlite::SqliteStorage;
use hylla_test_support::fixtures::{make_changeset, make_node};
use serde_json::{Value, json};

mod common;
mod settings_rows;

const ARTIFACT: &str = "github.com/hylla-io/window-tools-fixture";
const MANY: i64 = 1103;

fn snap(ordinal: i64) -> Snapshot {
    Snapshot::committed(ordinal).unwrap()
}

fn window(start: i64, end: Option<i64>) -> SnapshotWindow {
    let open = SnapshotWindow::open(Snapshot::new(start));
    end.map_or(open.clone(), |end| open.close(Snapshot::new(end)).unwrap())
}

fn node(artifact: &ArtifactRef, name: &str, start: i64, end: Option<i64>) -> Node {
    let mut node = make_node(artifact, name, start);
    node.core.content = Some(format!(
        "{name}@{start}: {}",
        "historical payload λ\n".repeat(256)
    ));
    node.version = window(start, end);
    node
}

fn edge(artifact: &ArtifactRef, from: &Node, to: &Node, start: i64, end: Option<i64>) -> Edge {
    Edge {
        from: from.core.id.clone(),
        to: to.core.id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("calls".into()),
        scope: Scope::Artifact(artifact.clone()),
        algo_provenance: format!("window-fixture-{start}@0.0.1").into(),
        confidence: 0.75,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: window(start, end),
    }
}

struct Fixture {
    _root: tempfile::TempDir,
    data: PathBuf,
    from: String,
    to: String,
    nodes: Vec<Value>,
    edges: Vec<Value>,
}

// SQL reads only the owned fixture. Expectations use seeded payloads/windows;
// the adapter-generated UUID is the only value taken from physical rows.
fn persisted_uuid(db: &Path, table: &str, id: &str, to: Option<&str>, start: i64) -> String {
    let conn =
        rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("read owned fixture identities");
    if table == "nodes" {
        conn.query_row("SELECT uuid FROM nodes WHERE artifact_id=?1 AND branch='main' AND node_id=?2 AND version_start=?3",
            rusqlite::params![ARTIFACT, id, start], |row| row.get(0)).expect("persisted node UUID")
    } else {
        conn.query_row("SELECT uuid FROM edges WHERE artifact_id=?1 AND branch='main' AND from_id=?2 AND to_id=?3 AND edge_family='depends_on' AND relation_kind='calls' AND version_start=?4",
            rusqlite::params![ARTIFACT, id, to.unwrap(), start], |row| row.get(0)).expect("persisted edge UUID")
    }
}

fn node_row(db: &Path, node: &Node) -> Value {
    json!({"id": node.core.id.to_string(),
        "uuid": persisted_uuid(db, "nodes", node.core.id.as_str(), None, node.version.version_start.value()),
        "content": node.core.content, "version_start": node.version.version_start.value(),
        "version_end": node.version.version_end.map(|s| s.value())})
}

fn edge_row(db: &Path, edge: &Edge) -> Value {
    json!({"from": edge.from.to_string(), "to": edge.to.to_string(),
        "uuid": persisted_uuid(db, "edges", edge.from.as_str(), Some(edge.to.as_str()), edge.version.version_start.value()),
        "edge_family": "depends_on", "relation_kind": "calls", "scope": edge.scope,
        "algo_provenance": edge.algo_provenance, "confidence": edge.confidence,
        "confidence_tier": edge.confidence_tier, "veracity": edge.veracity,
        "version_start": edge.version.version_start.value(),
        "version_end": edge.version.version_end.map(|s| s.value())})
}

fn fixture(history: bool) -> Fixture {
    let root = tempfile::tempdir().expect("owned corpus root");
    let db = root.path().join("corpus.db");
    let data = root.path().join("state");
    let (nodes, edges) = tokio::runtime::Runtime::new().unwrap().block_on(async {
        let storage = SqliteStorage::open_local(&db)
            .await
            .expect("real file adapter");
        storage.ensure_schema().await.expect("schema");
        let artifact = ArtifactRef::new(ARTIFACT, "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let from = node(&artifact, "source", 7, None);
        let to = node(&artifact, "target", 7, None);
        let mut nodes = vec![from.clone(), to.clone()];
        let mut edges = Vec::new();
        storage
            .apply(make_changeset(scope.clone(), nodes.clone()))
            .await
            .expect("legacy raw endpoints");
        if history {
            let starts = std::iter::once(7)
                .chain((1..=MANY).map(|n| snap(n).value()))
                .collect::<Vec<_>>();
            for (index, start) in starts.iter().copied().enumerate() {
                let row = edge(&artifact, &from, &to, start, starts.get(index + 1).copied());
                let mut batch = make_changeset(scope.clone(), vec![]);
                batch.edges.push(row.clone());
                storage
                    .apply(batch)
                    .await
                    .expect("supported preclosed or open edge apply");
                edges.push(row);
            }
            // Each exact-key dimension has a neighbouring decoy.
            let other = node(&artifact, "target-suffix", 7, None);
            storage
                .apply(make_changeset(scope.clone(), vec![other.clone()]))
                .await
                .unwrap();
            let mut decoys = vec![
                edge(&artifact, &from, &other, 7, None),
                edge(&artifact, &to, &from, 7, None),
            ];
            let mut relation = edge(&artifact, &from, &to, 7, None);
            relation.relation_kind = Some("imports".into());
            decoys.push(relation);
            let mut family = edge(&artifact, &from, &to, 7, None);
            family.edge_family = EdgeFamily::Contains;
            family.relation_kind = None;
            decoys.push(family);
            let mut batch = make_changeset(scope.clone(), vec![]);
            batch.edges = decoys;
            storage.apply(batch).await.expect("exact identity decoys");
        } else {
            // Same identity replacement, transient life, deletion-only, upper
            // boundary opening and a future opening distinguish events from diffs.
            for (name, start, end) in [
                ("replaced", 1, Some(2)),
                ("replaced", 2, None),
                ("transient", 2, Some(3)),
                ("deleted", 1, Some(3)),
                ("upper", 3, None),
                ("future", 4, None),
            ] {
                let row = node(
                    &artifact,
                    name,
                    snap(start).value(),
                    end.map(|n| snap(n).value()),
                );
                storage
                    .apply(make_changeset(scope.clone(), vec![row.clone()]))
                    .await
                    .expect("real node window producer");
                nodes.push(row);
            }
            for (start, end) in [(1, Some(2)), (2, Some(3)), (3, None)] {
                let row = edge(
                    &artifact,
                    &from,
                    &to,
                    snap(start).value(),
                    end.map(|n| snap(n).value()),
                );
                let mut batch = make_changeset(scope.clone(), vec![]);
                batch.edges.push(row.clone());
                storage.apply(batch).await.expect("real edge windows");
                edges.push(row);
            }
            for (start, end) in [(1, Some(3)), (4, None)] {
                let row = edge(
                    &artifact,
                    &to,
                    &from,
                    snap(start).value(),
                    end.map(|n| snap(n).value()),
                );
                let mut batch = make_changeset(scope.clone(), vec![]);
                batch.edges.push(row.clone());
                storage
                    .apply(batch)
                    .await
                    .expect("deletion-only edge and future edge decoy");
                edges.push(row);
            }
        }
        let branch = ArtifactRef::new(ARTIFACT, "dev").unwrap();
        let a = node(&branch, "source", snap(2).value(), None);
        let b = node(&branch, "target", snap(2).value(), None);
        let mut batch = make_changeset(Scope::Artifact(branch.clone()), vec![a.clone(), b.clone()]);
        batch
            .edges
            .push(edge(&branch, &a, &b, snap(2).value(), None));
        storage.apply(batch).await.expect("other branch canaries");
        let other_artifact =
            ArtifactRef::new("github.com/hylla-io/window-tools-other", "main").unwrap();
        let mut scoped_edge = edge(&artifact, &from, &to, snap(2).value(), None);
        scoped_edge.scope = Scope::Artifact(other_artifact.clone());
        let mut batch = make_changeset(Scope::Artifact(other_artifact), vec![]);
        batch.edges.push(scoped_edge);
        storage
            .apply(batch)
            .await
            .expect("other artifact scope with identical edge key");
        for ordinal in 1..=if history { MANY } else { 4 } {
            storage
                .record_snapshot_version(
                    &artifact,
                    &SnapshotVersion {
                        snapshot: snap(ordinal),
                        version: None,
                        label: None,
                        git_hash: Some(format!("{ordinal:040x}")),
                    },
                )
                .await
                .expect("persist resolvable pin provenance");
        }
        (nodes, edges)
    });
    let from = nodes[0].core.id.to_string();
    let to = nodes[1].core.id.to_string();
    let nodes = nodes.iter().map(|node| node_row(&db, node)).collect();
    let edges = edges.iter().map(|edge| edge_row(&db, edge)).collect();
    settings_rows::declare_serve(
        &data,
        db.to_str().unwrap(),
        settings_rows::UNREACHABLE_EMBED_BASE_URL,
    );
    Fixture {
        _root: root,
        data,
        from,
        to,
        nodes,
        edges,
    }
}

struct Serve {
    child: Child,
    stdin: Option<ChildStdin>,
    io: Option<common::ServeIo>,
    id: i64,
}

impl Serve {
    fn open(data: &Path, pin: Option<&str>) -> Self {
        let mut command = settings_rows::hylla(data);
        command.arg("serve");
        if let Some(pin) = pin {
            command.args([
                "--artifact-id",
                ARTIFACT,
                "--branch",
                "main",
                "--version-pin",
                pin,
            ]);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("real stdio binary");
        let stdin = child.stdin.take().unwrap();
        let io = common::ServeIo::attach(&mut child);
        let mut serve = Self {
            child,
            stdin: Some(stdin),
            io: Some(io),
            id: 0,
        };
        let response = serve.request(
            "initialize",
            json!({"protocolVersion": "2025-11-25",
            "capabilities": {}, "clientInfo": {"name": "window-tools-test", "version": "0.1.0"}}),
        );
        assert!(response.get("error").is_none(), "initialize: {response}");
        common::send_line(
            serve.stdin.as_mut().unwrap(),
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        );
        serve
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        common::send_line(
            self.stdin.as_mut().unwrap(),
            &json!({"jsonrpc": "2.0", "id": self.id,
            "method": method, "params": params}),
        );
        loop {
            let response = self
                .io
                .as_ref()
                .unwrap()
                .recv_response(&mut self.child, common::response_ceiling());
            if response.get("id") == Some(&json!(self.id)) {
                return response;
            }
        }
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({"name": name, "arguments": arguments}))
    }
}

impl Drop for Serve {
    fn drop(&mut self) {
        drop(self.stdin.take());
        self.child.wait().expect("serve EOF");
        self.io.take().unwrap().join_with_stderr();
    }
}

fn success(response: &Value) -> &Value {
    assert!(
        response.get("error").is_none(),
        "protocol refusal: {response}"
    );
    assert_ne!(
        response.pointer("/result/isError"),
        Some(&json!(true)),
        "tool failure: {response}"
    );
    response
        .pointer("/result/structuredContent")
        .expect("structured output")
}

fn project(row: &Value, expected: &Value) -> Value {
    Value::Object(
        expected
            .as_object()
            .unwrap()
            .keys()
            .map(|key| {
                (
                    key.clone(),
                    row.get(key)
                        .unwrap_or_else(|| panic!("missing {key}: {row}"))
                        .clone(),
                )
            })
            .collect(),
    )
}

fn history_args(f: &Fixture) -> Value {
    json!({"artifact_id": ARTIFACT, "branch": "main", "from": f.from, "to": f.to,
        "edge_family": "depends_on", "relation_kind": "calls"})
}

fn nav_args(f: &Fixture) -> Value {
    json!({"artifact_id": ARTIFACT, "branch": "main", "start": f.from,
        "version_pin": "snapshot:2000000", "max_hops": 1, "max_nodes": 100,
        "edge_kinds": ["calls"]})
}

#[test]
fn edge_history_exact_identity_returns_every_full_persisted_row_without_cap() {
    let f = fixture(true);
    let mut serve = Serve::open(&f.data, None);
    let response = serve.call("hylla_edge_history", history_args(&f));
    let output = success(&response);
    let rows = output["versions"].as_array().expect("edge versions");
    assert_eq!(
        rows.len(),
        MANY as usize + 1,
        "legacy raw row plus all scaled versions"
    );
    let mut uuids = BTreeSet::new();
    for (actual, expected) in rows.iter().zip(&f.edges) {
        assert_eq!(
            project(actual, expected),
            *expected,
            "full payload, not latest payload under old dates"
        );
        assert!(uuids.insert(actual["uuid"].as_str().unwrap()));
    }
    assert_eq!(output["truncated"], false);
    for (key, value) in [
        ("to", json!(format!("{}-absent", f.to))),
        ("from", json!(f.to)),
        ("relation_kind", json!("absent-relation")),
        ("edge_family", json!("defines_value_of")),
        ("branch", json!("dev")),
    ] {
        let mut args = history_args(&f);
        args[key] = value;
        let response = serve.call("hylla_edge_history", args);
        assert_eq!(
            success(&response)["versions"],
            json!([]),
            "exact key dimension {key}"
        );
    }
}

#[test]
fn graph_nav_windows_are_opt_in_and_identify_the_actual_selected_rows() {
    let f = fixture(false);
    let mut serve = Serve::open(&f.data, None);
    for enabled in [None, Some(false), Some(true)] {
        let mut args = nav_args(&f);
        if let Some(enabled) = enabled {
            args["include_windows"] = json!(enabled);
        }
        let response = serve.call("hylla_graph_nav", args);
        let output = success(&response);
        assert_eq!(output["read_at"], 2_000_000);
        let nodes = output["nodes"].as_array().unwrap();
        let edges = output["edges"].as_array().unwrap();
        assert_eq!(nodes.len(), 2);
        assert_eq!(edges.len(), 1);
        for row in nodes.iter().chain(edges) {
            if enabled != Some(true) {
                for key in ["uuid", "version_start", "version_end"] {
                    assert!(
                        row.get(key).is_none(),
                        "default nav shape must not grow: {row}"
                    );
                }
            }
        }
        if enabled == Some(true) {
            for row in nodes {
                let expected = f
                    .nodes
                    .iter()
                    .find(|expected| expected["id"] == row["id"])
                    .unwrap();
                for key in ["uuid", "version_start", "version_end"] {
                    assert_eq!(row.get(key), expected.get(key));
                }
            }
            let expected = &f.edges[1];
            for key in ["uuid", "version_start", "version_end"] {
                assert_eq!(edges[0].get(key), expected.get(key));
            }
        }
    }
}

fn expected_events(
    f: &Fixture,
    since: i64,
    through: i64,
) -> BTreeMap<(String, String, i64), Value> {
    let mut expected = BTreeMap::new();
    for (entity, rows) in [("node", &f.nodes), ("edge", &f.edges)] {
        for row in rows {
            for (event, field) in [("opened", "version_start"), ("closed", "version_end")] {
                if let Some(at) = row[field]
                    .as_i64()
                    .filter(|at| *at > since && *at <= through)
                {
                    let key = (
                        row["uuid"].as_str().unwrap().to_owned(),
                        event.to_owned(),
                        at,
                    );
                    assert!(
                        expected
                            .insert(
                                key,
                                json!({"entity": entity, "event": event,
                        "snapshot": at, "row": row})
                            )
                            .is_none()
                    );
                }
            }
        }
    }
    expected
}

#[test]
fn changes_resolves_pins_and_returns_open_and_close_events_in_since_through() {
    let f = fixture(false);
    let mut serve = Serve::open(&f.data, None);
    for (since, through, lower, upper) in [
        (
            "snapshot:1000000".to_owned(),
            "snapshot:3000000".to_owned(),
            1_000_000,
            3_000_000,
        ),
        (
            format!("git_hash:{:040x}", 1),
            format!("git_hash:{:040x}", 3),
            1_000_000,
            3_000_000,
        ),
        (
            "snapshot:2000000".to_owned(),
            "snapshot:3000000".to_owned(),
            2_000_000,
            3_000_000,
        ),
        (
            "snapshot:3000000".to_owned(),
            "snapshot:3000000".to_owned(),
            3_000_000,
            3_000_000,
        ),
    ] {
        let response = serve.call(
            "hylla_changes",
            json!({"artifact_id": ARTIFACT, "branch": "main",
            "since": since, "through": through}),
        );
        let output = success(&response);
        assert_eq!(output["since"], lower);
        assert_eq!(output["through"], upper);
        assert_eq!(output["truncated"], false);
        let expected = expected_events(&f, lower, upper);
        let events = output["events"]
            .as_array()
            .expect("event stream, not endpoint diff");
        assert_eq!(
            events.len(),
            expected.len(),
            "includes born-and-closed and deletion-only rows"
        );
        let mut actual = BTreeMap::new();
        for event in events {
            let key = (
                event["row"]["uuid"].as_str().unwrap().to_owned(),
                event["event"].as_str().unwrap().to_owned(),
                event["snapshot"].as_i64().unwrap(),
            );
            let wanted = expected
                .get(&key)
                .expect("no boundary, future or other-branch event");
            let row = project(&event["row"], &wanted["row"]);
            let projected = json!({"entity": event["entity"], "event": event["event"],
                "snapshot": event["snapshot"], "row": row});
            assert!(
                actual.insert(key, projected).is_none(),
                "no duplicate event"
            );
        }
        assert_eq!(actual, expected);
    }
}

#[test]
fn bound_history_delta_and_nav_windows_refuse_including_latest_without_rows() {
    let f = fixture(false);
    for pin in ["snapshot:2000000", "@LATEST"] {
        let mut serve = Serve::open(&f.data, Some(pin));
        let control = serve.call("hylla_graph_nav", nav_args(&f));
        assert_eq!(
            success(&control)["read_at"],
            2_000_000,
            "ordinary bounded nav remains allowed"
        );
        let mut nav = nav_args(&f);
        nav["include_windows"] = json!(true);
        for (tool, args) in [
            ("hylla_edge_history", history_args(&f)),
            (
                "hylla_changes",
                json!({"artifact_id": ARTIFACT, "branch": "main",
                "since": "snapshot:1000000", "through": "snapshot:2000000"}),
            ),
            ("hylla_graph_nav", nav),
        ] {
            let response = serve.call(tool, args);
            let error = response
                .get("error")
                .expect("typed protocol refusal, not tool result");
            assert_eq!(error["code"], -32602, "not unknown tool: {response}");
            assert_eq!(
                error.pointer("/data/hylla_error"),
                Some(&json!("history-requires-unbound"))
            );
            let message = error["message"].as_str().unwrap();
            assert!(message.contains(tool) && message.contains("bound"));
            assert!(
                response.get("result").is_none(),
                "no historical payload on refusal"
            );
        }
    }
}
