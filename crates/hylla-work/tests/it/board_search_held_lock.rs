//! A search by meaning is a read: while another process holds `work.db`'s
//! write lock it answers as a search by words does, at once. Real SQLite for
//! both files, the shipped lock policy, and the board model declared through
//! the one embedding route to a loopback provider.

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use futures::TryStreamExt;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WEIGHTS_DEFAULTS_TOML};
use hylla_model::{ArtifactRef, EmbeddingFacet, Node, NodeQuery, Scope};
use hylla_settings::{BoardSearchSettings, SettingsDb};
use hylla_storage::{EmbeddingOutcome, EmbeddingWrite};
use hylla_test_support::fixture_server::{
    BagOfWordsServer, bag_of_words_vector, spawn_bag_of_words_embeddings_server,
};
use hylla_test_support::lock::HeldWriteLock;
use hylla_work::{
    Author, BoardSearchAnswer, BoardSearchRequest, DeclaredColumns, NewCard, SearchMode, WorkGraph,
    WorkNodeKind, ready_declared_board_search, search_board_as_declared,
};

const DIM: u32 = 16;

/// Well under one statement's wait of the shipped lock policy (seconds), so a
/// search that queued on the rival's lock is caught; long enough for a
/// loopback model call and a scan on a loaded machine.
const AT_ONCE: Duration = Duration::from_secs(2);

/// Past this the search is waiting out the lock, whatever it says after.
const GIVE_UP: Duration = Duration::from_secs(15);

/// What every card here says, as the board's embed worker sends it.
const TITLE: &str = "bird";

/// The shipped lock policy, the weights mixed search fuses under, and the
/// board model routed to `fixture`.
fn declared(fixture: &BagOfWordsServer) -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WEIGHTS_DEFAULTS_TOML).expect("weights definition"));
    cascade.push(
        Layer::defaults(&format!(
            "[models.embed_board]\nmodel = \"fx/fixture-bag-of-words\"\nembedding_dim = {DIM}\n\
             max_input_tokens = 8192\ntokenizer = \"cl100k_base\"\nmax_batch_tokens = 100000\n\n\
             [providers.fx]\nbase_url = \"{}/v1\"\nauth_mode = \"none\"\n\
             timeout_ms = 5000\nconnect_timeout_ms = 5000\n",
            fixture.base_url
        ))
        .expect("board model declaration"),
    );
    cascade
}

struct World {
    _dir: tempfile::TempDir,
    work_db: std::path::PathBuf,
    work: WorkGraph,
    settings: SettingsDb,
    cascade: Cascade,
    _fixture: Arc<BagOfWordsServer>,
}

/// A board of plover cards with meaning search on, its index made and every
/// card's vector stored.
async fn world() -> World {
    let fixture = spawn_bag_of_words_embeddings_server(DIM as usize, None, "providerrefuses");
    let cascade = declared(&fixture);
    let dir = tempfile::tempdir().expect("tempdir");
    let work_db = dir.path().join("work.db");
    let work = WorkGraph::open_at(
        &Utf8PathBuf::from_path_buf(work_db.clone()).expect("utf8 path"),
        &cascade,
    )
    .await
    .expect("open");
    for i in 0..3 {
        card(&work, &format!("c{i}"), "plover nest").await;
    }
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    settings
        .board_search_set(&BoardSearchSettings {
            embeddings: true,
            embedding_model: Some("embed_board".to_owned()),
            similarity_threshold: Some(0.1),
            keyword_weight: 1.0,
            vector_weight: 1.0,
            search_deadline_ms: Some(30_000),
            embed_comments: false,
        })
        .await
        .expect("meaning search on");
    assert!(
        ready_declared_board_search(&work, &settings, Some(&cascade))
            .await
            .expect("index"),
        "the index is made here"
    );
    store_card_vectors(&work, &cascade).await;
    World {
        _dir: dir,
        work_db,
        work,
        settings,
        cascade,
        _fixture: fixture,
    }
}

async fn card(work: &WorkGraph, key: &str, body: &str) {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: Author::new("person").expect("author"),
            title: TITLE.to_owned(),
            column: "backlog".to_owned(),
            body: body.to_owned(),
            to: Vec::new(),
        },
        &DeclaredColumns::new(["backlog"]).expect("columns"),
    )
    .await
    .expect("card");
}

/// Stores every card's vector now on the board, as the board's embed worker
/// stores it: the fixture's own vector of the card's title and body.
async fn store_card_vectors(work: &WorkGraph, cascade: &Cascade) {
    let index = work
        .with_vectors(cascade, NonZeroU32::new(DIM).expect("non-zero"))
        .await
        .expect("the index");
    let rows: Vec<Node> = work
        .storage()
        .nodes(NodeQuery::default())
        .try_collect()
        .await
        .expect("rows");
    let head = work.head().await.expect("head");
    let writes = rows
        .into_iter()
        .filter(|row| WorkNodeKind::of_id(&row.core.id) == Some(WorkNodeKind::Card))
        .map(|row| {
            let body = head.node(&row.core.id).expect("a card").body;
            EmbeddingWrite {
                node_id: row.core.id.clone(),
                facet: EmbeddingFacet::Content,
                expected_snapshot_start: row.version.snapshot_start,
                expected_content_fingerprint: row.core.content_fingerprint(),
                outcome: EmbeddingOutcome::Embedded(bag_of_words_vector(
                    &format!("{TITLE}\n\n{body}"),
                    DIM as usize,
                )),
            }
        })
        .collect();
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact"));
    hylla_search::vector::apply_embedding_outcomes(index.storage().as_ref(), &scope, writes)
        .await
        .expect("card vectors");
}

fn asking(mode: SearchMode, words: &str) -> BoardSearchRequest {
    BoardSearchRequest {
        query: Some(words.to_owned()),
        mode: Some(mode),
        ..BoardSearchRequest::default()
    }
}

fn keys(answer: &BoardSearchAnswer) -> Vec<String> {
    let mut keys: Vec<String> = answer.cards.iter().map(|c| c.key.clone()).collect();
    keys.sort();
    keys
}

/// One search, timed; a search still waiting at [`GIVE_UP`] fails the test.
async fn timed(w: &World, mode: SearchMode, words: &str) -> (BoardSearchAnswer, Duration) {
    let asked = Instant::now();
    let answer = tokio::time::timeout(
        GIVE_UP,
        search_board_as_declared(
            &w.work,
            Some(&w.settings),
            Some(&w.cascade),
            asking(mode, words),
        ),
    )
    .await
    .unwrap_or_else(|_| panic!("a {mode:?} search waited past {GIVE_UP:?} on the held lock"))
    .unwrap_or_else(|e| panic!("a {mode:?} search failed under the held lock: {e}"));
    (answer, asked.elapsed())
}

/// With every card's vector stored, a search by meaning or by words and
/// meaning answers at once while another process holds the write lock, as a
/// search by words does, and finds the same cards it finds unlocked.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_meaning_search_answers_at_once_while_work_db_is_held() {
    let w = world().await;
    let mut unlocked = Vec::new();
    for mode in [SearchMode::Vector, SearchMode::Mixed] {
        unlocked.push(keys(&timed(&w, mode, "plover").await.0));
    }
    let all: Vec<String> = ["c0", "c1", "c2"].map(str::to_owned).to_vec();
    assert!(unlocked.iter().all(|keys| *keys == all), "{unlocked:?}");
    let lock = HeldWriteLock::take(&w.work_db);
    for (mode, expected) in [SearchMode::Keyword, SearchMode::Vector, SearchMode::Mixed]
        .into_iter()
        .zip(std::iter::once(all).chain(unlocked))
    {
        let (answer, took) = timed(&w, mode, "plover").await;
        eprintln!("{mode:?} search under the held lock: {took:?}");
        assert!(
            took < AT_ONCE,
            "a {mode:?} search took {took:?} under the held lock"
        );
        assert_eq!(keys(&answer), expected, "{mode:?}");
    }
    lock.release();
}

/// A card added since the vectors were stored has none. Under a held lock a
/// search by meaning still answers at once: it counts the card as waiting and
/// never ranks it by meaning, while a search by words and meaning finds it by
/// its words.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_card_with_no_vector_waits_while_work_db_is_held() {
    let w = world().await;
    card(&w.work, "fresh", "plover chick chick").await;
    let lock = HeldWriteLock::take(&w.work_db);
    for (mode, found) in [(SearchMode::Vector, false), (SearchMode::Mixed, true)] {
        let (answer, took) = timed(&w, mode, "chick").await;
        eprintln!("{mode:?} search with a card waiting under the held lock: {took:?}");
        assert!(
            took < AT_ONCE,
            "a {mode:?} search took {took:?} under the held lock"
        );
        assert_eq!(answer.filtered.not_embedded_yet, 1, "{mode:?}");
        assert_eq!(answer.filtered.embedded_now, 0, "{mode:?}");
        assert_eq!(
            keys(&answer).contains(&"fresh".to_owned()),
            found,
            "{mode:?}: {:?}",
            answer.cards
        );
    }
    lock.release();
}
