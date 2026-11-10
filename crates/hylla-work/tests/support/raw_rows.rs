//! A damaged `work.db` row, written the way only a writer outside the graph
//! could write it: every graph write refuses a board row it cannot read.

use std::path::Path;

use hylla_model::{NodeId, Snapshot};

/// Closes `id`'s open version at `pin` and opens a copy of it there holding
/// `content`, on a plain connection to the `work.db` at `path`, so the
/// versions before `pin` still read as they were.
pub fn store_next_version(path: &Path, id: &NodeId, pin: Snapshot, content: &str) {
    let mut plain = rusqlite::Connection::open(path).expect("plain connection");
    let tx = plain.transaction().expect("transaction");
    let columns: Vec<String> = {
        let mut stmt = tx
            .prepare("SELECT name FROM pragma_table_info('nodes')")
            .expect("node columns");
        stmt.query_map([], |row| row.get(0))
            .expect("node columns")
            .collect::<Result<_, _>>()
            .expect("node columns")
    };
    let closed = tx
        .execute(
            "UPDATE nodes SET version_end = ?1 WHERE node_id = ?2 AND version_end IS NULL",
            (pin.value(), id.as_str()),
        )
        .expect("close the open version");
    assert_eq!(closed, 1, "{id} has one open version");
    let selected: Vec<String> = columns
        .iter()
        .map(|column| match column.as_str() {
            "uuid" => "?3".to_owned(),
            "version_start" => "?1".to_owned(),
            "version_end" => "NULL".to_owned(),
            "content" => "?4".to_owned(),
            other => format!("\"{other}\""),
        })
        .collect();
    let quoted: Vec<String> = columns.iter().map(|c| format!("\"{c}\"")).collect();
    let opened = tx
        .execute(
            &format!(
                "INSERT INTO nodes ({}) SELECT {} FROM nodes WHERE node_id = ?2 AND version_end = ?1",
                quoted.join(","),
                selected.join(",")
            ),
            (
                pin.value(),
                id.as_str(),
                uuid::Uuid::new_v4().to_string(),
                content,
            ),
        )
        .expect("open the damaged version");
    assert_eq!(opened, 1, "{id} gains one version");
    tx.commit().expect("commit");
}
