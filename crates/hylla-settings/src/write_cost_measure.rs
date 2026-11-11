//! How long one settings write waits on the disk: a row set through the real
//! `SettingsDb` on a real `settings.db` file, at each level of disk sync. A
//! measurement, not a gate: it prints the tail, where a stalled sync shows,
//! and asserts only that every write landed.

use super::*;

/// Writes per level: enough that a rare stalled sync shows in the tail.
const WRITES: usize = 500;

/// One write's ms at `synchronous` (the level as opened when `None`), sorted,
/// with the level the connection ran at.
async fn per_write_ms(synchronous: Option<&'static str>) -> (i64, Vec<f64>) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
    let db = SettingsDb::open(&path).await.expect("open");
    let level: i64 = db
        .conn()
        .with_conn(move |conn| {
            if let Some(level) = synchronous {
                conn.pragma_update(None, "synchronous", level)
                    .map_err(|e| SettingsError::CorruptRow(e.to_string()))?;
            }
            conn.query_row("PRAGMA synchronous", (), |row| row.get(0))
                .map_err(|e| SettingsError::CorruptRow(e.to_string()))
        })
        .await
        .expect("sync level");
    let mut samples = Vec::with_capacity(WRITES);
    for i in 0..WRITES {
        let started = std::time::Instant::now();
        db.setting_set(
            hylla_config::STORAGE_ROW,
            &serde_json::json!({ "db_path": format!("/measured/{i}.db") }),
        )
        .await
        .expect("write the row");
        samples.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    samples.sort_by(f64::total_cmp);
    (level, samples)
}

#[tokio::test]
#[ignore = "a measurement on a real file: run with --ignored --nocapture"]
async fn one_settings_writes_disk_wait_at_each_sync_level() {
    for (name, level) in [
        ("shipped", None),
        ("normal", Some("NORMAL")),
        ("full", Some("FULL")),
    ] {
        let (ran_at, ms) = per_write_ms(level).await;
        let at = |share: usize| ms[(WRITES * share / 100).min(WRITES - 1)];
        eprintln!(
            "SETTINGS_WRITE_TAIL sync={name} level={ran_at} writes={WRITES} p50_ms={:.3} \
             p95_ms={:.3} p99_ms={:.3} max_ms={:.3} over_100ms={} over_1s={}",
            at(50),
            at(95),
            at(99),
            ms[WRITES - 1],
            ms.iter().filter(|v| **v > 100.0).count(),
            ms.iter().filter(|v| **v > 1000.0).count(),
        );
    }
}
