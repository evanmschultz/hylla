//! The board embedding worker's lease, fence and failure marks, at the
//! adapter, in both board file formats. Real files on a temp folder.

mod board_embed_support;

use board_embed_support::*;
use hylla_storage::EmbeddingOutcome;
use hylla_storage_sqlite::{BoardEmbedFence, BoardEmbedFenceLost, BoardEmbedRefused};
use hylla_test_support::board_format::BOARD_FORMATS;

#[tokio::test]
async fn a_first_claim_gets_epoch_one_and_the_vectors_are_not_valid() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, _path) = board(&dir, format).await;
        let before = store.board_embed_state(&scope(), NOW).await.expect("state");
        assert_eq!(
            (
                before.generation.as_deref(),
                before.vectors_valid,
                before.epoch
            ),
            (None, false, 0),
            "{format:?}: no row"
        );
        let fence = claim(&store, "a", NOW).await;
        assert_eq!(
            fence,
            BoardEmbedFence {
                owner: "a".into(),
                epoch: 1,
                lease_until_ms: NOW + LEASE
            },
            "{format:?}"
        );
        let state = store.board_embed_state(&scope(), NOW).await.expect("state");
        assert!(!state.vectors_valid, "{format:?}");
        assert!(state.lease_live, "{format:?}");
        assert_eq!(state.owner.as_deref(), Some("a"), "{format:?}");
        let later = store
            .board_embed_state(&scope(), NOW + LEASE)
            .await
            .expect("state");
        assert!(!later.lease_live, "{format:?}: the lease ends at its time");
    }
}

#[tokio::test]
async fn another_owner_waits_for_the_lease_then_takes_over_with_a_higher_epoch() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, _path) = board(&dir, format).await;
        let a = claim(&store, "a", NOW).await;
        let refused = store
            .board_embed_claim(&scope(), "b", &fixed(NOW + LEASE - 1), LEASE)
            .await
            .expect("claim");
        assert_eq!(refused, None, "{format:?}: a's lease is live");
        let b = claim(&store, "b", NOW + LEASE).await;
        assert_eq!(b.epoch, a.epoch + 1, "{format:?}");
        assert_eq!(b.lease_until_ms, NOW + 2 * LEASE, "{format:?}");
    }
}

/// A live lease is refused to every claim, its own owner's too; renew is how
/// an owner extends it, and renew keeps the epoch.
#[tokio::test]
async fn a_claim_is_refused_while_its_own_lease_is_live_and_renew_keeps_the_epoch() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let first = claim(&store, "a", NOW).await;
        let before = dump(&raw(&path));
        let again = store
            .board_embed_claim(&scope(), "a", &fixed(NOW + 50), LEASE)
            .await
            .expect("claim");
        assert_eq!(again, None, "{format:?}: its own lease is live");
        assert_eq!(dump(&raw(&path)), before, "{format:?}: nothing written");
        let renewed = store
            .board_embed_renew(&scope(), &first, &fixed(NOW + 50), LEASE)
            .await
            .expect("renew")
            .expect("renewed");
        assert_eq!(
            (renewed.epoch, renewed.lease_until_ms),
            (first.epoch, NOW + 50 + LEASE),
            "{format:?}"
        );
        let state = store
            .board_embed_state(&scope(), NOW + 50)
            .await
            .expect("state");
        assert_eq!(state.epoch, first.epoch, "{format:?}: renew keeps it");
    }
}

/// Every successful claim mints the next epoch, whoever claims and however
/// the lease before it ended.
#[tokio::test]
async fn every_claim_raises_the_epoch_by_one() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, _path) = board(&dir, format).await;
        let first = claim(&store, "a", NOW).await;
        assert_eq!(first.epoch, 1, "{format:?}: a fresh board");
        let expired = claim(&store, "a", first.lease_until_ms).await;
        assert_eq!(expired.epoch, 2, "{format:?}: the same owner after expiry");
        assert!(
            store
                .board_embed_release(&scope(), &expired)
                .await
                .expect("release"),
            "{format:?}"
        );
        let other = claim(&store, "b", expired.lease_until_ms - 1).await;
        assert_eq!(other.epoch, 3, "{format:?}: another owner after release");
        let back = claim(&store, "a", other.lease_until_ms).await;
        assert_eq!(back.epoch, 4, "{format:?}: back to the first owner");
        let state = store
            .board_embed_state(&scope(), back.lease_until_ms - 1)
            .await
            .expect("state");
        assert_eq!(
            (state.epoch, state.owner.as_deref()),
            (4, Some("a")),
            "{format:?}"
        );
    }
}

#[tokio::test]
async fn renew_fails_after_expiry_and_after_a_take_over() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, _path) = board(&dir, format).await;
        let a = claim(&store, "a", NOW).await;
        let late = store
            .board_embed_renew(&scope(), &a, &fixed(NOW + LEASE), LEASE)
            .await
            .expect("renew");
        assert_eq!(late, None, "{format:?}: expired");
        let _b = claim(&store, "b", NOW + LEASE).await;
        let after = store
            .board_embed_renew(&scope(), &a, &fixed(NOW + LEASE + 1), LEASE)
            .await
            .expect("renew");
        assert_eq!(after, None, "{format:?}: taken over");
        let state = store
            .board_embed_state(&scope(), NOW + LEASE + 1)
            .await
            .expect("state");
        assert_eq!(state.owner.as_deref(), Some("b"), "{format:?}");
    }
}

#[tokio::test]
async fn a_stale_release_changes_nothing_and_a_live_one_frees_the_scope() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let a = claim(&store, "a", NOW).await;
        let b = claim(&store, "b", NOW + LEASE).await;
        let before = dump(&raw(&path));
        assert!(
            !store
                .board_embed_release(&scope(), &a)
                .await
                .expect("release"),
            "{format:?}"
        );
        assert_eq!(dump(&raw(&path)), before, "{format:?}: stale release");
        assert!(
            store
                .board_embed_release(&scope(), &b)
                .await
                .expect("release"),
            "{format:?}"
        );
        let state = store
            .board_embed_state(&scope(), NOW + LEASE)
            .await
            .expect("state");
        assert_eq!((state.owner, state.lease_live), (None, false), "{format:?}");
        let again = claim(&store, "b", NOW + LEASE + 1).await;
        assert_eq!(
            again.epoch,
            b.epoch + 1,
            "{format:?}: an unowned claim raises it"
        );
    }
}

/// A claim whose answer was dropped leaves its owner's lease with no fence:
/// a release by that owner frees it whatever the epoch, and another
/// owner's name changes nothing.
#[tokio::test]
async fn a_release_by_owner_frees_only_that_owners_lease() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let a = claim(&store, "a", NOW).await;
        let before = dump(&raw(&path));
        assert!(
            !store
                .board_embed_release_owner(&scope(), "b")
                .await
                .expect("release"),
            "{format:?}"
        );
        assert_eq!(dump(&raw(&path)), before, "{format:?}: not b's lease");
        assert!(
            store
                .board_embed_release_owner(&scope(), "a")
                .await
                .expect("release"),
            "{format:?}"
        );
        let state = store
            .board_embed_state(&scope(), NOW + 1)
            .await
            .expect("state");
        assert_eq!((state.owner, state.lease_live), (None, false), "{format:?}");
        let b = claim(&store, "b", NOW + 1).await;
        assert_eq!(b.epoch, a.epoch + 1, "{format:?}: the next claim raises it");
    }
}

/// Another owner's fence, an old epoch, and an expired lease with no one
/// after it: every fenced write refuses with the right reason and writes
/// nothing.
#[tokio::test]
async fn every_write_refuses_a_lost_fence_and_writes_nothing() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        {
            let conn = raw(&path);
            insert(&conn, "a", "work.card", 1, CARD);
            insert(&conn, "b", "work.comment", 2, TEXT);
        }
        let old = ready(&store, "a").await;
        assert!(
            store
                .board_embed_release(&scope(), &old)
                .await
                .expect("release")
        );
        let live = claim(&store, "a", NOW).await;
        assert_eq!(live.epoch, old.epoch + 1, "control: a new epoch");
        let other = BoardEmbedFence {
            owner: "b".into(),
            ..live.clone()
        };
        let before = dump(&raw(&path));
        for (fence, now_ms, lost) in [
            (&other, NOW, BoardEmbedFenceLost::OtherOwner),
            (&old, NOW, BoardEmbedFenceLost::OldEpoch),
            (
                &live,
                live.lease_until_ms,
                BoardEmbedFenceLost::LeaseExpired,
            ),
        ] {
            let renewed = store
                .board_embed_renew(&scope(), fence, &fixed(now_ms), LEASE)
                .await
                .expect("renew");
            assert_eq!(renewed, None, "{format:?}: renew with {lost:?}");
            for (name, refusal) in every_write(&store, fence, now_ms).await {
                assert_eq!(
                    refusal,
                    Some(BoardEmbedRefused::FenceLost(lost)),
                    "{format:?}: {name} with {lost:?}"
                );
            }
            assert_eq!(dump(&raw(&path)), before, "{format:?}: {lost:?} wrote");
        }
        // Control: the live fence does write.
        let wrote = every_write(&store, &live, NOW).await;
        assert!(
            wrote.iter().any(|(_, refusal)| refusal.is_none()),
            "control: {wrote:?}"
        );
        assert_ne!(dump(&raw(&path)), before, "control: {format:?}");
    }
}

#[tokio::test]
async fn a_piece_fails_at_its_try_limit_and_an_unqueued_piece_is_ignored() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        let fence = ready(&store, "w").await;
        let fail = |n: i64| {
            let (store, fence) = (&store, &fence);
            async move {
                let mut try_n = failure("a", "work.card", 1, CARD, &format!("error {n}"), 3);
                try_n.retry_in_ms = n;
                done(
                    store
                        .board_embed_piece_failed(&scope(), fence, &fixed(NOW), MODEL, &try_n)
                        .await
                        .expect("piece"),
                )
            }
        };
        assert!(fail(1).await, "{format:?}");
        assert!(fail(2).await, "{format:?}");
        assert_eq!(
            queued(&conn),
            [("a".into(), 1, "waiting".into(), 2)],
            "{format:?}: two tries, still waiting"
        );
        let (error, next): (String, i64) = conn
            .query_row(
                "SELECT last_error, next_try_ms FROM board_embed_queue",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("row");
        assert_eq!((error.as_str(), next), ("error 2", NOW + 2), "{format:?}");
        assert!(fail(3).await, "{format:?}");
        assert_eq!(
            queued(&conn),
            [("a".into(), 1, "failed".into(), 3)],
            "{format:?}: failed at the limit"
        );
        assert!(!fail(4).await, "{format:?}: a failed row is not queued");
        let gone = done(
            store
                .board_embed_piece_failed(
                    &scope(),
                    &fence,
                    &fixed(NOW),
                    MODEL,
                    &failure("nothing", "work.card", 9, CARD, "x", 3),
                )
                .await
                .expect("piece"),
        );
        assert!(!gone, "{format:?}");
    }
}

#[tokio::test]
async fn the_provider_pause_touches_no_tries_and_a_new_owner_reads_it() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        insert(&conn, "b", "work.comment", 2, TEXT);
        let fence = ready(&store, "w").await;
        let clock = fixed(NOW);
        done(
            store
                .board_embed_piece_failed(
                    &scope(),
                    &fence,
                    &clock,
                    MODEL,
                    &failure("b", "work.comment", 2, TEXT, "bad", 1),
                )
                .await
                .expect("piece"),
        );
        for n in 0..5 {
            done(
                store
                    .board_embed_provider_failed(&scope(), &fence, &clock, MODEL, "down", 5_000 + n)
                    .await
                    .expect("provider"),
            );
        }
        assert_eq!(
            queued(&conn),
            [waiting("a", 1), ("b".into(), 2, "failed".into(), 1)],
            "{format:?}: tries untouched"
        );
        let state = store.board_embed_state(&scope(), NOW).await.expect("state");
        assert_eq!(
            (
                state.provider_failure.as_deref(),
                state.provider_failures,
                state.provider_next_probe_ms
            ),
            (Some("down"), 5, Some(NOW + 5_004)),
            "{format:?}"
        );
        let other = claim(&store, "x", fence.lease_until_ms).await;
        assert_eq!(other.epoch, fence.epoch + 1, "control: a take-over");
        let seen = store
            .board_embed_state(&scope(), fence.lease_until_ms)
            .await
            .expect("state");
        assert_eq!(seen.provider_next_probe_ms, Some(NOW + 5_004), "{format:?}");
        done(
            store
                .board_embed_provider_recovered(
                    &scope(),
                    &other,
                    &fixed(fence.lease_until_ms),
                    MODEL,
                )
                .await
                .expect("recovered"),
        );
        let state = store.board_embed_state(&scope(), NOW).await.expect("state");
        assert_eq!(
            (
                state.provider_failure,
                state.provider_failures,
                state.provider_next_probe_ms
            ),
            (None, 0, None),
            "{format:?}"
        );
        assert_eq!(
            queued(&conn),
            [waiting("a", 1), ("b".into(), 2, "failed".into(), 1)],
            "{format:?}: a failed piece stays failed"
        );
        assert_eq!(
            store
                .board_embed_retry_failed_keys(&scope(), &[(node_id("b"), at(2))])
                .await
                .expect("retry"),
            1,
            "{format:?}"
        );
        assert_eq!(
            queued(&conn),
            [waiting("a", 1), waiting("b", 2)],
            "{format:?}: back to waiting"
        );
        let (error, next): (Option<String>, Option<i64>) = conn
            .query_row(
                "SELECT last_error, next_try_ms FROM board_embed_queue WHERE node_id = ?1",
                [id("b")],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("row");
        assert_eq!((error, next), (None, None), "{format:?}");
    }
}

/// A too-long mark and a piece failure are separate states: a too-long row
/// is not counted a try.
#[tokio::test]
async fn a_too_long_row_is_not_a_queued_try() {
    let dir = tempfile::tempdir().expect("dir");
    let (store, path) = board(&dir, BOARD_FORMATS[1]).await;
    let conn = raw(&path);
    insert(&conn, "a", "work.card", 1, CARD);
    let fence = ready(&store, "w").await;
    let clock = fixed(NOW);
    done(
        store
            .board_embed_publish(
                &scope(),
                &fence,
                &clock,
                MODEL,
                vec![write_for(
                    "a",
                    "work.card",
                    1,
                    CARD,
                    EmbeddingOutcome::RejectedOverCap,
                )],
            )
            .await
            .expect("publish"),
    );
    let marked = done(
        store
            .board_embed_piece_failed(
                &scope(),
                &fence,
                &clock,
                MODEL,
                &failure("a", "work.card", 1, CARD, "x", 1),
            )
            .await
            .expect("piece"),
    );
    assert!(!marked);
    assert_eq!(queued(&conn), [("a".into(), 1, "too_long".into(), 0)]);
}

/// A late answer of the old model, under a lease that still holds, touches
/// neither the new model's queue nor its provider state.
#[tokio::test]
async fn a_late_write_of_the_old_model_is_refused_and_writes_nothing() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        let fence = ready(&store, "w").await;
        let clock = fixed(NOW);
        done(
            store
                .board_embed_begin_generation(&scope(), &fence, &clock, "model-two")
                .await
                .expect("begin"),
        );
        done(
            store
                .board_embed_provider_failed(&scope(), &fence, &clock, "model-two", "down", 50)
                .await
                .expect("control: the new model's pause"),
        );
        let before = dump(&conn);
        let piece = store
            .board_embed_piece_failed(
                &scope(),
                &fence,
                &clock,
                MODEL,
                &failure("a", "work.card", 1, CARD, "old", 1),
            )
            .await
            .expect("piece")
            .map(drop);
        let provider = store
            .board_embed_provider_failed(&scope(), &fence, &clock, MODEL, "old", 10)
            .await
            .expect("provider");
        let recovered = store
            .board_embed_provider_recovered(&scope(), &fence, &clock, MODEL)
            .await
            .expect("recovered");
        for (name, refusal) in [
            ("piece", piece),
            ("provider", provider),
            ("recovered", recovered),
        ] {
            assert_eq!(
                refusal,
                Err(BoardEmbedRefused::WrongGeneration),
                "{format:?}: {name}"
            );
        }
        assert_eq!(dump(&conn), before, "{format:?}: nothing written");
    }
}

/// A failed try of text that was since rewritten at the same version counts
/// nothing against the new text; a matching try does count.
#[tokio::test]
async fn a_failure_of_text_rewritten_in_place_leaves_the_new_text_waiting() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.comment", 1, TEXT);
        let fence = ready(&store, "w").await;
        let rewritten = r#"{"body":"rewritten"}"#;
        conn.execute(
            "UPDATE nodes SET content = ?1 WHERE name = 'a'",
            [rewritten],
        )
        .expect("rewrite");
        let before = dump(&conn);
        let old = done(
            store
                .board_embed_piece_failed(
                    &scope(),
                    &fence,
                    &fixed(NOW),
                    MODEL,
                    &failure("a", "work.comment", 1, TEXT, "old text", 1),
                )
                .await
                .expect("piece"),
        );
        assert!(!old, "{format:?}: not applied");
        assert_eq!(queued(&conn), [waiting("a", 1)], "{format:?}");
        assert_eq!(dump(&conn), before, "{format:?}: nothing written");
        let current = done(
            store
                .board_embed_piece_failed(
                    &scope(),
                    &fence,
                    &fixed(NOW),
                    MODEL,
                    &failure("a", "work.comment", 1, rewritten, "new text", 3),
                )
                .await
                .expect("piece"),
        );
        assert!(current, "control: {format:?}: the current text counts");
        assert_eq!(
            queued(&conn),
            [("a".into(), 1, "waiting".into(), 1)],
            "{format:?}"
        );
    }
}

/// A failed try of a replaced version touches neither the new version's row
/// nor a stale row left at the old version.
#[tokio::test]
async fn a_failure_of_a_replaced_version_touches_no_row() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.comment", 1, TEXT);
        let fence = ready(&store, "w").await;
        new_version(&conn, "a", "work.comment", 2, r#"{"body":"new text"}"#);
        conn.execute(
            "INSERT INTO board_embed_queue (scope_kind, artifact_id, branch, node_id, snapshot_start)
             VALUES ('artifact', 'hylla.work', 'main', ?1, ?2)",
            rusqlite::params![id("a"), at(1).value()],
        )
        .expect("a stale row");
        let before = dump(&conn);
        let marked = done(
            store
                .board_embed_piece_failed(
                    &scope(),
                    &fence,
                    &fixed(NOW),
                    MODEL,
                    &failure("a", "work.comment", 1, TEXT, "old version", 1),
                )
                .await
                .expect("piece"),
        );
        assert!(!marked, "{format:?}: not applied");
        assert_eq!(
            queued(&conn),
            [waiting("a", 1), waiting("a", 2)],
            "{format:?}"
        );
        assert_eq!(dump(&conn), before, "{format:?}: nothing written");
    }
}
