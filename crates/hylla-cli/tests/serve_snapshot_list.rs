//! Snapshot discovery must preserve persisted identities, including mappings without graph rows.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};

use hylla_model::{ArtifactRef, ReleaseStamp, Scope, Snapshot};
use hylla_storage::SnapshotVersion;
use hylla_storage_sqlite::SqliteStorage;
use hylla_test_support::fixtures::{make_changeset, make_node};
use serde_json::{Value, json};

mod common;
mod settings_rows;

const TOOL: &str = "hylla_snapshot_list";
const ARTIFACT: &str = "github.com/hylla-io/snapshot-list-fixture";
const MAPPINGS: i64 = 1103;
const OLD_CONTENT: &str = "historical snapshot content";
const NEW_CONTENT: &str = "latest snapshot content must not leak into history";

struct Fixture {
    _root: tempfile::TempDir,
    data: PathBuf,
    expected: BTreeMap<i64, Value>,
    node_id: String,
}

fn fixture() -> Fixture {
    let root = tempfile::tempdir().expect("isolated fixture root");
    let db = root.path().join("corpus.db");
    let data = root.path().join("state");
    let runtime = tokio::runtime::Runtime::new().expect("fixture runtime");
    let (expected, node_id) = runtime.block_on(async {
        let storage = SqliteStorage::open_local(&db)
            .await
            .expect("owned corpus store");
        storage.ensure_schema().await.expect("schema");
        let main = ArtifactRef::new(ARTIFACT, "main").expect("main identity");
        let dev = ArtifactRef::new(ARTIFACT, "dev").expect("branch decoy");
        let other = ArtifactRef::new("github.com/hylla-io/snapshot-list-other", "main")
            .expect("artifact decoy");
        let mut node = make_node(
            &main,
            "committed-control",
            Snapshot::committed(1).unwrap().value(),
        );
        node.core.content = Some(OLD_CONTENT.into());
        let node_id = node.core.id.to_string();
        storage
            .apply(make_changeset(Scope::Artifact(main.clone()), vec![node]))
            .await
            .expect("committed node control");
        let time = storage
            .snapshot_time(
                &Scope::Artifact(main.clone()),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("snapshot time")
            .expect("the graph write dates its snapshot");
        let mut latest = make_node(
            &main,
            "committed-control",
            Snapshot::committed(2).unwrap().value(),
        );
        latest.core.content = Some(NEW_CONTENT.into());
        storage
            .apply(make_changeset(Scope::Artifact(main.clone()), vec![latest]))
            .await
            .expect("successor closes the historical content window");
        let latest_time = storage
            .snapshot_time(
                &Scope::Artifact(main.clone()),
                Snapshot::committed(2).unwrap(),
            )
            .await
            .expect("successor snapshot time")
            .expect("the successor write dates its snapshot");
        let mut expected = BTreeMap::new();
        // Different row schemes and absent stamps distinguish hydration from a constant default.
        for band in (1..=MAPPINGS).rev() {
            let (stamp, scheme, version) = match band % 3 {
                0 => (None, Value::Null, Value::Null),
                1 => (
                    Some(ReleaseStamp::semver_bitpack(7000 + band)),
                    json!("semver_bitpack"),
                    json!(7000 + band),
                ),
                _ => (
                    Some(ReleaseStamp::git_ordinal(9000 + band)),
                    json!("git_ordinal"),
                    json!(9000 + band),
                ),
            };
            let snapshot = Snapshot::committed(band).unwrap();
            let label = (band % 5 != 0).then(|| format!("release-{band:04}-{}", "x".repeat(96)));
            let hash = (band % 7 != 0).then(|| format!("{band:040x}"));
            storage
                .record_snapshot_version(
                    &main,
                    &SnapshotVersion {
                        snapshot,
                        version: stamp,
                        label: label.clone(),
                        git_hash: hash.clone(),
                    },
                )
                .await
                .expect("persist mapping");
            expected.insert(
                snapshot.value(),
                json!({
                    "snapshot": snapshot.value(),
                    "scheme": scheme,
                    "version": version,
                    "label": label,
                    "git_hash": hash,
                    "created_at": match band {
                        1 => json!(time.created_at),
                        2 => json!(latest_time.created_at),
                        _ => Value::Null,
                    },
                    "backfilled": match band {
                        1 => json!(time.backfilled),
                        2 => json!(latest_time.backfilled),
                        _ => Value::Null,
                    },
                }),
            );
        }
        // Identical snapshot keys in other scopes must not contaminate this listing.
        for identity in [&dev, &other] {
            storage
                .record_snapshot_version(
                    identity,
                    &SnapshotVersion {
                        snapshot: Snapshot::committed(1).unwrap(),
                        version: Some(ReleaseStamp::git_ordinal(123456)),
                        label: Some("OUTSIDE-SCOPE-CANARY".into()),
                        git_hash: Some("outside-scope-hash".into()),
                    },
                )
                .await
                .expect("scope decoy");
        }
        assert!(
            storage
                .snapshot_time(
                    &Scope::Artifact(main),
                    Snapshot::committed(MAPPINGS).unwrap()
                )
                .await
                .expect("mapping-only time")
                .is_none()
        );
        (expected, node_id)
    });
    settings_rows::declare_serve(
        &data,
        db.to_str().expect("database path"),
        settings_rows::UNREACHABLE_EMBED_BASE_URL,
    );
    Fixture {
        _root: root,
        data,
        expected,
        node_id,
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
            .expect("spawn real serve");
        let stdin = child.stdin.take().expect("stdin");
        let io = common::ServeIo::attach(&mut child);
        let mut serve = Self {
            child,
            stdin: Some(stdin),
            io: Some(io),
            id: 0,
        };
        let init = serve.request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": {"name": "snapshot-list-test", "version": "0.1.0"},
            }),
        );
        assert!(init.get("error").is_none(), "initialize: {init}");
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

fn node_control(serve: &mut Serve, fixture: &Fixture) {
    let response = serve.call(
        "hylla_node_full",
        json!({
            "artifact_id": ARTIFACT, "branch": "main", "id": fixture.node_id,
            "version_pin": "snapshot:1000000",
        }),
    );
    let output = success(&response);
    assert_eq!(output["id"], fixture.node_id);
    assert_eq!(
        output["content"], OLD_CONTENT,
        "historical reads must not return HEAD content"
    );
    assert_ne!(output["content"], NEW_CONTENT);
}

#[test]
fn unbound_snapshot_list_returns_every_mapping_with_its_own_optional_metadata() {
    let fixture = fixture();
    let mut serve = Serve::open(&fixture.data, None);
    node_control(&mut serve, &fixture);
    let latest = serve.call(
        "hylla_node_full",
        json!({
            "artifact_id": ARTIFACT, "branch": "main", "id": fixture.node_id,
            "version_pin": "@LATEST",
        }),
    );
    assert_eq!(
        success(&latest)["content"],
        NEW_CONTENT,
        "HEAD control has distinct content"
    );
    let response = serve.call(TOOL, json!({"artifact_id": ARTIFACT, "branch": "main"}));
    let output = success(&response);
    let rows = output["snapshots"].as_array().expect("snapshot list rows");
    assert_eq!(rows.len(), MAPPINGS as usize, "no silent first-page cap");
    let mut actual = BTreeMap::new();
    let mut previous = None;
    for row in rows {
        let snapshot = row["snapshot"].as_i64().expect("packed snapshot");
        assert!(
            previous.is_none_or(|prior| prior < snapshot),
            "ascending snapshot order"
        );
        previous = Some(snapshot);
        let expected = fixture
            .expected
            .get(&snapshot)
            .expect("only requested scope's snapshots");
        let projected: serde_json::Map<String, Value> = expected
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
            .collect();
        assert!(
            actual.insert(snapshot, Value::Object(projected)).is_none(),
            "duplicate snapshot"
        );
    }
    assert_eq!(
        actual, fixture.expected,
        "exact independently seeded membership and metadata"
    );
    assert_eq!(
        output.get("truncated"),
        Some(&json!(false)),
        "exhaustive list reports no truncation"
    );
}

#[test]
fn bound_snapshot_list_refuses_with_typed_reason_and_no_rows() {
    let fixture = fixture();
    for pin in ["snapshot:1000000", "@LATEST"] {
        let mut serve = Serve::open(&fixture.data, Some(pin));
        node_control(&mut serve, &fixture);
        let response = serve.call(TOOL, json!({"artifact_id": ARTIFACT, "branch": "main"}));
        let error = response
            .get("error")
            .expect("bound history must be a typed protocol refusal");
        assert_eq!(
            error["code"], -32602,
            "not unknown-tool or infrastructure failure: {response}"
        );
        let tag = error
            .pointer("/data/hylla_error")
            .and_then(Value::as_str)
            .expect("stable typed Hylla refusal tag");
        assert_eq!(tag, "history-requires-unbound");
        let message = error["message"].as_str().expect("refusal reason");
        assert!(message.contains(TOOL), "names the refused tool: {response}");
        assert!(
            message.contains("bound") && (message.contains("history") || message.contains("pin")),
            "names why a bound serve cannot list history: {response}"
        );
        assert!(
            response.get("result").is_none(),
            "refusal returns no rows: {response}"
        );
        assert!(
            !response.to_string().contains("release-0001"),
            "no mapping bytes in refusal"
        );
    }
}

#[test]
fn bound_snapshot_list_malformed_arguments_refuse_before_deserialization() {
    let fixture = fixture();
    let malformed = json!({"artifact_id": 42, "branch": ["main"]});
    let mut unbound = Serve::open(&fixture.data, None);
    let control = unbound.call(TOOL, malformed.clone());
    assert!(
        control.get("error").is_none(),
        "rmcp returns argument failures as tool results: {control}"
    );
    assert_eq!(
        control.pointer("/result/isError"),
        Some(&json!(true)),
        "{control}"
    );
    assert!(
        control
            .pointer("/result/content")
            .and_then(Value::as_array)
            .is_some_and(|items| items.iter().any(|item| item
                .get("text")
                .and_then(Value::as_str)
                .is_some_and(|text| text.starts_with("failed to deserialize parameters:")))),
        "malformed unbound control must fail parameter decoding: {control}"
    );

    for pin in ["snapshot:1000000", "@LATEST"] {
        let mut bound = Serve::open(&fixture.data, Some(pin));
        node_control(&mut bound, &fixture);
        let response = bound.call(TOOL, malformed.clone());
        let error = response
            .get("error")
            .expect("dispatcher refuses before argument decoding");
        assert_eq!(error["code"], -32602, "{response}");
        assert_eq!(
            error.pointer("/data/hylla_error"),
            Some(&json!("history-requires-unbound")),
            "the handler cannot decode these arguments: {response}"
        );
        assert!(response.get("result").is_none(), "{response}");
    }
}

#[test]
fn bound_snapshot_node_full_refuses_a_request_above_its_ceiling() {
    let fixture = fixture();
    let mut serve = Serve::open(&fixture.data, Some("snapshot:1000000"));
    node_control(&mut serve, &fixture);
    let response = serve.call(
        "hylla_node_full",
        json!({
            "artifact_id": ARTIFACT, "branch": "main", "id": fixture.node_id,
            "version_pin": "snapshot:2000000",
        }),
    );
    let error = response
        .get("error")
        .expect("future snapshot must be refused");
    assert_eq!(error["code"], -32602, "{response}");
    assert_eq!(
        error.pointer("/data/hylla_error"),
        Some(&json!("snapshot-bound-exceeded"))
    );
    assert!(response.get("result").is_none(), "{response}");
    assert!(
        !response.to_string().contains(NEW_CONTENT),
        "no latest content in refusal"
    );
}
