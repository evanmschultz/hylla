//! What `remove_rows_of_closed_items` deletes on a real Compact file: only
//! the rows of the ids it is given, only where the id has no open node row in
//! the scope it is given, and every such row however many ids it is given.

use hylla_model::{ArtifactRef, NodeId, NodeIdBuilder, Scope, Snapshot};
use hylla_test_support::fixtures::{make_changeset, make_node};

use super::remove_rows_of_closed_items;
use crate::{SqliteError, SqliteStorage, scope_columns};

fn artifact() -> ArtifactRef {
    ArtifactRef::new("hylla.work", "main").expect("artifact")
}

fn item(name: &str) -> NodeId {
    NodeIdBuilder::new(&artifact()).segment(name).build()
}

/// A Compact board file in `dir`, both schema calls run.
async fn compact(dir: &tempfile::TempDir) -> SqliteStorage {
    let path = dir.path().join("work.db");
    hylla_test_support::board_format::create_compact_at(&path).expect("compact file");
    let storage = SqliteStorage::open_local_as(&path, crate::StoreRole::Work)
        .await
        .expect("open");
    storage
        .configure_write_contention(
            crate::WriteContention::from_millis(5_000, 8, 5, 200).expect("policy"),
        )
        .await
        .expect("contention");
    storage.ensure_schema().await.expect("schema");
    storage
        .ensure_work_receipt_schema()
        .await
        .expect("work schema");
    storage
}

/// Writes an open node row in the main scope for each of `names`.
async fn open_nodes(storage: &SqliteStorage, names: &[&str]) {
    let at = Snapshot::committed(1).expect("pin").value();
    let nodes = names
        .iter()
        .map(|name| make_node(&artifact(), name, at))
        .collect();
    storage
        .seed_raw(make_changeset(Scope::Artifact(artifact()), nodes))
        .await
        .expect("open nodes");
}

/// Writes one Delivered row for `reader` on each of `items`.
async fn rows_on(storage: &SqliteStorage, items: &[NodeId]) {
    let scale = Snapshot::SCALE;
    let values: Vec<String> = items
        .iter()
        .enumerate()
        .map(|(n, id)| {
            let seq = scale * (i64::try_from(n).expect("index") + 1);
            format!("('{id}', 'reader', '2026-11-12T10:00:00.000000Z', {seq})")
        })
        .collect();
    storage
        .conn
        .execute_batch(&format!(
            "INSERT INTO work_receipts (item, recipient, delivered_at, seq) VALUES {};",
            values.join(", ")
        ))
        .await
        .expect("rows");
}

/// The items that still have a row, in id order.
async fn items_with_rows(storage: &SqliteStorage) -> Vec<String> {
    storage
        .conn
        .with_read(|conn| {
            let mut statement =
                conn.prepare("SELECT DISTINCT item FROM work_receipts ORDER BY item")?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(SqliteError::from)
        })
        .await
        .expect("items with rows")
}

/// Runs the helper on `closed` for the main scope in one committed write.
async fn remove(storage: &SqliteStorage, closed: Vec<NodeId>) -> usize {
    let layout = storage.layout();
    let scope = Scope::Artifact(artifact());
    let (kind, artifact_id, branch) = scope_columns(&scope);
    let (kind, artifact_id, branch) = (kind.to_owned(), artifact_id.to_owned(), branch.to_owned());
    storage
        .conn
        .with_conn_once(move |conn| {
            let tx = conn.transaction()?;
            let removed = remove_rows_of_closed_items(
                &tx,
                layout,
                &kind,
                &artifact_id,
                &branch,
                closed.iter(),
            )?;
            tx.commit()?;
            Ok(removed)
        })
        .await
        .expect("remove")
}

/// An id passed in keeps its rows while it has an open node row in the scope
/// passed, and loses them when its only open node row is in another branch
/// or another artifact. Fails while the guard ignores open node rows, or
/// matches the scope kind against anything but the scope kind.
#[tokio::test]
async fn an_id_with_an_open_node_row_in_the_scope_keeps_its_rows() {
    let dir = tempfile::tempdir().expect("dir");
    let storage = compact(&dir).await;
    open_nodes(&storage, &["open", "other-branch", "other-artifact"]).await;
    storage
        .conn
        .execute_batch(&format!(
            "UPDATE nodes SET branch = 'other' WHERE node_id = '{}';
             UPDATE nodes SET artifact_id = 'hylla.other' WHERE node_id = '{}';",
            item("other-branch"),
            item("other-artifact")
        ))
        .await
        .expect("move two node rows out of the scope");
    let ids = [item("open"), item("other-branch"), item("other-artifact")];
    rows_on(&storage, &ids).await;

    let removed = remove(&storage, ids.to_vec()).await;

    assert_eq!(
        items_with_rows(&storage).await,
        vec![item("open").to_string()],
        "only the id open in the scope keeps its row"
    );
    assert_eq!(removed, 2, "the two rows open only elsewhere go");
}

/// A row of a closed item that is not passed in stays; a closed item passed
/// in loses its row, whether its node row is closed or gone. Fails while the
/// delete reaches past the ids it is given.
#[tokio::test]
async fn a_closed_item_not_passed_in_keeps_its_rows() {
    let dir = tempfile::tempdir().expect("dir");
    let storage = compact(&dir).await;
    open_nodes(&storage, &["closed"]).await;
    let scale = Snapshot::SCALE;
    storage
        .conn
        .execute_batch(&format!(
            "UPDATE nodes SET snapshot_end = snapshot_start + {scale} WHERE node_id = '{}';",
            item("closed")
        ))
        .await
        .expect("close the node row");
    let passed = [item("closed"), item("gone")];
    let untouched = item("closed-not-passed");
    rows_on(
        &storage,
        &[passed[0].clone(), passed[1].clone(), untouched.clone()],
    )
    .await;

    let removed = remove(&storage, passed.to_vec()).await;

    assert_eq!(
        items_with_rows(&storage).await,
        vec![untouched.to_string()],
        "only the closed item not passed in keeps its row"
    );
    assert_eq!(removed, 2, "the two passed items' rows go");
}

/// More ids than one delete binds: every row goes, and the count says so.
/// Fails while the helper runs only its first window.
#[tokio::test]
async fn every_window_of_a_long_list_is_removed() {
    const ITEMS: usize = 600;
    let dir = tempfile::tempdir().expect("dir");
    let storage = compact(&dir).await;
    let ids: Vec<NodeId> = (0..ITEMS).map(|n| item(&format!("gone{n:04}"))).collect();
    const { assert!(ITEMS > 2 * super::REMOVE_WINDOW, "control: three windows") };
    rows_on(&storage, &ids).await;

    let removed = remove(&storage, ids).await;

    assert_eq!(removed, ITEMS, "the count is every row");
    assert!(
        items_with_rows(&storage).await.is_empty(),
        "no row of a passed closed item stays"
    );
}
