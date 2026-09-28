//! WHERE AN MCP INGEST OVER THE REAL `hylla serve` BINARY STORES ITS BLOBS.
//!
//! Only a PDF makes an ingest write blobs, so every test here ingests a real one with pdfium
//! wired. A call naming no `blob_root` must store under the data dir `serve` resolved and never
//! under the dir `serve` was started from; a call naming one must store there and nowhere else.
//!
//! pdfium comes from `HYLLA_DOC__PDFIUM_LIB_PATH` when set, else the vendored library. With
//! neither the tests SKIP loudly, and FAIL when `HYLLA_REQUIRE_PDFIUM` is set.
//!
//! `vendor/` is gitignored and hosted CI sets no pdfium, so in CI both tests SKIP. There they
//! are the only guard of `serve`'s blob-root wiring: no other test sees where a served ingest
//! stores its blobs.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

const LIB_KEY: &str = "HYLLA_DOC__PDFIUM_LIB_PATH";

/// The pdfium library to hand `serve`, or `None` to skip.
fn pdfium() -> Option<PathBuf> {
    if let Some(declared) = std::env::var_os(LIB_KEY) {
        return Some(PathBuf::from(declared));
    }
    let vendored = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/pdfium/lib");
    if let Some(lib) = ["libpdfium.dylib", "libpdfium.so"]
        .iter()
        .map(|name| vendored.join(name))
        .find(|lib| lib.is_file())
    {
        return Some(lib);
    }
    assert!(
        std::env::var_os("HYLLA_REQUIRE_PDFIUM").is_none(),
        "HYLLA_REQUIRE_PDFIUM is set but no pdfium library was found"
    );
    None
}

struct Setup {
    root: tempfile::TempDir,
    config: PathBuf,
    repo: PathBuf,
    /// The dir `serve` is started in. Nothing may land here.
    cwd: tempfile::TempDir,
}

impl Setup {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("tempdir");
        let config = root.path().join("hylla.toml");
        let repo = root.path().join("repo");
        std::fs::create_dir_all(&repo).expect("repo dir");
        std::fs::write(
            repo.join("paper.pdf"),
            hylla_test_support::pdf::minimal_pdf_bytes("where do blobs go"),
        )
        .expect("write the pdf");
        // A PDF's text is embeddable content, so the ingest needs a provider that answers.
        let embed = hylla_test_support::fixture_server::spawn_echo_embeddings_server(
            hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM,
        );
        std::fs::write(
            &config,
            format!(
                "data_dir = {:?}\n\n[storage]\ndb_path = \":memory:\"\n\n{}",
                root.path().join("state").to_str().expect("utf8"),
                hylla_test_support::embed_content_declaration(&format!("{embed}/v1")),
            ),
        )
        .expect("write config");
        Self {
            root,
            config,
            repo,
            cwd: tempfile::tempdir().expect("cwd tempdir"),
        }
    }

    fn data_blobs(&self) -> PathBuf {
        self.root.path().join("state/blobs")
    }

    /// One `hylla_ingest` of the PDF over `serve`, naming `blob_root` only when given.
    fn ingest(&self, pdfium: &Path, blob_root: Option<&Path>) -> Value {
        let mut arguments = json!({
            "repo": self.repo.to_str().expect("utf8"),
            "artifact_id": "github.com/hylla-io/serve-blob-root",
            "branch": "main",
            "version": "0.0.1",
            "mode": "embeddings",
            "artifact_type": "paper",
            "prompt_profile": "default",
        });
        if let Some(root) = blob_root {
            arguments["blob_root"] = json!(root.to_str().expect("utf8"));
        }
        let mut child = Command::new(env!("CARGO_BIN_EXE_hylla"))
            .args(["--config", self.config.to_str().expect("utf8"), "serve"])
            .current_dir(self.cwd.path())
            .env(LIB_KEY, pdfium)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn hylla serve");
        let mut stdin = child.stdin.take().expect("stdin");
        for message in [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "serve-blob-root", "version": "0.1.0"},
            }}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
                "name": "hylla_ingest",
                "arguments": arguments,
            }}),
        ] {
            writeln!(stdin, "{message}").expect("write to serve");
        }
        stdin.flush().expect("flush");

        let stdout = child.stdout.take().expect("stdout");
        let mut response = None;
        for line in BufReader::new(stdout).lines() {
            let value: Value = serde_json::from_str(&line.expect("line")).expect("JSON-RPC line");
            if value.get("id") == Some(&json!(2)) {
                response = Some(value);
                break;
            }
        }
        drop(stdin);
        let output = child.wait_with_output().expect("wait for serve");
        let response = response.unwrap_or_else(|| {
            panic!(
                "no answer; stderr={}",
                String::from_utf8_lossy(&output.stderr)
            )
        });
        assert!(
            response.get("error").is_none() && response["result"]["isError"] != json!(true),
            "the ingest failed: {response}"
        );
        response
    }
}

/// Every file under `dir`, relative to it; empty when `dir` does not exist.
fn files_under(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(at) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&at) else {
            continue;
        };
        for entry in entries {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(
                    path.strip_prefix(dir)
                        .expect("under dir")
                        .display()
                        .to_string(),
                );
            }
        }
    }
    out.sort();
    out
}

/// Names no `blob_root`: every blob lands in `blobs/` under the data dir, and the dir `serve` was
/// started from stays empty.
#[test]
fn an_mcp_pdf_ingest_naming_no_blob_root_stores_under_the_data_dir_not_the_cwd() {
    let Some(pdfium) = pdfium() else {
        eprintln!("SKIP: no pdfium library ({LIB_KEY} unset, none vendored)");
        return;
    };
    let s = Setup::new();
    s.ingest(&pdfium, None);

    let stored = files_under(&s.data_blobs());
    assert!(!stored.is_empty(), "no blob reached the data dir");
    assert!(stored.iter().all(|f| f.starts_with("blobs/")), "{stored:?}");
    assert_eq!(
        files_under(s.cwd.path()),
        Vec::<String>::new(),
        "serve wrote into the dir it was started from"
    );
}

/// Names a `blob_root`: every blob lands there, and neither the data dir's store nor the dir
/// `serve` was started from receives one.
#[test]
fn an_mcp_pdf_ingest_naming_a_blob_root_stores_there_only() {
    let Some(pdfium) = pdfium() else {
        eprintln!("SKIP: no pdfium library ({LIB_KEY} unset, none vendored)");
        return;
    };
    let s = Setup::new();
    let declared = s.root.path().join("declared");
    s.ingest(&pdfium, Some(&declared));

    assert!(
        !files_under(&declared).is_empty(),
        "no blob reached the declared root"
    );
    assert_eq!(
        files_under(&s.data_blobs()),
        Vec::<String>::new(),
        "the data dir's store overrode the caller's"
    );
    assert_eq!(files_under(s.cwd.path()), Vec::<String>::new());
}
