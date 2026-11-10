//! One board search: filters by column and state, keyword search over every
//! piece of card text, vector and mixed search through board embeddings.
//! Real SQLite `work.db` files and the store's real full-text index; vectors
//! come through the declared embedding route and its real HTTP client, from a
//! loopback provider that answers bag-of-words vectors, because the subject
//! here is the plumbing, not what a model means. The real-model tier is at the
//! bottom.

use std::collections::BTreeSet;
use std::num::{NonZeroU32, NonZeroUsize};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_llm::{Embedder, OpenAiCompat};
use hylla_model::UnitWeight;
use hylla_test_support::fixture_server::{BagOfWordsServer, spawn_bag_of_words_embeddings_server};
use hylla_work::{
    AttachPolicy, AttachmentFile, Author, BoardEmbedder, BoardQuery, BoardSearch, BoardSearchPage,
    BoardVectors, CardKind, CardState, DeclaredColumns, MatchField, MatchVia, MixedWeights,
    NewCard, NewQuestion, NewWorkNode, WorkEdgeKind, WorkError, WorkGraph, WorkLimits,
    WorkNodeKind,
};

#[path = "support/board_search_timing.rs"]
mod board_search_timing;

#[path = "support/board_search_paid.rs"]
mod board_search_paid;

const DIM: u32 = 16;

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    hylla_config::push_shipped_defaults(&mut cascade).expect("host definitions");
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade.push(Layer::defaults(hylla_config::EMBED_FLOW_DEFAULTS_TOML).expect("flow definition"));
    cascade
}

async fn open(dir: &tempfile::TempDir) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph")
}

fn columns() -> DeclaredColumns {
    DeclaredColumns::new(["backlog", "running", "done"]).expect("declared columns")
}

fn orch() -> Author {
    Author::new("orchestrator").expect("author")
}

fn limits() -> WorkLimits {
    WorkLimits::resolve(&cascade()).expect("limits")
}

async fn card(
    work: &WorkGraph,
    key: &str,
    column: &str,
    title: &str,
    body: &str,
) -> hylla_work::WorkNode {
    work.create_card(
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

async fn note(
    work: &WorkGraph,
    kind: WorkNodeKind,
    key: &str,
    on: &hylla_work::WorkNode,
    body: &str,
) -> hylla_work::WorkNode {
    work.create(
        NewWorkNode {
            kind,
            key: key.to_owned(),
            author: orch(),
            body: body.to_owned(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::On, on.id.clone())],
    )
    .await
    .expect("note")
}

async fn ask(
    work: &WorkGraph,
    key: &str,
    on: &hylla_work::WorkNode,
    title: &str,
    body: &str,
) -> hylla_work::WorkNode {
    work.ask(
        &on.id,
        NewQuestion {
            key: key.to_owned(),
            author: orch(),
            title: title.to_owned(),
            body: body.to_owned(),
            refs: Vec::new(),
            to: Vec::new(),
            terminal: None,
        },
        &limits(),
        &[],
    )
    .await
    .expect("question")
}

fn search(query: Option<BoardQuery>) -> BoardSearch {
    BoardSearch {
        query,
        ..BoardSearch::default()
    }
}

fn keys(page: &BoardSearchPage) -> Vec<&str> {
    page.cards.iter().map(|c| c.key.as_str()).collect()
}

fn keyword(text: &str) -> Option<BoardQuery> {
    Some(BoardQuery::Keyword(text.to_owned()))
}

/// A card in each place text can live, each carrying a word found nowhere
/// else, so a keyword names exactly one place.
async fn board_with_every_piece(work: &WorkGraph, files: &tempfile::TempDir) {
    let a = card(work, "a", "backlog", "quokka plan", "the alpaca body").await;
    note(work, WorkNodeKind::Comment, "a-c", &a, "a narwhal remark").await;
    note(work, WorkNodeKind::Outcome, "a-o", &a, "the ocelot result").await;
    let b = card(work, "b", "running", "second card", "nothing special").await;
    let q = ask(work, "b-q", &b, "which pangolin", "pick the pangolin route").await;
    work.answer(&q, orch(), "the wombat route")
        .await
        .expect("answer");
    let path = files.path().join("gecko-notes.txt");
    std::fs::write(&path, b"notes").expect("file");
    let policy = work.attach_policy(AttachPolicy::new(
        std::num::NonZeroU64::new(1024).expect("non-zero"),
    ));
    let file = AttachmentFile::probe(&path, Some("text/plain"), &policy).expect("probe");
    work.attach(&b.id, orch(), file).await.expect("attach");
}

#[tokio::test]
async fn keyword_reaches_every_piece_of_card_text_and_names_where() {
    let dir = tempfile::tempdir().expect("tempdir");
    let files = tempfile::tempdir().expect("files");
    let work = open(&dir).await;
    board_with_every_piece(&work, &files).await;

    let cases: [(&str, &str, MatchField); 8] = [
        ("quokka", "a", MatchField::Title),
        ("alpaca", "a", MatchField::Body),
        ("narwhal", "a", MatchField::Comment),
        ("ocelot", "a", MatchField::Outcome),
        ("pangolin", "b", MatchField::Question),
        ("wombat", "b", MatchField::Answer),
        ("gecko", "b", MatchField::Attachment),
        ("QUOKKA", "a", MatchField::Title),
    ];
    for (word, key, field) in cases {
        let page = work
            .search_board(&search(keyword(word)), None)
            .await
            .expect("search");
        assert_eq!(keys(&page), vec![key], "{word}");
        let reasons = &page.cards[0].reasons;
        assert!(
            reasons
                .iter()
                .all(|r| r.via == MatchVia::Keyword && r.field == field),
            "{word}: {reasons:?}"
        );
        assert_eq!(reasons[0].terms, vec![word.to_lowercase()], "{word}");
        assert!(page.cards[0].score.is_some_and(f64::is_finite));
        assert!(!page.truncated);
    }
}

/// The full-text index also holds each row's author and ids. A word found only
/// there is not a match, and the report counts it rather than hiding it.
#[tokio::test]
async fn a_word_found_only_in_stored_metadata_is_counted_never_returned() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    work.create_card(
        NewCard {
            key: "m".to_owned(),
            author: Author::new("zebrawriter").expect("author"),
            title: "plain title".to_owned(),
            column: "backlog".to_owned(),
            body: "plain body".to_owned(),
            to: Vec::new(),
        },
        &columns(),
    )
    .await
    .expect("card");
    let page = work
        .search_board(&search(keyword("zebrawriter")), None)
        .await
        .expect("search");
    assert!(page.cards.is_empty(), "{:?}", keys(&page));
    assert_eq!(page.report.metadata_only_hits, 1);
    assert_eq!(page.report.not_matched, 1);
}

/// The full-text index folds accents away, so the match check must too: a
/// word typed without its accent finds the card that has it, and back.
#[tokio::test]
async fn an_accent_does_not_hide_a_card_from_keyword_search() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "c", "backlog", "Café crème", "a meeting in Zürich").await;
    card(&work, "n", "backlog", "naive plan", "plain").await;
    for (word, key) in [
        ("cafe", "c"),
        ("CREME", "c"),
        ("zurich", "c"),
        ("naïve", "n"),
    ] {
        let page = work
            .search_board(&search(keyword(word)), None)
            .await
            .expect("search");
        assert_eq!(keys(&page), vec![key], "{word}: {:?}", page.report);
        assert_eq!(page.report.metadata_only_hits, 0, "{word}");
    }
}

#[tokio::test]
async fn columns_and_states_filter_alone_in_groups_and_together() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "b1", "backlog", "one", "x").await;
    let waiting = card(&work, "r1", "running", "two", "x").await;
    ask(&work, "r1-q", &waiting, "open?", "still open").await;
    let archived = card(&work, "d1", "done", "three", "x").await;
    work.archive_card(&archived, orch()).await.expect("archive");
    let answered = card(&work, "d2", "done", "four", "x").await;
    let q = ask(&work, "d2-q", &answered, "closed?", "answered").await;
    work.answer(&q, orch(), "yes").await.expect("answer");

    let run = |columns: Option<&[&str]>, states: Option<&[CardState]>| {
        let req = BoardSearch {
            columns: columns.map(|c| c.iter().map(|s| (*s).to_owned()).collect()),
            states: states.map(|s| s.iter().copied().collect()),
            ..BoardSearch::default()
        };
        let work = &work;
        async move { work.search_board(&req, None).await.expect("search") }
    };

    let all = run(None, None).await;
    assert_eq!(keys(&all).len(), 4, "all of them, archived included");
    assert_eq!(all.report.on_board, 4);
    assert!(
        all.cards
            .iter()
            .all(|c| c.score.is_none() && c.reasons.is_empty())
    );

    let done = run(Some(&["done"]), None).await;
    assert_eq!(
        BTreeSet::from_iter(keys(&done)),
        BTreeSet::from(["d1", "d2"])
    );
    assert_eq!(done.report.not_in_columns, 2);

    let group = run(Some(&["backlog", "running"]), None).await;
    assert_eq!(
        BTreeSet::from_iter(keys(&group)),
        BTreeSet::from(["b1", "r1"])
    );

    let waiting_only = run(None, Some(&[CardState::Waiting])).await;
    assert_eq!(keys(&waiting_only), vec!["r1"]);
    assert_eq!(waiting_only.report.not_in_states, 3);
    assert_eq!(
        waiting_only.cards[0].states,
        vec![CardState::Active, CardState::Waiting]
    );

    let archived_only = run(None, Some(&[CardState::Archived])).await;
    assert_eq!(keys(&archived_only), vec!["d1"]);

    let either = run(None, Some(&[CardState::Archived, CardState::Waiting])).await;
    assert_eq!(
        BTreeSet::from_iter(keys(&either)),
        BTreeSet::from(["d1", "r1"])
    );

    let both = run(Some(&["done"]), Some(&[CardState::Active])).await;
    assert_eq!(keys(&both), vec!["d2"]);
    assert_eq!(both.report.not_in_columns, 2);
    assert_eq!(both.report.not_in_states, 1);

    let none = run(Some(&[]), None).await;
    assert!(none.cards.is_empty(), "an empty column group keeps no card");
}

#[tokio::test]
async fn a_keyword_search_honours_every_filter_it_was_given() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "b", "backlog", "shared word", "lynx").await;
    let done = card(&work, "d", "done", "shared word", "lynx").await;
    work.archive_card(&done, orch()).await.expect("archive");
    let req = BoardSearch {
        columns: Some(BTreeSet::from(["done".to_owned()])),
        states: Some(BTreeSet::from([CardState::Archived])),
        query: keyword("lynx"),
        ..BoardSearch::default()
    };
    let page = work.search_board(&req, None).await.expect("search");
    assert_eq!(keys(&page), vec!["d"]);
    assert_eq!(page.report.not_in_columns, 1);
}

#[tokio::test]
async fn a_limit_pages_through_every_match_and_a_changed_board_refuses_the_cursor() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    for key in ["p1", "p2", "p3"] {
        card(&work, key, "backlog", "heron", "x").await;
    }
    let mut req = BoardSearch {
        query: keyword("heron"),
        limit: NonZeroUsize::new(2),
        ..BoardSearch::default()
    };
    let first = work.search_board(&req, None).await.expect("first");
    assert_eq!(first.cards.len(), 2);
    assert_eq!(first.matched, 3);
    assert!(first.truncated);
    req.after = first.next_cursor.clone();
    let second = work.search_board(&req, None).await.expect("second");
    assert_eq!(second.cards.len(), 1);
    assert!(!second.truncated && second.next_cursor.is_none());
    let mut seen: BTreeSet<&str> = keys(&first).into_iter().collect();
    seen.extend(keys(&second));
    assert_eq!(
        seen,
        BTreeSet::from(["p1", "p2", "p3"]),
        "every match, once"
    );

    card(&work, "p4", "backlog", "heron", "x").await;
    let stale = work.search_board(&req, None).await.expect_err("stale");
    assert!(
        matches!(stale, WorkError::SearchCursorStale { .. }),
        "{stale:?}"
    );
    req.after = Some("not-a-cursor".to_owned());
    assert!(matches!(
        work.search_board(&req, None).await,
        Err(WorkError::BadSearchCursor { .. })
    ));
}

/// The store's full-text index answers twenty rows a page. A board search
/// reads every one of its pages, so a word on 45 cards finds 45, and a page
/// the caller asks for says how many more there are and where they start.
#[tokio::test]
async fn keyword_search_reads_past_the_index_page_and_reports_every_cut() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    for i in 0..45 {
        card(&work, &format!("k{i:02}"), "backlog", "egret", "x").await;
    }
    let all = work
        .search_board(&search(keyword("egret")), None)
        .await
        .expect("search");
    assert_eq!(all.matched, 45);
    assert_eq!(all.cards.len(), 45, "no limit asked, none applied");
    assert!(!all.truncated && all.next_cursor.is_none());

    // The work counted is the work done: every index hit on every page. A
    // last word still being typed stands for every word on the board it
    // begins, so "egret" reads every row and edge of the board, once. Ended
    // by a space, "egret " is a whole word: it reads every card's compact
    // facts, one row a card, and the threads of the cards it hits, and counts
    // exactly those. The count of every node and edge is kept for the typing
    // case alone, because the whole word no longer reads the whole board.
    {
        use futures::TryStreamExt;
        use hylla_model::{EdgeQuery, NodeQuery};
        let nodes: Vec<hylla_model::Node> = work
            .storage()
            .nodes(NodeQuery::default())
            .try_collect()
            .await
            .expect("nodes");
        let edges: Vec<hylla_model::Edge> = work
            .storage()
            .edges(EdgeQuery::default())
            .try_collect()
            .await
            .expect("edges");
        assert_eq!(
            nodes.len(),
            46,
            "control: one row per card and the column's own, nothing else"
        );
        assert_eq!(all.report.keyword_hits_read, 45, "{:?}", all.report);
        assert_eq!(
            all.report.board_rows_read,
            nodes.len() + edges.len(),
            "{:?}",
            all.report
        );

        let whole = work
            .search_board(&search(keyword("egret ")), None)
            .await
            .expect("whole word");
        assert_eq!(whole.matched, 45);
        assert_eq!(whole.report.keyword_hits_read, 45, "{:?}", whole.report);
        let hit: Vec<hylla_model::NodeId> = whole.cards.iter().map(|c| c.id.clone()).collect();
        let threads = work
            .cards_search_head_at(&hit, whole.at)
            .await
            .expect("the hit cards' threads");
        assert_eq!(
            whole.report.board_rows_read,
            whole.report.on_board + threads.rows_read(),
            "{:?}",
            whole.report
        );
    }

    let mut req = BoardSearch {
        query: keyword("egret"),
        limit: NonZeroUsize::new(20),
        ..BoardSearch::default()
    };
    let mut seen = BTreeSet::new();
    let mut sizes = Vec::new();
    loop {
        let page = work.search_board(&req, None).await.expect("page");
        assert_eq!(page.matched, 45, "every page names the whole count");
        assert_eq!(page.truncated, page.next_cursor.is_some());
        sizes.push(page.cards.len());
        seen.extend(page.cards.iter().map(|c| c.key.clone()));
        match page.next_cursor {
            Some(next) => req.after = Some(next),
            None => break,
        }
    }
    assert_eq!(sizes, vec![20, 20, 5]);
    assert_eq!(seen.len(), 45, "every match once");
}

/// Any word by default; with `every_word`, only cards holding all of them,
/// counting the whole thread, so a word in a comment and one in the title
/// together make a match.
#[tokio::test]
async fn every_word_keeps_only_cards_holding_all_the_words_across_their_thread() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let both = card(&work, "both", "backlog", "linked notes", "x").await;
    note(&work, WorkNodeKind::Comment, "both-c", &both, "about files").await;
    card(&work, "one", "backlog", "linked list", "y").await;
    let any = work
        .search_board(&search(keyword("linked files")), None)
        .await
        .expect("any");
    assert_eq!(
        keys(&any).into_iter().collect::<BTreeSet<_>>(),
        BTreeSet::from(["both", "one"])
    );
    let all = work
        .search_board(
            &BoardSearch {
                query: keyword("linked files"),
                every_word: true,
                ..BoardSearch::default()
            },
            None,
        )
        .await
        .expect("all");
    assert_eq!(keys(&all), vec!["both"]);
    assert_eq!(all.report.not_matched, 1);
}

/// Searching as one types: the last word, while nothing follows it, finds
/// every word it begins, in any piece of a card's thread; every other word,
/// and a last word with a space after it, matches whole.
#[tokio::test]
async fn the_last_word_typed_matches_as_a_prefix_and_the_others_whole() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let bird = card(&work, "bird", "backlog", "Fix the pelican", "x").await;
    note(
        &work,
        WorkNodeKind::Comment,
        "bird-c",
        &bird,
        "a pelagic route",
    )
    .await;
    card(&work, "other", "backlog", "fix the gull", "y").await;
    fn found(page: &BoardSearchPage) -> BTreeSet<&str> {
        keys(page).into_iter().collect()
    }

    // "pel" begins "pelican" and "pelagic"; both are named as found.
    let pel = work
        .search_board(&search(keyword("pel")), None)
        .await
        .expect("pel");
    assert_eq!(found(&pel), BTreeSet::from(["bird"]));
    let terms: BTreeSet<&str> = pel.cards[0]
        .reasons
        .iter()
        .flat_map(|r| r.terms.iter().map(String::as_str))
        .collect();
    assert_eq!(terms, BTreeSet::from(["pelagic", "pelican"]));
    assert_eq!(
        found(
            &work
                .search_board(&search(keyword("PÉL")), None)
                .await
                .expect("case and accent")
        ),
        BTreeSet::from(["bird"])
    );

    // A space, or any mark, after the last word ends it: whole words only.
    for done in ["pel ", "pel.", "pel?"] {
        let page = work
            .search_board(&search(keyword(done)), None)
            .await
            .expect("ended");
        assert!(page.cards.is_empty(), "{done:?}: {:?}", keys(&page));
    }
    // Only the last word is a beginning; an earlier one matches whole.
    let earlier = work
        .search_board(
            &BoardSearch {
                query: keyword("pel fix"),
                every_word: true,
                ..BoardSearch::default()
            },
            None,
        )
        .await
        .expect("earlier");
    assert!(earlier.cards.is_empty(), "{:?}", keys(&earlier));
    // Every word asked, the beginning among them, across the thread.
    let every = work
        .search_board(
            &BoardSearch {
                query: keyword("fix pela"),
                every_word: true,
                ..BoardSearch::default()
            },
            None,
        )
        .await
        .expect("every");
    assert_eq!(keys(&every), vec!["bird"]);
    // Control: without "pela" on the board, every-word keeps nothing.
    let none = work
        .search_board(
            &BoardSearch {
                query: keyword("fix pex"),
                every_word: true,
                ..BoardSearch::default()
            },
            None,
        )
        .await
        .expect("none");
    assert!(none.cards.is_empty(), "{:?}", keys(&none));
}

/// One letter can begin hundreds of the board's words; every one is asked
/// of the index, and every card holding one is found.
#[tokio::test]
async fn a_one_letter_beginning_finds_every_card_whatever_it_expands_to() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let n = 300;
    for i in 0..n {
        card(
            &work,
            &format!("w{i:03}"),
            "backlog",
            &format!("w{i}x"),
            &format!("wave{i} wind{i}"),
        )
        .await;
    }
    card(&work, "none", "backlog", "calm", "sea").await;
    let page = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        work.search_board(&search(keyword("w")), None),
    )
    .await
    .expect("301-card prefix search must finish within ten seconds")
    .expect("search");
    assert_eq!(page.matched, n, "{:?}", page.report);
    assert_eq!(page.report.not_matched, 1);
}

#[tokio::test]
async fn a_query_with_no_word_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    assert!(matches!(
        work.search_board(&search(keyword(" -- ")), None).await,
        Err(WorkError::EmptyQuery)
    ));
}

#[tokio::test]
async fn a_run_steps_key_is_searchable_and_its_column_is_its_body() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let run = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Run,
                key: "run1".to_owned(),
                author: orch(),
                body: "wf".to_owned(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("run");
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Card,
            key: "run1:bisonstep".to_owned(),
            author: orch(),
            body: "running".to_owned(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::StepOf, run.id.clone())],
    )
    .await
    .expect("step card");
    let page = work
        .search_board(&search(keyword("bisonstep")), None)
        .await
        .expect("search");
    assert_eq!(keys(&page), vec!["run1:bisonstep"]);
    assert_eq!(page.cards[0].kind, CardKind::RunStep);
    assert_eq!(page.cards[0].column.as_deref(), Some("running"));
    assert_eq!(page.cards[0].reasons[0].field, MatchField::StepKey);
}

// ---------------------------------------------------------------- vectors

/// The loopback provider: bag-of-words vectors, so two texts sharing words
/// point the same way. It counts every request and every text it embeds; a
/// request carrying [`PROVIDER_REFUSES`] is refused as too long, the way a
/// provider refuses what a local token count let through.
type Fixture = BagOfWordsServer;

const PROVIDER_REFUSES: &str = "providerrefusesthis";

/// The model id the declaration routes to; the provider echoes nothing of it.
const FIXTURE_MODEL: &str = "fixture-bag-of-words";

/// The board model as an operator declares it, routed to `fixture`: the
/// embedder comes from the one embedding route, never assembled by hand.
fn embedder_batching(
    fixture: Arc<Fixture>,
    cap: usize,
    max_batch_items: Option<NonZeroUsize>,
) -> BoardEmbedder {
    let items = max_batch_items.map_or(String::new(), |n| format!("max_batch_items = {n}\n"));
    let mut declared = cascade();
    declared.push(
        Layer::defaults(&format!(
            "[models.embed_board]\nmodel = \"fx/{FIXTURE_MODEL}\"\nembedding_dim = {DIM}\n\
             max_input_tokens = {cap}\ntokenizer = \"cl100k_base\"\nmax_batch_tokens = 100000\n{items}\n\
             [providers.fx]\nbase_url = \"{}/v1\"\nauth_mode = \"none\"\n\
             timeout_ms = 5000\nconnect_timeout_ms = 5000\n",
            fixture.base_url
        ))
        .expect("board model declaration"),
    );
    BoardEmbedder::resolve(&declared, "embed_board")
        .unwrap_or_else(|e| panic!("the declared route resolves: {}", e.explain()))
}

fn embedder(fixture: Arc<Fixture>, cap: usize) -> BoardEmbedder {
    embedder_batching(fixture, cap, None)
}

fn fixture() -> Arc<Fixture> {
    spawn_bag_of_words_embeddings_server(DIM as usize, None, PROVIDER_REFUSES)
}

/// The lowest threshold a cosine allows, so the plumbing tests see every
/// embedded card; the threshold has its own test.
const KEEP_ALL: f64 = -1.0;

async fn vectors(work: &WorkGraph, fixture: Arc<Fixture>, cap: usize) -> BoardVectors {
    vectors_above(work, fixture, cap, KEEP_ALL).await
}

async fn vectors_above(
    work: &WorkGraph,
    fixture: Arc<Fixture>,
    cap: usize,
    min_similarity: f64,
) -> BoardVectors {
    BoardVectors::open(work, &cascade(), embedder(fixture, cap), min_similarity)
        .await
        .expect("vectors")
}

async fn embedding_work(
    work: &WorkGraph,
    base_url: &str,
    cap: usize,
    batch_items: Option<NonZeroUsize>,
) -> WorkGraph {
    let mut declared = cascade();
    let mut model = serde_json::json!({
        "model": format!("fx/{FIXTURE_MODEL}"), "embedding_dim": DIM,
        "max_input_tokens": cap, "tokenizer": "cl100k_base", "max_batch_tokens": 100000,
    });
    if let Some(items) = batch_items {
        model["max_batch_items"] = serde_json::json!(items.get());
    }
    let provider = serde_json::json!({
        "base_url": format!("{base_url}/v1"), "auth_mode": "none",
        "timeout_ms": 2000, "connect_timeout_ms": 2000,
    });
    let settings = hylla_settings::SettingsDb::open_in_memory()
        .await
        .expect("settings");
    settings
        .setting_set("models.embed_board", &model)
        .await
        .expect("model declaration");
    settings
        .setting_set("providers.fx", &provider)
        .await
        .expect("provider declaration");
    settings
        .board_search_set(&hylla_settings::BoardSearchSettings {
            embeddings: true,
            embedding_model: Some("embed_board".into()),
            similarity_threshold: Some(KEEP_ALL),
            keyword_weight: 1.0,
            vector_weight: 1.0,
            search_deadline_ms: Some(5000),
        })
        .await
        .expect("enable embeddings");
    declared.push(
        settings
            .declared_layer()
            .await
            .expect("accepted declarations"),
    );
    // One durable publication can contain several guarded provider requests.
    declared.push(
        Layer::defaults("[board.write_embeddings]\nbatch_items = 15000\n")
            .expect("fixture publication size"),
    );
    work.clone()
        .with_board_write_embeddings(settings, declared)
        .expect("managed consumer")
}

async fn prepared(work: &WorkGraph, fixture: &Fixture, cap: usize) -> WorkGraph {
    let work = embedding_work(work, &fixture.base_url, cap, None).await;
    work.prepare_board_embeddings()
        .await
        .expect("durable preparation");
    work.stop_board_write_embeddings()
        .await
        .expect("join consumer");
    work
}

fn vector(text: &str) -> Option<BoardQuery> {
    Some(BoardQuery::Vector(text.to_owned()))
}

/// Mixed weights on the range the shipped corpus weights declare.
fn mixed_weights(keyword: f64, vector: f64) -> MixedWeights {
    let mut declared = Cascade::new();
    declared.push(Layer::defaults(hylla_config::WEIGHTS_DEFAULTS_TOML).expect("weights"));
    let range = hylla_config::resolve_weights_config(&declared).expect("weights resolve");
    MixedWeights {
        keyword: UnitWeight::new(keyword).expect("unit"),
        vector: UnitWeight::new(vector).expect("unit"),
        base_scale: range.base_scale.value,
        relevance_half_saturation: range.relevance_half_saturation.value,
    }
}

#[tokio::test]
async fn enabled_board_save_does_not_call_the_embedding_provider() {
    use hylla_test_support::fixture_server::{
        EmbedHold, spawn_bag_of_words_embeddings_server_holding,
    };

    let dir = tempfile::tempdir().expect("tempdir");
    let hold = EmbedHold::on("ship the build");
    let f =
        spawn_bag_of_words_embeddings_server_holding(DIM as usize, PROVIDER_REFUSES, hold.clone());
    let work = open(&dir).await;
    let work = embedding_work(&work, &f.base_url, 8192, None).await;
    // A consumer may call the provider immediately; the save must not await its answer.
    let made = tokio::time::timeout(
        Duration::from_secs(1),
        card(&work, "queued-save", "backlog", "release", "ship the build"),
    )
    .await
    .expect("save must finish while the provider response is held");
    let entered = tokio::task::spawn_blocking({
        let hold = hold.clone();
        move || hold.wait_held(Duration::from_secs(5))
    })
    .await
    .expect("provider observation");
    assert!(
        entered,
        "the independent consumer must reach the held provider"
    );
    let page = work
        .search_board(&search(Some(BoardQuery::Keyword("release".into()))), None)
        .await
        .expect("keyword search");
    assert!(page.cards.iter().any(|hit| hit.id == made.id));
    assert_eq!(page.report.not_yet_embedded, Some(1));
    assert!(page.report.embedding_status.is_some());
    let empty = work
        .search_board(
            &search(Some(BoardQuery::Keyword("absentword".into()))),
            None,
        )
        .await
        .expect("empty search");
    assert!(empty.cards.is_empty());
    assert_eq!(empty.report.not_yet_embedded, Some(1));
    let mut private = search(Some(BoardQuery::Keyword("release".into())));
    private.withheld.insert("backlog".into());
    let hidden = work
        .search_board(&private, None)
        .await
        .expect("private search");
    assert!(hidden.cards.is_empty());
    assert_eq!(hidden.report.not_yet_embedded, Some(0));
    assert!(hidden.report.embedding_status.is_none());
    hold.release();
    work.stop_board_write_embeddings()
        .await
        .expect("join held publication");
    let published = work
        .search_board(&search(Some(BoardQuery::Keyword("release".into()))), None)
        .await
        .expect("published keyword search");
    assert!(published.cards.iter().any(|hit| hit.id == made.id));
    assert_eq!(published.report.not_yet_embedded, Some(0));
    assert!(published.report.embedding_status.is_none());
}

#[tokio::test]
async fn stopped_board_worker_releases_ownership_and_reopens_durable_work() {
    use hylla_test_support::fixture_server::{
        EmbedHold, spawn_bag_of_words_embeddings_server_holding,
    };
    let dir = tempfile::tempdir().expect("tempdir");
    let hold = EmbedHold::on("first batch");
    let f =
        spawn_bag_of_words_embeddings_server_holding(DIM as usize, PROVIDER_REFUSES, hold.clone());
    let mut declared = cascade();
    let model = serde_json::json!({"model": format!("fx/{FIXTURE_MODEL}"), "embedding_dim": DIM,
        "max_input_tokens": 8192, "tokenizer": "cl100k_base", "max_batch_tokens": 100000});
    let provider = serde_json::json!({"base_url": format!("{}/v1", f.base_url), "auth_mode": "none",
        "timeout_ms": 5000, "connect_timeout_ms": 5000});
    declared.push(
        Layer::defaults(&format!(
            "[models.embed_board]\nmodel = \"fx/{FIXTURE_MODEL}\"\nembedding_dim = {DIM}\n\
         max_input_tokens = 8192\ntokenizer = \"cl100k_base\"\nmax_batch_tokens = 100000\n\
         [providers.fx]\nbase_url = \"{}/v1\"\nauth_mode = \"none\"\n\
         timeout_ms = 5000\nconnect_timeout_ms = 5000\n",
            f.base_url
        ))
        .expect("model declaration"),
    );
    let settings = hylla_settings::SettingsDb::open_in_memory()
        .await
        .expect("settings");
    settings
        .setting_set("models.embed_board", &model)
        .await
        .expect("model");
    settings
        .setting_set("providers.fx", &provider)
        .await
        .expect("provider");
    settings
        .board_search_set(&hylla_settings::BoardSearchSettings {
            embeddings: true,
            embedding_model: Some("embed_board".into()),
            similarity_threshold: Some(0.3),
            keyword_weight: 1.0,
            vector_weight: 1.0,
            search_deadline_ms: Some(5000),
        })
        .await
        .expect("enable embeddings");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("path");
    let work = WorkGraph::open_at(&path, &declared)
        .await
        .expect("work")
        .with_author_ids(settings.clone())
        .await
        .expect("author ids")
        .with_board_write_embeddings(settings.clone(), declared.clone())
        .expect("consumer");
    let first = card(&work, "before-stop", "backlog", "release", "first batch").await;
    let entered = tokio::task::spawn_blocking({
        let hold = hold.clone();
        move || hold.wait_held(Duration::from_secs(5))
    })
    .await
    .expect("provider observation");
    assert!(entered, "worker must own an in-flight provider batch");
    let stopping = tokio::spawn({
        let work = work.clone();
        async move { work.stop_board_write_embeddings().await }
    });
    tokio::task::yield_now().await;
    assert!(
        !stopping.is_finished(),
        "stop must join, not abandon the held batch"
    );
    hold.release();
    tokio::time::timeout(Duration::from_secs(5), stopping)
        .await
        .expect("bounded stop")
        .expect("stop task")
        .expect("joined and released");
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if work
                .board_write_embedding(&first)
                .await
                .expect("first status")
                .is_some_and(|status| status.failure.is_none())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("first managed completion");
    tokio::time::timeout(Duration::from_secs(5), work.stop_board_write_embeddings())
        .await
        .expect("bounded stop")
        .expect("joined and released");
    // A retained projection clone must not keep a stopped consumer's durable lease alive.
    let retained = work.clone();
    let scope = hylla_model::ArtifactRef::new("hylla.work", "main").expect("scope");
    let identity = settings.board_embedding_identity().await.expect("identity");
    let declaration =
        hylla_storage::WorkEmbeddingDeclarationId::parse(identity.declaration_digest())
            .expect("digest");
    let job = retained
        .storage()
        .admit_work_embedding_job(&scope, &declaration)
        .await
        .expect("job");
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis(),
    )
    .expect("timestamp");
    let control = hylla_work::open_sqlite_at(&path, &declared)
        .await
        .expect("control store");
    control
        .ensure_work_receipt_schema()
        .await
        .expect("work schema");
    let fence = control
        .claim_work_embedding_job(
            &job.uuid,
            "11111111-1111-4111-8111-111111111111",
            hylla_storage::WorkEmbeddingJobLease {
                now_ms: now,
                lease_until_ms: now + 5000,
            },
        )
        .await
        .expect("stop made durable ownership immediately available");
    control
        .release_work_embedding_job(&fence, now)
        .await
        .expect("release control");
    let pending = card(
        &retained,
        "after-stop",
        "backlog",
        "release",
        "durable pending intent",
    )
    .await;
    assert!(
        retained
            .board_write_embedding(&pending)
            .await
            .expect("pending status")
            .expect("pending record")
            .failure
            .is_some()
    );
    let reopened = WorkGraph::open_at(&path, &declared)
        .await
        .expect("reopen")
        .with_board_write_embeddings(settings.clone(), declared.clone())
        .expect("new managed consumer");
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if reopened
                .board_write_embedding(&pending)
                .await
                .expect("recovered status")
                .is_some_and(|status| status.failure.is_none())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("reopened managed consumer resumes durable intent without an explicit drain");
    let indexed = reopened
        .with_vectors(&declared, NonZeroU32::new(DIM).expect("width"))
        .await
        .expect("index");
    let hits = indexed
        .storage()
        .vector()
        .expect("vectors")
        .top_k(&[1.0; DIM as usize], NonZeroU32::new(10).expect("k"), None)
        .await
        .expect("persisted vectors");
    for node in [&first, &pending] {
        assert!(
            hits.iter().any(|hit| hit.id == node.id),
            "missing durable vector for {}",
            node.id
        );
    }
    reopened
        .stop_board_write_embeddings()
        .await
        .expect("stop reopened consumer");
    retained
        .stop_board_write_embeddings()
        .await
        .expect("stop is shared and repeatable");
}

#[tokio::test]
async fn durable_board_worker_persists_its_vector_without_search_repair() {
    use hylla_test_support::fixture_server::{
        EmbedHold, spawn_bag_of_words_embeddings_server_holding,
    };
    let dir = tempfile::tempdir().expect("tempdir");
    let hold = EmbedHold::on("ship the build");
    let f =
        spawn_bag_of_words_embeddings_server_holding(DIM as usize, PROVIDER_REFUSES, hold.clone());
    let mut declared = cascade();
    declared.push(
        Layer::defaults(&format!(
            "[models.embed_board]\nmodel = \"fx/{FIXTURE_MODEL}\"\nembedding_dim = {DIM}\n\
         max_input_tokens = 8192\ntokenizer = \"cl100k_base\"\nmax_batch_tokens = 100000\n\
         [providers.fx]\nbase_url = \"{}/v1\"\nauth_mode = \"none\"\n\
         timeout_ms = 5000\nconnect_timeout_ms = 5000\n",
            f.base_url
        ))
        .expect("model declaration"),
    );
    let settings = hylla_settings::SettingsDb::open_in_memory()
        .await
        .expect("settings");
    settings
        .board_search_set(&hylla_settings::BoardSearchSettings {
            embeddings: true,
            embedding_model: Some("embed_board".to_owned()),
            similarity_threshold: Some(0.3),
            keyword_weight: 1.0,
            vector_weight: 1.0,
            search_deadline_ms: Some(5000),
        })
        .await
        .expect("enable embeddings");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("path");
    declared.push(
        Layer::defaults(
            "[board.write_embeddings]\nconcurrency = 2\ntimeout_ms = 5000\nbatch_items = 2\n",
        )
        .expect("write bounds"),
    );
    let work = WorkGraph::open_at(&path, &declared)
        .await
        .expect("work")
        .with_author_ids(settings.clone())
        .await
        .expect("author ids")
        .with_board_write_embeddings(settings.clone(), declared.clone())
        .expect("write runtime");
    let indexed = work
        .with_vectors(&declared, NonZeroU32::new(DIM).expect("width"))
        .await
        .expect("index");
    for (key, value) in [
        (
            "models.embed_board",
            serde_json::json!({"model": format!("fx/{FIXTURE_MODEL}"), "embedding_dim": DIM,
            "max_input_tokens": 8192, "tokenizer": "cl100k_base", "max_batch_tokens": 100000}),
        ),
        (
            "providers.fx",
            serde_json::json!({"base_url": format!("{}/v1", f.base_url), "auth_mode": "none",
            "timeout_ms": 5000, "connect_timeout_ms": 5000}),
        ),
    ] {
        settings
            .setting_set(key, &value)
            .await
            .expect("persist provider declaration");
    }
    let captured = settings
        .board_embedding_identity()
        .await
        .expect("settings publication identity");
    let resolved = hylla_config::resolve_board_embedding_identity(&declared, "embed_board")
        .expect("worker declaration identity");
    assert_eq!(
        captured, resolved,
        "accepted declarations must match before provider work"
    );
    let projection_handle = work.clone();
    assert!(projection_handle.board_write_embeddings_attached());
    let made = card(
        &projection_handle,
        "write-first",
        "backlog",
        "release",
        "ship the build",
    )
    .await;
    let entered = tokio::task::spawn_blocking({
        let hold = hold.clone();
        move || hold.wait_held(Duration::from_secs(5))
    })
    .await
    .expect("provider observation");
    assert!(
        entered,
        "the managed consumer must reach the external provider"
    );
    let declaration =
        hylla_storage::WorkEmbeddingDeclarationId::parse(resolved.declaration_digest())
            .expect("declaration digest");
    let scope = hylla_model::ArtifactRef::new("hylla.work", "main").expect("work scope");
    let job = indexed
        .storage()
        .admit_work_embedding_job(&scope, &declaration)
        .await
        .expect("durable job");
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis(),
    )
    .expect("timestamp");
    let competing = indexed
        .storage()
        .claim_work_embedding_job(
            &job.uuid,
            "22222222-2222-4222-8222-222222222222",
            hylla_storage::WorkEmbeddingJobLease {
                now_ms: now,
                lease_until_ms: now + 5000,
            },
        )
        .await;
    assert!(
        matches!(
            competing,
            Err(hylla_storage::StorageError::WorkEmbeddingJob(
                hylla_storage::WorkEmbeddingJobError::OwnerActive
            ))
        ),
        "a held managed consumer must retain exclusive ownership: {competing:?}"
    );
    hold.release();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if work
                .board_write_embedding(&made)
                .await
                .expect("worker status")
                .is_some_and(|status| status.failure.is_none())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("managed worker completes without a search or explicit drain");
    let persisted = indexed
        .storage()
        .vector()
        .expect("index")
        .top_k(&[1.0; DIM as usize], NonZeroU32::new(10).expect("k"), None)
        .await
        .expect("read vectors before any search");
    assert!(
        persisted.iter().any(|hit| hit.id == made.id),
        "managed consumer must persist its vector"
    );
    let ready = work
        .search_board(&search(keyword("release")), None)
        .await
        .expect("ready search");
    assert_eq!(ready.report.not_yet_embedded, Some(0));
    settings.setting_set("models.embed_board", &serde_json::json!({
        "model": format!("fx/{FIXTURE_MODEL}"), "embedding_dim": DIM, "max_input_tokens": 4096,
        "tokenizer": "cl100k_base", "max_batch_tokens": 100000,
    })).await.expect("declaration drift");
    let drifted = work
        .search_board(&search(keyword("release")), None)
        .await
        .expect("drifted keyword");
    assert_eq!(keys(&drifted), vec!["write-first"]);
    assert_eq!(
        drifted.report.not_yet_embedded,
        Some(1),
        "old-declaration coverage is not ready"
    );
    let query_vectors = vectors(&work, f.clone(), 8192).await;
    let stale = work
        .search_board(&search(vector("release")), Some(&query_vectors))
        .await
        .expect("stale vector search");
    assert!(
        stale.cards.is_empty(),
        "old-declaration vectors cannot rank"
    );
    settings.setting_set("models.embed_board", &serde_json::json!({
        "model": format!("fx/{FIXTURE_MODEL}"), "embedding_dim": DIM, "max_input_tokens": 8192,
        "tokenizer": "cl100k_base", "max_batch_tokens": 100000,
    })).await.expect("restore declaration");
    let hits = indexed
        .storage()
        .vector()
        .expect("index")
        .top_k(&[1.0; DIM as usize], NonZeroU32::new(10).expect("k"), None)
        .await
        .expect("read persisted vector rows without board search");
    assert!(
        hits.iter().any(|hit| hit.id == made.id),
        "successful board write must persist its own vector before any search: {hits:?}"
    );
    let status = work
        .board_write_embedding(&made)
        .await
        .expect("status")
        .expect("attempt recorded");
    assert!(status.failure.is_none(), "{status:?}");
    let comment = note(
        &work,
        WorkNodeKind::Comment,
        "write-comment",
        &made,
        "release comment",
    )
    .await;
    let outcome = note(
        &work,
        WorkNodeKind::Outcome,
        "write-outcome",
        &made,
        "release outcome",
    )
    .await;
    let question = ask(
        &work,
        "write-question",
        &made,
        "release question",
        "choose release",
    )
    .await;
    let answer = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Answer,
                key: "write-answer".to_owned(),
                author: orch(),
                body: "release answer".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::Answers, question.id.clone())],
        )
        .await
        .expect("answer");
    work.prepare_board_embeddings()
        .await
        .expect("durable thread work");
    let hits = indexed
        .storage()
        .vector()
        .expect("index")
        .top_k(&[1.0; DIM as usize], NonZeroU32::new(10).expect("k"), None)
        .await
        .expect("persisted rows");
    for node in [&made, &comment, &outcome, &question, &answer] {
        assert!(
            hits.iter().any(|hit| hit.id == node.id),
            "missing {}: {hits:?}",
            node.id
        );
        assert!(
            work.board_write_embedding(node)
                .await
                .expect("status")
                .expect("recorded")
                .failure
                .is_none()
        );
    }
    let revised = work
        .revise(&comment, orch(), "garden tomatoes vegetable beds")
        .await
        .expect("edit retains the item identity");
    assert_eq!(revised.id, comment.id);
    assert_ne!(revised.uuid, comment.uuid);
    work.prepare_board_embeddings()
        .await
        .expect("durable edit work");
    let query = hylla_test_support::fixture_server::bag_of_words_vector(
        "garden tomatoes vegetable beds",
        DIM as usize,
    );
    let hits = indexed
        .storage()
        .vector()
        .expect("index")
        .top_k(&query, NonZeroU32::new(10).expect("k"), None)
        .await
        .expect("persisted edited vector before search");
    let edited_hit = hits
        .iter()
        .find(|hit| hit.id == revised.id)
        .expect("edited vector");
    assert!(
        (edited_hit.score - 1.0).abs() < 0.0001,
        "edit must replace the prior text vector: {edited_hit:?}"
    );
    assert_eq!(hits.iter().filter(|hit| hit.id == revised.id).count(), 1);
    assert!(
        work.board_write_embedding(&revised)
            .await
            .expect("edited status")
            .expect("edited attempt recorded")
            .failure
            .is_none()
    );
    work.change_card(
        &made,
        hylla_work::CardChange {
            column: Some("running".to_owned()),
            ..Default::default()
        },
        Vec::new(),
        hylla_work::ChangeLine {
            author: orch(),
            body: "Moved to running.".to_owned(),
            to: Vec::new(),
            change: hylla_work::BoardChange::Moved {
                from: "backlog".to_owned(),
                to: "running".to_owned(),
                position: None,
                revealed: false,
                concealed: false,
            },
        },
        &columns(),
    )
    .await
    .expect("move with rider");
    work.prepare_board_embeddings()
        .await
        .expect("durable change-line work");
    let head = work.head().await.expect("moved board");
    let comments = head.ids_of(WorkNodeKind::Comment);
    assert!(comments.len() > 1, "move must create a change-line rider");
    let hits = indexed
        .storage()
        .vector()
        .expect("index")
        .top_k(&[1.0; DIM as usize], NonZeroU32::new(20).expect("k"), None)
        .await
        .expect("vectors including generated riders");
    for id in comments {
        assert!(
            hits.iter().any(|hit| hit.id == id),
            "generated comment missing vector: {id}"
        );
    }
    let failed = card(
        &work,
        "provider-fails",
        "backlog",
        "failed embedding",
        PROVIDER_REFUSES,
    )
    .await;
    assert_eq!(
        work.node(&failed.id).await.expect("committed item").body,
        PROVIDER_REFUSES
    );
    work.prepare_board_embeddings()
        .await
        .expect("durable refused outcome");
    let status = work
        .board_write_embedding(&failed)
        .await
        .expect("status")
        .expect("failure recorded");
    assert!(
        matches!(
            status.failure,
            Some(hylla_work::BoardWriteEmbedFailure::OverCap)
        ),
        "{status:?}"
    );
    let hits = indexed
        .storage()
        .vector()
        .expect("index")
        .top_k(&[1.0; DIM as usize], NonZeroU32::new(10).expect("k"), None)
        .await
        .expect("persisted rows after failure");
    assert!(
        !hits.iter().any(|hit| hit.id == failed.id),
        "a failed provider cannot leave a vector"
    );
    let before_terminal_turn = f.calls.load(Ordering::SeqCst);
    work.prepare_board_embeddings()
        .await
        .expect("terminal anchors need no provider work");
    assert_eq!(f.calls.load(Ordering::SeqCst), before_terminal_turn);
    let pending = work
        .search_board(&search(keyword("failed")), None)
        .await
        .expect("over-cap remains missing");
    assert_eq!(
        pending.report.not_yet_embedded,
        Some(1),
        "terminal refusal is not vector readiness"
    );
    settings
        .setting_delete(&format!("board.write_embedding.{}", revised.uuid))
        .await
        .expect("remove status to model interrupted status recording");
    let missing = work
        .board_write_embedding(&revised)
        .await
        .expect("missing status")
        .expect("an enabled committed item must not silently lose its outcome");
    assert!(
        matches!(
            missing.failure,
            Some(hylla_work::BoardWriteEmbedFailure::Pending)
        ),
        "{missing:?}"
    );
    let before = f.calls.load(Ordering::SeqCst);
    settings
        .board_search_set(&hylla_settings::BoardSearchSettings {
            embeddings: false,
            embedding_model: Some("embed_board".to_owned()),
            similarity_threshold: Some(0.3),
            keyword_weight: 1.0,
            vector_weight: 1.0,
            search_deadline_ms: Some(5000),
        })
        .await
        .expect("turn embeddings off");
    let off = card(&work, "off", "backlog", "not embedded", "saved while off").await;
    assert_eq!(
        f.calls.load(Ordering::SeqCst),
        before,
        "off must not call the model"
    );
    assert!(
        work.board_write_embedding(&off)
            .await
            .expect("off status")
            .is_none()
    );
}

#[tokio::test]
async fn a_failed_board_worker_keeps_keyword_access_and_retry_repairs_the_saved_item() {
    let dir = tempfile::tempdir().expect("tempdir");
    let down = spawn_bag_of_words_embeddings_server(DIM as usize, Some(1), PROVIDER_REFUSES);
    let mut declared = cascade();
    declared.push(
        Layer::defaults(&format!(
            "[models.embed_board]\nmodel = \"fx/{FIXTURE_MODEL}\"\nembedding_dim = {DIM}\n\
         max_input_tokens = 8192\ntokenizer = \"cl100k_base\"\nmax_batch_tokens = 100000\n\
         [providers.fx]\nbase_url = \"{}/v1\"\nauth_mode = \"none\"\n\
         timeout_ms = 5000\nconnect_timeout_ms = 5000\n\
         [board.write_embeddings]\nconcurrency = 2\ntimeout_ms = 5000\n",
            down.base_url
        ))
        .expect("model declaration"),
    );
    let settings = hylla_settings::SettingsDb::open_in_memory()
        .await
        .expect("settings");
    settings
        .board_search_set(&hylla_settings::BoardSearchSettings {
            embeddings: true,
            embedding_model: Some("embed_board".to_owned()),
            similarity_threshold: Some(0.3),
            keyword_weight: 1.0,
            vector_weight: 1.0,
            search_deadline_ms: Some(5000),
        })
        .await
        .expect("enable embeddings");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("path");
    let work = WorkGraph::open_at(&path, &declared)
        .await
        .expect("work")
        .with_author_ids(settings.clone())
        .await
        .expect("author ids")
        .with_board_write_embeddings(settings.clone(), declared)
        .expect("write runtime");
    for (key, value) in [
        (
            "models.embed_board",
            serde_json::json!({"model": format!("fx/{FIXTURE_MODEL}"), "embedding_dim": DIM,
            "max_input_tokens": 8192, "tokenizer": "cl100k_base", "max_batch_tokens": 100000}),
        ),
        (
            "providers.fx",
            serde_json::json!({"base_url": format!("{}/v1", down.base_url), "auth_mode": "none",
            "timeout_ms": 5000, "connect_timeout_ms": 5000}),
        ),
    ] {
        settings
            .setting_set(key, &value)
            .await
            .expect("persist declarations");
    }
    let made = card(
        &work,
        "saved-without-vector",
        "backlog",
        "release",
        "ship the build",
    )
    .await;
    assert_eq!(
        work.node(&made.id).await.expect("saved item").body,
        "ship the build"
    );
    assert!(
        work.prepare_board_embeddings().await.is_err(),
        "real provider failure must escalate"
    );
    let keyword_page = work
        .search_board(&search(keyword("release")), None)
        .await
        .expect("keyword survives");
    assert_eq!(keys(&keyword_page), vec!["saved-without-vector"]);
    assert_eq!(keyword_page.report.not_yet_embedded, Some(1));
    let failed = work
        .board_write_embedding(&made)
        .await
        .expect("status")
        .expect("recorded failure");
    assert!(
        matches!(
            failed.failure,
            Some(hylla_work::BoardWriteEmbedFailure::Failed { .. })
        ),
        "{failed:?}"
    );

    let before_revision = settings
        .setting_get("board.write_embedding_revision")
        .await
        .expect("revision read")
        .expect("write outcome must publish its revision")
        .value;
    let healthy = fixture();
    settings
        .setting_set(
            "providers.fx",
            &serde_json::json!({
                "base_url": format!("{}/v1", healthy.base_url), "auth_mode": "none",
                "timeout_ms": 5000, "connect_timeout_ms": 5000,
            }),
        )
        .await
        .expect("provider recovers with declaration drift");
    work.prepare_board_embeddings()
        .await
        .expect("retry under fresh declaration");
    let working = vectors(&work, healthy, 8192).await;
    let page = work
        .search_board(&search(vector("release")), Some(&working))
        .await
        .expect("read repaired vector");
    let after_revision = settings
        .setting_get("board.write_embedding_revision")
        .await
        .expect("revision read")
        .expect("repair revision")
        .value;
    assert_ne!(
        before_revision, after_revision,
        "repair must invalidate the saved warning"
    );
    assert_eq!(page.report.embedded_now, 0);
    assert_eq!(page.report.not_yet_embedded, Some(0));
    let indexed = work
        .with_vectors(&cascade(), NonZeroU32::new(DIM).expect("width"))
        .await
        .expect("index");
    let hits = indexed
        .storage()
        .vector()
        .expect("index")
        .top_k(&[1.0; DIM as usize], NonZeroU32::new(10).expect("k"), None)
        .await
        .expect("persisted repaired vector");
    assert!(hits.iter().any(|hit| hit.id == made.id), "{hits:?}");
    let repaired = work
        .board_write_embedding(&made)
        .await
        .expect("repaired status")
        .expect("recorded outcome");
    assert!(
        repaired.failure.is_none(),
        "search repaired the vector but left a stale failure: {repaired:?}"
    );
}

#[tokio::test]
async fn a_write_embedding_deadline_keeps_the_item_and_releases_its_permit() {
    use hylla_test_support::fixture_server::{
        EmbedHold, spawn_bag_of_words_embeddings_server_holding,
    };
    let dir = tempfile::tempdir().expect("tempdir");
    let hold = EmbedHold::on("heldwrite");
    let provider =
        spawn_bag_of_words_embeddings_server_holding(DIM as usize, PROVIDER_REFUSES, hold.clone());
    let mut declared = cascade();
    declared.push(
        Layer::defaults(&format!(
            "[models.embed_board]\nmodel = \"fx/{FIXTURE_MODEL}\"\nembedding_dim = {DIM}\n\
         max_input_tokens = 8192\ntokenizer = \"cl100k_base\"\nmax_batch_tokens = 100000\n\
         [providers.fx]\nbase_url = \"{}/v1\"\nauth_mode = \"none\"\n\
         timeout_ms = 5000\nconnect_timeout_ms = 5000\n\
         [board.write_embeddings]\nconcurrency = 1\ntimeout_ms = 500\n",
            provider.base_url
        ))
        .expect("model declaration"),
    );
    let settings = hylla_settings::SettingsDb::open_in_memory()
        .await
        .expect("settings");
    settings
        .board_search_set(&hylla_settings::BoardSearchSettings {
            embeddings: true,
            embedding_model: Some("embed_board".to_owned()),
            similarity_threshold: Some(0.3),
            keyword_weight: 1.0,
            vector_weight: 1.0,
            search_deadline_ms: Some(5000),
        })
        .await
        .expect("enable embeddings");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("path");
    let work = WorkGraph::open_at(&path, &declared)
        .await
        .expect("work")
        .with_author_ids(settings.clone())
        .await
        .expect("author ids")
        .with_board_write_embeddings(settings.clone(), declared.clone())
        .expect("write runtime");
    for (key, value) in [
        (
            "models.embed_board",
            serde_json::json!({"model": format!("fx/{FIXTURE_MODEL}"), "embedding_dim": DIM,
            "max_input_tokens": 8192, "tokenizer": "cl100k_base", "max_batch_tokens": 100000}),
        ),
        (
            "providers.fx",
            serde_json::json!({"base_url": format!("{}/v1", provider.base_url), "auth_mode": "none",
            "timeout_ms": 5000, "connect_timeout_ms": 5000}),
        ),
    ] {
        settings
            .setting_set(key, &value)
            .await
            .expect("persist declarations");
    }
    let timed = card(&work, "timed", "backlog", "deadline", "heldwrite").await;
    assert!(
        work.prepare_board_embeddings().await.is_err(),
        "held real provider must time out"
    );
    let reached_provider = hold.wait_held(Duration::from_millis(1));
    hold.release();
    assert!(
        reached_provider,
        "deadline must fire while the real HTTP request is held"
    );
    assert_eq!(
        work.node(&timed.id)
            .await
            .expect("saved after timeout")
            .body,
        "heldwrite"
    );
    let status = work
        .board_write_embedding(&timed)
        .await
        .expect("status")
        .expect("recorded");
    assert!(
        matches!(
            status.failure,
            Some(hylla_work::BoardWriteEmbedFailure::Timeout { timeout_ms: 500 })
        ),
        "{status:?}"
    );
    let next = card(
        &work,
        "after-timeout",
        "backlog",
        "release",
        "permit is free",
    )
    .await;
    work.prepare_board_embeddings()
        .await
        .expect("retry releases its sole permit");
    let status = work
        .board_write_embedding(&next)
        .await
        .expect("status")
        .expect("recorded");
    assert!(
        status.failure.is_none(),
        "a timed-out write must release its sole permit: {status:?}"
    );
    let indexed = work
        .with_vectors(&declared, NonZeroU32::new(DIM).expect("width"))
        .await
        .expect("index");
    let hits = indexed
        .storage()
        .vector()
        .expect("index")
        .top_k(&[1.0; DIM as usize], NonZeroU32::new(10).expect("k"), None)
        .await
        .expect("persisted rows");
    assert!(hits.iter().any(|hit| hit.id == next.id));
    assert!(
        hits.iter().any(|hit| hit.id == timed.id),
        "a fresh retry recovers the timed-out saved item"
    );
}

#[tokio::test]
async fn vector_and_mixed_search_without_embeddings_are_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "a", "backlog", "t", "b").await;
    for query in [
        vector("anything"),
        Some(BoardQuery::Mixed {
            text: "anything".to_owned(),
            weights: mixed_weights(1.0, 1.0),
        }),
    ] {
        assert!(matches!(
            work.search_board(&search(query), None).await,
            Err(WorkError::VectorSearchUnavailable)
        ));
    }
}

/// Missing item vectors must never put provider catch-up on a search read.
#[tokio::test]
async fn vector_search_never_embeds_missing_items_and_keyword_keeps_them_reachable() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a", "backlog", "release checklist", "ship the build").await;
    card(&work, "b", "backlog", "garden notes", "water the tomatoes").await;
    note(&work, WorkNodeKind::Comment, "a-c", &a, "tag the release").await;
    let f = fixture();
    let vectors = vectors(&work, f.clone(), 8192).await;

    let page = work
        .search_board(&search(vector("water tomatoes garden")), Some(&vectors))
        .await
        .expect("search");
    assert_eq!(page.report.embedded_now, 0);
    assert_eq!(
        page.report.not_yet_embedded,
        Some(3),
        "two cards and one comment"
    );
    assert_eq!(f.embedded.load(Ordering::SeqCst), 1, "only the query");
    assert!(page.cards.is_empty());
    let keyword_page = work
        .search_board(&search(keyword("tomatoes")), None)
        .await
        .expect("keyword");
    assert_eq!(keys(&keyword_page), vec!["b"]);
    assert_eq!(keyword_page.report.not_yet_embedded, Some(3));

    let again = work
        .search_board(&search(vector("tag release")), Some(&vectors))
        .await
        .expect("search");
    assert_eq!(again.report.embedded_now, 0, "nothing new to embed");
    assert!(again.cards.is_empty());
    assert_eq!(again.report.not_yet_embedded, Some(3));

    // Written through the plain handle, as any other process would.
    card(&work, "c", "done", "tomatoes again", "water").await;
    let later = work
        .search_board(&search(vector("tomatoes")), Some(&vectors))
        .await
        .expect("search");
    assert_eq!(later.report.embedded_now, 0);
    assert_eq!(later.report.not_yet_embedded, Some(4));
    assert!(later.cards.is_empty());

    let filtered = BoardSearch {
        columns: Some(BTreeSet::from(["done".to_owned()])),
        query: vector("tomatoes"),
        ..BoardSearch::default()
    };
    let page = work
        .search_board(&filtered, Some(&vectors))
        .await
        .expect("search");
    assert!(page.cards.is_empty());
    assert_eq!(
        page.report.not_yet_embedded,
        Some(1),
        "counts honour filters"
    );
    assert_eq!(page.report.not_in_columns, 2);
}

#[tokio::test]
async fn a_deleted_cards_vectors_close_with_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let gone = card(&work, "gone", "backlog", "vanishing card", "vanishing").await;
    card(&work, "kept", "backlog", "kept card", "kept").await;
    let f = fixture();
    let work = prepared(&work, &f, 8192).await;
    let vectors = vectors(&work, f.clone(), 8192).await;
    work.search_board(&search(vector("vanishing")), Some(&vectors))
        .await
        .expect("embed");
    let before = vectors
        .graph()
        .storage()
        .vector()
        .expect("index")
        .top_k(&[1.0; DIM as usize], NonZeroU32::new(10).expect("k"), None)
        .await
        .expect("vectors before delete");
    assert!(
        before.iter().any(|hit| hit.id == gone.id),
        "retirement control"
    );
    work.delete_card(&gone).await.expect("delete");
    let after = vectors
        .graph()
        .storage()
        .vector()
        .expect("index")
        .top_k(&[1.0; DIM as usize], NonZeroU32::new(10).expect("k"), None)
        .await
        .expect("vectors after delete");
    assert!(
        !after.iter().any(|hit| hit.id == gone.id),
        "deleted vector must close"
    );
    let page = work
        .search_board(&search(vector("vanishing")), Some(&vectors))
        .await
        .expect("search after delete");
    assert_eq!(keys(&page), vec!["kept"]);
    assert_eq!(page.report.newer_than_view, 0);
}

#[tokio::test]
async fn a_moved_card_is_still_found_by_vector() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let moving = card(&work, "m", "backlog", "moving card", "otters").await;
    let f = fixture();
    let work = prepared(&work, &f, 8192).await;
    let vectors = vectors(&work, f.clone(), 8192).await;
    work.search_board(&search(vector("otters")), Some(&vectors))
        .await
        .expect("embed");
    work.move_card(&moving, orch(), "done", &columns())
        .await
        .expect("move");
    let work = prepared(&work, &f, 8192).await;
    let page = work
        .search_board(&search(vector("otters")), Some(&vectors))
        .await
        .expect("search after move");
    assert_eq!(keys(&page), vec!["m"]);
    assert_eq!(page.cards[0].column.as_deref(), Some("done"));
    assert_eq!(
        page.report.embedded_now, 0,
        "search never repairs item vectors"
    );
}

/// Text the model's declared cap refuses is recorded as refused, named in
/// every report, and never sent again.
#[tokio::test]
async fn text_over_the_models_cap_is_named_and_not_retried() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "short", "backlog", "short", "brief").await;
    let long = card(&work, "long", "backlog", "long", &"word ".repeat(200)).await;
    let f = fixture();
    let work = prepared(&work, &f, 50).await;
    let vectors = vectors(&work, f.clone(), 50).await;
    let before = f.embedded.load(Ordering::SeqCst);
    let page = work
        .search_board(&search(vector("brief")), Some(&vectors))
        .await
        .expect("search");
    assert_eq!(page.report.embedded_now, 0);
    assert_eq!(f.embedded.load(Ordering::SeqCst), before + 1, "query only");
    assert_eq!(page.report.not_embedded, vec![long.id.clone()]);
    assert_eq!(keys(&page), vec!["short"]);
    assert_eq!(page.report.not_matched, 1);

    let sent = f.embedded.load(Ordering::SeqCst);
    let again = work
        .search_board(&search(vector("brief")), Some(&vectors))
        .await
        .expect("search");
    assert_eq!(again.report.not_embedded, vec![long.id.clone()]);
    assert_eq!(
        f.embedded.load(Ordering::SeqCst),
        sent + 1,
        "only the query"
    );

    let too_long = work
        .search_board(&search(vector(&"word ".repeat(200))), Some(&vectors))
        .await
        .expect_err("query over cap");
    assert!(
        matches!(too_long, WorkError::QueryTooLong { cap: 50, .. }),
        "{too_long:?}"
    );
}

/// The provider is the authority on length: text it refuses is recorded as
/// refused, named in the report, and never sent to it again.
#[tokio::test]
async fn text_the_provider_refuses_as_too_long_is_never_sent_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "fine", "backlog", "fine", "ordinary words").await;
    let refused = card(&work, "big", "backlog", "big", PROVIDER_REFUSES).await;
    let f = fixture();
    let work = prepared(&work, &f, 8192).await;
    let vectors = vectors(&work, f.clone(), 8192).await;
    for _ in 0..2 {
        let page = work
            .search_board(&search(vector("ordinary")), Some(&vectors))
            .await
            .expect("search");
        assert_eq!(page.report.not_embedded, vec![refused.id.clone()]);
        assert_eq!(keys(&page), vec!["fine"]);
    }
    assert_eq!(
        f.refused_sends.load(Ordering::SeqCst),
        2,
        "durable preparation isolates the refused piece; searches never resend it"
    );
}

#[tokio::test]
async fn a_failing_model_fails_the_search_loudly_and_writes_no_vector() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "a", "backlog", "t", "b").await;
    card(&work, "b", "backlog", "u", "c").await;
    let healthy = fixture();
    let work = prepared(&work, &healthy, 8192).await;
    // The query fails at the external boundary; item preparation is already durable.
    // The fixture answers 503 once down, which the shipped flow waits out as
    // pressure; this test is about the loud end, so its flow names no
    // pressure and the first 503 is the fault. Back-off has its own tests in
    // `hylla-llm`.
    let down = spawn_bag_of_words_embeddings_server(DIM as usize, Some(1), PROVIDER_REFUSES);
    let mut declared = cascade();
    declared.push(Layer::defaults("[embeddings.flow]\npressure = []\n").expect("flow override"));
    declared.push(
        Layer::defaults(&format!(
            "[models.embed_board]\nmodel = \"fx/{FIXTURE_MODEL}\"\nembedding_dim = {DIM}\n\
             max_input_tokens = 8192\ntokenizer = \"cl100k_base\"\nmax_batch_tokens = 100000\n\
             max_batch_items = 1\n\n\
             [providers.fx]\nbase_url = \"{}/v1\"\nauth_mode = \"none\"\n\
             timeout_ms = 5000\nconnect_timeout_ms = 5000\n",
            down.base_url
        ))
        .expect("board model declaration"),
    );
    let one_at_a_time = BoardEmbedder::resolve(&declared, "embed_board")
        .unwrap_or_else(|e| panic!("the declared route resolves: {}", e.explain()));
    let broken = BoardVectors::open(&work, &cascade(), one_at_a_time, KEEP_ALL)
        .await
        .expect("vectors");
    let err = work
        .search_board(&search(vector("t")), Some(&broken))
        .await
        .expect_err("model down");
    assert!(matches!(err, WorkError::Embedding { .. }), "{err:?}");
    assert_eq!(
        down.embedded.load(Ordering::SeqCst),
        0,
        "the failed query produces no embedding"
    );

    let working = vectors(&work, fixture(), 8192).await;
    let page = work
        .search_board(&search(vector("t")), Some(&working))
        .await
        .expect("search");
    assert_eq!(
        page.report.embedded_now, 0,
        "neither failed nor successful search writes item vectors"
    );
    assert_eq!(
        page.cards.len(),
        2,
        "query failure preserves prepared item vectors"
    );
}

/// Each card's mixed score is the corpus fusion stage's: its keyword score and
/// its vector score, each put on the declared range by the corpus
/// normalisers, averaged by the declared weights, a leg that did not rank it
/// counting 0. It keeps both legs' reasons.
#[tokio::test]
async fn mixed_search_fuses_both_rankings_by_the_corpus_fusion_stage() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(
        &work,
        "both",
        "backlog",
        "kestrel flight",
        "kestrel flight plan",
    )
    .await;
    card(
        &work,
        "kw",
        "backlog",
        "notes",
        "kestrel among many other unrelated words here",
    )
    .await;
    card(&work, "other", "backlog", "garden", "water the tomatoes").await;
    let f = fixture();
    let work = prepared(&work, &f, 8192).await;
    let vectors = vectors(&work, f.clone(), 8192).await;
    let text = "kestrel flight";
    let weights = mixed_weights(1.0, 0.5);
    let kw = work
        .search_board(&search(keyword(text)), None)
        .await
        .expect("keyword");
    let vc = work
        .search_board(&search(vector(text)), Some(&vectors))
        .await
        .expect("vector");
    let mixed = work
        .search_board(
            &search(Some(BoardQuery::Mixed {
                text: text.to_owned(),
                weights,
            })),
            Some(&vectors),
        )
        .await
        .expect("mixed");
    assert_eq!(
        keys(&kw),
        vec!["both", "kw"],
        "bm25 favours the denser match"
    );
    assert_eq!(
        mixed.cards.len(),
        3,
        "the vector list ranks every embedded card"
    );
    let raw = |page: &BoardSearchPage, key: &str| {
        page.cards
            .iter()
            .find(|c| c.key == key)
            .and_then(|c| c.score)
    };
    for hit in &mixed.cards {
        #[allow(clippy::cast_possible_truncation)]
        let keyword = raw(&kw, &hit.key).map_or(0.0, |s| {
            f64::from(hylla_search::normalize_relevance(
                s as f32,
                weights.relevance_half_saturation,
                weights.base_scale,
            ))
        });
        #[allow(clippy::cast_possible_truncation)]
        let vector = raw(&vc, &hit.key).map_or(0.0, |s| {
            f64::from(hylla_search::normalize_cosine(s as f32, weights.base_scale))
        });
        let expected = (keyword * weights.keyword.get() + vector * weights.vector.get())
            / (weights.keyword.get() + weights.vector.get());
        let got = hit.score.expect("scored");
        assert!(
            (got - expected).abs() < 1e-4,
            "{}: {got} vs {expected}",
            hit.key
        );
    }
    assert!(
        raw(&kw, "other").is_none(),
        "control: one card is ranked by meaning alone"
    );
    let scores: Vec<f64> = mixed
        .cards
        .iter()
        .map(|c| c.score.expect("scored"))
        .collect();
    assert!(scores.windows(2).all(|w| w[0] >= w[1]), "{scores:?}");
    assert_eq!(mixed.cards[0].key, "both");
    let vias: BTreeSet<_> = mixed.cards[0]
        .reasons
        .iter()
        .map(|r| format!("{:?}", r.via))
        .collect();
    assert_eq!(
        vias,
        BTreeSet::from(["Keyword".to_owned(), "Vector".to_owned()])
    );
}

#[tokio::test]
async fn vectors_need_a_file_and_a_matching_width() {
    let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
        .await
        .expect("open");
    let in_memory = WorkGraph::from_storage(Arc::new(storage))
        .await
        .expect("schema");
    assert!(matches!(
        in_memory
            .with_vectors(&cascade(), NonZeroU32::new(DIM).expect("non-zero"))
            .await,
        Err(WorkError::VectorsNeedAFile)
    ));

    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let wide = work
        .with_vectors(&cascade(), NonZeroU32::new(DIM * 2).expect("non-zero"))
        .await
        .expect("handle");
    assert!(matches!(
        BoardVectors::new(wide, embedder(fixture(), 8192), KEEP_ALL),
        Err(WorkError::VectorWidthMismatch { .. })
    ));
    assert!(matches!(
        BoardVectors::new(work, embedder(fixture(), 8192), KEEP_ALL),
        Err(WorkError::VectorIndexAbsent)
    ));

    // A threshold no cosine can be is refused, on a board that is otherwise
    // fine.
    let dir = tempfile::tempdir().expect("tempdir");
    let fresh = open(&dir).await;
    for bad in [1.5, -1.01, f64::NAN, f64::INFINITY] {
        assert!(
            matches!(
                BoardVectors::open(&fresh, &cascade(), embedder(fixture(), 8192), bad).await,
                Err(WorkError::BadSimilarityThreshold { .. })
            ),
            "{bad}"
        );
    }
    BoardVectors::open(&fresh, &cascade(), embedder(fixture(), 8192), 1.0)
        .await
        .expect("control: 1.0 is a cosine");
}

/// Meaning search returns only cards whose nearest piece reaches the
/// threshold declared for the model, best first, and counts the rest, so a
/// card is never cut silently. Mixed search holds its vector leg to it too.
#[tokio::test]
async fn meaning_search_returns_only_cards_at_or_above_the_models_threshold() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "garden", "backlog", "garden", "water the tomatoes").await;
    card(&work, "half", "backlog", "tomatoes", "release build").await;
    card(&work, "far", "backlog", "release", "ship the build").await;
    let f = fixture();
    let work = prepared(&work, &f, 8192).await;
    let query = "water tomatoes";

    // The similarities the fixture gives, best first, so each threshold
    // below sits between two of them.
    let all = work
        .search_board(
            &search(vector(query)),
            Some(&vectors(&work, f.clone(), 8192).await),
        )
        .await
        .expect("search");
    assert_eq!(all.report.below_threshold, 0);
    let ranked: Vec<(&str, f64)> = all
        .cards
        .iter()
        .map(|c| (c.key.as_str(), c.score.expect("scored")))
        .collect();
    assert_eq!(ranked.len(), 3, "{ranked:?}");
    let [(first, s1), (second, s2), (third, s3)] = ranked[..] else {
        unreachable!()
    };
    assert!(
        s1 > s2 && s2 > s3,
        "three distinct similarities: {ranked:?}"
    );

    let between = (s2 + s3) / 2.0;
    let page = work
        .search_board(
            &search(vector(query)),
            Some(&vectors_above(&work, f.clone(), 8192, between).await),
        )
        .await
        .expect("search");
    assert_eq!(keys(&page), vec![first, second], "best first");
    assert_eq!(page.report.below_threshold, 1);
    assert_eq!(page.report.not_matched, 1);
    assert!(
        page.cards
            .iter()
            .all(|c| c.score.is_some_and(|s| s >= between))
    );

    // Exactly at the threshold is kept.
    let at = work
        .search_board(
            &search(vector(query)),
            Some(&vectors_above(&work, f.clone(), 8192, s2).await),
        )
        .await
        .expect("search");
    assert_eq!(keys(&at), vec![first, second]);

    // Mixed holds its meaning leg to the threshold: only the first card is
    // near enough, and the others come back only by a word they hold.
    let high = (s1 + s2) / 2.0;
    let mixed = work
        .search_board(
            &search(Some(BoardQuery::Mixed {
                text: query.to_owned(),
                weights: mixed_weights(1.0, 1.0),
            })),
            Some(&vectors_above(&work, f, 8192, high).await),
        )
        .await
        .expect("mixed");
    assert_eq!(mixed.report.below_threshold, 2);
    let words = work
        .search_board(&search(keyword(query)), None)
        .await
        .expect("keyword");
    let by_word: BTreeSet<&str> = keys(&words).into_iter().collect();
    assert!(
        !by_word.contains(third),
        "control: {third} holds no query word"
    );
    let mut expected: BTreeSet<&str> = by_word.clone();
    expected.insert(first);
    assert_eq!(keys(&mixed).into_iter().collect::<BTreeSet<_>>(), expected);
    for hit in &mixed.cards {
        let by_meaning = hit.reasons.iter().any(|r| r.via == MatchVia::Vector);
        assert_eq!(
            by_meaning,
            hit.key == first,
            "{}: {:?}",
            hit.key,
            hit.reasons
        );
    }
}

/// A comment, a question and an answer are each their own embedded unit, so a
/// search by the meaning of any one of them finds the card it is on, and says
/// which piece matched.
#[tokio::test]
async fn every_comment_question_and_answer_is_its_own_unit_and_finds_its_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = card(&work, "a", "backlog", "plain card", "nothing here").await;
    let comment = note(
        &work,
        WorkNodeKind::Comment,
        "a-c",
        &a,
        "albatross migration",
    )
    .await;
    let b = card(&work, "b", "backlog", "second", "nothing either").await;
    let question = ask(&work, "b-q", &b, "lighthouse", "keeper lighthouse").await;
    let c = card(&work, "c", "backlog", "third", "still nothing").await;
    let other = ask(&work, "c-q", &c, "anything", "any route").await;
    let answer = work
        .answer(&other, orch(), "submarine periscope")
        .await
        .expect("answer");
    let f = fixture();
    let work = prepared(&work, &f, 8192).await;
    let vectors = vectors(&work, f.clone(), 8192).await;

    let persisted = vectors
        .graph()
        .storage()
        .vector()
        .expect("index")
        .top_k(&[1.0; DIM as usize], NonZeroU32::new(20).expect("k"), None)
        .await
        .expect("prepared units");
    assert_eq!(
        persisted.len(),
        7,
        "three cards, one comment, two questions, one answer"
    );
    let before = f.embedded.load(Ordering::SeqCst);
    let first = work
        .search_board(&search(vector("albatross migration")), Some(&vectors))
        .await
        .expect("search");
    assert_eq!(
        first.report.embedded_now, 0,
        "all seven units were prepared before search"
    );
    assert_eq!(
        f.embedded.load(Ordering::SeqCst),
        before + 1,
        "only the query"
    );
    for (text, key, field, node) in [
        ("albatross migration", "a", MatchField::Comment, &comment.id),
        ("keeper lighthouse", "b", MatchField::Question, &question.id),
        ("submarine periscope", "c", MatchField::Answer, &answer.id),
    ] {
        let page = work
            .search_board(&search(vector(text)), Some(&vectors))
            .await
            .expect("search");
        assert_eq!(keys(&page)[0], key, "{text}: {:?}", page.cards);
        let reason = &page.cards[0].reasons[0];
        assert_eq!((reason.field, &reason.node), (field, node), "{text}");
        assert_eq!(page.report.embedded_now, 0, "embedded once");
    }
}

/// The same `work.db` file holding rows of another branch of this board and
/// of another project. Neither a keyword, a vector nor a mixed search returns
/// any of their cards, comments, questions or answers, though the rows are in
/// the file, searchable, and the foreign vectors sit exactly on the query.
#[tokio::test]
async fn a_search_never_returns_another_branchs_or_projects_cards_or_comments() {
    use futures::TryStreamExt;
    use hylla_model::{
        ArtifactRef, ChangeSet, EdgeQuery, EmbeddingFacet, NodeIdBuilder, NodeQuery, Scope,
        SearchQuery, Snapshot, SnapshotWindow, VectorSearchMode,
    };
    use hylla_storage::{EmbeddingOutcome, EmbeddingWrite};

    // The other board, written by the real work graph in its own file.
    let donor_dir = tempfile::tempdir().expect("tempdir");
    let donor = open(&donor_dir).await;
    let secret = card(&donor, "secret", "backlog", "zeppelin", "moor it").await;
    note(
        &donor,
        WorkNodeKind::Comment,
        "secret-c",
        &secret,
        "quokka zeppelin",
    )
    .await;
    let q = ask(&donor, "secret-q", &secret, "zeppelin", "quokka zeppelin").await;
    donor
        .answer(&q, orch(), "quokka zeppelin")
        .await
        .expect("answer");
    let own = donor
        .search_board(&search(keyword("quokka")), None)
        .await
        .expect("donor search");
    assert_eq!(
        keys(&own),
        vec!["secret"],
        "control: the words are findable"
    );
    let rows: Vec<hylla_model::Node> = donor
        .storage()
        .nodes(NodeQuery::default())
        .try_collect()
        .await
        .expect("donor rows");
    let links: Vec<hylla_model::Edge> = donor
        .storage()
        .edges(EdgeQuery::default())
        .try_collect()
        .await
        .expect("donor edges");
    assert!(
        rows.len() >= 4 && !links.is_empty(),
        "control: a whole thread"
    );

    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "mine", "backlog", "airship", "moor the airship").await;
    let f = fixture();
    let work = prepared(&work, &f, 8192).await;
    let vectors = vectors(&work, f.clone(), 8192).await;
    let store = vectors.graph().storage().as_ref();
    let provider = fixture();
    let client = OpenAiCompat::new(
        format!("{}/v1", provider.base_url),
        FIXTURE_MODEL,
        None,
        Duration::from_secs(5),
        Duration::from_secs(5),
    )
    .expect("client");
    let pull = Embedder::embed(&client, &["quokka zeppelin"])
        .await
        .expect("query vector")
        .remove(0);
    let once = SnapshotWindow::open(Snapshot::committed(1).expect("snapshot"));
    let foreign_prefixes = ["hylla.work@feature/", "other.project@main/"];
    for (artifact, branch) in [("hylla.work", "feature"), ("other.project", "main")] {
        let foreign = ArtifactRef::new(artifact, branch).expect("artifact");
        let scope = Scope::Artifact(foreign.clone());
        let moved = |id: &hylla_model::NodeId| {
            let rest = id
                .as_str()
                .strip_prefix("hylla.work@main/")
                .expect("a work id");
            NodeIdBuilder::new(&foreign).segment(rest).build()
        };
        let nodes: Vec<hylla_model::Node> = rows
            .iter()
            .map(|row| {
                let mut row = row.clone();
                row.core.id = moved(&row.core.id);
                row.core.scope = scope.clone();
                row.version = once;
                row
            })
            .collect();
        let edges = links
            .iter()
            .map(|edge| {
                let mut edge = edge.clone();
                edge.from = moved(&edge.from);
                edge.to = moved(&edge.to);
                edge.scope = scope.clone();
                edge.version = once;
                edge
            })
            .collect();
        work.storage()
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: nodes.clone(),
                edges,
            })
            .await
            .expect("foreign rows");
        let writes = nodes
            .iter()
            .map(|node| EmbeddingWrite {
                node_id: node.core.id.clone(),
                facet: EmbeddingFacet::Content,
                expected_version_start: node.version.version_start,
                expected_content_fingerprint: node.core.content_fingerprint(),
                outcome: EmbeddingOutcome::Embedded(pull.clone()),
            })
            .collect();
        hylla_search::vector::apply_embedding_outcomes(store, &scope, writes)
            .await
            .expect("foreign vectors");
    }

    // Controls: the foreign rows are in this file, and an unscoped read of the
    // same index returns them.
    let unscoped = hylla_search::search(
        work.storage().as_ref(),
        SearchQuery {
            query: "quokka".to_owned(),
            ..SearchQuery::default()
        },
    )
    .await
    .expect("unscoped keyword");
    let near = hylla_search::vector_search(
        store,
        &pull,
        NonZeroU32::new(64).expect("non-zero"),
        None,
        VectorSearchMode::Exact,
    )
    .await
    .expect("unscoped vector");
    for prefix in foreign_prefixes {
        assert!(
            unscoped
                .items
                .iter()
                .any(|h| h.id.as_str().starts_with(prefix)),
            "control: {prefix} keyword rows are in the file"
        );
        assert!(
            near.iter().any(|h| h.id.as_str().starts_with(prefix)),
            "control: {prefix} vectors are in the file"
        );
    }

    let none = work
        .search_board(&search(keyword("quokka zeppelin")), None)
        .await
        .expect("keyword");
    assert!(none.cards.is_empty(), "{:?}", none.cards);
    assert_eq!(none.matched, 0);
    assert_eq!(none.report.on_board, 1, "only this board's card is counted");
    for query in [
        vector("quokka zeppelin"),
        Some(BoardQuery::Mixed {
            text: "quokka zeppelin".to_owned(),
            weights: mixed_weights(1.0, 1.0),
        }),
    ] {
        let page = work
            .search_board(&search(query), Some(&vectors))
            .await
            .expect("search");
        assert_eq!(keys(&page), vec!["mine"], "{:?}", page.cards);
        for reason in page.cards.iter().flat_map(|c| &c.reasons) {
            assert!(
                reason.node.as_str().starts_with("hylla.work@main/"),
                "{reason:?}"
            );
        }
        assert_eq!(
            page.report.newer_than_view, 0,
            "no foreign vector was even seen"
        );
    }
}

// ------------------------------------------------------- real-model tier

/// The canonical embedding evidence: OpenRouter `openai/text-embedding-3-small`
/// through the same declaration path the tutorial's setting uses. It spends
/// money, so it runs only when asked:
///
/// `OPENROUTER_API_KEY=… cargo nextest run -p hylla-work --run-ignored ignored-only real_model`
#[tokio::test]
#[ignore = "calls OpenRouter; set OPENROUTER_API_KEY and run ignored"]
async fn real_model_ranks_a_card_by_meaning_not_shared_words() {
    let mut declared = cascade();
    declared
        .push(Layer::defaults(hylla_config::EMBED_BATCH_DEFAULTS_TOML).expect("batch definition"));
    declared.push(
        Layer::defaults(
            "[models.embed_board]\nmodel = \"openrouter/openai/text-embedding-3-small\"\nembedding_dim = 1536\nmax_input_tokens = 8191\ntokenizer = \"cl100k_base\"\n\n[providers.openrouter]\nbase_url = \"https://openrouter.ai/api/v1\"\nauth_mode = \"api_key\"\nkey_env_var = \"OPENROUTER_API_KEY\"\ntimeout_ms = 30000\nconnect_timeout_ms = 5000\n",
        )
        .expect("model declaration"),
    );
    let model = BoardEmbedder::resolve(&declared, "embed_board")
        .unwrap_or_else(|e| panic!("this tier needs its declaration and key: {e}"));
    let dir = tempfile::tempdir().expect("tempdir");
    let settings = hylla_settings::SettingsDb::open_in_memory()
        .await
        .expect("settings");
    settings
        .setting_set(
            "models.embed_board",
            &serde_json::json!({
                "model": "openrouter/openai/text-embedding-3-small", "embedding_dim": 1536,
                "max_input_tokens": 8191, "tokenizer": "cl100k_base"
            }),
        )
        .await
        .expect("model identity");
    settings
        .setting_set(
            "providers.openrouter",
            &serde_json::json!({
                "base_url": "https://openrouter.ai/api/v1", "auth_mode": "api_key",
                "key_env_var": "OPENROUTER_API_KEY", "timeout_ms": 30000, "connect_timeout_ms": 5000
            }),
        )
        .await
        .expect("provider identity");
    settings
        .board_search_set(&hylla_settings::BoardSearchSettings {
            embeddings: true,
            embedding_model: Some("embed_board".into()),
            similarity_threshold: Some(KEEP_ALL),
            keyword_weight: 1.0,
            vector_weight: 1.0,
            search_deadline_ms: Some(30000),
        })
        .await
        .expect("enable board preparation");
    let work = open(&dir)
        .await
        .with_board_write_embeddings(settings, declared.clone())
        .expect("durable consumer");
    card(
        &work,
        "ship",
        "backlog",
        "Deploy the release",
        "Push version 2 to production servers",
    )
    .await;
    card(
        &work,
        "garden",
        "backlog",
        "Garden chores",
        "Water the tomatoes and weed the beds",
    )
    .await;
    work.prepare_board_embeddings()
        .await
        .expect("accepted durable preparation");
    let vectors = BoardVectors::open(&work, &declared, model, KEEP_ALL)
        .await
        .expect("vectors");
    let page = work
        .search_board(
            &search(vector("ship a new build to customers")),
            Some(&vectors),
        )
        .await
        .expect("search");
    assert_eq!(page.report.embedded_now, 0, "search embeds only the query");
    assert_eq!(keys(&page)[0], "ship", "{:?}", page.cards);
    // The other direction, so the order above is the query's and not the
    // board's.
    let other = work
        .search_board(&search(vector("tend the vegetable patch")), Some(&vectors))
        .await
        .expect("search");
    assert_eq!(other.report.embedded_now, 0);
    assert_eq!(keys(&other)[0], "garden", "{:?}", other.cards);

    // A comment is its own unit: its meaning finds the card it is on, though
    // nothing on the card itself is near the query.
    let ship = work
        .node(&work.id_for(WorkNodeKind::Card, "ship").expect("id"))
        .await
        .expect("ship");
    let comment = note(
        &work,
        WorkNodeKind::Comment,
        "ship-c",
        &ship,
        "The cat knocked a mug of coffee onto the keyboard",
    )
    .await;
    work.prepare_board_embeddings()
        .await
        .expect("accepted comment preparation");
    let spilled = work
        .search_board(
            &search(vector("someone spilled a drink on the computer")),
            Some(&vectors),
        )
        .await
        .expect("search");
    assert_eq!(
        spilled.report.embedded_now, 0,
        "comment was prepared before search"
    );
    work.stop_board_write_embeddings()
        .await
        .expect("join paid consumer");
    assert_eq!(keys(&spilled)[0], "ship", "{:?}", spilled.cards);
    let reason = &spilled.cards[0].reasons[0];
    assert_eq!(
        (reason.field, &reason.node),
        (MatchField::Comment, &comment.id)
    );
}
