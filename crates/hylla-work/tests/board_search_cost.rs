//! What one board search costs on the board `big_board` seeds and the pinned SQLite,
//! per kind of query. It judges nothing: the numbers decide which fix lands first.
//! The search is a black box here, so the only split is what can be read from
//! outside it: the board read alone (`WorkGraph::head`), the storage reader's own
//! time, and the rows each handle mapped.
//!
//! Each case prints one `board_search_cost` line at once, keyword cases first, so a
//! run cut short by the runner's timeout still leaves every finished case's numbers.

#[path = "support/big_board.rs"]
mod big_board;

use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::{Duration, Instant};

use big_board::{SettledBoard, settled_board};
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::UnitWeight;
use hylla_test_support::fixture_server::{BagOfWordsServer, spawn_bag_of_words_embeddings_server};
use hylla_work::{BoardEmbedder, BoardQuery, BoardSearch, BoardVectors, MixedWeights, WorkGraph};

const DIM: u32 = 16;

/// The lowest floor a cosine allows: the scan and the ranking hold every vector,
/// the cost a search pays while the floor is applied only after the scan.
const KEEP_ALL: f64 = -1.0;

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

/// The board model as an operator declares it, routed to a loopback provider.
fn embedder(fixture: &BagOfWordsServer) -> BoardEmbedder {
    let mut declared = cascade();
    declared.push(
        Layer::defaults(&format!(
            "[models.embed_board]\nmodel = \"fx/fixture-bag-of-words\"\nembedding_dim = {DIM}\n\
             max_input_tokens = 8192\ntokenizer = \"cl100k_base\"\nmax_batch_tokens = 100000\n\n\
             [providers.fx]\nbase_url = \"{}/v1\"\nauth_mode = \"none\"\n\
             timeout_ms = 5000\nconnect_timeout_ms = 5000\n",
            fixture.base_url
        ))
        .expect("board model declaration"),
    );
    BoardEmbedder::resolve(&declared, "embed_board")
        .unwrap_or_else(|e| panic!("the declared route resolves: {}", e.explain()))
}

fn mixed_weights() -> MixedWeights {
    let mut declared = Cascade::new();
    declared.push(Layer::defaults(hylla_config::WEIGHTS_DEFAULTS_TOML).expect("weights"));
    let range = hylla_config::resolve_weights_config(&declared).expect("weights resolve");
    MixedWeights {
        keyword: UnitWeight::new(1.0).expect("unit"),
        vector: UnitWeight::new(1.0).expect("unit"),
        base_scale: range.base_scale.value,
        relevance_half_saturation: range.relevance_half_saturation.value,
    }
}

/// What one handle's reader has done so far.
#[derive(Clone, Copy)]
struct Reads {
    payload_rows: u64,
    edge_rows: u64,
    operation_ns: u64,
    queue_ns: u64,
}

fn reads(work: &WorkGraph) -> Reads {
    let (_, queue_ns, operation_ns) = work.reader_timing().expect("the file's timing");
    Reads {
        payload_rows: work
            .reader_payload_row_count()
            .expect("the file's payload counter"),
        edge_rows: work
            .reader_edge_row_count()
            .expect("the file's edge counter"),
        operation_ns,
        queue_ns,
    }
}

fn delta(after: Reads, before: Reads) -> String {
    format!(
        "payload_rows={} edge_rows={} reader_op_ms={} reader_queue_ms={}",
        after.payload_rows - before.payload_rows,
        after.edge_rows - before.edge_rows,
        (after.operation_ns - before.operation_ns) / 1_000_000,
        (after.queue_ns - before.queue_ns) / 1_000_000,
    )
}

async fn measure(
    board: &SettledBoard,
    case: &str,
    query: Option<BoardQuery>,
    agent: bool,
    vectors: Option<&BoardVectors>,
) -> Duration {
    let req = BoardSearch {
        query,
        agent,
        ..BoardSearch::default()
    };
    measure_search(board, case, &req, vectors).await
}

async fn measure_search(
    board: &SettledBoard,
    case: &str,
    req: &BoardSearch,
    vectors: Option<&BoardVectors>,
) -> Duration {
    let work = &board.work;
    let before = reads(work);
    let vector_before = vectors.map(|v| reads(v.graph()));
    let started = Instant::now();
    let page = work
        .search_board(req, vectors)
        .await
        .unwrap_or_else(|e| panic!("{case}: {e:?}"));
    let took = started.elapsed();
    let ms = took.as_millis();
    let after = reads(work);
    let vector_side = match (vectors, vector_before) {
        (Some(v), Some(before)) => format!(" vector_handle: {}", delta(reads(v.graph()), before)),
        _ => String::new(),
    };
    eprintln!(
        "board_search_cost case={case:?} ms={ms} board_rows_read={} keyword_hits_read={} \
         metadata_only_hits={} embedded_now={} matched={} cards={} search_handle: {}{vector_side}",
        page.report.board_rows_read,
        page.report.keyword_hits_read,
        page.report.metadata_only_hits,
        page.report.embedded_now,
        page.matched,
        page.cards.len(),
        delta(after, before),
    );
    took
}

/// Timer noise a single wall-clock sample carries on a loaded host. A 10% band
/// absorbs scheduler jitter between two reads of similar size, yet still fails a
/// path that does even one extra full pass over the board.
const NOISE: f64 = 1.10;

/// Fails when `case` took longer than `bound` (plus the noise band), naming both.
fn assert_within(case: &str, took: Duration, bound_name: &str, bound: Duration) {
    let limit = bound.mul_f64(NOISE);
    assert!(
        took <= limit,
        "{case} took {took:?}, more than {bound_name} ({bound:?}) plus 10% ({limit:?})"
    );
}

#[tokio::test]
#[ignore = "MEASURE: board search cost"]
async fn board_search_cost() {
    let started = Instant::now();
    let board = settled_board().await;
    eprintln!(
        "board_search_cost fixture_ms={}",
        started.elapsed().as_millis()
    );

    // The board read every search starts with, alone, twice: the second is warm,
    // and it is the bound the narrow reads below are held to.
    let mut head_read = Duration::ZERO;
    for run in 1..=2 {
        let before = reads(&board.work);
        let started = Instant::now();
        board.work.head().await.expect("head");
        head_read = started.elapsed();
        eprintln!(
            "board_search_cost step=head run={run} ms={} {}",
            head_read.as_millis(),
            delta(reads(&board.work), before),
        );
    }

    // Build and drop timed apart: a search that returns fast can still pay to free
    // the board it read, and that cost hides inside the caller's next await. The
    // search's own Board is private to the crate, so only the head is measured here.
    for run in 1..=3 {
        let started = Instant::now();
        let head = board.work.head().await.expect("head");
        let build_ms = started.elapsed().as_millis();
        let started = Instant::now();
        drop(head);
        let drop_ms = started.elapsed().as_millis();
        eprintln!(
            "board_search_cost step=head_drop run={run} build_ms={build_ms} drop_ms={drop_ms}"
        );
    }

    let keyword = |text: &str| Some(BoardQuery::Keyword(text.to_owned()));
    // "ordinary" is in every comment, question and answer the fixture seeds; "newer"
    // is only in one card's title and key; "uuid" is a field name in every row's
    // stored JSON; the one-letter last word expands as a prefix over the board.
    let no_query = measure(&board, "no query", None, false, None).await;
    let ordinary = measure(&board, "ordinary", keyword("ordinary"), false, None).await;
    let plain_agent = "ordinary (agent)";
    let ordinary_agent = measure(&board, plain_agent, keyword("ordinary"), true, None).await;
    let newer = measure(&board, "newer", keyword("newer"), false, None).await;
    measure(&board, "uuid", keyword("uuid"), false, None).await;
    measure(&board, "ordinary c", keyword("ordinary c"), false, None).await;

    // A trailing space ends the last word, so these may take the compact read.
    // "ordinary " has more hits than the compact read keeps, so after its
    // keyword drain it is handed to the whole read. "question " hits every
    // question, about 200 cards with the busiest card among them, and stays
    // compact: it reads that card's thread as a search reads it. "newer " hits
    // one card; the no-query page of 25 reads only its own cards' threads.
    let whole_word = "ordinary (whole word)";
    let whole_word_ms = measure(&board, whole_word, keyword("ordinary "), false, None).await;
    let whole_word_agent = "ordinary (whole word, agent)";
    let whole_word_agent_ms =
        measure(&board, whole_word_agent, keyword("ordinary "), true, None).await;
    let questions = "question (whole word)";
    measure(&board, questions, keyword("question "), false, None).await;
    let newer_word = "newer (whole word)";
    let newer_word_ms = measure(&board, newer_word, keyword("newer "), false, None).await;
    let page_25 = "no query, limit 25";
    let page_25_ms = measure_search(
        &board,
        page_25,
        &BoardSearch {
            limit: NonZeroUsize::new(25),
            ..BoardSearch::default()
        },
        None,
    )
    .await;

    // A whole word whose hits cover most threads must read every hit thread, so
    // it cannot beat the plain keyword path; it is held to never doing worse
    // than that path, timed in this same run on this same board.
    assert_within(whole_word, whole_word_ms, "ordinary", ordinary);
    assert_within(
        whole_word_agent,
        whole_word_agent_ms,
        plain_agent,
        ordinary_agent,
    );
    // These read a few threads or none past the board read, so one warm head
    // read of this run is their ceiling.
    assert_within(newer_word, newer_word_ms, "head read", head_read);
    assert_within(page_25, page_25_ms, "head read", head_read);
    // With no query and no limit the search takes the whole read by design, so
    // it pays the board read plus building the whole board, never a bare head
    // read. It is held to the plain whole path: "newer" takes that same read
    // and returns one hit, timed in this same run on this same board.
    assert_within("no query", no_query, "newer", newer);

    // The compact read's own parts, apart: every card's facts, the thread of
    // the card holding half the board's comments, and every card's thread.
    let pin = board.work.high_water().await.expect("pin");
    let before = reads(&board.work);
    let started = Instant::now();
    let facts = board
        .work
        .card_facts_starting_at("", pin)
        .await
        .expect("facts");
    eprintln!(
        "board_search_cost step=facts cards={} ms={} {}",
        facts.len(),
        started.elapsed().as_millis(),
        delta(reads(&board.work), before),
    );
    let before = reads(&board.work);
    let started = Instant::now();
    board
        .work
        .card_thread_head_at(&board.seeded.card, pin)
        .await
        .expect("one card's thread");
    eprintln!(
        "board_search_cost step=busiest_thread ms={} {}",
        started.elapsed().as_millis(),
        delta(reads(&board.work), before),
    );
    let before = reads(&board.work);
    let started = Instant::now();
    board
        .work
        .cards_search_head_at(std::slice::from_ref(&board.seeded.card), pin)
        .await
        .expect("one card's thread as a search reads it");
    let busiest_for_search = started.elapsed();
    eprintln!(
        "board_search_cost step=busiest_thread_for_search ms={} {}",
        busiest_for_search.as_millis(),
        delta(reads(&board.work), before),
    );
    assert_within(
        "busiest_thread_for_search",
        busiest_for_search,
        "head read",
        head_read,
    );
    let cards: Vec<_> = facts.iter().map(|fact| fact.id.clone()).collect();
    let before = reads(&board.work);
    let started = Instant::now();
    board
        .work
        .cards_thread_head_at(&cards, pin)
        .await
        .expect("every card's thread");
    eprintln!(
        "board_search_cost step=every_thread ms={} {}",
        started.elapsed().as_millis(),
        delta(reads(&board.work), before),
    );

    // The fixture holds no vectors, so the first vector search embeds the board;
    // it is printed as the cold case and the next two are warm.
    let fixture: Arc<BagOfWordsServer> =
        spawn_bag_of_words_embeddings_server(DIM as usize, None, "providerrefusesthis");
    let vectors = BoardVectors::open(&board.work, &cascade(), embedder(&fixture), KEEP_ALL)
        .await
        .expect("vectors");
    let vector = |text: &str| Some(BoardQuery::Vector(text.to_owned()));
    measure(
        &board,
        "vector cold",
        vector("ordinary comment"),
        false,
        Some(&vectors),
    )
    .await;
    measure(
        &board,
        "vector warm",
        vector("ordinary comment"),
        false,
        Some(&vectors),
    )
    .await;
    measure(
        &board,
        "mixed warm",
        Some(BoardQuery::Mixed {
            text: "ordinary comment".to_owned(),
            weights: mixed_weights(),
        }),
        false,
        Some(&vectors),
    )
    .await;
}
