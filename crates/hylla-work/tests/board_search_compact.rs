//! A search with no query and a small page, or with whole keywords alone, and no filter on
//! Waiting, reads every card's compact facts and only the threads of the cards
//! it matches or returns. It must answer exactly as the whole board read does,
//! and keep an agent from every private row the whole read keeps it from.
//!
//! The whole read is reached by asking for every state: every card is Active
//! or Archived, so the answer is the same, but Waiting needs every card's
//! questions. Real SQLite `work.db` and the store's real full-text index.

use std::collections::BTreeSet;
use std::num::NonZeroUsize;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{
    AttachPolicy, AttachmentFile, Author, BoardQuery, BoardSearch, BoardSearchPage, CardKind,
    CardState, DeclaredColumns, MatchField, NewCard, NewQuestion, NewWorkNode, WorkEdgeKind,
    WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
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
    WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph")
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
