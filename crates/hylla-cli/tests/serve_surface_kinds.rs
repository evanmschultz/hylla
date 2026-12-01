//! The REAL `hylla serve` classes the kinds ingest's surface builders mint by the DECLARED
//! enrichment kind rules it reads from `settings.db`.
//!
//! The enrich crate proves the policy over a hand-built copy; this proves serve builds its OWN
//! policy from the row, so a serve that dropped the rules on the floor fails here: every surface
//! kind would stop the frontier by name.
//!
//! The control runs first over the same corpus: with the row removed, serve's frontier refuses
//! naming a surface kind. That shows the fixture really mints them and that the answer below is
//! the row's doing.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};

use serde_json::{Value, json};

const ARTIFACT: &str = "github.com/hylla-io/serve-surface-kinds";

const CARGO_LOCK: &str = "version = 4\n\n\
[[package]]\nname = \"fixture\"\nversion = \"0.1.0\"\ndependencies = [\n \"itoa\",\n]\n\n\
[[package]]\nname = \"itoa\"\nversion = \"1.0.11\"\n\
source = \"registry+https://github.com/rust-lang/crates.io-index\"\n";

const WORKFLOW: &str = "name: ci\non: push\njobs:\n  test:\n    runs-on: ubuntu-latest\n    \
steps:\n      - uses: actions/checkout@v4\n      - run: cargo test\n";

const DOCKERFILE: &str = "FROM rust:1.80\nRUN cargo build\n";

/// The other lock kinds, each in the smallest form its reader reads.
const OTHER_LOCKS: [(&str, &str); 4] = [
    (
        "web/bun.lock",
        "{\"lockfileVersion\": 1, \"workspaces\": {\"\": {\"name\": \"web\", \"version\": \"1.0.0\"}}, \"packages\": {}}\n",
    ),
    ("py/uv.lock", "version = 1\n"),
    ("pdm/pdm.lock", "[metadata]\nlock_version = \"4.5.0\"\n"),
    (
        "pipenv/Pipfile.lock",
        "{\"_meta\": {\"pipfile-spec\": 6}, \"default\": {}, \"develop\": {}}\n",
    ),
];

/// Kinds the surface builders mint over the fixture above.
const SURFACE_KINDS: [&str; 9] = [
    "build.Lockfile.Cargo",
    "deps.Package.cargo",
    "deps.Package.npm",
    "ci.Workflow",
    "build.Dockerfile",
    "build.Lockfile.Bun",
    "build.Lockfile.Uv",
    "build.Lockfile.Pdm",
    "build.Lockfile.Pipenv",
];

/// Frontier passes before a non-emptying drain is called a stall. The fixture's chain is a
/// handful of levels deep.
const MAX_PASSES: usize = 32;

struct Serve {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: i64,
}

impl Serve {
    fn open(data_dir: &Path) -> Self {
        let mut child = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"))
            .env("HYLLA_DATA_DIR", data_dir)
            .arg("serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn hylla serve");
        let stdin = child.stdin.take().expect("child stdin");
        let stdout = BufReader::new(child.stdout.take().expect("child stdout"));
        let mut serve = Self {
            child,
            stdin,
            stdout,
            next_id: 1,
        };
        let init = serve.request(json!({
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "serve-surface-kinds", "version": "0.1.0"},
            },
        }));
        assert!(init.get("error").is_none(), "initialize failed: {init}");
        writeln!(
            serve.stdin,
            "{}",
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
        )
        .expect("write initialized");
        serve.stdin.flush().expect("flush initialized");
        serve
    }

    fn request(&mut self, body: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let mut message = body;
        message["jsonrpc"] = json!("2.0");
        message["id"] = json!(id);
        writeln!(self.stdin, "{message}").expect("write request");
        self.stdin.flush().expect("flush request");
        loop {
            let mut line = String::new();
            let read = self.stdout.read_line(&mut line).expect("read stdout");
            assert!(read > 0, "stdout closed before id={id} answered");
            let Ok(value) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if value.get("id") == Some(&json!(id)) {
                return value;
            }
        }
    }

    /// The raw response; a refusal is either a protocol error or an `isError` result.
    fn call_raw(&mut self, name: &str, arguments: Value) -> Value {
        self.request(json!({
            "method": "tools/call",
            "params": {"name": name, "arguments": arguments},
        }))
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        let response = self.call_raw(name, arguments);
        assert!(
            response.get("error").is_none()
                && response.pointer("/result/isError") != Some(&json!(true)),
            "`{name}` was refused: {response}"
        );
        response
            .pointer("/result/structuredContent")
            .cloned()
            .unwrap_or_else(|| panic!("`{name}` answered without structuredContent: {response}"))
    }

    fn close(mut self) {
        drop(self.stdin);
        self.child.wait().expect("serve exits on stdin EOF");
    }
}

fn authority() -> Value {
    json!({"artifact_id": ARTIFACT, "branch": "main", "version_pin": "@LATEST"})
}

fn ready_node_ids(ready: &Value) -> Vec<String> {
    ready["units"]
        .as_array()
        .unwrap_or_else(|| panic!("ready answered without units: {ready}"))
        .iter()
        .flat_map(|unit| {
            unit["node_ids"]
                .as_array()
                .unwrap_or_else(|| panic!("a unit carried no node_ids: {unit}"))
                .iter()
                .map(|id| id.as_str().expect("node id is a string").to_owned())
        })
        .collect()
}

mod settings_rows;

/// A data root over an on-disk corpus under `dir`, with the echo embeddings fixture declared.
/// The sandbox root keeps every process off the operator's real settings.db.
fn write_config(dir: &Path) -> PathBuf {
    let embed_base_url = hylla_test_support::fixture_server::spawn_echo_embeddings_server(
        hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM,
    );
    let data_dir = dir.join("state");
    settings_rows::declare_serve(
        &data_dir,
        dir.join("hylla.sqlite3").to_str().expect("utf8"),
        &format!("{embed_base_url}/v1"),
    );
    data_dir
}

fn ingest_fixture(dir: &Path, config_path: &Path) {
    let repo = dir.join("repo");
    std::fs::create_dir_all(repo.join(".github/workflows")).expect("create repo dirs");
    hylla_test_support::fixtures::write_rust_crate(
        &repo,
        "pub fn area(side: f64) -> f64 {\n    side * side\n}\n",
    );
    std::fs::write(repo.join("Cargo.lock"), CARGO_LOCK).expect("write Cargo.lock");
    std::fs::write(repo.join(".github/workflows/ci.yml"), WORKFLOW).expect("write workflow");
    std::fs::write(repo.join("Dockerfile"), DOCKERFILE).expect("write Dockerfile");
    for (at, body) in OTHER_LOCKS {
        let path = repo.join(at);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("create lock dir");
        std::fs::write(path, body).expect("write lock");
    }
    let ingest = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"))
        .env("HYLLA_DATA_DIR", config_path)
        .args([
            "ingest",
            "repo",
            repo.to_str().expect("utf8"),
            "--mode",
            "embeddings",
            "--artifact-id",
            ARTIFACT,
            "--branch",
            "main",
            "--type",
            "code",
            "--prompt-profile",
            "default",
        ])
        .output()
        .expect("run hylla ingest");
    assert!(
        ingest.status.success(),
        "hylla ingest failed: stdout={} stderr={}",
        String::from_utf8_lossy(&ingest.stdout),
        String::from_utf8_lossy(&ingest.stderr)
    );
}

async fn settings(dir: &Path) -> hylla_settings::SettingsDb {
    hylla_settings::SettingsDb::open(
        camino::Utf8PathBuf::from_path_buf(dir.join("state").join("settings.db"))
            .expect("utf8 settings path"),
    )
    .await
    .expect("open settings.db")
}

#[tokio::test(flavor = "multi_thread")]
async fn serve_classes_surface_kinds_by_the_declared_rules() {
    let workdir = tempfile::tempdir().expect("tempdir");
    let config_path = write_config(workdir.path());
    ingest_fixture(workdir.path(), &config_path);

    // CONTROL: no rules row, so every surface kind is undeclared and serve refuses naming one.
    let db = settings(workdir.path()).await;
    assert!(
        db.setting_delete(hylla_settings::ENRICHMENT_KIND_RULES_KEY)
            .await
            .expect("remove the rules row"),
        "precondition: the shipped rules were seeded"
    );
    drop(db);
    let mut serve = Serve::open(&config_path);
    let refused = serve
        .call_raw("hylla_enrichment_ready", authority())
        .to_string();
    serve.close();
    assert!(
        SURFACE_KINDS.iter().any(|kind| refused.contains(kind)),
        "an undeclared surface kind must stop the frontier by name: {refused}"
    );

    // THE CASE: the shipped rules declared, the same corpus drains to an empty frontier and no
    // surface node is ever offered.
    let db = settings(workdir.path()).await;
    db.enrichment_kind_rules_set(
        &hylla_settings::shipped_enrichment_kind_rules().expect("shipped rules"),
    )
    .await
    .expect("declare the shipped rules");
    drop(db);
    let mut serve = Serve::open(&config_path);
    let mut offered_kinds = BTreeSet::new();
    let mut drained = false;
    for _ in 0..MAX_PASSES {
        let batch = ready_node_ids(&serve.call("hylla_enrichment_ready", authority()));
        if batch.is_empty() {
            drained = true;
            break;
        }
        for node_id in &batch {
            let mut args = authority();
            args["node_id"] = json!(node_id);
            let context = serve.call("hylla_enrichment_context", args);
            offered_kinds.insert(
                context["node_kind"]
                    .as_str()
                    .unwrap_or_else(|| panic!("context carried no node_kind: {context}"))
                    .to_owned(),
            );
            serve.call(
                "hylla_submit_summary",
                json!({
                    "artifact_id": ARTIFACT,
                    "branch": "main",
                    "items": [{
                        "node_id": node_id,
                        "summary": format!("grounded summary of {node_id}"),
                        "algo_provenance": "serve-surface-kinds@0.1.0",
                        "algo_version": "1",
                    }],
                }),
            );
        }
    }
    serve.close();
    assert!(
        drained,
        "the frontier never emptied: offered {offered_kinds:?}"
    );
    assert!(
        offered_kinds.contains("code.function_item"),
        "the code unit is summarised: {offered_kinds:?}"
    );
    let surface: Vec<&String> = offered_kinds
        .iter()
        .filter(|kind| SURFACE_KINDS.contains(&kind.as_str()))
        .collect();
    assert!(
        surface.is_empty(),
        "surface kinds are declared not summarised: {surface:?}"
    );
}
