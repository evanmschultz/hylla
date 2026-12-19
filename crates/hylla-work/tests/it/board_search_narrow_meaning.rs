//! A search by meaning, vector or mixed, reads the board's thread edges and the
//! rows of only the pieces that hold no vector and the cards it returns, and
//! answers exactly as the whole board read answers it
//! ([`WorkGraph::search_board_whole_read_by_meaning`]), on a real `work.db` with
//! text in every place a card holds it. A search embeds its query alone, from a
//! loopback provider that answers bag-of-words vectors; the pieces' vectors are
//! stored first, as the board's embed worker stores them ([`store_pieces`]).
//! Card speed-3-card-scoped-reads-2026-11-12.
//!
//! Not covered: a vector on a row written after the search's pin
//! (`newer_than_view`), which needs a write between the pin and the scan.

use crate::seeded_board;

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
use hylla_test_support::board_format::{BoardFormat, prepare_board_file};
use hylla_test_support::fixture_server::{
    BagOfWordsServer, bag_of_words_vector, spawn_bag_of_words_embeddings_server,
};
use hylla_test_support::rows::open_sql;
use hylla_work::{
    AttachPolicy, AttachmentFile, Author, BoardEmbedder, BoardQuery, BoardSearch, BoardSearchPage,
    BoardVectors, CardState, DeclaredColumns, MatchCount, MixedWeights, NewCard, NewQuestion,
    NewWorkNode, WorkEdgeKind, WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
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
pub(super) async fn store_change_line_vectors(
    vectors: &BoardVectors,
    vector: &[f32],
) -> Vec<NodeId> {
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
            expected_snapshot_start: row.version.snapshot_start,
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

/// The cards [`seeded`] holds whose text the model refuses: one the provider
/// refuses, one over the model's input cap.
const REFUSED: [&str; 2] = ["r", "long"];

/// Stores what the board's embed worker stores for each open piece of card text
/// `wanted` names: the fixture's vector of the piece's text, or the model's
/// refusal for a card in [`REFUSED`]. A board-change line, a run step and a file
/// are never pieces. Returns how many it stored.
pub(super) async fn store_pieces(
    work: &WorkGraph,
    vectors: &BoardVectors,
    wanted: impl Fn(&NodeId) -> bool,
) -> usize {
    let head = work.head().await.expect("head");
    let rows: Vec<Node> = work
        .storage()
        .nodes(NodeQuery::default())
        .try_collect()
        .await
        .expect("rows");
    let refused: Vec<NodeId> = REFUSED
        .iter()
        .map(|key| work.id_for(WorkNodeKind::Card, key).expect("id"))
        .collect();
    let writes: Vec<EmbeddingWrite> = rows
        .iter()
        .filter(|row| wanted(&row.core.id))
        .filter_map(|row| {
            let id = &row.core.id;
            let kind = WorkNodeKind::of_id(id)?;
            if !matches!(
                kind,
                WorkNodeKind::Card
                    | WorkNodeKind::Comment
                    | WorkNodeKind::Outcome
                    | WorkNodeKind::Question
                    | WorkNodeKind::Answer
            ) {
                return None;
            }
            let node = head.node(id).expect("a board node");
            if node.change.is_some() || (kind == WorkNodeKind::Card && node.column.is_none()) {
                return None;
            }
            let outcome = if refused.contains(id) {
                EmbeddingOutcome::RejectedOverCap
            } else {
                let text = match &node.title {
                    Some(title) => format!("{title}\n\n{}", node.body),
                    None => node.body.clone(),
                };
                EmbeddingOutcome::Embedded(bag_of_words_vector(&text, DIM as usize))
            };
            Some(EmbeddingWrite {
                node_id: id.clone(),
                facet: EmbeddingFacet::Content,
                expected_snapshot_start: row.version.snapshot_start,
                expected_content_fingerprint: row.core.content_fingerprint(),
                outcome,
            })
        })
        .collect();
    let stored = writes.len();
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact"));
    hylla_search::vector::apply_embedding_outcomes(
        vectors.graph().storage().as_ref(),
        &scope,
        writes,
    )
    .await
    .expect("the pieces' vectors");
    stored
}

/// Whether `id` is a comment's.
fn is_comment(id: &NodeId) -> bool {
    WorkNodeKind::of_id(id) == Some(WorkNodeKind::Comment)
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
        // A long sentence: words most cards hold, so the keyword part's
        // reasons are read for the page alone.
        (
            "mixed long sentence",
            BoardQuery::Mixed {
                text: "how do we ship the release build and water the garden tomatoes \
                       before the route is still open."
                    .to_owned(),
                weights: mixed_weights(),
            },
        ),
        (
            "mixed long sentence typed in part",
            BoardQuery::Mixed {
                text: "how do we ship the release build and water the garden tomatoes \
                       before the route is still op"
                    .to_owned(),
                weights: mixed_weights(),
            },
        ),
        // A word outside ASCII: the keyword part reads every hit's row.
        (
            "mixed long sentence outside ascii",
            BoardQuery::Mixed {
                text: "the café plan is to ship the release build and water the garden".to_owned(),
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
pub(super) fn reply(page: &BoardSearchPage) -> String {
    let mut page = page.clone();
    page.report.board_rows_read = 0;
    serde_json::to_string(&page).expect("serialise")
}

/// A narrow page as the whole read counts it. A paged mixed search that stops
/// once its page is sure counts only a floor and what it read, so then the
/// floor must pass the page's end within the whole count, and the rest of the
/// reply must match.
fn counted_as_whole(
    name: &str,
    mut narrow: BoardSearchPage,
    whole: &BoardSearchPage,
) -> BoardSearchPage {
    if let MatchCount::AtLeast(floor) = narrow.matched {
        let total = whole.matched.known();
        assert!(
            narrow.cards.len() < floor && floor <= total,
            "{name}: a floor past the page, within the whole count: {floor} of {total}"
        );
        assert!(narrow.truncated, "{name}: a floor says more follow");
        narrow.matched = whole.matched;
        narrow.report.not_matched = whole.report.not_matched;
        narrow.report.metadata_only_hits = whole.report.metadata_only_hits;
        narrow.report.keyword_hits_read = whole.report.keyword_hits_read;
    }
    narrow
}

/// Each search read whole, then read narrow. Every page of each is read.
/// Returns the pieces the narrow pages counted as waiting for a vector.
async fn agree(work: &WorkGraph, vectors: &BoardVectors, settings: &SettingsDb) -> usize {
    let mut waiting = 0;
    for (name, req) in searches() {
        let mut req = req;
        for page_no in 0..10 {
            let whole = work
                .search_board_whole_read_by_meaning(&req, Some(vectors), Some(settings))
                .await;
            let narrow = work
                .search_board_deciding(&req, Some(vectors), Some(settings))
                .await;
            let next = narrow
                .as_ref()
                .ok()
                .and_then(|page| page.next_cursor.clone());
            if let Ok(page) = &narrow {
                assert_eq!(
                    page.report.embedded_now, 0,
                    "{name}: a search embeds its query alone"
                );
                waiting += page.report.not_embedded_yet;
            }
            let name = format!("{name}, page {page_no}");
            let narrow = match (narrow, &whole) {
                (Ok(page), Ok(whole)) => Ok(counted_as_whole(&name, page, whole)),
                (narrow, _) => narrow,
            };
            let narrow = narrow.map(|page| reply(&page)).map_err(|e| e.to_string());
            let whole = whole.map(|page| reply(&page)).map_err(|e| e.to_string());
            assert_eq!(narrow, whole, "{name}");
            match next {
                Some(cursor) => req.after = Some(cursor),
                None => break,
            }
        }
    }
    waiting
}

struct ParityBoard {
    work: WorkGraph,
    settings: SettingsDb,
    server: std::sync::Arc<BagOfWordsServer>,
    _board_dir: tempfile::TempDir,
    _files: tempfile::TempDir,
}

impl ParityBoard {
    async fn new(format: BoardFormat) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let files = tempfile::tempdir().expect("files");
        let (work, settings) = seeded(&dir, &files, format).await;
        Self {
            work,
            settings,
            server: spawn_bag_of_words_embeddings_server(DIM as usize, None, PROVIDER_REFUSES),
            _board_dir: dir,
            _files: files,
        }
    }

    async fn index(&self, cutoff: f64, comments: bool) -> BoardVectors {
        vectors(&self.work, &self.server, 64, cutoff)
            .await
            .embedding_comments(comments)
    }

    async fn store_cards(&self, index: &BoardVectors) {
        assert!(store_pieces(&self.work, index, |id| !is_comment(id)).await > 0);
    }

    async fn store_comments(&self, index: &BoardVectors) {
        assert!(store_pieces(&self.work, index, is_comment).await > 0);
    }

    async fn populated(&self) -> BoardVectors {
        self.store_cards(&self.index(KEEP_ALL, false).await).await;
        let on = self.index(KEEP_ALL, true).await;
        self.store_comments(&on).await;
        on
    }

    async fn edit_card(&self) -> WorkNode {
        let a = self
            .work
            .node(&self.work.id_for(WorkNodeKind::Card, "a").expect("id"))
            .await
            .expect("card");
        hylla_work::Board::new(&self.work, &self.settings)
            .edit(
                &a,
                &orch(),
                None,
                Some("a garden of tomatoes now".to_owned()),
                &limits(),
            )
            .await
            .expect("edit");
        a
    }

    async fn parity(&self, index: &BoardVectors) -> usize {
        agree(&self.work, index, &self.settings).await
    }
}

async fn cards_wait_then_are_stored(format: BoardFormat) {
    let b = ParityBoard::new(format).await;
    let off = b.index(KEEP_ALL, false).await;
    assert!(b.parity(&off).await > 0, "nothing holds a vector yet");
    b.store_cards(&off).await;
    assert_eq!(
        b.parity(&off).await,
        0,
        "every piece holds a vector or was refused"
    );
}

async fn comments_wait_then_are_stored(format: BoardFormat) {
    let b = ParityBoard::new(format).await;
    b.store_cards(&b.index(KEEP_ALL, false).await).await;
    let on = b.index(KEEP_ALL, true).await;
    assert!(b.parity(&on).await > 0, "the comments wait");
    b.store_comments(&on).await;
    assert_eq!(b.parity(&on).await, 0, "the comments, stored");
    b.parity(&b.index(0.5, false).await).await;
}

async fn edited_text_waits_then_is_stored(format: BoardFormat) {
    let b = ParityBoard::new(format).await;
    let on = b.populated().await;
    let a = b.edit_card().await;
    assert!(b.parity(&on).await > 0, "the new text waits");
    assert_eq!(store_pieces(&b.work, &on, |id| *id == a.id).await, 1);
    assert_eq!(b.parity(&on).await, 0, "the new text, stored");
}

async fn change_line_vectors_never_count(format: BoardFormat) {
    let b = ParityBoard::new(format).await;
    let on = b.populated().await;
    let a = b.edit_card().await;
    assert_eq!(store_pieces(&b.work, &on, |id| *id == a.id).await, 1);
    // A change line on the query vector would rank first if it scored.
    let pull = vector_of(&b.server, "garden tomatoes").await;
    let lines = store_change_line_vectors(&on, &pull).await;
    assert!(!lines.is_empty(), "the board's change lines");
    assert_eq!(b.parity(&on).await, 0, "a line never waits");
    b.parity(&b.index(0.5, true).await).await;
}

/// Payload rows and VM steps one search ran.
pub(super) async fn cost(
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
        // Every card waits, then holds its vector; what is measured is a search
        // after.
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
            .expect("a search before the vectors");
        assert_eq!(first.report.not_embedded_yet, cards, "{:?}", first.report);
        assert_eq!(
            store_pieces(work, &vectors, |id| !is_comment(id)).await,
            cards
        );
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
            assert_eq!(
                page.report.not_embedded_yet, 0,
                "every card holds its vector"
            );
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

mod real_wait {
    use super::*;

    macro_rules! parity_format {
        ($module:ident, $format:expr) => {
            mod $module {
                use super::BoardFormat;
                #[tokio::test]
                async fn cards_wait_then_are_stored() {
                    super::cards_wait_then_are_stored($format).await;
                }
                #[tokio::test]
                async fn comments_wait_then_are_stored() {
                    super::comments_wait_then_are_stored($format).await;
                }
                #[tokio::test]
                async fn edited_text_waits_then_is_stored() {
                    super::edited_text_waits_then_is_stored($format).await;
                }
                #[tokio::test]
                async fn change_line_vectors_never_count() {
                    super::change_line_vectors_never_count($format).await;
                }
            }
        };
    }
    parity_format!(parity_legacy, BoardFormat::Legacy);
    parity_format!(parity_compact, BoardFormat::Compact);

    /// A row word with an accent the index removes. The keyword part of a mixed
    /// search ranks from the index's word list on a Compact file, and the whole
    /// read removes the same accents, so both give the card the same score.
    #[tokio::test]
    async fn a_mixed_search_answers_as_the_whole_read_on_a_word_the_index_folds() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
        prepare_board_file(path.as_std_path(), BoardFormat::Compact).expect("board file");
        let work = WorkGraph::open_at(&path, &cascade()).await.expect("open");
        let settings = SettingsDb::open(path.with_file_name("settings.db"))
            .await
            .expect("settings");
        hylla_work::board_columns(&settings).await.expect("columns");
        card(&work, "t", "backlog", "city notes", "the Timișoara plan").await;
        card(&work, "g", "backlog", "garden plan", "water the tomatoes").await;
        let fixture = spawn_bag_of_words_embeddings_server(DIM as usize, None, PROVIDER_REFUSES);
        let vectors = vectors(&work, &fixture, 64, KEEP_ALL).await;
        store_pieces(&work, &vectors, |_| true).await;
        let req = BoardSearch {
            query: Some(BoardQuery::Mixed {
                text: "timisoara plan".to_owned(),
                weights: mixed_weights(),
            }),
            ..BoardSearch::default()
        };
        let whole = work
            .search_board_whole_read_by_meaning(&req, Some(&vectors), Some(&settings))
            .await
            .map(|page| reply(&page))
            .map_err(|e| e.to_string());
        let narrow = work
            .search_board_deciding(&req, Some(&vectors), Some(&settings))
            .await
            .map(|page| reply(&page))
            .map_err(|e| e.to_string());
        assert_eq!(narrow, whole);
    }

    /// A row word the index lowercases to other letters than the whole read does:
    /// `ſ` is `s` to the index. The keyword part ranks from the index's word list
    /// on a Compact file, so the word gives the card a keyword score the whole
    /// read does not.
    #[tokio::test]
    #[ignore = "turn back on and fix once the feature is built; card edge-compact-keyword-word-list-folding-2026-11-13"]
    async fn a_mixed_search_answers_as_the_whole_read_on_a_word_the_index_lowercases_otherwise() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
        prepare_board_file(path.as_std_path(), BoardFormat::Compact).expect("board file");
        let work = WorkGraph::open_at(&path, &cascade()).await.expect("open");
        let settings = SettingsDb::open(path.with_file_name("settings.db"))
            .await
            .expect("settings");
        hylla_work::board_columns(&settings).await.expect("columns");
        card(&work, "t", "backlog", "city notes", "the ſtate plan").await;
        card(&work, "g", "backlog", "garden plan", "water the tomatoes").await;
        let fixture = spawn_bag_of_words_embeddings_server(DIM as usize, None, PROVIDER_REFUSES);
        let vectors = vectors(&work, &fixture, 64, KEEP_ALL).await;
        store_pieces(&work, &vectors, |_| true).await;
        let req = BoardSearch {
            query: Some(BoardQuery::Mixed {
                text: "state plan".to_owned(),
                weights: mixed_weights(),
            }),
            ..BoardSearch::default()
        };
        let whole = work
            .search_board_whole_read_by_meaning(&req, Some(&vectors), Some(&settings))
            .await
            .map(|page| reply(&page))
            .map_err(|e| e.to_string());
        let narrow = work
            .search_board_deciding(&req, Some(&vectors), Some(&settings))
            .await
            .map(|page| reply(&page))
            .map_err(|e| e.to_string());
        assert_eq!(narrow, whole);
    }

    /// With comments embedded, a vector or mixed search on a Compact board answers as
    /// the whole board read does, and no board-change line scores, though each holds
    /// a vector on the query. The separate cost tests use an in-process model.
    #[tokio::test]
    async fn a_search_by_meaning_with_comments_still_answers_on_a_compact_board() {
        let fixture = spawn_bag_of_words_embeddings_server(DIM as usize, None, PROVIDER_REFUSES);
        search_by_meaning_with_comments_on(BoardFormat::Compact, 100, &fixture).await;
    }

    /// As the Compact test, on a Legacy board.
    #[tokio::test]
    async fn a_search_by_meaning_with_comments_still_answers_on_a_legacy_board() {
        let fixture = spawn_bag_of_words_embeddings_server(DIM as usize, None, PROVIDER_REFUSES);
        search_by_meaning_with_comments_on(BoardFormat::Legacy, 100, &fixture).await;
    }
}

/// Seeds `cards` cards in `format`, each with a board-change line holding a
/// vector on the query, and runs a vector and a mixed search with comments
/// embedded. Each answers as the whole board read does and no line scores.
/// Prints each leg's (payload rows, VM steps), then the whole read's two.
async fn search_by_meaning_with_comments_on(
    format: BoardFormat,
    cards: usize,
    fixture: &BagOfWordsServer,
) {
    // One card's number, a whole word, so the keyword leg's hits are that
    // card's rows on either board.
    let text = "00042 ".to_owned();
    let on_the_query = vector_of(fixture, &text).await;
    let board = board_with_lines(format, cards).await;
    let work = &board.work;
    let vectors = vectors(work, fixture, 8192, KEEP_ALL)
        .await
        .embedding_comments(true);
    // Every piece waits, then holds its vector; what is measured is a search
    // after.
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
        .expect("a search before the vectors");
    // Each card's text and its two comments that are no line.
    let report = &first.report;
    assert_eq!(report.not_embedded_yet, 3 * cards, "{report:?}");
    assert_eq!(store_pieces(work, &vectors, |_| true).await, 3 * cards);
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
        assert_eq!(
            page.report.not_embedded_yet, 0,
            "every piece holds its vector"
        );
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
}

#[tokio::test]
async fn comment_payload_cost_large() {
    super::board_search_comment_cost::compare([500, 3_500]).await;
}

pub(super) async fn board_with_lines(
    format: BoardFormat,
    cards: usize,
) -> seeded_board::SeededBoard {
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
    seeded_board::edited(board, |conn| {
        let lines = conn
            .execute(
                &format!("UPDATE nodes SET content = json_set(content, '$.change', json('{{\"action\":\"pinned\"}}')) \
                 WHERE kind = 'work.comment' AND {open} AND name LIKE '%-p1'", open = open_sql("")),
                [],
            )
            .expect("the lines");
        assert_eq!(lines, cards, "one line a card");
    })
    .await
}
