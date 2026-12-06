//! What one keyword search costs as its query grows from one word to sixteen,
//! on a generated board whose cards each carry many old versions, as a live
//! board keeps every old row. Real SQLite files of each format.
//!
//! A paged keyword search reads its hits best first and stops once its page
//! is sure, so a long query of common words reads a few times the page's
//! hits, and gives the page the whole read gives. The measures print what
//! each query length costs. Run one board at a time, by hand:
//!
//! `cargo nextest run -p hylla-work --test it --run-ignored only -E 'test(board_search_word_cost_legacy_one_version)' --no-capture`

use std::num::NonZeroUsize;
use std::time::Instant;

use camino::Utf8PathBuf;
use futures::TryStreamExt;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EmbeddingFacet, Node, NodeIdBuilder,
    NodeQuery, Scope, SearchQuery, Snapshot, SnapshotPredicate, SnapshotWindow, UnitWeight,
};
use hylla_storage::{EmbeddingOutcome, EmbeddingWrite};
use hylla_test_support::board_format::{BoardFormat, prepare_board_file};
use hylla_test_support::fixture_server::{
    BagOfWordsServer, bag_of_words_vector, spawn_bag_of_words_embeddings_server,
};
use hylla_test_support::rows::open_sql;
use hylla_work::{
    Author, BoardEmbedder, BoardQuery, BoardSearch, BoardSearchPage, BoardVectors, DeclaredColumns,
    MatchCount, MixedWeights, NewCard, NewWorkNode, SearchSteps, WorkEdgeKind, WorkError,
    WorkGraph, WorkNodeKind,
};

/// The query the fault was measured with.
const QUERY: &str =
    "the id of a repository with several worktrees which snapshot of main a branch builds on";

/// Cards on the generated board, each with this many comments.
const CARDS: usize = 5_000;
const COMMENTS_PER_CARD: usize = 2;

const COLUMNS: [&str; 4] = ["backlog", "ready", "running", "done"];

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn writer() -> Author {
    Author::new("writer").expect("author")
}

/// A fixed-seed generator, so every run writes the same board.
struct Words(u64);

impl Words {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        let at = usize::try_from(self.next() % from.len() as u64).expect("small");
        from[at]
    }

    /// A made-up word of two or three syllables.
    fn rare(&mut self) -> String {
        const ON: [&str; 12] = ["k", "d", "m", "t", "s", "l", "r", "v", "b", "p", "g", "n"];
        const IN: [&str; 6] = ["a", "e", "i", "o", "u", "ai"];
        let syllables = 2 + self.next() % 2;
        (0..syllables)
            .map(|_| format!("{}{}", self.pick(&ON), self.pick(&IN)))
            .collect()
    }

    /// `count` words of plain board prose: common words most, the board's
    /// own words often, made-up words for the rest.
    fn prose(&mut self, count: usize) -> String {
        const COMMON: [&str; 20] = [
            "the", "of", "a", "and", "to", "in", "is", "which", "with", "on", "for", "that", "it",
            "as", "by", "this", "be", "from", "at", "or",
        ];
        const BOARD: [&str; 20] = [
            "id",
            "repository",
            "several",
            "worktrees",
            "snapshot",
            "main",
            "branch",
            "builds",
            "board",
            "card",
            "search",
            "lane",
            "gate",
            "merge",
            "test",
            "daemon",
            "index",
            "query",
            "word",
            "build",
        ];
        (0..count)
            .map(|_| match self.next() % 100 {
                0..45 => self.pick(&COMMON).to_owned(),
                45..60 => self.pick(&BOARD).to_owned(),
                _ => self.rare(),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

struct Generated {
    _dir: tempfile::TempDir,
    path: Utf8PathBuf,
    work: WorkGraph,
}

/// `cards` cards, each written `versions` times with new text, through the
/// adapter's real apply: each version closes the one before it.
async fn generated(
    format: BoardFormat,
    cards: usize,
    versions: usize,
    comments: usize,
) -> Generated {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    prepare_board_file(path.as_std_path(), format).expect("board file");
    let work = WorkGraph::open_at(&path, &cascade()).await.expect("open");
    let declared = DeclaredColumns::new(COLUMNS).expect("columns");
    let new_card = |key: &str| NewCard {
        key: key.to_owned(),
        author: writer(),
        title: key.to_owned(),
        column: COLUMNS[0].to_owned(),
        body: "body".to_owned(),
        to: Vec::new(),
    };
    let template = work
        .create_card(new_card("template"), &declared)
        .await
        .expect("template card");
    let comment = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "template-comment".to_owned(),
                author: writer(),
                body: "a comment".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, template.id.clone())],
        )
        .await
        .expect("template comment");
    let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
    let scope = Scope::Artifact(artifact.clone());
    let comment_row = work
        .storage()
        .get_node(&scope, &comment.id)
        .await
        .expect("template comment row");
    let row = work
        .storage()
        .get_node(&scope, &template.id)
        .await
        .expect("template row");
    let first = work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1;
    let mut words = Words(0x9e37_79b9_7f4a_7c15);
    for version in 0..versions {
        let at = Snapshot::committed(first + i64::try_from(version).expect("small"))
            .expect("version pin");
        let mut nodes = Vec::with_capacity(cards);
        for index in 0..cards {
            let key = format!("generated-{index:06}");
            let mut node = row.clone();
            node.core.id = NodeIdBuilder::new(&artifact)
                .segment("card")
                .segment(key.clone())
                .build();
            node.core.name = key.clone().into();
            node.version = SnapshotWindow::open(at);
            let mut payload: serde_json::Value =
                serde_json::from_str(row.core.content.as_deref().expect("template")).expect("json");
            payload["uuid"] = serde_json::json!(format!("00000000-0000-4000-8000-{index:012x}"));
            payload["title"] = serde_json::json!(words.prose(8));
            payload["body"] = serde_json::json!(words.prose(80));
            payload["column"] = serde_json::json!(COLUMNS[index % COLUMNS.len()]);
            node.core.content = Some(payload.to_string());
            nodes.push(node);
        }
        let mut edges = Vec::new();
        if version == 0 {
            for index in 0..cards * comments {
                let card = format!("generated-{:06}", index % cards);
                let mut node = comment_row.clone();
                node.core.id = NodeIdBuilder::new(&artifact)
                    .segment("comment")
                    .segment(format!("generated-{index:08}"))
                    .build();
                node.version = SnapshotWindow::open(at);
                let mut payload: serde_json::Value =
                    serde_json::from_str(comment_row.core.content.as_deref().expect("template"))
                        .expect("json");
                payload["uuid"] =
                    serde_json::json!(format!("00000000-0000-4000-9000-{index:012x}"));
                payload["body"] = serde_json::json!(words.prose(60));
                node.core.content = Some(payload.to_string());
                edges.push(Edge {
                    from: node.core.id.clone(),
                    to: NodeIdBuilder::new(&artifact)
                        .segment("card")
                        .segment(card)
                        .build(),
                    edge_family: EdgeFamily::DependsOn,
                    relation_kind: Some(WorkEdgeKind::On.as_str().into()),
                    scope: scope.clone(),
                    algo_provenance: "fixture".into(),
                    confidence: 1.0,
                    confidence_tier: ConfidenceTier::Extracted,
                    veracity: None,
                    version: SnapshotWindow::open(at),
                    span: None,
                });
                nodes.push(node);
            }
        }
        work.storage()
            .apply(ChangeSet {
                scope: scope.clone(),
                nodes,
                edges,
                evict_file_paths: Vec::new(),
            })
            .await
            .expect("bulk version");
    }
    // A real write above every generated one, so the search pins past them.
    work.create_card(new_card("last"), &declared)
        .await
        .expect("last card");
    let (all, open): (i64, i64) = rusqlite::Connection::open(path.as_std_path())
        .expect("raw")
        .query_row(
            &format!(
                "SELECT count(*), count(*) FILTER (WHERE {open}) FROM nodes \
             WHERE kind = 'work.card'",
                open = open_sql("")
            ),
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("count");
    eprintln!("board_search_word_cost format={format:?} card_rows={all} open_card_rows={open}");
    Generated {
        _dir: dir,
        path,
        work,
    }
}

fn keyword(text: &str) -> BoardSearch {
    BoardSearch {
        query: Some(BoardQuery::Keyword(text.to_owned())),
        limit: NonZeroUsize::new(8),
        ..BoardSearch::default()
    }
}

/// VM steps, wall time and the search's own counts of one keyword search.
async fn measured(board: &Generated, text: &str) -> (u64, u128, String) {
    let steps = SearchSteps::default();
    let before = board.work.reader_vm_step_count().expect("real adapter");
    let started = Instant::now();
    let page = board
        .work
        .search_board_timed(&keyword(text), None, None, &steps)
        .await
        .expect("search");
    let took = started.elapsed().as_millis();
    let vm = board.work.reader_vm_step_count().expect("real adapter") - before;
    let line = format!(
        "matched={:?} hits_read={} rows_read={} steps: {steps}",
        page.matched, page.report.keyword_hits_read, page.report.board_rows_read
    );
    (vm, took, line)
}

/// The words the narrow search sends the index for `text` typed whole: each
/// word once, in order.
fn sent(text: &str) -> String {
    let words: std::collections::BTreeSet<String> =
        text.split_whitespace().map(str::to_lowercase).collect();
    words.into_iter().collect::<Vec<_>>().join(" ")
}

/// VM steps and wall time of the keyword index match alone, as the search
/// sends it.
async fn index_alone(board: &Generated, text: &str) -> (u64, u128, usize) {
    let at = board.work.high_water().await.expect("pin");
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact"));
    let before = board.work.reader_vm_step_count().expect("real adapter");
    let started = Instant::now();
    let page = board
        .work
        .storage()
        .search(SearchQuery {
            query: sent(text),
            scope: Some(scope),
            snapshot: Some(SnapshotPredicate::At(at)),
            page_rows: Some(std::num::NonZeroU32::MAX),
            ..SearchQuery::default()
        })
        .await
        .expect("index");
    let took = started.elapsed().as_millis();
    let vm = board.work.reader_vm_step_count().expect("real adapter") - before;
    (vm, took, page.items.len())
}

/// The query with the board's own words first and the common words last.
const RARE_FIRST: &str =
    "repository worktrees snapshot several branch builds main id which with the of a on of a";

/// Prints what each query length costs on `format` with `versions` per
/// card, the words whole: the whole search, and the index match alone.
async fn print_costs(format: BoardFormat, versions: usize) {
    let started = Instant::now();
    let board = generated(format, CARDS, versions, COMMENTS_PER_CARD).await;
    let bytes = std::fs::metadata(board.path.as_std_path())
        .expect("size")
        .len();
    eprintln!(
        "board_search_word_cost format={format:?} versions={versions} generated in {:?}, {bytes} bytes",
        started.elapsed()
    );
    for (order, query) in [("common_first", QUERY), ("rare_first", RARE_FIRST)] {
        for count in [1, 2, 4, 8, 16] {
            let mut text = query.split(' ').take(count).collect::<Vec<_>>().join(" ");
            text.push(' ');
            let (vm, ms, line) = measured(&board, &text).await;
            let (ivm, ims, ihits) = index_alone(&board, &text).await;
            eprintln!(
                "board_search_word_cost format={format:?} versions={versions} order={order} \
                 words={count} vm_steps={vm} ms={ms} index_vm_steps={ivm} index_ms={ims} \
                 index_hits={ihits} {line}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measure, run by hand: it prints and judges nothing"]
async fn board_search_word_cost_legacy_one_version() {
    print_costs(BoardFormat::Legacy, 1).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measure, run by hand: it prints and judges nothing"]
async fn board_search_word_cost_legacy_twenty_versions() {
    print_costs(BoardFormat::Legacy, 20).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measure, run by hand: it prints and judges nothing"]
async fn board_search_word_cost_compact_twenty_versions() {
    print_costs(BoardFormat::Compact, 20).await;
}

/// Cards on the board the page tests generate, each with this many comments.
const PAGE_CARDS: usize = 3_000;
const PAGE_COMMENTS: usize = 2;

/// The word only [`FEW`] cards hold.
const FEW_WORD: &str = "pelicanfew";
const FEW: usize = 3;

/// The most hits a paged search may read for each card up to its page's end,
/// and for each card that ties with the page's last card: the page's own
/// hits, the growing reads past them, and the rest of the threads of the
/// page's cards. A tie at the page's end is read whole, since the index
/// orders equal scores otherwise than the cards are ordered.
const HITS_PER_PAGE_CARD: usize = 16;

/// A search for `text` that returns `limit` cards a page, or every match.
fn asked(text: &str, every_word: bool, limit: Option<usize>) -> BoardSearch {
    BoardSearch {
        query: Some(BoardQuery::Keyword(text.to_owned())),
        every_word,
        limit: limit.and_then(NonZeroUsize::new),
        ..BoardSearch::default()
    }
}

/// Adds [`FEW`] cards that hold [`FEW_WORD`], the only ones on the board.
async fn add_few(work: &WorkGraph) {
    let declared = DeclaredColumns::new(COLUMNS).expect("columns");
    for index in 0..FEW {
        work.create_card(
            NewCard {
                key: format!("few-{index}"),
                author: writer(),
                title: format!("few {index}"),
                column: COLUMNS[0].to_owned(),
                body: format!("the {FEW_WORD} card"),
                to: Vec::new(),
            },
            &declared,
        )
        .await
        .expect("few card");
    }
}

/// Checks one paged search against the whole list the same search gives
/// with no limit: the same cards, in the same order, with the same scores
/// and reasons; an honest count; and, past the page's end, a read that
/// follows the page, not the hits: a read past the bound is returned, so
/// every case of the table is seen before the test fails.
fn same_page(
    name: &str,
    page: &BoardSearchPage,
    whole: &BoardSearchPage,
    offset: usize,
    limit: usize,
) -> Option<String> {
    let MatchCount::Exactly(total) = whole.matched else {
        panic!(
            "{name}: a search with no limit counts every match: {:?}",
            whole.matched
        );
    };
    let end = (offset + limit).min(total);
    let expected = &whole.cards[offset.min(total)..end];
    assert_eq!(
        page.cards, expected,
        "{name}: the page the whole list gives"
    );
    match page.matched {
        MatchCount::Exactly(n) => assert_eq!(n, total, "{name}"),
        MatchCount::AtLeast(n) => assert!(
            end < n && n <= total,
            "{name}: a floor past the page, within the whole count: {n} of {total}"
        ),
    }
    assert_eq!(page.truncated, end < total, "{name}");
    assert_eq!(page.next_cursor.is_some(), end < total, "{name}");
    if total <= offset + limit {
        assert_eq!(
            page.matched,
            MatchCount::Exactly(total),
            "{name}: fewer than a page is counted whole"
        );
    }
    let hits = page.report.keyword_hits_read;
    let all = whole.report.keyword_hits_read;
    let tied = page.cards.last().map_or(0, |last| {
        whole.cards.iter().filter(|c| c.score == last.score).count()
    });
    let matched = page.matched;
    let line = format!(
        "{name}: hits read {hits} of {all}, matched {matched:?} of {total}, \
         {tied} cards tied at the page's end"
    );
    eprintln!("{line}");
    let bound = HITS_PER_PAGE_CARD * (offset + limit + tied);
    (all > bound && hits > bound).then_some(line)
}

/// Every query of the table on one generated board of `format`, first page
/// and second, against the whole list.
async fn pages_match_the_whole_list(format: BoardFormat) {
    let board = generated(format, PAGE_CARDS, 1, PAGE_COMMENTS).await;
    add_few(&board.work).await;
    let limit = 8;
    let mut over = Vec::new();
    let cases: [(&str, &str, bool); 7] = [
        ("one word", "board ", false),
        ("two words", "repository snapshot ", false),
        (
            "a sentence",
            "the id of a repository with several worktrees which snapshot of main a branch builds on ",
            false,
        ),
        (
            "a sentence typed",
            "the id of a repository with several worktrees whi",
            false,
        ),
        ("every word", "branch builds main ", true),
        ("no hits", "zqxjv ", false),
        ("fewer than a page", "pelicanfew ", false),
    ];
    for (name, text, every_word) in cases {
        let name = format!("{format:?} {name}");
        let whole = board
            .work
            .search_board(&asked(text, every_word, None), None)
            .await
            .expect("whole list");
        let mut req = asked(text, every_word, Some(limit));
        let first = board
            .work
            .search_board(&req, None)
            .await
            .expect("first page");
        over.extend(same_page(
            &format!("{name} page 1"),
            &first,
            &whole,
            0,
            limit,
        ));
        let Some(next) = first.next_cursor.clone() else {
            continue;
        };
        req.after = Some(next);
        let second = board
            .work
            .search_board(&req, None)
            .await
            .expect("second page");
        over.extend(same_page(
            &format!("{name} page 2"),
            &second,
            &whole,
            limit,
            limit,
        ));
    }
    assert!(
        over.is_empty(),
        "the read follows the page, not the hits: {over:#?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paged_keyword_search_reads_by_its_page_and_gives_the_whole_lists_page_legacy() {
    pages_match_the_whole_list(BoardFormat::Legacy).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paged_keyword_search_reads_by_its_page_and_gives_the_whole_lists_page_compact() {
    pages_match_the_whole_list(BoardFormat::Compact).await;
}

/// The sentence the fault was measured with, on a board the size it was
/// measured on: about fifteen thousand hits, of which a page reads a few
/// times its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_sentence_on_the_measured_board_reads_by_its_page() {
    let board = generated(BoardFormat::Legacy, CARDS, 1, COMMENTS_PER_CARD).await;
    let text = format!("{QUERY} ");
    let (_, _, index_hits) = index_alone(&board, &text).await;
    assert!(
        index_hits > 10_000,
        "control: nearly every row is a hit: {index_hits}"
    );
    let whole = board
        .work
        .search_board(&asked(&text, false, None), None)
        .await
        .expect("whole list");
    let page = board
        .work
        .search_board(&asked(&text, false, Some(8)), None)
        .await
        .expect("page");
    let over = same_page("the measured sentence", &page, &whole, 0, 8);
    assert!(over.is_none(), "the read follows the page: {over:?}");
    // Typed with nothing after its last word, a query of several words reads
    // what it reads with a space after it: every word of it is whole.
    let rows = |text: &str| {
        let text = text.to_owned();
        let work = &board.work;
        async move {
            let steps = SearchSteps::default();
            let page = work
                .search_board_timed(&asked(&text, false, Some(8)), None, None, &steps)
                .await
                .expect("page");
            let read = (
                steps.rows().keyword,
                page.report.keyword_hits_read,
                page.report.board_rows_read,
            );
            (page.cards, read)
        }
    };
    assert_eq!(QUERY.split(' ').count(), 16, "control: sixteen words");
    let (typed_cards, typed) = rows(QUERY).await;
    let (ended_cards, ended) = rows(&text).await;
    assert_eq!(typed_cards, ended_cards, "the same page");
    assert_eq!(
        typed, ended,
        "keyword rows, hits and board rows read, typed and ended"
    );
}

// ------------------------------------------------------------------ mixed

const DIM: u32 = 16;
const FIXTURE_MODEL: &str = "fixture-bag-of-words";
const PROVIDER_REFUSES: &str = "providerrefusesthis";

/// The lowest threshold a cosine allows: every card with a vector ranks by
/// meaning, so the meaning part names many cards the keyword part has not
/// read yet.
const KEEP_ALL: f64 = -1.0;

/// The board model as an operator declares it, routed to `fixture`.
fn embedder(fixture: &BagOfWordsServer) -> BoardEmbedder {
    let mut declared = cascade();
    declared.push(
        Layer::defaults(&format!(
            "[models.embed_board]\nmodel = \"fx/{FIXTURE_MODEL}\"\nembedding_dim = {DIM}\n\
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

/// Mixed weights on the range the shipped corpus weights declare.
fn weights(keyword: f64, vector: f64) -> MixedWeights {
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

/// Stores the fixture's vector of every third card's text, as the board's
/// embed worker stores it: some cards rank by meaning alone, some by their
/// words alone, some by both. Returns how many it stored.
async fn store_card_vectors(board: &Generated, vectors: &BoardVectors) -> usize {
    let rows: Vec<Node> = board
        .work
        .storage()
        .nodes(NodeQuery::default())
        .try_collect()
        .await
        .expect("rows");
    let writes: Vec<EmbeddingWrite> = rows
        .iter()
        .filter(|row| WorkNodeKind::of_id(&row.core.id) == Some(WorkNodeKind::Card))
        .step_by(3)
        .map(|row| {
            let content: serde_json::Value =
                serde_json::from_str(row.core.content.as_deref().expect("content")).expect("json");
            let text = format!(
                "{}\n\n{}",
                content["title"].as_str().unwrap_or_default(),
                content["body"].as_str().unwrap_or_default()
            );
            EmbeddingWrite {
                node_id: row.core.id.clone(),
                facet: EmbeddingFacet::Content,
                expected_snapshot_start: row.version.snapshot_start,
                expected_content_fingerprint: row.core.content_fingerprint(),
                outcome: EmbeddingOutcome::Embedded(bag_of_words_vector(&text, DIM as usize)),
            }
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
    .expect("the cards' vectors");
    stored
}

/// The key of the card [`add_meaning_only`] adds.
const MEANING_ONLY: &str = "meaning-only";

/// The mixed case whose first page holds [`MEANING_ONLY`].
const MEANING_FIRST: &str = "a sentence, meaning first";

/// Adds a card that holds no word of `text` and whose stored vector is
/// `text`'s own: the meaning part ranks it first, the keyword part never.
async fn add_meaning_only(board: &Generated, vectors: &BoardVectors, text: &str) {
    let declared = DeclaredColumns::new(COLUMNS).expect("columns");
    let card = board
        .work
        .create_card(
            NewCard {
                key: MEANING_ONLY.to_owned(),
                author: writer(),
                title: "zorblat".to_owned(),
                column: COLUMNS[0].to_owned(),
                body: "quimble frobnozzle".to_owned(),
                to: Vec::new(),
            },
            &declared,
        )
        .await
        .expect("meaning-only card");
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact"));
    let row = board
        .work
        .storage()
        .get_node(&scope, &card.id)
        .await
        .expect("its row");
    hylla_search::vector::apply_embedding_outcomes(
        vectors.graph().storage().as_ref(),
        &scope,
        vec![EmbeddingWrite {
            node_id: row.core.id.clone(),
            facet: EmbeddingFacet::Content,
            expected_snapshot_start: row.version.snapshot_start,
            expected_content_fingerprint: row.core.content_fingerprint(),
            outcome: EmbeddingOutcome::Embedded(bag_of_words_vector(text, DIM as usize)),
        }],
    )
    .await
    .expect("its vector");
}

/// One mixed case: its name, the text, every word, the weights (keyword,
/// meaning), and whether its page must read the rows of fewer than half its
/// hits.
type MixedCase = (&'static str, &'static str, bool, (f64, f64), bool);

/// A mixed search for `text` that returns `limit` cards a page, or every
/// match.
fn mixed(text: &str, every_word: bool, limit: Option<usize>, by: (f64, f64)) -> BoardSearch {
    BoardSearch {
        query: Some(BoardQuery::Mixed {
            text: text.to_owned(),
            weights: weights(by.0, by.1),
        }),
        every_word,
        limit: limit.and_then(NonZeroUsize::new),
        ..BoardSearch::default()
    }
}

/// Every query of the table on one generated board of `format`, searched
/// by words and meaning together, first page and second, against the whole
/// list; and a sentence's page reads the rows of fewer than half its hits.
async fn mixed_pages_match_the_whole_list(format: BoardFormat) {
    let board = generated(format, PAGE_CARDS, 1, PAGE_COMMENTS).await;
    add_few(&board.work).await;
    let fixture = spawn_bag_of_words_embeddings_server(DIM as usize, None, PROVIDER_REFUSES);
    let vectors = BoardVectors::open(&board.work, &cascade(), embedder(&fixture), KEEP_ALL)
        .await
        .expect("vectors");
    assert!(
        store_card_vectors(&board, &vectors).await > PAGE_CARDS / 4,
        "control: many cards rank by meaning"
    );
    let limit = 8;
    let sentence =
        "the id of a repository with several worktrees which snapshot of main a branch builds on ";
    add_meaning_only(&board, &vectors, sentence).await;
    let cases: [MixedCase; 8] = [
        ("one word", "board ", false, (0.4, 0.6), false),
        ("a sentence", sentence, false, (0.4, 0.6), true),
        // A card only its meaning finds holds a place on the first page; its
        // hits are read by its thread, not by reading every hit.
        (MEANING_FIRST, sentence, false, (0.1, 0.9), true),
        ("a sentence, words first", sentence, false, (0.9, 0.1), true),
        // Typed with nothing after its last word, a query of several words
        // reads every word whole.
        (
            "a sentence typed",
            "the id of a repository with several worktrees whi",
            false,
            (0.4, 0.6),
            false,
        ),
        // With every word, a mixed page reads every hit whole.
        ("every word", "branch builds main ", true, (0.4, 0.6), false),
        ("no keyword hits", "zqxjv ", false, (0.4, 0.6), false),
        (
            "fewer keyword hits than a page",
            "pelicanfew ",
            false,
            (0.5, 0.5),
            false,
        ),
    ];
    let mut dear = Vec::new();
    for (name, text, every_word, by, saves) in cases {
        let name = format!("{format:?} mixed {name}");
        let whole = board
            .work
            .search_board(&mixed(text, every_word, None, by), Some(&vectors))
            .await
            .expect("whole list");
        let mut req = mixed(text, every_word, Some(limit), by);
        let steps = SearchSteps::default();
        let first = board
            .work
            .search_board_timed(&req, Some(&vectors), None, &steps)
            .await
            .expect("first page");
        if name.ends_with(MEANING_FIRST) {
            assert!(
                whole
                    .cards
                    .iter()
                    .take(limit)
                    .any(|card| card.key == MEANING_ONLY),
                "control: the card only its meaning finds is on the first page"
            );
        }
        // The index lists every hit for a mixed page at once; the page takes
        // them best first and stops once no hit left can change it, so the
        // bound on hits read is not the measure: the rows the keyword part
        // reads are, a row or two for each hit taken.
        let _ = same_page(&format!("{name} page 1"), &first, &whole, 0, limit);
        let (rows, hits) = (steps.rows().keyword, whole.report.keyword_hits_read);
        eprintln!("{name} page 1: keyword rows {rows} for {hits} hits");
        if saves && rows * 2 >= hits {
            dear.push(format!("{name}: keyword rows {rows} for {hits} hits"));
        }
        let Some(next) = first.next_cursor.clone() else {
            continue;
        };
        req.after = Some(next);
        let second = board
            .work
            .search_board(&req, Some(&vectors))
            .await
            .expect("second page");
        let _ = same_page(&format!("{name} page 2"), &second, &whole, limit, limit);
    }
    assert!(
        dear.is_empty(),
        "a sentence's page reads the rows of fewer than half its hits: {dear:#?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paged_mixed_search_reads_by_its_page_and_gives_the_whole_lists_page_legacy() {
    mixed_pages_match_the_whole_list(BoardFormat::Legacy).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paged_mixed_search_reads_by_its_page_and_gives_the_whole_lists_page_compact() {
    mixed_pages_match_the_whole_list(BoardFormat::Compact).await;
}

/// Prints what one mixed search costs on the measured board of `format`:
/// its wall time, hits read and steps, three times each.
async fn print_mixed_costs(format: BoardFormat) {
    let board = generated(format, CARDS, 1, COMMENTS_PER_CARD).await;
    let fixture = spawn_bag_of_words_embeddings_server(DIM as usize, None, PROVIDER_REFUSES);
    let vectors = BoardVectors::open(&board.work, &cascade(), embedder(&fixture), KEEP_ALL)
        .await
        .expect("vectors");
    store_card_vectors(&board, &vectors).await;
    let text = format!("{QUERY} ");
    for (name, every_word, by) in [
        ("sentence", false, (0.4, 0.6)),
        ("sentence_words_first", false, (0.9, 0.1)),
        ("sentence_every_word", true, (0.4, 0.6)),
    ] {
        for run in 0..3 {
            let steps = SearchSteps::default();
            let started = Instant::now();
            let page = board
                .work
                .search_board_timed(
                    &mixed(&text, every_word, Some(8), by),
                    Some(&vectors),
                    None,
                    &steps,
                )
                .await
                .expect("search");
            eprintln!(
                "board_search_mixed_cost format={format:?} case={name} run={run} ms={} \
                 matched={:?} hits_read={} steps: {steps}",
                started.elapsed().as_millis(),
                page.matched,
                page.report.keyword_hits_read
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measure, run by hand: it prints and judges nothing"]
async fn board_search_mixed_cost_legacy() {
    print_mixed_costs(BoardFormat::Legacy).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measure, run by hand: it prints and judges nothing"]
async fn board_search_mixed_cost_compact() {
    print_mixed_costs(BoardFormat::Compact).await;
}

/// A store may return an unbounded keyword read in pages: a mixed page
/// lists every page of hits, so it gives the whole list's page. The meaning
/// part reads the board's file, not the capped store.
#[tokio::test(flavor = "multi_thread")]
async fn a_mixed_page_lists_every_page_of_hits_a_store_returns() {
    let board = generated(BoardFormat::Compact, 200, 1, 1).await;
    let capped = WorkGraph::from_storage(std::sync::Arc::new(
        super::board_search_compact::CloseBeforeSearch::capped(
            std::sync::Arc::clone(board.work.storage()),
            std::num::NonZeroU32::new(7).expect("not zero"),
        ),
    ))
    .await
    .expect("capped graph");
    let fixture = spawn_bag_of_words_embeddings_server(DIM as usize, None, PROVIDER_REFUSES);
    let vectors = BoardVectors::open(&board.work, &cascade(), embedder(&fixture), KEEP_ALL)
        .await
        .expect("vectors");
    store_card_vectors(&board, &vectors).await;
    let text = "repository snapshot ";
    let whole = board
        .work
        .search_board(&mixed(text, false, None, (0.4, 0.6)), Some(&vectors))
        .await
        .expect("whole list");
    assert!(
        whole.report.keyword_hits_read > 7 * 3,
        "control: the hits span several pages: {}",
        whole.report.keyword_hits_read
    );
    let page = capped
        .search_board(&mixed(text, false, Some(8), (0.4, 0.6)), Some(&vectors))
        .await
        .expect("page");
    let _ = same_page("paged hits", &page, &whole, 0, 8);
}

/// Prints what a mixed page costs on a board of a few thousand hits whose
/// first page holds a card only its meaning finds, beside the whole list.
async fn print_meaning_only_costs(format: BoardFormat) {
    let board = generated(format, PAGE_CARDS, 1, PAGE_COMMENTS).await;
    let fixture = spawn_bag_of_words_embeddings_server(DIM as usize, None, PROVIDER_REFUSES);
    let vectors = BoardVectors::open(&board.work, &cascade(), embedder(&fixture), KEEP_ALL)
        .await
        .expect("vectors");
    store_card_vectors(&board, &vectors).await;
    let text = format!("{QUERY} ");
    add_meaning_only(&board, &vectors, &text).await;
    for (name, limit) in [("page", Some(8)), ("whole", None)] {
        for run in 0..3 {
            let steps = SearchSteps::default();
            let started = Instant::now();
            let page = board
                .work
                .search_board_timed(
                    &mixed(&text, false, limit, (0.1, 0.9)),
                    Some(&vectors),
                    None,
                    &steps,
                )
                .await
                .expect("search");
            let first = page
                .cards
                .iter()
                .take(8)
                .any(|card| card.key == MEANING_ONLY);
            eprintln!(
                "board_search_meaning_only_cost format={format:?} case={name} run={run} ms={} \
                 on_first_page={first} matched={:?} hits_read={} keyword_rows={} steps: {steps}",
                started.elapsed().as_millis(),
                page.matched,
                page.report.keyword_hits_read,
                steps.rows().keyword
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measure, run by hand: it prints and judges nothing"]
async fn board_search_meaning_only_cost_legacy() {
    print_meaning_only_costs(BoardFormat::Legacy).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measure, run by hand: it prints and judges nothing"]
async fn board_search_meaning_only_cost_compact() {
    print_meaning_only_costs(BoardFormat::Compact).await;
}

/// One case of a store whose cursors may misbehave: its name, the most hits
/// a read returns, the cursor fault, whether it searches by meaning too, the
/// page's limit, and what the search ends in.
type CursorCase = (
    &'static str,
    Option<std::num::NonZeroU32>,
    super::board_search_compact::CursorFault,
    bool,
    Option<usize>,
    Ends,
);

/// What a paged search through a store whose cursors misbehave ends in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ends {
    /// The whole list's page; `fell_back` when the walk gave up.
    Page { fell_back: bool },
    /// An error: no short list.
    Refused,
}

/// A store whose keyword cursor names a page already read never makes a
/// search page forever or return a short list: a page's walk stops and the
/// search reads every hit instead, and says so; a read of every hit that
/// cannot go on fails.
#[tokio::test(flavor = "multi_thread")]
async fn a_keyword_cursor_that_repeats_ends_the_paging_and_never_a_short_list() {
    use super::board_search_compact::{CloseBeforeSearch, CursorFault};
    let board = generated(BoardFormat::Compact, 200, 1, 1).await;
    let fixture = spawn_bag_of_words_embeddings_server(DIM as usize, None, PROVIDER_REFUSES);
    let vectors = BoardVectors::open(&board.work, &cascade(), embedder(&fixture), KEEP_ALL)
        .await
        .expect("vectors");
    store_card_vectors(&board, &vectors).await;
    let text = "repository snapshot ";
    let seven = std::num::NonZeroU32::new(7);
    // A cycle shows only from the third read, so its walk reads by twos.
    let two = std::num::NonZeroU32::new(2);
    let by = (0.4, 0.6);
    let cases: [CursorCase; 7] = [
        (
            "keyword, honest",
            seven,
            CursorFault::Honest,
            false,
            Some(8),
            Ends::Page { fell_back: false },
        ),
        (
            "keyword, repeats the cursor sent",
            seven,
            CursorFault::RepeatsSent,
            false,
            Some(8),
            Ends::Page { fell_back: true },
        ),
        (
            "keyword, cycles to the first cursor",
            two,
            CursorFault::RepeatsFirst,
            false,
            Some(8),
            Ends::Page { fell_back: true },
        ),
        (
            "mixed, honest, paged by seven",
            seven,
            CursorFault::Honest,
            true,
            Some(8),
            Ends::Page { fell_back: false },
        ),
        (
            "mixed, repeats, paged by seven",
            seven,
            CursorFault::RepeatsSent,
            true,
            Some(8),
            Ends::Refused,
        ),
        (
            "whole list, repeats, paged by seven",
            seven,
            CursorFault::RepeatsSent,
            false,
            None,
            Ends::Refused,
        ),
        (
            "whole list, cycles, paged by seven",
            seven,
            CursorFault::RepeatsFirst,
            false,
            None,
            Ends::Refused,
        ),
    ];
    for (name, cap, fault, by_meaning, limit, ends) in cases {
        let req = if by_meaning {
            mixed(text, false, limit, by)
        } else {
            asked(text, false, limit)
        };
        let whole_req = BoardSearch {
            limit: None,
            ..req.clone()
        };
        let whole = board
            .work
            .search_board(&whole_req, Some(&vectors))
            .await
            .expect("whole list");
        // A keyword page's walk reads by pages of its cap; its fallback reads
        // every hit in one page.
        let inner = std::sync::Arc::clone(board.work.storage());
        let store = std::sync::Arc::new(match (by_meaning, limit, cap) {
            (false, Some(_), Some(cap)) => CloseBeforeSearch::paging_bounded(inner, cap, fault),
            _ => CloseBeforeSearch::paging(inner, cap, fault),
        });
        let faulty = WorkGraph::from_storage(store.clone()).await.expect("graph");
        let got = faulty.search_board(&req, Some(&vectors)).await;
        if fault != CursorFault::Honest {
            assert!(store.repeated(), "{name}: control: a cursor repeated");
        }
        match (ends, got) {
            (Ends::Page { fell_back }, Ok(page)) => {
                let _ = same_page(name, &page, &whole, 0, limit.unwrap_or(usize::MAX));
                assert_eq!(page.report.narrow_fell_back, fell_back, "{name}: says so");
            }
            (Ends::Refused, Err(error)) => assert!(
                matches!(error, WorkError::KeywordCursorRepeats),
                "{name}: {error}"
            ),
            (ends, got) => panic!(
                "{name}: wanted {ends:?}, got {:?}",
                got.map(|p| p.cards.len())
            ),
        }
    }
}
