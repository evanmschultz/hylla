//! A search by meaning, vector or mixed, reads the board's thread edges and the
//! rows of only what it embeds or returns, and answers exactly as the whole board
//! read answers it ([`WorkGraph::search_board_whole_read_by_meaning`]), on a real
//! `work.db` with text in every place a card holds it. Vectors come from a
//! loopback provider that answers bag-of-words vectors. Card
//! speed-3-card-scoped-reads-2026-11-12.
//!
//! Not covered: a vector on a row written after the search's pin
//! (`newer_than_view`), which needs a write between the pin and the scan.

#[path = "support/seeded_board.rs"]
mod seeded_board;

use std::collections::BTreeSet;
use std::num::NonZeroUsize;
use std::time::Duration;

use camino::Utf8PathBuf;
use futures::TryStreamExt;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_llm::{Embedder, OpenAiCompat};
use hylla_model::{ArtifactRef, EmbeddingFacet, Node, NodeId, NodeQuery, Scope, UnitWeight};
use hylla_settings::SettingsDb;
use hylla_storage::{EmbeddingOutcome, EmbeddingWrite};
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_test_support::fixture_server::{BagOfWordsServer, spawn_bag_of_words_embeddings_server};
use hylla_work::{
    AttachPolicy, AttachmentFile, Author, BoardEmbedder, BoardQuery, BoardSearch, BoardSearchPage,
    BoardVectors, CardState, DeclaredColumns, MixedWeights, NewCard, NewQuestion, NewWorkNode,
    WorkEdgeKind, WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
};

const DIM: u32 = 16;
const PROVIDER_REFUSES: &str = "providerrefusesthis";
const FIXTURE_MODEL: &str = "fixture-bag-of-words";
/// The lowest threshold a cosine allows, so every embedded card ranks.
const KEEP_ALL: f64 = -1.0;

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn columns() -> DeclaredColumns {
    DeclaredColumns::new(["backlog", "running", "done", "mine"]).expect("declared columns")
}

fn orch() -> Author {
    Author::new("orchestrator").expect("author")
}

fn limits() -> WorkLimits {
    WorkLimits::resolve(&cascade()).expect("limits")
}

/// The board model as an operator declares it, routed to `fixture`.
fn embedder(fixture: &BagOfWordsServer, cap: usize) -> BoardEmbedder {
    let mut declared = cascade();
    declared.push(
        Layer::defaults(&format!(
            "[models.embed_board]\nmodel = \"fx/{FIXTURE_MODEL}\"\nembedding_dim = {DIM}\n\
             max_input_tokens = {cap}\ntokenizer = \"cl100k_base\"\nmax_batch_tokens = 100000\n\n\
             [providers.fx]\nbase_url = \"{}/v1\"\nauth_mode = \"none\"\n\
             timeout_ms = 5000\nconnect_timeout_ms = 5000\n",
            fixture.base_url
        ))
        .expect("board model declaration"),
    );
    BoardEmbedder::resolve(&declared, "embed_board")
        .unwrap_or_else(|e| panic!("the declared route resolves: {}", e.explain()))
}

async fn vectors(
    work: &WorkGraph,
    fixture: &BagOfWordsServer,
    cap: usize,
    min: f64,
) -> BoardVectors {
    BoardVectors::open(work, &cascade(), embedder(fixture, cap), min)
        .await
        .expect("vectors")
}

/// The vector the fixture model answers for `text`.
async fn vector_of(fixture: &BagOfWordsServer, text: &str) -> Vec<f32> {
    let client = OpenAiCompat::new(
        format!("{}/v1", fixture.base_url),
        FIXTURE_MODEL,
        None,
        Duration::from_secs(5),
        Duration::from_secs(5),
    )
    .expect("client");
    Embedder::embed(&client, &[text])
        .await
        .expect("a vector")
        .remove(0)
}

/// Stores `vector` for every board-change line open on the board, as a board
/// written before those lines stopped being embedded may hold one for each, and
/// returns the lines.
async fn store_change_line_vectors(vectors: &BoardVectors, vector: &[f32]) -> Vec<NodeId> {
    let store = vectors.graph().storage();
    let rows: Vec<Node> = store
        .nodes(NodeQuery::default())
        .try_collect()
        .await
        .expect("rows");
    let is_line = |row: &Node| {
        WorkNodeKind::of_id(&row.core.id) == Some(WorkNodeKind::Comment)
            && row
                .core
                .content
                .as_deref()
                .and_then(|c| serde_json::from_str::<serde_json::Value>(c).ok())
                .is_some_and(|c| c.get("change").is_some_and(|change| !change.is_null()))
    };
    let writes: Vec<EmbeddingWrite> = rows
        .iter()
        .filter(|row| is_line(row))
        .map(|row| EmbeddingWrite {
            node_id: row.core.id.clone(),
            facet: EmbeddingFacet::Content,
            expected_version_start: row.version.version_start,
            expected_content_fingerprint: row.core.content_fingerprint(),
            outcome: EmbeddingOutcome::Embedded(vector.to_vec()),
        })
        .collect();
    let lines: Vec<NodeId> = writes.iter().map(|w| w.node_id.clone()).collect();
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact"));
    hylla_search::vector::apply_embedding_outcomes(store.as_ref(), &scope, writes)
        .await
        .expect("an old board's change-line vectors");
    lines
}

fn mixed_weights() -> MixedWeights {
    let mut declared = Cascade::new();
    declared.push(Layer::defaults(hylla_config::WEIGHTS_DEFAULTS_TOML).expect("weights"));
    let range = hylla_config::resolve_weights_config(&declared).expect("weights resolve");
    MixedWeights {
        keyword: UnitWeight::new(0.4).expect("unit"),
        vector: UnitWeight::new(0.6).expect("unit"),
        base_scale: range.base_scale.value,
        relevance_half_saturation: range.relevance_half_saturation.value,
    }
}

async fn card(work: &WorkGraph, key: &str, column: &str, title: &str, body: &str) -> WorkNode {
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
    on: &WorkNode,
    body: &str,
) -> WorkNode {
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

async fn ask(work: &WorkGraph, key: &str, on: &WorkNode, title: &str, body: &str) -> WorkNode {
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

async fn attach(work: &WorkGraph, files: &tempfile::TempDir, on: &WorkNode, name: &str) {
    let path = files.path().join(name);
    std::fs::write(&path, b"notes").expect("file");
    let policy = work.attach_policy(AttachPolicy::new(
        std::num::NonZeroU64::new(1024).expect("non-zero"),
    ));
    let file = AttachmentFile::probe(&path, Some("text/plain"), &policy).expect("probe");
    work.attach(&on.id, orch(), file).await.expect("attach");
}

/// Text in every place a card holds it, an archived card, a waiting one, a run's
/// step, a card in the person's own column, a sub-card, a board-change line, a
/// piece the provider refuses, and one over the model's input cap, on a board
/// file of `format`.
async fn seeded(
    dir: &tempfile::TempDir,
    files: &tempfile::TempDir,
    format: BoardFormat,
) -> (WorkGraph, SettingsDb) {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    prepare_board_file(path.as_std_path(), format).expect("board file");
    let work = WorkGraph::open_at(&path, &cascade()).await.expect("open");
    assert_eq!(work.format(), format, "the board's format");
    let settings = SettingsDb::open(path.with_file_name("settings.db"))
        .await
        .expect("settings");
    hylla_work::board_columns(&settings).await.expect("columns");
    let a = card(&work, "a", "backlog", "release plan", "ship the build soon").await;
    let c = note(
        &work,
        WorkNodeKind::Comment,
        "a-c",
        &a,
        "tag the release build",
    )
    .await;
    note(
        &work,
        WorkNodeKind::Outcome,
        "a-o",
        &a,
        "the release shipped",
    )
    .await;
    attach(&work, files, &c, "release-log.txt").await;
    let b = card(&work, "b", "running", "garden notes", "water the tomatoes").await;
    let q = ask(&work, "b-q", &b, "which tomatoes", "pick the garden route").await;
    let answer = work
        .answer(&q, orch(), "the cherry tomatoes route")
        .await
        .expect("answer");
    attach(&work, files, &answer, "garden-answer.txt").await;
    let w = card(
        &work,
        "w",
        "running",
        "waiting release",
        "still open garden",
    )
    .await;
    ask(&work, "w-q", &w, "still open build", "nobody answered yet").await;
    let d = card(&work, "d", "done", "archived release", "an old build").await;
    work.archive_card(&d, orch()).await.expect("archive");
    card(
        &work,
        "m",
        "mine",
        "private release",
        "the agent may not see the build",
    )
    .await;
    let kid = card(&work, "k", "backlog", "sub release", "a child build").await;
    hylla_work::Board::new(&work, &settings)
        .reparent(&kid, &orch(), Some(&a.id))
        .await
        .expect("sub-card");
    card(
        &work,
        "r",
        "backlog",
        "refused",
        &format!("the provider {PROVIDER_REFUSES} text"),
    )
    .await;
    card(&work, "long", "backlog", "long", &"word ".repeat(400)).await;
    for i in 0..5 {
        card(
            &work,
            &format!("f{i}"),
            "backlog",
            &format!("filler {i}"),
            "garden release filler",
        )
        .await;
    }
    // A move writes a board-change line on the card's thread.
    let moved = card(&work, "mv", "backlog", "moved garden", "a moved build").await;
    hylla_work::Board::new(&work, &settings)
        .place_outcome(&moved, &orch(), "running", None)
        .await
        .expect("move");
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
            key: "run1:gardenstep".to_owned(),
            author: orch(),
            body: "running".to_owned(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::StepOf, run.id.clone())],
    )
    .await
    .expect("step card");
    (work, settings)
}

fn set<T: Ord + Clone>(items: &[T]) -> Option<BTreeSet<T>> {
    Some(items.iter().cloned().collect())
}

/// Every query by meaning under each filter, with a limit and without.
fn searches() -> Vec<(String, BoardSearch)> {
    let mut out = Vec::new();
    let mine = BTreeSet::from(["mine".to_owned()]);
    for (mode, query) in [
        ("vector", BoardQuery::Vector("garden tomatoes".to_owned())),
        ("vector", BoardQuery::Vector("release build".to_owned())),
        (
            "mixed",
            BoardQuery::Mixed {
                text: "release garden".to_owned(),
                weights: mixed_weights(),
            },
        ),
        (
            "mixed typed in part",
            BoardQuery::Mixed {
                text: "release gard".to_owned(),
                weights: mixed_weights(),
            },
        ),
    ] {
        let q = || BoardSearch {
            query: Some(query.clone()),
            ..BoardSearch::default()
        };
        for (filter, req) in [
            ("all", q()),
            (
                "a page",
                BoardSearch {
                    limit: NonZeroUsize::new(3),
                    ..q()
                },
            ),
            (
                "columns",
                BoardSearch {
                    columns: set(&["running".to_owned(), "done".to_owned()]),
                    ..q()
                },
            ),
            (
                "archived",
                BoardSearch {
                    states: set(&[CardState::Archived]),
                    ..q()
                },
            ),
            (
                "waiting",
                BoardSearch {
                    states: set(&[CardState::Waiting]),
                    ..q()
                },
            ),
            (
                "withheld",
                BoardSearch {
                    withheld: mine.clone(),
                    ..q()
                },
            ),
            (
                "every word",
                BoardSearch {
                    every_word: true,
                    ..q()
                },
            ),
        ] {
            out.push((format!("{mode} {filter}"), req));
        }
    }
    out
}

/// The reply as its caller reads it, apart from what the read cost.
fn reply(page: &BoardSearchPage) -> String {
    let mut page = page.clone();
    page.report.board_rows_read = 0;
    serde_json::to_string(&page).expect("serialise")
}

/// Each search read whole, then read narrow; the narrow one saves what it embeds,
/// so the next search of the list finds it embedded. Every page of each is read.
async fn agree(work: &WorkGraph, vectors: &BoardVectors, settings: &SettingsDb) -> usize {
    let mut embedded = 0;
    for (name, req) in searches() {
        let mut req = req;
        for page_no in 0..10 {
            let whole = work
                .search_board_whole_read_by_meaning(&req, Some(vectors), Some(settings))
                .await
                .map(|page| reply(&page))
                .map_err(|e| e.to_string());
            let narrow = work
                .search_board_deciding(&req, Some(vectors), Some(settings))
                .await;
            let next = narrow
                .as_ref()
                .ok()
                .and_then(|page| page.next_cursor.clone());
            if let Ok(page) = &narrow {
                embedded += page.report.embedded_now;
            }
            let narrow = narrow.map(|page| reply(&page)).map_err(|e| e.to_string());
            assert_eq!(narrow, whole, "{name}, page {page_no}");
            match next {
                Some(cursor) => req.after = Some(cursor),
                None => break,
            }
        }
    }
    embedded
}

/// Comments off and on, before and after the first search embeds the board, and
/// after a card's text changes so its vector is no longer the text's, on both
/// board-file formats.
#[tokio::test]
async fn every_search_by_meaning_answers_as_the_whole_board_read_does() {
    for format in BOARD_FORMATS {
        every_search_by_meaning_answers_as_the_whole_board_read_does_on(format).await;
    }
}

async fn every_search_by_meaning_answers_as_the_whole_board_read_does_on(format: BoardFormat) {
    let dir = tempfile::tempdir().expect("tempdir");
    let files = tempfile::tempdir().expect("files");
    let (work, settings) = seeded(&dir, &files, format).await;
    let fixture = spawn_bag_of_words_embeddings_server(DIM as usize, None, PROVIDER_REFUSES);
    let off = vectors(&work, &fixture, 64, KEEP_ALL).await;
    let first = agree(&work, &off, &settings).await;
    assert!(first > 0, "the first searches embedded the board");
    assert_eq!(
        agree(&work, &off, &settings).await,
        0,
        "nothing new to embed"
    );
    let on = vectors(&work, &fixture, 64, KEEP_ALL)
        .await
        .embedding_comments(true);
    assert!(
        agree(&work, &on, &settings).await > 0,
        "the comments, embedded"
    );
    let above = vectors(&work, &fixture, 64, 0.5).await;
    agree(&work, &above, &settings).await;
    // The card's new text has no vector: the next search embeds it again.
    let a = work
        .node(&work.id_for(WorkNodeKind::Card, "a").expect("id"))
        .await
        .expect("card");
    hylla_work::Board::new(&work, &settings)
        .edit(
            &a,
            &orch(),
            None,
            Some("a garden of tomatoes now".to_owned()),
            &limits(),
        )
        .await
        .expect("edit");
    assert!(
        agree(&work, &on, &settings).await > 0,
        "the new text, embedded"
    );

    // An old board's vector for each board-change line, the move's among them,
    // sitting on a query, would put its card first on the page if it scored.
    let pull = vector_of(&fixture, "garden tomatoes").await;
    let lines = store_change_line_vectors(&on, &pull).await;
    assert!(!lines.is_empty(), "the board's change lines");
    assert_eq!(
        agree(&work, &on, &settings).await,
        0,
        "nothing new to embed: a line never is"
    );
    let on_above = vectors(&work, &fixture, 64, 0.5)
        .await
        .embedding_comments(true);
    agree(&work, &on_above, &settings).await;
}

/// Payload rows and VM steps one search ran.
async fn cost(
    work: &WorkGraph,
    read: impl std::future::Future<Output = BoardSearchPage>,
) -> (BoardSearchPage, u64, u64) {
    let rows = work.reader_payload_row_count().expect("real adapter");
    let steps = work.reader_vm_step_count().expect("real adapter");
    let page = read.await;
    (
        page,
        work.reader_payload_row_count().expect("real adapter") - rows,
        work.reader_vm_step_count().expect("real adapter") - steps,
    )
}

/// Once the board is embedded, a vector or mixed search for one card's words
/// reads the same payload rows on 500 cards and on 3,500: the cards it returns.
/// Its VM steps grow with the board's cards and thread edges, which it walks to
/// know every piece of text, and by a small part of what the whole-graph read's
/// grow by. The exact vector scan, which reads every vector, is not counted by
/// either instrument. One test a board-file format: each seeds 4,000 cards.
#[tokio::test]
async fn a_search_by_meaning_reads_what_it_returns_on_any_legacy_board_size() {
    a_search_by_meaning_reads_what_it_returns_on(BoardFormat::Legacy).await;
}

/// As the Legacy test, on a Compact board.
#[tokio::test]
async fn a_search_by_meaning_reads_what_it_returns_on_any_compact_board_size() {
    a_search_by_meaning_reads_what_it_returns_on(BoardFormat::Compact).await;
}

async fn a_search_by_meaning_reads_what_it_returns_on(format: BoardFormat) {
    let fixture = spawn_bag_of_words_embeddings_server(DIM as usize, None, PROVIDER_REFUSES);
    let mut measured = Vec::new();
    for cards in [500, 3_500] {
        let spread = ["backlog", "ready", "running", "blocked", "done"];
        let board = seeded_board::seed_in_bulk_as(
            &seeded_board::BoardShape {
                columns: spread
                    .iter()
                    .map(|c| ((*c).to_owned(), cards / spread.len()))
                    .collect(),
                plain_comments: 2,
                addressed_comments: 1,
            },
            format,
        )
        .await;
        let work = &board.work;
        let vectors = vectors(work, &fixture, 8192, KEEP_ALL).await;
        // One card's number, a whole word, so the keyword leg's hits are that
        // card's rows on either board.
        let text = "00042 ".to_owned();
        // The first search embeds the board; what is measured is a search after.
        let first = work
            .search_board_deciding(
                &BoardSearch {
                    query: Some(BoardQuery::Vector(text.clone())),
                    ..BoardSearch::default()
                },
                Some(&vectors),
                Some(&board.settings),
            )
            .await
            .expect("embedding search");
        assert_eq!(first.report.embedded_now, cards, "{:?}", first.report);
        let mut costs = Vec::new();
        for query in [
            BoardQuery::Vector(text.clone()),
            BoardQuery::Mixed {
                text: text.clone(),
                weights: mixed_weights(),
            },
        ] {
            let req = BoardSearch {
                query: Some(query),
                limit: NonZeroUsize::new(20),
                ..BoardSearch::default()
            };
            let (page, rows, steps) = cost(work, async {
                work.search_board_deciding(&req, Some(&vectors), Some(&board.settings))
                    .await
                    .expect("search")
            })
            .await;
            assert_eq!(page.report.embedded_now, 0, "nothing new to embed");
            assert_eq!(page.cards.len(), 20);
            let (whole, whole_rows, whole_steps) = cost(work, async {
                work.search_board_whole_read_by_meaning(&req, Some(&vectors), Some(&board.settings))
                    .await
                    .expect("whole")
            })
            .await;
            assert_eq!(reply(&page), reply(&whole), "{cards} cards");
            costs.push((rows, steps, whole_rows, whole_steps));
        }
        println!(
            "{format} {cards} cards: (payload rows, VM steps, whole rows, whole steps) {costs:?}"
        );
        measured.push(costs);
    }
    for (leg, (small, large)) in ["vector", "mixed"]
        .into_iter()
        .zip(measured[0].iter().zip(&measured[1]))
    {
        let leg = format!("{format}, {leg}");
        let (rows, steps, whole_rows, whole_steps) = *small;
        let (large_rows, large_steps, large_whole_rows, large_whole_steps) = *large;
        assert!(
            large_whole_rows > 5 * whole_rows,
            "{leg}: control {whole_rows} -> {large_whole_rows}"
        );
        assert_eq!(
            rows, large_rows,
            "{leg}: payload rows on 500 cards {rows}, on 3,500 {large_rows}"
        );
        let grew = large_steps.saturating_sub(steps);
        let whole_grew = large_whole_steps.saturating_sub(whole_steps);
        println!("{format} {leg}: VM steps grew by {grew}; the whole-graph read's by {whole_grew}");
        assert!(
            grew * 3 < whole_grew,
            "{leg}: VM steps grew by {grew}; the whole-graph read's by {whole_grew}"
        );
    }
}

/// With comments embedded, a vector or mixed search on a Compact board reads the
/// same payload rows on 500 cards and on 3,500, though every comment has a vector
/// and every card holds a board-change line: no comment's row is read to know
/// whether it is a line. Each line holds a vector on the query, as an old board
/// may, and none scores. Its VM steps grow with the thread edges and a seek per
/// comment in the index of lines, by less than half of what the whole read's grow
/// by. It seeds 4,000 cards.
#[tokio::test]
async fn a_search_by_meaning_with_comments_reads_what_it_returns_on_any_compact_board_size() {
    let format = BoardFormat::Compact;
    let fixture = spawn_bag_of_words_embeddings_server(DIM as usize, None, PROVIDER_REFUSES);
    let mut measured = Vec::new();
    for cards in [500, 3_500] {
        measured.push(search_by_meaning_with_comments_on(format, cards, &fixture).await);
    }
    for (leg, (small, large)) in ["vector", "mixed"]
        .into_iter()
        .zip(measured[0].iter().zip(&measured[1]))
    {
        let leg = format!("{format}, {leg}, comments on");
        // Each is (payload rows, VM steps, the whole read's rows, its steps).
        let grew = large.1.saturating_sub(small.1);
        let whole_grew = large.3.saturating_sub(small.3);
        assert!(large.2 > 5 * small.2, "{leg}: {small:?} -> {large:?}");
        assert_eq!(small.0, large.0, "{leg}: payload rows");
        assert!(2 * grew < whole_grew, "{leg}: steps {grew}, {whole_grew}");
    }
}

/// With comments embedded, a vector or mixed search on a Legacy board answers as
/// the whole board read does, and no board-change line scores, though each holds
/// a vector on the query. A Legacy file keeps no index of its lines, so the search
/// reads every comment's row; its cost is not measured here.
#[tokio::test]
async fn a_search_by_meaning_with_comments_still_answers_on_a_legacy_board() {
    let fixture = spawn_bag_of_words_embeddings_server(DIM as usize, None, PROVIDER_REFUSES);
    search_by_meaning_with_comments_on(BoardFormat::Legacy, 100, &fixture).await;
}

/// Seeds `cards` cards in `format`, each with a board-change line holding a
/// vector on the query, and runs a vector and a mixed search with comments
/// embedded. Each answers as the whole board read does and no line scores.
/// Returns each leg's (payload rows, VM steps), then the whole read's two.
async fn search_by_meaning_with_comments_on(
    format: BoardFormat,
    cards: usize,
    fixture: &BagOfWordsServer,
) -> Vec<(u64, u64, u64, u64)> {
    // One card's number, a whole word, so the keyword leg's hits are that
    // card's rows on either board.
    let text = "00042 ".to_owned();
    let on_the_query = vector_of(fixture, &text).await;
    let spread = ["backlog", "ready", "running", "blocked", "done"];
    let board = seeded_board::seed_in_bulk_as(
        &seeded_board::BoardShape {
            columns: spread
                .iter()
                .map(|c| ((*c).to_owned(), cards / spread.len()))
                .collect(),
            plain_comments: 2,
            addressed_comments: 1,
        },
        format,
    )
    .await;
    // Every card's second plain comment becomes a board-change line.
    let board = seeded_board::edited(board, |conn| {
        let lines = conn
            .execute(
                "UPDATE nodes SET content = json_set(content, '$.change', json('{\"action\":\"pinned\"}')) \
                 WHERE kind = 'work.comment' AND version_end IS NULL AND name LIKE '%-p1'",
                [],
            )
            .expect("the lines");
        assert_eq!(lines, cards, "one line a card");
    })
    .await;
    let work = &board.work;
    let vectors = vectors(work, fixture, 8192, KEEP_ALL)
        .await
        .embedding_comments(true);
    // The first search embeds the board; what is measured is a search after.
    let first = work
        .search_board_deciding(
            &BoardSearch {
                query: Some(BoardQuery::Vector(text.clone())),
                ..BoardSearch::default()
            },
            Some(&vectors),
            Some(&board.settings),
        )
        .await
        .expect("embedding search");
    // Each card's text and its two comments that are no line.
    let report = &first.report;
    assert_eq!(report.embedded_now, 3 * cards, "{report:?}");
    let lines = store_change_line_vectors(&vectors, &on_the_query).await;
    assert_eq!(lines.len(), cards, "one line a card");
    let mut costs = Vec::new();
    for query in [
        BoardQuery::Vector(text.clone()),
        BoardQuery::Mixed {
            text: text.clone(),
            weights: mixed_weights(),
        },
    ] {
        let req = BoardSearch {
            query: Some(query),
            limit: NonZeroUsize::new(20),
            ..BoardSearch::default()
        };
        let (page, rows, steps) = cost(work, async {
            work.search_board_deciding(&req, Some(&vectors), Some(&board.settings))
                .await
                .expect("search")
        })
        .await;
        assert_eq!(page.report.embedded_now, 0, "nothing new to embed");
        assert_eq!(page.cards.len(), 20);
        assert!(
            page.cards
                .iter()
                .flat_map(|card| &card.reasons)
                .all(|reason| !lines.contains(&reason.node)),
            "a line scored: {:?}",
            page.cards
        );
        let (whole, whole_rows, whole_steps) = cost(work, async {
            work.search_board_whole_read_by_meaning(&req, Some(&vectors), Some(&board.settings))
                .await
                .expect("whole")
        })
        .await;
        assert_eq!(reply(&page), reply(&whole), "{format} {cards} cards");
        costs.push((rows, steps, whole_rows, whole_steps));
    }
    println!("{format} {cards} cards, comments on: (rows, steps, whole rows, steps) {costs:?}");
    costs
}
