//! A fresh devserver holds the shipped default workflow, and a restart never reverts a user's
//! edit to it. Drives the REAL binary over a bound socket: seeding is a startup property, so
//! only a started process can show it.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use hylla_settings::SettingsDb;
use serde_json::{Value, json};

const SHIPPED_ID: &str = "plan-build-review";

/// Kills the devserver on scope exit; a leaked child holds the port and the settings.db lock.
struct ServerGuard(Child);

impl Drop for ServerGuard {
    fn drop(&mut self) {
        let _ = self.0.kill(); // best-effort reap: nothing useful to do if it already exited
        let _ = self.0.wait();
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("loopback bind for port selection")
        .local_addr()
        .expect("bound listener has an address")
        .port()
}

/// One GET: the status line and the body parsed as JSON. `Connection: close` so the read ends on
/// the server's EOF.
fn get(addr: SocketAddr, target: &str) -> (String, Value) {
    let mut stream = TcpStream::connect(addr).expect("devserver accepts connections");
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .expect("read timeout is settable");
    let req = format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).expect("request writes");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("devserver responds");
    let text = String::from_utf8(raw).expect("utf8 response");
    let (head, body) = text.split_once("\r\n\r\n").expect("header/body split");
    let status = head.lines().next().unwrap_or_default().to_owned();
    let json =
        serde_json::from_str(body).unwrap_or_else(|e| panic!("GET {target} body {body:?}: {e}"));
    (status, json)
}

fn get_json(addr: SocketAddr, target: &str) -> Value {
    let (status, body) = get(addr, target);
    assert!(status.starts_with("HTTP/1.1 200"), "GET {target}: {status}");
    body
}

/// Starts the devserver over a persistent settings.db under a fresh data dir.
fn start_devserver(data_dir: &Path) -> (ServerGuard, SocketAddr) {
    let port = free_port();
    let addr: SocketAddr = format!("127.0.0.1:{port}").parse().expect("literal addr");
    let settings = data_dir.join("settings.db");
    let child = crate::devserver_command()
        .args(["--settings-db", settings.to_str().expect("utf8 tempdir")])
        .env("HYLLA_DATA_DIR", data_dir)
        .env("HYLLA_FE_API_ADDR", addr.to_string())
        .env("HYLLA_MODELS__EMBED_CONTENT__MODEL", "fixture/embed")
        .env("HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM", "8")
        .env("HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS", "32768")
        .env("HYLLA_MODELS__EMBED_CONTENT__MARGIN", "0")
        .env("HYLLA_MODELS__EMBED_CONTENT__TOKENIZER", "cl100k_base")
        .env("HYLLA_MODELS__EMBED_CONTENT__FALLBACK_POLICY", "split")
        .env(
            "HYLLA_PROVIDERS__FIXTURE__BASE_URL",
            "http://127.0.0.1:1/v1",
        )
        .env("HYLLA_PROVIDERS__FIXTURE__AUTH_MODE", "none")
        .env("HYLLA_PROVIDERS__FIXTURE__TIMEOUT_MS", "30000")
        .env("HYLLA_PROVIDERS__FIXTURE__CONNECT_TIMEOUT_MS", "5000")
        .stdout(Stdio::null())
        .spawn()
        .expect("devserver binary spawns");
    let mut guard = ServerGuard(child);
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        if let Ok(Some(st)) = guard.0.try_wait() {
            panic!("devserver exited before binding: {st}");
        }
        if TcpStream::connect(addr).is_ok() {
            return (guard, addr);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("devserver never bound {addr}");
}

fn lists_shipped(listing: &Value) -> bool {
    listing.to_string().contains(&format!("\"{SHIPPED_ID}\""))
}

/// A declaration naming `composite`, stored verbatim as MCP stores it.
fn composite_declaration(id: &str, composite: &str) -> Value {
    json!({
        "id": id,
        "name": id,
        "schema_version": hylla_workflow::DEFINITION_SCHEMA_VERSION,
        "graph": {
            "nodes": [
                { "kind": "agent", "id": "draft", "agent_type": "enrichment",
                  "prompt": { "group": "g", "node_type": "enrichment", "action": "summarize" },
                  "inputs": {} },
                { "kind": "composite", "id": "judge", "composite": composite,
                  "inputs": { "candidates": { "step": "draft", "field": null } } }
            ],
            "edges": [ { "from": "draft", "to": "judge" } ]
        }
    })
}

mod real_program {
    use super::*;

    /// One broken `judge` row refuses only what references it: a missing id reads back `null` and
    /// the shipped workflow, which names no composite, reads back whole. Reproduces the review's
    /// `GET /workflow_def?id=no-such-wf` → 400 against the real binary.
    #[tokio::test]
    async fn a_broken_composite_row_does_not_refuse_unrelated_reads() {
        let data = tempfile::tempdir().expect("tempdir");
        drop(start_devserver(data.path()));

        let settings_path = data.path().join("settings.db");
        let db = SettingsDb::open(settings_path.to_str().expect("utf8 tempdir"))
            .await
            .expect("open the served settings.db");
        let mut judge = db
            .composite_get("judge")
            .await
            .expect("read")
            .expect("seeded judge")
            .body;
        judge["body"]["nodes"][0]["kind"] = Value::Null;
        db.composite_upsert("judge", &judge)
            .await
            .expect("break judge");
        drop(db);

        let (_server, addr) = start_devserver(data.path());
        let (status, body) = get(addr, "/workflow_def?id=no-such-wf");
        assert!(status.starts_with("HTTP/1.1 200"), "{status}: {body}");
        assert_eq!(
            body,
            Value::Null,
            "a missing id is a miss, never a composite error"
        );

        let def = get_json(addr, &format!("/workflow_def?id={SHIPPED_ID}"));
        assert_eq!(def["id"], json!(SHIPPED_ID), "{def}");
    }

    #[tokio::test]
    async fn fresh_devserver_lists_the_shipped_default_and_keeps_an_edit() {
        let data = tempfile::tempdir().expect("tempdir");
        {
            let (_server, addr) = start_devserver(data.path());
            let listing = get_json(addr, "/workflow");
            assert!(lists_shipped(&listing), "{listing}");
        }

        let db = SettingsDb::open(
            data.path()
                .join("settings.db")
                .to_str()
                .expect("utf8 tempdir"),
        )
        .await
        .expect("open the served settings.db");
        let mut row = db
            .workflow_get(SHIPPED_ID)
            .await
            .expect("read")
            .expect("seeded row");
        row.definition["name"] = json!("my edited process");
        db.workflow_upsert(
            SHIPPED_ID,
            "my edited process",
            row.schema_version,
            &row.definition,
        )
        .await
        .expect("edit");
        drop(db);

        let (_server, addr) = start_devserver(data.path());
        let def = get_json(addr, &format!("/workflow_def?id={SHIPPED_ID}"));
        assert_eq!(def["name"], json!("my edited process"), "{def}");
    }

    /// A stored declaration naming the shipped `judge` composite reads back over HTTP as the
    /// resolved graph a run executes; one naming an undeclared composite is a 400 naming it, so a
    /// read path that accepted anything cannot pass.
    #[tokio::test]
    async fn a_stored_judge_declaration_reads_back_resolved() {
        let data = tempfile::tempdir().expect("tempdir");
        {
            let db = SettingsDb::open(
                data.path()
                    .join("settings.db")
                    .to_str()
                    .expect("utf8 tempdir"),
            )
            .await
            .expect("open settings.db");
            for (id, composite) in [("wf-judge", "judge"), ("wf-ghost", "no-such-composite")] {
                db.workflow_upsert(
                    id,
                    id,
                    hylla_workflow::DEFINITION_SCHEMA_VERSION,
                    &composite_declaration(id, composite),
                )
                .await
                .expect("verbatim store");
            }
        }

        let (_server, addr) = start_devserver(data.path());
        let def = get_json(addr, "/workflow_def?id=wf-judge");
        assert_eq!(def["id"], json!("wf-judge"), "{def}");
        let judge = def["graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|n| n["id"] == "judge")
            .unwrap_or_else(|| panic!("judge step missing: {def}"));
        assert_eq!(judge["kind"], json!("parallel"), "{def}");
        assert!(
            judge.to_string().contains(r#""agent_type":"judge""#),
            "the judge body must be resolved in: {def}"
        );

        let (status, body) = get(addr, "/workflow_def?id=wf-ghost");
        assert!(status.starts_with("HTTP/1.1 400"), "{status}: {body}");
        assert!(body.to_string().contains("no-such-composite"), "{body}");
    }

    /// A composite NOBODY COMPILED, stored as a `settings.db` row, reads back over HTTP as the
    /// resolved graph a run would execute; DELETING the row turns the same request into a 400 naming
    /// it. So `GET /workflow_def` resolves against the stored rows and nothing else.
    ///
    /// Playwright cannot see this — the property is a JSON contract, not a rendering — so the narrowest
    /// instrument is the real binary over a socket.
    #[tokio::test]
    async fn a_stored_composite_reads_back_resolved_and_a_deletion_is_refused() {
        const WF: &str = "wf-fe-composite-9c14";
        const COMPOSITE: &str = "triage-never-shipped-9c14";

        let data = tempfile::tempdir().expect("tempdir");
        let settings_path = data
            .path()
            .join("settings.db")
            .to_str()
            .expect("utf8 tempdir")
            .to_owned();
        {
            let db = SettingsDb::open(&settings_path)
                .await
                .expect("open settings.db");
            db.composite_upsert(
                COMPOSITE,
                &json!({
                    "name": COMPOSITE,
                    "schema_version": hylla_workflow::DEFINITION_SCHEMA_VERSION,
                    "body": {
                        "nodes": [ { "kind": "agent", "id": "score", "agent_type": "triager",
                                     "prompt": { "group": "workflow", "node_type": "triager",
                                                 "action": "score" },
                                     "inputs": { "candidates": { "step": "candidates",
                                                                 "field": null } } } ],
                        "edges": []
                    }
                }),
            )
            .await
            .expect("store the composite");
            db.workflow_upsert(
                WF,
                WF,
                hylla_workflow::DEFINITION_SCHEMA_VERSION,
                &json!({
                    "id": WF,
                    "name": WF,
                    "schema_version": hylla_workflow::DEFINITION_SCHEMA_VERSION,
                    "graph": {
                        "nodes": [
                            { "kind": "agent", "id": "draft", "agent_type": "writer",
                              "prompt": { "group": "workflow", "node_type": "writer",
                                          "action": "run" },
                              "inputs": {} },
                            { "kind": "composite", "id": "review", "composite": COMPOSITE,
                              "inputs": { "candidates": { "step": "draft", "field": null } } }
                        ],
                        "edges": [ { "from": "draft", "to": "review" } ]
                    }
                }),
            )
            .await
            .expect("store the declaration verbatim");
        }

        let (server, addr) = start_devserver(data.path());
        let def = get_json(addr, &format!("/workflow_def?id={WF}"));
        let review = def["graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|n| n["id"] == json!("review"))
            .unwrap_or_else(|| panic!("review step missing: {def}"));
        assert_eq!(
            review["kind"],
            json!("parallel"),
            "the composite was served unresolved: {def}"
        );
        assert!(
            review.to_string().contains("\"agent_type\":\"triager\""),
            "the stored body must be resolved in: {def}"
        );
        drop(server);

        let db = SettingsDb::open(&settings_path)
            .await
            .expect("reopen settings.db");
        assert!(
            db.composite_delete(COMPOSITE).await.expect("delete"),
            "the row must have existed to be deleted"
        );
        drop(db);

        let (_server, addr) = start_devserver(data.path());
        let (status, body) = get(addr, &format!("/workflow_def?id={WF}"));
        assert!(status.starts_with("HTTP/1.1 400"), "{status}: {body}");
        assert!(body.to_string().contains(COMPOSITE), "{body}");
    }
}
