//! A search is a read: a card edited or deleted while a search by meaning
//! embeds it never fails the search. Real SQLite `work.db`, the declared
//! board search route the MCP tool calls, and a loopback provider that holds
//! the card's embedding request until the change has landed.

use std::sync::Arc;
use std::time::Duration;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WEIGHTS_DEFAULTS_TOML};
use hylla_settings::{BoardSearchSettings, SettingsDb};
use hylla_test_support::fixture_server::{
    BagOfWordsServer, EmbedHold, spawn_bag_of_words_embeddings_server_holding,
};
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

fn declared(fixture: &BagOfWordsServer) -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WEIGHTS_DEFAULTS_TOML).expect("weights definition"));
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
    hold: Arc<EmbedHold>,
    cascade: Cascade,
    work: Arc<WorkGraph>,
    settings: SettingsDb,
    /// The card whose text the provider holds.
    changing: WorkNode,
}

/// Two plover cards with meaning search on and its index made, neither
/// embedded yet; the provider holds the `changing` card's request.
async fn world() -> World {
    let hold = EmbedHold::on(HELD);
    let fixture = spawn_bag_of_words_embeddings_server_holding(
        DIM as usize,
        "providerrefuses",
        Arc::clone(&hold),
    );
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
    card(&work, "steady", "plover nest").await;
    let changing = card(&work, "changing", &format!("plover {HELD}")).await;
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
    search_board_as_declared(
        &w.work,
        Some(&w.settings),
        Some(&w.cascade),
        mixed("plover"),
    )
    .await
    .expect("search")
}

/// Starts a search, waits until the provider holds the changing card's text,
/// runs `change`, then lets the provider answer; returns the search's answer.
async fn search_across<F>(w: &World, change: F) -> BoardSearchAnswer
where
    F: AsyncFnOnce(&World),
{
    let searching = {
        let (work, settings, cascade) =
            (Arc::clone(&w.work), w.settings.clone(), w.cascade.clone());
        tokio::spawn(async move {
            search_board_as_declared(&work, Some(&settings), Some(&cascade), mixed("plover")).await
        })
    };
    let waiting = Arc::clone(&w.hold);
    assert!(
        tokio::task::spawn_blocking(move || waiting.wait_held(GIVE_UP))
            .await
            .expect("hold wait"),
        "precondition: the search sent the changing card's text to the model"
    );
    change(w).await;
    w.hold.release();
    tokio::time::timeout(GIVE_UP, searching)
        .await
        .expect("the search finished")
        .expect("the search task")
        .unwrap_or_else(|e| panic!("a card changed mid-search failed the search: {e}"))
}

fn sorted_keys(answer: &BoardSearchAnswer) -> Vec<&str> {
    let mut keys: Vec<&str> = answer.cards.iter().map(|c| c.key.as_str()).collect();
    keys.sort_unstable();
    keys
}

/// The card is edited after the search read the board and while the provider
/// embeds the card's old text. The search answers with both cards, ranks the
/// edited one by the text it read, names it, and saves no vector for that
/// stale text; the next search embeds the card's new text.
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
    assert_eq!(
        answer.filtered.changed_while_embedding,
        vec![w.changing.id.clone()],
        "the edited card is named: ranked by the text this search read"
    );
    let changing = answer
        .cards
        .iter()
        .find(|c| c.key == "changing")
        .expect("the edited card is returned");
    assert!(
        changing
            .reasons
            .iter()
            .any(|r| r.via == MatchVia::Vector && r.node == w.changing.id),
        "the edited card keeps its meaning score, made from the text this search read: {:?}",
        changing.reasons
    );

    // The stale vector was never saved, and the steady card's was: the next
    // search embeds the card's new text and nothing else: the edit's own
    // thread line is a change line, which is never embedded.
    let after = search(&w).await;
    assert_eq!(after.filtered.embedded_now, 1, "{:?}", after.filtered);
    assert!(after.filtered.changed_while_embedding.is_empty());
    let again = search(&w).await;
    assert_eq!(again.filtered.embedded_now, 0, "{:?}", again.filtered);
}

/// The card is deleted while the provider embeds it. The search answers with
/// the board it read, the deleted card in it and named; no vector is saved
/// for it, and the next search no longer has it.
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
    assert_eq!(
        sorted_keys(&answer),
        ["changing", "steady"],
        "{:?}",
        answer.cards
    );
    assert_eq!(
        answer.filtered.changed_while_embedding,
        vec![w.changing.id.clone()],
        "the deleted card is named"
    );

    let after = search(&w).await;
    assert_eq!(sorted_keys(&after), ["steady"], "{:?}", after.cards);
    assert_eq!(after.filtered.embedded_now, 0, "{:?}", after.filtered);
}
