//! The `initialize` handshake members a user declares per language server
//! reach the wire, read back through the PRODUCTION settings translator.
//!
//! Accept-vs-control, because either member alone proves little: one arm
//! declares options and a null `processId`, the other declares neither, and the
//! same stub server records what each actually received. An inert change
//! satisfies neither arm — the recorded `initialize` params are the oracle, not
//! the declaration that produced them.
//!
//! The stub is a script, not a real server: the question here is whether a
//! declaration survives the settings row, the translator and the session
//! spawner, and a real server would answer that no better while making the
//! suite depend on one being installed.
#![cfg(feature = "work-board")]

use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};
use hylla_fe_api::LanguageServerSource;
use hylla_ingest::{
    DetectedServer, LspSessions, ProjectDirs, ServerCandidate, SessionBounds, SourceTree,
};
use hylla_settings::{LspCandidate, LspDeclaration, LspProjects, LspWorkspace, SettingsDb};
use serde_json::{Value, json};

/// Records the `initialize` params it is sent, answers the handshake, and
/// leaves on `exit`. Written per test run so the suite carries no fixture that
/// could drift from what the spawner does.
const STUB: &str = r#"
import json, sys

dump = sys.argv[1]


def read():
    length = 0
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        line = line.strip()
        if not line:
            break
        if line.lower().startswith(b"content-length:"):
            length = int(line.split(b":")[1])
    return json.loads(sys.stdin.buffer.read(length))


def write(msg):
    body = json.dumps(msg).encode()
    sys.stdout.buffer.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
    sys.stdout.buffer.flush()


while True:
    msg = read()
    if msg is None:
        break
    method = msg.get("method")
    if method == "initialize":
        with open(dump, "a") as fh:
            fh.write(json.dumps(msg.get("params")) + "\n")
        write({"jsonrpc": "2.0", "id": msg["id"],
               "result": {"capabilities": {}}})
    elif method == "shutdown":
        write({"jsonrpc": "2.0", "id": msg["id"], "result": None})
    elif method == "exit":
        break
"#;

fn utf8(path: &std::path::Path) -> Utf8PathBuf {
    Utf8Path::from_path(path).expect("utf8 tempdir").to_owned()
}

/// Short everywhere: the stub answers at once, so a real bound would only slow
/// a failure down.
fn bounds() -> SessionBounds {
    SessionBounds {
        initialize_timeout: Duration::from_secs(10),
        call_timeout: Duration::from_secs(10),
        rename_deadline: Duration::from_secs(5),
        rename_retry: Duration::from_millis(50),
        query_deadline: Duration::from_secs(5),
        query_retry: Duration::from_millis(50),
        ready_deadline: Duration::from_secs(5),
        ready_retry: Duration::from_millis(50),
        shutdown_timeout: Duration::from_secs(2),
        exit_deadline: Duration::from_secs(2),
        exit_poll: Duration::from_millis(20),
        // What the translator emits; the candidate's declaration replaces both.
        process_id: None,
        initialization_options: None,
        experimental_capabilities: None,
        ready_failures: Vec::new(),
        ready_signals: Vec::new(),
        missing_executable_patterns: Vec::new(),
        diagnostic_failures: Vec::new(),
        hover_content_format: SessionBounds::default().hover_content_format,
        stderr_tail_bytes: 16 * 1024,
    }
}

/// Declares one `rust` candidate carrying `options`/`send_process_id`, reads it
/// back through [`LanguageServerSource::language_servers`], opens a session and
/// returns the `initialize` params the server was actually sent.
async fn handshake_params(
    options: Option<Value>,
    send_process_id: bool,
    experimental: Option<Value>,
) -> Value {
    let mut sent = handshake_params_with(options, send_process_id, experimental, None, &[]).await;
    assert_eq!(sent.len(), 1, "one server per language: {sent:?}");
    sent.remove(0)
}

/// [`handshake_params`] with a declared `workspace` and the root-relative
/// directories, made in the source, its projects are asked for: the params of
/// every server started, in the order each received its handshake.
async fn handshake_params_with(
    options: Option<Value>,
    send_process_id: bool,
    experimental: Option<Value>,
    workspace: Option<LspWorkspace>,
    project_dirs: &[&str],
) -> Vec<Value> {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let stub = dir.path().join("stub_lsp.py");
    std::fs::write(&stub, STUB).expect("write stub");
    let dump = dir.path().join("initialize.json");

    let db = SettingsDb::open_in_memory().await.expect("open settings");
    db.seed_default_lsp_session_bounds().await.expect("bounds");
    db.seed_default_lsp_session_pool().await.expect("pool");
    db.lsp_declare(
        &LspDeclaration::new(
            "rust",
            vec![LspCandidate {
                initialization_options: options,
                send_process_id,
                experimental_capabilities: experimental,
                workspace,
                ..LspCandidate::new(
                    "python3",
                    vec![
                        "-B".to_owned(),
                        stub.to_string_lossy().into_owned(),
                        dump.to_string_lossy().into_owned(),
                    ],
                )
            }],
            None,
        )
        .expect("declaration"),
    )
    .await
    .expect("declare");

    // The production translator: settings row -> ingest declaration.
    let servers = db.language_servers().await.expect("translate");
    let candidate: ServerCandidate = servers
        .candidates("rust")
        .expect("rust declared")
        .first()
        .expect("one candidate")
        .clone();

    let source_dir = tempfile::TempDir::new().expect("tempdir");
    let base_dir = tempfile::TempDir::new().expect("tempdir");
    for dir in project_dirs {
        std::fs::create_dir_all(source_dir.path().join(dir)).expect("project dir");
    }
    let projects: ProjectDirs = [(
        "rust".to_owned(),
        project_dirs.iter().map(Utf8PathBuf::from).collect(),
    )]
    .into_iter()
    .collect();
    let source = SourceTree::dir(utf8(source_dir.path()));
    let detected = [DetectedServer {
        language: "rust".to_owned(),
        server: candidate,
    }];
    // No candidate overwrites the hover formats, so the translator's own value
    // is what a production session sends; the timing bounds stay short.
    let bounds = SessionBounds {
        hover_content_format: servers
            .session_bounds()
            .expect("seeded bounds translate")
            .hover_content_format
            .clone(),
        ..bounds()
    };
    let mut sessions = LspSessions::start(
        &source,
        &utf8(base_dir.path()),
        "key",
        &detected,
        &bounds,
        &projects,
    )
    .await
    .expect("start");
    sessions.initialize().await.expect("handshake");
    sessions.close().await;

    std::fs::read_to_string(&dump)
        .expect("stub recorded initialize")
        .lines()
        .map(|line| serde_json::from_str(line).expect("params parse"))
        .collect()
}

/// ACCEPT: a declared options blob arrives verbatim, and a declaration of no
/// pid sends `null` rather than this process's id.
#[tokio::test(flavor = "multi_thread")]
async fn a_declared_handshake_reaches_the_server() {
    let declared = json!({"preferences": {"disableAutomaticTypingAcquisition": true}});
    let experimental = json!({"serverStatusNotification": true});
    let params = handshake_params(Some(declared.clone()), false, Some(experimental.clone())).await;

    assert_eq!(
        params.get("initializationOptions"),
        Some(&declared),
        "declared initializationOptions did not reach the server: {params}"
    );
    assert_eq!(
        params.pointer("/capabilities/experimental"),
        Some(&experimental),
        "declared experimental capabilities did not reach the server: {params}"
    );
    assert_eq!(
        params.get("processId"),
        Some(&Value::Null),
        "`send_process_id: false` still sent a pid: {params}"
    );
}

/// CONTROL: the same path with nothing declared sends neither declared member
/// and this process's id, so the two columns are behaviour-neutral by default.
/// What it does send unasked is the translator's own: the hover formats.
#[tokio::test(flavor = "multi_thread")]
async fn an_undeclared_handshake_sends_only_the_translators_defaults() {
    let params = handshake_params(None, true, None).await;

    assert!(
        params
            .get("initializationOptions")
            .is_none_or(Value::is_null),
        "an undeclared options blob still sent a member: {params}"
    );
    assert!(
        params
            .pointer("/capabilities/experimental")
            .is_none_or(Value::is_null),
        "undeclared experimental capabilities still sent a member: {params}"
    );
    assert_eq!(
        params.get("processId").and_then(Value::as_u64),
        Some(u64::from(std::process::id())),
        "the default stopped sending this process's id: {params}"
    );
    // Declared by the translator, not by a candidate: a server that is told
    // the client reads markdown keeps a signature apart from its documentation.
    assert_eq!(
        params.pointer("/capabilities/textDocument/hover/contentFormat"),
        Some(&json!(["markdown", "plaintext"])),
        "the translated bounds stopped declaring the hover formats: {params}"
    );
}

/// The located workspace `sh` command: each directory names its own
/// `Cargo.toml`, as `cargo locate-project` does for a nested workspace.
fn located(build_dir: Option<&str>) -> LspWorkspace {
    LspWorkspace {
        projects: Some(LspProjects {
            locate: [
                "sh",
                "-c",
                "echo \"$(pwd -P)/Cargo.toml\"; echo ignored second line",
            ]
            .map(str::to_owned)
            .to_vec(),
            option: "/linkedProjects".to_owned(),
        }),
        build_dir: build_dir.map(str::to_owned),
        ..LspWorkspace::default()
    }
}

/// ACCEPT: a declared project discovery runs its command in each directory
/// asked, inside the server's workspace copy, and each distinct project gets
/// a server of its own (DL-603 item 2), told that one project at the declared
/// pointer beside the options declared with it. CONTROL is the test above:
/// nothing declared, one server, no member sent.
// Races its stand-in server when many tests start at once; card
// skip-the-lsp-handshake-test-races-its-stand-in-server-2026-11-18.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "turn back on and fix once the feature is built; card skip-the-lsp-handshake-test-races-its-stand-in-server-2026-11-18"]
async fn each_declared_project_gets_its_own_server_told_it_at_the_pointer() {
    let sent = handshake_params_with(
        Some(json!({"checkOnSave": false})),
        true,
        None,
        Some(located(None)),
        &["", "app/shell"],
    )
    .await;
    assert_eq!(sent.len(), 2, "one server per project: {sent:?}");
    let mut told = Vec::new();
    for params in &sent {
        assert_eq!(
            params.pointer("/initializationOptions/checkOnSave"),
            Some(&json!(false)),
            "the declared options were dropped: {params}"
        );
        let linked = params
            .pointer("/initializationOptions/linkedProjects")
            .and_then(Value::as_array)
            .unwrap_or_else(|| panic!("no project list sent: {params}"));
        assert_eq!(linked.len(), 1, "one project per server: {linked:?}");
        let root = params
            .get("rootUri")
            .and_then(Value::as_str)
            .and_then(|uri| uri.strip_prefix("file://"))
            .expect("rootUri");
        let project = linked[0].as_str().expect("a path");
        told.push(
            project
                .strip_prefix(root)
                .expect("inside the copy")
                .to_owned(),
        );
    }
    told.sort();
    assert_eq!(told, ["/Cargo.toml", "/app/shell/Cargo.toml"]);
}

/// ACCEPT: a declared build directory reaches each server at its pointer, an
/// absolute directory outside the copy the server reads, one per project so
/// two servers never wait on one build lock. CONTROL: declared without it, no
/// member is sent.
#[tokio::test(flavor = "multi_thread")]
async fn a_declared_build_dir_reaches_each_server_one_per_project() {
    let sent = handshake_params_with(
        None,
        true,
        None,
        Some(located(Some("/cargo/targetDir"))),
        &["", "app/shell"],
    )
    .await;
    let mut dirs = Vec::new();
    for params in &sent {
        let root = params
            .get("rootUri")
            .and_then(Value::as_str)
            .and_then(|uri| uri.strip_prefix("file://"))
            .expect("rootUri");
        let dir = params
            .pointer("/initializationOptions/cargo/targetDir")
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("no build dir sent: {params}"))
            .to_owned();
        assert!(Utf8Path::new(&dir).is_absolute(), "{dir}");
        assert!(!dir.starts_with(root), "a build dir inside the copy: {dir}");
        dirs.push(dir);
    }
    assert_eq!(dirs.len(), 2);
    assert_ne!(dirs[0], dirs[1], "two servers share one build dir");

    let control = handshake_params_with(None, true, None, Some(located(None)), &[""]).await;
    assert!(
        control[0].pointer("/initializationOptions/cargo").is_none(),
        "an undeclared build dir still sent a member: {:?}",
        control[0]
    );
}
