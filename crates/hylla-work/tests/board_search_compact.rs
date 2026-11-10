//! A search with no query and a small page, or with whole keywords alone, and no filter on
//! Waiting, reads every card's compact facts and only the threads of the cards
//! it matches or returns. It must answer exactly as the whole board read does,
//! and keep an agent from every private row the whole read keeps it from.
//!
//! The whole read is reached by asking for every state: every card is Active
//! or Archived, so the answer is the same, but Waiting needs every card's
//! questions. Real SQLite `work.db` and the store's real full-text index.

use std::collections::BTreeSet;
use std::num::{NonZeroU32, NonZeroUsize};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use camino::Utf8PathBuf;
use futures::stream::BoxStream;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Cursor, DriftFinding, Edge, EdgeQuery, Node, NodeCore,
    NodeId, NodeIdBuilder, NodeQuery, Page, Scope, SearchHit, SearchQuery, Snapshot,
    SnapshotWindow,
};
use hylla_storage::{
    ArtifactMeta, CasExpectation, GraphHead, SnapshotVersion, Storage, StorageError, VectorIndex,
    WorkAddressedRoute, WorkCardFacts, WorkCardSelection, WorkReceiptProjectionState,
    WorkReceiptRoute,
};
use hylla_work::{
    AttachPolicy, AttachmentFile, Author, BoardQuery, BoardSearch, BoardSearchPage, CardKind,
    CardState, DeclaredColumns, MatchField, NewCard, NewQuestion, NewWorkNode, WorkEdgeKind,
    WorkError, WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
};

/// Only in the text of a card in the private column, and in the automatic
/// question asked about it there.
const SECRET: &str = "zyxsecretword";
/// Only in the words an automatic question kept from a card's private era.
const OLD: &str = "zyxoldword";
/// Only in that card's current words.
const NEW: &str = "zyxnewword";
/// Only in the name of a file on a comment on the private card.
const SECRET_FILE: &str = "zyxsecretfile";

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn columns() -> DeclaredColumns {
    DeclaredColumns::new(["backlog", "running", "done", "ideas"]).expect("declared columns")
}

fn orch() -> Author {
    Author::new("orchestrator").expect("author")
}

fn limits() -> WorkLimits {
    WorkLimits::resolve(&cascade()).expect("limits")
}

async fn open(dir: &tempfile::TempDir) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    // As every process opens it, so a second handle's write waits its turn.
    let declared = hylla_config::resolve_storage_write_contention(&cascade()).expect("contention");
    let budget = hylla_settings::OpenLockBudget::from_declared(&declared).expect("budget");
    let settings = hylla_settings::SettingsDb::open_with_lock_budget(
        path.with_file_name("settings.db"),
        budget,
    )
    .await
    .expect("settings.db");
    WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph")
        .with_board_settings(&settings)
        .await
        .expect("board settings")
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

async fn ask(work: &WorkGraph, key: &str, on: &WorkNode, body: &str) -> WorkNode {
    work.ask(
        &on.id,
        NewQuestion {
            key: key.to_owned(),
            author: orch(),
            title: "A question".to_owned(),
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
    let policy = AttachPolicy::new(std::num::NonZeroU64::new(1024).expect("non-zero"));
    let file = AttachmentFile::probe(&path, Some("text/plain"), &policy).expect("probe");
    work.attach(&on.id, orch(), file).await.expect("attach");
}

/// Text in every place a card can hold it, a run's step, an archived card, a
/// waiting card, a card in the private column, and a card whose automatic
/// question kept words from its private era.
async fn board(work: &WorkGraph, files: &tempfile::TempDir) {
    let a = card(
        work,
        "a",
        "backlog",
        "quokka plan",
        "the alpaca body shared",
    )
    .await;
    note(
        work,
        WorkNodeKind::Comment,
        "a-c",
        &a,
        "a narwhal remark lynx",
    )
    .await;
    note(work, WorkNodeKind::Outcome, "a-o", &a, "the ocelot result").await;

    let b = card(work, "b", "running", "second card", "shared too").await;
    let answered = ask(work, "b-q", &b, "pick the pangolin route").await;
    work.answer(&answered, orch(), "the wombat route")
        .await
        .expect("answer");
    ask(work, "b-q2", &b, "still open shared").await;
    attach(work, files, &b, "gecko-notes.txt").await;
    let said = note(work, WorkNodeKind::Comment, "b-c", &b, "see the file").await;
    attach(work, files, &said, "heron-file.txt").await;

    let d = card(work, "d", "done", "old work", "shared lynx").await;
    work.archive_card(&d, orch()).await.expect("archive");
    card(work, "e", "done", "lynx too", "nothing else").await;
    card(work, "f", "backlog", "plain", "shared plain").await;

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

    let p = card(
        work,
        "p",
        "ideas",
        "private plan",
        &format!("the {SECRET} lynx"),
    )
    .await;
    work.ask_about_card(&p, orch(), &limits(), None)
        .await
        .expect("ask while private");
    let remark = note(
        work,
        WorkNodeKind::Comment,
        "p-c",
        &p,
        "shared private remark",
    )
    .await;
    attach(work, files, &remark, &format!("{SECRET_FILE}.md")).await;

    let q = card(work, "q", "ideas", "moved plan", &format!("the {OLD} idea")).await;
    work.ask_about_card(&q, orch(), &limits(), None)
        .await
        .expect("ask while private");
    let edited = work
        .revise(&q, orch(), format!("the {NEW} idea"))
        .await
        .expect("edit away the private word");
    work.move_card(&edited, orch(), "backlog", &columns())
        .await
        .expect("out of the private column");
}

fn keyword(text: &str) -> Option<BoardQuery> {
    Some(BoardQuery::Keyword(text.to_owned()))
}

/// A search for `text` as keywords, or with no query.
fn search(text: Option<&str>) -> BoardSearch {
    BoardSearch {
        query: text.and_then(keyword),
        ..BoardSearch::default()
    }
}

fn every_state() -> Option<BTreeSet<CardState>> {
    Some(BTreeSet::from([
        CardState::Active,
        CardState::Archived,
        CardState::Waiting,
    ]))
}

/// `req` as the whole board read answers it: the same cards, with every
/// state asked for.
fn whole(req: &BoardSearch) -> BoardSearch {
    assert!(
        req.states
            .as_ref()
            .is_none_or(|s| *s == BTreeSet::from([CardState::Active, CardState::Archived])),
        "only a filter every card passes has a whole-read twin: {req:?}"
    );
    BoardSearch {
        states: every_state(),
        ..req.clone()
    }
}

/// Every field of both pages, one by one, so a failure names the field. The
/// rows each read counts differ by design, so that count alone is left out.
fn same(case: &str, compact: &BoardSearchPage, whole: &BoardSearchPage) {
    assert_eq!(compact.at, whole.at, "{case}: at");
    assert_eq!(compact.matched, whole.matched, "{case}: matched");
    assert_eq!(compact.truncated, whole.truncated, "{case}: truncated");
    assert_eq!(
        compact.next_cursor, whole.next_cursor,
        "{case}: next_cursor"
    );
    assert_eq!(
        compact.cards.len(),
        whole.cards.len(),
        "{case}: cards {:?} vs {:?}",
        compact.cards,
        whole.cards
    );
    for (c, w) in compact.cards.iter().zip(&whole.cards) {
        assert_eq!(c.id, w.id, "{case}: id");
        assert_eq!(c.key, w.key, "{case}: key");
        assert_eq!(c.kind, w.kind, "{case}: kind of {}", c.key);
        assert_eq!(c.title, w.title, "{case}: title of {}", c.key);
        assert_eq!(c.column, w.column, "{case}: column of {}", c.key);
        assert_eq!(c.states, w.states, "{case}: states of {}", c.key);
        assert_eq!(c.score, w.score, "{case}: score of {}", c.key);
        assert_eq!(c.reasons, w.reasons, "{case}: reasons of {}", c.key);
    }
    let (c, w) = (&compact.report, &whole.report);
    assert_eq!(c.on_board, w.on_board, "{case}: on_board");
    assert_eq!(c.not_in_columns, w.not_in_columns, "{case}: not_in_columns");
    assert_eq!(c.not_in_states, w.not_in_states, "{case}: not_in_states");
    assert_eq!(c.not_matched, w.not_matched, "{case}: not_matched");
    assert_eq!(
        c.metadata_only_hits, w.metadata_only_hits,
        "{case}: metadata_only_hits"
    );
    assert_eq!(c.embedded_now, w.embedded_now, "{case}: embedded_now");
    assert_eq!(c.not_embedded, w.not_embedded, "{case}: not_embedded");
    assert_eq!(
        c.newer_than_view, w.newer_than_view,
        "{case}: newer_than_view"
    );
    assert_eq!(
        c.changed_while_embedding, w.changed_while_embedding,
        "{case}: changed_while_embedding"
    );
    assert_eq!(
        c.below_threshold, w.below_threshold,
        "{case}: below_threshold"
    );
    assert_eq!(
        c.keyword_hits_read, w.keyword_hits_read,
        "{case}: keyword_hits_read"
    );
    assert_eq!(
        c.publication_overrun_ms, w.publication_overrun_ms,
        "{case}: publication_overrun_ms"
    );
}

/// Rows and edges the file's reader has mapped so far: what tells an agent's
/// two reads apart, since its page reports no rows read.
fn mapped(work: &WorkGraph) -> u64 {
    work.reader_payload_row_count()
        .expect("the file's row counter")
        + work
            .reader_edge_row_count()
            .expect("the file's edge counter")
}

fn names(set: &[&str]) -> Option<BTreeSet<String>> {
    Some(set.iter().map(|s| (*s).to_owned()).collect())
}

fn private() -> BTreeSet<String> {
    BTreeSet::from(["ideas".to_owned()])
}

/// The largest page a search with no query is answered on the compact read
/// for (the search's own bound, private to it). With no limit, or a larger
/// one, the search takes the whole read, and a comparison would set the
/// whole read against itself. Every board here has fewer cards, so this page
/// still shows every card.
const COMPACT_PAGE: usize = 64;

/// A search with no query, on one page that holds every card here.
fn every_card() -> BoardSearch {
    BoardSearch {
        limit: NonZeroUsize::new(COMPACT_PAGE),
        ..BoardSearch::default()
    }
}

/// Guards that a search with no query took the compact read. The whole read
/// of a search with no query maps the head and nothing more, so the twin
/// mapping exactly the head's rows and edges is the control, and the search
/// mapping any other number shows it did not take that read. Fewer is not
/// asserted: a page of every card reads every thread, and a thread read maps
/// each of its edges twice, so on a board this small it may map more.
fn took_compact(case: &str, compact_mapped: u64, whole_mapped: u64, head_mapped: u64) {
    assert_eq!(
        whole_mapped, head_mapped,
        "{case}: control, the whole read maps the head and nothing more"
    );
    assert_ne!(
        compact_mapped, head_mapped,
        "{case}: the search must take the compact read, not the whole one"
    );
}

/// Guards that a person's search took the compact read, by the rows it is
/// told it read. The whole read tells a person exactly the head's rows, so the
/// twin telling that is the control, and the search telling any other number
/// shows it did not take that read. Fewer is not asserted, for the reason
/// `took_compact` gives.
fn told_compact(case: &str, compact: &BoardSearchPage, whole: &BoardSearchPage, head_rows: usize) {
    assert_eq!(
        whole.report.board_rows_read, head_rows,
        "{case}: control, the whole read tells a person the head's rows"
    );
    assert_ne!(
        compact.report.board_rows_read, head_rows,
        "{case}: the search must take the compact read, not the whole one: {:?}",
        compact.report
    );
}

#[tokio::test]
async fn compact_keyword_search_answers_exactly_as_the_whole_board_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let files = tempfile::tempdir().expect("files");
    let work = open(&dir).await;
    board(&work, &files).await;
    let before = mapped(&work);
    let head_rows = work.head().await.expect("head").rows_read();
    let head_mapped = mapped(&work) - before;

    let mut cases: Vec<(String, BoardSearch)> = vec![("no query".to_owned(), every_card())];
    for word in [
        "quokka",
        "alpaca",
        "narwhal",
        "ocelot",
        "pangolin",
        "wombat",
        "gecko",
        "heron",
        "bisonstep",
        "lynx",
        "shared",
        "orchestrator",
        SECRET,
        OLD,
        NEW,
        SECRET_FILE,
    ] {
        // The space ends the word, so it is matched whole.
        cases.push((word.to_owned(), search(Some(format!("{word} ").as_str()))));
    }
    // With no query, the page every card fits on, so the search reaches the
    // compact read.
    let agent = |text: Option<&str>| BoardSearch {
        withheld: private(),
        agent: true,
        limit: if text.is_none() {
            NonZeroUsize::new(COMPACT_PAGE)
        } else {
            None
        },
        ..search(text)
    };
    cases.extend([
        (
            "no query, two columns".to_owned(),
            BoardSearch {
                columns: names(&["backlog", "done"]),
                ..every_card()
            },
        ),
        (
            "no query, active or archived".to_owned(),
            BoardSearch {
                states: Some(BTreeSet::from([CardState::Active, CardState::Archived])),
                ..every_card()
            },
        ),
        (
            "shared in backlog".to_owned(),
            BoardSearch {
                columns: names(&["backlog"]),
                ..search(Some("shared "))
            },
        ),
        (
            "lynx and shared, every word".to_owned(),
            BoardSearch {
                every_word: true,
                ..search(Some("lynx shared "))
            },
        ),
        ("lynx, an agent".to_owned(), agent(Some("lynx "))),
        ("shared, an agent".to_owned(), agent(Some("shared "))),
        ("no query, an agent".to_owned(), agent(None)),
        (
            "old and new words, an agent".to_owned(),
            agent(Some(format!("{OLD} {NEW} ").as_str())),
        ),
        (
            "lynx, the person, ideas withheld".to_owned(),
            BoardSearch {
                withheld: private(),
                ..search(Some("lynx "))
            },
        ),
    ]);

    for (case, req) in &cases {
        let before = mapped(&work);
        let compact = work.search_board(req, None).await.expect(case);
        let compact_mapped = mapped(&work) - before;
        let before = mapped(&work);
        let whole_page = work.search_board(&whole(req), None).await.expect(case);
        let whole_mapped = mapped(&work) - before;
        // A keyword case's read is guarded by its cost below; with no query
        // the page alone sends a search to the whole read.
        if req.query.is_none() {
            took_compact(case, compact_mapped, whole_mapped, head_mapped);
        }
        assert_eq!(
            whole_page.report.board_rows_read,
            if req.agent { 0 } else { head_rows },
            "{case}: control, the twin reads the whole board, and tells an agent no rows"
        );
        assert_eq!(
            compact.report.board_rows_read == 0,
            req.agent,
            "{case}: only an agent is told no rows: {:?}",
            compact.report
        );
        same(case, &compact, &whole_page);
    }

    // Paged: every page, and the cursor each hands on, is the same.
    for (case, query) in [
        ("no query, paged", None),
        ("shared, paged", keyword("shared ")),
    ] {
        let mut compact_req = BoardSearch {
            query,
            limit: NonZeroUsize::new(2),
            ..BoardSearch::default()
        };
        let mut whole_req = whole(&compact_req);
        let mut pages = 0;
        loop {
            let compact = work.search_board(&compact_req, None).await.expect(case);
            let whole_page = work.search_board(&whole_req, None).await.expect(case);
            same(&format!("{case} page {pages}"), &compact, &whole_page);
            pages += 1;
            match compact.next_cursor {
                Some(next) => {
                    compact_req.after = Some(next.clone());
                    whole_req.after = Some(next);
                }
                None => break,
            }
        }
        assert!(pages > 1, "{case}: the board must fill more than one page");
    }

    // The run's step card takes its column from its body on this read too.
    let step = work
        .search_board(
            &BoardSearch {
                query: keyword("bisonstep "),
                ..BoardSearch::default()
            },
            None,
        )
        .await
        .expect("step");
    assert_eq!(step.cards.len(), 1, "{step:?}");
    assert_eq!(step.cards[0].kind, CardKind::RunStep);
    assert_eq!(step.cards[0].column.as_deref(), Some("running"));
    assert_eq!(step.cards[0].reasons[0].field, MatchField::StepKey);

    // Guard: the searches above took the compact read, or every comparison
    // was the whole read against itself. One card's word reads far less.
    let narrow = work
        .search_board(
            &BoardSearch {
                query: keyword("quokka "),
                ..BoardSearch::default()
            },
            None,
        )
        .await
        .expect("narrow");
    assert_eq!(narrow.matched, 1);
    assert!(
        narrow.report.board_rows_read < head_rows,
        "a one-card word must not read the whole board: {} of {head_rows}",
        narrow.report.board_rows_read
    );
}

/// What an agent may not see, nowhere in what it gets back.
fn never_seen(case: &str, page: &BoardSearchPage, word: &str) {
    assert!(page.cards.is_empty(), "{case}: agent got a hit: {page:?}");
    assert_eq!(page.matched, 0, "{case}: agent got a match count: {page:?}");
    assert_eq!(
        page.report.keyword_hits_read, 0,
        "{case}: agent got a count of index hits: {page:?}"
    );
    assert_eq!(
        page.report.metadata_only_hits, 0,
        "{case}: agent got a count of index hits: {page:?}"
    );
    let shown = serde_json::to_string(page).expect("page as json");
    assert!(
        !shown.contains(word),
        "{case}: the word reached the agent: {shown}"
    );
}

/// A card in a private column, a file on its thread, and the words an
/// automatic question kept from a card's private era are neither returned
/// nor counted for an agent, on the compact read and on the whole one.
#[tokio::test]
async fn an_agent_search_never_returns_or_counts_a_private_row_on_either_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let files = tempfile::tempdir().expect("files");
    let work = open(&dir).await;
    board(&work, &files).await;
    let before = mapped(&work);
    let head_rows = work.head().await.expect("head").rows_read();
    let head_mapped = mapped(&work) - before;

    for word in [SECRET, SECRET_FILE, OLD] {
        // The whole read three ways: a last word still being typed, and a
        // whole word with every state asked for.
        let reads = [
            ("compact", format!("{word} "), None, false),
            ("whole, typing", word.to_owned(), None, true),
            (
                "whole, every state",
                format!("{word} "),
                every_state(),
                true,
            ),
        ];
        for (read, text, states, whole_read) in reads {
            let case = format!("{word}, {read}");
            let person = work
                .search_board(
                    &BoardSearch {
                        query: keyword(&text),
                        states: states.clone(),
                        ..BoardSearch::default()
                    },
                    None,
                )
                .await
                .expect(&case);
            // Control: the word is on the board and the person finds it, so
            // a zero below is the rule, not an empty index.
            assert_eq!(person.cards.len(), 1, "{case}: person: {person:?}");
            assert!(person.report.keyword_hits_read >= 1, "{case}: {person:?}");
            assert_eq!(
                person.report.board_rows_read == head_rows,
                whole_read,
                "{case}: this case must take the read it names: {:?}",
                person.report
            );

            let before = mapped(&work);
            let agent = work
                .search_board(
                    &BoardSearch {
                        query: keyword(&text),
                        states,
                        withheld: private(),
                        agent: true,
                        ..BoardSearch::default()
                    },
                    None,
                )
                .await
                .expect(&case);
            let agent_mapped = mapped(&work) - before;
            never_seen(&case, &agent, word);
            assert_eq!(
                agent.report.board_rows_read, 0,
                "{case}: an agent is told no rows read: {:?}",
                agent.report
            );
            assert_eq!(
                agent_mapped >= head_mapped,
                whole_read,
                "{case}: the agent must take the read it names: \
                 {agent_mapped} mapped, the head maps {head_mapped}"
            );
        }
    }

    // Nothing an agent gets back on the compact read depends on a private
    // match: its whole page, every count and the rows read included, is the
    // page for a word found nowhere on this board. Otherwise a count tells
    // the agent the word is on a private row.
    let agent = |text: String| BoardSearch {
        query: keyword(&text),
        withheld: private(),
        agent: true,
        ..BoardSearch::default()
    };
    let before = mapped(&work);
    let nowhere = work
        .search_board(&agent("zyxnowhereword ".to_owned()), None)
        .await
        .expect("a word found nowhere");
    let nowhere_mapped = mapped(&work) - before;
    assert!(
        nowhere_mapped < head_mapped,
        "control: a word found nowhere takes the compact read: \
         {nowhere_mapped} mapped, the head maps {head_mapped}"
    );
    for word in [SECRET, SECRET_FILE, OLD] {
        let before = mapped(&work);
        let page = work
            .search_board(&agent(format!("{word} ")), None)
            .await
            .expect(word);
        let word_mapped = mapped(&work) - before;
        assert!(
            word_mapped < head_mapped,
            "{word}: control, the compact read was taken: \
             {word_mapped} mapped, the head maps {head_mapped}"
        );
        assert_eq!(
            page, nowhere,
            "{word}: an agent's page must not tell a private match from none"
        );
    }

    // The private card is not counted on the board either, on either read.
    // The page every card fits on keeps the first search on the compact
    // read; Waiting sends the second to the whole one.
    let person = work
        .search_board(&every_card(), None)
        .await
        .expect("person");
    for (states, whole_read) in [(None, false), (every_state(), true)] {
        let before = mapped(&work);
        let agent = work
            .search_board(
                &BoardSearch {
                    states,
                    withheld: private(),
                    agent: true,
                    ..every_card()
                },
                None,
            )
            .await
            .expect("agent");
        let agent_mapped = mapped(&work) - before;
        // The whole read of a search with no query maps the head and nothing
        // more, so any other number is the compact read.
        assert_eq!(
            agent_mapped == head_mapped,
            whole_read,
            "on the board: the agent must take the read it names: \
             {agent_mapped} mapped, the head maps {head_mapped}"
        );
        assert_eq!(
            agent.report.on_board + 1,
            person.report.on_board,
            "the private card alone is left out: {agent:?}"
        );
        assert!(agent.cards.iter().all(|c| c.key != "p"), "{agent:?}");
    }
}

/// A decision `settings.db` holds on a request moves its card to the decided
/// column before the answer lands. The compact read lays it over every card's
/// facts exactly as the whole board read lays it over the board: here it
/// takes a private card into an open column, for an agent and the person.
#[tokio::test]
async fn compact_search_follows_a_decision_ahead_as_the_whole_board_read() {
    use hylla_settings::{SettingsDb, SettingsDecision};
    use hylla_work::AskedChange;
    use hylla_work::settings_request::decided_column;

    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
    let settings = SettingsDb::open(root.join("settings.db"))
        .await
        .expect("settings.db");
    settings
        .board_column_add("ideas", Some("Ideas"))
        .await
        .expect("add");
    settings
        .board_column_set_private("ideas", true)
        .await
        .expect("private");

    let secret = card(
        &work,
        "secret",
        "ideas",
        "decided plan",
        &format!("the {SECRET} plan"),
    )
    .await;
    // Enough other threads that the whole board read costs more than the
    // compact one, so the guard below can tell the two apart.
    for i in 0..8 {
        let other = card(&work, &format!("o{i}"), "backlog", "other", "another plan").await;
        note(
            &work,
            WorkNodeKind::Comment,
            &format!("o{i}-c"),
            &other,
            "a remark",
        )
        .await;
    }
    let copy = settings.scratch_copy().await.expect("copy");
    copy.db()
        .setting_set("probe.ahead", &serde_json::json!(true))
        .await
        .expect("write the copy");
    let changes = copy.changes().await.expect("compare");
    let asked = work
        .ask_settings(
            &secret.id,
            NewQuestion {
                key: "ahead".to_owned(),
                author: orch(),
                title: "Approve changing Probe?".to_owned(),
                body: "One setting.".to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            AskedChange {
                reason: None,
                calls: Vec::new(),
                changes: changes.clone(),
            },
            &limits(),
        )
        .await
        .expect("ask");
    // Recorded in settings.db alone: the answer and the move are still ahead.
    settings
        .settings_request_decide(asked.id.as_str(), SettingsDecision::Approve, &changes)
        .await
        .expect("record the decision");
    let done = decided_column(&settings).await.expect("decided column");
    assert!(
        !private().contains(&done),
        "the decided column must be open, or the agent case proves nothing: {done}"
    );

    let text = format!("{SECRET} ");
    let agent = BoardSearch {
        withheld: private(),
        agent: true,
        ..search(Some(text.as_str()))
    };
    for (case, req) in [
        ("agent", agent.clone()),
        ("person", search(Some(text.as_str()))),
        (
            "agent, no query",
            BoardSearch {
                withheld: private(),
                agent: true,
                ..every_card()
            },
        ),
    ] {
        let before = mapped(&work);
        let compact = work
            .search_board_deciding(&req, None, Some(&settings))
            .await
            .expect(case);
        let compact_mapped = mapped(&work) - before;
        let before = mapped(&work);
        let whole_page = work
            .search_board_deciding(&whole(&req), None, Some(&settings))
            .await
            .expect(case);
        let whole_mapped = mapped(&work) - before;
        same(case, &compact, &whole_page);
        // An agent is told no rows read, so the file's own counters show its
        // read. With no query, a page of every card reads every thread, which
        // need not cost less than the whole read on a board this small, so
        // only a different cost shows the compact read was taken.
        if req.query.is_none() {
            assert_ne!(
                compact_mapped, whole_mapped,
                "{case}: the compact read was taken: {compact_mapped} mapped vs {whole_mapped}"
            );
        } else {
            assert!(
                compact_mapped < whole_mapped,
                "{case}: the compact read was taken: {compact_mapped} mapped vs {whole_mapped}"
            );
            if req.agent {
                assert_eq!(compact.report.board_rows_read, 0, "{case}");
                assert_eq!(whole_page.report.board_rows_read, 0, "{case}");
            } else {
                assert!(
                    compact.report.board_rows_read < whole_page.report.board_rows_read,
                    "{case}: the compact read was taken: {:?} vs {:?}",
                    compact.report,
                    whole_page.report
                );
            }
        }
        let decided = compact
            .cards
            .iter()
            .find(|c| c.key == "secret")
            .unwrap_or_else(|| panic!("{case}: the decided card is returned: {compact:?}"));
        assert_eq!(decided.column.as_deref(), Some(done.as_str()), "{case}");
    }

    // Control: without the decision the card is private to an agent.
    let before = work.search_board(&agent, None).await.expect("before");
    never_seen("no decision", &before, SECRET);
}

/// A search with no query on a page of `limit`, or for `query` on it.
fn paged(query: Option<BoardQuery>, limit: usize) -> BoardSearch {
    BoardSearch {
        query,
        limit: NonZeroUsize::new(limit),
        ..BoardSearch::default()
    }
}

/// A cursor names the write its page was read at. After a later write the
/// compact read refuses it, as the whole read does: an offset into a board
/// that has moved can skip or repeat a card.
#[tokio::test]
async fn a_cursor_from_before_a_write_is_refused_on_the_compact_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let files = tempfile::tempdir().expect("files");
    let work = open(&dir).await;
    board(&work, &files).await;
    let head_rows = work.head().await.expect("head").rows_read();

    let mut cursors = Vec::new();
    for (case, query) in [("no query", None), ("shared", keyword("shared "))] {
        let page = work
            .search_board(&paged(query.clone(), 2), None)
            .await
            .expect(case);
        // The whole read refuses a stale cursor too, so only this guard shows
        // the refusal below comes from the compact read.
        let whole_page = work
            .search_board(&whole(&paged(query.clone(), 2)), None)
            .await
            .expect(case);
        told_compact(case, &page, &whole_page, head_rows);
        let next = page
            .next_cursor
            .unwrap_or_else(|| panic!("{case}: the board must fill more than one page"));
        // Control: the cursor is good until the board moves.
        work.search_board(
            &BoardSearch {
                after: Some(next.clone()),
                ..paged(query.clone(), 2)
            },
            None,
        )
        .await
        .expect(case);
        cursors.push((case, query, next));
    }

    card(
        &work,
        "late",
        "backlog",
        "late card",
        "written after the pages",
    )
    .await;
    for (case, query, next) in cursors {
        let refused = work
            .search_board(
                &BoardSearch {
                    after: Some(next),
                    ..paged(query, 2)
                },
                None,
            )
            .await;
        assert!(
            matches!(refused, Err(WorkError::SearchCursorStale { .. })),
            "{case}: a cursor from before the write must be refused: {refused:?}"
        );
    }
}

/// A card a state filter leaves out is counted as left out by its state on
/// the compact read, with a query and without one.
#[tokio::test]
async fn the_compact_read_counts_the_card_a_state_filter_leaves_out() {
    let dir = tempfile::tempdir().expect("tempdir");
    let files = tempfile::tempdir().expect("files");
    let work = open(&dir).await;
    board(&work, &files).await;
    let head_rows = work.head().await.expect("head").rows_read();

    for (case, query) in [("no query", None), ("shared", keyword("shared "))] {
        let page = work
            .search_board(
                &BoardSearch {
                    states: Some(BTreeSet::from([CardState::Active])),
                    ..paged(query.clone(), COMPACT_PAGE)
                },
                None,
            )
            .await
            .expect(case);
        // The whole read counts the left-out card too, so only this guard
        // shows the count below comes from the compact read.
        let whole_page = work
            .search_board(&whole(&paged(query, COMPACT_PAGE)), None)
            .await
            .expect(case);
        told_compact(case, &page, &whole_page, head_rows);
        assert_eq!(
            page.report.not_in_states, 1,
            "{case}: the one archived card, and only it: {:?}",
            page.report
        );
        assert!(
            page.cards.iter().all(|c| c.key != "d"),
            "{case}: the archived card is left out: {page:?}"
        );
    }
}

/// Only in the text of the card the rows-read cases hit.
const CARD_WORD: &str = "zyxcardword";
/// Only in a comment on that card.
const COMMENT_WORD: &str = "zyxcommentword";
/// In a comment on that card and in the name of a file on that comment.
const TWIN_WORD: &str = "zyxtwinword";
/// Only in the name of a file on another comment on that card.
const FILE_WORD: &str = "zyxfileword";

/// The rows a person is told the search for `word` read, or, with no word,
/// a page of one card read. Every case here returns the card `m-hit` first.
async fn person_rows(work: &WorkGraph, word: Option<&str>) -> usize {
    let req = match word {
        Some(word) => search(Some(format!("{word} ").as_str())),
        None => paged(None, 1),
    };
    let page = work.search_board(&req, None).await.expect("search");
    assert_eq!(
        page.cards.first().map(|c| c.key.as_str()),
        Some("m-hit"),
        "{word:?}: control, the case reads the card it names: {page:?}"
    );
    if word.is_some() {
        assert_eq!(page.matched, 1, "{word:?}: {page:?}");
    }
    page.report.board_rows_read
}

/// A person is told every row the compact read read: each card's facts, the
/// edges walked from the hits toward their cards, and the threads read. One
/// more card on the board is one more fact; a hit off the card's own row
/// costs the edges to its card; two hits on one thread walk it once.
#[tokio::test]
async fn a_person_is_told_the_facts_the_walk_and_the_threads_the_compact_read_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let files = tempfile::tempdir().expect("files");
    let work = open(&dir).await;
    let hit = card(
        &work,
        "m-hit",
        "backlog",
        "a plan",
        &format!("the {CARD_WORD} body"),
    )
    .await;
    note(
        &work,
        WorkNodeKind::Comment,
        "m-c1",
        &hit,
        &format!("a {COMMENT_WORD} remark"),
    )
    .await;
    let twin = note(
        &work,
        WorkNodeKind::Comment,
        "m-c2",
        &hit,
        &format!("a {TWIN_WORD} remark"),
    )
    .await;
    attach(&work, &files, &twin, &format!("{TWIN_WORD}.txt")).await;
    let filed = note(&work, WorkNodeKind::Comment, "m-c3", &hit, "see the file").await;
    attach(&work, &files, &filed, &format!("{FILE_WORD}.txt")).await;
    // A second card, so the facts are more than one row.
    card(&work, "n-plain", "backlog", "a plan", "nothing here").await;

    let on_card = person_rows(&work, Some(CARD_WORD)).await;
    let on_comment = person_rows(&work, Some(COMMENT_WORD)).await;
    assert!(
        on_comment > on_card,
        "a hit on a comment reads the edge to its card: {on_comment} vs {on_card} for the card's own row"
    );
    // The file's walk passes through its comment, so both read the same
    // edges: one from the file, one from the comment.
    let on_twin = person_rows(&work, Some(TWIN_WORD)).await;
    let on_file = person_rows(&work, Some(FILE_WORD)).await;
    assert_eq!(
        on_twin, on_file,
        "a comment and its file both hit walk the comment once"
    );

    let no_query = person_rows(&work, None).await;
    card(&work, "z-plain", "backlog", "a plan", "nothing here").await;
    assert_eq!(
        person_rows(&work, Some(CARD_WORD)).await,
        on_card + 1,
        "keyword: one more card on the board is one more fact read"
    );
    assert_eq!(
        person_rows(&work, None).await,
        no_query + 1,
        "no query: one more card on the board is one more fact read"
    );
}

/// An automatic question stores its card's words from when it was asked,
/// which an agent never reads. A hit on those words alone reads no thread for
/// an agent, so its search maps fewer rows than the person's, which reads the
/// card's thread to rank the hit.
#[tokio::test]
async fn an_agent_reads_no_thread_for_a_hit_only_an_automatic_question_holds() {
    let dir = tempfile::tempdir().expect("tempdir");
    let files = tempfile::tempdir().expect("files");
    let work = open(&dir).await;
    board(&work, &files).await;
    let head_rows = work.head().await.expect("head").rows_read();

    let text = format!("{OLD} ");
    let person = search(Some(text.as_str()));
    let agent = BoardSearch {
        withheld: private(),
        agent: true,
        ..person.clone()
    };

    let before = mapped(&work);
    let seen = work.search_board(&person, None).await.expect("person");
    let person_mapped = mapped(&work) - before;
    assert_eq!(
        seen.cards.len(),
        1,
        "control: the person finds the card through its question: {seen:?}"
    );
    assert!(
        seen.report.board_rows_read < head_rows,
        "control: the person's search takes the compact read: {:?}",
        seen.report
    );

    let before = mapped(&work);
    let hidden = work.search_board(&agent, None).await.expect("agent");
    let agent_mapped = mapped(&work) - before;
    never_seen("agent", &hidden, OLD);
    assert_eq!(
        hidden.report.board_rows_read, 0,
        "an agent is told no rows: {:?}",
        hidden.report
    );
    assert!(
        agent_mapped < person_mapped,
        "the agent must read no thread for the question's stored words: \
         {agent_mapped} mapped vs the person's {person_mapped}"
    );
}

/// Only in a follow-up question on an open card.
const FOLLOW_UP_WORD: &str = "zyxfollowupword";

/// A follow-up question is caused by the question it replies to, not by its
/// card, so it holds its asker's own words, and an agent finds them on the
/// compact read as on the whole one.
#[tokio::test]
async fn an_agent_finds_a_follow_up_question_on_an_open_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let open_card = card(&work, "f", "backlog", "a plan", "plain words").await;
    // Other threads, so the whole read maps more than the compact one and
    // the guard below can tell the two apart.
    for i in 0..8 {
        let other = card(&work, &format!("o{i}"), "backlog", "other", "another plan").await;
        note(
            &work,
            WorkNodeKind::Comment,
            &format!("o{i}-c"),
            &other,
            "a remark",
        )
        .await;
    }
    let first = ask(&work, "f-q", &open_card, "which way now").await;
    let follow = work
        .follow_up(
            &first.id,
            NewQuestion {
                key: "f-q2".to_owned(),
                author: orch(),
                title: "Which way".to_owned(),
                body: format!("is {FOLLOW_UP_WORD} the way"),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            &limits(),
            &[],
        )
        .await
        .expect("follow-up question");

    let before = mapped(&work);
    drop(work.head().await.expect("head"));
    let head_mapped = mapped(&work) - before;

    let text = format!("{FOLLOW_UP_WORD} ");
    let agent = BoardSearch {
        withheld: private(),
        agent: true,
        ..search(Some(text.as_str()))
    };
    let before = mapped(&work);
    let found = work.search_board(&agent, None).await.expect("agent");
    let found_mapped = mapped(&work) - before;
    assert!(
        found_mapped < head_mapped,
        "control: the compact read was taken: {found_mapped} mapped, the head maps {head_mapped}"
    );
    assert_eq!(
        found.report.board_rows_read, 0,
        "an agent is told no rows: {:?}",
        found.report
    );
    assert_eq!(found.cards.len(), 1, "agent, follow-up: {found:?}");
    assert_eq!(found.cards[0].id, open_card.id);
    assert!(
        found.cards[0]
            .reasons
            .iter()
            .any(|r| r.field == MatchField::Question && r.node == follow.id),
        "the follow-up matched: {found:?}"
    );
    let whole_page = work
        .search_board(&whole(&agent), None)
        .await
        .expect("whole");
    same("follow-up, an agent", &found, &whole_page);
}

/// In the name of every file on the card the hand-over cases hit.
const MANY_FILE: &str = "zyxmanyfile";

/// Past this many keyword hits the compact read hands a search to the whole
/// read before it reads any card's facts (the search's own bound, private to
/// it).
const WHOLE_READ_FROM_HITS: usize = 1_024;

/// Reader operations `req` runs, and its page.
async fn reads_of(work: &WorkGraph, req: &BoardSearch) -> (usize, BoardSearchPage) {
    work.observe_reads(true).expect("the file's reader");
    let page = work.search_board(req, None).await.expect("search");
    let reads = work.observe_reads(false).expect("the file's reader").len();
    (reads, page)
}

/// At exactly the hits bound the compact read still reads the cards' facts
/// before it takes the whole read; one hit past it, it hands over first and
/// reads no facts. Each case is set against the same search sent straight
/// to the whole read, so only the facts read tell the two apart.
#[tokio::test]
async fn the_hits_bound_hands_over_before_the_facts_only_past_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let files = tempfile::tempdir().expect("files");
    let work = open(&dir).await;
    let policy = AttachPolicy::new(std::num::NonZeroU64::new(1024).expect("non-zero"));
    let file = |i: usize| {
        let path = files.path().join(format!("{MANY_FILE}.{i:04}.txt"));
        std::fs::write(&path, b"notes").expect("file");
        AttachmentFile::probe(&path, Some("text/plain"), &policy).expect("probe")
    };

    // Most of the files in one write, so the board is built in a few writes.
    let mut made = WHOLE_READ_FROM_HITS - 32;
    let (held, _) = work
        .create_card_with_files(
            NewCard {
                key: "many".to_owned(),
                author: orch(),
                title: "a plan".to_owned(),
                column: "backlog".to_owned(),
                body: "plain words".to_owned(),
                to: Vec::new(),
            },
            &columns(),
            (0..made).map(&file).collect(),
        )
        .await
        .expect("card with files");
    let req = search(Some(format!("{MANY_FILE} ").as_str()));
    let twin = whole(&req);
    let hits = work
        .search_board(&twin, None)
        .await
        .expect("count the hits")
        .report
        .keyword_hits_read;
    assert!(
        hits <= WHOLE_READ_FROM_HITS,
        "the first write must stay under the bound: {hits} hits"
    );
    for _ in hits..WHOLE_READ_FROM_HITS {
        work.attach(&held.id, orch(), file(made))
            .await
            .expect("attach");
        made += 1;
    }

    let mut gaps = Vec::new();
    for hits in [WHOLE_READ_FROM_HITS, WHOLE_READ_FROM_HITS + 1] {
        if hits > WHOLE_READ_FROM_HITS {
            work.attach(&held.id, orch(), file(made))
                .await
                .expect("attach");
            made += 1;
        }
        let (compact_reads, compact) = reads_of(&work, &req).await;
        let (whole_reads, plain) = reads_of(&work, &twin).await;
        assert_eq!(
            plain.report.keyword_hits_read, hits,
            "control: the board holds the hits this case names"
        );
        same(&format!("{hits} hits"), &compact, &plain);
        gaps.push((compact_reads, whole_reads));
    }
    let &[(at_compact, at_whole), (past_compact, past_whole)] = gaps.as_slice() else {
        unreachable!("two cases were run");
    };
    // compact - whole at the bound must exceed compact - whole past it, by
    // the facts read; written as sums, so no count goes below zero.
    assert!(
        at_compact + past_whole > past_compact + at_whole,
        "at the bound the facts are read, past it they are not: \
         at {at_compact} vs {at_whole} reads, past {past_compact} vs {past_whole}"
    );
}

/// The board's own scope in `work.db`.
fn work_scope() -> Scope {
    Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("work artifact"))
}

/// Only in the body of a workflow run, a row that holds no card text.
const RUN_WORD: &str = "zyxrunword";

/// A run's row is in the keyword index, as every work row is, but holds no
/// card text, so no reader is told of a hit on it: not a count, not a match.
/// Were the drain to read every kind, an agent would be counted hits on rows
/// it never reads as card text (a receipt, a draft, a notice), so its count
/// would follow text it may not see.
#[tokio::test]
async fn a_word_only_a_row_without_card_text_holds_is_never_counted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let files = tempfile::tempdir().expect("files");
    let work = open(&dir).await;
    board(&work, &files).await;
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Run,
            key: "runner".to_owned(),
            author: orch(),
            body: format!("the {RUN_WORD} workflow"),
            to: Vec::new(),
        },
        &[],
    )
    .await
    .expect("run");

    // Control: the index holds the run's word, so a zero below is the kind
    // filter, not an empty index.
    let indexed = work
        .storage()
        .search(SearchQuery {
            query: RUN_WORD.to_owned(),
            scope: Some(work_scope()),
            ..SearchQuery::default()
        })
        .await
        .expect("index read");
    assert!(
        indexed
            .items
            .iter()
            .any(|hit| hit.kind.as_str() == WorkNodeKind::Run.as_str()),
        "control: the run's row is in the index: {indexed:?}"
    );

    let text = format!("{RUN_WORD} ");
    let person = search(Some(text.as_str()));
    let agent = BoardSearch {
        withheld: private(),
        agent: true,
        ..person.clone()
    };
    for (case, req) in [
        ("person", person.clone()),
        ("person, whole read", whole(&person)),
        ("agent", agent.clone()),
        ("agent, whole read", whole(&agent)),
    ] {
        let page = work.search_board(&req, None).await.expect(case);
        never_seen(case, &page, RUN_WORD);
    }

    // An agent's page for the run's word is the page for a word found
    // nowhere.
    let nowhere = work
        .search_board(
            &BoardSearch {
                query: keyword("zyxnowhereword "),
                ..agent.clone()
            },
            None,
        )
        .await
        .expect("a word found nowhere");
    let page = work.search_board(&agent, None).await.expect("agent");
    assert_eq!(
        page, nowhere,
        "an agent's page must not tell a run's word from none"
    );
}

/// Only in the text of a row of another scope in the same file.
const FOREIGN_WORD: &str = "zyxforeignword";

/// A row of another scope in the same `work.db` is never a hit: the search
/// asks the index for this board's scope alone. Were it asked for every
/// scope, the foreign hit would reach the ranking, which refuses it, and every
/// search for its word would fail.
#[tokio::test]
async fn a_row_of_another_scope_in_the_file_never_reaches_a_search() {
    let dir = tempfile::tempdir().expect("tempdir");
    let files = tempfile::tempdir().expect("files");
    let work = open(&dir).await;
    board(&work, &files).await;

    let other = ArtifactRef::new("foreign.work", "other").expect("foreign artifact");
    let scope = Scope::Artifact(other.clone());
    let row = Node {
        core: NodeCore {
            id: NodeIdBuilder::new(&other)
                .segment("comment")
                .segment("foreign-item")
                .build(),
            scope: scope.clone(),
            kind: WorkNodeKind::Comment.as_str().into(),
            name: "foreign-item".into(),
            locator: None,
            content: Some(format!("the {FOREIGN_WORD} remark")),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(Snapshot::committed(1).expect("first write")),
        enrichment: None,
    };
    work.storage()
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![row],
            edges: Vec::new(),
        })
        .await
        .expect("a foreign row in the same file");

    // Control: the index holds the foreign word, so a zero below is the scope
    // filter, not an empty index.
    let indexed = work
        .storage()
        .search(SearchQuery {
            query: FOREIGN_WORD.to_owned(),
            scope: Some(scope),
            ..SearchQuery::default()
        })
        .await
        .expect("index read");
    assert_eq!(
        indexed.items.len(),
        1,
        "control: the foreign row is in the index: {indexed:?}"
    );

    let text = format!("{FOREIGN_WORD} ");
    let person = search(Some(text.as_str()));
    let agent = BoardSearch {
        withheld: private(),
        agent: true,
        ..person.clone()
    };
    for (case, req) in [
        ("person", person.clone()),
        ("person, whole read", whole(&person)),
        ("agent", agent.clone()),
        ("agent, whole read", whole(&agent)),
    ] {
        let page = work
            .search_board(&req, None)
            .await
            .unwrap_or_else(|e| panic!("{case}: a foreign row must not fail the search: {e:?}"));
        never_seen(case, &page, FOREIGN_WORD);
    }
}

/// Index reads a store will answer for one search before it refuses: far
/// past any drain here, so one that asks the same page again is caught, and
/// finite, so the failing run ends instead of hanging.
const MAX_ASKS: usize = 100;

/// A comment `Interposed` writes on its first index read, through a second
/// handle on the same file: a write that lands after the search pinned its
/// write and before its keyword drain reads the index.
struct LateWrite {
    writer: WorkGraph,
    on: NodeId,
    key: String,
    body: String,
}

/// Every storage call passed through to the real store `inner`, with the
/// keyword index reads counted; each index page capped at `page_cap` rows,
/// as a store may answer fewer rows than asked; and `late` written before the
/// first index read is answered.
struct Interposed {
    inner: Arc<dyn Storage>,
    asks: AtomicUsize,
    page_cap: Option<NonZeroU32>,
    late: tokio::sync::Mutex<Option<LateWrite>>,
}

impl Interposed {
    fn asks(&self) -> usize {
        self.asks.load(Ordering::SeqCst)
    }

    fn reset(&self) {
        self.asks.store(0, Ordering::SeqCst);
    }
}

/// A second handle on the `work.db` in `dir`, through [`Interposed`].
async fn interposed(
    dir: &tempfile::TempDir,
    page_cap: Option<NonZeroU32>,
    late: Option<LateWrite>,
) -> (Arc<Interposed>, WorkGraph) {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    let sqlite = hylla_work::open_sqlite_at(&path, &cascade())
        .await
        .expect("open work storage");
    let store = Arc::new(Interposed {
        inner: Arc::new(sqlite),
        asks: AtomicUsize::new(0),
        page_cap,
        late: tokio::sync::Mutex::new(late),
    });
    let work = WorkGraph::from_storage(Arc::clone(&store) as Arc<dyn Storage>)
        .await
        .expect("work graph over the interposed store");
    (store, work)
}

/// Only in the names of the files on the card the one-read case hits.
const PAGE_FILE: &str = "zyxpagefile";

/// More hits than the store's own default page (20 rows), and fewer than the
/// compact read's thread bound, so the search stays compact.
const PAGE_HITS: usize = 41;

/// The keyword drain asks the index for the whole match in one read, on the
/// compact read and the whole one. Each further page re-runs the whole
/// match, so a drain left at the store's default page would ask three times
/// here, and on a large board a search would cost the square of its hits.
#[tokio::test]
async fn the_keyword_drain_reads_the_whole_match_in_one_index_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let files = tempfile::tempdir().expect("files");
    let work = open(&dir).await;
    let policy = AttachPolicy::new(std::num::NonZeroU64::new(1024).expect("non-zero"));
    let file = |i: usize| {
        let path = files.path().join(format!("{PAGE_FILE}.{i:02}.txt"));
        std::fs::write(&path, b"notes").expect("file");
        AttachmentFile::probe(&path, Some("text/plain"), &policy).expect("probe")
    };
    work.create_card_with_files(
        NewCard {
            key: "paged".to_owned(),
            author: orch(),
            title: "a plan".to_owned(),
            column: "backlog".to_owned(),
            body: "plain words".to_owned(),
            to: Vec::new(),
        },
        &columns(),
        (0..PAGE_HITS).map(&file).collect(),
    )
    .await
    .expect("card with files");
    card(&work, "other", "backlog", "other", "another plan").await;

    let (store, through) = interposed(&dir, None, None).await;
    let req = search(Some(format!("{PAGE_FILE} ").as_str()));
    for (case, req) in [("compact", req.clone()), ("whole read", whole(&req))] {
        store.reset();
        let page = through.search_board(&req, None).await.expect(case);
        // Control: the match is wider than the store's default page, so one
        // read and several are told apart.
        assert_eq!(
            page.report.keyword_hits_read, PAGE_HITS,
            "{case}: control, every file is a hit: {:?}",
            page.report
        );
        assert_eq!(page.matched, 1, "{case}: {page:?}");
        assert_eq!(
            store.asks(),
            1,
            "{case}: the whole match must come from one index read"
        );
    }
}

/// A store may answer fewer rows than a page asks. The drain then follows
/// each page's cursor to the end, and the answer is the one an uncapped
/// store gives. A drain that asked from the start again would read its first
/// page until the store refused.
#[tokio::test]
async fn a_store_that_answers_one_row_a_page_is_drained_to_the_end() {
    let dir = tempfile::tempdir().expect("tempdir");
    let files = tempfile::tempdir().expect("files");
    let work = open(&dir).await;
    board(&work, &files).await;
    let (store, through) = interposed(&dir, NonZeroU32::new(1), None).await;

    let req = search(Some("lynx "));
    let agent = BoardSearch {
        withheld: private(),
        agent: true,
        ..req.clone()
    };
    for (case, req) in [
        ("person", req.clone()),
        ("person, whole read", whole(&req)),
        ("agent", agent.clone()),
    ] {
        store.reset();
        let capped = through.search_board(&req, None).await.expect(case);
        let asks = store.asks();
        let plain = work.search_board(&req, None).await.expect(case);
        // Control: the match spans several capped pages.
        assert!(
            asks > 1,
            "{case}: control, the match spans several pages: {asks} asks"
        );
        same(case, &capped, &plain);
    }
}

/// Only in a comment written on the private card while a search runs.
const LATE_WORD: &str = "zyxlateword";

/// A search reads the index at the write it pinned first. A comment written
/// on a private card after that pin, before the keyword drain reads the
/// index, is neither returned nor counted for an agent: its walk to its card
/// reads edges at the pin, so it would be counted as a hit on no card, and
/// the agent's count would follow private text.
#[tokio::test]
async fn a_comment_written_after_the_pin_is_never_counted_for_an_agent() {
    let dir = tempfile::tempdir().expect("tempdir");
    let files = tempfile::tempdir().expect("files");
    let work = open(&dir).await;
    board(&work, &files).await;
    let private_card = work
        .search_board(
            &BoardSearch {
                query: keyword(&format!("{SECRET} ")),
                ..BoardSearch::default()
            },
            None,
        )
        .await
        .expect("the private card")
        .cards
        .into_iter()
        .find(|c| c.key == "p")
        .expect("the private card is on the board");
    let late = LateWrite {
        writer: open(&dir).await,
        on: private_card.id.clone(),
        key: "p-late".to_owned(),
        body: format!("a {LATE_WORD} remark"),
    };
    let (store, through) = interposed(&dir, None, Some(late)).await;

    let text = format!("{LATE_WORD} ");
    let agent = BoardSearch {
        withheld: private(),
        agent: true,
        ..search(Some(text.as_str()))
    };
    let page = through.search_board(&agent, None).await.expect("agent");
    // Control: the comment was written while this search ran.
    assert!(
        store.late.lock().await.is_none(),
        "control: the late comment was written during the search"
    );
    never_seen("agent, comment after the pin", &page, LATE_WORD);

    // Control: the comment holds the word, so the zero above is the pin, not
    // an empty index.
    let person = work
        .search_board(&search(Some(text.as_str())), None)
        .await
        .expect("person");
    assert_eq!(
        person
            .cards
            .iter()
            .map(|c| c.key.as_str())
            .collect::<Vec<_>>(),
        ["p"],
        "control: the person finds the late comment's card: {person:?}"
    );
}

#[async_trait]
impl Storage for Interposed {
    async fn ensure_schema(&self) -> Result<(), StorageError> {
        self.inner.ensure_schema().await
    }

    async fn upsert_artifact(&self, r: &ArtifactRef, m: &ArtifactMeta) -> Result<(), StorageError> {
        self.inner.upsert_artifact(r, m).await
    }

    async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, StorageError> {
        self.inner.get_artifact(r).await
    }

    async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), StorageError> {
        self.inner.delete_artifact(r).await
    }

    async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError> {
        self.inner.list_artifacts().await
    }

    async fn record_snapshot_version(
        &self,
        r: &ArtifactRef,
        mapping: &SnapshotVersion,
    ) -> Result<(), StorageError> {
        self.inner.record_snapshot_version(r, mapping).await
    }

    async fn snapshot_versions(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<SnapshotVersion>, StorageError> {
        self.inner.snapshot_versions(r).await
    }

    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        self.inner.apply(cs).await
    }

    async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        self.inner.apply_cas(cs, expect).await
    }

    async fn apply_cas_forward(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        self.inner.apply_cas_forward(cs, expect).await
    }

    async fn apply_forward(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        self.inner.apply_forward(cs).await
    }

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        self.inner.get_node(scope, id).await
    }

    fn work_pending_request_ids(
        &self,
        scope: Scope,
        at: Snapshot,
    ) -> BoxStream<'_, Result<NodeId, StorageError>> {
        self.inner.work_pending_request_ids(scope, at)
    }

    fn work_addressed_ids(
        &self,
        scope: Scope,
        at: Snapshot,
        recipients: Vec<String>,
    ) -> BoxStream<'_, Result<NodeId, StorageError>> {
        self.inner.work_addressed_ids(scope, at, recipients)
    }

    async fn work_recipient_removals(
        &self,
        scope: &Scope,
        card: &NodeId,
        at: Snapshot,
    ) -> Result<Vec<Vec<String>>, StorageError> {
        self.inner.work_recipient_removals(scope, card, at).await
    }

    async fn work_card_facts_of(
        &self,
        scope: &Scope,
        cards: &WorkCardSelection,
        at: Snapshot,
    ) -> Result<Vec<WorkCardFacts>, StorageError> {
        self.inner.work_card_facts_of(scope, cards, at).await
    }

    async fn work_cards_files_latest(
        &self,
        scope: &Scope,
        cards: &[NodeId],
        at: Snapshot,
    ) -> Result<Vec<(NodeId, Option<Snapshot>)>, StorageError> {
        self.inner.work_cards_files_latest(scope, cards, at).await
    }

    async fn get_node_at(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: Snapshot,
    ) -> Result<Node, StorageError> {
        self.inner.get_node_at(scope, id, at).await
    }

    async fn get_node_pairs(
        &self,
        scope: &Scope,
        pairs: &[(NodeId, Snapshot)],
    ) -> Result<Vec<Result<Node, StorageError>>, StorageError> {
        self.inner.get_node_pairs(scope, pairs).await
    }

    async fn first_opened_node_at(
        &self,
        scope: &Scope,
        kind: &str,
        at: Snapshot,
    ) -> Result<Option<Node>, StorageError> {
        self.inner.first_opened_node_at(scope, kind, at).await
    }

    fn nodes_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.inner.nodes_by_ids_at(scope, ids, at)
    }

    fn node_versions_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.inner.node_versions_by_ids_at(scope, ids, at)
    }

    fn work_validation_nodes_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.inner.work_validation_nodes_at(scope, ids, at)
    }

    fn edges_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        incoming: bool,
        kinds: &[String],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.inner.edges_by_ids_at(scope, ids, incoming, kinds, at)
    }

    async fn ensure_work_receipt_schema(&self) -> Result<(), StorageError> {
        self.inner.ensure_work_receipt_schema().await
    }

    async fn work_receipt_projection_state(
        &self,
        scope: &Scope,
    ) -> Result<WorkReceiptProjectionState, StorageError> {
        self.inner.work_receipt_projection_state(scope).await
    }

    async fn publish_work_receipt_routes(
        &self,
        scope: &Scope,
        generation: i64,
        routes: &[WorkReceiptRoute],
    ) -> Result<bool, StorageError> {
        self.inner
            .publish_work_receipt_routes(scope, generation, routes)
            .await
    }

    async fn publish_work_addressed_routes(
        &self,
        scope: &Scope,
        generation: i64,
        routes: &[WorkAddressedRoute],
    ) -> Result<bool, StorageError> {
        self.inner
            .publish_work_addressed_routes(scope, generation, routes)
            .await
    }

    async fn apply_work_addressed_forward(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
        routes: &[WorkAddressedRoute],
    ) -> Result<ApplyReport, StorageError> {
        self.inner
            .apply_work_addressed_forward(cs, expect, routes)
            .await
    }

    async fn work_addressed_projection_state(
        &self,
        scope: &Scope,
    ) -> Result<WorkReceiptProjectionState, StorageError> {
        self.inner.work_addressed_projection_state(scope).await
    }

    async fn apply_work_receipts_forward(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
        routes: &[WorkReceiptRoute],
    ) -> Result<ApplyReport, StorageError> {
        self.inner
            .apply_work_receipts_forward(cs, expect, routes)
            .await
    }

    fn work_receipt_edges_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        recipients: &[String],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.inner.work_receipt_edges_at(scope, ids, recipients, at)
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        self.inner.nodes(q)
    }

    fn node_ids(&self, q: NodeQuery) -> BoxStream<'_, Result<NodeId, StorageError>> {
        self.inner.node_ids(q)
    }

    fn open_nodes_with_id_prefix(
        &self,
        scope: &Scope,
        prefix: &str,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.inner.open_nodes_with_id_prefix(scope, prefix)
    }

    async fn nodes_page(
        &self,
        q: NodeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Node>, StorageError> {
        self.inner.nodes_page(q, limit, after).await
    }

    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.inner.edges(q)
    }

    async fn edges_page(
        &self,
        q: EdgeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Edge>, StorageError> {
        self.inner.edges_page(q, limit, after).await
    }

    async fn dep_drift(&self, r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError> {
        self.inner.dep_drift(r).await
    }

    async fn search(&self, mut q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
        let asked = self.asks.fetch_add(1, Ordering::SeqCst) + 1;
        if asked > MAX_ASKS {
            return Err(StorageError::Backend(
                format!("the search asked the index {asked} times").into(),
            ));
        }
        let late = self.late.lock().await.take();
        if let Some(late) = late {
            late.writer
                .create(
                    NewWorkNode {
                        kind: WorkNodeKind::Comment,
                        key: late.key,
                        author: orch(),
                        body: late.body,
                        to: Vec::new(),
                    },
                    &[(WorkEdgeKind::On, late.on)],
                )
                .await
                .map_err(|e| StorageError::Backend(format!("the late write: {e}").into()))?;
        }
        if let Some(cap) = self.page_cap {
            q.page_rows = Some(q.page_rows.map_or(cap, |rows| rows.min(cap)));
        }
        self.inner.search(q).await
    }

    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, StorageError> {
        self.inner.graph_head(scope).await
    }

    async fn high_water(&self, scope: &Scope) -> Result<Snapshot, StorageError> {
        self.inner.high_water(scope).await
    }

    fn vector(&self) -> Option<&dyn VectorIndex> {
        self.inner.vector()
    }
}
