//! One board search: filters by column and state, keyword search over every
//! piece of card text, vector and mixed search through board embeddings.
//! Real SQLite `work.db` files and the store's real full-text index; vectors
//! come from an in-process fixture embedder, because the subject here is the
//! plumbing, not what a model means. The real-model tier is at the bottom.

use std::collections::BTreeSet;
use std::num::{NonZeroU32, NonZeroUsize};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_llm::{BatchLimits, BoundedEmbedder, Embedder, GuardConfig, LlmError, TokenCounter};
use hylla_work::{
    AttachPolicy, AttachmentFile, Author, BoardEmbedder, BoardQuery, BoardSearch, BoardSearchPage,
    BoardVectors, CardKind, CardState, DeclaredColumns, MatchField, MatchVia, NewCard, NewQuestion,
    NewWorkNode, WorkEdgeKind, WorkError, WorkGraph, WorkLimits, WorkNodeKind,
};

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

/// Bag-of-words vectors: a word adds one to a slot chosen by its hash, so two
/// texts sharing words point the same way. Counts every text it embeds, and
/// fails every call from `fail_from_call` (1-based) on. A request carrying
/// [`PROVIDER_REFUSES`] is refused as too long, as OpenAI words it, the way a
/// provider refuses what a local token count let through.
struct Fixture {
    embedded: AtomicUsize,
    calls: AtomicUsize,
    fail_from_call: Option<usize>,
    refused_sends: AtomicUsize,
}

const PROVIDER_REFUSES: &str = "providerrefusesthis";

#[async_trait]
impl Embedder for Fixture {
    async fn embed(&self, inputs: &[&str]) -> Result<Vec<Vec<f32>>, LlmError> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        if self.fail_from_call.is_some_and(|from| call >= from) {
            return Err(LlmError::Transport("fixture provider is down".to_owned()));
        }
        if inputs.iter().any(|t| t.contains(PROVIDER_REFUSES)) {
            self.refused_sends.fetch_add(1, Ordering::SeqCst);
            return Err(LlmError::Status {
                status: 400,
                body: r#"{"error":{"message":"This model's maximum context length is 8192 tokens, however you requested 10247 tokens (10247 in your prompt). Please reduce the length of your input.","type":"invalid_request_error","param":null,"code":"context_length_exceeded"}}"#.to_owned(),
            });
        }
        self.embedded.fetch_add(inputs.len(), Ordering::SeqCst);
        Ok(inputs
            .iter()
            .map(|text| {
                let mut v = vec![0.0_f32; DIM as usize];
                for word in text
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|w| !w.is_empty())
                {
                    let slot = word
                        .to_lowercase()
                        .bytes()
                        .fold(7_u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
                    v[(slot % DIM) as usize] += 1.0;
                }
                v
            })
            .collect())
    }

    fn model_id(&self) -> &str {
        "fixture-bag-of-words"
    }
}

fn embedder(fixture: Arc<Fixture>, cap: usize) -> BoardEmbedder {
    embedder_batching(fixture, cap, None)
}

fn embedder_batching(
    fixture: Arc<Fixture>,
    cap: usize,
    max_batch_items: Option<NonZeroUsize>,
) -> BoardEmbedder {
    BoardEmbedder::new(
        BoundedEmbedder::from_double_for_tests(fixture, Duration::from_secs(5)),
        GuardConfig {
            max_input_tokens: cap,
            margin: 0,
            batch: BatchLimits {
                max_batch_tokens: NonZeroUsize::new(100_000).expect("non-zero"),
                max_batch_items,
                max_batch_bytes: None,
            },
        },
        TokenCounter::resolve(hylla_llm::CL100K_BASE).expect("tokenizer"),
        NonZeroU32::new(DIM).expect("non-zero"),
    )
}

fn fixture() -> Arc<Fixture> {
    Arc::new(Fixture {
        embedded: AtomicUsize::new(0),
        calls: AtomicUsize::new(0),
        fail_from_call: None,
        refused_sends: AtomicUsize::new(0),
    })
}

async fn vectors(work: &WorkGraph, fixture: Arc<Fixture>, cap: usize) -> BoardVectors {
    BoardVectors::open(work, &cascade(), embedder(fixture, cap))
        .await
        .expect("vectors")
}

fn vector(text: &str) -> Option<BoardQuery> {
    Some(BoardQuery::Vector(text.to_owned()))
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
            rrf_k: NonZeroU32::new(60).expect("non-zero"),
        }),
    ] {
        assert!(matches!(
            work.search_board(&search(query), None).await,
            Err(WorkError::VectorSearchUnavailable)
        ));
    }
}

/// Text written by any path, before or after embeddings were turned on, is
/// embedded by the next vector search, once.
#[tokio::test]
async fn vector_search_embeds_what_is_missing_once_and_ranks_by_nearest_piece() {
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
    assert_eq!(page.report.embedded_now, 3, "two cards and one comment");
    assert_eq!(
        f.embedded.load(Ordering::SeqCst),
        4,
        "three pieces and the query"
    );
    assert_eq!(keys(&page)[0], "b", "{:?}", page.cards);
    let reason = &page.cards[0].reasons[0];
    assert_eq!(
        (reason.via, reason.field),
        (MatchVia::Vector, MatchField::Body)
    );
    assert!(page.report.not_embedded.is_empty());

    let again = work
        .search_board(&search(vector("tag release")), Some(&vectors))
        .await
        .expect("search");
    assert_eq!(again.report.embedded_now, 0, "nothing new to embed");
    assert_eq!(keys(&again)[0], "a");
    assert_eq!(again.cards[0].reasons[0].field, MatchField::Comment);

    // Written through the plain handle, as any other process would.
    card(&work, "c", "done", "tomatoes again", "water").await;
    let later = work
        .search_board(&search(vector("tomatoes")), Some(&vectors))
        .await
        .expect("search");
    assert_eq!(later.report.embedded_now, 1);
    assert!(keys(&later).contains(&"c"));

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

#[tokio::test]
async fn a_deleted_cards_vectors_close_with_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let gone = card(&work, "gone", "backlog", "vanishing card", "vanishing").await;
    card(&work, "kept", "backlog", "kept card", "kept").await;
    let vectors = vectors(&work, fixture(), 8192).await;
    work.search_board(&search(vector("vanishing")), Some(&vectors))
        .await
        .expect("embed");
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
    work.search_board(&search(vector("otters")), Some(&vectors))
        .await
        .expect("embed");
    work.move_card(&moving, orch(), "done", &columns())
        .await
        .expect("move");
    let page = work
        .search_board(&search(vector("otters")), Some(&vectors))
        .await
        .expect("search after move");
    assert_eq!(keys(&page), vec!["m"]);
    assert_eq!(page.cards[0].column.as_deref(), Some("done"));
    // The store retires a vector with the node version it was made from, and
    // a move writes a new version, so the next vector search embeds the card
    // again: one model call per moved card, never a stale or missing vector.
    assert_eq!(page.report.embedded_now, 1);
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
    let vectors = vectors(&work, f.clone(), 50).await;
    let page = work
        .search_board(&search(vector("brief")), Some(&vectors))
        .await
        .expect("search");
    assert_eq!(page.report.embedded_now, 1);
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
        "the batch, then the isolated piece, on the first search only"
    );
}

#[tokio::test]
async fn a_failing_model_fails_the_search_loudly_and_writes_no_vector() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    card(&work, "a", "backlog", "t", "b").await;
    card(&work, "b", "backlog", "u", "c").await;
    // One piece per request: the query, then the first piece, land; the
    // second piece's request fails after a sibling was already embedded.
    let down = Arc::new(Fixture {
        embedded: AtomicUsize::new(0),
        calls: AtomicUsize::new(0),
        fail_from_call: Some(3),
        refused_sends: AtomicUsize::new(0),
    });
    let one_at_a_time = embedder_batching(down.clone(), 8192, NonZeroUsize::new(1));
    let broken = BoardVectors::open(&work, &cascade(), one_at_a_time)
        .await
        .expect("vectors");
    let err = work
        .search_board(&search(vector("t")), Some(&broken))
        .await
        .expect_err("model down");
    assert!(matches!(err, WorkError::Embedding { .. }), "{err:?}");
    assert_eq!(
        down.embedded.load(Ordering::SeqCst),
        2,
        "the query and one piece"
    );

    let working = vectors(&work, fixture(), 8192).await;
    let page = work
        .search_board(&search(vector("t")), Some(&working))
        .await
        .expect("search");
    assert_eq!(
        page.report.embedded_now, 2,
        "the failed search wrote nothing"
    );
}

/// Each card's mixed score is the sum, over the keyword and vector rankings it
/// appears in, of `1 / (rrf_k + rank)`, and it keeps both lists' reasons.
#[tokio::test]
async fn mixed_search_fuses_both_rankings_by_reciprocal_rank() {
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
    let vectors = vectors(&work, fixture(), 8192).await;
    let text = "kestrel flight";
    let k = NonZeroU32::new(60).expect("non-zero");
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
                rrf_k: k,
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
    let share = |page: &BoardSearchPage, key: &str| {
        page.cards
            .iter()
            .position(|c| c.key == key)
            .map_or(0.0, |i| 1.0 / (f64::from(k.get()) + (i + 1) as f64))
    };
    for hit in &mixed.cards {
        let expected = share(&kw, &hit.key) + share(&vc, &hit.key);
        let got = hit.score.expect("scored");
        assert!(
            (got - expected).abs() < 1e-12,
            "{}: {got} vs {expected}",
            hit.key
        );
    }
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
        BoardVectors::new(wide, embedder(fixture(), 8192)),
        Err(WorkError::VectorWidthMismatch { .. })
    ));
    assert!(matches!(
        BoardVectors::new(work, embedder(fixture(), 8192)),
        Err(WorkError::VectorIndexAbsent)
    ));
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
    let work = open(&dir).await;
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
    let vectors = BoardVectors::open(&work, &declared, model)
        .await
        .expect("vectors");
    let page = work
        .search_board(
            &search(vector("ship a new build to customers")),
            Some(&vectors),
        )
        .await
        .expect("search");
    assert_eq!(page.report.embedded_now, 2);
    assert_eq!(keys(&page)[0], "ship", "{:?}", page.cards);
    // The other direction, so the order above is the query's and not the
    // board's.
    let other = work
        .search_board(&search(vector("tend the vegetable patch")), Some(&vectors))
        .await
        .expect("search");
    assert_eq!(other.report.embedded_now, 0);
    assert_eq!(keys(&other)[0], "garden", "{:?}", other.cards);
}
