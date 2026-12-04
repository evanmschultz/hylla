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
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, NodeIdBuilder, Scope, SearchQuery,
    Snapshot, SnapshotPredicate, SnapshotWindow,
};
use hylla_test_support::board_format::{BoardFormat, prepare_board_file};
use hylla_test_support::rows::open_sql;
use hylla_work::{
    Author, BoardQuery, BoardSearch, BoardSearchPage, DeclaredColumns, MatchCount, NewCard,
    NewWorkNode, SearchSteps, WorkEdgeKind, WorkGraph, WorkNodeKind,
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
