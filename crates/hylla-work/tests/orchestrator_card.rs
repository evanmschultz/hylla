//! An orchestrator card lives on the board without any workflow run: it is
//! created with a title, moves only between declared columns, is put on a
//! branch, and its question is answered with no gate involved. Every step is a
//! versioned write on real SQLite, readable back through `history`.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewWorkNode, WorkEdge, WorkEdgeKind, WorkError, WorkGraph,
    WorkNodeKind,
};

async fn open(dir: &tempfile::TempDir) -> WorkGraph {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    // As every process opens it, so a second handle's write waits its turn.
    let declared = hylla_config::resolve_storage_write_contention(&cascade).expect("contention");
    let budget = hylla_settings::OpenLockBudget::from_declared(&declared).expect("budget");
    let settings = hylla_settings::SettingsDb::open_with_lock_budget(
        path.with_file_name("settings.db"),
        budget,
    )
    .await
    .expect("settings.db");
    WorkGraph::open_at(&path, &cascade)
        .await
        .expect("open work graph")
        .with_board_settings(&settings)
        .await
        .expect("board settings")
}

fn columns() -> DeclaredColumns {
    DeclaredColumns::new(["todo", "doing", "review"]).expect("declared columns")
}

fn orch() -> Author {
    Author::new("orchestrator").expect("author")
}

fn card(key: &str, column: &str) -> NewCard {
    NewCard {
        key: key.to_owned(),
        author: orch(),
        title: "K-a work-graph model".to_owned(),
        column: column.to_owned(),
        body: "cards not tied to a run".to_owned(),
        to: Vec::new(),
    }
}

#[tokio::test]
async fn a_free_standing_card_moves_links_and_is_answered_and_history_shows_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let cols = columns();

    let created = work
        .create_card(card("ka", "todo"), &cols)
        .await
        .expect("create free-standing card");
    assert!(
        work.edges_from(&created.id)
            .await
            .expect("edges")
            .is_empty(),
        "a free-standing card has no step_of edge"
    );
    let doing = work
        .move_card(&created, orch(), "doing", &cols)
        .await
        .expect("move to doing");
    let review = work
        .move_card(&doing, orch(), "review", &cols)
        .await
        .expect("move to review");
    let linked = work
        .link_branch(&review, orch(), "work/ka")
        .await
        .expect("link to branch");

    let history = work.history(&created.id).await.expect("history");
    let seen: Vec<(Option<&str>, Option<&str>, Option<&str>)> = history
        .iter()
        .map(|v| {
            (
                v.node.title.as_deref(),
                v.node.column.as_deref(),
                v.node.branch.as_deref(),
            )
        })
        .collect();
    let title = Some("K-a work-graph model");
    assert_eq!(
        seen,
        vec![
            (title, Some("todo"), None),
            (title, Some("doing"), None),
            (title, Some("review"), None),
            (title, Some("review"), Some("work/ka")),
        ]
    );
    let uuids: std::collections::BTreeSet<_> = history.iter().map(|v| v.node.uuid).collect();
    assert_eq!(uuids.len(), 4, "every version carries its own uuid");
    assert_eq!(history[3].node.uuid, linked.uuid);
    assert!(history[..3].iter().all(|v| v.window.version_end.is_some()));
    assert!(
        history[3].window.version_end.is_none(),
        "last version is HEAD"
    );

    let branch_id = work
        .id_for(WorkNodeKind::Branch, "work%2Fka")
        .expect("branch id");
    assert_eq!(
        work.edges_from(&created.id).await.expect("edges"),
        vec![WorkEdge {
            from: created.id.clone(),
            kind: WorkEdgeKind::OnBranch,
            to: branch_id.clone(),
        }]
    );
    let branch = work.node(&branch_id).await.expect("branch node");
    assert_eq!(branch.kind, WorkNodeKind::Branch);
    assert_eq!(branch.body, "work/ka");

    let question = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "ka-q1".to_owned(),
                author: Author::new("builder").expect("author"),
                body: "take the declared set from the caller?".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, created.id.clone())],
        )
        .await
        .expect("ask");
    let answer = work
        .answer(&question, Author::new("developer").expect("author"), "yes")
        .await
        .expect("answer with no gate open");
    assert_eq!(answer.kind, WorkNodeKind::Answer);
    assert_eq!(
        answer.id,
        work.id_for(WorkNodeKind::Answer, "ka-q1").expect("id"),
        "keyed by the question, so answers to any of its versions claim one id"
    );
    assert_eq!(
        work.edges_from(&answer.id).await.expect("answer edges"),
        vec![WorkEdge {
            from: answer.id.clone(),
            kind: WorkEdgeKind::Answers,
            to: question.id.clone(),
        }]
    );
    assert!(matches!(
        work.answer(&question, orch(), "again").await,
        Err(WorkError::AlreadyAnswered { answer: existing, .. }) if existing == answer.id
    ));
}

async fn ask(work: &WorkGraph, key: &str) -> hylla_work::WorkNode {
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Question,
            key: key.to_owned(),
            author: orch(),
            body: "which column set?".to_owned(),
            to: Vec::new(),
        },
        &[],
    )
    .await
    .expect("ask")
}

#[tokio::test]
async fn a_stale_question_drifts_and_one_answered_by_another_path_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;

    let asked = ask(&work, "q-stale").await;
    let revised = work
        .revise(&asked, orch(), "which column set, exactly?")
        .await
        .expect("revise question");
    work.answer(&revised, orch(), "the declared one")
        .await
        .expect("answer current version");
    assert!(matches!(
        work.answer(&asked, orch(), "late").await,
        Err(WorkError::Drift { .. })
    ));

    // An answer written under another key, as a gate settles one, still counts.
    let gated = ask(&work, "q-gated").await;
    let by_gate = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Answer,
                key: "gate-uuid".to_owned(),
                author: orch(),
                body: "from the gate".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::Answers, gated.id.clone())],
        )
        .await
        .expect("gate answer");
    assert!(matches!(
        work.answer(&gated, orch(), "direct").await,
        Err(WorkError::AlreadyAnswered { answer, .. }) if answer == by_gate.id
    ));
    assert_eq!(
        work.nodes_of(WorkNodeKind::Answer)
            .await
            .expect("answers")
            .len(),
        2,
        "one answer per question"
    );
}

/// Two handles on one file: one answers the version it read while the other
/// revises the question and answers the new version. Whatever the
/// interleaving, the question ends with exactly one answer, and the loser is
/// a typed refusal.
#[tokio::test]
async fn answers_racing_across_question_versions_leave_one_answer() {
    let dir = tempfile::tempdir().expect("tempdir");
    let a = std::sync::Arc::new(open(&dir).await);
    let b = std::sync::Arc::new(open(&dir).await);
    for round in 0..16 {
        let asked = ask(&a, &format!("q-race-{round}")).await;
        let reviser = {
            let (b, asked) = (b.clone(), asked.clone());
            tokio::spawn(async move {
                let revised = b.revise(&asked, orch(), "revised").await?;
                b.answer(&revised, orch(), "from b").await
            })
        };
        let stale = {
            let (a, asked) = (a.clone(), asked.clone());
            tokio::spawn(async move { a.answer(&asked, orch(), "from a").await })
        };
        let results = [
            reviser.await.expect("reviser task"),
            stale.await.expect("stale task"),
        ];
        let landed = results.iter().filter(|r| r.is_ok()).count();
        assert_eq!(landed, 1, "round {round}: {results:?}");
        for refused in results.iter().filter_map(|r| r.as_ref().err()) {
            assert!(
                matches!(
                    refused,
                    WorkError::AlreadyAnswered { .. } | WorkError::Drift { .. }
                ),
                "round {round}: {refused:?}"
            );
        }
        let answers = a
            .nodes_of(WorkNodeKind::Answer)
            .await
            .expect("answers")
            .into_iter()
            .filter(|n| {
                n.id == a
                    .id_for(WorkNodeKind::Answer, &format!("q-race-{round}"))
                    .expect("id")
            })
            .count();
        assert_eq!(answers, 1, "round {round}");
    }
    assert_eq!(
        a.nodes_of(WorkNodeKind::Answer)
            .await
            .expect("answers")
            .len(),
        16,
        "no answer under any other key"
    );
}

#[tokio::test]
async fn a_card_whose_column_lives_in_its_body_is_not_moved() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let run = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Run,
                key: "run".to_owned(),
                author: orch(),
                body: "wf".to_owned(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("run");
    let projected = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Card,
                key: "run:step".to_owned(),
                author: orch(),
                body: "todo".to_owned(),
                to: Vec::new(),
            },
            &[(hylla_work::WorkEdgeKind::StepOf, run.id)],
        )
        .await
        .expect("projection-style card");
    assert!(matches!(
        work.move_card(&projected, orch(), "doing", &columns())
            .await,
        Err(WorkError::NotABoardCard { .. })
    ));
    let history = work.history(&projected.id).await.expect("history");
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].node.body, "todo");
    assert_eq!(history[0].node.column, None);

    // Its question belongs to its gate, which keys the answer differently.
    let question = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "run-step-q".to_owned(),
                author: orch(),
                body: "proceed?".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, projected.id.clone())],
        )
        .await
        .expect("ask on the run's card");
    assert!(matches!(
        work.answer(&question, orch(), "yes").await,
        Err(WorkError::NotABoardCard { id }) if id == projected.id
    ));
    assert!(
        work.nodes_of(WorkNodeKind::Answer)
            .await
            .expect("answers")
            .is_empty()
    );
}

#[tokio::test]
async fn padded_column_and_branch_names_are_refused() {
    assert!(matches!(
        DeclaredColumns::new(["todo", " todo"]),
        Err(WorkError::PaddedName { name }) if name == " todo"
    ));
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let created = work
        .create_card(card("pad", "todo"), &columns())
        .await
        .expect("create");
    assert!(matches!(
        work.link_branch(&created, orch(), " x ").await,
        Err(WorkError::PaddedName { name }) if name == " x "
    ));
    assert!(
        work.nodes_of(WorkNodeKind::Branch)
            .await
            .expect("branches")
            .is_empty()
    );
}

/// The key IS the id's last segment, so `" p3 "` and `"p3"` would be two cards
/// on the board reading as one.
#[tokio::test]
async fn a_padded_key_is_refused_wherever_an_id_is_minted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;

    assert!(matches!(
        work.id_for(WorkNodeKind::Card, " p3 "),
        Err(WorkError::PaddedName { name }) if name == " p3 "
    ));
    assert!(matches!(
        work.create_card(card(" p3 ", "todo"), &columns()).await,
        Err(WorkError::PaddedName { name }) if name == " p3 "
    ));
    assert!(matches!(
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Run,
                key: "r1\t".to_owned(),
                author: orch(),
                body: "wf".to_owned(),
                to: Vec::new(),
            },
            &[],
        )
        .await,
        Err(WorkError::PaddedName { name }) if name == "r1\t"
    ));
    assert!(
        work.nodes_of(WorkNodeKind::Card)
            .await
            .expect("cards")
            .is_empty()
    );
    assert!(
        work.nodes_of(WorkNodeKind::Run)
            .await
            .expect("runs")
            .is_empty()
    );
}

#[tokio::test]
async fn undeclared_columns_and_blank_titles_are_refused_and_write_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let cols = columns();

    assert!(matches!(
        work.create_card(card("c1", "backlog"), &cols).await,
        Err(WorkError::UndeclaredColumn { column, .. }) if column == "backlog"
    ));
    let mut blank = card("c1", "todo");
    blank.title = "  ".to_owned();
    assert!(matches!(
        work.create_card(blank, &cols).await,
        Err(WorkError::EmptyTitle)
    ));
    assert!(
        work.nodes_of(WorkNodeKind::Card)
            .await
            .expect("cards")
            .is_empty()
    );

    let created = work
        .create_card(card("c1", "todo"), &cols)
        .await
        .expect("create");
    assert!(matches!(
        work.move_card(&created, orch(), "shipped", &cols).await,
        Err(WorkError::UndeclaredColumn { column, .. }) if column == "shipped"
    ));
    let same = work
        .move_card(&created, orch(), "todo", &cols)
        .await
        .expect("move to the current column");
    assert_eq!(same.uuid, created.uuid, "a no-op move writes no version");
    assert_eq!(work.history(&created.id).await.expect("history").len(), 1);
}

#[tokio::test]
async fn a_stale_move_drifts_and_a_second_branch_conflicts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let cols = columns();

    let created = work
        .create_card(card("c2", "todo"), &cols)
        .await
        .expect("create");
    let moved = work
        .move_card(&created, orch(), "doing", &cols)
        .await
        .expect("move");
    assert!(matches!(
        work.move_card(&created, orch(), "review", &cols).await,
        Err(WorkError::Drift { .. })
    ));
    assert!(matches!(
        work.link_branch(&created, orch(), "work/c2").await,
        Err(WorkError::Drift { .. })
    ));
    assert!(
        work.nodes_of(WorkNodeKind::Branch)
            .await
            .expect("branches")
            .is_empty(),
        "a stale link mints no branch node"
    );

    let linked = work
        .link_branch(&moved, orch(), "work/c2")
        .await
        .expect("link");
    let again = work
        .link_branch(&linked, orch(), "work/c2")
        .await
        .expect("relink the same branch");
    assert_eq!(again.uuid, linked.uuid, "relinking writes no version");
    assert!(matches!(
        work.link_branch(&linked, orch(), "work/other").await,
        Err(WorkError::BranchConflict { .. })
    ));
    // Moving keeps the branch and title; only the column changes.
    let back = work
        .move_card(&linked, orch(), "review", &cols)
        .await
        .expect("move after link");
    assert_eq!(back.branch.as_deref(), Some("work/c2"));
    assert_eq!(back.title.as_deref(), Some("K-a work-graph model"));
}

#[tokio::test]
async fn card_operations_refuse_other_kinds() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let run = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Run,
                key: "r1".to_owned(),
                author: orch(),
                body: "wf".to_owned(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("run");
    assert!(matches!(
        work.move_card(&run, orch(), "todo", &columns()).await,
        Err(WorkError::WrongKind { .. })
    ));
    assert!(matches!(
        work.link_branch(&run, orch(), "work/x").await,
        Err(WorkError::WrongKind { .. })
    ));
    assert!(matches!(
        work.answer(&run, orch(), "x").await,
        Err(WorkError::WrongKind { .. })
    ));
}

/// An escalation is a comment marked as one, and the mark survives a reopen of
/// `work.db`; only a comment can be one, and anything else is refused with
/// nothing written. A plain comment carries no mark, and only the desktop's
/// author is the developer.
#[tokio::test]
async fn only_a_comment_is_an_escalation_and_the_mark_is_stored() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let card = work
        .create_card(card("esc", "todo"), &columns())
        .await
        .expect("card");
    let note = |kind, key: &str| NewWorkNode {
        kind,
        key: key.to_owned(),
        author: orch(),
        body: "please look".to_owned(),
        to: Vec::new(),
    };
    let up = work
        .escalate(note(WorkNodeKind::Comment, "up"), card.id.clone())
        .await
        .expect("escalation");
    let plain = work
        .create(
            note(WorkNodeKind::Comment, "plain"),
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("comment");
    let refused = work
        .escalate(note(WorkNodeKind::Outcome, "out"), card.id.clone())
        .await;
    assert!(
        matches!(
            refused,
            Err(WorkError::WrongKind {
                expected: WorkNodeKind::Comment,
                found: WorkNodeKind::Outcome,
                ..
            })
        ),
        "{refused:?}"
    );
    let outcome = work.id_for(WorkNodeKind::Outcome, "out").expect("id");
    assert!(
        work.node(&outcome).await.is_err(),
        "a refused escalation writes nothing"
    );

    drop(work);
    let work = open(&dir).await;
    assert!(work.node(&up.id).await.expect("read").escalated);
    assert!(!work.node(&plain.id).await.expect("read").escalated);
    assert!(Author::new(hylla_work::DEVELOPER).unwrap().is_developer());
    assert!(!orch().is_developer());
}
