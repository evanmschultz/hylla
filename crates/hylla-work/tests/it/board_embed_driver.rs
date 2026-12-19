//! The board embedding worker over its real adapters: a real `work.db` and
//! `settings.db` in a temp folder, the real embedding route pointed at a
//! loopback provider, and an injected clock.

use crate::board_embed_rig as rig;

use hylla_board_embed::{Declared, PieceNow, Pieces, Settings, Turn};
use hylla_settings::{
    BoardCatchupSettings, BoardEmbedSettings, shipped_board_catchup, shipped_board_embed,
};
use hylla_storage_sqlite::BOARD_EMBED_PARKED_MS;
use hylla_work::board_embed::worker_settings;
use hylla_work::{
    AttachPolicy, AttachmentFile, BoardEmbedder, BoardQuery, BoardSearch, BoardSearchPage,
    BoardVectors, MatchVia, NewWorkNode, WorkEdgeKind, WorkNodeKind,
};
use rig::{
    DIM, Provider, Rig, START_MS, WIDE, bytes_of, embed_row, limits, orch, until_idle, vector_of,
};

fn sorted(mut texts: Vec<String>) -> Vec<String> {
    texts.sort();
    texts
}

/// A search by meaning in each read, the narrow one and the whole one,
/// through the model the worker embeds with.
async fn by_meaning(rig: &Rig, text: &str) -> Vec<BoardSearchPage> {
    let model = BoardEmbedder::resolve(&rig.host, "embed_a").expect("declared model");
    let vectors = BoardVectors::reading(&rig.work, &rig.host, model, -1.0)
        .await
        .expect("vectors");
    let req = BoardSearch {
        query: Some(BoardQuery::Vector(text.to_owned())),
        ..BoardSearch::default()
    };
    vec![
        rig.work
            .search_board(&req, Some(&vectors))
            .await
            .expect("narrow read"),
        rig.work
            .search_board_whole_read_by_meaning(&req, Some(&vectors), None)
            .await
            .expect("whole read"),
    ]
}

mod real_wait {
    use super::*;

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
    async fn a_write_is_found_by_meaning_after_the_worker_runs_and_not_before() {
        let rig = Rig::plain(true).await;
        let card = rig
            .card("heron", "todo", "heron migration", "the birds fly south")
            .await;
        let query = "heron birds south";

        for page in by_meaning(&rig, query).await {
            assert!(page.cards.is_empty(), "no vector yet: {:?}", page.cards);
            assert_eq!(page.report.not_embedded_yet, 1, "{:?}", page.report);
        }
        assert_eq!(rig.all_open_vectors(), 0, "a search writes no vector");

        let (mut worker, _) = rig.worker();
        until_idle(&mut worker).await;

        assert_eq!(rig.open_vectors(&card.id), 1);
        for page in by_meaning(&rig, query).await {
            let hit = page.cards.first().expect("the card is found");
            assert_eq!(hit.key, "heron", "{:?}", page.cards);
            assert_eq!(hit.reasons[0].via, MatchVia::Vector, "{:?}", hit.reasons);
            assert_eq!(page.report.not_embedded_yet, 0, "{:?}", page.report);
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
        let row = rig.queue_row(&comment.id).expect("parked");
        assert_eq!((row.state.as_str(), row.tries), ("waiting", 0));
        assert_eq!(row.next_try_ms, Some(BOARD_EMBED_PARKED_MS));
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
async fn without_a_key_the_turn_says_so_and_writes_no_state_row() {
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
    let state_rows: i64 = rig::raw(&rig.path)
        .query_row("SELECT count(*) FROM board_embed_state", [], |row| {
            row.get(0)
        })
        .expect("state rows");
    assert_eq!(state_rows, 0, "no claim wrote a state row");
    assert_eq!(rig.requests(), 0);
    assert_eq!(requests.attempts(), 0);
}

#[test]
fn the_worker_settings_are_the_declared_values() {
    let catchup = shipped_board_catchup().expect("shipped");
    let embed = embed_row();
    let settings = worker_settings(&catchup, &embed).expect("settings");
    let ms = |value: u64| i64::try_from(value).expect("fits");
    let n = |value: u64| u32::try_from(value).expect("fits");
    let lease_ms = ms(catchup.lease_ms);
    let page = n(catchup.recovery_page_items);
    assert_eq!(
        settings,
        Settings {
            lease_ms,
            renew_when_left_ms: lease_ms - ms(catchup.renew_ms),
            lease_margin_ms: ms(embed.lease_margin_ms),
            request_timeout_ms: ms(embed.request_timeout_ms),
            batch_pieces: n(embed.batch_pieces),
            close_page: page,
            fill_page: page,
            first_delay_ms: ms(embed.first_delay_ms),
            max_delay_ms: ms(embed.max_delay_ms),
            max_tries: n(embed.max_tries),
            no_key_wait_ms: ms(embed.no_key_wait_ms),
            idle_wait_ms: ms(embed.idle_wait_ms),
            held_wait_ms: ms(embed.held_wait_ms),
            failed_retry_wait_ms: ms(embed.failed_retry_wait_ms),
        }
    );
    let shipped = shipped_board_embed().expect("shipped");
    worker_settings(&catchup, &shipped).expect("the two shipped rows fit each other");
}

#[test]
fn a_request_timeout_the_lease_cannot_give_in_full_is_refused_naming_the_three_values() {
    let catchup = shipped_board_catchup().expect("shipped");
    let good = embed_row();
    let room = catchup.lease_ms - good.lease_margin_ms;
    let too_long = BoardEmbedSettings {
        request_timeout_ms: room + 1,
        ..good
    };

    let error = worker_settings(&catchup, &too_long).expect_err("refused");

    assert_eq!(error.field, "request_timeout_ms");
    let message = error.to_string();
    for value in [room + 1, catchup.lease_ms, good.lease_margin_ms] {
        assert!(message.contains(&value.to_string()), "{message}");
    }
    let fits = BoardEmbedSettings {
        request_timeout_ms: room,
        ..good
    };
    worker_settings(&catchup, &fits).expect("a timeout that just fits");
    let shipped = shipped_board_embed().expect("shipped");
    worker_settings(&catchup, &shipped).expect("the seeded rows pass");
}

#[test]
fn each_unworkable_worker_setting_is_refused_by_name() {
    let catchup = shipped_board_catchup().expect("shipped");
    let good = embed_row();
    let bad: [(&str, BoardEmbedSettings); 7] = [
        (
            "lease_margin_ms",
            BoardEmbedSettings {
                lease_margin_ms: catchup.lease_ms,
                ..good
            },
        ),
        (
            "first_delay_ms",
            BoardEmbedSettings {
                first_delay_ms: good.max_delay_ms + 1,
                ..good
            },
        ),
        (
            "max_tries",
            BoardEmbedSettings {
                max_tries: 0,
                ..good
            },
        ),
        (
            "batch_pieces",
            BoardEmbedSettings {
                batch_pieces: 0,
                ..good
            },
        ),
        (
            "held_wait_ms",
            BoardEmbedSettings {
                held_wait_ms: 0,
                ..good
            },
        ),
        (
            "failed_retry_wait_ms",
            BoardEmbedSettings {
                failed_retry_wait_ms: u64::MAX,
                ..good
            },
        ),
        (
            "request_timeout_ms",
            BoardEmbedSettings {
                request_timeout_ms: u64::MAX,
                ..good
            },
        ),
    ];
    for (field, embed) in bad {
        let error = worker_settings(&catchup, &embed).expect_err(field);
        assert_eq!(error.field, field);
    }
    let renews_too_late = BoardCatchupSettings {
        renew_ms: catchup.lease_ms,
        ..catchup
    };
    assert_eq!(
        worker_settings(&renews_too_late, &good)
            .expect_err("renew")
            .field,
        "renew_ms"
    );
}
