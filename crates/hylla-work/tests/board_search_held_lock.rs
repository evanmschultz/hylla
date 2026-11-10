//! A search by meaning is a read: while another process holds `work.db`'s
//! write lock it answers as a search by words does, at once. Real SQLite for
//! both files, the shipped lock policy, and the board model declared through
//! the one embedding route to a loopback provider.

use std::sync::Arc;
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WEIGHTS_DEFAULTS_TOML};
use hylla_settings::{BoardSearchSettings, SettingsDb};
use hylla_test_support::fixture_server::{
    BagOfWordsServer, bag_of_words_vector, spawn_bag_of_words_embeddings_server,
};
use hylla_test_support::lock::HeldWriteLock;
use hylla_work::{
    Author, BoardSearchRequest, DeclaredColumns, NewCard, SearchMode, WorkGraph,
    ready_declared_board_search, search_board_as_declared,
};

const DIM: u32 = 16;

/// Well under one statement's wait of the shipped lock policy (seconds), so a
/// search that queued on the rival's lock is caught; long enough for a
/// loopback model call and a scan on a loaded machine.
const AT_ONCE: Duration = Duration::from_secs(2);

/// Past this the search is waiting out the lock, whatever it says after.
const GIVE_UP: Duration = Duration::from_secs(15);

/// The shipped lock policy, the weights mixed search fuses under, and the
/// board model routed to `fixture`.
fn declared(fixture: &BagOfWordsServer) -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    hylla_config::push_shipped_defaults(&mut cascade).expect("shipped resource bounds");
    cascade.push(Layer::defaults(WEIGHTS_DEFAULTS_TOML).expect("weights definition"));
    cascade.push(Layer::defaults(hylla_config::EMBED_FLOW_DEFAULTS_TOML).expect("flow definition"));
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

/// A board of plover cards with meaning search on and its index made.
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
        })
        .await
        .expect("meaning search on");
    assert!(
        ready_declared_board_search(&work, &settings, Some(&cascade))
            .await
            .expect("index"),
        "the index is made here"
    );
    settings
        .setting_set(
            "models.embed_board",
            &serde_json::json!({
                "model": "fx/fixture-bag-of-words", "embedding_dim": DIM,
                "max_input_tokens": 8192, "tokenizer": "cl100k_base", "max_batch_tokens": 100000,
            }),
        )
        .await
        .expect("accepted model");
    settings
        .setting_set(
            "providers.fx",
            &serde_json::json!({
                "base_url": format!("{}/v1", fixture.base_url), "auth_mode": "none",
                "timeout_ms": 5000, "connect_timeout_ms": 5000,
            }),
        )
        .await
        .expect("accepted provider");
    let mut cascade = cascade;
    cascade.push(
        settings
            .declared_layer()
            .await
            .expect("accepted declarations"),
    );
    let work = work
        .with_board_write_embeddings(settings.clone(), cascade.clone())
        .expect("durable consumer");
    work.prepare_board_embeddings()
        .await
        .expect("publish fixture vectors");
    work.stop_board_write_embeddings()
        .await
        .expect("join consumer");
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
            title: "bird".to_owned(),
            column: "backlog".to_owned(),
            body: body.to_owned(),
            to: Vec::new(),
        },
        &DeclaredColumns::new(["backlog"]).expect("columns"),
    )
    .await
    .expect("card");
}

fn asking(mode: SearchMode, words: &str) -> BoardSearchRequest {
    BoardSearchRequest {
        query: Some(words.to_owned()),
        mode: Some(mode),
        ..BoardSearchRequest::default()
    }
}

/// One search, timed; a search still waiting at [`GIVE_UP`] fails the test.
async fn timed(w: &World, mode: SearchMode, words: &str) -> (Vec<String>, Duration) {
    let calls = w._fixture.calls.load(std::sync::atomic::Ordering::SeqCst);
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
    assert_eq!(answer.filtered.embedded_now, 0, "search prepares no items");
    assert_eq!(
        w._fixture.calls.load(std::sync::atomic::Ordering::SeqCst) - calls,
        usize::from(mode != SearchMode::Keyword),
        "only the query reaches the provider"
    );
    let mut keys: Vec<String> = answer.cards.into_iter().map(|c| c.key).collect();
    keys.sort();
    (keys, asked.elapsed())
}

/// With every card's vector saved, a search by meaning or by words and
/// meaning answers at once while another process holds the write lock, as a
/// search by words does, and finds the same cards it finds unlocked.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_meaning_search_answers_at_once_while_work_db_is_held() {
    let w = world().await;
    let mut unlocked = Vec::new();
    for mode in [SearchMode::Vector, SearchMode::Mixed] {
        // Published coverage makes these query-only controls independent of writes.
        unlocked.push(timed(&w, mode, "plover").await.0);
    }
    let all: Vec<String> = ["c0", "c1", "c2"].map(str::to_owned).to_vec();
    assert!(unlocked.iter().all(|keys| *keys == all), "{unlocked:?}");
    let lock = HeldWriteLock::take(&w.work_db);
    for (mode, expected) in [SearchMode::Keyword, SearchMode::Vector, SearchMode::Mixed]
        .into_iter()
        .zip(std::iter::once(all).chain(unlocked))
    {
        let (keys, took) = timed(&w, mode, "plover").await;
        eprintln!("{mode:?} search under the held lock: {took:?}");
        assert!(
            took < AT_ONCE,
            "a {mode:?} search took {took:?} under the held lock"
        );
        assert_eq!(keys, expected, "{mode:?}");
    }
    lock.release();
}

/// Cosine worked wholly in `f32`, the likeliest form of a second formula
/// drifting from the store's; here only to show the card below tells the two
/// apart.
#[allow(clippy::cast_possible_truncation)]
fn f32_score(query: &[f32], piece: &[f32]) -> f32 {
    let (mut dot, mut left, mut right) = (0.0_f32, 0.0_f32, 0.0_f32);
    for (l, r) in query.iter().zip(piece) {
        dot += l * r;
        left += l * l;
        right += r * r;
    }
    dot / (left.sqrt() * right.sqrt())
}

/// Pending cards stay keyword-searchable under a write lock. Meaning search
/// excludes them until the durable consumer publishes their current generation.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_card_with_no_saved_vector_is_found_at_once_while_work_db_is_held() {
    let w = world().await;
    timed(&w, SearchMode::Vector, "plover").await;
    // Words whose cosine against "chick" comes out differently in `f32`
    // arithmetic, so the score check below fails on a second formula.
    const FRESH: &str = "plover chick chick";
    card(&w.work, "fresh", FRESH).await;
    let lock = HeldWriteLock::take(&w.work_db);
    for mode in [SearchMode::Vector, SearchMode::Mixed] {
        let (keys, took) = timed(&w, mode, "chick").await;
        eprintln!("{mode:?} search with an unsaved vector under the held lock: {took:?}");
        assert!(
            took < AT_ONCE,
            "a {mode:?} search took {took:?} under the held lock"
        );
        assert_eq!(
            keys.contains(&"fresh".to_owned()),
            mode == SearchMode::Mixed,
            "only the keyword leg may include pending text: {mode:?}: {keys:?}"
        );
    }
    let in_hand = search_board_as_declared(
        &w.work,
        Some(&w.settings),
        Some(&w.cascade),
        asking(SearchMode::Vector, "chick"),
    )
    .await
    .expect("search");
    assert!(!in_hand.cards.iter().any(|card| card.key == "fresh"));
    assert_eq!(
        in_hand.filtered.embedded_now, 0,
        "search never prepares items"
    );
    lock.release();
    let work = w
        .work
        .clone()
        .with_board_write_embeddings(w.settings.clone(), w.cascade.clone())
        .expect("fresh durable consumer");
    work.prepare_board_embeddings()
        .await
        .expect("publish pending card");
    work.stop_board_write_embeddings()
        .await
        .expect("join consumer");
    let saved = search_board_as_declared(
        &w.work,
        Some(&w.settings),
        Some(&w.cascade),
        asking(SearchMode::Vector, "chick"),
    )
    .await
    .expect("search");
    assert_eq!(saved.filtered.embedded_now, 0, "{:?}", saved.filtered);
    let score = |answer: &hylla_work::BoardSearchAnswer| {
        answer
            .cards
            .iter()
            .find(|c| c.key == "fresh")
            .and_then(|c| c.score)
            .expect("fresh is found")
    };
    let (query, piece) = (
        bag_of_words_vector("chick", DIM as usize),
        bag_of_words_vector(&format!("bird\n\n{FRESH}"), DIM as usize),
    );
    assert_ne!(
        f64::from(f32_score(&query, &piece)).to_bits(),
        score(&saved).to_bits(),
        "precondition: the scan's score for the fresh card differs from f32 arithmetic's"
    );
    assert!(
        score(&saved) > 0.1,
        "published meaning score passes the declared threshold"
    );
    let after = search_board_as_declared(
        &w.work,
        Some(&w.settings),
        Some(&w.cascade),
        asking(SearchMode::Vector, "chick"),
    )
    .await
    .expect("search");
    assert_eq!(after.filtered.embedded_now, 0, "{:?}", after.filtered);
}
