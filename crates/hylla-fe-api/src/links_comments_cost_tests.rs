//! What comments searched across the board cost on boards of 500 and about
//! 4,400 cards, on both board-file formats: database steps, payload rows and
//! time, printed by a measurement run by hand:
//! `cargo nextest run -p hylla-fe-api --all-features comments_cost --run-ignored only --no-capture`.
//! Step budgets on boards of 700, 500 and 50 cards run in the normal suite.
//!
//! The board is written through the real calls once, for one card and one
//! comment, and every other row is a copy of those rows written in large
//! batches through the storage adapter, so a board of this size seeds in
//! seconds.

use std::time::Instant;

use hylla_model::{ChangeSet, Edge, EdgeQuery, Node, NodeId, Scope, Snapshot, SnapshotWindow};
use hylla_settings::SettingsDb;
use hylla_storage::Storage;
use hylla_storage_sqlite::{SqliteStorage, StoreRole};
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_work::{Author, EntryMeta, ItemLinks, NewWorkNode, WorkGraph, WorkNodeKind};

use super::*;
use crate::card_write::card_create;
use crate::dto::CardCreateRequest;

/// Comments on each card: 35,200 on 4,400 cards.
const PER_CARD: usize = 8;
/// The columns, the last private; a card's column is its number's place.
const COLUMNS: [&str; 5] = ["todo", "doing", "review", "done", "ideas"];
/// Rows written in one batch.
const BATCH: usize = 6_000;

struct Seeded {
    _dir: tempfile::TempDir,
    work: WorkGraph,
    settings: SettingsDb,
}

fn scope() -> Scope {
    Scope::Artifact(hylla_model::ArtifactRef::new("hylla.work", "main").expect("artifact"))
}

/// A uuid-shaped version id for seeded row `n`.
fn uuid(n: usize) -> String {
    format!("1{:07x}-1000-4000-8000-1{:011x}", n & 0x0fff_ffff, n)
}

/// What comment `n` on card `card` says: every comment holds `plan` and
/// `the`, and every other one `that`; in three comments of eight `plan` also
/// begins a later line, in one of those after a tab; one comment holds
/// `zymurgy`, at the start of a line; one holds `hatch`, at the start of a
/// line, and one `hello`, after a space; every comment on a private card holds
/// `hidden` at the start of a line, and three on public cards do. No comment
/// holds a word that begins `au` or `bo`, and only those two hold a word that
/// begins `he` or `hat`: on the old format the index finds `the` and `that`
/// for those.
fn body(card: usize, n: usize, rare: (usize, usize)) -> String {
    let mut text = format!("the plan for card {card} moves on, step {n}");
    if n.is_multiple_of(2) {
        text.push_str(" and that is that");
    }
    match n % 8 {
        1 | 5 => text.push_str("\nPlan b is ready"),
        3 => text.push_str("\n\tplan c, indented"),
        _ => {}
    }
    if (card, n) == rare {
        text.push_str("\nzymurgy is the rare word");
    }
    if (card, n) == (rare.0, rare.1 + 1) {
        text.push_str("\nhatch opens");
    }
    if (card, n) == (rare.0, rare.1 + 2) {
        text.push_str(", so we say hello");
    }
    if COLUMNS[card % COLUMNS.len()] == "ideas" || (card < 15 && card.is_multiple_of(5) && n == 0) {
        text.push_str("\nhidden words follow");
    }
    text
}

async fn land(store: &SqliteStorage, nodes: Vec<Node>, edges: Vec<Edge>) {
    let high = store.high_water(&scope()).await.expect("high water");
    let at = Snapshot::committed(high.band() + 1).expect("committed");
    let open = SnapshotWindow::open(at);
    let nodes = nodes
        .into_iter()
        .map(|mut n| {
            n.version = open;
            n
        })
        .collect();
    let edges = edges
        .into_iter()
        .map(|mut e| {
            e.version = open;
            e
        })
        .collect();
    store
        .apply_forward(ChangeSet {
            scope: scope(),
            evict_file_paths: Vec::new(),
            nodes,
            edges,
        })
        .await
        .expect("batch lands");
}

/// `node` with its JSON content changed by `edit`.
fn copied(node: &Node, id: NodeId, name: &str, edit: impl FnOnce(&mut serde_json::Value)) -> Node {
    let mut node = node.clone();
    let mut content: serde_json::Value =
        serde_json::from_str(node.core.content.as_deref().expect("content")).expect("json");
    edit(&mut content);
    node.core.content = Some(content.to_string());
    node.core.id = id;
    node.core.name = name.into();
    node
}

/// The rows every seeded row copies: a card, a comment on it and its `on`
/// edge, written through the real calls; and a second handle on the file.
struct Templates {
    store: SqliteStorage,
    card: Node,
    comment: Node,
    on: Edge,
}

/// The settings every seeded board reads: its columns, the last private.
async fn settings() -> SettingsDb {
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    for (i, column) in COLUMNS.iter().enumerate() {
        settings
            .vocab_column_declare(column, 1000 + i as i64)
            .await
            .expect("column");
    }
    settings
        .board_column_set_private("ideas", true)
        .await
        .expect("private");
    settings
        .board_identity_bind("planner", "0b7a4e9e-3a52-4c5e-9d0e-6f1a2b3c4d5e")
        .await
        .expect("planner");
    settings
}

async fn templates(work: &WorkGraph, settings: &SettingsDb, path: &camino::Utf8Path) -> Templates {
    let person = Author::new("developer").expect("author");
    let template = card_create(
        work,
        settings,
        &person,
        CardCreateRequest {
            key: "template".to_owned(),
            title: "Template".to_owned(),
            body: String::new(),
            column: "todo".to_owned(),
            to: Some(vec!["planner".to_owned()]),
            attachments: Vec::new(),
            links: Vec::new(),
        },
    )
    .await
    .expect("template card")
    .card_id;
    let template = crate::parse_node_id(&template).expect("id");
    let (comment, _) = work
        .entry_with_links(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "template-c".to_owned(),
                author: person.clone(),
                body: "template".to_owned(),
                to: Vec::new(),
            },
            &template,
            Vec::new(),
            EntryMeta::default(),
            ItemLinks::none(),
        )
        .await
        .expect("template comment");
    let store = SqliteStorage::open_local_as(path.as_std_path(), StoreRole::Work)
        .await
        .expect("second handle");
    store.load_board_format().await.expect("format");
    let at = store.high_water(&scope()).await.expect("pin");
    let rows: Vec<Node> = futures::TryStreamExt::try_collect(Storage::nodes_by_ids_at(
        &store,
        &scope(),
        &[template.clone(), comment.id.clone()],
        at,
    ))
    .await
    .expect("templates");
    let row = |id: &NodeId| rows.iter().find(|n| n.core.id == *id).cloned();
    let (card, comment_row) = (row(&template).expect("card row"), row(&comment.id));
    let on: Vec<Edge> = futures::TryStreamExt::try_collect(Storage::edges(
        &store,
        EdgeQuery {
            scope: Some(scope()),
            from: Some(comment.id.clone()),
            ..EdgeQuery::default()
        },
    ))
    .await
    .expect("edge");
    Templates {
        store,
        card,
        comment: comment_row.expect("comment row"),
        on: on.into_iter().next().expect("on edge"),
    }
}

/// A board of `cards` cards with `per_card` comments on each, a card's column
/// its number's place in [`COLUMNS`].
async fn seed(cards: usize, per_card: usize, format: BoardFormat) -> (Seeded, (usize, usize)) {
    seed_in(cards, per_card, format, |card| {
        COLUMNS[card % COLUMNS.len()]
    })
    .await
}

/// A board of `cards` cards with `per_card` comments on each, card `n` in the
/// column `column_of(n)`. What a comment says still goes by its card's
/// number, as [`body`] has it.
async fn seed_in(
    cards: usize,
    per_card: usize,
    format: BoardFormat,
    column_of: impl Fn(usize) -> &'static str,
) -> (Seeded, (usize, usize)) {
    let dir = tempfile::tempdir().expect("dir");
    let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
    prepare_board_file(path.as_std_path(), format).expect("board file");
    let mut cascade = hylla_config::Cascade::new();
    for defaults in [
        hylla_config::STORAGE_WRITE_DEFAULTS_TOML,
        hylla_config::WORK_LIMITS_DEFAULTS_TOML,
    ] {
        cascade.push(hylla_config::Layer::defaults(defaults).expect("defaults"));
    }
    let work = WorkGraph::open_at(&path, &cascade).await.expect("work");
    let settings = settings().await;
    let Templates {
        store,
        card: card_row,
        comment: comment_row,
        on,
    } = templates(&work, &settings, &path).await;
    let (card_row, comment_row) = (&card_row, &comment_row);

    let rare = (cards / 2 / COLUMNS.len() * COLUMNS.len() + 1, 3);
    let (mut nodes, mut edges) = (Vec::new(), Vec::new());
    let mut ordinal = 0;
    for card in 0..cards {
        let key = format!("seed-{card:05}");
        let card_id = work.id_for(WorkNodeKind::Card, &key).expect("id");
        ordinal += 1;
        nodes.push(copied(card_row, card_id.clone(), &key, |c| {
            c["title"] = serde_json::json!(format!("Seeded card {card}"));
            c["column"] = serde_json::json!(column_of(card));
            c["uuid"] = serde_json::json!(uuid(ordinal));
        }));
        for n in 0..per_card {
            let key = format!("seed-{card:05}-{n}");
            let id = work.id_for(WorkNodeKind::Comment, &key).expect("id");
            ordinal += 1;
            let text = body(card, n, rare);
            nodes.push(copied(comment_row, id.clone(), &key, |c| {
                c["body"] = serde_json::json!(text);
                c["uuid"] = serde_json::json!(uuid(ordinal));
            }));
            let mut edge = on.clone();
            edge.from = id;
            edge.to = card_id.clone();
            edges.push(edge);
        }
        if nodes.len() + edges.len() >= BATCH {
            land(
                &store,
                std::mem::take(&mut nodes),
                std::mem::take(&mut edges),
            )
            .await;
        }
    }
    land(&store, nodes, edges).await;
    (
        Seeded {
            _dir: dir,
            work,
            settings,
        },
        rare,
    )
}

/// One measured ask: the page's items and whether `next` is set, or the
/// refusal of a cursor past the last match; then steps, rows, ms. The steps
/// are what the store's counter added: a read that the store runs again
/// after contention counts both tries, so a budget holds on a board no
/// other writer touches, as these are.
type Measured = (Result<(usize, bool), String>, u64, u64, f64);

async fn measure(board: &Seeded, request: LinkCandidatesRequest) -> Measured {
    let work = &board.work;
    // A first ask warms the statement cache, as the picker asks letter by letter.
    let _warm = link_candidates(work, &board.settings, request.clone()).await;
    let steps = work.reader_vm_step_count().expect("real adapter");
    let rows = work.reader_payload_row_count().expect("real adapter");
    let started = Instant::now();
    let page = link_candidates(work, &board.settings, request).await;
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    let page = match page {
        Ok(page) => Ok((page.items.len(), page.next.is_some())),
        Err(err @ LinksError::BadCursor { .. }) => Err(err.to_string()),
        Err(err) => panic!("page: {err}"),
    };
    (
        page,
        work.reader_vm_step_count().expect("real adapter") - steps,
        work.reader_payload_row_count().expect("real adapter") - rows,
        ms,
    )
}

fn ask(query: &str) -> LinkCandidatesRequest {
    LinkCandidatesRequest {
        mode: LinkMode::Comment,
        in_card: None,
        card_id: None,
        column: None,
        in_column: None,
        archived: false,
        query: query.to_owned(),
        cursor: None,
        limit: 50,
    }
}

/// The steps of one search for `hidden` on 500 cards and 4,000 comments, whose
/// 803 hits are all but three on private cards: one ranking names every hit,
/// the walk seeks the card of each one, and drops the private ones unread. A
/// read that grows past that walk, such as one row read for each hit dropped,
/// fails here, and so does a second ranking of the hits. Each bound is the
/// measured steps times 1.25, rounded up to the hundred: Legacy 143,764,
/// Compact 102,628. The board is 500 cards because one of 4,400 seeds in
/// about 15 s a format, too slow for the normal suite; the measurement below
/// has it.
const WEAK_CASE_STEPS: [(BoardFormat, u64); 2] = [
    (BoardFormat::Legacy, 179_800),
    (BoardFormat::Compact, 128_300),
];

/// The steps of the first page of 50 for `plan ` on the same board, a word
/// every comment holds: one ranking of all 4,000 hits, and one card seek for
/// each hit walked until the page and one entry more are found. The bound
/// leaves room above the measured steps: Legacy 277,453, Compact 148,388.
const COMMON_WORD_STEPS: [(BoardFormat, u64); 2] = [
    (BoardFormat::Legacy, 358_700),
    (BoardFormat::Compact, 192_800),
];

/// As [`COMMON_WORD_STEPS`], for the fifth page: the walk needs 251 hits, and
/// finds them in the same one ranking, one card seek for each. The bound
/// leaves room above the measured steps: Legacy 302,053, Compact 163,188.
const COMMON_WORD_PAGE_5_STEPS: [(BoardFormat, u64); 2] = [
    (BoardFormat::Legacy, 375_200),
    (BoardFormat::Compact, 202_000),
];

/// The steps of the first page for `au` on the same board: no comment holds
/// a word it begins, but every Legacy row holds the key `author`, so the
/// Legacy index names all 4,000 comments. The statement drops each by its own
/// text, so this is one ranking that returns nothing and reads no row after
/// it. The bound leaves room above the measured steps: Legacy 159,197,
/// Compact 18,119.
const KEY_BEGINNING_STEPS: [(BoardFormat, u64); 2] = [
    (BoardFormat::Legacy, 199_100),
    (BoardFormat::Compact, 22_700),
];

/// The steps of the first page for `he` on the same board: one comment holds
/// `hello`, and every comment `the`, which the Legacy index finds for it. The
/// statement keeps only the row that holds `he` at a word's start, so this is
/// one ranking of every `the` that returns one row, and one card seek for
/// it. The bound leaves room above the measured steps: Legacy 235,314,
/// Compact 18,320.
const COMMON_WORD_INSIDE_HE_STEPS: [(BoardFormat, u64); 2] = [
    (BoardFormat::Legacy, 269_200),
    (BoardFormat::Compact, 23_000),
];

/// As [`COMMON_WORD_INSIDE_HE_STEPS`], for `hat`: one comment holds `hatch`,
/// and every other one `that`. The bound leaves room above the measured
/// steps: Legacy 131,324, Compact 18,320.
const COMMON_WORD_INSIDE_HAT_STEPS: [(BoardFormat, u64); 2] = [
    (BoardFormat::Legacy, 151_700),
    (BoardFormat::Compact, 23_000),
];

/// The steps of the first page of 50 for `plan ` on 50 cards with 80
/// comments each, ten times the comments per card of the board above and
/// the same 4,000 in all. The bound leaves room above the measured steps:
/// Legacy 253,153, Compact 132,188.
const DENSE_COMMON_WORD_STEPS: [(BoardFormat, u64); 2] = [
    (BoardFormat::Legacy, 328_400),
    (BoardFormat::Compact, 172_600),
];

/// The budget of `format` in `budgets`.
fn budget_of(budgets: [(BoardFormat, u64); 2], format: BoardFormat) -> u64 {
    budgets
        .into_iter()
        .find(|(f, _)| *f == format)
        .map(|(_, b)| b)
        .expect("a budget for each format")
}

/// Asks `request` of `board` and checks the page and its steps.
async fn within(
    board: &Seeded,
    format: BoardFormat,
    case: &str,
    request: LinkCandidatesRequest,
    page: Result<(usize, bool), String>,
    budget: u64,
) {
    let (got, steps, rows, _) = measure(board, request).await;
    println!("COMMENT_SEARCH_BUDGET {format:?} case={case:?} vm_steps={steps} payload_rows={rows}");
    assert_eq!(got, page, "{format:?} {case}");
    assert!(
        steps <= budget,
        "{format:?} {case}: {steps} steps, budget {budget}"
    );
}

#[tokio::test]
async fn comment_searches_stay_in_their_step_budgets() {
    for format in BOARD_FORMATS {
        let (board, _) = seed(500, PER_CARD, format).await;
        let cases = [
            (
                "hits nearly all hidden",
                ask("hidden "),
                Ok((3, false)),
                WEAK_CASE_STEPS,
            ),
            (
                "common word",
                ask("plan "),
                Ok((50, true)),
                COMMON_WORD_STEPS,
            ),
            (
                "common word, page 5",
                LinkCandidatesRequest {
                    cursor: Some(200),
                    ..ask("plan ")
                },
                Ok((50, true)),
                COMMON_WORD_PAGE_5_STEPS,
            ),
            (
                "key beginning au",
                ask("au"),
                Ok((0, false)),
                KEY_BEGINNING_STEPS,
            ),
            (
                "beginning he",
                ask("he"),
                Ok((1, false)),
                COMMON_WORD_INSIDE_HE_STEPS,
            ),
            (
                "beginning hat",
                ask("hat"),
                Ok((1, false)),
                COMMON_WORD_INSIDE_HAT_STEPS,
            ),
        ];
        for (case, request, page, budgets) in cases {
            within(
                &board,
                format,
                case,
                request,
                page,
                budget_of(budgets, format),
            )
            .await;
        }
    }
}

/// The most rows a search may read for a page of 50: the page and the one
/// entry more that says whether a page follows.
const PAGE_ROWS: u64 = 51;

/// The most steps a page asked of one column of five may take, as a hundredth
/// part of the same page asked of every column, when the column holds a fifth
/// of the hits. Both rank every hit once; the one column then walks five
/// times as many hits to fill its page, one card seek each. A second ranking
/// would double the steps.
const ONE_COLUMN_STEPS_PER_CENT: u64 = 110;

/// A page of 50 for `plan ` on 500 cards and 4,000 comments that all hold
/// the word, asked of every column and of one column of five. Neither ask
/// reads a row past its page, and the one column costs little more than
/// every column: its hits are ranked once, however deep its page lies.
#[tokio::test]
async fn a_page_of_a_common_word_reads_only_its_page() {
    for format in BOARD_FORMATS {
        let (board, _) = seed(500, PER_CARD, format).await;
        let one_column = LinkCandidatesRequest {
            in_column: Some("doing".to_owned()),
            ..ask("plan ")
        };
        let mut taken = Vec::new();
        for (case, request) in [("every column", ask("plan ")), ("one column", one_column)] {
            let (page, steps, rows, _) = measure(&board, request).await;
            println!(
                "COMMENT_SEARCH_BUDGET {format:?} case=\"common word, {case}\" vm_steps={steps} \
                 payload_rows={rows}"
            );
            assert_eq!(page, Ok((50, true)), "{format:?} {case}");
            assert!(
                rows <= PAGE_ROWS,
                "{format:?} {case}: {rows} rows read for a page of 50"
            );
            taken.push(steps);
        }
        let (every, one) = (taken[0], taken[1]);
        assert!(
            one * 100 <= every * ONE_COLUMN_STEPS_PER_CENT,
            "{format:?}: one column took {one} steps, every column {every}"
        );
    }
}

/// Cards on the thin-column board, and how many cards apart the cards of its
/// thin column lie: 5 of the 700 cards, so 40 of the 5,600 hits.
const THIN_BOARD_CARDS: usize = 700;
const THIN_COLUMN_EVERY: usize = 140;

/// The most steps one hit may add when a walk passes it: its card seek, and
/// its share of stepping the ranking past it; see
/// [`a_thin_column_ranks_once_and_seeks_one_card_a_hit`].
const WALKED_HIT_STEPS: u64 = 90;

/// A column that holds few of the hits: its page is not full, so the walk
/// reads every hit of the ranking and finds each one's card. That is one
/// ranking and one card seek for each hit walked, which this test can only
/// see as steps: at most the steps of the same words' first page over every
/// column, which ranks the same hits once, and [`WALKED_HIT_STEPS`] for each
/// hit. A second ranking would add about the whole first page again, far more
/// than the room. A thin column still costs about twice a first page over
/// every column; it does not cost the same.
#[tokio::test]
async fn a_thin_column_ranks_once_and_seeks_one_card_a_hit() {
    for format in BOARD_FORMATS {
        let (board, _) = seed_in(THIN_BOARD_CARDS, PER_CARD, format, |card| {
            if card % THIN_COLUMN_EVERY == 1 {
                "doing"
            } else {
                "todo"
            }
        })
        .await;
        let hits = (THIN_BOARD_CARDS * PER_CARD) as u64;
        let (page, every, _, _) = measure(&board, ask("plan ")).await;
        assert_eq!(page, Ok((50, true)), "{format:?} every column");
        let thin = LinkCandidatesRequest {
            in_column: Some("doing".to_owned()),
            ..ask("plan ")
        };
        let (page, steps, rows, _) = measure(&board, thin).await;
        println!(
            "COMMENT_SEARCH_BUDGET {format:?} case=\"common word, thin column\" vm_steps={steps} \
             payload_rows={rows} every_column_steps={every} a_hit={}",
            steps.saturating_sub(every) / hits
        );
        let on_thin = THIN_BOARD_CARDS.div_ceil(THIN_COLUMN_EVERY) * PER_CARD;
        assert_eq!(page, Ok((on_thin, false)), "{format:?} thin column");
        assert!(
            rows <= PAGE_ROWS,
            "{format:?} thin column: {rows} rows read for a page of {on_thin}"
        );
        assert!(
            steps <= every + hits * WALKED_HIT_STEPS,
            "{format:?} thin column: {steps} steps for {hits} hits walked, every column {every}"
        );
    }
}

/// The most rows a search may read when the index names hits whose own text
/// cannot hold the words: the statement drops them, so none is expected, and
/// a few would be no fault.
const STRAY_ROWS: u64 = 8;

/// A search for `plan n ` and for `plan t ` on 500 cards and 4,000 comments:
/// no comment holds `n` or `t` as a word. One comment in eight has a line
/// break before a tab, which stored JSON writes as `\n\t`, and the old
/// format's index names a lone `n` for it; many hold `not`-like words that
/// only begin with the letter. The statement drops them all, so no row is
/// read to find nothing.
#[tokio::test]
async fn an_escape_letter_asked_whole_reads_no_row_for_a_line_break() {
    for format in BOARD_FORMATS {
        let (board, _) = seed(500, PER_CARD, format).await;
        for query in ["plan n ", "plan t "] {
            let (page, steps, rows, _) = measure(&board, ask(query)).await;
            println!(
                "COMMENT_SEARCH_BUDGET {format:?} case=\"escape letter beside a longer, {query}\" \
                 vm_steps={steps} payload_rows={rows}"
            );
            assert_eq!(page, Ok((0, false)), "{format:?} {query:?}");
            assert!(
                rows <= STRAY_ROWS,
                "{format:?} {query:?}: {rows} rows read for no result"
            );
        }
    }
}

#[tokio::test]
async fn a_board_dense_with_comments_stays_in_its_step_budget() {
    for format in BOARD_FORMATS {
        let (board, _) = seed(50, PER_CARD * 10, format).await;
        within(
            &board,
            format,
            "common word, dense",
            ask("plan "),
            Ok((50, true)),
            budget_of(DENSE_COMMON_WORD_STEPS, format),
        )
        .await;
    }
}

#[tokio::test]
#[ignore = "a measurement, run by hand"]
async fn comments_cost_on_500_cards() {
    for format in BOARD_FORMATS {
        cost_on(500, PER_CARD, format).await;
    }
}

#[tokio::test]
#[ignore = "a measurement, run by hand"]
async fn comments_cost_on_4400_cards_legacy() {
    cost_on(4_400, PER_CARD, BoardFormat::Legacy).await;
}

#[tokio::test]
#[ignore = "a measurement, run by hand"]
async fn comments_cost_on_4400_cards_compact() {
    cost_on(4_400, PER_CARD, BoardFormat::Compact).await;
}

/// Ten times the comments, 352,000: a measurement, never a budget. Seeding
/// takes minutes, so run it with `cargo test` rather than under the suite's
/// time limit.
#[tokio::test]
#[ignore = "a measurement, run by hand"]
async fn comments_cost_on_4400_cards_tenfold_legacy() {
    cost_on(4_400, PER_CARD * 10, BoardFormat::Legacy).await;
}

/// As [`comments_cost_on_4400_cards_tenfold_legacy`], on a Compact file.
#[tokio::test]
#[ignore = "a measurement, run by hand"]
async fn comments_cost_on_4400_cards_tenfold_compact() {
    cost_on(4_400, PER_CARD * 10, BoardFormat::Compact).await;
}

/// Seeds a board of `cards` cards and `per_card` comments on each, and prints
/// what each case costs on it.
async fn cost_on(cards: usize, per_card: usize, format: BoardFormat) {
    let started = Instant::now();
    let (board, rare) = seed(cards, per_card, format).await;
    println!(
        "\n{format:?}, {cards} cards, {} comments, seeded in {:.1} s; rare word on card {}",
        cards * per_card,
        started.elapsed().as_secs_f64(),
        rare.0
    );
    let cases = [
        ("rare word", ask("zymurgy")),
        ("common word", ask("plan ")),
        (
            "common word, page 5",
            LinkCandidatesRequest {
                cursor: Some(200),
                ..ask("plan ")
            },
        ),
        ("two-letter beginning", ask("pl")),
        (
            "common word, one column",
            LinkCandidatesRequest {
                in_column: Some("doing".to_owned()),
                ..ask("plan ")
            },
        ),
        ("hits nearly all hidden", ask("hidden ")),
        // Three hits are public, so page 5 is a cursor past the last match:
        // its cost is the whole drain the refusal needs.
        (
            "hits nearly all hidden, page 5",
            LinkCandidatesRequest {
                cursor: Some(200),
                ..ask("hidden ")
            },
        ),
        // No comment's text holds a word that begins `au` or `bo`; a Legacy
        // row's stored keys `author` and `body` do.
        ("key beginning au", ask("au")),
        ("key beginning bo", ask("bo")),
        // On the old format the index finds `the` for `he` and `that` for
        // `hat` in every other comment; one comment holds each word asked.
        ("beginning he", ask("he")),
        ("beginning hat", ask("hat")),
        // A one-letter word asked whole beside a longer one: one comment in
        // four holds `b` as a word, and one in eight has a line break before
        // a tab, which the old format's index names for a lone `n`.
        ("one-letter word beside a longer", ask("plan b ")),
        ("line-break letter beside a longer", ask("plan n ")),
    ];
    for (name, request) in cases {
        let (page, steps, rows, ms) = measure(&board, request).await;
        let page = match page {
            Ok((items, next)) => format!("items={items} next={next}"),
            Err(refused) => format!("refused={refused:?}"),
        };
        println!(
            "COMMENT_SEARCH_COST {format:?} cards={cards} comments={} case={name:?} {page} vm_steps={steps} payload_rows={rows} ms={ms:.1}",
            cards * per_card
        );
    }
}
