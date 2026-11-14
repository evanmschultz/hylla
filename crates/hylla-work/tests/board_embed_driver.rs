//! The board embedding worker over its real adapters: a real `work.db` and
//! `settings.db` in a temp folder, the real embedding route pointed at a
//! loopback provider, and an injected clock.

#[path = "support/board_embed_rig.rs"]
mod rig;

use hylla_board_embed::{Declared, PieceNow, Pieces, Settings, Turn};
use hylla_settings::{BoardCatchupSettings, shipped_board_catchup};
use hylla_work::board_embed::{EmbedLimits, worker_settings};
use hylla_work::{AttachPolicy, AttachmentFile, NewWorkNode, WorkEdgeKind, WorkNodeKind};
use rig::{DIM, Provider, Rig, START_MS, WIDE, bytes_of, limits, orch, until_idle, vector_of};

fn sorted(mut texts: Vec<String>) -> Vec<String> {
    texts.sort();
    texts
}

#[tokio::test]
async fn every_board_text_gets_one_vector_of_exactly_the_text_search_embeds() {
    let rig = Rig::plain(true).await;
    let card = rig.card("c1", "todo", "plover", "the card's body").await;
    let comment = rig
        .entry(WorkNodeKind::Comment, "c1-c", &card.id, "a comment")
        .await;
    let question = rig.question("c1-q", &card.id, "why so", "tell me").await;
    let answer = rig
        .work
        .answer(&question, orch(), "because")
        .await
        .expect("answer");
    let outcome = rig
        .entry(WorkNodeKind::Outcome, "c1-o", &card.id, "it shipped")
        .await;
    let (mut worker, requests) = rig.worker();

    until_idle(&mut worker).await;

    let texts = [
        (&card, "plover\n\nthe card's body"),
        (&comment, "a comment"),
        (&question, "why so\n\ntell me"),
        (&answer, "because"),
        (&outcome, "it shipped"),
    ];
    for (node, _) in &texts {
        assert_eq!(rig.open_vectors(&node.id), 1, "{:?}", node.kind);
    }
    assert_eq!(rig.queued(), 0, "the queue is empty");
    assert_eq!(
        sorted(rig.sent()),
        sorted(texts.iter().map(|(_, t)| (*t).to_owned()).collect()),
        "the provider got exactly the texts search embeds"
    );
    let stored = rig.open_vector_bytes();
    for (node, text) in &texts {
        let want = bytes_of(&vector_of("fixture-a", text));
        assert!(
            stored
                .iter()
                .any(|(id, bytes)| id == node.id.as_str() && *bytes == want),
            "{:?} holds the vector of its own text",
            node.kind
        );
    }
    assert_eq!(
        requests.attempts(),
        rig.requests() as u64,
        "every request counted"
    );
    assert_eq!(requests.texts(), 5);
    assert_eq!(requests.completed(), requests.attempts());
}

#[tokio::test]
async fn a_private_card_and_its_comment_are_never_sent_and_wait_untried() {
    let rig = Rig::plain(true).await;
    let open = rig.card("open", "todo", "open", "in sight").await;
    let secret = rig.card("hid", "secret", "hidden", "never send").await;
    let note = rig
        .entry(WorkNodeKind::Comment, "hid-c", &secret.id, "nor this")
        .await;
    let (mut worker, _) = rig.worker();

    until_idle(&mut worker).await;

    assert_eq!(rig.sent(), vec!["open\n\nin sight".to_owned()]);
    assert_eq!(rig.open_vectors(&open.id), 1);
    for id in [&secret.id, &note.id] {
        assert_eq!(rig.open_vectors(id), 0);
        let row = rig.queue_row(id).expect("still queued");
        assert_eq!(row.state, "waiting");
        assert_eq!(row.tries, 0, "holding back is not a try");
        assert_eq!(row.next_try_ms, Some(START_MS + limits().held_wait_ms));
    }
}

#[tokio::test]
async fn with_comments_off_comments_wait_and_cards_are_embedded() {
    let rig = Rig::plain(false).await;
    let card = rig.card("c", "todo", "a card", "text").await;
    let comment = rig
        .entry(WorkNodeKind::Comment, "c-c", &card.id, "a remark")
        .await;
    let (mut worker, _) = rig.worker();

    until_idle(&mut worker).await;

    assert_eq!(rig.sent(), vec!["a card\n\ntext".to_owned()]);
    assert_eq!(rig.open_vectors(&card.id), 1);
    assert_eq!(rig.open_vectors(&comment.id), 0);
    let row = rig.queue_row(&comment.id).expect("held");
    assert_eq!((row.state.as_str(), row.tries), ("waiting", 0));
    assert_eq!(row.next_try_ms, Some(START_MS + limits().held_wait_ms));
}

#[tokio::test]
async fn a_run_step_and_a_file_send_nothing_and_store_nothing() {
    let rig = Rig::plain(true).await;
    let card = rig.card("c", "todo", "a card", "text").await;
    let run = rig
        .work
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
    let step = rig
        .work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Card,
                key: "run1:step".to_owned(),
                author: orch(),
                body: "running".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::StepOf, run.id.clone())],
        )
        .await
        .expect("step");
    let files = tempfile::tempdir().expect("files");
    let path = files.path().join("notes.txt");
    std::fs::write(&path, b"file words").expect("file");
    let policy = rig.work.attach_policy(AttachPolicy::new(
        std::num::NonZeroU64::new(1024).expect("non-zero"),
    ));
    let file = AttachmentFile::probe(&path, Some("text/plain"), &policy).expect("probe");
    let attached = rig
        .work
        .attach(&card.id, orch(), file)
        .await
        .expect("attach");
    let ports = rig.ports();
    for node in [&step, &attached] {
        let version = rig.open_version(&node.id);
        assert_eq!(
            ports.pieces.read(&node.id, version).await.expect("read"),
            PieceNow::Gone,
            "{:?}",
            node.kind
        );
    }
    let (mut worker, _) = rig.worker();

    until_idle(&mut worker).await;

    assert_eq!(rig.sent(), vec!["a card\n\ntext".to_owned()]);
    assert_eq!(rig.open_vectors(&step.id), 0);
    assert_eq!(rig.open_vectors(&attached.id), 0);
    assert_eq!(rig.all_open_vectors(), 1);
}

#[tokio::test]
async fn the_revision_moves_on_a_settings_change_and_on_a_board_write_only() {
    let rig = Rig::plain(true).await;
    let card = rig.card("c", "todo", "a card", "text").await;
    let ports = rig.ports();
    let first = ports.pieces.revision().await.expect("revision");
    assert_eq!(
        ports.pieces.revision().await.expect("revision"),
        first,
        "nothing changed"
    );
    rig.settings
        .board_column_set_private("doing", true)
        .await
        .expect("a settings change");
    let after_settings = ports.pieces.revision().await.expect("revision");
    assert_ne!(after_settings, first, "a settings change moves it");
    rig.move_to(&card.id, "doing").await;
    let after_move = ports.pieces.revision().await.expect("revision");
    assert_ne!(after_move, after_settings, "a board write moves it");
    assert_eq!(ports.pieces.revision().await.expect("revision"), after_move);
}

#[tokio::test]
async fn a_declared_width_other_than_the_index_stops_before_any_request() {
    let rig = Rig::new(
        "embed_wide",
        false,
        Some(DIM),
        Provider::Answer(Box::new(rig::vectors)),
    )
    .await;
    rig.card("c", "todo", "a card", "text").await;
    let (mut worker, _) = rig.worker();

    let Turn::Stopped { reason } = worker.turn().await else {
        panic!("the worker must stop");
    };
    assert!(reason.contains(&WIDE.to_string()), "{reason}");
    assert!(reason.contains(&DIM.to_string()), "{reason}");
    assert_eq!(rig.requests(), 0, "the provider is never called");
    assert!(worker.fence().is_none(), "no lease is kept");

    let unmade = Rig::new(
        "embed_a",
        false,
        None,
        Provider::Answer(Box::new(rig::vectors)),
    )
    .await;
    let ports = unmade.ports();
    let Declared::WidthDiffers { reason } = ports.pieces.declared().await.expect("declared") else {
        panic!("no index yet: nothing can be published");
    };
    assert!(reason.contains("not made yet"), "{reason}");
}

#[tokio::test]
async fn without_a_key_the_turn_says_so_and_gives_the_lease_back() {
    let rig = Rig::new(
        "embed_keyed",
        false,
        Some(DIM),
        Provider::Answer(Box::new(rig::vectors)),
    )
    .await;
    rig.card("c", "todo", "a card", "text").await;
    let (mut worker, requests) = rig.worker();

    assert_eq!(
        worker.turn().await,
        Turn::NoKey {
            wait_ms: limits().no_key_wait_ms
        }
    );
    assert!(worker.fence().is_none());
    let (_, _, _, owner) = rig.state_row();
    assert_eq!(owner, None, "the store holds no owner");
    assert_eq!(rig.requests(), 0);
    assert_eq!(requests.attempts(), 0);
}

#[test]
fn the_worker_settings_are_the_declared_values() {
    let catchup = shipped_board_catchup().expect("shipped");
    let limits = limits();
    let settings = worker_settings(&catchup, &limits).expect("settings");
    let lease_ms = i64::try_from(catchup.lease_ms).expect("fits");
    let page = u32::try_from(catchup.recovery_page_items).expect("fits");
    assert_eq!(
        settings,
        Settings {
            lease_ms,
            renew_when_left_ms: lease_ms - i64::try_from(catchup.renew_ms).expect("fits"),
            lease_margin_ms: limits.lease_margin_ms,
            request_timeout_ms: limits.request_timeout_ms,
            batch_pieces: limits.batch_pieces,
            close_page: page,
            fill_page: page,
            first_delay_ms: limits.first_delay_ms,
            max_delay_ms: limits.max_delay_ms,
            max_tries: limits.max_tries,
            no_key_wait_ms: limits.no_key_wait_ms,
            idle_wait_ms: limits.idle_wait_ms,
            held_wait_ms: limits.held_wait_ms,
        }
    );
}

#[test]
fn each_unworkable_worker_setting_is_refused_by_name() {
    let catchup = shipped_board_catchup().expect("shipped");
    let lease = i64::try_from(catchup.lease_ms).expect("fits");
    let bad: [(&str, EmbedLimits); 5] = [
        (
            "lease_margin_ms",
            EmbedLimits {
                lease_margin_ms: lease,
                ..limits()
            },
        ),
        (
            "first_delay_ms",
            EmbedLimits {
                first_delay_ms: limits().max_delay_ms + 1,
                ..limits()
            },
        ),
        (
            "max_tries",
            EmbedLimits {
                max_tries: 0,
                ..limits()
            },
        ),
        (
            "batch_pieces",
            EmbedLimits {
                batch_pieces: 0,
                ..limits()
            },
        ),
        (
            "held_wait_ms",
            EmbedLimits {
                held_wait_ms: 0,
                ..limits()
            },
        ),
    ];
    for (field, limits) in bad {
        let error = worker_settings(&catchup, &limits).expect_err(field);
        assert_eq!(error.field, field);
    }
    let renews_too_late = BoardCatchupSettings {
        renew_ms: catchup.lease_ms,
        ..catchup
    };
    assert_eq!(
        worker_settings(&renews_too_late, &limits())
            .expect_err("renew")
            .field,
        "renew_ms"
    );
}
