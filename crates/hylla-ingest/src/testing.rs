//! Shared test-only construction of a [`ContentEmbeddingRuntime`](crate::embedding::ContentEmbeddingRuntime).
//!
//! Dozens of fixture sites across this crate's unit AND `tests/` targets must
//! attach a runtime; each minting its own would make every declared test value
//! a separate source of truth for what a content-embedding runtime looks like.
//!
//! Every runtime here embeds through Hylla's own client, `OpenAiCompat`,
//! against a loopback provider: the client is Hylla's code, so it is never
//! stood in for; only the provider is.
//!
//! Feature-gated rather than `#[cfg(test)]` because `tests/` cannot reach a
//! `cfg(test)` module, and dev-dependency-only so a shipped artifact cannot
//! contain it.

use std::num::{NonZeroU32, NonZeroUsize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use hylla_llm::{
    BatchLimits, CL100K_BASE, DeclaredWidth, FallbackPolicy, GuardConfig, OpenAiCompat,
    TokenCounter,
};
use hylla_test_support::fixture_server::{EmbeddingsReply, spawn_embeddings_server};

#[cfg(test)]
use crate::LanguageServers;
use crate::embedding::{ContentEmbeddingRuntime, EmbeddingUnits};
#[cfg(test)]
use std::collections::BTreeMap;
#[cfg(test)]
use tempfile::TempDir;

/// Real git repositories built object by object, for tests that read files
/// at a commit.
pub mod git_repo;

/// How many times this thread has tried to open a git repository through
/// this crate, so a test can show that a refusal read nothing. Per thread, so
/// tests running side by side never see each other's opens.
#[must_use]
pub fn git_opens_on_this_thread() -> u64 {
    crate::git::opens_on_this_thread()
}

/// How many times any thread has tried to open the git repository at
/// `repo_root` through this crate, for a caller that opens on a blocking
/// thread the test does not run on.
#[must_use]
pub fn git_opens_of(repo_root: &camino::Utf8Path) -> u64 {
    crate::git::opens_of(repo_root)
}

/// Test model identity. [`ContentEmbeddingRuntime::new`] demands byte-identity
/// with `Embedder::model_id`, so the same constant feeds both.
pub const MODEL: &str = "hylla-ingest-test-embedding-model";

/// Declared test vector width.
pub const DIMENSION: u32 = 8;

/// Value of every component of the fixture vector. One repeated component makes
/// a persisted row exactly predictable, so a probe can assert identity rather
/// than proximity.
const COMPONENT: f32 = 0.125;

/// Declared width in the form the SQLite vector index is configured with. A
/// store built at any other width rejects on the runtime/storage dimension
/// match before an embed is ever attempted, so a migrated site needs this
/// alongside the runtime.
#[must_use]
pub fn dimension() -> NonZeroU32 {
    NonZeroU32::new(DIMENSION).expect("nonzero test dimension")
}

/// Exact vector [`content_embedding_runtime`] produces, for probes that query
/// or assert on persisted rows.
#[must_use]
pub fn expected_vector() -> Vec<f32> {
    vec![COMPONENT; DIMENSION as usize]
}

/// Declared aggregate budget wide enough that a fixture's inputs ride ONE
/// request — these fixtures assert pipeline behaviour, never the partition.
#[must_use]
pub fn one_request_limits() -> BatchLimits {
    BatchLimits {
        max_batch_tokens: NonZeroUsize::new(usize::MAX).expect("non-zero"),
        max_batch_items: None,
        max_batch_bytes: None,
    }
}

/// The loopback provider answering every input with [`expected_vector`], one
/// per test process: it keeps no state, so every runtime may share it.
fn fixed_provider() -> &'static str {
    static PROVIDER: OnceLock<String> = OnceLock::new();
    PROVIDER.get_or_init(|| {
        spawn_embeddings_server(|call| {
            EmbeddingsReply::Vectors(call.inputs.iter().map(|_| expected_vector()).collect())
        })
        .0
    })
}

/// The loopback provider answering each input with its [`text_vector`].
fn text_provider() -> &'static str {
    static PROVIDER: OnceLock<String> = OnceLock::new();
    PROVIDER.get_or_init(|| {
        spawn_embeddings_server(|call| {
            EmbeddingsReply::Vectors(call.inputs.iter().map(|t| text_vector(t)).collect())
        })
        .0
    })
}

/// A runtime whose client is Hylla's own, dialling `base_url`.
fn runtime(
    base_url: &str,
    model: &str,
    max_input_tokens: usize,
    fallback: FallbackPolicy,
) -> ContentEmbeddingRuntime {
    let embedder = OpenAiCompat::new(
        format!("{base_url}/v1"),
        model,
        None,
        Duration::from_secs(10),
        Duration::from_secs(5),
    )
    .expect("a loopback client builds")
    .into_bounded(DeclaredWidth {
        width: dimension(),
        request: false,
    });
    ContentEmbeddingRuntime::new(
        embedder,
        GuardConfig {
            max_input_tokens,
            margin: 0,
            batch: one_request_limits(),
        },
        TokenCounter::resolve(CL100K_BASE).expect("wired tokenizer"),
        model,
        dimension(),
        fallback,
    )
    .expect("test runtime values are self-consistent")
}

/// [`content_embedding_runtime`] declaring `model` instead of [`MODEL`], at
/// the same width.
///
/// # Panics
/// On a defect in this file's own declared values.
#[must_use]
pub fn content_embedding_runtime_for_model(model: &str) -> ContentEmbeddingRuntime {
    runtime(fixed_provider(), model, 8_192, FallbackPolicy::Reject)
}

/// Deterministic vector of `text`: distinct texts get distinct vectors, so a
/// probe can prove WHICH text a persisted row embeds, not merely that one
/// exists.
#[must_use]
pub fn text_vector(text: &str) -> Vec<f32> {
    (0..DIMENSION)
        .map(|axis| {
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325 ^ u64::from(axis);
            for byte in text.bytes() {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
            // 1..=1024 in 1/1024 steps: exact in f32, never zero, so cosine
            // search stays defined on every row.
            f32::from(u16::try_from(hash % 1024).expect("below 1024") + 1) / 1024.0
        })
        .collect()
}

/// [`content_embedding_runtime`] whose vectors are [`text_vector`] of the
/// input.
#[must_use]
pub fn text_embedding_runtime() -> ContentEmbeddingRuntime {
    text_embedding_runtime_for_model(MODEL)
}

/// [`text_embedding_runtime`] declaring `model` instead of [`MODEL`], at the
/// same width, so a re-ingest can run under another embedding declaration.
#[must_use]
pub fn text_embedding_runtime_for_model(model: &str) -> ContentEmbeddingRuntime {
    runtime(text_provider(), model, 8_192, FallbackPolicy::Reject)
}

/// [`text_embedding_runtime`] with a declared token cap and fallback, for
/// capacity refusals.
#[must_use]
pub fn capped_text_embedding_runtime(
    max_input_tokens: usize,
    fallback: FallbackPolicy,
) -> ContentEmbeddingRuntime {
    runtime(text_provider(), MODEL, max_input_tokens, fallback)
}

/// [`capped_text_embedding_runtime`] under `model`, plus the count of requests
/// its own provider received, so a test can prove a refusal spent nothing.
#[must_use]
pub fn counting_text_embedding_runtime(
    model: &str,
    max_input_tokens: usize,
    fallback: FallbackPolicy,
) -> (ContentEmbeddingRuntime, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let (base_url, _) = spawn_embeddings_server(move |call| {
        counted.fetch_add(1, Ordering::SeqCst);
        EmbeddingsReply::Vectors(call.inputs.iter().map(|t| text_vector(t)).collect())
    });
    (runtime(&base_url, model, max_input_tokens, fallback), calls)
}

/// The shipped per-language unit declaration, as a host reading a freshly
/// seeded settings.db hands it to [`crate::IngestPipeline::with_embedding_units`].
///
/// # Panics
/// On a malformed shipped seed, which its own crate's tests already refuse.
#[must_use]
pub fn shipped_embedding_units() -> EmbeddingUnits {
    EmbeddingUnits::new(hylla_settings::shipped_unit_rules().expect("shipped seed parses"))
        .expect("the shipped seed declares each language once")
}

/// The shipped language set with every language declared as needing no
/// server: what a test that ingests code on a host with no server installed
/// needs, since an empty declaration refuses every code file.
///
/// # Panics
/// On a malformed shipped seed, which its own crate's tests already refuse.
#[must_use]
pub fn serverless_languages() -> crate::LanguageServers {
    crate::LanguageServers::default().with_language_requirements(serverless_requirements())
}

/// The shipped rust-analyzer declaration with its real readiness signal, for
/// integration fixtures whose subject is cross-file language-server edges.
#[must_use]
pub fn rust_analyzer() -> crate::LanguageServers {
    let shipped = hylla_settings::shipped_lsp_declarations().expect("shipped seed parses");
    let rust = shipped
        .iter()
        .find(|declaration| declaration.language() == "rust")
        .expect("rust ships a server");
    crate::LanguageServers::new([(
        "rust".to_owned(),
        rust.candidates()
            .iter()
            .map(|candidate| crate::lsp::detect::ServerCandidate {
                command: candidate.command.clone(),
                args: candidate.args.clone(),
                install_hint: candidate.install_hint.clone(),
                initialization_options: candidate.initialization_options.clone(),
                send_process_id: candidate.send_process_id,
                experimental_capabilities: candidate.experimental_capabilities.clone(),
                ready_signals: candidate
                    .ready_signals
                    .iter()
                    .map(|signal| crate::lsp::detect::ReadySignal {
                        method: signal.method.clone(),
                        when: signal.when.clone(),
                        mode: match signal.mode {
                            hylla_settings::LspReadyMode::Latest => {
                                crate::lsp::detect::ReadyMode::Latest
                            }
                            hylla_settings::LspReadyMode::Once => {
                                crate::lsp::detect::ReadyMode::Once
                            }
                        },
                    })
                    .collect(),
                ready_failures: candidate
                    .ready_failures
                    .iter()
                    .map(|failure| crate::lsp::detect::ReadyFailure {
                        method: failure.method.clone(),
                        when: failure.when.clone(),
                        message_pointer: failure.message_pointer.clone(),
                        mode: crate::lsp::detect::ReadyMode::Latest,
                    })
                    .collect(),
                missing_executable_patterns: candidate
                    .missing_executable_patterns
                    .iter()
                    .map(|pattern| crate::MissingExecutablePattern {
                        prefix: pattern.prefix.clone(),
                        suffix: pattern.suffix.clone(),
                    })
                    .collect(),
                private_home: candidate.private_home,
                linked_dirs: candidate
                    .workspace
                    .as_ref()
                    .map(|workspace| workspace.linked_dirs.clone())
                    .unwrap_or_default(),
                projects: candidate
                    .workspace
                    .as_ref()
                    .and_then(|workspace| workspace.projects.as_ref())
                    .map(|projects| crate::lsp::detect::ProjectDiscovery {
                        locate: projects.locate.clone(),
                        option: projects.option.clone(),
                    }),
                build_dir: candidate
                    .workspace
                    .as_ref()
                    .and_then(|workspace| workspace.build_dir.clone()),
                restart_on: candidate
                    .workspace
                    .as_ref()
                    .map(|workspace| workspace.restart_on.clone())
                    .unwrap_or_default(),
                query_bounds: candidate
                    .query_bounds
                    .as_ref()
                    .map(|bounds| crate::QueryBounds {
                        call_timeout: std::time::Duration::from_millis(bounds.call_timeout_ms),
                        query_deadline: std::time::Duration::from_millis(bounds.query_deadline_ms),
                    }),
            })
            .collect(),
    )])
    .with_root_markers([(
        "rust".to_owned(),
        rust.root_markers().unwrap_or_default().to_vec(),
    )])
    .with_language_requirements(serverless_requirements())
}

/// The requirements half of [`serverless_languages`], for a test that also
/// declares its own server candidates.
///
/// # Panics
/// On a malformed shipped seed, which its own crate's tests already refuse.
#[must_use]
pub fn serverless_requirements() -> Vec<(String, bool)> {
    hylla_settings::shipped_language_requirements()
        .expect("shipped seed parses")
        .into_keys()
        .map(|language| (language, false))
        .collect()
}

/// A resolved [`ContentEmbeddingRuntime`] carrying declared TEST values that
/// also EMBEDS: an ingest executes the embedder, so a runtime that only
/// constructs is not a usable fixture.
///
/// # Panics
/// On a failure that can only be a defect in this file's own declared values —
/// an unwired tokenizer, or a model/embedder mismatch.
#[must_use]
pub fn content_embedding_runtime() -> ContentEmbeddingRuntime {
    runtime(fixed_provider(), MODEL, 8_192, FallbackPolicy::Reject)
}

/// [`content_embedding_runtime`] under fallback `split`, carrying a declared
/// size — the only route a split size reaches ingest by.
///
/// # Panics
/// On a size this fixture's own cap cannot take, or a defect in its declared
/// values.
#[must_use]
pub fn split_content_embedding_runtime(chars: usize) -> ContentEmbeddingRuntime {
    runtime(fixed_provider(), MODEL, 8_192, FallbackPolicy::Split)
        .with_split_size(std::num::NonZeroUsize::new(chars).expect("positive"))
        .expect("the declared size fits this fixture's cap")
}

/// Hylla's own pdfium loader under the SHIPPED gate caps, bound at the
/// library [`hylla_test_support::pdfium`] finds, or `None` after it printed a
/// SKIP line.
///
/// pdfium is the one thing outside Hylla here; the loader is Hylla's, so tests
/// that reach a paged document go through it rather than a stand-in.
///
/// # Panics
/// As the finder does, or when binding fails.
#[must_use]
pub fn pdfium_loader_or_skip(test: &str) -> Option<&'static hylla_doc::PdfiumDocLoader> {
    // One loader per process: pdfium's bindings are a process-global that
    // binds once, so tests sharing a process must share it.
    static LOADER: OnceLock<hylla_doc::PdfiumDocLoader> = OnceLock::new();
    let lib_dir = hylla_test_support::pdfium::pdfium_lib_dir_or_skip(test)?;
    let lib_dir = camino::Utf8PathBuf::from_path_buf(lib_dir).expect("utf8 pdfium dir");
    Some(LOADER.get_or_init(|| {
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::PDF_GATE_DEFAULTS_TOML)
                .expect("shipped pdf gate definition parses"),
        );
        let caps = hylla_doc::PdfGateCaps::from_declared(
            &hylla_config::resolve_pdf_gate_caps(&cascade).expect("shipped caps resolve"),
        )
        .expect("caps fit usize");
        hylla_doc::PdfiumDocLoader::bind_at(&lib_dir, caps).expect("bind native pdfium library")
    }))
}

/// A server whose load takes a declared time and which, like
/// rust-analyzer, resolves a declaration to itself and answers every call
/// hierarchy EMPTY until that load ends. It reports the end as a status
/// notification only when asked to. A script, because how long a real
/// server loads depends on the machine and this one's load is an argument.
#[cfg(test)]
pub(crate) const LOADING_SERVER: &str = r#"
import json, re, sys, threading, time

argv = sys.argv[1:]


def option(name, default):
    if name not in argv:
        return default
    at = argv.index(name)
    value = argv[at + 1]
    del argv[at:at + 2]
    return value


# The notifications, each `{"method", "params"}`, sent in order once the load
# ends, as gopls says more after its own load message.
after_load = json.loads(option("--after-load", "[]"))
# The message whose first arrival starts the load, so a test can order the
# load after something the client does.
load_on = option("--load-on", "initialized")
load_seconds = int(argv[0]) / 1000
mute = argv[1] if len(argv) > 1 else None
# rust-analyzer reloading its workspace mid-pass: the first call-hierarchy
# question starts a reload of this long, announced as not quiescent, and is
# answered empty, as is every one until the reload ends.
reload_seconds = int(argv[2]) / 1000 if len(argv) > 2 else 0
# Which question starts the reload: its method, and text its asked line must
# hold, so one pass's question starts it and no earlier pass's does.
reload_on = argv[3] if len(argv) > 3 else "textDocument/prepareCallHierarchy"
reload_at = argv[4] if len(argv) > 4 else ""
out = threading.Lock()
docs = {}
loaded = threading.Event()
reloading = threading.Event()
loading = threading.Event()
reports_status = False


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
    with out:
        sys.stdout.buffer.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
        sys.stdout.buffer.flush()


def status(quiescent):
    if reports_status:
        write({"jsonrpc": "2.0", "method": "experimental/serverStatus",
               "params": {"health": "ok", "quiescent": quiescent}})


def load():
    status(False)
    time.sleep(load_seconds)
    loaded.set()
    status(True)
    for note in after_load:
        write({"jsonrpc": "2.0", "method": note["method"], "params": note["params"]})


def reload():
    time.sleep(reload_seconds)
    loaded.set()
    status(True)


def span(line, start, end):
    return {"start": {"line": line, "character": start},
            "end": {"line": line, "character": end}}


def declaration(uri, name):
    for number, line in enumerate(docs[uri].split("\n")):
        at = line.find("fn " + name + "(")
        if at >= 0:
            here = span(number, at + 3, at + 3 + len(name))
            return {"name": name, "kind": 12, "uri": uri,
                    "range": here, "selectionRange": here}
    return None


def name_at(uri, position):
    line = docs[uri].split("\n")[position["line"]]
    for found in re.finditer(r"\w+", line):
        if found.start() <= position["character"] <= found.end():
            return found.group()
    return None


def outgoing(item):
    if not loaded.is_set() or item["name"] != "caller":
        return []
    uri = item["uri"]
    for number, line in enumerate(docs[uri].split("\n")):
        at = line.find("callee()")
        if at >= 0 and "fn " not in line:
            return [{"to": declaration(uri, "callee"),
                     "fromRanges": [span(number, at, at + 6)]}]
    return []


def starts_reload(method, params):
    if method != reload_on:
        return False
    if not reload_at:
        return True
    at = params.get("position") or {}
    lines = docs.get(params["textDocument"]["uri"], "").split("\n")
    line = at.get("line", len(lines))
    return line < len(lines) and reload_at in lines[line]


def answer(method, params):
    if method == "initialize":
        return {"capabilities": {"definitionProvider": True,
                                 "callHierarchyProvider": True,
                                 "implementationProvider": True,
                                 "typeHierarchyProvider": True,
                                 "hoverProvider": True}}
    if reload_seconds and not reloading.is_set() and starts_reload(method, params):
        reloading.set()
        loaded.clear()
        status(False)
        threading.Thread(target=reload, daemon=True).start()
    if method == "textDocument/definition":
        at = params["position"]
        return [{"uri": params["textDocument"]["uri"],
                 "range": span(at["line"], at["character"], at["character"])}]
    if method == "textDocument/prepareCallHierarchy":
        if reload_seconds and not loaded.is_set():
            return []
        uri = params["textDocument"]["uri"]
        found = declaration(uri, name_at(uri, params["position"]) or "")
        return [found] if found else []
    if method == "callHierarchy/outgoingCalls":
        return outgoing(params["item"])
    return None


while True:
    msg = read()
    if msg is None:
        break
    method = msg.get("method")
    params = msg.get("params") or {}
    if method == "exit":
        break
    if method == "initialize":
        experimental = (params.get("capabilities") or {}).get("experimental") or {}
        reports_status = bool(experimental.get("serverStatusNotification"))
    if method == load_on and not loading.is_set():
        loading.set()
        threading.Thread(target=load, daemon=True).start()
    if method == "textDocument/didOpen":
        doc = params["textDocument"]
        docs[doc["uri"]] = doc["text"]
    if "id" in msg and method != mute:
        write({"jsonrpc": "2.0", "id": msg["id"], "result": answer(method, params)})
"#;

/// The source text [`LOADING_SERVER`] ingests in the loading-server tests: one caller and the callee it names.
#[cfg(test)]
pub(crate) const LOADING_LIB: &str =
    "pub fn caller() -> i32 {\n    callee()\n}\n\npub fn callee() -> i32 {\n    1\n}\n";

/// The shipped language declaration, for a test that declares its own
/// server candidates.
#[cfg(test)]
pub(crate) fn shipped_requirements() -> BTreeMap<String, bool> {
    hylla_settings::shipped_language_requirements().expect("shipped seed parses")
}

/// [`LOADING_SERVER`] run with `args` as a bare candidate. The script goes
/// inline, so no file has to outlive the process, and tests that start
/// several at once never share one.
#[cfg(test)]
pub(crate) fn loading_server_candidate(args: &[String]) -> crate::lsp::detect::ServerCandidate {
    let argv = ["-B".to_owned(), "-c".to_owned(), LOADING_SERVER.to_owned()]
        .into_iter()
        .chain(args.iter().cloned())
        .collect();
    crate::lsp::detect::ServerCandidate::new("python3", argv)
}

/// The arguments that make [`LOADING_SERVER`] send `notes`, each a method
/// and its params, in this order once its load ends.
#[cfg(test)]
pub(crate) fn after_load(notes: &[(&str, serde_json::Value)]) -> [String; 2] {
    let notes: Vec<serde_json::Value> = notes
        .iter()
        .map(|(method, params)| serde_json::json!({"method": method, "params": params}))
        .collect();
    [
        "--after-load".to_owned(),
        serde_json::Value::Array(notes).to_string(),
    ]
}

/// The arguments that make [`LOADING_SERVER`] start its load when the first
/// `method` message arrives rather than at `initialized`.
#[cfg(test)]
pub(crate) fn load_on(method: &str) -> [String; 2] {
    ["--load-on".to_owned(), method.to_owned()]
}

/// [`LOADING_SERVER`] run with `args`, declared as the rust server.
#[cfg(test)]
pub(crate) fn scripted_server(
    dir: &TempDir,
    args: &[String],
    declare: impl FnOnce(crate::lsp::detect::ServerCandidate) -> crate::lsp::detect::ServerCandidate,
) -> LanguageServers {
    let script = dir.path().join("loading_server.py");
    std::fs::write(&script, LOADING_SERVER).expect("write server script");
    let argv = ["-B".to_owned(), script.to_string_lossy().into_owned()]
        .into_iter()
        .chain(args.iter().cloned())
        .collect();
    LanguageServers::new([(
        "rust".to_owned(),
        vec![declare(crate::lsp::detect::ServerCandidate::new(
            "python3", argv,
        ))],
    )])
    .with_language_requirements(shipped_requirements())
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use hylla_blob_fs::FsBlobStore;
    use hylla_doc::PdfiumDocLoader;
    use hylla_model::{ArtifactRef, Scope, Snapshot};
    use hylla_storage::Storage;
    use hylla_storage_sqlite::SqliteStorage;
    use tempfile::TempDir;

    use super::*;
    use crate::IngestPipeline;
    use crate::embedding::ContentFallback;

    #[test]
    fn content_embedding_runtime_carries_declared_test_values() {
        let runtime = content_embedding_runtime();

        assert_eq!(runtime.model(), MODEL);
        assert_eq!(runtime.embedder().model_id(), MODEL);
        assert_eq!(runtime.dimension().get(), DIMENSION);
        assert_eq!(runtime.guard().effective_cap(), 8_192);
        assert_eq!(runtime.token_counter().tokenizer_name(), CL100K_BASE);
        assert_eq!(runtime.fallback(), ContentFallback::Reject);
    }

    #[tokio::test]
    async fn content_embedding_runtime_executes_an_embed_at_the_declared_width() {
        let runtime = content_embedding_runtime();

        let vectors = runtime
            .embedder()
            .embed(&["alpha", "beta"])
            .await
            .expect("the loopback provider answers");

        assert_eq!(vectors, vec![expected_vector(), expected_vector()]);
        assert_eq!(vectors[0].len(), DIMENSION as usize);
    }

    /// One real ingest through the shared runtime, yielding the store, the
    /// scope it wrote under, and the ingest's own reported prepared count.
    async fn ingest_with_shared_runtime() -> (SqliteStorage, ArtifactRef, u64) {
        let storage = SqliteStorage::open_in_memory().await.expect("open SQLite");
        storage
            .configure_embedding_dim(dimension())
            .expect("configure embedding dimension before schema");
        storage.ensure_schema().await.expect("ensure schema");

        let blob_dir = TempDir::new().expect("blob tempdir");
        let blobs = FsBlobStore::new(
            Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf()).expect("utf8 blob tempdir"),
        );
        let repo_dir = TempDir::new().expect("repo tempdir");
        std::fs::write(
            repo_dir.path().join("lib.rs"),
            "/// A tiny embeddable item.\npub fn answer() -> u32 { 42 }\n",
        )
        .expect("write fixture source");
        let repo =
            Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).expect("utf8 repo tempdir");

        let artifact = ArtifactRef::new("example/testing-runtime", "main").expect("artifact");
        let report = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(serverless_languages())
            .with_content_embedding(content_embedding_runtime())
            .with_embedding_units(shipped_embedding_units())
            .ingest(
                &repo,
                artifact.clone(),
                Snapshot::committed(1).expect("committed snapshot"),
            )
            .await
            .expect("ingest through the shared runtime succeeds");

        let prepared = report
            .embedding
            .prepared_count()
            .expect("configured runtime reports preparation");
        assert!(prepared > 0, "fixture must produce provider-ready content");
        assert_eq!(report.embedding.embedded(), Some(prepared));

        (storage, artifact, prepared)
    }

    /// Probe width: strictly above the expected row count, because a `k` equal
    /// to it cannot distinguish "all rows" from "truncated at k".
    fn probe_k(prepared: u64) -> NonZeroU32 {
        NonZeroU32::new(u32::try_from(prepared).expect("prepared count fits u32") + 8)
            .expect("nonzero probe k")
    }

    #[tokio::test]
    async fn content_embedding_runtime_ingest_persists_vectors_at_the_declared_width() {
        let (storage, artifact, prepared) = ingest_with_shared_runtime().await;

        let hits = storage
            .vector()
            .expect("configured vector capability")
            .top_k(
                &expected_vector(),
                probe_k(prepared),
                Some(&Scope::Artifact(artifact)),
            )
            .await
            .expect("real vector query");
        assert_eq!(
            u64::try_from(hits.len()).expect("hit count"),
            prepared,
            "every prepared node is queryable as a persisted row"
        );
    }

    /// Locks the COMPOSITION a count cannot: the components an ingest PERSISTED
    /// are the ones the runtime PRODUCED, so a path that zeroes or corrupts a
    /// vector between `Embedder::embed` and the write cannot stay green.
    ///
    /// Cosine similarity is the only production read of a stored vector —
    /// `SearchHit` carries no components — so a probe along each basis
    /// direction returns exactly that component of the NORMALIZED stored
    /// vector. Magnitude is unreachable through this surface: cosine is
    /// scale-invariant.
    #[tokio::test]
    async fn content_embedding_runtime_ingest_persists_the_produced_components() {
        let (storage, artifact, prepared) = ingest_with_shared_runtime().await;
        let produced = expected_vector();
        let norm = produced.iter().map(|c| c * c).sum::<f32>().sqrt();

        for axis in 0..DIMENSION as usize {
            let mut basis = vec![0.0_f32; DIMENSION as usize];
            basis[axis] = 1.0;
            let expected = produced[axis] / norm;

            let hits = storage
                .vector()
                .expect("configured vector capability")
                .top_k(
                    &basis,
                    probe_k(prepared),
                    Some(&Scope::Artifact(artifact.clone())),
                )
                .await
                .expect("real vector query");
            assert_eq!(u64::try_from(hits.len()).expect("hit count"), prepared);

            for hit in hits {
                assert!(
                    (hit.score - expected).abs() < 1e-6,
                    "node {} persisted component {axis} as {} normalized; runtime produced {expected}",
                    hit.id,
                    hit.score
                );
            }
        }
    }
}
