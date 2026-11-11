//! How long one board write waits on the disk: a comment created through the
//! real `WorkGraph` on a real `work.db` file, at each level of disk sync. A
//! measurement, not a gate: it prints the tail, where a stalled sync shows,
//! and asserts only that every write landed.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};

use super::*;

/// Writes per level: enough that a rare stalled sync shows in the tail.
const WRITES: usize = 500;

/// One write's ms at `synchronous` (the level as opened when `None`), sorted,
/// with the level the write connection ran at.
async fn per_write_ms(synchronous: Option<&'static str>) -> (i64, Vec<f64>) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut cascade = Cascade::new();
    for definition in [STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML] {
        cascade.push(Layer::defaults(definition).expect("definition"));
    }
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
    let work = WorkGraph::open_at(&path, &cascade).await.expect("open");
    let level = work
        .file
        .as_ref()
        .expect("opened from a file")
        .measure_with_synchronous(synchronous)
        .await
        .expect("sync level");
    let author = Author::new("orch").expect("author");
    let card = work
        .create_card(
            NewCard {
                key: "measured".to_owned(),
                author: author.clone(),
                title: "measured".to_owned(),
                column: "ready".to_owned(),
                body: "body".to_owned(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["ready"]).expect("columns"),
        )
        .await
        .expect("card");
    let mut samples = Vec::with_capacity(WRITES);
    for i in 0..WRITES {
        let started = std::time::Instant::now();
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: format!("comment-{i}"),
                author: author.clone(),
                body: format!("comment {i}"),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("comment");
        samples.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    samples.sort_by(f64::total_cmp);
    (level, samples)
}

#[tokio::test]
#[ignore = "a measurement on a real file: run with --ignored --nocapture"]
async fn one_board_writes_disk_wait_at_each_sync_level() {
    for (name, level) in [
        ("shipped", None),
        ("normal", Some("NORMAL")),
        ("full", Some("FULL")),
    ] {
        let (ran_at, ms) = per_write_ms(level).await;
        let at = |share: usize| ms[(WRITES * share / 100).min(WRITES - 1)];
        eprintln!(
            "WORK_WRITE_TAIL sync={name} level={ran_at} writes={WRITES} p50_ms={:.3} \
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
