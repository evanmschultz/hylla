//! Explicit consumers prepare only their required scale on a direct test run.
//! The optional wrapper owns seeds until its immediate consumer exits; detached
//! descendants are not joined. Each consumer opens an independent writable copy.
//! No latency threshold or statistical-tail claim belongs to this preparation check.

#[path = "support/big_board.rs"]
mod big_board;

use big_board::{PreparedBoard, Scale};
use hylla_work::{Author, NewWorkNode, WorkEdge, WorkEdgeKind, WorkNodeKind};
use sha2::{Digest, Sha256};

#[test]
fn tenfold_counts_include_every_template_offset() {
    let base = Scale::Base.population();
    let ten = Scale::Tenfold.population();
    assert_eq!(base.cards, 1_500);
    assert_eq!(base.questions, 201);
    assert_eq!(base.answers, 201);
    assert_eq!(base.comments, 26_563);
    assert_eq!(base.receipts, 41_713);
    for (small, large) in [
        (base.cards, ten.cards),
        (base.questions, ten.questions),
        (base.answers, ten.answers),
        (base.comments, ten.comments),
        (base.receipts, ten.receipts),
        (base.addressed_to_reader, ten.addressed_to_reader),
        (base.receipts_for_reader, ten.receipts_for_reader),
    ] {
        assert_eq!(large, small * 10);
    }
}

#[tokio::test]
async fn tenfold_preparation_validates_actual_population_and_reopened_projections() {
    let prepared = PreparedBoard::acquire(Scale::Tenfold).await;
    let consumer = prepared.writable_copy().await;
    assert_eq!(
        consumer
            .work
            .card_facts_starting_at("", consumer.pin)
            .await
            .expect("tenfold cards")
            .len(),
        15_000
    );
}

#[tokio::test]
async fn preparation_reopens_ready_isolates_writers_and_preserves_seed() {
    let prepared = PreparedBoard::acquire(Scale::Base).await;
    let seed_before = Sha256::digest(std::fs::read(prepared.seed_path()).expect("seed bytes"));
    let mut wrong = Scale::Base.population();
    wrong.comments -= 1;
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            big_board::validate_population(prepared.seed_path(), wrong);
        }))
        .is_err(),
        "population validation must reject an omitted template row"
    );
    let first = prepared.writable_copy().await;
    let second = prepared.writable_copy().await;
    assert_ne!(first.path, second.path);
    assert_ne!(
        first.path.parent(),
        second.path.parent(),
        "settings roots must differ"
    );
    let first_settings = hylla_settings::SettingsDb::open(first.path.with_file_name("settings.db"))
        .await
        .expect("first settings");
    let second_settings =
        hylla_settings::SettingsDb::open(second.path.with_file_name("settings.db"))
            .await
            .expect("second settings");
    hylla_work::board_columns(&first_settings)
        .await
        .expect("first columns");
    hylla_work::board_columns(&second_settings)
        .await
        .expect("second columns");

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    big_board::assert_counter_sees_writes(&first.dir);

    // A disabled observer must not make a read/write guard pass vacuously.
    let reads = first
        .work
        .reader_payload_row_count()
        .expect("real reader observer");
    let before = first
        .work
        .node(&first.seeded.card)
        .await
        .expect("read control");
    assert!(
        first
            .work
            .reader_payload_row_count()
            .expect("reader observer")
            > reads
    );
    let queries = first
        .work
        .reader_high_water_query_count()
        .expect("query observer");
    first.work.high_water().await.expect("mark control");
    assert!(
        first
            .work
            .reader_high_water_query_count()
            .expect("query observer")
            > queries
    );
    let commits = first.work.cas_commit_count().expect("real CAS observer");
    let comment = first
        .work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "copy-only-comment".to_owned(),
                author: Author::new("writer").expect("author"),
                body: "only the first writable copy sees this".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, before.id.clone())],
        )
        .await
        .expect("write control");
    assert!(first.work.cas_commit_count().expect("CAS observer") > commits);
    assert!(first.work.high_water().await.expect("changed mark") > first.pin);
    assert_eq!(
        second.work.high_water().await.expect("unchanged mark"),
        second.pin
    );
    let first_thread = first
        .work
        .card_thread_head_at(
            &before.id,
            first.work.high_water().await.expect("first pin"),
        )
        .await
        .expect("first thread");
    let second_thread = second
        .work
        .card_thread_head_at(&before.id, second.pin)
        .await
        .expect("second thread");
    let added_nodes = [comment.id.clone()];
    let added_edges = [WorkEdge {
        from: comment.id.clone(),
        kind: WorkEdgeKind::On,
        to: before.id.clone(),
    }];
    let mut expected_comments = second_thread.ids_of(WorkNodeKind::Comment);
    assert!(!expected_comments.contains(&comment.id));
    expected_comments.extend(added_nodes.iter().cloned());
    expected_comments.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    assert_eq!(
        first_thread.ids_of(WorkNodeKind::Comment),
        expected_comments
    );
    assert_eq!(
        first_thread
            .edges_from(&comment.id)
            .expect("new comment edges"),
        added_edges
    );
    assert!(!second_thread.ids_contains(&comment.id));
    assert!(
        second_thread
            .edges_from(&comment.id)
            .expect("isolated comment edges")
            .is_empty()
    );
    // Thread row accounting includes both the entry and its ownership edge.
    assert_eq!(
        first_thread.rows_read(),
        second_thread.rows_read() + added_nodes.len() + added_edges.len()
    );
    assert_eq!(
        first
            .work
            .node(&comment.id)
            .await
            .expect("written comment")
            .body,
        "only the first writable copy sees this"
    );
    assert!(
        first
            .work
            .receipt_projection_status()
            .await
            .expect("first projections")
    );
    assert!(
        second
            .work
            .receipt_projection_status()
            .await
            .expect("second projections")
    );
    let seed_after = Sha256::digest(std::fs::read(prepared.seed_path()).expect("seed bytes"));
    assert_eq!(
        seed_after, seed_before,
        "consumers must not change the seed"
    );
}
