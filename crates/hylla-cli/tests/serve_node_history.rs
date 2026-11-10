//! History must expose persisted row identity, not reconstruct HEAD under old windows.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};

use hylla_model::{ArtifactRef, Scope, Snapshot};
use hylla_storage::traits::{WorkingAdvance, WorkingClose, WorkingOpen, WorkingSetOp};
use hylla_storage_sqlite::SqliteStorage;
use hylla_test_support::fixtures::{make_changeset, make_node};
use serde_json::{Value, json};

mod common;
mod settings_rows;

const TOOL: &str = "hylla_node_history";
const ARTIFACT: &str = "github.com/hylla-io/node-history-fixture";
const MANY_VERSIONS: i64 = 1103;

struct Fixture {
    _root: tempfile::TempDir,
    data: PathBuf,
    node_id: String,
    expected: BTreeMap<i64, Value>,
}

fn fixture(versions: i64) -> Fixture {
    assert!(versions >= 3);
    let root = tempfile::tempdir().expect("owned fixture root");
    let db = root.path().join("corpus.db");
    let data = root.path().join("state");
    let runtime = tokio::runtime::Runtime::new().expect("fixture runtime");
    let (node_id, expected) = runtime.block_on(async {
        let storage = SqliteStorage::open_local(&db)
            .await
            .expect("owned disk corpus");
        storage.ensure_schema().await.expect("schema");
        let main = ArtifactRef::new(ARTIFACT, "main").unwrap();
        let scope = Scope::Artifact(main.clone());
        let mut bodies = BTreeMap::new();
        let mut target_id = None;
        for ordinal in 1..=versions {
            let snapshot = Snapshot::committed(ordinal).unwrap();
            let mut node = make_node(&main, "exact-target", snapshot.value());
            let body = format!(
                "version-{ordinal:04}: {}",
                "historical body λ\n".repeat(256)
            );
            node.core.content = Some(body.clone());
            target_id = Some(node.core.id.clone());
            let mut decoy = make_node(&main, "exact-target-suffix", snapshot.value());
            decoy.core.content = Some("UNRELATED-ID-CANARY".into());
            storage
                .apply(make_changeset(scope.clone(), vec![node, decoy]))
                .await
                .expect("persist distinct committed versions");
            bodies.insert(snapshot.value(), body);
        }
        let target_id = target_id.unwrap();
        // A matching path in another branch must not contribute any row.
        let branch = ArtifactRef::new(ARTIFACT, "dev").unwrap();
        let mut decoy = make_node(
            &branch,
            "exact-target",
            Snapshot::committed(1).unwrap().value(),
        );
        decoy.core.content = Some("OTHER-BRANCH-CANARY".into());
        storage
            .apply(make_changeset(Scope::Artifact(branch), vec![decoy]))
            .await
            .expect("branch decoy");
        let windows = storage
            .node_windows(&scope, &target_id)
            .await
            .expect("read actual persisted UUIDs through real adapter");
        assert_eq!(
            windows.len(),
            versions as usize,
            "fixture has every committed row"
        );
        let mut uuids = BTreeSet::new();
        let mut expected = BTreeMap::new();
        for (index, window) in windows.into_iter().enumerate() {
            let start = Snapshot::committed(index as i64 + 1).unwrap().value();
            let end = (index + 1 < versions as usize)
                .then(|| Snapshot::committed(index as i64 + 2).unwrap().value());
            assert_eq!(window.start.snapshot.value(), start);
            assert_eq!(window.end.as_ref().map(|time| time.snapshot.value()), end);
            assert!(!window.uuid.is_empty(), "persisted UUID is not absent");
            assert!(
                uuids.insert(window.uuid.clone()),
                "UUID belongs to exactly one version"
            );
            expected.insert(
                start,
                json!({
                    "id": target_id.to_string(),
                    "uuid": window.uuid,
                    "version_start": start,
                    "version_end": end,
                    "content": bodies.get(&start).expect("independently seeded content"),
                }),
            );
        }
        (target_id.to_string(), expected)
    });
    settings_rows::declare_serve(
        &data,
        db.to_str().expect("database path"),
        settings_rows::UNREACHABLE_EMBED_BASE_URL,
    );
    Fixture {
        _root: root,
        data,
        node_id,
        expected,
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
            .expect("spawn real serve binary");
        let stdin = child.stdin.take().expect("stdin");
        let io = common::ServeIo::attach(&mut child);
        let mut serve = Self {
            child,
            stdin: Some(stdin),
            io: Some(io),
            id: 0,
        };
        let response = serve.request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": {"name": "node-history-test", "version": "0.1.0"},
            }),
        );
        assert!(response.get("error").is_none(), "initialize: {response}");
        common::send_line(
            serve.stdin.as_mut().unwrap(),
            &json!({
                "jsonrpc": "2.0", "method": "notifications/initialized",
            }),
        );
        serve
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        common::send_line(
            self.stdin.as_mut().unwrap(),
            &json!({
                "jsonrpc": "2.0", "id": self.id, "method": method, "params": params,
            }),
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
        self.child.wait().expect("serve exits on EOF");
        self.io.take().unwrap().join_with_stderr();
    }
}

fn success(response: &Value) -> &Value {
    assert!(
        response.get("error").is_none(),
        "served call refused: {response}"
    );
    assert_ne!(
        response.pointer("/result/isError"),
        Some(&json!(true)),
        "tool failed: {response}"
    );
    response
        .pointer("/result/structuredContent")
        .unwrap_or_else(|| panic!("missing structured result: {response}"))
}

fn full(serve: &mut Serve, fixture: &Fixture, pin: Option<&str>, start: i64, uuid: bool) {
    let mut arguments = json!({"artifact_id": ARTIFACT, "branch": "main", "id": fixture.node_id});
    if let Some(pin) = pin {
        arguments["version_pin"] = json!(pin);
    }
    let response = serve.call("hylla_node_full", arguments);
    let row = success(&response);
    let expected = &fixture.expected[&start];
    for key in ["id", "content", "version_start", "version_end"] {
        assert_eq!(
            row.get(key),
            expected.get(key),
            "selected row {key} at {pin:?}"
        );
    }
    if uuid {
        assert_eq!(
            row.get("uuid"),
            expected.get("uuid"),
            "node_full must expose the persisted UUID of the selected row, not a fresh or HEAD UUID"
        );
    }
}

fn history_arguments(fixture: &Fixture) -> Value {
    json!({"artifact_id": ARTIFACT, "branch": "main", "id": fixture.node_id})
}

#[test]
fn unbound_node_history_returns_all_persisted_versions_without_truncation() {
    let fixture = fixture(MANY_VERSIONS);
    let mut serve = Serve::open(&fixture.data, None);
    full(
        &mut serve,
        &fixture,
        Some("snapshot:1000000"),
        1_000_000,
        false,
    );
    full(
        &mut serve,
        &fixture,
        Some("snapshot:2000000"),
        2_000_000,
        false,
    );
    full(
        &mut serve,
        &fixture,
        Some("@LATEST"),
        MANY_VERSIONS * 1_000_000,
        false,
    );
    let response = serve.call(TOOL, history_arguments(&fixture));
    let output = success(&response);
    let rows = output["versions"]
        .as_array()
        .expect("complete node version history");
    assert_eq!(
        rows.len(),
        MANY_VERSIONS as usize,
        "no silent first-page cap"
    );
    let mut actual = BTreeMap::new();
    let mut previous = None;
    for row in rows {
        let start = row["version_start"]
            .as_i64()
            .expect("packed opening snapshot");
        assert!(
            previous.is_none_or(|prior| prior < start),
            "oldest window first"
        );
        previous = Some(start);
        let expected = fixture
            .expected
            .get(&start)
            .expect("only committed target windows");
        let projected: serde_json::Map<String, Value> = expected
            .as_object()
            .unwrap()
            .keys()
            .map(|key| {
                (
                    key.clone(),
                    row.get(key)
                        .unwrap_or_else(|| panic!("missing {key} in history row"))
                        .clone(),
                )
            })
            .collect();
        assert!(
            actual.insert(start, Value::Object(projected)).is_none(),
            "no duplicate row"
        );
    }
    assert_eq!(
        actual, fixture.expected,
        "exact persisted UUID/window/content membership"
    );
    assert_eq!(
        output.get("truncated"),
        Some(&json!(false)),
        "exhaustion is explicit"
    );
}

#[test]
fn unbound_node_history_preserves_legacy_raw_snapshot_rows_alongside_scaled_commits() {
    let root = tempfile::tempdir().expect("owned legacy fixture root");
    let db = root.path().join("corpus.db");
    let data = root.path().join("state");
    let runtime = tokio::runtime::Runtime::new().expect("fixture runtime");
    let (node_id, expected) = runtime.block_on(async {
        let storage = SqliteStorage::open_local(&db)
            .await
            .expect("owned disk corpus");
        storage.ensure_schema().await.expect("schema");
        let main = ArtifactRef::new(ARTIFACT, "main").unwrap();
        let scope = Scope::Artifact(main.clone());
        let snapshots = [Snapshot::new(7), Snapshot::committed(1).unwrap()];
        let bodies = [
            "LEGACY-RAW-SEVEN: historical body λ",
            "SCALED-COMMIT: distinct body",
        ];
        let mut target_id = None;
        for (snapshot, body) in snapshots.into_iter().zip(bodies) {
            let mut node = make_node(&main, "legacy-target", snapshot.value());
            node.core.content = Some(body.into());
            target_id = Some(node.core.id.clone());
            storage
                .apply(make_changeset(scope.clone(), vec![node]))
                .await
                .expect("persist supported raw and scaled snapshots through apply");
        }
        let target_id = target_id.unwrap();
        let windows = storage
            .node_windows(&scope, &target_id)
            .await
            .expect("read persisted UUIDs independently of history filtering");
        assert_eq!(windows.len(), 2, "both fixture rows exist before serving");
        let mut expected = BTreeMap::new();
        let mut uuids = BTreeSet::new();
        for (index, window) in windows.into_iter().enumerate() {
            let start = snapshots[index].value();
            let end = snapshots.get(index + 1).map(|snapshot| snapshot.value());
            assert_eq!(window.start.snapshot.value(), start);
            assert_eq!(window.end.as_ref().map(|time| time.snapshot.value()), end);
            assert!(!window.uuid.is_empty(), "persisted UUID is not absent");
            assert!(
                uuids.insert(window.uuid.clone()),
                "distinct persisted row UUIDs"
            );
            expected.insert(
                start,
                json!({
                    "id": target_id.to_string(),
                    "uuid": window.uuid,
                    "version_start": start,
                    "version_end": end,
                    "content": bodies[index],
                }),
            );
        }
        (target_id.to_string(), expected)
    });
    settings_rows::declare_serve(
        &data,
        db.to_str().expect("database path"),
        settings_rows::UNREACHABLE_EMBED_BASE_URL,
    );
    let fixture = Fixture {
        _root: root,
        data,
        node_id,
        expected,
    };
    let mut serve = Serve::open(&fixture.data, None);
    full(&mut serve, &fixture, Some("snapshot:7"), 7, false);
    full(&mut serve, &fixture, Some("@LATEST"), 1_000_000, false);
    let response = serve.call(TOOL, history_arguments(&fixture));
    let output = success(&response);
    let rows = output["versions"]
        .as_array()
        .expect("complete node version history");
    assert_eq!(
        rows.len(),
        2,
        "history must retain the readable legacy raw snapshot row"
    );
    for (row, expected) in rows.iter().zip(fixture.expected.values()) {
        for key in ["id", "uuid", "content", "version_start", "version_end"] {
            assert_eq!(
                row.get(key),
                expected.get(key),
                "exact persisted history field {key}"
            );
        }
    }
    assert_eq!(
        output.get("truncated"),
        Some(&json!(false)),
        "exhaustion is explicit"
    );
}

#[test]
fn unbound_node_history_excludes_active_and_closed_working_overlays() {
    const CLOSED_CANARY: &str = "CLOSED-WORKING-OVERLAY-CANARY";
    const ACTIVE_CANARY: &str = "ACTIVE-WORKING-OVERLAY-CANARY";
    let root = tempfile::tempdir().expect("owned overlay fixture root");
    let db = root.path().join("corpus.db");
    let data = root.path().join("state");
    let runtime = tokio::runtime::Runtime::new().expect("fixture runtime");
    let (node_id, expected, working_uuids) = runtime.block_on(async {
        let storage = SqliteStorage::open_local(&db)
            .await
            .expect("owned disk corpus");
        storage.ensure_schema().await.expect("schema");
        let main = ArtifactRef::new(ARTIFACT, "main").unwrap();
        let scope = Scope::Artifact(main.clone());
        let snapshots = [Snapshot::new(7), Snapshot::committed(1).unwrap()];
        let bodies = ["LEGACY-OVERLAY-CONTROL", "COMMITTED-OVERLAY-CONTROL"];
        let mut target = make_node(&main, "overlay-target", 7);
        for (snapshot, body) in snapshots.into_iter().zip(bodies) {
            target = make_node(&main, "overlay-target", snapshot.value());
            target.core.content = Some(body.into());
            storage
                .apply(make_changeset(scope.clone(), vec![target.clone()]))
                .await
                .expect("persist legacy and scaled committed history");
        }
        let id = target.core.id.clone();
        let anchor = target.core.content_fingerprint();
        target.core.content = Some(CLOSED_CANARY.into());
        let advance = storage
            .advance_working(WorkingAdvance {
                node: target.clone(),
                expected_snapshot: snapshots[1],
                expected_region_hash: anchor,
            })
            .await
            .expect("public GDD producer creates working successor");
        let first_working = Snapshot::working(1, 1).unwrap();
        assert!(advance.first_edit && advance.windows_closed == 1);
        assert_eq!(advance.new_snapshot, first_working);
        let closed = storage
            .get_node(&scope, &id)
            .await
            .expect("working successor exists");
        assert_eq!(closed.core.content.as_deref(), Some(CLOSED_CANARY));
        assert_eq!(closed.version.version_start, first_working);
        let reports = storage
            .advance_working_set(vec![WorkingSetOp::Close(WorkingClose {
                scope: scope.clone(),
                id: id.clone(),
                expected_snapshot: first_working,
                expected_region_hash: closed.core.content_fingerprint(),
            })])
            .await
            .expect("public GDD close retains closed working row");
        let close_snapshot = Snapshot::working(1, 2).unwrap();
        assert_eq!(reports.len(), 1);
        assert!(reports[0].closed && reports[0].windows_closed == 1);
        assert_eq!(reports[0].new_snapshot, close_snapshot);
        let active_snapshot = Snapshot::working(1, 3).unwrap();
        let mut active = make_node(&main, "overlay-target", active_snapshot.value());
        active.core.content = Some(ACTIVE_CANARY.into());
        storage
            .advance_working_set(vec![WorkingSetOp::Open(WorkingOpen { node: active })])
            .await
            .expect("public GDD reopen creates active overlay above closed history");
        let active = storage
            .get_node(&scope, &id)
            .await
            .expect("active overlay exists");
        assert_eq!(active.core.content.as_deref(), Some(ACTIVE_CANARY));
        assert_eq!(active.version.version_start, active_snapshot);
        assert_eq!(active.version.version_end, None);
        let windows = storage
            .node_windows(&scope, &id)
            .await
            .expect("read every physical row identity through public adapter");
        let starts = [snapshots[0], snapshots[1], first_working, active_snapshot];
        let ends = [
            Some(snapshots[1]),
            Some(first_working),
            Some(close_snapshot),
            None,
        ];
        assert_eq!(
            windows.len(),
            4,
            "legacy, committed, closed working, active working"
        );
        let mut expected = BTreeMap::new();
        let mut all_uuids = BTreeSet::new();
        let mut working_uuids = Vec::new();
        for (index, window) in windows.into_iter().enumerate() {
            assert_eq!(window.start.snapshot, starts[index]);
            assert_eq!(window.end.as_ref().map(|time| time.snapshot), ends[index]);
            assert!(!window.uuid.is_empty());
            assert!(
                all_uuids.insert(window.uuid.clone()),
                "distinct physical row UUIDs"
            );
            if index < 2 {
                expected.insert(
                    starts[index].value(),
                    json!({
                        "id": id.to_string(), "uuid": window.uuid,
                        "version_start": starts[index].value(),
                        "version_end": ends[index].map(|snapshot| snapshot.value()),
                        "content": bodies[index],
                    }),
                );
            } else {
                working_uuids.push(window.uuid);
            }
        }
        (id.to_string(), expected, working_uuids)
    });
    settings_rows::declare_serve(
        &data,
        db.to_str().expect("database path"),
        settings_rows::UNREACHABLE_EMBED_BASE_URL,
    );
    let fixture = Fixture {
        _root: root,
        data,
        node_id,
        expected,
    };
    let mut serve = Serve::open(&fixture.data, None);
    full(&mut serve, &fixture, Some("snapshot:7"), 7, true);
    full(
        &mut serve,
        &fixture,
        Some("snapshot:1000000"),
        1_000_000,
        true,
    );
    let response = serve.call(TOOL, history_arguments(&fixture));
    let output = success(&response);
    let rows = output["versions"]
        .as_array()
        .expect("committed history beside overlays");
    assert_eq!(
        rows.len(),
        2,
        "working rows must not enter committed history"
    );
    for (row, expected) in rows.iter().zip(fixture.expected.values()) {
        for key in ["id", "uuid", "content", "version_start", "version_end"] {
            assert_eq!(
                row.get(key),
                expected.get(key),
                "exact persisted history field {key}"
            );
        }
    }
    assert_eq!(
        output.get("truncated"),
        Some(&json!(false)),
        "exhaustion is explicit"
    );
    let wire = response.to_string();
    for forbidden in [CLOSED_CANARY, ACTIVE_CANARY]
        .into_iter()
        .chain(working_uuids.iter().map(String::as_str))
    {
        assert!(
            !wire.contains(forbidden),
            "no working payload or UUID on the wire: {forbidden}"
        );
    }
}

#[test]
fn node_full_uuid_identifies_the_actual_historical_and_latest_selected_rows() {
    let fixture = fixture(3);
    let mut serve = Serve::open(&fixture.data, None);
    for (pin, start) in [
        ("snapshot:1000000", 1_000_000),
        ("snapshot:2000000", 2_000_000),
        ("@LATEST", 3_000_000),
    ] {
        full(&mut serve, &fixture, Some(pin), start, true);
    }
    full(&mut serve, &fixture, None, 3_000_000, true);
}

#[test]
fn bound_node_history_refuses_with_typed_reason_and_zero_rows_including_latest() {
    let fixture = fixture(3);
    for (pin, start) in [("snapshot:2000000", 2_000_000), ("@LATEST", 3_000_000)] {
        let mut serve = Serve::open(&fixture.data, Some(pin));
        full(&mut serve, &fixture, None, start, false);
        full(
            &mut serve,
            &fixture,
            Some("snapshot:1000000"),
            1_000_000,
            false,
        );
        let response = serve.call(TOOL, history_arguments(&fixture));
        let error = response
            .get("error")
            .expect("bound history is a protocol refusal");
        assert_eq!(
            error["code"], -32602,
            "not unknown-tool failure: {response}"
        );
        assert_eq!(
            error.pointer("/data/hylla_error"),
            Some(&json!("history-requires-unbound"))
        );
        let message = error["message"].as_str().expect("typed refusal message");
        assert!(
            message.contains(TOOL) && message.contains("bound"),
            "names tool and reason"
        );
        assert!(
            response.get("result").is_none(),
            "zero history rows: {response}"
        );
        assert!(
            !response.to_string().contains("version-0001:"),
            "no historical content leak"
        );
    }
}

#[test]
fn bound_node_full_uuid_preserves_its_selected_pin() {
    let fixture = fixture(3);
    for (pin, start) in [("snapshot:2000000", 2_000_000), ("@LATEST", 3_000_000)] {
        let mut serve = Serve::open(&fixture.data, Some(pin));
        full(&mut serve, &fixture, None, start, true);
        full(
            &mut serve,
            &fixture,
            Some("snapshot:1000000"),
            1_000_000,
            true,
        );
    }
}
