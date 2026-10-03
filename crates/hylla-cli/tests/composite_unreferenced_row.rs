//! A stored composite a workflow never references cannot fail that workflow's
//! read, whatever state the row is in.
//!
//! Lives here because corrupting a row's metadata needs a raw connection, and
//! this crate is the one that already reaches `settings.db` both ways.

use hylla_settings::SettingsDb;
use hylla_workflow::{
    CompositeLibrary, DEFINITION_SCHEMA_VERSION, WorkflowDefinition, seed_shipped_defaults,
};
use serde_json::json;

#[tokio::test]
async fn an_unreferenced_row_with_corrupt_metadata_does_not_fail_the_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("settings.db");
    let utf8 = path.to_str().expect("utf8 tempdir").to_owned();
    {
        let db = SettingsDb::open(&utf8).await.expect("open");
        seed_shipped_defaults(&db).await.expect("seed");
        db.workflow_upsert(
            "wf-judge",
            "judge only",
            DEFINITION_SCHEMA_VERSION,
            &json!({
                "id": "wf-judge", "name": "judge only", "schema_version": DEFINITION_SCHEMA_VERSION,
                "graph": {
                    "nodes": [
                        { "kind": "agent", "id": "draft", "agent_type": "writer",
                          "prompt": { "group": "workflow", "node_type": "writer", "action": "run" },
                          "inputs": {} },
                        { "kind": "composite", "id": "review", "composite": "judge",
                          "inputs": { "candidates": { "step": "draft", "field": null } } }
                    ],
                    "edges": [ { "from": "draft", "to": "review" } ]
                }
            }),
        )
        .await
        .expect("store the declaration");
    }
    {
        // Counted from the rows the statement itself returned.
        let changed: Vec<String> = rusqlite::Connection::open(&path)
            .expect("raw open")
            .prepare(
                "UPDATE workflow_composites SET created_at = 'not a time' WHERE name = 'fusion' \
                 RETURNING name",
            )
            .expect("prepare the corruption")
            .query_map((), |row| row.get(0))
            .expect("corrupt fusion's metadata")
            .collect::<Result<_, _>>()
            .expect("corrupted rows");
        assert_eq!(changed, ["fusion"], "the row to corrupt must exist");
    }

    let db = SettingsDb::open(&utf8).await.expect("reopen");
    assert!(
        CompositeLibrary::from_settings(&db).await.is_err(),
        "control: the corruption is real, so a read of every row fails"
    );
    let def = WorkflowDefinition::load_stored(&db, "wf-judge")
        .await
        .expect("a workflow using only judge ignores fusion's row")
        .expect("present");
    assert!(def.graph.nodes.iter().any(|n| n.id() == "review"));
}
