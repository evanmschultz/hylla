//! Putting a card under another card and taking it out again (DL-665 items
//! 3-4) on the real stores: a real `work.db` and a real `settings.db`,
//! through the public surface every caller uses.
//!
//! A re-parent changes only the parent link: the card keeps its id, text,
//! thread, column and sub-cards, and a thread line records who made the
//! change and both parents. A loop and a card under itself are refused with
//! nothing written, a stale version is drift, and two re-parents that would
//! together make a loop never both land. Moving a parent never moves its
//! sub-cards. A line's stored text names no parent; each read names it.

use std::sync::Arc;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::NodeId;
use hylla_settings::{BoardRecipients, SettingsDb};
use hylla_work::{
    Author, Board, BoardChange, BoardControlError, NewCard, NewWorkNode, WorkEdgeKind, WorkError,
    WorkGraph, WorkLimits, WorkNode, WorkNodeKind, board_columns,
};
use tokio::sync::Barrier;

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

struct Stores {
    dir: tempfile::TempDir,
    work: WorkGraph,
    settings: SettingsDb,
}

/// `settings.db` as every process opens it, so a second handle's board write
/// waits its turn on the settings fence instead of failing on it.
async fn settings_at(root: &camino::Utf8Path) -> SettingsDb {
    let declared = hylla_config::resolve_storage_write_contention(&cascade()).expect("contention");
    let budget = hylla_settings::OpenLockBudget::from_declared(&declared).expect("budget");
    SettingsDb::open_with_lock_budget(root.join("settings.db"), budget)
        .await
        .expect("settings.db")
}

async fn stores() -> Stores {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
    let settings = settings_at(&root).await;
    let work = WorkGraph::open_at(&root.join("work.db"), &cascade())
        .await
        .expect("work.db")
        .with_board_settings(&settings)
        .await
        .expect("board settings");
    settings
        .board_recipients_set(&BoardRecipients {
            default: vec!["orchestrator".to_owned()],
        })
        .await
        .expect("recipients");
    Stores {
        dir,
        work,
        settings,
    }
}

fn developer() -> Author {
    Author::new(hylla_work::DEVELOPER).expect("author")
}

fn agent() -> Author {
    Author::new("orchestrator").expect("author")
}

async fn card_under(s: &Stores, key: &str, column: &str, parent: Option<&NodeId>) -> WorkNode {
    let columns = board_columns(&s.settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    s.work
        .create_card_referencing(
            NewCard {
                key: key.to_owned(),
                author: agent(),
                title: format!("Card {key}"),
                column: column.to_owned(),
                body: format!("text of {key}"),
                to: Vec::new(),
            },
            &columns,
            &limits,
            Vec::new(),
            &[],
            parent,
        )
        .await
        .expect("card")
}

async fn card(s: &Stores, key: &str, column: &str) -> WorkNode {
    card_under(s, key, column, None).await
}

async fn now(s: &Stores, card: &WorkNode) -> WorkNode {
    s.work.node(&card.id).await.expect("read")
}

/// Every entry on `card`'s thread, oldest first.
async fn thread(s: &Stores, card: &WorkNode) -> Vec<WorkNode> {
    let head = s.work.head().await.expect("head");
    head.sources_into(&card.id, WorkEdgeKind::On)
        .iter()
        .map(|id| head.node(id).expect("entry"))
        .collect()
}

/// The board-change lines on `card`'s thread, oldest first.
async fn lines(s: &Stores, card: &WorkNode) -> Vec<WorkNode> {
    thread(s, card)
        .await
        .into_iter()
        .filter(|n| n.change.is_some())
        .collect()
}

/// The cards directly under `card`, in the order they came under it.
async fn children(s: &Stores, card: &WorkNode) -> Vec<NodeId> {
    let head = s.work.head().await.expect("head");
    head.sources_into(&card.id, WorkEdgeKind::ChildOf)
}

fn work_err(e: BoardControlError) -> WorkError {
    match e {
        BoardControlError::Work(e) => *e,
        other => panic!("expected a work refusal, got {other:?}"),
    }
}

async fn versions(s: &Stores, card: &WorkNode) -> usize {
    s.work.history(&card.id).await.expect("history").len()
}

/// Attaching keeps the card's id, text, thread, column and sub-cards; the
/// thread line names who did it and both parents, and the new parent lists
/// it among its children.
#[tokio::test]
async fn attach_changes_only_the_parent_link() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let a = card(&s, "a", "backlog").await;
    let b = card(&s, "b", "ready").await;
    let c = card_under(&s, "c", "done", Some(&b.id)).await;
    s.work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "b-note".to_owned(),
                author: agent(),
                body: "kept".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, b.id.clone())],
        )
        .await
        .expect("comment");
    let before = now(&s, &b).await;

    let moved = board
        .reparent(&before, &developer(), Some(&a.id))
        .await
        .expect("attach");

    assert_eq!(moved.id, b.id, "the card keeps its id");
    assert_ne!(moved.uuid, before.uuid, "the re-parent is a new version");
    let after = now(&s, &b).await;
    assert_eq!(after.uuid, moved.uuid, "the version handed back is stored");
    assert_eq!(after.title, before.title);
    assert_eq!(after.body, before.body);
    assert_eq!(
        after.column.as_deref(),
        Some("ready"),
        "it keeps its column"
    );
    assert_eq!(
        s.work.parent_of(&b.id).await.expect("parent"),
        Some(a.id.clone())
    );
    assert_eq!(children(&s, &a).await, vec![b.id.clone()]);
    assert_eq!(
        children(&s, &b).await,
        vec![c.id.clone()],
        "its sub-cards stay under it"
    );
    assert_eq!(now(&s, &c).await.uuid, c.uuid, "a sub-card is not written");
    let entries = thread(&s, &b).await;
    assert_eq!(entries.len(), 2, "the comment stays, and one line is added");
    assert_eq!(entries[0].body, "kept");
    let line = &entries[1];
    assert_eq!(line.author.as_str(), hylla_work::DEVELOPER);
    assert_eq!(
        line.change,
        Some(BoardChange::Reparented {
            from: None,
            to: Some(a.id.clone()),
        })
    );
    assert_eq!(read_as_person(&s, line).await, "Put under “Card a”.");
    assert_eq!(line.to, ["orchestrator"], "the person's change is sent");
    assert_eq!(versions(&s, &b).await, 2);
}

/// Detaching sets no parent, the old parent lists no child, and the old
/// parent can then be deleted.
#[tokio::test]
async fn detach_sets_no_parent_and_frees_the_old_one() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let a = card(&s, "a", "backlog").await;
    let b = card_under(&s, "b", "backlog", Some(&a.id)).await;
    assert!(
        matches!(
            s.work.delete_card(&now(&s, &a).await).await,
            Err(WorkError::StillReferenced { .. })
        ),
        "a parent with a child cannot go"
    );

    board
        .reparent(&now(&s, &b).await, &agent(), None)
        .await
        .expect("detach");

    assert_eq!(s.work.parent_of(&b.id).await.expect("parent"), None);
    assert!(children(&s, &a).await.is_empty());
    let line = lines(&s, &b).await.pop().expect("line");
    assert_eq!(
        line.change,
        Some(BoardChange::Reparented {
            from: Some(a.id.clone()),
            to: None,
        })
    );
    assert_eq!(
        read_as_person(&s, &line).await,
        "Taken out from under “Card a”."
    );
    assert!(line.to.is_empty(), "an agent's change is sent to no one");
    s.work
        .delete_card(&now(&s, &a).await)
        .await
        .expect("the old parent can go once its child left");
}

/// Moving from one parent to another names both, and each parent's list
/// follows.
#[tokio::test]
async fn moving_between_parents_names_both() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let a = card(&s, "a", "backlog").await;
    let d = card(&s, "d", "backlog").await;
    let b = card_under(&s, "b", "backlog", Some(&a.id)).await;
    let first = card_under(&s, "first", "backlog", Some(&d.id)).await;

    board
        .reparent(&now(&s, &b).await, &developer(), Some(&d.id))
        .await
        .expect("move");

    assert!(children(&s, &a).await.is_empty());
    assert_eq!(
        children(&s, &d).await,
        vec![first.id.clone(), b.id.clone()],
        "a card attached later lists after the ones already there"
    );
    let line = lines(&s, &b).await.pop().expect("line");
    assert_eq!(
        read_as_person(&s, &line).await,
        "Moved from under “Card a” to under “Card d”."
    );
}

/// The line as the person reads it: every parent by its title as it is now.
async fn read_as_person(s: &Stores, line: &WorkNode) -> String {
    let head = s.work.head().await.expect("head");
    line.words(|id| head.line_name(id, true)).expect("words")
}

/// The stored line holds no parent's title or id in its text, so a parent
/// that turns private later is never named by it; a reader names each parent
/// when it reads the line, by the title it has then (DL-684 item 3).
#[tokio::test]
async fn the_stored_line_names_no_parent_and_each_read_names_it_afresh() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let secret = card(&s, "secret", "backlog").await;
    let b = card(&s, "b", "backlog").await;
    board
        .reparent(&b, &developer(), Some(&secret.id))
        .await
        .expect("attach");
    let line = lines(&s, &b).await.pop().expect("line");
    assert!(!line.body.contains("Card secret"), "{}", line.body);
    assert!(!line.body.contains(secret.id.as_str()), "{}", line.body);
    assert_eq!(read_as_person(&s, &line).await, "Put under “Card secret”.");
    // Retitled by its maker after the line was written: a read names it as
    // it is now.
    board
        .edit(
            &now(&s, &secret).await,
            &agent(),
            Some("Renamed".to_owned()),
            None,
            &WorkLimits::resolve(&cascade()).expect("limits"),
        )
        .await
        .expect("retitle");
    assert_eq!(read_as_person(&s, &line).await, "Put under “Renamed”.");
    // A reader who may not see it names it only as a private card.
    let head = s.work.head().await.expect("head");
    assert_eq!(
        line.words(|id| head.line_name(id, false)).expect("words"),
        "Put under a private card."
    );
}

/// A parent no longer on the board is named as such, never by an id.
#[tokio::test]
async fn a_removed_parent_is_named_as_gone() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let a = card(&s, "a", "backlog").await;
    let b = card_under(&s, "b", "backlog", Some(&a.id)).await;
    board
        .reparent(&b, &developer(), None)
        .await
        .expect("detach");
    s.work
        .delete_card(&now(&s, &a).await)
        .await
        .expect("delete");
    let line = lines(&s, &b).await.pop().expect("line");
    assert_eq!(
        read_as_person(&s, &line).await,
        "Taken out from under a card no longer on the board."
    );
}

/// The store writes the line's text from the change it finds itself, in the
/// same try as the change, so the text never names a parent the change does
/// not: a caller's text and change are both replaced.
#[tokio::test]
async fn the_line_text_and_its_change_are_computed_together() {
    let s = stores().await;
    let a = card(&s, "a", "backlog").await;
    let d = card(&s, "d", "backlog").await;
    let b = card_under(&s, "b", "backlog", Some(&a.id)).await;
    s.work
        .reparent_card(
            &b,
            Some(&d.id),
            hylla_work::ChangeLine {
                author: developer(),
                body: "Put under “Card x”.".to_owned(),
                change: BoardChange::Pinned,
                to: Vec::new(),
            },
        )
        .await
        .expect("move");
    let line = lines(&s, &b).await.pop().expect("line");
    assert_eq!(
        line.change,
        Some(BoardChange::Reparented {
            from: Some(a.id.clone()),
            to: Some(d.id.clone()),
        })
    );
    assert_eq!(line.body, "Moved from under a card to under a card.");
    assert_eq!(
        read_as_person(&s, &line).await,
        "Moved from under “Card a” to under “Card d”."
    );
}

/// Asking for the parent a card already has writes nothing.
#[tokio::test]
async fn the_same_parent_writes_nothing() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let a = card(&s, "a", "backlog").await;
    let b = card_under(&s, "b", "backlog", Some(&a.id)).await;
    let c = card(&s, "c", "backlog").await;
    board
        .reparent(&b, &developer(), Some(&a.id))
        .await
        .expect("same parent");
    board
        .reparent(&c, &developer(), None)
        .await
        .expect("no parent, none asked");
    assert_eq!(versions(&s, &b).await, 1);
    assert_eq!(versions(&s, &c).await, 1);
    assert!(lines(&s, &b).await.is_empty() && lines(&s, &c).await.is_empty());
}

/// A card under itself and a loop at any depth are refused, and nothing is
/// written: no version, no line, no edge.
#[tokio::test]
async fn self_parent_and_loops_are_refused_and_write_nothing() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let a = card(&s, "a", "backlog").await;
    let b = card_under(&s, "b", "backlog", Some(&a.id)).await;
    let c = card_under(&s, "c", "backlog", Some(&b.id)).await;

    let refused = board.reparent(&a, &developer(), Some(&a.id)).await;
    assert!(
        matches!(refused.map_err(work_err), Err(WorkError::SelfParent { .. })),
        "a card under itself"
    );
    // The store refuses it too, for a caller that skips the board.
    let refused = s
        .work
        .reparent_card(
            &a,
            Some(&a.id),
            hylla_work::ChangeLine {
                author: developer(),
                body: "x".to_owned(),
                change: BoardChange::Pinned,
                to: Vec::new(),
            },
        )
        .await;
    assert!(matches!(refused, Err(WorkError::SelfParent { .. })));

    for (under, depth) in [(&b, "one level"), (&c, "two levels")] {
        let refused = board.reparent(&a, &developer(), Some(&under.id)).await;
        match refused.map_err(work_err) {
            // It names no card: one of them may be the person's alone.
            Err(e @ WorkError::ParentLoop) => {
                let said = e.to_string();
                for x in [&a, &b, &c] {
                    assert!(!said.contains(x.id.as_str()), "{depth}: {said}");
                }
            }
            other => panic!("{depth}: expected a loop refusal, got {other:?}"),
        }
    }
    for x in [&a, &b, &c] {
        assert_eq!(versions(&s, x).await, 1, "a refusal writes no version");
        assert!(lines(&s, x).await.is_empty(), "a refusal writes no line");
    }
    assert_eq!(s.work.parent_of(&a.id).await.expect("parent"), None);
    assert_eq!(children(&s, &a).await, vec![b.id.clone()]);
}

/// Only a board card can be a parent.
#[tokio::test]
async fn a_parent_must_be_a_board_card() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let b = card(&s, "b", "backlog").await;
    let missing = s.work.id_for(WorkNodeKind::Card, "nope").expect("id");
    assert!(matches!(
        board
            .reparent(&b, &developer(), Some(&missing))
            .await
            .map_err(work_err),
        Err(WorkError::UnknownParent { .. })
    ));
    let run = s
        .work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Run,
                key: "run".to_owned(),
                author: agent(),
                body: "wf".to_owned(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("run");
    let run_card = s
        .work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Card,
                key: "run:rc".to_owned(),
                author: agent(),
                body: "todo".to_owned(),
                to: Vec::new(),
            },
            &[(hylla_work::WorkEdgeKind::StepOf, run.id.clone())],
        )
        .await
        .expect("run card");
    assert!(matches!(
        board
            .reparent(&b, &developer(), Some(&run_card.id))
            .await
            .map_err(work_err),
        Err(WorkError::NotABoardCard { .. })
    ));
    let comment = s
        .work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "cm".to_owned(),
                author: agent(),
                body: "c".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, b.id.clone())],
        )
        .await
        .expect("comment");
    assert!(matches!(
        board
            .reparent(&b, &developer(), Some(&comment.id))
            .await
            .map_err(work_err),
        Err(WorkError::WrongKind { .. })
    ));
    assert!(matches!(
        board
            .reparent(&run_card, &developer(), None)
            .await
            .map_err(work_err),
        Err(WorkError::NotABoardCard { .. })
    ));
    assert_eq!(versions(&s, &b).await, 1);
}

/// A re-parent from a version another writer changed since is drift, and
/// writes nothing.
#[tokio::test]
async fn a_stale_version_is_drift() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let a = card(&s, "a", "backlog").await;
    let b = card(&s, "b", "backlog").await;
    board
        .pin(&b, &developer(), true)
        .await
        .expect("another write");
    let refused = board.reparent(&b, &developer(), Some(&a.id)).await;
    assert!(matches!(
        refused.map_err(work_err),
        Err(WorkError::Drift { .. })
    ));
    assert_eq!(s.work.parent_of(&b.id).await.expect("parent"), None);
    assert_eq!(lines(&s, &b).await.len(), 1, "only the pin's line");
}

/// Moving a parent to another column, or archiving it, leaves its sub-cards
/// where they are and under it.
#[tokio::test]
async fn moving_a_parent_never_moves_its_children() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let p = card(&s, "p", "backlog").await;
    let kids = [
        card_under(&s, "k1", "backlog", Some(&p.id)).await,
        card_under(&s, "k2", "ready", Some(&p.id)).await,
    ];
    let moved = board
        .place(&p, &developer(), "done", None)
        .await
        .expect("move parent");
    board
        .archive(&moved, &developer(), true)
        .await
        .expect("archive parent");
    for kid in &kids {
        let after = now(&s, kid).await;
        assert_eq!(after.uuid, kid.uuid, "a sub-card is not written");
        assert_eq!(after.column, kid.column);
        assert!(!after.archived);
        assert_eq!(
            s.work.parent_of(&kid.id).await.expect("parent"),
            Some(p.id.clone())
        );
    }
    let order = board.order().await.expect("order");
    assert!(order.columns["backlog"].contains(&kids[0].id));
    assert!(order.columns["ready"].contains(&kids[1].id));
}

/// Opposing re-parents racing from fresh reads through two handles never
/// both land, so no loop is ever stored: directly ("a under b" against "b
/// under a") and through longer chains, where neither write touches the
/// other's card.
#[tokio::test]
async fn racing_re_parents_never_make_a_loop() {
    const ROUNDS: usize = 8;
    let s = stores().await;
    let path = Utf8PathBuf::from_path_buf(s.dir.path().join("work.db")).expect("utf8");
    let other_settings =
        settings_at(&Utf8PathBuf::from_path_buf(s.dir.path().into()).expect("utf8")).await;
    let second = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("second")
        .with_board_settings(&other_settings)
        .await
        .expect("board settings");
    let settings = s.settings.clone();
    let mut direct_landed = 0;
    let mut chain_landed = 0;
    for round in 0..ROUNDS {
        // Direct: a and b, each asked under the other.
        let a = card(&s, &format!("a{round}"), "backlog").await;
        let b = card(&s, &format!("b{round}"), "backlog").await;
        // Chain: c under b2, d under a2; "a2 under c" against "b2 under d"
        // makes a2 -> c -> b2 -> d -> a2.
        let a2 = card(&s, &format!("a2-{round}"), "backlog").await;
        let b2 = card(&s, &format!("b2-{round}"), "backlog").await;
        let c = card_under(&s, &format!("c{round}"), "backlog", Some(&b2.id)).await;
        let d = card_under(&s, &format!("d{round}"), "backlog", Some(&a2.id)).await;
        for (x, y, px, py, chain) in [
            (&a, &b, &b.id, &a.id, false),
            (&a2, &b2, &c.id, &d.id, true),
        ] {
            let barrier = Arc::new(Barrier::new(2));
            let jobs = [(x.clone(), px.clone()), (y.clone(), py.clone())];
            let (first, other) = (&s.work, &second);
            let results = {
                let run = |handle: &'static str, card: WorkNode, parent: NodeId| {
                    let barrier = Arc::clone(&barrier);
                    let settings = settings.clone();
                    let work = if handle == "one" { first } else { other };
                    async move {
                        barrier.wait().await;
                        Board::new(work, &settings)
                            .reparent(&card, &developer(), Some(&parent))
                            .await
                    }
                };
                let [(cx, px), (cy, py)] = jobs;
                tokio::join!(run("one", cx, px), run("two", cy, py))
            };
            let mut landed = 0;
            for result in [results.0, results.1] {
                match result {
                    Ok(_) => landed += 1,
                    Err(e) => match work_err(e) {
                        WorkError::ParentLoop | WorkError::Drift { .. } => {}
                        other => panic!("a racer failed other than as a refusal: {other:?}"),
                    },
                }
            }
            assert_eq!(
                landed, 1,
                "round {round}: exactly one of two opposing re-parents lands"
            );
            if chain {
                chain_landed += landed;
            } else {
                direct_landed += landed;
            }
        }
        // No card is above itself.
        for start in [&a, &b, &a2, &b2, &c, &d] {
            let mut seen = std::collections::BTreeSet::new();
            let mut at = Some(start.id.clone());
            while let Some(id) = at {
                assert!(seen.insert(id.clone()), "a loop was stored through {id}");
                at = s.work.parent_of(&id).await.expect("parent");
            }
        }
    }
    assert_eq!(direct_landed, ROUNDS);
    assert_eq!(chain_landed, ROUNDS);
}
