//! Shared test-only construction of a [`ContentEmbeddingRuntime`](crate::embedding::ContentEmbeddingRuntime).
//!
//! Dozens of fixture sites across this crate's unit AND `tests/` targets must
//! attach a runtime; each minting its own would make every declared test value
//! a separate source of truth for what a content-embedding runtime looks like.
//!
//! Pipeline fixtures answer in memory behind the bounded embedder. Transport
//! tests construct their own HTTP clients and providers.
//!
//! Feature-gated rather than `#[cfg(test)]` because `tests/` cannot reach a
//! `cfg(test)` module, and dev-dependency-only so a shipped artifact cannot
//! contain it.

use std::num::{NonZeroU32, NonZeroUsize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use hylla_llm::{
    BatchLimits, BoundedEmbedder, CL100K_BASE, Embedder, FallbackPolicy, GuardConfig, TokenCounter,
};

use crate::LanguageServers;
use crate::embedding::{ContentEmbeddingRuntime, EmbeddingUnits};
use crate::lsp::detect::ServerCandidate;
use std::collections::BTreeMap;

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

type CapturedInputs = Arc<Mutex<Vec<Vec<String>>>>;

enum Reply {
    Fixed,
    Text,
    CountedText(Arc<AtomicUsize>),
    Recorded {
        salt: &'static str,
        inputs: CapturedInputs,
    },
    CountedFixed {
        vector: Vec<f32>,
        calls: Arc<AtomicUsize>,
    },
}

struct Echo {
    model: String,
    reply: Reply,
}

#[async_trait::async_trait]
impl Embedder for Echo {
    async fn embed(&self, inputs: &[&str]) -> Result<Vec<Vec<f32>>, hylla_llm::LlmError> {
        match &self.reply {
            Reply::Fixed => return Ok(vec![expected_vector(); inputs.len()]),
            Reply::Text => {}
            Reply::CountedText(calls) => {
                calls.fetch_add(1, Ordering::SeqCst);
            }
            Reply::Recorded { salt, inputs: seen } => {
                seen.lock()
                    .expect("inputs")
                    .push(inputs.iter().map(|s| (*s).to_owned()).collect());
                return Ok(inputs
                    .iter()
                    .map(|t| text_vector(&format!("{salt}{t}")))
                    .collect());
            }
            Reply::CountedFixed { vector, calls } => {
                calls.fetch_add(1, Ordering::SeqCst);
                return Ok(vec![vector.clone(); inputs.len()]);
            }
        }
        Ok(inputs.iter().map(|t| text_vector(t)).collect())
    }

    fn model_id(&self) -> &str {
        &self.model
    }
}

fn bounded(model: &str, reply: Reply) -> BoundedEmbedder {
    BoundedEmbedder::from_double_for_tests(
        Arc::new(Echo {
            model: model.to_owned(),
            reply,
        }),
        Duration::from_secs(5),
    )
}

/// Answer each input with `vector` and count one request per batch.
#[must_use]
pub fn counting_fixed_embedder(
    model: &str,
    vector: Vec<f32>,
) -> (BoundedEmbedder, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let reply = Reply::CountedFixed {
        vector,
        calls: calls.clone(),
    };
    (bounded(model, reply), calls)
}

#[cfg(test)]
pub(crate) fn counting_zero_embedder(model: &str) -> (BoundedEmbedder, Arc<AtomicUsize>) {
    counting_fixed_embedder(model, vec![0.0; 2])
}

fn runtime(
    reply: Reply,
    model: &str,
    max_input_tokens: usize,
    fallback: FallbackPolicy,
) -> ContentEmbeddingRuntime {
    let embedder = bounded(model, reply);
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
    runtime(Reply::Fixed, model, 8_192, FallbackPolicy::Reject)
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
    runtime(Reply::Text, model, 8_192, FallbackPolicy::Reject)
}

/// [`text_embedding_runtime`] with a declared token cap and fallback, for
/// capacity refusals.
#[must_use]
pub fn capped_text_embedding_runtime(
    max_input_tokens: usize,
    fallback: FallbackPolicy,
) -> ContentEmbeddingRuntime {
    runtime(Reply::Text, MODEL, max_input_tokens, fallback)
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
    (
        runtime(
            Reply::CountedText(calls.clone()),
            model,
            max_input_tokens,
            fallback,
        ),
        calls,
    )
}

/// A runtime under `model` whose vectors are [`text_vector`] of `salt` and
/// the input, plus every input its own provider received, call by call. Two
/// salts give one text two vectors, so a test can tell a vector copied from an
/// earlier ingest from one made again.
#[must_use]
pub fn recording_text_embedding_runtime(
    model: &str,
    salt: &'static str,
) -> (ContentEmbeddingRuntime, Arc<Mutex<Vec<Vec<String>>>>) {
    recording_runtime(model, salt, FallbackPolicy::Reject)
}

pub(crate) fn recording_runtime(
    model: &str,
    salt: &'static str,
    fallback: FallbackPolicy,
) -> (ContentEmbeddingRuntime, CapturedInputs) {
    let inputs = CapturedInputs::default();
    let reply = Reply::Recorded {
        salt,
        inputs: inputs.clone(),
    };
    (runtime(reply, model, 8_192, fallback), inputs)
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

/// The attaching kinds the shipped unit rules declare, as a host reading a
/// freshly seeded settings.db hands them to
/// [`crate::FileParser::with_attaching`].
///
/// # Panics
/// On a malformed shipped seed, which its own crate's tests already refuse.
#[must_use]
pub fn shipped_attaching() -> crate::parser::Attaching {
    crate::parser::Attaching::of_rules(
        &hylla_settings::shipped_unit_rules().expect("shipped seed parses"),
    )
}

/// A parser that cuts items as a freshly seeded store declares them.
#[must_use]
pub fn shipped_parser() -> crate::FileParser {
    crate::FileParser::with_attaching(shipped_attaching())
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

/// Panics when nextest runs this test outside its `real-server` group. A
/// test that starts a real language server runs in that group, which
/// `.config/nextest.toml` fills by exact test name, so two real servers never
/// index on the same cores at once and miss their ready deadlines. Each helper
/// that hands a test a real server's declaration calls this. Under a plain
/// `cargo test`, which sets no group, it passes.
///
/// # Panics
/// Under nextest, when this test's group is not `real-server`.
pub fn assert_in_real_server_group() {
    if let Err(refusal) =
        real_server_group(hylla_config::nextest_env::nextest_test_group().as_deref())
    {
        panic!("{refusal}");
    }
}

/// `Err` naming the fix when nextest runs a test in any group (`@global` when
/// in none) but `real-server`. No group, as under a plain `cargo test` or a
/// nextest older than 0.9.90, passes.
fn real_server_group(group: Option<&str>) -> Result<(), String> {
    match group {
        Some(group) if group != "real-server" => Err(format!(
            "this test starts a real language server in nextest's {group} group: name it in a \
             `real-server` group override of `.config/nextest.toml`, as the tests there are"
        )),
        _ => Ok(()),
    }
}

/// The shipped rust-analyzer declaration with its real readiness signal, for
/// integration fixtures whose subject is cross-file language-server edges.
/// The test must run in nextest's `real-server` group
/// ([`assert_in_real_server_group`]).
#[must_use]
pub fn rust_analyzer() -> crate::LanguageServers {
    assert_in_real_server_group();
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
                #[cfg(test)]
                peer: None,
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
                        ready_deadline: bounds
                            .ready_deadline_ms
                            .map(std::time::Duration::from_millis),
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
    runtime(Reply::Fixed, MODEL, 8_192, FallbackPolicy::Reject)
}

/// [`content_embedding_runtime`] under fallback `split`, carrying a declared
/// size — the only route a split size reaches ingest by.
///
/// # Panics
/// On a size this fixture's own cap cannot take, or a defect in its declared
/// values.
#[must_use]
pub fn split_content_embedding_runtime(chars: usize) -> ContentEmbeddingRuntime {
    runtime(Reply::Fixed, MODEL, 8_192, FallbackPolicy::Split)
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

/// The scripted language server, `src/bin/scripted_server.rs`, which these
/// tests start as a child process: a server whose load takes a declared time
/// and which, like rust-analyzer, resolves a declaration to itself and
/// answers every call hierarchy EMPTY until that load ends. Its load is an
/// argument, because how long a real server loads depends on the machine.
///
/// Cargo builds the program beside the package's test programs, one folder
/// above them, whenever it builds the package's integration tests. So only
/// `hylla-ingest`'s own test targets find it; a test of another crate does
/// not.
///
/// # Panics
/// When the program is not built, naming it and the build that makes it.
#[must_use]
pub fn scripted_server_program() -> String {
    let name = format!(
        "hylla-ingest-scripted-server{}",
        std::env::consts::EXE_SUFFIX
    );
    let test = std::env::current_exe().expect("this test program's own path");
    let program = hylla_test_support::test_profile_dir(&test).join(&name);
    assert!(
        program.is_file(),
        "the scripted language server {} is missing for {}: a run of this \
         crate's lib tests alone (`--lib`) does not build it; build it with \
         `cargo build --locked -p hylla-ingest --features test-doubles --bin \
         hylla-ingest-scripted-server`, or run the tests without `--lib`",
        program.display(),
        test.display()
    );
    program
        .into_os_string()
        .into_string()
        .expect("a UTF-8 build folder")
}

/// The source text the scripted server ingests in the loading-server tests: one caller and the callee it names.
#[cfg(test)]
pub(crate) const LOADING_LIB: &str =
    "pub fn caller() -> i32 {\n    callee()\n}\n\npub fn callee() -> i32 {\n    1\n}\n";

/// The shipped language declaration, for a test that declares its own
/// server candidates.
///
/// # Panics
/// On a malformed shipped seed, which its own crate's tests already refuse.
#[must_use]
pub fn shipped_requirements() -> BTreeMap<String, bool> {
    hylla_settings::shipped_language_requirements().expect("shipped seed parses")
}

/// The [scripted server](scripted_server_program) run with `args` as a bare
/// candidate.
#[must_use]
pub fn loading_server_candidate(args: &[String]) -> ServerCandidate {
    ServerCandidate::new(scripted_server_program(), args.to_vec())
}

/// `candidate` declaring rust-analyzer's own ready signal, by which the
/// scripted server reports the end of its load.
#[must_use]
pub fn quiescent_signal(candidate: ServerCandidate) -> ServerCandidate {
    ServerCandidate {
        experimental_capabilities: Some(serde_json::json!({"serverStatusNotification": true})),
        ready_signals: vec![crate::lsp::detect::ReadySignal {
            method: "experimental/serverStatus".to_owned(),
            when: serde_json::json!({"quiescent": true}),
            mode: crate::lsp::detect::ReadyMode::Latest,
        }],
        ..candidate
    }
}

/// The [scripted server](scripted_server_program), loaded at once and
/// answering as `answers` declare ([`calls`], [`implementations`],
/// [`resolves`], [`request_log`]), declared as `language`'s server with
/// [`quiescent_signal`], so nothing is asked of it before its load ends.
/// Only `hylla-ingest`'s own test targets can start it, as
/// [`scripted_server_program`] says.
#[must_use]
pub fn scripted_server_as(language: &str, answers: &[&[String]]) -> LanguageServers {
    let args: Vec<String> = std::iter::once("0".to_owned())
        .chain(answers.iter().flat_map(|answer| answer.iter().cloned()))
        .collect();
    LanguageServers::new([(
        language.to_owned(),
        vec![quiescent_signal(loading_server_candidate(&args))],
    )])
    .with_language_requirements(shipped_requirements())
}

/// The arguments that declare what the scripted server answers for
/// `callHierarchy/outgoingCalls`: one (caller, callee) pair per call. A name
/// is a bare `NAME` or `PATH#NAME`, PATH relative to the workspace root; the
/// call's sites are the caller's own calls to the callee.
#[must_use]
pub fn calls(pairs: &[(&str, &str)]) -> [String; 2] {
    ["--calls".to_owned(), name_table(pairs)]
}

/// The arguments that declare what the scripted server answers for
/// `textDocument/implementation`: one (interface or trait, implementor) pair
/// each, named as in [`calls`].
#[must_use]
pub fn implementations(pairs: &[(&str, &str)]) -> [String; 2] {
    ["--implementations".to_owned(), name_table(pairs)]
}

/// The arguments that declare where the scripted server resolves a use on a
/// line holding each text: to the declaration named `PATH#NAME`, not to the
/// first declaration of its name.
#[must_use]
pub fn resolves(table: &[(&str, &str)]) -> [String; 2] {
    let table: serde_json::Map<String, serde_json::Value> = table
        .iter()
        .map(|(at, to)| ((*at).to_owned(), serde_json::Value::from(*to)))
        .collect();
    [
        "--resolve".to_owned(),
        serde_json::Value::Object(table).to_string(),
    ]
}

/// The arguments that make the scripted server log every message it reads to
/// `path`, one JSON line each: its method, id, document and position.
#[must_use]
pub fn request_log(path: &camino::Utf8Path) -> [String; 2] {
    ["--log".to_owned(), path.as_str().to_owned()]
}

/// The arguments that make the scripted server hold back its replies to
/// `method` requests asked on a line holding `at` (any line when empty), and
/// write them a group at a time once each group of `groups` sizes is full, so
/// a test knows each group's requests were outstanding at once. Each group
/// is written last-read first, so replies arrive out of send order. A reply
/// past the last group is written at once. [`request_log`] logs each group
/// written as `{"released": [ID, ...]}`.
#[must_use]
pub fn hold(method: &str, at: &str, groups: &[usize]) -> [String; 2] {
    [
        "--hold".to_owned(),
        serde_json::json!({"method": method, "at": at, "groups": groups}).to_string(),
    ]
}

/// The arguments that make the scripted server hold back its reply to the
/// first `method` request asked on a line holding `at`, as rust-analyzer
/// holds an ask into a big macro call while it expands the call. The reply
/// is written once the server has read `after` further requests with no
/// document message among them; each document message starts the count
/// over. [`request_log`] logs each start over as `{"restarted": ID}` and the
/// reply's writing as `{"released": [ID]}`.
#[must_use]
pub fn expand(method: &str, at: &str, after: usize) -> [String; 2] {
    [
        "--expand".to_owned(),
        serde_json::json!({"method": method, "at": at, "after": after}).to_string(),
    ]
}

/// `pairs` as a JSON object of each key's names, each list in the order given.
fn name_table(pairs: &[(&str, &str)]) -> String {
    let mut table: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (key, name) in pairs {
        table.entry(key).or_default().push(name);
    }
    serde_json::json!(table).to_string()
}

/// The arguments that make the scripted server send `notes`, each a method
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

/// The arguments that make the scripted server start its load when the first
/// `method` message arrives rather than at `initialized`.
#[cfg(test)]
pub(crate) fn load_on(method: &str) -> [String; 2] {
    ["--load-on".to_owned(), method.to_owned()]
}

/// The arguments that make the scripted server answer each `method` request
/// asked on a line holding `at` (any line when `at` is empty) with the error
/// `message`, code -32603.
#[must_use]
pub fn refuse(method: &str, at: &str, message: &str) -> [String; 6] {
    [
        "--refuse-on".to_owned(),
        method.to_owned(),
        "--refuse-at".to_owned(),
        at.to_owned(),
        "--refuse-with".to_owned(),
        message.to_owned(),
    ]
}

/// The [scripted server](scripted_server_program) run with `args`, declared
/// as the rust server.
#[cfg(test)]
pub(crate) fn scripted_server(
    args: &[String],
    declare: impl FnOnce(ServerCandidate) -> ServerCandidate,
) -> LanguageServers {
    LanguageServers::new([(
        "rust".to_owned(),
        vec![declare(loading_server_candidate(args))],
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

    /// The real-server guard refuses only a nextest group other than
    /// `real-server`, each case named. Whether a group counts at all is
    /// `hylla_config::nextest_env`'s test.
    #[test]
    fn a_real_server_test_runs_in_its_group() {
        let cases = [
            ("no group", None, true),
            ("nextest, in the group", Some("real-server"), true),
            ("nextest, in no group", Some("@global"), false),
            ("nextest, in another group", Some("timing"), false),
        ];
        for (case, group, passes) in cases {
            let checked = real_server_group(group);
            assert_eq!(checked.is_ok(), passes, "{case}: {checked:?}");
            if let Err(refusal) = checked {
                assert!(
                    refusal.contains(group.unwrap_or_default())
                        && refusal.contains(".config/nextest.toml"),
                    "{case}: the refusal names the group and the fix: {refusal}"
                );
            }
        }
    }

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
    async fn in_memory_embeddings_match_recorded_echo_replies() {
        // The old server sent text_vector(input) or text_vector(salt + input).
        // These are the numerators of its exact multiples of 1/1024, in input
        // order. The fixed reply was 0.125 on every axis.
        let inputs = ["alpha", "", "β"];
        let (salted, seen) = recording_text_embedding_runtime(MODEL, "v:");
        let (counted, calls) = counting_text_embedding_runtime(MODEL, 8192, FallbackPolicy::Reject);
        let text = [
            [44, 281, 922, 383, 168, 693, 134, 219],
            [806, 805, 808, 807, 802, 801, 804, 803],
            [442, 197, 828, 895, 606, 521, 384, 835],
        ];
        for (runtime, reply) in [
            (content_embedding_runtime(), [[128; 8]; 3]),
            (text_embedding_runtime(), text),
            (counted, text),
            (
                salted,
                [
                    [96, 249, 110, 711, 340, 205, 690, 811],
                    [170, 901, 508, 831, 542, 457, 880, 179],
                    [1014, 613, 40, 647, 66, 129, 532, 51],
                ],
            ),
        ] {
            let mut guard = *runtime.guard();
            guard.batch.max_batch_items = NonZeroUsize::new(2);
            let outcomes =
                hylla_llm::guard_embed(runtime.embedder().as_ref(), &inputs, &guard, |text| {
                    runtime.token_counter().count(text)
                })
                .await
                .unwrap();
            assert_eq!(
                outcomes,
                reply.map(|row| hylla_llm::EmbedOutcome::Embedded(
                    row.map(|n: u16| f32::from(n) / 1024.0).to_vec()
                ))
            );
        }
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(*seen.lock().unwrap(), [vec!["alpha", ""], vec!["β"]]);
        let (zeros, _) = counting_zero_embedder(MODEL);
        assert_eq!(zeros.as_arc().embed(&inputs).await.unwrap(), [[0.0; 2]; 3]);
    }

    #[tokio::test]
    async fn content_embedding_runtime_executes_an_embed_at_the_declared_width() {
        let runtime = content_embedding_runtime();

        let vectors = runtime
            .embedder()
            .embed(&["alpha", "beta"])
            .await
            .expect("the fixture answers");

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
