//! A real board file and a real settings file in a temp folder, a loopback
//! provider, and one injected clock, for the board embedding driver's tests.
//! The temp folder goes with the rig.

#![allow(dead_code)]

use std::num::NonZeroU32;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use camino::{Utf8Path, Utf8PathBuf};
use hylla_board_embed::{Settings, Turn};
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::NodeId;
use hylla_settings::{BoardEmbedSettings, BoardSearchSettings, SettingsDb, shipped_board_catchup};
use hylla_storage_sqlite::BoardEmbedClock;
use hylla_test_support::fixture_server::{
    EmbeddingsCall, EmbeddingsReply, bag_of_words_vector, spawn_embeddings_server,
};
use hylla_test_support::rows::open_sql;
use hylla_work::board_embed::{
    BoardEmbedPorts, BoardEmbedWorker, CurrentCascade, DeclaredEmbedders, RequestCounts,
    board_embed_worker, worker_settings,
};
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewQuestion, NewWorkNode, WorkEdgeKind, WorkGraph,
    WorkLimits, WorkNode, WorkNodeKind,
};

pub const DIM: usize = 16;
pub const WIDE: usize = 32;
/// A variable no one sets, so the keyed provider has no key.
pub const UNSET_KEY: &str = "HYLLA_BOARD_EMBED_DRIVER_TEST_KEY_NEVER_SET";
pub const START_MS: i64 = 1_000_000;

pub type Answer = Box<dyn Fn(&EmbeddingsCall) -> EmbeddingsReply + Send + 'static>;

/// Each model answers with its own vector for a text, so a vector shows
/// which model made it.
pub fn vector_of(model: &str, text: &str) -> Vec<f32> {
    let width = if model.ends_with("wide") { WIDE } else { DIM };
    bag_of_words_vector(&format!("{model} {text}"), width)
}

pub fn vectors(call: &EmbeddingsCall) -> EmbeddingsReply {
    EmbeddingsReply::Vectors(
        call.inputs
            .iter()
            .map(|text| vector_of(&call.model, text))
            .collect(),
    )
}

pub fn host(url: &str) -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    let model = |algo: &str, model: &str, dim: usize, cap: usize| {
        format!(
            "[models.{algo}]\nmodel = \"{model}\"\nembedding_dim = {dim}\n\
             max_input_tokens = {cap}\ntokenizer = \"cl100k_base\"\nmax_batch_tokens = 100000\n"
        )
    };
    let declared = [
        format!(
            "{}max_batch_items = 1\n",
            model("embed_single", "fx/fixture-single", DIM, 8192)
        ),
        model("embed_a", "fx/fixture-a", DIM, 8192),
        model("embed_b", "fx/fixture-b", DIM, 8192),
        model("embed_wide", "fx/fixture-wide", WIDE, 8192),
        model("embed_short", "fx/fixture-short", DIM, 12),
        model("embed_keyed", "fk/fixture-keyed", DIM, 8192),
        // Long provider timeouts, so a test that sees a request end knows
        // the driver ended it.
        format!(
            "[providers.fx]\nbase_url = \"{url}/v1\"\nauth_mode = \"none\"\n\
             timeout_ms = 30000\nconnect_timeout_ms = 30000\n"
        ),
        format!(
            "[providers.fk]\nbase_url = \"{url}/v1\"\nauth_mode = \"api_key\"\n\
             key_env_var = \"{UNSET_KEY}\"\ntimeout_ms = 30000\nconnect_timeout_ms = 30000\n"
        ),
    ]
    .concat();
    cascade.push(Layer::defaults(&declared).expect("loopback model declarations"));
    cascade
}

/// The `board.embed` row these tests run with.
pub fn embed_row() -> BoardEmbedSettings {
    BoardEmbedSettings {
        lease_margin_ms: 5_000,
        // The most the shipped lease less this margin can give a call.
        request_timeout_ms: 55_000,
        batch_pieces: 32,
        first_delay_ms: 2_000,
        max_delay_ms: 600_000,
        max_tries: 5,
        no_key_wait_ms: 600_000,
        idle_wait_ms: 5_000,
        held_wait_ms: 600_000,
        failed_retry_wait_ms: 86_400_000,
    }
}

pub fn worker_config() -> Settings {
    worker_settings(&shipped_board_catchup().expect("shipped"), &embed_row()).expect("settings")
}

/// The worker's limits and waits, in the worker's own units.
pub fn limits() -> Settings {
    worker_config()
}

pub fn orch() -> Author {
    Author::new("orchestrator").expect("author")
}

pub fn columns() -> DeclaredColumns {
    DeclaredColumns::new(["todo", "doing", "secret"]).expect("columns")
}

pub fn search_row(algo: &str, embed_comments: bool) -> BoardSearchSettings {
    BoardSearchSettings {
        embeddings: true,
        embedding_model: Some(algo.to_owned()),
        similarity_threshold: Some(-1.0),
        keyword_weight: 1.0,
        vector_weight: 1.0,
        search_deadline_ms: Some(30_000),
        embed_comments,
    }
}

pub struct Rig {
    pub dir: tempfile::TempDir,
    pub path: Utf8PathBuf,
    pub work: Arc<WorkGraph>,
    pub settings: SettingsDb,
    pub host: Cascade,
    pub calls: Arc<Mutex<Vec<EmbeddingsCall>>>,
    pub now: Arc<AtomicI64>,
}

/// Where the declared provider answers.
pub enum Provider {
    /// A loopback embeddings endpoint answering each request so.
    Answer(Answer),
    /// Another loopback address.
    At(String),
}

impl Rig {
    /// A board whose vector index is `index` wide (none for `None`), and
    /// whose `board.search` names `algo`.
    pub async fn new(
        algo: &str,
        embed_comments: bool,
        index: Option<usize>,
        provider: Provider,
    ) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        let (url, calls) = match provider {
            Provider::Answer(answer) => spawn_embeddings_server(answer),
            Provider::At(url) => (url, Arc::new(Mutex::new(Vec::new()))),
        };
        let host = host(&url);
        let work = WorkGraph::open_at(&path, &host).await.expect("board");
        if let Some(index) = index {
            let width = NonZeroU32::new(u32::try_from(index).expect("fits")).expect("width");
            work.with_vectors(&host, width).await.expect("vector index");
        }
        let settings_path =
            Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let settings = SettingsDb::open(&settings_path).await.expect("settings");
        for (name, position) in [("todo", 1), ("doing", 2), ("secret", 3)] {
            settings
                .vocab_column_declare(name, position)
                .await
                .expect("column");
        }
        settings
            .board_column_set_private("secret", true)
            .await
            .expect("private column");
        settings
            .board_search_set(&search_row(algo, embed_comments))
            .await
            .expect("board.search");
        Self {
            dir,
            path,
            work: Arc::new(work),
            settings,
            host,
            calls,
            now: Arc::new(AtomicI64::new(START_MS)),
        }
    }

    /// The host initializes required rows before starting the driver.
    /// Constructors leave them absent so startup refusal tests stay meaningful.
    pub async fn initialize_driver_settings(&self) {
        self.settings
            .seed_default_board_catchup()
            .await
            .expect("seed board.catchup");
        self.settings
            .board_embed_set(&embed_row())
            .await
            .expect("board.embed");
    }

    pub async fn plain(embed_comments: bool) -> Self {
        Self::answering("embed_a", embed_comments, Box::new(vectors)).await
    }

    pub async fn answering(algo: &str, embed_comments: bool, answer: Answer) -> Self {
        Self::new(algo, embed_comments, Some(DIM), Provider::Answer(answer)).await
    }

    /// The open version of `id`, read raw.
    pub fn open_version(&self, id: &NodeId) -> hylla_model::Snapshot {
        hylla_model::Snapshot::new(
            self.raw()
                .query_row(
                    &format!(
                        "SELECT snapshot_start FROM nodes WHERE node_id = ?1 AND {open}",
                        open = open_sql("")
                    ),
                    [id.as_str()],
                    |row| row.get(0),
                )
                .expect("open version"),
        )
    }

    /// The model the store's vectors belong to.
    pub fn generation(&self) -> Option<String> {
        self.raw()
            .query_row("SELECT generation FROM board_embed_state", [], |row| {
                row.get(0)
            })
            .expect("generation")
    }

    pub fn clock(&self) -> BoardEmbedClock {
        let now = Arc::clone(&self.now);
        Arc::new(move || now.load(Ordering::SeqCst))
    }

    pub fn advance(&self, ms: i64) {
        self.now.fetch_add(ms, Ordering::SeqCst);
    }

    pub fn cascades(&self) -> Arc<CurrentCascade> {
        Arc::new(CurrentCascade::new(
            self.settings.clone(),
            self.host.clone(),
        ))
    }

    pub fn worker(&self) -> (BoardEmbedWorker<DeclaredEmbedders>, Arc<RequestCounts>) {
        board_embed_worker(
            Arc::clone(&self.work),
            self.settings.clone(),
            self.cascades(),
            DeclaredEmbedders,
            self.clock(),
            worker_config(),
        )
        .expect("worker")
    }

    pub fn ports(&self) -> BoardEmbedPorts<DeclaredEmbedders> {
        BoardEmbedPorts::new(
            Arc::clone(&self.work),
            self.settings.clone(),
            self.cascades(),
            DeclaredEmbedders,
            self.clock(),
        )
        .expect("ports")
    }

    /// Every text the provider was sent, in order.
    pub fn sent(&self) -> Vec<String> {
        self.calls
            .lock()
            .expect("log")
            .iter()
            .flat_map(|call| call.inputs.clone())
            .collect()
    }

    pub fn requests(&self) -> usize {
        self.calls.lock().expect("log").len()
    }

    pub async fn card(&self, key: &str, column: &str, title: &str, body: &str) -> WorkNode {
        self.work
            .create_card(
                NewCard {
                    key: key.to_owned(),
                    author: orch(),
                    title: title.to_owned(),
                    column: column.to_owned(),
                    body: body.to_owned(),
                    to: Vec::new(),
                },
                &columns(),
            )
            .await
            .expect("card")
    }

    /// A node of `kind` made with `edges` and nothing else: a run, a run's
    /// step, or a card with no column.
    pub async fn bare(
        &self,
        kind: WorkNodeKind,
        key: &str,
        body: &str,
        edges: &[(WorkEdgeKind, NodeId)],
    ) -> WorkNode {
        self.work
            .create(
                NewWorkNode {
                    kind,
                    key: key.to_owned(),
                    author: orch(),
                    body: body.to_owned(),
                    to: Vec::new(),
                },
                edges,
            )
            .await
            .expect("node")
    }

    /// A run, and its step whose body, its column, is `column`.
    pub async fn step(&self, key: &str, column: &str) -> WorkNode {
        let run = self.bare(WorkNodeKind::Run, key, "wf", &[]).await;
        self.bare(
            WorkNodeKind::Card,
            &format!("{key}:step"),
            column,
            &[(WorkEdgeKind::StepOf, run.id)],
        )
        .await
    }

    pub async fn entry(&self, kind: WorkNodeKind, key: &str, on: &NodeId, body: &str) -> WorkNode {
        self.work
            .create(
                NewWorkNode {
                    kind,
                    key: key.to_owned(),
                    author: orch(),
                    body: body.to_owned(),
                    to: Vec::new(),
                },
                &[(WorkEdgeKind::On, on.clone())],
            )
            .await
            .expect("entry")
    }

    pub async fn question(&self, key: &str, on: &NodeId, title: &str, body: &str) -> WorkNode {
        let limits = WorkLimits::resolve(&self.host).expect("limits");
        self.work
            .ask(
                on,
                NewQuestion {
                    key: key.to_owned(),
                    author: orch(),
                    title: title.to_owned(),
                    body: body.to_owned(),
                    refs: Vec::new(),
                    to: Vec::new(),
                    terminal: None,
                },
                &limits,
                &[],
            )
            .await
            .expect("question")
    }

    pub async fn move_to(&self, card: &NodeId, column: &str) {
        let now = self.work.node(card).await.expect("card");
        self.work
            .move_card(&now, orch(), column, &columns())
            .await
            .expect("move");
    }

    fn raw(&self) -> rusqlite::Connection {
        raw(&self.path)
    }

    /// Open content vectors of `id`.
    pub fn open_vectors(&self, id: &NodeId) -> i64 {
        self.raw()
            .query_row(
                &format!(
                    "SELECT count(*) FROM node_embeddings
                 WHERE node_id = ?1 AND facet = 'content' AND {open}",
                    open = open_sql("")
                ),
                [id.as_str()],
                |row| row.get(0),
            )
            .expect("vectors")
    }

    /// Every open content vector, as `(node id, its bytes)`.
    pub fn open_vector_bytes(&self) -> Vec<(String, Vec<u8>)> {
        let conn = self.raw();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT node_id, embedding FROM node_embeddings
                 WHERE facet = 'content' AND {open} ORDER BY node_id",
                open = open_sql("")
            ))
            .expect("prepare");
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows")
    }

    pub fn all_open_vectors(&self) -> i64 {
        self.raw()
            .query_row(
                &format!(
                    "SELECT count(*) FROM node_embeddings WHERE facet = 'content' AND {open}",
                    open = open_sql("")
                ),
                [],
                |row| row.get(0),
            )
            .expect("vectors")
    }

    /// The queue row of `id`, any version: `(state, tries, next_try_ms, last_error)`.
    pub fn queue_row(&self, id: &NodeId) -> Option<QueueRow> {
        use rusqlite::OptionalExtension;
        self.raw()
            .query_row(
                "SELECT state, tries, next_try_ms, last_error FROM board_embed_queue WHERE node_id = ?1",
                [id.as_str()],
                |row| {
                    Ok(QueueRow {
                        state: row.get(0)?,
                        tries: row.get(1)?,
                        next_try_ms: row.get(2)?,
                        last_error: row.get(3)?,
                    })
                },
            )
            .optional()
            .expect("queue row")
    }

    /// Marks the queue row of `id` failed at the try limit, at
    /// `failed_at_ms`, with `reason`, as the worker leaves it.
    pub fn mark_failed(&self, id: &NodeId, reason: &str, failed_at_ms: i64) {
        let marked = self
            .raw()
            .execute(
                "UPDATE board_embed_queue SET state = 'failed', tries = ?2, last_error = ?3,
                     next_try_ms = ?4
                 WHERE node_id = ?1",
                rusqlite::params![
                    id.as_str(),
                    i64::from(limits().max_tries),
                    reason,
                    failed_at_ms
                ],
            )
            .expect("mark failed");
        assert_eq!(marked, 1, "control: {id} is queued");
    }

    pub fn queued(&self) -> i64 {
        self.raw()
            .query_row("SELECT count(*) FROM board_embed_queue", [], |row| {
                row.get(0)
            })
            .expect("queue")
    }

    /// `(provider_failure, provider_failures, provider_next_probe_ms, owner)`.
    pub fn state_row(&self) -> (Option<String>, i64, Option<i64>, Option<String>) {
        self.raw()
            .query_row(
                "SELECT provider_failure, provider_failures, provider_next_probe_ms, owner
                 FROM board_embed_state",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .expect("state row")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueRow {
    pub state: String,
    pub tries: i64,
    pub next_try_ms: Option<i64>,
    pub last_error: Option<String>,
}

/// A raw connection on the board file that waits for the store's lock.
pub fn raw(path: &Utf8Path) -> rusqlite::Connection {
    let conn = rusqlite::Connection::open(path.as_std_path()).expect("raw");
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .expect("busy timeout");
    conn
}

/// The vector's bytes as the store keeps them.
pub fn bytes_of(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// Runs turns until one is idle, and returns every turn.
pub async fn until_idle<S, P, M, T>(worker: &mut hylla_board_embed::Worker<S, P, M, T>) -> Vec<Turn>
where
    S: hylla_board_embed::Store,
    P: hylla_board_embed::Pieces,
    M: hylla_board_embed::Model,
    T: hylla_board_embed::Timer,
{
    let mut turns = Vec::new();
    for _ in 0..40 {
        let turn = worker.turn().await;
        let idle = matches!(turn, Turn::Idle { .. });
        turns.push(turn);
        if idle {
            return turns;
        }
    }
    panic!("the worker never went idle: {turns:?}");
}
