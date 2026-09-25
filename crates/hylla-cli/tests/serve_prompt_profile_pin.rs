//! END TO END: a template edited through the product's own editor surface is
//! the body a real enrichment run is handed.
//!
//! Every leg is the real thing — `hylla ingest` over a real crate through a
//! real language server, `hylla_admin_prompt_upsert` over a real `hylla serve`
//! (the write the FE prompt editor performs), and a second real `hylla serve`
//! pinned with `--prompt-profile` draining the real enrichment frontier. The
//! edit and the read never share a process, so nothing in-memory can carry the
//! body between them: it goes through `settings.db` or the assertion fails.
//!
//! WHY A PIN AND NOT AN ARGUMENT. A summarizing agent names no profile — the
//! shipped enrichment prompt does not ask it to, and an agent that could name
//! one could name a profile nobody declared. So the profile is pinned per spawn
//! exactly as the card and the authority tuple are, and the agent gets the body
//! without knowing a profile exists.
//!
//! Each response is READ BEFORE the next request is written: the server
//! dispatches concurrently, so pipelined writes let a read race its own write.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

/// The artifact this fixture is ingested under.
const ARTIFACT: &str = "github.com/hylla-io/prompt-profile-pin-fixture";

/// The edited body. Distinctive bytes: a shipped default, a schema string or
/// another kind's row could not be mistaken for it.
const EDITED: &str = "EDITED by the operator: summarize this function, marker 9b2e";

/// The registry coordinate a `code.function_item` node resolves to.
const FUNCTION_KEY: &str = "code.function";

struct Serve {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: i64,
}

impl Serve {
    /// Spawn `hylla serve` with `extra` flags and complete the handshake.
    fn open(config_path: &Path, extra: &[&str]) -> Self {
        let mut args = vec![
            "--config",
            config_path.to_str().expect("utf8 path"),
            "serve",
        ];
        args.extend_from_slice(extra);
        let mut child = Command::new(env!("CARGO_BIN_EXE_hylla"))
            .args(&args)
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
                "clientInfo": {"name": "prompt-profile-pin", "version": "0.1.0"},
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

    /// Call one tool and return its `structuredContent`, failing loud on any
    /// refusal so a broken exchange is never read as a completed step.
    fn call(&mut self, name: &str, arguments: Value) -> Value {
        let response = self.request(json!({
            "method": "tools/call",
            "params": {"name": name, "arguments": arguments},
        }));
        assert!(
            response.get("error").is_none(),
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

/// A `hylla.toml` naming an on-disk corpus, an isolated data dir and a live
/// embeddings declaration.
fn write_config(dir: &Path, db_path: &Path) -> std::path::PathBuf {
    let embed_base_url = hylla_test_support::fixture_server::spawn_echo_embeddings_server(
        hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM,
    );
    let config_path = dir.join("hylla.toml");
    std::fs::write(
        &config_path,
        format!(
            // `data_dir` is load-bearing: without it every spawned process opens
            // the REAL user settings.db and this test edits the operator's rows.
            "data_dir = {:?}\n\n[storage]\ndb_path = {:?}\n{}",
            dir.join("state").to_str().expect("utf8 tmp path"),
            db_path.to_str().expect("utf8 tmp path"),
            hylla_test_support::embed_content_declaration(&format!("{embed_base_url}/v1")),
        ),
    )
    .expect("write config");
    config_path
}

/// Ingest one file containing one function, leaving both unsummarized: that
/// chain is exactly what the enrichment frontier offers, leaf first.
fn ingest_fixture(dir: &Path, config_path: &Path) {
    let repo_dir = dir.join("repo");
    std::fs::create_dir_all(&repo_dir).expect("create repo dir");
    hylla_test_support::fixtures::write_rust_crate(
        &repo_dir,
        "pub fn promptprofilepintarget() -> u32 {\n    11\n}\n",
    );
    let ingest = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args([
            "--config",
            config_path.to_str().unwrap(),
            "ingest",
            "repo",
            repo_dir.to_str().unwrap(),
            // Never `full`: an enrichment route here would consume the chain
            // before the pinned serve was ever asked for a prompt.
            "--mode",
            "embeddings",
            "--artifact-id",
            ARTIFACT,
            "--branch",
            "main",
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

/// The node ids the frontier is offering now.
fn ready_node_ids(serve: &mut Serve, authority: &Value) -> Vec<String> {
    let ready = serve.call("hylla_enrichment_ready", authority.clone());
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

#[test]
fn an_edited_template_is_the_body_a_real_enrichment_run_is_handed() {
    let workdir = tempfile::tempdir().expect("tempdir");
    let db_path = workdir.path().join("hylla.sqlite3");
    let config_path = write_config(workdir.path(), &db_path);
    ingest_fixture(workdir.path(), &config_path);

    // THE EDIT — the write the FE prompt editor performs, over the real binary.
    // An unbound serve is the orchestrator's own surface, so the admin family
    // is reachable; the pinned serve below cannot reach it.
    let mut editor = Serve::open(&config_path, &[]);
    let shipped = editor.call(
        "hylla_admin_prompt_get",
        json!({"node_type": FUNCTION_KEY, "action": "summarize"}),
    )["template"]
        .as_str()
        .expect("the shipped function body")
        .to_owned();
    assert_ne!(
        shipped, EDITED,
        "the marker must differ from the body it replaces, or the read proves nothing"
    );
    editor.call(
        "hylla_admin_prompt_upsert",
        json!({"node_type": FUNCTION_KEY, "action": "summarize", "template": EDITED}),
    );
    editor.close();

    // THE RUN — a second process, pinned to the profile exactly as a spawned
    // enrichment agent's upstream is.
    let mut run = Serve::open(&config_path, &["--prompt-profile", "default"]);
    let authority = json!({
        "artifact_id": ARTIFACT,
        "branch": "main",
        "version_pin": "@LATEST",
    });

    // Pass 1: the leaf. The function is ready first; the file only enters the
    // frontier once this summary lands.
    let leaves = ready_node_ids(&mut run, &authority);
    assert!(!leaves.is_empty(), "the frontier offered nothing at all");
    let mut function_prompts = Vec::new();
    for node_id in &leaves {
        let mut args = authority.clone();
        args["node_id"] = json!(node_id);
        let context = run.call("hylla_enrichment_context", args);
        if context["node_kind"] == json!("code.function_item") {
            function_prompts.push(
                context["prompt"]
                    .as_str()
                    .unwrap_or_else(|| panic!("the pinned serve carried no prompt: {context}"))
                    .to_owned(),
            );
        }
        run.call(
            "hylla_submit_summary",
            json!({
                "artifact_id": ARTIFACT,
                "branch": "main",
                "items": [{
                    "node_id": node_id,
                    "summary": format!("grounded summary of {node_id}"),
                    "algo_provenance": "serve-prompt-profile-pin@0.1.0",
                    "algo_version": "1",
                }],
            }),
        );
    }
    assert_eq!(
        function_prompts.len(),
        1,
        "one function node: {function_prompts:?}"
    );
    for prompt in &function_prompts {
        let fence = prompt
            .rfind("⟪HYLLA_DATA⟫")
            .unwrap_or_else(|| panic!("the prompt carries no fence: {prompt}"));
        assert!(
            prompt[..fence].contains(EDITED),
            "the run was not handed the edited body as its instruction: {prompt}"
        );
    }

    // Pass 2, the CONTROL: the file that just became ready is a different kind
    // and gets the body written for FILES — so the edited body was selected by
    // this node's kind, not served to everything.
    let parents = ready_node_ids(&mut run, &authority);
    assert!(!parents.is_empty(), "the frontier did not rise");
    let mut file_prompts = Vec::new();
    for node_id in &parents {
        let mut args = authority.clone();
        args["node_id"] = json!(node_id);
        let context = run.call("hylla_enrichment_context", args);
        if context["node_kind"] == json!("file.Source") {
            file_prompts.push(
                context["prompt"]
                    .as_str()
                    .unwrap_or_else(|| panic!("the pinned serve carried no prompt: {context}"))
                    .to_owned(),
            );
        }
    }
    assert!(!file_prompts.is_empty(), "no file node became ready");
    for prompt in &file_prompts {
        assert!(
            !prompt.contains(EDITED),
            "a file node was served the body written for functions: {prompt}"
        );
    }

    run.close();
}
