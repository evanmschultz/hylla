//! A durable consumer must not publish a changed generation. Searches use
//! only current published vectors while item embedding waits on the provider.

use std::sync::Arc;
use std::time::Duration;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WEIGHTS_DEFAULTS_TOML};
use hylla_settings::{BoardSearchSettings, SettingsDb};
use hylla_test_support::fixture_server::{BagOfWordsServer, bag_of_words_vector};
use hylla_work::{
    Author, Board, BoardSearchAnswer, BoardSearchRequest, DeclaredColumns, MatchVia, NewCard,
    SearchMode, WorkGraph, WorkLimits, WorkNode, ready_declared_board_search,
    search_board_as_declared,
};

const DIM: u32 = 16;

/// The word only the card being changed carries, so the provider holds that
/// card's embedding request and no other.
const HELD: &str = "heldpiece";

/// Past this the search or the hold is stuck, whatever it says after.
const GIVE_UP: Duration = Duration::from_secs(15);

struct ProviderHold {
    entered: tokio::sync::Notify,
    released: std::sync::Mutex<bool>,
    changed: std::sync::Condvar,
}

impl ProviderHold {
    fn release(&self) {
        *self.released.lock().expect("provider hold") = true;
        self.changed.notify_all();
    }
}

// Item preparation must not prevent this provider from serving query HTTP.
fn concurrent_provider() -> (Arc<BagOfWordsServer>, Arc<ProviderHold>) {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::sync::atomic::{AtomicUsize, Ordering};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("provider port");
    let fixture = Arc::new(BagOfWordsServer {
        base_url: format!(
            "http://{}",
            listener.local_addr().expect("provider address")
        ),
        calls: AtomicUsize::new(0),
        embedded: AtomicUsize::new(0),
        refused_sends: AtomicUsize::new(0),
    });
    let hold = Arc::new(ProviderHold {
        entered: tokio::sync::Notify::new(),
        released: std::sync::Mutex::new(false),
        changed: std::sync::Condvar::new(),
    });
    let listener = Arc::new(std::sync::Mutex::new(listener));
    // Two workers keep the held item and query HTTP independent and bounded.
    for _ in 0..2 {
        let listener = Arc::clone(&listener);
        let counters = Arc::clone(&fixture);
        let gate = Arc::clone(&hold);
        std::thread::spawn(move || {
            loop {
                let (mut stream, _) = listener
                    .lock()
                    .expect("provider listener")
                    .accept()
                    .expect("provider connection");
                stream
                    .set_read_timeout(Some(GIVE_UP))
                    .expect("provider read bound");
                stream
                    .set_write_timeout(Some(GIVE_UP))
                    .expect("provider write bound");
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).expect("request route");
                assert_eq!(line.trim_end(), "POST /v1/embeddings HTTP/1.1");
                let mut length = None;
                loop {
                    line.clear();
                    assert!(reader.read_line(&mut line).expect("request header") > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case("content-length") {
                            length = Some(value.trim().parse::<usize>().expect("body length"));
                        }
                    }
                }
                let mut body = vec![0; length.expect("Content-Length")];
                reader.read_exact(&mut body).expect("request body");
                let request: serde_json::Value =
                    serde_json::from_slice(&body).expect("request JSON");
                let texts: Vec<String> = match &request["input"] {
                    serde_json::Value::String(text) => vec![text.clone()],
                    serde_json::Value::Array(texts) => texts
                        .iter()
                        .map(|text| text.as_str().expect("input text").to_owned())
                        .collect(),
                    other => panic!("invalid embedding input: {other}"),
                };
                counters.calls.fetch_add(1, Ordering::SeqCst);
                if texts.iter().any(|text| text.contains(HELD)) {
                    gate.entered.notify_one();
                    let released = gate.released.lock().expect("provider hold");
                    let (released, _) = gate
                        .changed
                        .wait_timeout_while(released, GIVE_UP, |released| !*released)
                        .expect("provider release");
                    assert!(*released, "held provider request was not released");
                }
                let data: Vec<_> = texts
                    .iter()
                    .enumerate()
                    .map(|(index, text)| {
                        serde_json::json!({
                            "object": "embedding", "index": index,
                            "embedding": bag_of_words_vector(text, DIM as usize),
                        })
                    })
                    .collect();
                let body = serde_json::json!({"object": "list", "data": data}).to_string();
                counters.embedded.fetch_add(texts.len(), Ordering::SeqCst);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len(),
                );
                stream
                    .write_all(response.as_bytes())
                    .expect("provider response");
            }
        });
    }
    (fixture, hold)
}

fn declared(fixture: &BagOfWordsServer) -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    hylla_config::push_shipped_defaults(&mut cascade).expect("shipped resource bounds");
    cascade.push(Layer::defaults(WEIGHTS_DEFAULTS_TOML).expect("weights definition"));
    cascade.push(
        Layer::defaults("[board.write_embeddings]\nretry_interval_ms = 60000\n")
            .expect("explicit consumer scheduling"),
    );
    cascade
        .push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade.push(
        Layer::defaults(&format!(
            "[models.embed_board]\nmodel = \"fx/fixture-bag-of-words\"\nembedding_dim = {DIM}\n\
             max_input_tokens = 8192\ntokenizer = \"cl100k_base\"\nmax_batch_tokens = 100000\n\n\
             [providers.fx]\nbase_url = \"{}/v1\"\nauth_mode = \"none\"\n\
             timeout_ms = 20000\nconnect_timeout_ms = 5000\n",
            fixture.base_url
        ))
        .expect("board model declaration"),
    );
    cascade
}

struct World {
    _dir: tempfile::TempDir,
    _fixture: Arc<BagOfWordsServer>,
    hold: Arc<ProviderHold>,
    cascade: Cascade,
    work: Arc<WorkGraph>,
    settings: SettingsDb,
    /// The card whose text the provider holds.
    changing: WorkNode,
}

/// Two plover cards with meaning search on and its index made, neither
/// embedded yet; the provider holds the `changing` card's request.
async fn world() -> World {
    let (fixture, hold) = concurrent_provider();
    let cascade = declared(&fixture);
    let dir = tempfile::tempdir().expect("tempdir");
    let work = Arc::new(
        WorkGraph::open_at(
            &Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path"),
            &cascade,
        )
        .await
        .expect("open"),
    );
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    settings
        .board_search_set(&BoardSearchSettings {
            embeddings: true,
            embedding_model: Some("embed_board".to_owned()),
            similarity_threshold: Some(0.0),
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
                "timeout_ms": 20000, "connect_timeout_ms": 5000,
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
    card(&work, "steady", "plover nest").await;
    let prepared = work
        .as_ref()
        .clone()
        .with_board_write_embeddings(settings.clone(), cascade.clone())
        .expect("consumer");
    prepared
        .prepare_board_embeddings()
        .await
        .expect("steady coverage");
    prepared
        .stop_board_write_embeddings()
        .await
        .expect("join steady consumer");
    let changing = card(&prepared, "changing", &format!("plover {HELD}")).await;
    let work = Arc::new(
        prepared
            .with_board_write_embeddings(settings.clone(), cascade.clone())
            .expect("changing consumer"),
    );
    World {
        _dir: dir,
        _fixture: fixture,
        hold,
        cascade,
        work,
        settings,
        changing,
    }
}

async fn card(work: &WorkGraph, key: &str, body: &str) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: Author::new("orch").expect("author"),
            title: "bird".to_owned(),
            column: "backlog".to_owned(),
            body: body.to_owned(),
            to: Vec::new(),
        },
        &DeclaredColumns::new(["backlog"]).expect("columns"),
    )
    .await
    .expect("card")
}

fn mixed(words: &str) -> BoardSearchRequest {
    BoardSearchRequest {
        query: Some(words.to_owned()),
        mode: Some(SearchMode::Mixed),
        ..BoardSearchRequest::default()
    }
}

async fn search(w: &World) -> BoardSearchAnswer {
    let calls = w._fixture.calls.load(std::sync::atomic::Ordering::SeqCst);
    let answer = search_board_as_declared(
        &w.work,
        Some(&w.settings),
        Some(&w.cascade),
        mixed("plover"),
    )
    .await
    .expect("search");
    assert_eq!(
        w._fixture.calls.load(std::sync::atomic::Ordering::SeqCst) - calls,
        1,
        "search embeds only its query"
    );
    answer
}

/// Holds durable preparation across a change, then checks the live search view.
async fn search_across<F>(w: &World, change: F) -> BoardSearchAnswer
where
    F: AsyncFnOnce(&World),
{
    let preparing = {
        let work = Arc::clone(&w.work);
        tokio::spawn(async move { work.prepare_board_embeddings().await })
    };
    tokio::time::timeout(GIVE_UP, w.hold.entered.notified())
        .await
        .expect("precondition: durable preparation sent the changing text to the model");
    let before = search(w).await;
    assert_eq!(before.filtered.embedded_now, 0);
    assert!(
        !before
            .cards
            .iter()
            .flat_map(|card| &card.reasons)
            .any(|reason| reason.via == MatchVia::Vector && reason.node == w.changing.id),
        "unpublished generation must have no meaning score"
    );
    change(w).await;
    let stopping = w.work.stop_board_write_embeddings();
    tokio::pin!(stopping);
    tokio::select! {
        biased;
        result = &mut stopping => panic!("consumer stopped before held turn completed: {result:?}"),
        () = std::future::ready(()) => {}
    }
    w.hold.release();
    let refused = tokio::time::timeout(GIVE_UP, preparing)
        .await
        .expect("durable turn finished")
        .expect("preparation task")
        .expect_err("changed generation must refuse publication");
    assert!(
        refused
            .to_string()
            .contains("board changed while embedding"),
        "{refused}"
    );
    tokio::time::timeout(GIVE_UP, stopping)
        .await
        .expect("stop joins")
        .expect("consumer released");
    search(w).await
}

fn sorted_keys(answer: &BoardSearchAnswer) -> Vec<&str> {
    let mut keys: Vec<&str> = answer.cards.iter().map(|c| c.key.as_str()).collect();
    keys.sort_unstable();
    keys
}

/// An edit invalidates the held generation. Only a fresh durable turn can
/// publish the edited text and its thread line.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_card_edited_while_a_search_embeds_it_never_fails_the_search() {
    let w = world().await;
    let answer = search_across(&w, async |w: &World| {
        let limits = WorkLimits::resolve(&w.cascade).expect("limits");
        Board::new(&w.work, &w.settings)
            .edit(
                &w.changing,
                &Author::new("orch").expect("author"),
                None,
                Some(format!("plover {HELD} now edited")),
                &limits,
            )
            .await
            .expect("the edit lands while the search waits on the model");
    })
    .await;
    assert_eq!(
        sorted_keys(&answer),
        ["changing", "steady"],
        "{:?}",
        answer.cards
    );
    assert!(answer.filtered.changed_while_embedding.is_empty());
    assert_eq!(answer.filtered.embedded_now, 0);
    let changing = answer
        .cards
        .iter()
        .find(|c| c.key == "changing")
        .expect("the edited card is returned");
    assert!(
        !changing
            .reasons
            .iter()
            .any(|r| r.via == MatchVia::Vector && r.node == w.changing.id),
        "edited generation must have no stale meaning score: {:?}",
        changing.reasons
    );

    let embedded = w
        ._fixture
        .embedded
        .load(std::sync::atomic::Ordering::SeqCst);
    let work = w
        .work
        .as_ref()
        .clone()
        .with_board_write_embeddings(w.settings.clone(), w.cascade.clone())
        .expect("retry consumer");
    work.prepare_board_embeddings()
        .await
        .expect("publish edited generation");
    work.stop_board_write_embeddings()
        .await
        .expect("join retry consumer");
    assert_eq!(
        w._fixture
            .embedded
            .load(std::sync::atomic::Ordering::SeqCst)
            - embedded,
        2,
        "retry prepares exactly the edited card and its thread line, never steady coverage"
    );
    let after = search(&w).await;
    assert!(
        after
            .cards
            .iter()
            .flat_map(|card| &card.reasons)
            .any(|reason| reason.via == MatchVia::Vector && reason.node == w.changing.id),
        "accepted retry must publish the edited generation"
    );
    assert_eq!(after.filtered.embedded_now, 0, "{:?}", after.filtered);
    assert!(after.filtered.changed_while_embedding.is_empty());
    let again = search(&w).await;
    assert_eq!(again.filtered.embedded_now, 0, "{:?}", again.filtered);
}

/// A deleted generation stays absent after a held provider response and a
/// fresh durable retry.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_card_deleted_while_a_search_embeds_it_never_fails_the_search() {
    let w = world().await;
    let answer = search_across(&w, async |w: &World| {
        w.work
            .delete_card(&w.changing)
            .await
            .expect("the delete lands while the search waits on the model");
    })
    .await;
    assert_eq!(sorted_keys(&answer), ["steady"], "{:?}", answer.cards);
    assert!(answer.filtered.changed_while_embedding.is_empty());
    let calls = w._fixture.calls.load(std::sync::atomic::Ordering::SeqCst);
    let work = w
        .work
        .as_ref()
        .clone()
        .with_board_write_embeddings(w.settings.clone(), w.cascade.clone())
        .expect("retry consumer");
    work.prepare_board_embeddings()
        .await
        .expect("deleted generation needs no embedding");
    work.stop_board_write_embeddings()
        .await
        .expect("join retry consumer");
    assert_eq!(
        w._fixture.calls.load(std::sync::atomic::Ordering::SeqCst),
        calls,
        "retry must neither re-embed steady coverage nor resurrect deleted content"
    );
    let after = search(&w).await;
    assert_eq!(sorted_keys(&after), ["steady"], "{:?}", after.cards);
    assert_eq!(after.filtered.embedded_now, 0, "{:?}", after.filtered);
}
