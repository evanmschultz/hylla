//! A keyword search, and a search with no query, read only what their answer
//! names, and answer exactly as the whole board read answers them
//! ([`WorkGraph::search_board_whole_read`]), on a real `work.db` with text in
//! every place a card holds it.

use crate::seeded_board;

use std::collections::BTreeSet;
use std::num::{NonZeroU32, NonZeroUsize};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{ArtifactRef, Scope, SearchQuery, SnapshotPredicate};
use hylla_test_support::board_format::{
    BOARD_FORMATS, BoardFormat, DEFAULT_BOARD_FORMAT, prepare_board_file,
};
use hylla_work::{
    AttachPolicy, AttachmentFile, Author, BoardQuery, BoardSearch, BoardSearchPage, CardState,
    DeclaredColumns, MatchCount, NewCard, NewQuestion, NewWorkNode, WorkEdgeKind, WorkError,
    WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
};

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

async fn card(work: &WorkGraph, key: &str, column: &str, title: &str, body: &str) -> WorkNode {
    card_by(work, orch(), key, column, title, body).await
}

async fn card_by(
    work: &WorkGraph,
    author: Author,
    key: &str,
    column: &str,
    title: &str,
    body: &str,
) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author,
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
        &WorkLimits::resolve(&cascade()).expect("limits"),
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

/// Text in every place a card holds it, a word shared across cards so they
/// rank, an archived card, a waiting one, a run's step, a word only in stored
/// metadata, and a card in the person's own column.
async fn seeded(dir: &tempfile::TempDir, files: &tempfile::TempDir) -> WorkGraph {
    seeded_as(dir, files, DEFAULT_BOARD_FORMAT).await
}

/// [`seeded`] on a board file of `format`.
async fn seeded_as(
    dir: &tempfile::TempDir,
    files: &tempfile::TempDir,
    format: BoardFormat,
) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    prepare_board_file(path.as_std_path(), format).expect("board file");
    let work = WorkGraph::open_at(&path, &cascade()).await.expect("open");
    assert_eq!(work.format(), format);
    let a = card(
        &work,
        "a",
        "backlog",
        "quokka plan",
        "the alpaca body, shared lynx",
    )
    .await;
    let c = note(
        &work,
        WorkNodeKind::Comment,
        "a-c",
        &a,
        "a narwhal remark, shared",
    )
    .await;
    note(&work, WorkNodeKind::Outcome, "a-o", &a, "the ocelot result").await;
    attach(&work, files, &c, "remora-log.txt").await;
    let b = card(
        &work,
        "b",
        "running",
        "second card",
        "nothing special, lynx lynx",
    )
    .await;
    let q = ask(
        &work,
        "b-q",
        &b,
        "which pangolin",
        "pick the pangolin route",
    )
    .await;
    let answer = work
        .answer(&q, orch(), "the wombat route, shared")
        .await
        .expect("answer");
    attach(&work, files, &answer, "tapir-answer.txt").await;
    attach(&work, files, &b, "gecko-notes.txt").await;
    let w = card(&work, "w", "running", "waiting quokkas", "shared and open").await;
    ask(&work, "w-q", &w, "still open lynxes", "nobody answered yet").await;
    let d = card(
        &work,
        "d",
        "done",
        "archived quokka",
        "shared lynx in the archive",
    )
    .await;
    work.archive_card(&d, orch()).await.expect("archive");
    card(&work, "e", "done", "lynxlike", "an ending word").await;
    card(
        &work,
        "m",
        "mine",
        "private quokka",
        "shared lynx the agent may not see",
    )
    .await;
    card_by(
        &work,
        Author::new("zebrawriter").expect("author"),
        "z",
        "backlog",
        "plain title",
        "plain body",
    )
    .await;
    for i in 0..7 {
        card(
            &work,
            &format!("f{i}"),
            "backlog",
            &format!("filler {i}"),
            "shared filler text",
        )
        .await;
    }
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
    work
}

fn keyword(text: &str) -> Option<BoardQuery> {
    Some(BoardQuery::Keyword(text.to_owned()))
}

fn set<T: Ord + Clone>(items: &[T]) -> Option<BTreeSet<T>> {
    Some(items.iter().cloned().collect())
}

/// The fixed list of searches: each place text lives, one word and several,
/// any word and every word, a word typed in part, a word only in
/// metadata, no hit, no query, and every filter.
fn searches() -> Vec<(&'static str, BoardSearch)> {
    let q = |text: &str| BoardSearch {
        query: keyword(text),
        ..BoardSearch::default()
    };
    let mine = BTreeSet::from(["mine".to_owned()]);
    vec![
        ("title", q("quokka ")),
        ("body", q("alpaca ")),
        ("comment", q("narwhal ")),
        ("outcome", q("ocelot ")),
        ("question", q("pangolin ")),
        ("answer", q("wombat ")),
        ("file on a card", q("gecko ")),
        ("file on a comment", q("remora ")),
        ("file on an answer", q("tapir ")),
        ("run step key", q("bisonstep ")),
        ("several words, any", q("shared lynx ")),
        (
            "several words, every",
            BoardSearch {
                every_word: true,
                ..q("shared lynx ")
            },
        ),
        ("last word typed in part", q("shared lyn")),
        ("one word typed in part", q("lyn")),
        (
            "last word typed in part, every word",
            BoardSearch {
                every_word: true,
                ..q("shared lyn")
            },
        ),
        ("one letter typed", q("q")),
        ("word begun", q("quok")),
        ("word only in metadata", q("zebrawriter ")),
        ("no hit", q("nothingmatchesthis ")),
        (
            "columns",
            BoardSearch {
                columns: set(&["running".to_owned(), "done".to_owned()]),
                ..q("shared lynx ")
            },
        ),
        (
            "archived",
            BoardSearch {
                states: set(&[CardState::Archived]),
                ..q("shared ")
            },
        ),
        (
            "waiting",
            BoardSearch {
                states: set(&[CardState::Waiting]),
                ..q("shared ")
            },
        ),
        (
            "active",
            BoardSearch {
                states: set(&[CardState::Active]),
                ..q("quokka ")
            },
        ),
        (
            "columns and states",
            BoardSearch {
                columns: set(&["done".to_owned()]),
                states: set(&[CardState::Active, CardState::Waiting]),
                ..q("lynx ")
            },
        ),
        (
            "the person's own column withheld",
            BoardSearch {
                withheld: mine.clone(),
                ..q("quokka shared")
            },
        ),
        ("no query", BoardSearch::default()),
        (
            "no query, waiting",
            BoardSearch {
                states: set(&[CardState::Waiting]),
                ..BoardSearch::default()
            },
        ),
        (
            "no query, columns, withheld",
            BoardSearch {
                columns: set(&["backlog".to_owned(), "mine".to_owned(), "done".to_owned()]),
                withheld: mine,
                ..BoardSearch::default()
            },
        ),
    ]
}

/// Searches only the narrow-against-whole check reads. A Legacy index holds
/// each board-change line ("Archived."), which a Compact one never does, so a
/// beginning such a line holds finds more on Legacy, by design, and these stay
/// out of the Legacy-against-Compact list.
fn typed_searches() -> Vec<(&'static str, BoardSearch)> {
    let q = |text: &str| BoardSearch {
        query: keyword(text),
        ..BoardSearch::default()
    };
    vec![
        ("one letter that begins most words", q("a")),
        (
            "a long sentence",
            q("the shared lynx and the quokka met an alpaca and a narwhal by the ocelot "),
        ),
        (
            "a long sentence, the last word begun",
            q("the shared lynx and the quokka met an alpaca and a narwhal by the oce"),
        ),
        ("two letters typed", q("an")),
        ("a beginning no word has", q("seed")),
        ("a word only a card's key holds", q("w ")),
        (
            "every word, the last begun",
            BoardSearch {
                every_word: true,
                ..q("the qu")
            },
        ),
        (
            "withheld, a beginning only the withheld card holds",
            BoardSearch {
                withheld: BTreeSet::from(["mine".to_owned()]),
                ..q("quokka ag")
            },
        ),
    ]
}

/// The reply as its caller reads it, apart from what the read cost.
fn reply(page: &BoardSearchPage) -> String {
    let mut page = page.clone();
    page.report.board_rows_read = 0;
    serde_json::to_string(&page).expect("serialise")
}

/// A page against the whole read's same page. A paged keyword search that
/// stops once its page is sure counts only a floor and what it read, so then
/// the floor must pass the page's end within the whole count, and the rest of
/// the reply must match.
fn paged_reply(name: &str, narrow: &BoardSearchPage, whole: &BoardSearchPage) {
    let mut narrow = narrow.clone();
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
    assert_eq!(reply(&narrow), reply(whole), "{name}");
}

#[tokio::test]
async fn every_search_answers_as_the_whole_board_read_does_on_every_page() {
    for format in BOARD_FORMATS {
        every_search_answers_as_the_whole_board_read_does_on(format).await;
    }
}

async fn every_search_answers_as_the_whole_board_read_does_on(format: BoardFormat) {
    let dir = tempfile::tempdir().expect("tempdir");
    let files = tempfile::tempdir().expect("files");
    let work = seeded_as(&dir, &files, format).await;
    let mut compared = 0;
    for (name, req) in searches().into_iter().chain(typed_searches()) {
        let name = format!("{format}: {name}");
        let whole = work
            .search_board_whole_read(&req, None)
            .await
            .expect("whole read");
        let narrow = work.search_board(&req, None).await.expect("narrow read");
        assert_eq!(reply(&narrow), reply(&whole), "{name}");
        compared += 1;
        // Then every page, two cards a page, cursor by cursor.
        let mut paged = BoardSearch {
            limit: NonZeroUsize::new(2),
            ..req.clone()
        };
        let mut pages = 0;
        loop {
            let whole = work
                .search_board_whole_read(&paged, None)
                .await
                .expect("whole page");
            let narrow = work.search_board(&paged, None).await.expect("narrow page");
            paged_reply(&format!("{name}, page {pages}"), &narrow, &whole);
            compared += 1;
            pages += 1;
            match narrow.next_cursor {
                Some(next) => paged.after = Some(next),
                None => break,
            }
        }
        assert_eq!(
            pages,
            whole.matched.known().div_ceil(2).max(1),
            "{name}: every page read"
        );
    }
    // Controls: the list reaches what it claims to.
    let by_name = |wanted: &str| {
        searches()
            .into_iter()
            .find(|(name, _)| *name == wanted)
            .expect("named search")
            .1
    };
    let typed = work
        .search_board(&by_name("one word typed in part"), None)
        .await
        .expect("typed");
    let terms: BTreeSet<&str> = typed
        .cards
        .iter()
        .flat_map(|c| c.reasons.iter())
        .flat_map(|r| r.terms.iter().map(String::as_str))
        .collect();
    assert!(
        terms.contains("lynxes") && terms.contains("lynxlike"),
        "the beginning stands for the words it begins: {terms:?}"
    );
    let metadata = work
        .search_board(&by_name("word only in metadata"), None)
        .await
        .expect("metadata");
    assert!(metadata.cards.is_empty());
    // The Compact index holds no author, so the word is not even a hit there.
    let metadata_hits = match format {
        BoardFormat::Legacy => 1,
        BoardFormat::Lean => unreachable!("no board suite runs over Lean"),
        BoardFormat::Compact => 0,
    };
    assert_eq!(
        metadata.report.metadata_only_hits, metadata_hits,
        "{format}"
    );
    let waiting = work
        .search_board(&by_name("no query, waiting"), None)
        .await
        .expect("waiting");
    assert_eq!(
        waiting
            .cards
            .iter()
            .map(|c| c.key.as_str())
            .collect::<Vec<_>>(),
        vec!["w"]
    );
    let withheld = work
        .search_board(&by_name("the person's own column withheld"), None)
        .await
        .expect("withheld");
    assert!(withheld.cards.iter().all(|c| c.key != "m"));
    let all = work
        .search_board(&BoardSearch::default(), None)
        .await
        .expect("all");
    assert!(
        all.cards.iter().any(|c| c.key == "m"),
        "control: seen unwithheld"
    );
    assert!(compared >= 60, "{format}: {compared} replies compared");
}

/// A word only a withheld card holds never joins what an agent's typed
/// beginning stands for: the agent's every page, its scores, its counts and
/// the index hits it read, are the whole board read's, which never sees that
/// card. The person's own search, which reads the card, finds the word: the
/// control that the beginning does stand for it there.
#[tokio::test]
async fn a_word_only_a_withheld_card_holds_never_moves_an_agents_search() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("tempdir");
        let files = tempfile::tempdir().expect("files");
        let work = seeded_as(&dir, &files, format).await;
        card(&work, "mz", "mine", "quorum", "quotient").await;
        let agent = BoardSearch {
            query: keyword("quo"),
            withheld: BTreeSet::from(["mine".to_owned()]),
            // Two cards match, "a" and "d": a page each.
            limit: NonZeroUsize::new(1),
            ..BoardSearch::default()
        };
        let mut paged = agent.clone();
        let mut pages = 0;
        loop {
            let whole = work
                .search_board_whole_read(&paged, None)
                .await
                .expect("whole page");
            let narrow = work.search_board(&paged, None).await.expect("narrow page");
            assert_eq!(reply(&narrow), reply(&whole), "{format}, page {pages}");
            assert!(
                narrow.cards.iter().all(|c| c.key != "mz" && c.key != "m"),
                "{format}: a withheld card is never returned"
            );
            pages += 1;
            match narrow.next_cursor {
                Some(next) => paged.after = Some(next),
                None => break,
            }
        }
        assert!(pages >= 2, "{format}: the agent's search spans pages");
        let agent_hits = work
            .search_board(&agent, None)
            .await
            .expect("agent")
            .report
            .keyword_hits_read;
        let person = BoardSearch {
            withheld: BTreeSet::new(),
            ..agent
        };
        let seen = work.search_board(&person, None).await.expect("person");
        let whole = work
            .search_board_whole_read(&person, None)
            .await
            .expect("whole");
        assert_eq!(reply(&seen), reply(&whole), "{format}: the person's search");
        let every = work
            .search_board(
                &BoardSearch {
                    limit: None,
                    ..person.clone()
                },
                None,
            )
            .await
            .expect("person, every match");
        let terms: BTreeSet<&str> = every
            .cards
            .iter()
            .flat_map(|c| c.reasons.iter())
            .flat_map(|r| r.terms.iter().map(String::as_str))
            .collect();
        assert!(
            terms.contains("quorum") && terms.contains("quotient"),
            "{format}: control: the beginning stands for the card's words: {terms:?}"
        );
        assert!(
            seen.report.keyword_hits_read > agent_hits,
            "{format}: control: the person's search reads the card's row as a hit, \
             {} against {agent_hits}",
            seen.report.keyword_hits_read
        );
    }
}

/// A reply as both formats must agree on it: each card by key with its kind,
/// title, column, states and every reason (how, which field, which kind of row
/// on which card, which words), and every count, apart from scores and from
/// what the read cost or found only in metadata.
fn agreed(page: &BoardSearchPage) -> String {
    let cards: std::collections::BTreeMap<String, String> = page
        .cards
        .iter()
        .map(|card| {
            let mut reasons: Vec<String> = card
                .reasons
                .iter()
                .map(|r| {
                    format!(
                        "{:?} {:?} {:?} {:?}",
                        r.via,
                        r.field,
                        WorkNodeKind::of_id(&r.node),
                        r.terms
                    )
                })
                .collect();
            reasons.sort();
            (
                card.key.clone(),
                format!(
                    "{:?} {:?} {:?} {:?} {reasons:?}",
                    card.kind, card.title, card.column, card.states
                ),
            )
        })
        .collect();
    let r = &page.report;
    format!(
        "{cards:#?} matched {:?} truncated {} not_matched {} on_board {} not_in_columns {} not_in_states {}",
        page.matched, page.truncated, r.not_matched, r.on_board, r.not_in_columns, r.not_in_states
    )
}

/// Every card a paged search returns over all its pages, as [`agreed`] reads
/// one, in key order: the two formats score alike but not equal, so a page
/// may break a tie the other way.
async fn every_page(work: &WorkGraph, req: &BoardSearch) -> String {
    let mut paged = BoardSearch {
        limit: NonZeroUsize::new(2),
        ..req.clone()
    };
    let mut cards = BTreeSet::new();
    loop {
        let page = work.search_board(&paged, None).await.expect("page");
        cards.extend(page.cards.iter().map(|c| {
            let mut one = page.clone();
            one.cards = vec![c.clone()];
            one.matched = hylla_work::MatchCount::Exactly(0);
            one.truncated = false;
            agreed(&one)
        }));
        match page.next_cursor {
            Some(next) => paged.after = Some(next),
            None => break,
        }
    }
    format!("{cards:#?}")
}

/// Both formats find the same cards for the same reasons. The one named
/// exception: a word only in stored metadata is a hit on Legacy, counted and
/// never returned, and no hit at all on Compact. A board-change line, which
/// Compact never indexes, holds no word these searches ask.
#[tokio::test]
async fn legacy_and_compact_find_the_same_cards_for_every_search() {
    let mut boards = Vec::new();
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("tempdir");
        let files = tempfile::tempdir().expect("files");
        let work = seeded_as(&dir, &files, format).await;
        boards.push((dir, files, work));
    }
    let (legacy, compact) = (&boards[0].2, &boards[1].2);
    let mut compared = 0;
    for (name, req) in searches() {
        let l = legacy.search_board(&req, None).await.expect("Legacy");
        let c = compact.search_board(&req, None).await.expect("Compact");
        assert_eq!(agreed(&c), agreed(&l), "{name}");
        assert_eq!(
            every_page(compact, &req).await,
            every_page(legacy, &req).await,
            "{name}, paged"
        );
        let metadata_hits = match name {
            "word only in metadata" => (1, 0),
            _ => (l.report.metadata_only_hits, 0),
        };
        assert_eq!(
            (l.report.metadata_only_hits, c.report.metadata_only_hits),
            metadata_hits,
            "{name}: metadata-only hits, Legacy and Compact"
        );
        compared += 1;
    }
    assert_eq!(compared, searches().len());

    // A card saying the words more often ranks above one saying them once,
    // on both formats.
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
        prepare_board_file(path.as_std_path(), format).expect("board file");
        let work = WorkGraph::open_at(&path, &cascade()).await.expect("open");
        card(
            &work,
            "once",
            "backlog",
            "field notes",
            "a ferret seen here today",
        )
        .await;
        card(
            &work,
            "often",
            "backlog",
            "field notes",
            "ferret ferret ferret seen today",
        )
        .await;
        let page = work
            .search_board(
                &BoardSearch {
                    query: keyword("ferret "),
                    ..BoardSearch::default()
                },
                None,
            )
            .await
            .expect("ranked");
        let ranked: Vec<&str> = page.cards.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(ranked, vec!["often", "once"], "{format}");
    }
}

/// Only what the answer names is read: a search on one card's word reads the
/// same rows on a board ten times larger.
#[tokio::test]
async fn a_keyword_search_reads_what_it_returns_not_the_board() {
    async fn rows(cards: usize, req: &BoardSearch) -> (usize, usize) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
        let work = WorkGraph::open_at(&path, &cascade()).await.expect("open");
        for i in 0..cards {
            let c = card(
                &work,
                &format!("k{i:05}"),
                "backlog",
                // A letter leads each number: a run of digits alone can also
                // begin the fraction of a second some row's sent time holds.
                &format!("card n{i:05}"),
                "a body of ordinary words",
            )
            .await;
            note(
                &work,
                WorkNodeKind::Comment,
                &format!("k{i:05}-c"),
                &c,
                "a remark",
            )
            .await;
        }
        let narrow = work.search_board(req, None).await.expect("narrow");
        let whole = work
            .search_board_whole_read(req, None)
            .await
            .expect("whole");
        assert_eq!(reply(&narrow), reply(&whole), "{cards} cards");
        let before = work.reader_payload_row_count().expect("real adapter");
        work.search_board(req, None).await.expect("narrow");
        let narrow_rows = work.reader_payload_row_count().expect("real adapter") - before;
        let before = work.reader_payload_row_count().expect("real adapter");
        work.search_board_whole_read(req, None)
            .await
            .expect("whole");
        let whole_rows = work.reader_payload_row_count().expect("real adapter") - before;
        (
            usize::try_from(narrow_rows).expect("count"),
            usize::try_from(whole_rows).expect("count"),
        )
    }
    let one_card = BoardSearch {
        query: keyword("n00042 "),
        limit: NonZeroUsize::new(20),
        ..BoardSearch::default()
    };
    // "n0004" begins the numbers of ten cards on either board.
    let begun = BoardSearch {
        query: keyword("n0004"),
        limit: NonZeroUsize::new(20),
        ..BoardSearch::default()
    };
    let a_page = BoardSearch {
        limit: NonZeroUsize::new(20),
        ..BoardSearch::default()
    };
    for (name, req) in [
        ("one card", one_card),
        ("begun", begun),
        ("no query", a_page),
    ] {
        let (small, small_whole) = rows(60, &req).await;
        let (large, large_whole) = rows(600, &req).await;
        println!(
            "{name}: rows read on 60 and 600 cards {small} and {large}; whole board read {small_whole} and {large_whole}"
        );
        assert_eq!(
            small, large,
            "{name}: the same rows on a board ten times larger"
        );
        // Control: the whole board read grows with the board.
        assert!(
            large_whole > 5 * small_whole,
            "{name}: control {small_whole} -> {large_whole}"
        );
        assert!(small < small_whole, "{name}: {small} < {small_whole}");
    }
}

/// What SQLite ran for one search, in VM steps over every statement it issued:
/// the edges, index entries and matches it walked, which rows read cannot see.
async fn steps_of(work: &WorkGraph, req: &BoardSearch) -> (u64, BoardSearchPage) {
    let before = work.reader_vm_step_count().expect("real adapter");
    let page = work.search_board(req, None).await.expect("narrow");
    let steps = work.reader_vm_step_count().expect("real adapter") - before;
    let whole = work
        .search_board_whole_read(req, None)
        .await
        .expect("whole");
    assert_eq!(reply(&page), reply(&whole), "both reads answer alike");
    (steps, page)
}

/// A search's cost beyond where every card sits follows its hits alone: flat
/// for one card's word as the board grows seven times, though the word is in
/// receipts the board adds with every card, and no more for each hit on a
/// larger board when the word is in most rows' stored metadata. Each card
/// holds two plain comments and one addressed comment with two receipts, as
/// the size budgets seed them.
#[tokio::test]
async fn a_keyword_search_costs_what_its_hits_name_on_any_board_size() {
    let near = |text: &str| BoardSearch {
        query: keyword(text),
        limit: NonZeroUsize::new(20),
        ..BoardSearch::default()
    };
    let mut measured = Vec::new();
    for cards in [500, 3_500] {
        let columns = ["backlog", "ready", "running", "blocked", "done"];
        let board = seeded_board::seed_in_bulk(&seeded_board::BoardShape {
            columns: columns
                .iter()
                .map(|c| ((*c).to_owned(), cards / columns.len()))
                .collect(),
            plain_comments: 2,
            addressed_comments: 1,
        })
        .await;
        let work = &board.work;
        // A word on no row costs the read of where every card sits, and one
        // empty match; what any other search costs beyond it is its hits'.
        let (base, none) = steps_of(work, &near("qzxnothingqzx ")).await;
        assert_eq!(none.report.keyword_hits_read, 0);
        let (one, page) = steps_of(work, &near("00042 ")).await;
        assert_eq!(
            page.cards
                .iter()
                .map(|c| c.key.as_str())
                .collect::<Vec<_>>(),
            vec![seeded_board::card_key(42)]
        );
        // The recipient every addressed comment names and every receipt holds.
        let (most, page) = steps_of(work, &near(&format!("{} ", seeded_board::RECIPIENT))).await;
        assert!(page.cards.is_empty(), "the name is metadata alone");
        let hits = page.report.keyword_hits_read;
        assert_eq!(hits, 3 * cards, "control: the name is in three rows a card");
        println!(
            "{cards} cards: VM steps for no hit {base}, one card's word {one}, \
             a word in {hits} rows' metadata {most}"
        );
        measured.push((
            one - base,
            (most - base) / u64::try_from(hits).expect("hits"),
        ));
    }
    let [(one_small, per_hit_small), (one_large, per_hit_large)] = measured[..] else {
        unreachable!("two boards")
    };
    assert!(
        one_large <= one_small + one_small / 10,
        "one card's word costs {one_small} VM steps on 500 cards and {one_large} on 3500"
    );
    assert!(
        per_hit_large <= per_hit_small + per_hit_small / 5,
        "a metadata hit costs {per_hit_small} VM steps on 500 cards and {per_hit_large} on 3500"
    );
}

/// VM steps of the keyword match alone that a narrow search on `word` runs,
/// with the same query it sends, and the kind of every row it names.
async fn match_steps(work: &WorkGraph, word: &str) -> (u64, Vec<Option<WorkNodeKind>>) {
    let at = work.high_water().await.expect("high water");
    let query = SearchQuery {
        query: word.to_owned(),
        scope: Some(Scope::Artifact(
            ArtifactRef::new("hylla.work", "main").expect("work artifact"),
        )),
        snapshot: Some(SnapshotPredicate::At(at)),
        page_rows: Some(NonZeroU32::MAX),
        ..SearchQuery::default()
    };
    let before = work.reader_vm_step_count().expect("real adapter");
    let page = hylla_search::search(work.storage().as_ref(), query)
        .await
        .expect("keyword match");
    let steps = work.reader_vm_step_count().expect("real adapter") - before;
    assert!(page.next_cursor.is_none(), "every hit in one page");
    let kinds = page
        .items
        .iter()
        .map(|hit| WorkNodeKind::of_id(&hit.id))
        .collect();
    (steps, kinds)
}

/// A hit on a row that can never lead to a card, such as a receipt, walks no
/// edge: what a search for a word only receipts hold costs beyond its keyword
/// match is what a search with no hit costs beyond its own. A hit on a
/// comment, which does lead to a card, shows the same measure sees a walk.
#[tokio::test]
async fn a_hit_on_a_receipt_walks_no_edge() {
    let cards = 500;
    let board = seeded_board::seed_in_bulk(&seeded_board::BoardShape {
        columns: vec![("backlog".to_owned(), cards)],
        plain_comments: 2,
        addressed_comments: 1,
    })
    .await;
    let work = &board.work;
    // No card sits in this column, so no hit's row is read: what a search
    // costs beyond its match and the read of where every card sits is its walk.
    let keep_none = |word: &str| BoardSearch {
        query: keyword(&format!("{word} ")),
        columns: set(&["nowhere".to_owned()]),
        ..BoardSearch::default()
    };
    let beyond_match = async |word: &str| {
        let (steps, page) = steps_of(work, &keep_none(word)).await;
        assert!(page.cards.is_empty());
        let (matched, kinds) = match_steps(work, word).await;
        (steps - matched, kinds)
    };
    let (none, kinds) = beyond_match("qzxnothingqzx").await;
    assert!(kinds.is_empty());
    let (receipts, kinds) = beyond_match("delivered").await;
    assert_eq!(kinds.len(), cards, "control: one Delivered receipt a card");
    assert!(
        kinds.iter().all(|k| *k == Some(WorkNodeKind::Receipt)),
        "control: the word is in receipts alone: {kinds:?}"
    );
    let (comments, kinds) = beyond_match("remark").await;
    assert_eq!(kinds.len(), 3 * cards, "control: three comments a card");
    assert!(kinds.iter().all(|k| *k == Some(WorkNodeKind::Comment)));
    println!(
        "VM steps beyond the match: no hit {none}, {cards} receipt hits {receipts}, \
         {} comment hits {comments}",
        3 * cards
    );
    assert!(
        receipts <= none + u64::try_from(cards).expect("cards") / 10,
        "{cards} receipt hits cost {receipts} VM steps beyond their match; no hit costs {none}"
    );
    // Control: a walk shows in this measure, at more than a step a hit.
    assert!(
        comments > none + u64::try_from(3 * cards).expect("hits"),
        "comment hits cost {comments} beyond their match; no hit costs {none}"
    );
}

/// On a Compact board a word that is only a name, a JSON key or a key of a row
/// other than a card is no hit at all, so its search costs what a search with
/// no hit costs, on a board of any size; a word in every card's text costs
/// what its hits name. The Legacy measure is the test of the same name above.
#[tokio::test]
async fn a_compact_keyword_search_costs_what_its_hits_name_on_any_board_size() {
    let near = |text: &str| BoardSearch {
        query: keyword(text),
        limit: NonZeroUsize::new(20),
        ..BoardSearch::default()
    };
    let recipient = format!("{} ", seeded_board::RECIPIENT);
    // Words no card's text holds: the recipient, whole and begun, and JSON keys.
    let names: [&str; 5] = [
        &recipient,
        seeded_board::RECIPIENT,
        "uuid ",
        "author ",
        "column ",
    ];
    let mut one_card = Vec::new();
    for cards in [500, 3_500] {
        let columns = ["backlog", "ready", "running", "blocked", "done"];
        let board = seeded_board::seed_in_bulk_as(
            &seeded_board::BoardShape {
                columns: columns
                    .iter()
                    .map(|c| ((*c).to_owned(), cards / columns.len()))
                    .collect(),
                plain_comments: 2,
                addressed_comments: 1,
            },
            BoardFormat::Compact,
        )
        .await;
        let work = &board.work;
        let (base, none) = steps_of(work, &near("qzxnothingqzx ")).await;
        assert_eq!(none.report.keyword_hits_read, 0);
        let (one, page) = steps_of(work, &near("00042 ")).await;
        assert_eq!(
            page.cards
                .iter()
                .map(|c| c.key.as_str())
                .collect::<Vec<_>>(),
            vec![seeded_board::card_key(42)]
        );
        let mut line = format!(
            "{cards} cards: VM steps for no hit {base}, one card's word {one} ({} hits)",
            page.report.keyword_hits_read
        );
        for name in names {
            let (steps, page) = steps_of(work, &near(name)).await;
            assert!(page.cards.is_empty(), "{cards} {name:?}");
            line.push_str(&format!(
                ", {name:?} {steps} ({} hits)",
                page.report.keyword_hits_read
            ));
            assert_eq!(page.report.keyword_hits_read, 0, "{cards} {name:?}");
            assert!(
                steps <= base + base / 10,
                "{cards} {name:?}: {steps} VM steps, no hit costs {base}"
            );
        }
        // Every card's body says "body", and no other row's text does.
        let (body, page) = steps_of(work, &near("body ")).await;
        line.push_str(&format!(
            ", \"body \" {body} ({} hits, {:?} cards)",
            page.report.keyword_hits_read, page.matched
        ));
        assert_eq!(
            page.report.keyword_hits_read, cards,
            "the card bodies alone"
        );
        assert_eq!(page.matched, hylla_work::MatchCount::Exactly(cards));
        one_card.push(one - base);
        println!("{line}");
    }
    let [one_small, one_large] = one_card[..] else {
        unreachable!("two boards")
    };
    assert!(
        one_large <= one_small + one_small / 10,
        "one card's word costs {one_small} VM steps on 500 cards and {one_large} on 3500"
    );
}

/// On a Compact board no receipt is card text, so a word only receipts hold is
/// no hit; a comment hit still walks to its card, as on Legacy.
#[tokio::test]
async fn a_receipt_word_is_no_hit_on_a_compact_board() {
    let cards = 500;
    let board = seeded_board::seed_in_bulk_as(
        &seeded_board::BoardShape {
            columns: vec![("backlog".to_owned(), cards)],
            plain_comments: 2,
            addressed_comments: 1,
        },
        BoardFormat::Compact,
    )
    .await;
    let work = &board.work;
    let keep_none = |word: &str| BoardSearch {
        query: keyword(&format!("{word} ")),
        columns: set(&["nowhere".to_owned()]),
        ..BoardSearch::default()
    };
    let beyond_match = async |word: &str| {
        let (steps, page) = steps_of(work, &keep_none(word)).await;
        assert!(page.cards.is_empty());
        let (matched, kinds) = match_steps(work, word).await;
        (steps - matched, kinds)
    };
    let (none, kinds) = beyond_match("qzxnothingqzx").await;
    assert!(kinds.is_empty());
    let (receipts, kinds) = beyond_match("delivered").await;
    assert!(kinds.is_empty(), "no receipt is in the index: {kinds:?}");
    let (comments, kinds) = beyond_match("remark").await;
    assert_eq!(kinds.len(), 3 * cards, "control: three comments a card");
    assert!(kinds.iter().all(|k| *k == Some(WorkNodeKind::Comment)));
    println!(
        "Compact, VM steps beyond the match: no hit {none}, a receipt word {receipts}, {} comment hits {comments}",
        3 * cards
    );
    assert!(receipts <= none + none / 10, "{receipts} against {none}");
    assert!(
        comments > none + u64::try_from(3 * cards).expect("hits"),
        "comment hits cost {comments} beyond their match; no hit costs {none}"
    );
}

/// The cursor carries the write the board was read at; a write since refuses
/// it, with or without a query.
#[tokio::test]
async fn a_board_changed_since_refuses_the_cursor_of_either_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let files = tempfile::tempdir().expect("files");
    let work = seeded(&dir, &files).await;
    for query in [keyword("shared "), None] {
        let mut req = BoardSearch {
            query,
            limit: NonZeroUsize::new(2),
            ..BoardSearch::default()
        };
        let first = work.search_board(&req, None).await.expect("first");
        assert!(first.truncated);
        req.after = first.next_cursor.clone();
        let second = work
            .search_board(&req, None)
            .await
            .expect("second, unchanged");
        assert_eq!(second.at, first.at);
        let a = work
            .search_board(&BoardSearch::default(), None)
            .await
            .expect("cards")
            .cards
            .into_iter()
            .find(|c| c.key == "a")
            .expect("card a");
        let on = work.node(&a.id).await.expect("card a");
        note(
            &work,
            WorkNodeKind::Comment,
            &format!("later-{}", req.query.is_some()),
            &on,
            "later",
        )
        .await;
        let stale = work.search_board(&req, None).await.expect_err("stale");
        assert!(
            matches!(stale, WorkError::SearchCursorStale { cursor_at, board_at } if cursor_at == first.at.value() && board_at > cursor_at),
            "{stale:?}"
        );
    }
}
