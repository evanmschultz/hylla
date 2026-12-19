//! What an edited or moved card leaves in `node_embeddings` once the worker
//! has drained the queue after each change: a measurement printed under
//! `--no-capture`. It holds only that the card keeps exactly one open vector;
//! the count of closed rows is printed, not judged.

use crate::board_embed_rig as rig;

use hylla_model::NodeId;
use hylla_test_support::rows::{closed_sql, open_sql};
use rig::{Rig, orch, until_idle};

const VECTORS: &str = "node_embeddings";
const STEPS: usize = 20;
const PRINTED: [usize; 4] = [1, 5, 10, 20];

/// `(open, closed)` content vectors of `id`, every row of the table, the
/// table's payload with its indexes, and the card's node rows.
fn print_counts(rig: &Rig, id: &NodeId, kind: &str, step: &str) -> i64 {
    let conn = rig::raw(&rig.path);
    let count = |sql: &str| -> i64 {
        conn.query_row(sql, [id.as_str()], |r| r.get(0))
            .expect("count")
    };
    let open = count(&format!(
        "SELECT count(*) FROM node_embeddings
         WHERE node_id = ?1 AND facet = 'content' AND {open}",
        open = open_sql("")
    ));
    let closed = count(&format!(
        "SELECT count(*) FROM node_embeddings
         WHERE node_id = ?1 AND facet = 'content' AND {closed}",
        closed = closed_sql("")
    ));
    let node_rows = count("SELECT count(*) FROM nodes WHERE node_id = ?1");
    let rows: i64 = conn
        .query_row(&format!("SELECT count(*) FROM {VECTORS}"), [], |r| r.get(0))
        .expect("rows");
    let payload: i64 = conn
        .query_row(
            "SELECT coalesce(sum(d.payload), 0) FROM dbstat d
             JOIN sqlite_master m ON m.name = d.name WHERE m.tbl_name = ?1",
            [VECTORS],
            |r| r.get(0),
        )
        .expect("dbstat payload");
    println!(
        "CLOSED-VECTORS kind={kind} step={step} open={open} closed={closed} vector_rows={rows} \
         vector_payload_bytes={payload} card_node_rows={node_rows}"
    );
    open
}

mod real_wait {
    use super::*;

    #[tokio::test]
    async fn closed_vectors_after_each_edit_of_a_card() {
        let rig = Rig::plain(false).await;
        let (mut worker, _) = rig.worker();
        let card = rig.card("edited", "todo", "Edited card", "words 0").await;
        until_idle(&mut worker).await;
        assert_eq!(print_counts(&rig, &card.id, "edit", "0"), 1);
        for step in 1..=STEPS {
            let now = rig.work.node(&card.id).await.expect("card");
            rig.work
                .revise(&now, orch(), &format!("words {step}"))
                .await
                .expect("edit");
            until_idle(&mut worker).await;
            if PRINTED.contains(&step) {
                let open = print_counts(&rig, &card.id, "edit", &step.to_string());
                assert_eq!(open, 1, "one open vector after edit {step}");
            }
        }
    }

    #[tokio::test]
    async fn closed_vectors_after_each_move_of_a_card() {
        let rig = Rig::plain(false).await;
        let (mut worker, _) = rig.worker();
        let card = rig
            .card("moved", "todo", "Moved card", "words that stay")
            .await;
        until_idle(&mut worker).await;
        assert_eq!(print_counts(&rig, &card.id, "move", "0"), 1);
        for step in 1..=STEPS {
            let column = if step % 2 == 1 { "doing" } else { "todo" };
            rig.move_to(&card.id, column).await;
            until_idle(&mut worker).await;
            if PRINTED.contains(&step) {
                let open = print_counts(&rig, &card.id, "move", &step.to_string());
                assert_eq!(open, 1, "one open vector after move {step}");
            }
        }
    }
}
