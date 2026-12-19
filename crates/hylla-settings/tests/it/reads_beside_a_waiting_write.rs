//! A handle's own write that waits out a rival's lock never holds up the
//! handle's reads: each read answers at once with the last committed value.

use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use hylla_settings::{OpenLockBudget, SettingsDb};

/// Long enough that a read queued behind the waiting write is caught by
/// [`READ_BOUND`], short enough that the write still lands after the release.
const WRITE_WAIT: Duration = Duration::from_secs(2);
const READ_BOUND: Duration = Duration::from_millis(500);

async fn bounded<T>(name: &str, read: impl std::future::Future<Output = T>) -> T {
    let started = Instant::now();
    let value = tokio::time::timeout(Duration::from_secs(10), read)
        .await
        .unwrap_or_else(|_| panic!("{name} hung"));
    let took = started.elapsed();
    assert!(
        took < READ_BOUND,
        "{name} took {took:?} behind the handle's waiting write"
    );
    value
}

mod real_wait {
    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reads_answer_at_once_while_the_handles_own_write_waits_on_a_rival() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("UTF-8 path");
        let budget = OpenLockBudget::new(
            NonZeroU32::new(8).expect("nonzero"),
            Duration::from_millis(10),
            Duration::from_millis(50),
        )
        .with_busy_timeout(WRITE_WAIT);
        let db = SettingsDb::open_with_lock_budget(&path, budget)
            .await
            .expect("open");
        db.setting_set("k", &serde_json::json!(1))
            .await
            .expect("seed");
        let rival = rusqlite::Connection::open(path.as_std_path()).expect("rival");
        rival
            .execute_batch("BEGIN EXCLUSIVE; UPDATE settings SET value = '2' WHERE key = 'k'")
            .expect("the rival writes under its exclusive lock");

        let writer = db.clone();
        let write =
            tokio::spawn(async move { writer.setting_set("written", &serde_json::json!(3)).await });
        // Lets the write take the handle's turn and start waiting on the rival.
        tokio::time::sleep(Duration::from_millis(100)).await;

        let got = bounded("setting_get", db.setting_get("k")).await;
        assert_eq!(
            got.expect("read").map(|e| e.value),
            Some(serde_json::json!(1)),
            "the last committed value"
        );
        let listed = bounded("setting_list", db.setting_list(None))
            .await
            .expect("list");
        assert!(
            listed
                .items
                .iter()
                .any(|e| e.key == "k" && e.value == serde_json::json!(1)),
            "{listed:?}"
        );
        bounded("board_names", db.board_names())
            .await
            .expect("board names");
        let held = bounded("change_token", db.change_token())
            .await
            .expect("token");
        bounded("board_delivery_token", db.board_delivery_token())
            .await
            .expect("delivery token");
        assert_eq!(
            bounded(
                "settings_request_decision",
                db.settings_request_decision("no-such-request")
            )
            .await
            .expect("decision"),
            None
        );
        assert!(
            !write.is_finished(),
            "the write must still be waiting on the rival, or nothing was proven"
        );

        rival.execute_batch("COMMIT").expect("the rival commits");
        write
            .await
            .expect("the write task")
            .expect("the write lands once the rival commits");
        assert_eq!(
            db.setting_get("written")
                .await
                .expect("read")
                .map(|e| e.value),
            Some(serde_json::json!(3))
        );
        assert_eq!(
            db.setting_get("k").await.expect("read").map(|e| e.value),
            Some(serde_json::json!(2)),
            "the rival's commit is seen"
        );
        assert_ne!(
            db.change_token().await.expect("token"),
            held,
            "the rival's commit and the handle's write move the token"
        );
    }
}
