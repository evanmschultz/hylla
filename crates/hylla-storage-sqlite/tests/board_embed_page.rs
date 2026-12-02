//! What the queue's page read costs behind many rows that wait but are not
//! due, counted in SQLite steps so the measure does not depend on time.

mod board_embed_support;

use board_embed_support::*;
use hylla_test_support::board_format::BOARD_FORMATS;

/// The steps of a one-row page over `not_due` rows not yet due and one due
/// row, the last in key order. Prints the measure.
async fn page_steps(not_due: usize) -> u64 {
    let dir = tempfile::tempdir().expect("dir");
    let (store, path) = board(&dir, BOARD_FORMATS[1]).await;
    let mut ids: Vec<String> = (0..=not_due).map(|i| id(&format!("n{i}"))).collect();
    ids.sort();
    {
        let mut conn = raw(&path);
        let tx = conn.transaction().expect("tx");
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO board_embed_queue (scope_kind, artifact_id, branch, node_id, snapshot_start, next_try_ms)
                     VALUES ('artifact', 'hylla.work', 'main', ?1, ?2, ?3)",
                )
                .expect("prepare");
            for (i, node) in ids.iter().enumerate() {
                let next = if i == not_due { None } else { Some(NOW + 1) };
                stmt.execute(rusqlite::params![node, at(1).value(), next])
                    .expect("row");
            }
        }
        tx.commit().expect("commit");
    }
    let before = store.reader_vm_step_count();
    let page = store
        .board_embed_queue_page(&scope(), NOW, 1)
        .await
        .expect("page");
    let steps = store.reader_vm_step_count() - before;
    println!("QUEUE-PAGE-COST rows={} due=1 steps={steps}", not_due + 1);
    assert_eq!(page.len(), 1, "{not_due}");
    assert_eq!(page[0].node_id.to_string(), ids[not_due], "{not_due}");
    steps
}

/// The read finds the due row without walking the rows that are not due: ten
/// times the rows costs about the same.
#[tokio::test]
async fn a_page_does_not_walk_the_rows_that_are_not_due() {
    let small = page_steps(2_000).await;
    let large = page_steps(20_000).await;
    assert!(
        large <= 2 * small + 50,
        "the page walks rows not due: {small} steps over 2,000 rows, {large} over 20,000"
    );
}
