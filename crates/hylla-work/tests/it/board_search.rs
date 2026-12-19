//! One board search: filters by column and state, keyword search over every
//! piece of card text, vector and mixed search through board embeddings.
//! Real SQLite `work.db` files and the store's real full-text index; vectors
//! come through the declared embedding route and its real HTTP client, from a
//! loopback provider that answers bag-of-words vectors, because the subject
//! here is the plumbing, not what a model means. A search embeds its query
//! alone, so the pieces' vectors are stored first, as the board's embed worker
//! stores them ([`store_vectors`]). The real-model tier is at the bottom.

use std::collections::BTreeSet;
use std::num::{NonZeroU32, NonZeroUsize};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use camino::Utf8PathBuf;
use futures::TryStreamExt;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_llm::{Embedder, OpenAiCompat};
use hylla_model::{
    ArtifactRef, EmbeddingFacet, Node, NodeId, NodeQuery, Scope, UnitWeight, VectorSearchMode,
};
use hylla_storage::{EmbeddingOutcome, EmbeddingWrite};
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_test_support::fixture_server::{
    BagOfWordsServer, bag_of_words_vector, spawn_bag_of_words_embeddings_server,
};
use hylla_work::{
    AttachPolicy, AttachmentFile, Author, BoardEmbedder, BoardQuery, BoardSearch, BoardSearchPage,
    BoardVectors, CardKind, CardState, DeclaredColumns, MatchField, MatchVia, MixedWeights,
    NewCard, NewQuestion, NewWorkNode, WorkEdgeKind, WorkError, WorkGraph, WorkLimits,
    WorkNodeKind,
};

#[path = "../support/board_search_timing.rs"]
mod board_search_timing;

#[path = "../support/board_search_paid.rs"]
mod board_search_paid;

const DIM: u32 = 16;

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

async fn open(dir: &tempfile::TempDir) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph")
}

/// A board file of `format` in `dir`, opened. A keyword test runs once per
/// format and names the one it is on, so a failure says which.
async fn open_as(dir: &tempfile::TempDir, format: BoardFormat) -> WorkGraph {
    eprintln!("on a {format} board file");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    prepare_board_file(path.as_std_path(), format).expect("board file");
    let work = open(dir).await;
    assert_eq!(work.format(), format);
    work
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
    for format in BOARD_FORMATS {
        keyword_reaches_every_piece_of_card_text_on(format).await;
    }
}

async fn keyword_reaches_every_piece_of_card_text_on(format: BoardFormat) {
    let dir = tempfile::tempdir().expect("tempdir");
    let files = tempfile::tempdir().expect("files");
    let work = open_as(&dir, format).await;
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

/// The Legacy full-text index also holds each row's author and ids. A word
/// found only there is not a match, and the report counts it rather than
/// hiding it. The Compact index holds no author, so there it is no hit.
#[tokio::test]
async fn a_word_found_only_in_stored_metadata_is_counted_never_returned() {
    for format in BOARD_FORMATS {
        a_word_found_only_in_stored_metadata_on(format).await;
    }
}

async fn a_word_found_only_in_stored_metadata_on(format: BoardFormat) {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_as(&dir, format).await;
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
    let metadata_hits = match format {
        BoardFormat::Legacy => 1,
        BoardFormat::Lean => unreachable!("no board suite runs over Lean"),
        BoardFormat::Compact => 0,
    };
    assert_eq!(page.report.metadata_only_hits, metadata_hits);
    assert_eq!(page.report.not_matched, 1);
}

/// The full-text index folds accents away, so the match check must too: a
/// word typed without its accent finds the card that has it, and back.
#[tokio::test]
async fn an_accent_does_not_hide_a_card_from_keyword_search() {
    for format in BOARD_FORMATS {
        an_accent_does_not_hide_a_card_on(format).await;
    }
}

async fn an_accent_does_not_hide_a_card_on(format: BoardFormat) {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_as(&dir, format).await;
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

/// A word that begins a later line of a comment finds its card, typed whole
/// and as a beginning.
async fn a_word_at_a_line_start_finds_its_card_on(format: BoardFormat) {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_as(&dir, format).await;
    let c = card(&work, "c", "backlog", "plain title", "plain body").await;
    note(&work, WorkNodeKind::Comment, "c-1", &c, "Done.\nPlan ready").await;
    for typed in ["plan ", "pla"] {
        let page = work
            .search_board(&search(keyword(typed)), None)
            .await
            .expect("search");
        assert_eq!(keys(&page), vec!["c"], "{typed:?}: {:?}", page.report);
    }
}

#[tokio::test]
async fn a_word_at_a_line_start_finds_its_card_on_a_compact_file() {
    a_word_at_a_line_start_finds_its_card_on(BoardFormat::Compact).await;
}

#[tokio::test]
#[ignore = "turn back on and fix once the feature is built; card search-line-start-word-not-found-2026-11-12"]
async fn a_word_at_a_line_start_finds_its_card_on_a_legacy_file() {
    a_word_at_a_line_start_finds_its_card_on(BoardFormat::Legacy).await;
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
    for format in BOARD_FORMATS {
        a_keyword_search_honours_every_filter_on(format).await;
    }
}

async fn a_keyword_search_honours_every_filter_on(format: BoardFormat) {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_as(&dir, format).await;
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
    for format in BOARD_FORMATS {
        a_limit_pages_through_every_match_on(format).await;
    }
}

async fn a_limit_pages_through_every_match_on(format: BoardFormat) {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_as(&dir, format).await;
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
    assert_eq!(first.matched, hylla_work::MatchCount::Exactly(3));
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
    for format in BOARD_FORMATS {
        keyword_search_reads_past_the_index_page_on(format).await;
    }
}

async fn keyword_search_reads_past_the_index_page_on(format: BoardFormat) {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_as(&dir, format).await;
    for i in 0..45 {
        card(&work, &format!("k{i:02}"), "backlog", "egret", "x").await;
    }
    let all = work
        .search_board(&search(keyword("egret")), None)
        .await
        .expect("search");
    assert_eq!(all.matched, hylla_work::MatchCount::Exactly(45));
    assert_eq!(all.cards.len(), 45, "no limit asked, none applied");
    assert!(!all.truncated && all.next_cursor.is_none());

    // The work counted is the work done: every index hit on every page, every
    // card's compact facts once, and the row of each hit on a kept card once.
    {
        use hylla_model::EdgeQuery;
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
        assert!(edges.is_empty(), "control: no card has a thread");
        assert_eq!(all.report.keyword_hits_read, 45, "{:?}", all.report);
        let cards = nodes.len() - 1;
        assert_eq!(
            all.report.board_rows_read,
            cards + all.report.keyword_hits_read,
            "{:?}",
            all.report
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
        assert_eq!(
            page.matched,
            hylla_work::MatchCount::Exactly(45),
            "every page names the whole count"
        );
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
    for format in BOARD_FORMATS {
        every_word_keeps_only_cards_holding_all_the_words_on(format).await;
    }
}

async fn every_word_keeps_only_cards_holding_all_the_words_on(format: BoardFormat) {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_as(&dir, format).await;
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

/// Searching as one types: a query of one word, while nothing follows it,
/// finds every word it begins, in any piece of a card's thread; a word with a
/// space after it, and every word of a query of several, matches whole.
#[tokio::test]
async fn a_one_word_query_typed_matches_as_a_prefix_and_longer_ones_whole() {
    for format in BOARD_FORMATS {
        a_one_word_query_typed_matches_as_a_prefix_on(format).await;
    }
}

async fn a_one_word_query_typed_matches_as_a_prefix_on(format: BoardFormat) {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_as(&dir, format).await;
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
    // In a query of several words, no word is a beginning.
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
    let every = |text: &str| BoardSearch {
        query: keyword(text),
        every_word: true,
        ..BoardSearch::default()
    };
    // Every word asked, whole, across the thread.
    let whole = work
        .search_board(&every("fix pelagic"), None)
        .await
        .expect("every");
    assert_eq!(keys(&whole), vec!["bird"]);
    // The last of several words typed in part is no beginning.
    let begun = work
        .search_board(&every("fix pela"), None)
        .await
        .expect("begun");
    assert!(begun.cards.is_empty(), "{:?}", keys(&begun));
}

/// The developer's rule: only a query of one word takes that word as the
/// start of a word; in a query of several words every word matches whole, so
/// a long query never reads the words its last word begins.
#[tokio::test]
async fn only_a_one_word_query_matches_the_start_of_a_word() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open_as(&dir, format).await;
        card(&work, "merging", "backlog", "merge the lane", "x").await;
        card(&work, "whole", "backlog", "a mer heading", "y").await;
        let found = |page: &BoardSearchPage| -> BTreeSet<String> {
            keys(page).into_iter().map(str::to_owned).collect()
        };
        let one = work
            .search_board(&search(keyword("mer")), None)
            .await
            .expect("one word");
        assert_eq!(
            found(&one),
            BTreeSet::from(["merging".to_owned(), "whole".to_owned()]),
            "{format:?}: \"mer\" begins \"merge\""
        );
        let three = work
            .search_board(&search(keyword("alpha beta mer")), None)
            .await
            .expect("three words");
        assert_eq!(
            found(&three),
            BTreeSet::from(["whole".to_owned()]),
            "{format:?}: the last of three words matches whole"
        );
    }
}

/// One letter can begin hundreds of the board's words; every one is asked
/// of the index, and every card holding one is found.
#[tokio::test]
async fn a_one_letter_beginning_finds_every_card_whatever_it_expands_to() {
    for format in BOARD_FORMATS {
        a_one_letter_beginning_finds_every_card_on(format).await;
    }
}

async fn a_one_letter_beginning_finds_every_card_on(format: BoardFormat) {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_as(&dir, format).await;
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
    assert_eq!(
        page.matched,
        hylla_work::MatchCount::Exactly(n),
        "{:?}",
        page.report
    );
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
    for format in BOARD_FORMATS {
        a_run_steps_key_is_searchable_on(format).await;
    }
}

async fn a_run_steps_key_is_searchable_on(format: BoardFormat) {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_as(&dir, format).await;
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

/// Each of `ids` with its open row and the text the board's embed worker
/// sends the model for it: the title, a blank line and the body, or the body.
async fn pieces(work: &WorkGraph, ids: &[&NodeId]) -> Vec<(Node, String)> {
    let head = work.head().await.expect("head");
    let rows: Vec<Node> = work
        .storage()
        .nodes(NodeQuery::default())
        .try_collect()
        .await
        .expect("rows");
    ids.iter()
        .map(|id| {
            let row = rows
                .iter()
                .find(|row| &row.core.id == *id)
                .unwrap_or_else(|| panic!("an open row for {id}"))
                .clone();
            let node = head.node(id).expect("a board node");
            let text = match node.title {
                Some(title) => format!("{title}\n\n{}", node.body),
                None => node.body,
            };
            (row, text)
        })
        .collect()
}

/// Stores each outcome for its row through the store's own embedding write,
/// as the board's embed worker stores what the model answered.
async fn publish(vectors: &BoardVectors, outcomes: Vec<(Node, EmbeddingOutcome)>) {
    let writes = outcomes
        .into_iter()
        .map(|(row, outcome)| EmbeddingWrite {
            node_id: row.core.id.clone(),
            facet: EmbeddingFacet::Content,
            expected_snapshot_start: row.version.snapshot_start,
            expected_content_fingerprint: row.core.content_fingerprint(),
            outcome,
        })
        .collect();
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact"));
    hylla_search::vector::apply_embedding_outcomes(
        vectors.graph().storage().as_ref(),
        &scope,
        writes,
    )
    .await
    .expect("stored outcomes");
}

/// Stores, for each of `ids`, the vector the loopback provider gives its text,
/// as the board's embed worker does, with no call to the provider: what a
/// fixture counts is a search's own calls alone.
async fn store_vectors(work: &WorkGraph, vectors: &BoardVectors, ids: &[&NodeId]) {
    let outcomes = pieces(work, ids)
        .await
        .into_iter()
        .map(|(row, text)| {
            let made = bag_of_words_vector(&text, DIM as usize);
            (row, EmbeddingOutcome::Embedded(made))
        })
        .collect();
    publish(vectors, outcomes).await;
}

/// How many vectors the store holds in the board's scope, read through the
/// same corpus vector scan a search ranks with.
async fn stored_vectors(vectors: &BoardVectors) -> usize {
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact"));
    let any = vec![1.0_f32; DIM as usize];
    let k = NonZeroU32::new(10_000).expect("k");
    hylla_search::vector_search(
        vectors.graph().storage().as_ref(),
        &any,
        k,
        Some(&scope),
        VectorSearchMode::Exact,
    )
    .await
    .expect("stored vectors")
    .len()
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

/// Moves `card` to `done` the way board control does, writing its
/// "Moved from …" line into the card's thread; returns that line's id.
async fn move_with_line(
    work: &WorkGraph,
    card: &hylla_work::WorkNode,
    body: &str,
) -> hylla_model::NodeId {
    use hylla_work::{BoardChange, CardChange, ChangeLine};
    let from = card.column.clone().expect("a board card");
    let moved = work
        .change_card(
            card,
            CardChange {
                column: Some("done".to_owned()),
                ..CardChange::default()
            },
            Vec::new(),
            ChangeLine {
                author: orch(),
                body: body.to_owned(),
                change: BoardChange::Moved {
                    from,
                    to: "done".to_owned(),
                    position: None,
                    revealed: false,
                    concealed: false,
                },
                to: Vec::new(),
            },
            &columns(),
        )
        .await
        .expect("move");
    let head = work.head().await.expect("head");
    let lines: Vec<_> = head
        .sources_into(&moved.id, WorkEdgeKind::On)
        .into_iter()
        .filter(|id| head.node(id).expect("entry").change.is_some())
        .collect();
    assert_eq!(lines.len(), 1, "control: the move wrote one change line");
    lines.into_iter().next().expect("line")
}

/// Changes `card`'s text to `body` through board control, as the person or an
/// agent edits it, writing its "Edited the text." line into the card's
/// thread; returns that line's id.
async fn edit_with_line(
    work: &WorkGraph,
    card: &hylla_work::WorkNode,
    body: &str,
) -> hylla_model::NodeId {
    let settings = hylla_settings::SettingsDb::open_in_memory()
        .await
        .expect("settings");
    for (at, column) in (1000..).step_by(10).zip(["backlog", "running", "done"]) {
        settings
            .vocab_column_declare(column, at)
            .await
            .expect("column");
    }
    let edited = hylla_work::Board::new(work, &settings)
        .edit(card, &orch(), None, Some(body.to_owned()), &limits())
        .await
        .expect("edit");
    let head = work.head().await.expect("head");
    let lines: Vec<_> = head
        .sources_into(&edited.id, WorkEdgeKind::On)
        .into_iter()
        .filter(|id| head.node(id).expect("entry").change.is_some())
        .collect();
    assert_eq!(lines.len(), 1, "control: the edit wrote one change line");
    let line = lines.into_iter().next().expect("line");
    assert_eq!(
        head.node(&line).expect("line").body,
        "Edited the text.",
        "control: the line holds the words searched for"
    );
    line
}

async fn an_edit_line_is_never_embedded_nor_found_on(format: BoardFormat) {
    use hylla_work::{BoardSearchRequest, search_board_as_declared, search_board_withholding};
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_as(&dir, format).await;
    let worked = card(&work, "w", "backlog", "worked card", "otters").await;
    let remark = note(&work, WorkNodeKind::Comment, "w-c", &worked, "a remark").await;
    let line = edit_with_line(&work, &worked, "otters swim").await;
    let f = fixture();
    // Comments on, so the change line is the only piece kept out.
    let vectors = vectors(&work, f.clone(), 8192)
        .await
        .embedding_comments(true);
    let mixed = || {
        search(Some(BoardQuery::Mixed {
            text: "otters".to_owned(),
            weights: mixed_weights(1.0, 1.0),
        }))
    };

    let waiting = work
        .search_board(&mixed(), Some(&vectors))
        .await
        .expect("mixed search");
    assert_eq!(
        waiting.report.not_embedded_yet, 2,
        "{format}: the edited card and its comment, never the edit's line"
    );
    store_vectors(&work, &vectors, &[&worked.id, &remark.id]).await;
    let page = work
        .search_board(&mixed(), Some(&vectors))
        .await
        .expect("mixed search");
    assert_eq!(page.report.not_embedded_yet, 0, "{format}");
    assert_eq!(
        f.embedded.load(Ordering::SeqCst),
        2,
        "{format}: the queries alone"
    );
    assert!(page.report.not_embedded.is_empty(), "{:?}", page.report);
    assert_eq!(keys(&page), vec!["w"], "{format}");
    // A search by the line's own words finds nothing waiting, and names the
    // line as no card's reason.
    let again = work
        .search_board(&search(vector("edited the text")), Some(&vectors))
        .await
        .expect("vector search");
    assert_eq!(
        again.report.not_embedded_yet, 0,
        "{format}: the line stays out"
    );
    assert_eq!(
        f.embedded.load(Ordering::SeqCst),
        3,
        "{format}: the query alone"
    );
    assert!(
        again
            .cards
            .iter()
            .flat_map(|card| &card.reasons)
            .all(|reason| reason.node != line),
        "{format}: {:?}",
        again.cards
    );

    let ask = |query: &str| BoardSearchRequest {
        query: Some(query.to_owned()),
        ..BoardSearchRequest::default()
    };
    // "edited" and "text" are the line's alone: the card says neither.
    for word in ["edited", "edite", "text"] {
        let found = work
            .search_board(&search(keyword(word)), None)
            .await
            .expect("keyword search");
        assert!(
            keys(&found).is_empty(),
            "{format} {word}: {:?}",
            found.cards
        );
        assert_eq!(
            found.matched,
            hylla_work::MatchCount::Exactly(0),
            "{format} {word}"
        );
        let person = search_board_as_declared(&work, None, None, ask(word))
            .await
            .expect("the person's search");
        let agent = search_board_withholding(&work, None, None, ask(word), BTreeSet::new())
            .await
            .expect("an agent's search");
        for (who, page) in [("person", &person), ("agent", &agent)] {
            assert!(
                page.cards.is_empty(),
                "{format} {who} {word}: {:?}",
                page.cards
            );
            assert_eq!(
                page.matched,
                hylla_work::MatchCount::Exactly(0),
                "{format} {who} {word}"
            );
        }
    }
    let remark = work
        .search_board(&search(keyword("remark")), None)
        .await
        .expect("keyword search");
    assert_eq!(
        keys(&remark),
        vec!["w"],
        "{format}: control, a real comment is found"
    );
    assert!(
        remark
            .cards
            .iter()
            .flat_map(|card| &card.reasons)
            .all(|reason| reason.node != line),
        "{format}: {:?}",
        remark.cards
    );
    for (who, page) in [
        (
            "person",
            search_board_as_declared(&work, None, None, ask("remark"))
                .await
                .expect("the person's search"),
        ),
        (
            "agent",
            search_board_withholding(&work, None, None, ask("remark"), BTreeSet::new())
                .await
                .expect("an agent's search"),
        ),
    ] {
        assert_eq!(
            page.cards.len(),
            1,
            "{format} {who}: control, {:?}",
            page.cards
        );
    }
}

/// Both declared entry points read a card's thread, which holds no
/// board-change line: neither the person's search nor an agent's finds a card
/// by the words of its move. The card's own words are the control.
#[tokio::test]
async fn neither_declared_search_finds_a_change_line() {
    use hylla_work::{BoardSearchRequest, search_board_as_declared, search_board_withholding};
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let moving = card(&work, "m", "backlog", "moving card", "otters").await;
    move_with_line(&work, &moving, "Moved from Ready to Running.").await;
    let ask = |query: &str| BoardSearchRequest {
        query: Some(query.to_owned()),
        ..BoardSearchRequest::default()
    };
    let control = search_board_as_declared(&work, None, None, ask("otters"))
        .await
        .expect("the person's search");
    assert_eq!(control.cards.len(), 1, "{:?}", control.cards);
    for query in ["Moved from Ready to Running", "moved", "runn"] {
        let person = search_board_as_declared(&work, None, None, ask(query))
            .await
            .expect("the person's search");
        let agent = search_board_withholding(&work, None, None, ask(query), BTreeSet::new())
            .await
            .expect("an agent's search");
        for (who, page) in [("person", &person), ("agent", &agent)] {
            assert!(page.cards.is_empty(), "{who} {query:?}: {:?}", page.cards);
            assert_eq!(
                page.matched,
                hylla_work::MatchCount::Exactly(0),
                "{who} {query:?}"
            );
        }
    }
}

#[tokio::test]
async fn vectors_need_a_file_and_a_matching_width() {
    let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory_as(
        hylla_storage_sqlite::StoreRole::Work,
    )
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

mod real_wait {
    use super::*;

    /// A search by meaning embeds its query alone and writes nothing: a piece with
    /// no vector yet is counted as waiting, never sent to the model, and found by
    /// meaning once the board's embed worker has stored its vector.
    #[tokio::test]
    async fn a_meaning_search_embeds_only_the_query_and_counts_what_waits() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let a = card(&work, "a", "backlog", "release checklist", "ship the build").await;
        let b = card(&work, "b", "backlog", "garden notes", "water the tomatoes").await;
        let comment = note(&work, WorkNodeKind::Comment, "a-c", &a, "tag the release").await;
        let f = fixture();
        let vectors = vectors(&work, f.clone(), 8192)
            .await
            .embedding_comments(true);

        let waiting = work
            .search_board(&search(vector("water tomatoes garden")), Some(&vectors))
            .await
            .expect("search");
        assert_eq!(f.embedded.load(Ordering::SeqCst), 1, "the query alone");
        assert!(waiting.cards.is_empty(), "{:?}", waiting.cards);
        assert_eq!(
            waiting.report.not_embedded_yet, 3,
            "two cards and one comment"
        );
        assert_eq!(waiting.report.embedded_now, 0);
        assert!(waiting.report.not_embedded.is_empty(), "none was refused");
        let again = work
            .search_board(&search(vector("water tomatoes garden")), Some(&vectors))
            .await
            .expect("search");
        assert_eq!(
            f.embedded.load(Ordering::SeqCst),
            2,
            "the query alone, again"
        );
        assert_eq!(again.report.not_embedded_yet, 3);
        assert_eq!(
            stored_vectors(&vectors).await,
            0,
            "the searches stored nothing"
        );

        store_vectors(&work, &vectors, &[&a.id, &b.id, &comment.id]).await;
        let page = work
            .search_board(&search(vector("water tomatoes garden")), Some(&vectors))
            .await
            .expect("search");
        assert_eq!(keys(&page)[0], "b", "{:?}", page.cards);
        let reason = &page.cards[0].reasons[0];
        assert_eq!(
            (reason.via, reason.field),
            (MatchVia::Vector, MatchField::Body)
        );
        assert_eq!(page.report.not_embedded_yet, 0);
        assert!(page.report.not_embedded.is_empty());

        let tagged = work
            .search_board(&search(vector("tag release")), Some(&vectors))
            .await
            .expect("search");
        assert_eq!(keys(&tagged)[0], "a");
        assert_eq!(tagged.cards[0].reasons[0].field, MatchField::Comment);

        // Written through the plain handle, as any other process would: it waits
        // until its vector is stored.
        let c = card(&work, "c", "done", "tomatoes again", "water").await;
        let later = work
            .search_board(&search(vector("tomatoes")), Some(&vectors))
            .await
            .expect("search");
        assert!(!keys(&later).contains(&"c"), "{:?}", later.cards);
        assert_eq!(later.report.not_embedded_yet, 1);
        store_vectors(&work, &vectors, &[&c.id]).await;
        let later = work
            .search_board(&search(vector("tomatoes")), Some(&vectors))
            .await
            .expect("search");
        assert!(keys(&later).contains(&"c"));
        assert_eq!(later.report.not_embedded_yet, 0);

        let filtered = BoardSearch {
            columns: Some(BTreeSet::from(["done".to_owned()])),
            query: vector("tomatoes"),
            ..BoardSearch::default()
        };
        let page = work
            .search_board(&filtered, Some(&vectors))
            .await
            .expect("search");
        assert_eq!(
            keys(&page),
            vec!["c"],
            "a vector search honours its filters"
        );
        assert_eq!(page.report.not_in_columns, 2);
    }

    /// The whole-board read of a search by meaning embeds its query alone and
    /// writes nothing either.
    #[tokio::test]
    async fn a_meaning_search_read_from_the_whole_board_stores_no_vector() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let a = card(&work, "a", "backlog", "release checklist", "ship the build").await;
        card(&work, "b", "backlog", "garden notes", "water the tomatoes").await;
        note(&work, WorkNodeKind::Comment, "a-c", &a, "tag the release").await;
        let f = fixture();
        let vectors = vectors(&work, f.clone(), 8192)
            .await
            .embedding_comments(true);
        let req = search(vector("water tomatoes garden"));

        for searches in 1..=2 {
            let page = work
                .search_board_whole_read_by_meaning(&req, Some(&vectors), None)
                .await
                .expect("search");
            assert_eq!(
                f.embedded.load(Ordering::SeqCst),
                searches,
                "the query alone"
            );
            assert!(page.cards.is_empty(), "{:?}", page.cards);
            assert_eq!(page.report.not_embedded_yet, 3, "two cards and one comment");
        }
        assert_eq!(
            stored_vectors(&vectors).await,
            0,
            "the searches stored nothing"
        );
    }

    /// What waits is counted under the search's own policy: only pieces on cards
    /// its filters keep, a withheld column's never, and a comment only while
    /// comments score by meaning.
    #[tokio::test]
    async fn not_embedded_yet_honours_filters_and_comments_off() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let kept = card(&work, "kept", "backlog", "kept card", "otters").await;
        note(&work, WorkNodeKind::Comment, "kept-c", &kept, "a remark").await;
        let other = card(&work, "other", "done", "other card", "otters").await;
        note(&work, WorkNodeKind::Comment, "other-c", &other, "a remark").await;
        let f = fixture();
        let off = vectors(&work, f.clone(), 8192).await;
        let on = vectors(&work, f, 8192).await.embedding_comments(true);
        let in_backlog = |query: Option<BoardQuery>| BoardSearch {
            columns: Some(BTreeSet::from(["backlog".to_owned()])),
            query,
            ..BoardSearch::default()
        };
        let mixed = || {
            Some(BoardQuery::Mixed {
                text: "otters".to_owned(),
                weights: mixed_weights(1.0, 1.0),
            })
        };
        for (label, req, vectors, waiting) in [
            (
                "comments off, one column",
                in_backlog(vector("otters")),
                &off,
                1,
            ),
            (
                "comments on, one column",
                in_backlog(vector("otters")),
                &on,
                2,
            ),
            ("comments off, mixed", in_backlog(mixed()), &off, 1),
            (
                "comments off, every column",
                search(vector("otters")),
                &off,
                2,
            ),
            (
                "comments on, every column",
                search(vector("otters")),
                &on,
                4,
            ),
            (
                "comments on, done withheld",
                BoardSearch {
                    withheld: BTreeSet::from(["done".to_owned()]),
                    ..search(vector("otters"))
                },
                &on,
                2,
            ),
        ] {
            for (read, page) in [
                ("narrow", work.search_board(&req, Some(vectors)).await),
                (
                    "whole",
                    work.search_board_whole_read_by_meaning(&req, Some(vectors), None)
                        .await,
                ),
            ] {
                let page = page.unwrap_or_else(|e| panic!("{label} {read}: {e}"));
                assert_eq!(
                    page.report.not_embedded_yet, waiting,
                    "{label} {read}: {:?}",
                    page.report
                );
                assert!(page.report.not_embedded.is_empty(), "{label} {read}");
            }
        }
    }

    /// A piece the model refused as over its input cap is named as not embedded
    /// and never counted as waiting: no later embed can reach it. A query over the
    /// cap is refused.
    #[tokio::test]
    async fn a_piece_the_model_refused_is_named_and_never_counted_as_waiting() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let short = card(&work, "short", "backlog", "short", "brief").await;
        let long = card(&work, "long", "backlog", "long", &"word ".repeat(200)).await;
        card(&work, "new", "backlog", "new", "brief again").await;
        let vectors = vectors(&work, fixture(), 50).await;
        store_vectors(&work, &vectors, &[&short.id]).await;
        let refused = pieces(&work, &[&long.id])
            .await
            .into_iter()
            .map(|(row, _)| (row, EmbeddingOutcome::RejectedOverCap))
            .collect();
        publish(&vectors, refused).await;

        let req = search(vector("brief"));
        for (read, page) in [
            ("narrow", work.search_board(&req, Some(&vectors)).await),
            (
                "whole",
                work.search_board_whole_read_by_meaning(&req, Some(&vectors), None)
                    .await,
            ),
        ] {
            let page = page.unwrap_or_else(|e| panic!("{read}: {e}"));
            assert_eq!(page.report.not_embedded, vec![long.id.clone()], "{read}");
            assert_eq!(page.report.not_embedded_yet, 1, "{read}: the new card");
            assert_eq!(keys(&page), vec!["short"], "{read}");
            assert_eq!(page.report.not_matched, 2, "{read}");
        }

        let too_long = work
            .search_board(&search(vector(&"word ".repeat(200))), Some(&vectors))
            .await
            .expect_err("query over cap");
        assert!(
            matches!(too_long, WorkError::QueryTooLong { cap: 50, .. }),
            "{too_long:?}"
        );
    }

    #[tokio::test]
    async fn a_deleted_cards_vectors_close_with_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let gone = card(&work, "gone", "backlog", "vanishing card", "vanishing").await;
        let kept = card(&work, "kept", "backlog", "kept card", "kept").await;
        let vectors = vectors(&work, fixture(), 8192).await;
        store_vectors(&work, &vectors, &[&gone.id, &kept.id]).await;
        let before = work
            .search_board(&search(vector("vanishing")), Some(&vectors))
            .await
            .expect("search before delete");
        assert!(
            keys(&before).contains(&"gone"),
            "control: {:?}",
            before.cards
        );
        work.delete_card(&gone).await.expect("delete");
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
        let vectors = vectors(&work, fixture(), 8192).await;
        store_vectors(&work, &vectors, &[&moving.id]).await;
        let before = work
            .search_board(&search(vector("otters")), Some(&vectors))
            .await
            .expect("search before move");
        assert_eq!(keys(&before), vec!["m"], "control");
        work.move_card(&moving, orch(), "done", &columns())
            .await
            .expect("move");
        // The store retires a vector with the node version it was made from, and
        // a move writes a new version: the card waits for its new vector, never
        // scored by a stale one.
        let waiting = work
            .search_board(&search(vector("otters")), Some(&vectors))
            .await
            .expect("search after move");
        assert!(waiting.cards.is_empty(), "{:?}", waiting.cards);
        assert_eq!(waiting.report.not_embedded_yet, 1);
        store_vectors(&work, &vectors, &[&moving.id]).await;
        let page = work
            .search_board(&search(vector("otters")), Some(&vectors))
            .await
            .expect("search after move");
        assert_eq!(keys(&page), vec!["m"]);
        assert_eq!(page.cards[0].column.as_deref(), Some("done"));
        assert_eq!(page.report.not_embedded_yet, 0);
    }

    /// A board-change line is the board's own record of a move or a pin, not
    /// anyone's words: meaning search never embeds it, and keyword search never
    /// finds a card by it.
    #[tokio::test]
    async fn a_change_line_is_never_embedded_nor_found_by_keyword() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let moving = card(&work, "m", "backlog", "moving card", "otters").await;
        let remark = note(&work, WorkNodeKind::Comment, "m-c", &moving, "a remark").await;
        let line = move_with_line(&work, &moving, "Moved from Backlog to Done.").await;
        let f = fixture();
        // Comments on, so the change line is the only piece kept out.
        let vectors = vectors(&work, f.clone(), 8192)
            .await
            .embedding_comments(true);
        let mixed = || {
            search(Some(BoardQuery::Mixed {
                text: "otters".to_owned(),
                weights: mixed_weights(1.0, 1.0),
            }))
        };

        let waiting = work
            .search_board(&mixed(), Some(&vectors))
            .await
            .expect("mixed search");
        assert_eq!(
            waiting.report.not_embedded_yet, 2,
            "the card and its comment, never the change line"
        );
        store_vectors(&work, &vectors, &[&moving.id, &remark.id]).await;
        let page = work
            .search_board(&mixed(), Some(&vectors))
            .await
            .expect("mixed search");
        assert_eq!(
            page.report.not_embedded_yet, 0,
            "the change line never waits"
        );
        assert_eq!(f.embedded.load(Ordering::SeqCst), 2, "the queries alone");
        assert!(page.report.not_embedded.is_empty(), "{:?}", page.report);
        assert_eq!(keys(&page), vec!["m"]);

        let found = work
            .search_board(&search(keyword("moved")), None)
            .await
            .expect("keyword search");
        assert!(keys(&found).is_empty(), "{:?}", found.cards);
        let remark = work
            .search_board(&search(keyword("remark")), None)
            .await
            .expect("keyword search");
        assert_eq!(keys(&remark), vec!["m"], "control: a real comment is found");
        assert!(
            remark
                .cards
                .iter()
                .flat_map(|card| &card.reasons)
                .all(|reason| reason.node != line),
            "{:?}",
            remark.cards
        );
    }

    /// An edit's line is the board's own record, as a move's is: with comments
    /// embedded, meaning search embeds the edited card and its comment and never
    /// the line, and neither the store's keyword search nor the person's or an
    /// agent's declared search finds a card by a word only the line holds. A real
    /// comment's word is the control. On both stored shapes; the Legacy index is
    /// the one that holds the line's row.
    #[tokio::test]
    async fn an_edit_line_is_never_embedded_nor_found_by_keyword() {
        for format in BOARD_FORMATS {
            an_edit_line_is_never_embedded_nor_found_on(format).await;
        }
    }

    /// Every search leaves board-change lines out: the narrow keyword read, the
    /// whole board read and a mixed search neither return a card for a word only
    /// its line holds, whole or begun, nor name the line as a reason beside a
    /// real match. A real comment's word, whole and begun, is the control.
    #[tokio::test]
    async fn no_search_ever_matches_a_change_line() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let moving = card(&work, "m", "backlog", "moving card", "otters").await;
        note(&work, WorkNodeKind::Comment, "m-c", &moving, "a remark").await;
        let line = move_with_line(&work, &moving, "Moved from Backlog to Done.").await;
        let vectors = vectors(&work, fixture(), 8192).await;
        let names_line = |page: &BoardSearchPage| {
            page.cards
                .iter()
                .flat_map(|card| &card.reasons)
                .any(|reason| reason.node == line)
        };
        async fn both_reads(work: &WorkGraph, text: &str) -> [BoardSearchPage; 2] {
            let narrow = work
                .search_board(&search(keyword(text)), None)
                .await
                .expect("narrow read");
            let whole = work
                .search_board_whole_read(&search(keyword(text)), None)
                .await
                .expect("whole read");
            [narrow, whole]
        }

        for text in ["remark", "rema"] {
            for page in both_reads(&work, text).await {
                assert_eq!(keys(&page), vec!["m"], "control {text}: {:?}", page.cards);
            }
        }
        // "backl" begins only the line's "Backlog": the card's own words hold no such word.
        for text in ["moved", "backl"] {
            for page in both_reads(&work, text).await {
                assert!(keys(&page).is_empty(), "{text}: {:?}", page.cards);
                assert_eq!(page.matched, hylla_work::MatchCount::Exactly(0), "{text}");
            }
        }

        let found = work
            .search_board(
                &search(Some(BoardQuery::Mixed {
                    text: "moved otters".to_owned(),
                    weights: mixed_weights(1.0, 1.0),
                })),
                Some(&vectors),
            )
            .await
            .expect("a mixed search");
        assert_eq!(keys(&found), vec!["m"], "the card by its own words");
        assert!(!names_line(&found), "{:?}", found.cards);
    }

    /// A board written before change lines stopped being embedded may hold their
    /// vectors; such a vector never makes its card a meaning match, while a real
    /// comment's vector still does.
    #[tokio::test]
    async fn a_stored_change_line_vector_never_scores() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let said = card(&work, "said", "backlog", "first card", "otters").await;
        let comment = note(&work, WorkNodeKind::Comment, "said-c", &said, "quokka").await;
        let moved = card(&work, "moved", "backlog", "second card", "zebras").await;
        let line = move_with_line(&work, &moved, "quokka").await;

        let provider = fixture();
        let client = OpenAiCompat::new(
            format!("{}/v1", provider.base_url),
            FIXTURE_MODEL,
            None,
            Duration::from_secs(5),
            Duration::from_secs(5),
        )
        .expect("client");
        let pull = Embedder::embed(&client, &["quokka"])
            .await
            .expect("query vector")
            .remove(0);
        // Comments on, so a real comment's vector scores beside the change line's.
        let vectors = vectors_above(&work, fixture(), 8192, 0.5)
            .await
            .embedding_comments(true);
        let row = work
            .storage()
            .nodes(NodeQuery::default())
            .try_collect::<Vec<hylla_model::Node>>()
            .await
            .expect("rows")
            .into_iter()
            .find(|row| row.core.id == line)
            .expect("the change line's row");
        let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact"));
        hylla_search::vector::apply_embedding_outcomes(
            vectors.graph().storage().as_ref(),
            &scope,
            vec![EmbeddingWrite {
                node_id: line.clone(),
                facet: EmbeddingFacet::Content,
                expected_snapshot_start: row.version.snapshot_start,
                expected_content_fingerprint: row.core.content_fingerprint(),
                outcome: EmbeddingOutcome::Embedded(pull),
            }],
        )
        .await
        .expect("an old board's change-line vector");
        store_vectors(&work, &vectors, &[&said.id, &comment.id, &moved.id]).await;

        let page = work
            .search_board(&search(vector("quokka")), Some(&vectors))
            .await
            .expect("vector search");
        assert_eq!(keys(&page), vec!["said"], "{:?}", page.cards);
        let reason = &page.cards[0].reasons[0];
        assert_eq!(
            (reason.via, reason.field),
            (MatchVia::Vector, MatchField::Comment)
        );
        assert_eq!(page.report.newer_than_view, 0);
    }

    /// Comments stay out of meaning search unless `board.search` turns
    /// `embed_comments` on: off, a mixed search ranks the card alone and counts no
    /// comment as waiting or not embedded, while keyword still finds the comment.
    /// On, the comment waits for its vector, and scores once it is stored.
    #[tokio::test]
    async fn a_comment_is_embedded_only_when_comments_are_on() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let said = card(&work, "said", "backlog", "moving card", "otters").await;
        let comment = note(
            &work,
            WorkNodeKind::Comment,
            "said-c",
            &said,
            "albatross migration",
        )
        .await;
        let mixed = || {
            search(Some(BoardQuery::Mixed {
                text: "albatross".to_owned(),
                weights: mixed_weights(1.0, 1.0),
            }))
        };
        let f = fixture();
        let off = vectors(&work, f.clone(), 8192).await;
        assert!(!off.embeds_comments(), "off unless set");
        store_vectors(&work, &off, &[&said.id]).await;

        let page = work
            .search_board(&mixed(), Some(&off))
            .await
            .expect("mixed search");
        assert_eq!(page.report.not_embedded_yet, 0, "no comment waits");
        assert_eq!(f.embedded.load(Ordering::SeqCst), 1, "the query alone");
        assert!(page.report.not_embedded.is_empty(), "{:?}", page.report);
        assert_eq!(keys(&page), vec!["said"]);
        let reasons: Vec<_> = page.cards[0]
            .reasons
            .iter()
            .map(|r| (r.via, r.field, r.node.clone()))
            .collect();
        assert!(
            reasons.contains(&(MatchVia::Keyword, MatchField::Comment, comment.id.clone())),
            "{reasons:?}"
        );
        assert!(
            reasons
                .iter()
                .all(|(via, field, _)| (*via, *field) != (MatchVia::Vector, MatchField::Comment)),
            "{reasons:?}"
        );

        let on = vectors(&work, f.clone(), 8192)
            .await
            .embedding_comments(true);
        let waiting = work
            .search_board(&mixed(), Some(&on))
            .await
            .expect("mixed search");
        assert_eq!(waiting.report.not_embedded_yet, 1, "the comment waits");
        store_vectors(&work, &on, &[&comment.id]).await;
        let page = work
            .search_board(&mixed(), Some(&on))
            .await
            .expect("mixed search");
        assert_eq!(page.report.not_embedded_yet, 0);
        assert_eq!(f.embedded.load(Ordering::SeqCst), 3, "the queries alone");
        let vector = page.cards[0]
            .reasons
            .iter()
            .find(|r| r.via == MatchVia::Vector)
            .expect("a meaning reason");
        assert_eq!(
            (vector.field, &vector.node),
            (MatchField::Comment, &comment.id)
        );
    }

    /// A comment vector stored while comments were on never scores once they are
    /// off, even one sitting exactly on the query; turned back on, it scores
    /// again with nothing embedded twice.
    #[tokio::test]
    async fn a_stored_comment_vector_never_scores_while_comments_are_off() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let said = card(&work, "said", "backlog", "first card", "otters").await;
        let comment = note(&work, WorkNodeKind::Comment, "said-c", &said, "quokka").await;

        let provider = fixture();
        let client = OpenAiCompat::new(
            format!("{}/v1", provider.base_url),
            FIXTURE_MODEL,
            None,
            Duration::from_secs(5),
            Duration::from_secs(5),
        )
        .expect("client");
        let pull = Embedder::embed(&client, &["quokka"])
            .await
            .expect("query vector")
            .remove(0);
        let off = vectors_above(&work, fixture(), 8192, 0.5).await;
        let row = work
            .storage()
            .nodes(NodeQuery::default())
            .try_collect::<Vec<hylla_model::Node>>()
            .await
            .expect("rows")
            .into_iter()
            .find(|row| row.core.id == comment.id)
            .expect("the comment's row");
        let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact"));
        hylla_search::vector::apply_embedding_outcomes(
            off.graph().storage().as_ref(),
            &scope,
            vec![EmbeddingWrite {
                node_id: comment.id.clone(),
                facet: EmbeddingFacet::Content,
                expected_snapshot_start: row.version.snapshot_start,
                expected_content_fingerprint: row.core.content_fingerprint(),
                outcome: EmbeddingOutcome::Embedded(pull),
            }],
        )
        .await
        .expect("a comment vector stored while comments were on");
        store_vectors(&work, &off, &[&said.id]).await;

        let page = work
            .search_board(&search(vector("quokka")), Some(&off))
            .await
            .expect("vector search");
        assert!(page.cards.is_empty(), "{:?}", page.cards);
        assert_eq!(page.report.below_threshold, 1, "the card's own text is far");
        assert!(page.report.not_embedded.is_empty(), "{:?}", page.report);

        let on = vectors_above(&work, fixture(), 8192, 0.5)
            .await
            .embedding_comments(true);
        let page = work
            .search_board(&search(vector("quokka")), Some(&on))
            .await
            .expect("vector search");
        assert_eq!(keys(&page), vec!["said"], "{:?}", page.cards);
        let reason = &page.cards[0].reasons[0];
        assert_eq!(
            (reason.field, &reason.node),
            (MatchField::Comment, &comment.id)
        );
        assert_eq!(page.report.not_embedded_yet, 0, "the stored vector is used");
    }

    /// A model that fails the query fails the search loudly, by both reads.
    #[tokio::test]
    async fn a_failing_model_fails_the_search_loudly() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        card(&work, "a", "backlog", "t", "b").await;
        card(&work, "b", "backlog", "u", "c").await;
        let down = spawn_bag_of_words_embeddings_server(DIM as usize, Some(1), PROVIDER_REFUSES);
        let broken = vectors(&work, down.clone(), 8192).await;
        let req = search(vector("t"));
        for (read, answer) in [
            ("narrow", work.search_board(&req, Some(&broken)).await),
            (
                "whole",
                work.search_board_whole_read_by_meaning(&req, Some(&broken), None)
                    .await,
            ),
        ] {
            let err = answer.expect_err("model down");
            assert!(
                matches!(err, WorkError::Embedding { .. }),
                "{read}: {err:?}"
            );
        }
    }

    /// Each card's mixed score is the corpus fusion stage's: its keyword score and
    /// its vector score, each put on the declared range by the corpus
    /// normalisers, averaged by the declared weights, a leg that did not rank it
    /// counting 0. It keeps both legs' reasons.
    #[tokio::test]
    async fn mixed_search_fuses_both_rankings_by_the_corpus_fusion_stage() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let both = card(
            &work,
            "both",
            "backlog",
            "kestrel flight",
            "kestrel flight plan",
        )
        .await;
        let kw = card(
            &work,
            "kw",
            "backlog",
            "notes",
            "kestrel among many other unrelated words here",
        )
        .await;
        let other = card(&work, "other", "backlog", "garden", "water the tomatoes").await;
        let vectors = vectors(&work, fixture(), 8192).await;
        store_vectors(&work, &vectors, &[&both.id, &kw.id, &other.id]).await;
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

    /// Meaning search returns only cards whose nearest piece reaches the
    /// threshold declared for the model, best first, and counts the rest, so a
    /// card is never cut silently. Mixed search holds its vector leg to it too.
    #[tokio::test]
    async fn meaning_search_returns_only_cards_at_or_above_the_models_threshold() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let garden = card(&work, "garden", "backlog", "garden", "water the tomatoes").await;
        let half = card(&work, "half", "backlog", "tomatoes", "release build").await;
        let far = card(&work, "far", "backlog", "release", "ship the build").await;
        let f = fixture();
        let query = "water tomatoes";
        let every = vectors(&work, f.clone(), 8192).await;
        store_vectors(&work, &every, &[&garden.id, &half.id, &far.id]).await;

        // The similarities the fixture gives, best first, so each threshold
        // below sits between two of them.
        let all = work
            .search_board(&search(vector(query)), Some(&every))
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

    /// With comments on, a comment, a question and an answer are each their own
    /// embedded unit, so a search by the meaning of any one of them finds the card
    /// it is on, and says which piece matched.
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
        let vectors = vectors(&work, fixture(), 8192)
            .await
            .embedding_comments(true);

        let first = work
            .search_board(&search(vector("albatross migration")), Some(&vectors))
            .await
            .expect("search");
        assert_eq!(
            first.report.not_embedded_yet, 7,
            "three cards, one comment, two questions, one answer"
        );
        let units = [
            &a.id,
            &b.id,
            &c.id,
            &comment.id,
            &question.id,
            &other.id,
            &answer.id,
        ];
        store_vectors(&work, &vectors, &units).await;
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
            assert_eq!(page.report.not_embedded_yet, 0, "every unit stored");
        }
    }

    /// The same `work.db` file holding rows of another branch of this board and
    /// of another project. Neither a keyword, a vector nor a mixed search returns
    /// any of their cards, comments, questions or answers, though the rows are in
    /// the file, searchable, and the foreign vectors sit exactly on the query.
    #[tokio::test]
    async fn a_search_never_returns_another_branchs_or_projects_cards_or_comments() {
        use hylla_model::{
            ChangeSet, EdgeQuery, NodeIdBuilder, SearchQuery, Snapshot, SnapshotWindow,
        };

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
        let mine = card(&work, "mine", "backlog", "airship", "moor the airship").await;
        let vectors = vectors(&work, fixture(), 8192).await;
        store_vectors(&work, &vectors, &[&mine.id]).await;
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
                    expected_snapshot_start: node.version.snapshot_start,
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
        assert_eq!(none.matched, hylla_work::MatchCount::Exactly(0));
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
    /// Stores each of `ids`' vector by `model`, as the board's embed worker
    /// stores what that model answered.
    async fn store_by(
        work: &WorkGraph,
        vectors: &BoardVectors,
        model: &hylla_llm::BoundedEmbedder,
        ids: &[&NodeId],
    ) {
        let found = pieces(work, ids).await;
        let texts: Vec<&str> = found.iter().map(|(_, text)| text.as_str()).collect();
        let made = model.as_arc().embed(&texts).await.expect("piece vectors");
        let outcomes = found
            .into_iter()
            .zip(made)
            .map(|((row, _), v)| (row, EmbeddingOutcome::Embedded(v)))
            .collect();
        publish(vectors, outcomes).await;
    }

    let model = BoardEmbedder::resolve(&declared, "embed_board")
        .unwrap_or_else(|e| panic!("this tier needs its declaration and key: {e}"));
    let pieces_model = hylla_ingest::resolve_declared_embedder(&declared, "embed_board")
        .unwrap_or_else(|e| panic!("this tier needs its declaration and key: {e}"))
        .embedder;
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let ship = card(
        &work,
        "ship",
        "backlog",
        "Deploy the release",
        "Push version 2 to production servers",
    )
    .await;
    let garden = card(
        &work,
        "garden",
        "backlog",
        "Garden chores",
        "Water the tomatoes and weed the beds",
    )
    .await;
    let vectors = BoardVectors::open(&work, &declared, model, KEEP_ALL)
        .await
        .expect("vectors")
        .embedding_comments(true);
    store_by(&work, &vectors, &pieces_model, &[&ship.id, &garden.id]).await;
    let page = work
        .search_board(
            &search(vector("ship a new build to customers")),
            Some(&vectors),
        )
        .await
        .expect("search");
    assert_eq!(page.report.not_embedded_yet, 0);
    assert_eq!(keys(&page)[0], "ship", "{:?}", page.cards);
    // The other direction, so the order above is the query's and not the
    // board's.
    let other = work
        .search_board(&search(vector("tend the vegetable patch")), Some(&vectors))
        .await
        .expect("search");
    assert_eq!(keys(&other)[0], "garden", "{:?}", other.cards);

    // A comment is its own unit: its meaning finds the card it is on, though
    // nothing on the card itself is near the query.
    let comment = note(
        &work,
        WorkNodeKind::Comment,
        "ship-c",
        &ship,
        "The cat knocked a mug of coffee onto the keyboard",
    )
    .await;
    store_by(&work, &vectors, &pieces_model, &[&comment.id]).await;
    let spilled = work
        .search_board(
            &search(vector("someone spilled a drink on the computer")),
            Some(&vectors),
        )
        .await
        .expect("search");
    assert_eq!(spilled.report.not_embedded_yet, 0);
    assert_eq!(keys(&spilled)[0], "ship", "{:?}", spilled.cards);
    let reason = &spilled.cards[0].reasons[0];
    assert_eq!(
        (reason.field, &reason.node),
        (MatchField::Comment, &comment.id)
    );
}
