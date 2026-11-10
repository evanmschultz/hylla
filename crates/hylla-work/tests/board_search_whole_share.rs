//! A search that must read most cards' threads never maps more rows or edges
//! than the whole board read of the same search. Past half the board the
//! threads alone map most of what the whole read does, on top of the cards'
//! facts and the walk from the hits, so the search takes the whole read, with
//! what it has already read handed over. That
//! hand-over answers exactly as a plain whole read, for the person and for an
//! agent. Real SQLite `work.db`; the counts are the file reader's own, and no
//! time is asserted.

use std::collections::BTreeSet;
use std::num::NonZeroUsize;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{
    AttachPolicy, AttachmentFile, Author, BoardQuery, BoardSearch, BoardSearchPage, CardState,
    DeclaredColumns, NewCard, NewWorkNode, WorkEdgeKind, WorkGraph, WorkLimits, WorkNode,
    WorkNodeKind,
};

/// In one comment on every card.
const EVERYWHERE: &str = "zyxcommonword";

/// In one comment on one card: the control the counters must tell apart.
const ONCE: &str = "zyxloneword";

/// Only in the private card's own text, and so in its automatic question.
const SECRET: &str = "zyxsecretword";

/// Only in the name of the file on the private card's comment.
const SECRET_FILE: &str = "zyxsecretfile";

/// In comments each on two cards, and in the private card's comment: fewer
/// hits than the compact read is always kept for, on more cards than that.
const TWIN: &str = "zyxtwinword";

/// What the search keeps the compact read for, whatever the board's size
/// (the search's own bound, private to it).
const COMPACT_ALWAYS_UP_TO: usize = 64;

/// Cards on the board, each with one comment: more than the compact read is
/// always kept for (64 threads), so the share of the board decides the read.
const CARDS: usize = 80;

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn orch() -> Author {
    Author::new("orchestrator").expect("author")
}

async fn board(dir: &tempfile::TempDir) -> WorkGraph {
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
    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph")
        .with_board_settings(&settings)
        .await
        .expect("board settings");
    let columns = DeclaredColumns::new(["backlog", "done"]).expect("declared columns");
    for i in 0..CARDS {
        let key = format!("c{i:03}");
        let card = work
            .create_card(
                NewCard {
                    key: key.clone(),
                    author: orch(),
                    title: format!("plan {i}"),
                    column: if i % 2 == 0 { "backlog" } else { "done" }.to_owned(),
                    body: "the body".to_owned(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("card");
        let body = if i == 0 {
            format!("a {EVERYWHERE} remark and a {ONCE} one")
        } else {
            format!("a {EVERYWHERE} remark")
        };
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: format!("{key}-c"),
                author: orch(),
                body,
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("comment");
    }
    work
}

/// Rows and edges the file's reader mapped while `req` ran, and its page.
async fn cost(work: &WorkGraph, req: &BoardSearch) -> ((u64, u64), BoardSearchPage) {
    let rows = || {
        (
            work.reader_payload_row_count()
                .expect("the file's row counter"),
            work.reader_edge_row_count()
                .expect("the file's edge counter"),
        )
    };
    let before = rows();
    let page = work.search_board(req, None).await.expect("search");
    let after = rows();
    ((after.0 - before.0, after.1 - before.1), page)
}

/// `req` as only the whole board read answers it: Waiting is asked for too.
/// Every card is Active or Archived as well, so the cards and counts are the
/// same as with no state asked.
fn whole(req: &BoardSearch) -> BoardSearch {
    BoardSearch {
        states: Some(BTreeSet::from([
            CardState::Active,
            CardState::Archived,
            CardState::Waiting,
        ])),
        ..req.clone()
    }
}

fn keyword(text: &str) -> BoardSearch {
    BoardSearch {
        query: Some(BoardQuery::Keyword(text.to_owned())),
        ..BoardSearch::default()
    }
}

fn ids(page: &BoardSearchPage) -> Vec<String> {
    page.cards.iter().map(|c| c.id.to_string()).collect()
}

/// Red while a search showing every card, or matching a word on every card,
/// reads each card's thread on its own: the walk from the hits maps each hit's
/// edge to its card and the thread read maps it again, on top of the cards'
/// facts, so it maps more than the one whole read of the same board.
#[tokio::test]
async fn a_search_reading_most_threads_maps_no_more_than_the_whole_board_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = board(&dir).await;

    for (case, req) in [
        ("no query", BoardSearch::default()),
        (
            "a whole word on every card",
            keyword(&format!("{EVERYWHERE} ")),
        ),
    ] {
        let (searched, page) = cost(&work, &req).await;
        let (whole_read, whole_page) = cost(&work, &whole(&req)).await;
        assert_eq!(page.matched, CARDS, "{case}: {page:?}");
        assert_eq!(page.matched, whole_page.matched, "{case}: matched");
        assert_eq!(ids(&page), ids(&whole_page), "{case}: cards");
        assert!(
            whole_read.0 > 0 && whole_read.1 > 0,
            "{case}: control, the whole read maps rows and edges: {whole_read:?}"
        );
        assert!(
            searched.0 <= whole_read.0,
            "{case}: {} rows mapped, the whole read maps {}",
            searched.0,
            whole_read.0
        );
        assert!(
            searched.1 <= whole_read.1,
            "{case}: {} edges mapped, the whole read maps {}",
            searched.1,
            whole_read.1
        );
    }

    // Control: a word on one card still takes the compact read, so the
    // counters can tell the two reads apart and the bound above is not met
    // only because every search took the whole read.
    let req = keyword(&format!("{ONCE} "));
    let (searched, page) = cost(&work, &req).await;
    let (whole_read, _) = cost(&work, &whole(&req)).await;
    assert_eq!(page.matched, 1, "{page:?}");
    assert!(
        searched.0 < whole_read.0 && searched.1 < whole_read.1,
        "a one-card word must map less than the whole read: {searched:?} vs {whole_read:?}"
    );
}

fn limits() -> WorkLimits {
    WorkLimits::resolve(&cascade()).expect("limits")
}

fn private() -> BTreeSet<String> {
    BTreeSet::from(["ideas".to_owned()])
}

async fn attach(work: &WorkGraph, files: &tempfile::TempDir, on: &WorkNode, name: &str) {
    let path = files.path().join(name);
    std::fs::write(&path, b"notes").expect("file");
    let policy = AttachPolicy::new(std::num::NonZeroU64::new(1024).expect("non-zero"));
    let file = AttachmentFile::probe(&path, Some("text/plain"), &policy).expect("probe");
    work.attach(&on.id, orch(), file).await.expect("attach");
}

/// The rows an agent may not see on a board where most cards match: a card in
/// a private column holding the word on every card, its automatic question
/// (which stores that text), and a comment with a file on it. Then comments
/// each on two cards, so a few hits hang on most of the board.
async fn private_and_twins(work: &WorkGraph, files: &tempfile::TempDir) {
    let columns = DeclaredColumns::new(["backlog", "done", "ideas"]).expect("declared columns");
    let p = work
        .create_card(
            NewCard {
                key: "p".to_owned(),
                author: orch(),
                title: "private plan".to_owned(),
                column: "ideas".to_owned(),
                body: format!("the {SECRET} plan, a {EVERYWHERE} one"),
                to: Vec::new(),
            },
            &columns,
        )
        .await
        .expect("private card");
    // Open, so the card is Waiting: the twin's filter on Waiting keeps it.
    work.ask_about_card(&p, orch(), &limits(), None)
        .await
        .expect("ask while private");
    let remark = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "p-c".to_owned(),
                author: orch(),
                body: format!("a {EVERYWHERE} private remark, {TWIN} too"),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, p.id.clone())],
        )
        .await
        .expect("private comment");
    attach(work, files, &remark, &format!("{SECRET_FILE}.md")).await;

    // Only a hit that hangs on more than one card can reach more cards than
    // there are hits, which is what sends a search past the early check and
    // to the whole read only after the walk from its hits to their cards.
    for k in 0..CARDS / 2 {
        let on = |i: usize| (WorkEdgeKind::On, work.card_id_named(&format!("c{i:03}")));
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: format!("t{k:03}"),
                author: orch(),
                body: format!("a {TWIN} remark on two cards"),
                to: Vec::new(),
            },
            &[on(2 * k), on(2 * k + 1)],
        )
        .await
        .expect("comment on two cards");
    }
}

/// Every field of both pages, one by one, so a failure names the field.
fn same(case: &str, handed: &BoardSearchPage, whole: &BoardSearchPage) {
    assert_eq!(handed.at, whole.at, "{case}: at");
    assert_eq!(handed.matched, whole.matched, "{case}: matched");
    assert_eq!(handed.truncated, whole.truncated, "{case}: truncated");
    assert_eq!(handed.next_cursor, whole.next_cursor, "{case}: next_cursor");
    assert_eq!(
        handed.cards.len(),
        whole.cards.len(),
        "{case}: cards {:?} vs {:?}",
        handed.cards,
        whole.cards
    );
    for (h, w) in handed.cards.iter().zip(&whole.cards) {
        assert_eq!(h.id, w.id, "{case}: id");
        assert_eq!(h.key, w.key, "{case}: key");
        assert_eq!(h.kind, w.kind, "{case}: kind of {}", h.key);
        assert_eq!(h.title, w.title, "{case}: title of {}", h.key);
        assert_eq!(h.column, w.column, "{case}: column of {}", h.key);
        assert_eq!(h.states, w.states, "{case}: states of {}", h.key);
        assert_eq!(h.score, w.score, "{case}: score of {}", h.key);
        assert_eq!(h.reasons, w.reasons, "{case}: reasons of {}", h.key);
    }
    let (h, w) = (&handed.report, &whole.report);
    // Both are the whole read, so even the rows read are the same.
    assert_eq!(
        h.board_rows_read, w.board_rows_read,
        "{case}: board_rows_read"
    );
    assert_eq!(h.on_board, w.on_board, "{case}: on_board");
    assert_eq!(h.not_in_columns, w.not_in_columns, "{case}: not_in_columns");
    assert_eq!(h.not_in_states, w.not_in_states, "{case}: not_in_states");
    assert_eq!(h.not_matched, w.not_matched, "{case}: not_matched");
    assert_eq!(
        h.metadata_only_hits, w.metadata_only_hits,
        "{case}: metadata_only_hits"
    );
    assert_eq!(h.embedded_now, w.embedded_now, "{case}: embedded_now");
    assert_eq!(h.not_embedded, w.not_embedded, "{case}: not_embedded");
    assert_eq!(
        h.newer_than_view, w.newer_than_view,
        "{case}: newer_than_view"
    );
    assert_eq!(
        h.changed_while_embedding, w.changed_while_embedding,
        "{case}: changed_while_embedding"
    );
    assert_eq!(
        h.below_threshold, w.below_threshold,
        "{case}: below_threshold"
    );
    assert_eq!(
        h.keyword_hits_read, w.keyword_hits_read,
        "{case}: keyword_hits_read"
    );
    assert_eq!(
        h.publication_overrun_ms, w.publication_overrun_ms,
        "{case}: publication_overrun_ms"
    );
}

/// Which check sends a search to the whole read.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fallback {
    /// More keyword hits than the compact read is kept for, on most of the
    /// board: no walk from the hits to their cards is read.
    Early,
    /// Few enough hits to walk, whose walk reaches most of the board.
    AfterWalk,
}

/// A search the compact read admits but hands to the whole board read, with
/// its keyword hits and the decisions ahead, answers field by field as the
/// same search sent straight to the whole read, for the person and an agent.
/// The agent's handed hits still hold rows of the private card's thread; the
/// whole read must hide them all the same.
#[tokio::test]
async fn a_search_handed_to_the_whole_read_answers_as_a_plain_whole_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let files = tempfile::tempdir().expect("files");
    let work = board(&dir).await;
    private_and_twins(&work, &files).await;
    let mapped = || {
        work.reader_payload_row_count()
            .expect("the file's row counter")
            + work
                .reader_edge_row_count()
                .expect("the file's edge counter")
    };
    let before = mapped();
    let head_rows = work.head().await.expect("head").rows_read();
    let head_mapped = mapped() - before;

    let every = format!("{EVERYWHERE} ");
    let twin = format!("{TWIN} ");
    let cases = [
        ("early", every.as_str(), Fallback::Early, None),
        (
            "early, a page of ten",
            every.as_str(),
            Fallback::Early,
            NonZeroUsize::new(10),
        ),
        ("after the walk", twin.as_str(), Fallback::AfterWalk, None),
    ];
    for (name, text, fallback, limit) in cases {
        let person = BoardSearch {
            limit,
            ..keyword(text)
        };
        let agent = BoardSearch {
            withheld: private(),
            agent: true,
            ..person.clone()
        };

        let case = format!("{name}, person");
        let before = mapped();
        let handed = work.search_board(&person, None).await.expect(&case);
        let person_mapped = mapped() - before;
        let plain = work.search_board(&whole(&person), None).await.expect(&case);
        // The person is told the rows read, and only the whole read reports
        // the head's.
        assert_eq!(
            handed.report.board_rows_read, head_rows,
            "{case}: the search must take the whole read: {:?}",
            handed.report
        );
        // The early check counts every hit; past the bound, it fires before
        // any walk. Under it, the early check cannot fire, so the whole read
        // above was chosen after the walk.
        let hits = plain.report.keyword_hits_read;
        match fallback {
            Fallback::Early => assert!(
                hits > COMPACT_ALWAYS_UP_TO + 1,
                "{case}: the hits must pass the bound, for the agent too: {hits}"
            ),
            Fallback::AfterWalk => assert!(
                hits <= COMPACT_ALWAYS_UP_TO,
                "{case}: the hits must stay under the bound: {hits}"
            ),
        }
        assert!(
            handed.matched > 1,
            "{case}: control, the word is on the board: {handed:?}"
        );
        same(&case, &handed, &plain);

        let case = format!("{name}, agent");
        let before = mapped();
        let handed = work.search_board(&agent, None).await.expect(&case);
        let agent_mapped = mapped() - before;
        let before = mapped();
        let plain = work.search_board(&whole(&agent), None).await.expect(&case);
        let plain_mapped = mapped() - before;
        assert_eq!(
            plain_mapped, head_mapped,
            "{case}: control, a plain whole read maps the head and no more"
        );
        // An agent is told no rows read, so the file's counters show its
        // read. The facts, the pins, the keyword drain and any walk read the
        // same rows for both readers here (no hit is a question, so the
        // agent's walk finds no cause edge), so the agent's search maps
        // exactly what the person's did only if it also took the whole read.
        assert_eq!(
            agent_mapped, person_mapped,
            "{case}: the agent must take the read the person took"
        );
        assert!(
            handed.cards.iter().all(|c| c.key != "p"),
            "{case}: the private card reached the agent: {handed:?}"
        );
        let shown = serde_json::to_string(&handed).expect("page as json");
        for word in [SECRET, SECRET_FILE] {
            assert!(
                !shown.contains(word),
                "{case}: {word} reached the agent: {shown}"
            );
        }
        same(&case, &handed, &plain);
    }

    // The page of ten hands on a cursor; the next page, read from it on the
    // hand-over path, is the plain whole read's next page too.
    let first = BoardSearch {
        limit: NonZeroUsize::new(10),
        ..keyword(&every)
    };
    let page = work.search_board(&first, None).await.expect("first page");
    let next = page.next_cursor.clone().expect("a second page");
    let second = BoardSearch {
        after: Some(next),
        ..first
    };
    let handed = work.search_board(&second, None).await.expect("second page");
    let plain = work
        .search_board(&whole(&second), None)
        .await
        .expect("second page");
    assert_eq!(handed.report.board_rows_read, head_rows, "second page");
    same("second page", &handed, &plain);
}

/// In this many comments on every card, and in one on the private card: more
/// hits than the compact read keeps before it reads any card's facts.
const MANY: &str = "zyxmanyword";

/// Comments holding [`MANY`] on each card: with [`CARDS`] cards, more hits
/// than [`WHOLE_READ_FROM_HITS`].
const MANY_PER_CARD: usize = 13;

/// Past this many keyword hits the search hands over before it reads the
/// decisions ahead (the search's own bound, private to it).
const WHOLE_READ_FROM_HITS: usize = 16 * COMPACT_ALWAYS_UP_TO;

const _: () = assert!(CARDS * MANY_PER_CARD > WHOLE_READ_FROM_HITS);

/// A search with more keyword hits than the compact read keeps is handed to
/// the whole read before the decisions ahead are read, so the whole read reads
/// them itself. It answers field by field as the same search sent straight to
/// the whole read, for the person and for an agent, on a board holding a
/// private card and a card a decision ahead takes out of the private column.
/// Red while the hand-over drops the decisions it did not read: the decided
/// card would sit in its private column, hidden from the agent and in the
/// wrong column for the person.
#[tokio::test]
async fn a_search_handed_over_before_the_decisions_answers_as_a_plain_whole_read() {
    use hylla_settings::{SettingsDb, SettingsDecision};
    use hylla_work::settings_request::decided_column;
    use hylla_work::{AskedChange, NewQuestion};

    let dir = tempfile::tempdir().expect("tempdir");
    let files = tempfile::tempdir().expect("files");
    let work = board(&dir).await;
    private_and_twins(&work, &files).await;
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

    // A second private card, which a decision ahead takes to an open column.
    let columns = DeclaredColumns::new(["backlog", "done", "ideas"]).expect("declared columns");
    let decided = work
        .create_card(
            NewCard {
                key: "decided".to_owned(),
                author: orch(),
                title: format!("a {MANY} plan"),
                column: "ideas".to_owned(),
                body: "a plan to decide".to_owned(),
                to: Vec::new(),
            },
            &columns,
        )
        .await
        .expect("decided card");
    let copy = settings.scratch_copy().await.expect("copy");
    copy.db()
        .setting_set("probe.ahead", &serde_json::json!(true))
        .await
        .expect("write the copy");
    let changes = copy.changes().await.expect("compare");
    let asked = work
        .ask_settings(
            &decided.id,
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

    // The private card holds the word too, so the agent's hits hold a private one.
    let p = work.card_id_named("p");
    let mut notes = vec![("p-many".to_owned(), p)];
    for i in 0..CARDS {
        let on = work.card_id_named(&format!("c{i:03}"));
        notes.extend((0..MANY_PER_CARD).map(|j| (format!("c{i:03}-m{j:02}"), on.clone())));
    }
    for (key, on) in notes {
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key,
                author: orch(),
                body: format!("a {MANY} remark"),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, on)],
        )
        .await
        .expect("comment");
    }
    let head_rows = work.head().await.expect("head").rows_read();

    let person = keyword(&format!("{MANY} "));
    let agent = BoardSearch {
        withheld: private(),
        agent: true,
        ..person.clone()
    };
    for (case, req) in [("person", person), ("agent", agent)] {
        let handed = work
            .search_board_deciding(&req, None, Some(&settings))
            .await
            .expect(case);
        let plain = work
            .search_board_deciding(&whole(&req), None, Some(&settings))
            .await
            .expect(case);
        assert!(
            plain.report.keyword_hits_read > WHOLE_READ_FROM_HITS,
            "{case}: the hits must pass the hand-over bound: {:?}",
            plain.report
        );
        if !req.agent {
            assert_eq!(
                handed.report.board_rows_read, head_rows,
                "{case}: the search must take the whole read: {:?}",
                handed.report
            );
        }
        same(case, &handed, &plain);
        let moved = handed
            .cards
            .iter()
            .find(|c| c.key == "decided")
            .unwrap_or_else(|| panic!("{case}: the decided card is returned: {handed:?}"));
        assert_eq!(moved.column.as_deref(), Some(done.as_str()), "{case}");
        if req.agent {
            assert!(
                handed.cards.iter().all(|c| c.key != "p"),
                "{case}: the private card reached the agent: {handed:?}"
            );
            let shown = serde_json::to_string(&handed).expect("page as json");
            assert!(
                !shown.contains(SECRET),
                "{case}: {SECRET} reached the agent: {shown}"
            );
        } else {
            assert!(
                handed.cards.iter().any(|c| c.key == "p"),
                "control: the person finds the private card: {handed:?}"
            );
        }
    }

    // Control: without the decision the card is private to an agent.
    let unread = work
        .search_board(
            &BoardSearch {
                withheld: private(),
                agent: true,
                ..keyword(&format!("{MANY} "))
            },
            None,
        )
        .await
        .expect("no decision");
    assert!(
        unread.cards.iter().all(|c| c.key != "decided"),
        "control: the decided card is private without its decision: {unread:?}"
    );
}
