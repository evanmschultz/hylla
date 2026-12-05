//! Opt-in paid observations use an owned corpus, never the user's board.
//! Admission counts actual request inputs, including any guard bisection.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use super::*;
use hylla_ingest::{ContentRuntimeError, DeclaredEmbedder};
use hylla_llm::{
    EmbeddingHookError, EmbeddingRequestObserver, EmbeddingRequestOutcome, EmbeddingRequestReport,
    TokenCounter,
};
use hylla_test_support::rows::end_from_stored;
use serde::{Deserialize, Serialize};

const CARDS: usize = 3_000;
const PIECES: usize = CARDS * 5;
const COLD_INPUT_TOKEN_CAP: usize = 10_000_000;
const WARM_HTTP_CAP: usize = 200;
const SAMPLES_PER_MODE: usize = 20;
const QUERY: &str = "timingfixture";
const TOKENIZER: &str = "cl100k_base";
const MODEL: &str = "openai/text-embedding-3-small";
const OWNER: &str = "hylla-board-paid-15000-v1";
const FIXTURE_ENV: &str = "HYLLA_BOARD_PAID_FIXTURE";
const SCRATCH_ENV: &str = "CASCADE_SCRATCH_ROOT";

type Inputs = BTreeMap<String, String>;

fn declaration() -> Cascade {
    let mut declared = cascade();
    declared.push(
        Layer::defaults(hylla_config::EMBED_BATCH_DEFAULTS_TOML)
            .expect("production batch declaration"),
    );
    declared.push(
        Layer::defaults(
            "[models.embed_board]\n\
         model = \"openrouter/openai/text-embedding-3-small\"\n\
         embedding_dim = 1536\n\
         max_input_tokens = 8191\n\
         tokenizer = \"cl100k_base\"\n\
         max_batch_items = 25\n\
         [providers.openrouter]\n\
         base_url = \"https://openrouter.ai/api/v1\"\n\
         auth_mode = \"api_key\"\n\
         key_env_var = \"OPENROUTER_API_KEY\"\n\
         timeout_ms = 30000\n\
         connect_timeout_ms = 5000\n",
        )
        .expect("paid measurement declaration"),
    );
    declared
}

#[derive(Default, Debug, Serialize, Deserialize)]
struct Accounting {
    admitted_calls: usize,
    local_tokens: usize,
    input_count: usize,
    actual_http: u64,
    accepted: usize,
    errors: usize,
    usage_prompt_known: u64,
    usage_total_known: u64,
    usage_missing: usize,
    usage_total_missing: usize,
    failed: bool,
    admitted_inputs: BTreeMap<String, usize>,
}

struct Meter {
    counter: TokenCounter,
    token_cap: usize,
    call_cap: usize,
    query_only: bool,
    state: Mutex<Accounting>,
}

impl Meter {
    fn new(query_only: bool, token_cap: usize, call_cap: usize) -> Self {
        Self {
            counter: TokenCounter::resolve(TOKENIZER).expect("declared tokenizer"),
            token_cap,
            call_cap,
            query_only,
            state: Mutex::new(Accounting::default()),
        }
    }

    fn calls(&self) -> u64 {
        self.state.lock().expect("accounting").actual_http
    }

    fn report(&self, label: &str) {
        let state = self.state.lock().expect("accounting");
        eprintln!(
            "paid request accounting {label}: admitted_calls={} actual_http={} accepted={} errors={} local_tokens={} input_count={} provider_prompt_known_sum={} provider_total_known_sum={} usage_missing={} usage_total_missing={} failed={}; missing provider usage is unknown, not zero",
            state.admitted_calls,
            state.actual_http,
            state.accepted,
            state.errors,
            state.local_tokens,
            state.input_count,
            state.usage_prompt_known,
            state.usage_total_known,
            state.usage_missing,
            state.usage_total_missing,
            state.failed
        );
    }
}

impl EmbeddingRequestObserver for Meter {
    fn admit(&self, inputs: &[&str]) -> Result<(), EmbeddingHookError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| EmbeddingHookError::AdmissionRefused)?;
        let tokens = inputs.iter().try_fold(0usize, |sum, text| {
            sum.checked_add(self.counter.count(text))
        });
        let total = tokens.and_then(|tokens| state.local_tokens.checked_add(tokens));
        let bad_input = inputs.is_empty()
            || inputs.len() > 25
            || inputs.iter().any(|text| {
                let tokens = self.counter.count(text);
                tokens == 0
                    || tokens > 8191
                    || (self.query_only && (*text != QUERY || tokens >= 200))
            })
            || (self.query_only && inputs.len() != 1);
        if state.failed
            || bad_input
            || state.admitted_calls >= self.call_cap
            || total.is_none_or(|total| total > self.token_cap)
        {
            state.failed = true;
            return Err(EmbeddingHookError::AdmissionRefused);
        }
        state.admitted_calls += 1;
        state.local_tokens = total.expect("checked total");
        state.input_count += inputs.len();
        for text in inputs {
            *state.admitted_inputs.entry((*text).to_owned()).or_default() += 1;
        }
        Ok(())
    }

    fn observe(&self, report: &EmbeddingRequestReport) -> Result<(), EmbeddingHookError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| EmbeddingHookError::ObserverFailed)?;
        state.actual_http += report.http_requests;
        match &report.usage {
            Some(usage) => {
                state.usage_prompt_known += usage.prompt_tokens;
                match usage.total_tokens {
                    Some(total) => state.usage_total_known += total,
                    None => state.usage_total_missing += 1,
                }
            }
            None => {
                state.usage_missing += 1;
                state.usage_total_missing += 1;
            }
        }
        if report.outcome != EmbeddingRequestOutcome::Accepted {
            state.errors += 1;
            state.failed = true;
            eprintln!(
                "paid HTTP FAIL: outcome={:?} status={:?} elapsed_ns={} accounting={:?}",
                report.outcome,
                report.status,
                report.elapsed.as_nanos(),
                *state
            );
            return Err(EmbeddingHookError::ObserverFailed);
        }
        state.accepted += 1;
        Ok(())
    }
}

fn resolved(
    declared: &Cascade,
    meter: Arc<Meter>,
) -> Result<DeclaredEmbedder, ContentRuntimeError> {
    // Only the production resolver reads the declared secret's value.
    let route = hylla_ingest::content_runtime::resolve_declared_embedder_with_observer(
        declared,
        "embed_board",
        meter,
    )?;
    assert_eq!(route.wire_model, MODEL);
    assert_eq!(route.counter.tokenizer_name(), TOKENIZER);
    assert_eq!(route.dim.value.get(), 1536);
    assert_eq!(
        route.guard.batch.max_batch_items.map(NonZeroUsize::get),
        Some(25)
    );
    Ok(route)
}

fn fixture_path() -> PathBuf {
    let path = PathBuf::from(
        std::env::var_os(FIXTURE_ENV).expect("set HYLLA_BOARD_PAID_FIXTURE explicitly"),
    );
    validate_path(&path);
    path
}

fn validate_path(path: &Path) {
    let scratch = PathBuf::from(
        std::env::var_os(SCRATCH_ENV).expect("declare CASCADE_SCRATCH_ROOT explicitly"),
    );
    assert!(scratch.is_absolute(), "scratch root must be absolute");
    assert!(
        path.is_absolute() && path.starts_with(&scratch) && path != scratch,
        "fixture must be a child of the declared scratch root"
    );
    assert!(
        path.components()
            .all(|c| !matches!(c, Component::ParentDir | Component::CurDir)),
        "fixture path must not traverse components"
    );
    for ancestor in path.ancestors() {
        match std::fs::symlink_metadata(ancestor) {
            Ok(meta) => assert!(
                meta.is_dir() && !meta.file_type().is_symlink(),
                "fixture and ancestors must be real directories"
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => panic!("fixture path metadata: {error}"),
        }
    }
    assert_eq!(
        std::fs::canonicalize(&scratch).expect("scratch exists"),
        scratch
    );
    assert!(
        scratch.join(".hylla-scratch-root").is_file(),
        "declared scratch marker"
    );
}

fn create_json(path: &Path, value: &impl Serialize) {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .expect("exclusive owned file, never overwrite or follow an existing symlink");
    serde_json::to_writer(&mut file, value).expect("fixture JSON");
    file.flush().expect("flush fixture JSON");
    file.sync_all().expect("persist fixture JSON");
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> T {
    let meta = std::fs::symlink_metadata(path).expect("required owned fixture file");
    assert!(
        meta.is_file() && !meta.file_type().is_symlink(),
        "no fixture file symlinks"
    );
    serde_json::from_reader(std::fs::File::open(path).expect("fixture file")).expect("fixture JSON")
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    owner: String,
    model: String,
    dim: usize,
    tokenizer: String,
    batch_items: usize,
    cards: usize,
    query: String,
    inputs: Inputs,
    vector_fingerprints: BTreeMap<String, String>,
    cold: Accounting,
}

fn check_manifest(manifest: &Manifest, inputs: &Inputs, vectors: &BTreeMap<String, String>) {
    assert_eq!(manifest.owner, OWNER);
    assert_eq!(manifest.model, MODEL);
    assert_eq!(manifest.dim, 1536);
    assert_eq!(manifest.tokenizer, TOKENIZER);
    assert_eq!(manifest.batch_items, 25);
    assert_eq!(manifest.cards, CARDS);
    assert_eq!(manifest.query, QUERY);
    assert_eq!(inputs.len(), PIECES);
    assert_eq!(
        &manifest.inputs, inputs,
        "exact cold input membership and bytes"
    );
    assert_eq!(
        vectors.len(),
        PIECES,
        "actual complete persisted cold vectors required"
    );
    assert_eq!(
        &manifest.vector_fingerprints, vectors,
        "unchanged cold vector bytes"
    );
    check_cold_accounting(&manifest.cold, inputs);
}

fn check_cold_accounting(state: &Accounting, inputs: &Inputs) {
    let mut expected = BTreeMap::new();
    for text in inputs
        .values()
        .map(String::as_str)
        .chain(std::iter::once(QUERY))
    {
        *expected.entry(text.to_owned()).or_default() += 1;
    }
    assert_eq!(
        state.admitted_inputs, expected,
        "every corpus piece and query sent exactly once"
    );
    assert_eq!(state.input_count, PIECES + 1);
    assert_eq!(state.actual_http as usize, state.admitted_calls);
    assert_eq!(state.accepted, state.admitted_calls);
    assert!(state.actual_http > 0 && state.local_tokens <= COLD_INPUT_TOKEN_CAP);
    assert_eq!(state.errors, 0);
    assert!(!state.failed);
}

async fn stored_inputs(work: &WorkGraph) -> Inputs {
    let mut inputs = Inputs::new();
    for kind in [
        WorkNodeKind::Card,
        WorkNodeKind::Comment,
        WorkNodeKind::Outcome,
        WorkNodeKind::Question,
        WorkNodeKind::Answer,
    ] {
        let nodes = work.nodes_of(kind).await.expect("owned fixture pieces");
        assert_eq!(nodes.len(), CARDS, "all five kinds have 3000 actual pieces");
        for node in nodes {
            let text = match node.title {
                Some(title) => format!("{title}\n\n{}", node.body),
                None => node.body,
            };
            assert!(inputs.insert(node.id.as_str().to_owned(), text).is_none());
        }
    }
    assert_eq!(inputs.len(), PIECES);
    inputs
}

// This is an integrity fingerprint, not an authentication or cryptographic claim.
fn fingerprint(bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(0xcbf29ce484222325u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
    });
    format!("{hash:016x}")
}

fn stored_vectors(path: &Path, inputs: &Inputs) -> BTreeMap<String, String> {
    let db_path = path.join("work.db");
    assert!(
        !std::fs::symlink_metadata(&db_path)
            .expect("fixture DB")
            .file_type()
            .is_symlink()
    );
    let db =
        rusqlite::Connection::open_with_flags(db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("read owned actual vector rows");
    let mut statement = db
        .prepare("SELECT node_id, facet, embedding, snapshot_end FROM node_embeddings")
        .expect("actual embeddings");
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Vec<u8>>(2)?,
                end_from_stored(row.get::<_, Option<i64>>(3)?),
            ))
        })
        .expect("embedding scan");
    let mut vectors = BTreeMap::new();
    for row in rows {
        let (id, facet, bytes, end) = row.expect("embedding row");
        assert!(
            inputs.contains_key(&id),
            "vector belongs to actual input, never query"
        );
        assert_eq!(facet, "content");
        assert_eq!(end, None);
        assert_eq!(bytes.len(), 1536 * size_of::<f32>());
        let values: Vec<_> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect();
        assert!(values.iter().all(|x| x.is_finite()) && values.iter().any(|x| *x != 0.0));
        assert!(
            vectors.insert(id, fingerprint(&bytes)).is_none(),
            "one vector per piece"
        );
    }
    vectors
}

async fn open_owned(path: &Path, declared: &Cascade) -> WorkGraph {
    use std::os::unix::fs::MetadataExt;
    for name in ["work.db", "work.db-wal", "work.db-shm"] {
        match std::fs::symlink_metadata(path.join(name)) {
            Ok(meta) => assert!(
                meta.is_file() && !meta.file_type().is_symlink() && meta.nlink() == 1,
                "owned database and sidecars must not alias another file"
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => panic!("owned database metadata: {error}"),
        }
    }
    let db = Utf8PathBuf::from_path_buf(path.join("work.db")).expect("UTF-8 fixture path");
    WorkGraph::open_at(&db, declared)
        .await
        .expect("owned work.db")
}

fn verify_page(page: &BoardSearchPage, keyword_only: bool) {
    let expected: BTreeSet<_> = (0..CARDS)
        .filter(|i| !keyword_only || i % 10 == 0)
        .map(|i| format!("paid-timing-{i:04}"))
        .collect();
    assert_eq!(
        keys(page)
            .into_iter()
            .map(str::to_owned)
            .collect::<BTreeSet<_>>(),
        expected
    );
    assert_eq!(page.cards.len(), expected.len());
    assert_eq!(
        page.matched,
        hylla_work::MatchCount::Exactly(expected.len())
    );
    assert!(!page.truncated && page.next_cursor.is_none());
    assert!(page.report.not_embedded.is_empty());
    assert!(page.report.changed_while_embedding.is_empty());
}

#[tokio::test]
#[ignore = "paid: orch only; fresh explicit HYLLA_BOARD_PAID_FIXTURE; <=10M local input tokens including query"]
async fn paid_openrouter_cold_3000_cards_15000_pieces() -> Result<(), ContentRuntimeError> {
    let path = fixture_path();
    std::fs::create_dir(&path).expect("exclusive fresh fixture directory; refuse existing fixture");
    create_json(&path.join("owner.json"), &OWNER);
    let declared = declaration();
    let meter = Arc::new(Meter::new(false, COLD_INPUT_TOKEN_CAP, PIECES + 1));
    let route = resolved(&declared, meter.clone())?;
    let work = open_owned(&path, &declared).await;
    let setup = Instant::now();
    for i in 0..CARDS {
        let key = format!("paid-timing-{i:04}");
        let token = if i % 10 == 0 {
            QUERY
        } else {
            "unrelatedfixture"
        };
        let c = card(
            &work,
            &key,
            "backlog",
            &format!("card {i}"),
            &format!("{token} body {i}"),
        )
        .await;
        for (kind, suffix) in [
            (WorkNodeKind::Comment, "comment"),
            (WorkNodeKind::Outcome, "outcome"),
        ] {
            note(
                &work,
                kind,
                &format!("{key}-{suffix}"),
                &c,
                &format!("{token} {suffix} {i}"),
            )
            .await;
        }
        let q = ask(
            &work,
            &format!("{key}-question"),
            &c,
            &format!("question {i}"),
            &format!("{token} question body {i}"),
        )
        .await;
        work.answer(&q, orch(), &format!("{token} answer {i}"))
            .await
            .expect("fixture answer");
    }
    let inputs = stored_inputs(&work).await;
    let query_tokens = route.counter.count(QUERY);
    assert!(query_tokens > 0 && query_tokens < 200);
    let mut preflight = query_tokens;
    for text in inputs.values() {
        let tokens = route.counter.count(text);
        assert!(tokens > 0 && tokens <= route.guard.effective_cap());
        preflight = preflight.checked_add(tokens).expect("token total");
    }
    assert!(preflight <= COLD_INPUT_TOKEN_CAP);
    let model = BoardEmbedder::new(route.embedder, route.guard, route.counter, route.dim.value);
    // Every piece is paid for, comments included.
    let vectors = BoardVectors::open(&work, &declared, model, KEEP_ALL)
        .await
        .expect("real declared vectors")
        .embedding_comments(true);
    assert!(
        stored_vectors(&path, &inputs).is_empty(),
        "cold has no preexisting vectors"
    );
    eprintln!(
        "paid cold setup_ns={} preflight_local_tokens_including_query={preflight} model={MODEL} dim=1536 tokenizer={TOKENIZER} batch=25 fixture={}",
        setup.elapsed().as_nanos(),
        path.display()
    );
    let start = Instant::now();
    let result = work
        .search_board(
            &search(Some(BoardQuery::Vector(QUERY.to_owned()))),
            Some(&vectors),
        )
        .await;
    let elapsed = start.elapsed();
    meter.report("cold");
    eprintln!(
        "paid cold search_through_publication_wall_ns={} samples=1; not a latency distribution; excludes setup and row verification",
        elapsed.as_nanos()
    );
    let page = result.expect("paid cold fails on any HTTP/non-Accepted outcome; never retry");
    // A search embeds its query alone: the board's embed worker must have
    // embedded every piece before this search can find them.
    assert_eq!(page.report.embedded_now, 0);
    assert_eq!(page.report.not_embedded_yet, 0, "{:?}", page.report);
    verify_page(&page, false);
    let vector_fingerprints = stored_vectors(&path, &inputs);
    assert_eq!(
        vector_fingerprints.len(),
        PIECES,
        "publication is durable, not in-hand vectors"
    );
    let cold = std::mem::take(&mut *meter.state.lock().expect("cold accounting"));
    check_cold_accounting(&cold, &inputs);
    let manifest = Manifest {
        owner: OWNER.to_owned(),
        model: MODEL.to_owned(),
        dim: 1536,
        tokenizer: TOKENIZER.to_owned(),
        batch_items: 25,
        cards: CARDS,
        query: QUERY.to_owned(),
        inputs,
        vector_fingerprints,
        cold,
    };
    create_json(&path.join("completed.json"), &manifest);
    Ok(())
}

#[tokio::test]
#[ignore = "paid: orch only; completed owned cold fixture; 20 samples/mode; <=200 actual HTTP attempts"]
async fn paid_openrouter_warm_keyword_vector_mixed_20_samples() -> Result<(), ContentRuntimeError> {
    let path = fixture_path();
    let owner: String = read_json(&path.join("owner.json"));
    assert_eq!(owner, OWNER);
    let manifest: Manifest = read_json(&path.join("completed.json"));
    let declared = declaration();
    let work = open_owned(&path, &declared).await;
    let inputs = stored_inputs(&work).await;
    check_manifest(&manifest, &inputs, &stored_vectors(&path, &inputs));
    // One warm invocation per cold fixture bounds spending across reruns too.
    create_json(&path.join("warm-started.json"), &OWNER);
    let meter = Arc::new(Meter::new(true, WARM_HTTP_CAP * 199, WARM_HTTP_CAP));
    let route = resolved(&declared, meter.clone())?;
    assert!(route.counter.count(QUERY) < 200);
    let model = BoardEmbedder::new(route.embedder, route.guard, route.counter, route.dim.value);
    // The cold fixture holds every piece's vector, comments included.
    let vectors = BoardVectors::reading(&work, &declared, model, KEEP_ALL)
        .await
        .expect("existing real cold cache")
        .embedding_comments(true);
    for mode in ["keyword", "vector", "mixed"] {
        let mut durations = Vec::new();
        let mut calls = Vec::new();
        for _ in 0..SAMPLES_PER_MODE {
            let query = match mode {
                "keyword" => keyword(QUERY),
                "vector" => Some(BoardQuery::Vector(QUERY.to_owned())),
                "mixed" => Some(BoardQuery::Mixed {
                    text: QUERY.to_owned(),
                    weights: mixed_weights(1.0, 1.0),
                }),
                _ => unreachable!("fixed measurement modes"),
            };
            let query = search(query);
            let before = meter.calls();
            let start = Instant::now();
            let result = work.search_board(&query, Some(&vectors)).await;
            durations.push(start.elapsed());
            calls.push(meter.calls() - before);
            if result.is_err() {
                meter.report("warm FAIL");
            }
            let page = result.expect("paid warm fails on any error without retry");
            verify_page(&page, mode == "keyword");
            assert_eq!(
                page.report.embedded_now, 0,
                "warm may never prepare missing corpus vectors"
            );
            if mode != "keyword" {
                assert_eq!(
                    page.report.not_embedded_yet, 0,
                    "the cold fixture holds every vector"
                );
            }
            assert_eq!(*calls.last().expect("sample"), u64::from(mode != "keyword"));
        }
        let raw = durations.clone();
        durations.sort_unstable();
        let rank =
            |percent: usize| durations[(percent * SAMPLES_PER_MODE).div_ceil(100) - 1].as_nanos();
        eprintln!(
            "paid warm mode={mode} samples={SAMPLES_PER_MODE} nearest_rank_p50_ns={} nearest_rank_p95_ns={} max_ns={} raw_durations={raw:?} actual_http_per_sample={calls:?}; search through publication wall; excludes query construction, accounting reads, fixture setup and verification; not a model-quality or population-tail claim",
            rank(50),
            rank(95),
            durations.last().expect("samples").as_nanos()
        );
    }
    meter.report("warm");
    {
        let state = meter.state.lock().expect("warm accounting");
        assert_eq!(state.actual_http, (SAMPLES_PER_MODE * 2) as u64);
        assert!(state.actual_http <= WARM_HTTP_CAP as u64 && !state.failed && state.errors == 0);
        assert_eq!(state.admitted_calls, state.accepted);
        assert_eq!(state.input_count, SAMPLES_PER_MODE * 2);
        assert_eq!(
            state.admitted_inputs,
            BTreeMap::from([(QUERY.to_owned(), SAMPLES_PER_MODE * 2)])
        );
    }
    check_manifest(
        &manifest,
        &stored_inputs(&work).await,
        &stored_vectors(&path, &inputs),
    );
    create_json(
        &path.join("warm-completed.json"),
        &*meter.state.lock().expect("warm accounting"),
    );
    Ok(())
}

#[test]
fn paid_meter_refuses_cumulative_tokens_and_latches_failure_before_http() {
    let counter = TokenCounter::resolve(TOKENIZER).expect("tokenizer");
    let meter = Meter::new(false, counter.count(QUERY), 10);
    assert_eq!(meter.admit(&[QUERY]), Ok(()));
    assert_eq!(
        meter.admit(&[QUERY]),
        Err(EmbeddingHookError::AdmissionRefused)
    );
    assert_eq!(
        meter.admit(&["x"]),
        Err(EmbeddingHookError::AdmissionRefused)
    );
    assert_eq!(meter.calls(), 0);
    assert_eq!(meter.state.lock().expect("state").admitted_calls, 1);
}

#[test]
fn paid_meter_refuses_call_cap_and_warm_hidden_embeddings() {
    let meter = Meter::new(true, 1000, 1);
    assert_eq!(meter.admit(&[QUERY]), Ok(()));
    assert_eq!(
        meter.admit(&[QUERY]),
        Err(EmbeddingHookError::AdmissionRefused)
    );
    let warm = Meter::new(true, 1000, 10);
    assert_eq!(
        warm.admit(&["corpus preparation"]),
        Err(EmbeddingHookError::AdmissionRefused)
    );
    assert_eq!(warm.calls(), 0);
}

#[test]
fn paid_meter_nonaccepted_observation_stops_bisection() {
    let meter = Meter::new(false, 1000, 10);
    assert_eq!(meter.admit(&[QUERY]), Ok(()));
    let report = EmbeddingRequestReport {
        http_requests: 1,
        input_count: 1,
        elapsed: Duration::from_millis(1),
        status: Some(400),
        usage: None,
        outcome: EmbeddingRequestOutcome::Status,
    };
    assert_eq!(
        meter.observe(&report),
        Err(EmbeddingHookError::ObserverFailed)
    );
    assert_eq!(
        meter.admit(&[QUERY]),
        Err(EmbeddingHookError::AdmissionRefused)
    );
    assert_eq!(meter.calls(), 1);
    assert_eq!(meter.state.lock().expect("state").errors, 1);
}

#[test]
fn paid_manifest_rejects_missing_or_changed_cold_vectors() {
    let inputs: Inputs = (0..PIECES)
        .map(|i| (format!("piece-{i}"), format!("text {i}")))
        .collect();
    let vectors: BTreeMap<_, _> = inputs
        .keys()
        .map(|id| (id.clone(), "cold-vector".to_owned()))
        .collect();
    let mut admitted_inputs: BTreeMap<String, usize> =
        inputs.values().map(|text| (text.clone(), 1)).collect();
    admitted_inputs.insert(QUERY.to_owned(), 1);
    let manifest = Manifest {
        owner: OWNER.to_owned(),
        model: MODEL.to_owned(),
        dim: 1536,
        tokenizer: TOKENIZER.to_owned(),
        batch_items: 25,
        cards: CARDS,
        query: QUERY.to_owned(),
        inputs: inputs.clone(),
        vector_fingerprints: vectors.clone(),
        cold: Accounting {
            admitted_calls: 601,
            actual_http: 601,
            accepted: 601,
            input_count: PIECES + 1,
            local_tokens: 100_000,
            admitted_inputs,
            ..Accounting::default()
        },
    };
    check_manifest(&manifest, &inputs, &vectors);
    let mut missing = vectors.clone();
    missing.pop_first();
    assert!(std::panic::catch_unwind(|| check_manifest(&manifest, &inputs, &missing)).is_err());
    let mut changed = vectors;
    *changed.values_mut().next().expect("vector") = "different".to_owned();
    assert!(std::panic::catch_unwind(|| check_manifest(&manifest, &inputs, &changed)).is_err());
    let mut changed_inputs = inputs.clone();
    changed_inputs
        .values_mut()
        .next()
        .expect("piece")
        .push_str(" changed");
    assert!(
        std::panic::catch_unwind(|| check_manifest(
            &manifest,
            &changed_inputs,
            &manifest.vector_fingerprints
        ))
        .is_err()
    );
}
