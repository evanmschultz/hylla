//! Every statement this crate renders per window layout, in each layout,
//! against its pinned text. Both layouts render the NULL-open text, so one
//! text stands for both. A statement whose text changes on purpose changes
//! its row in [`TODAY`] in the same piece.

use crate::window::Layout;

/// Each statement this crate renders per layout, by name, in `layout`. A
/// builder runs with small sample arguments.
fn statements(layout: Layout) -> Vec<(&'static str, String)> {
    vec![
        (
            "apply::GRAFT_CARRYFORWARD_SQL",
            crate::apply::GRAFT_CARRYFORWARD_SQL.get(layout).to_owned(),
        ),
        (
            "apply::OPEN_CAS_ROW_SQL",
            crate::apply::OPEN_CAS_ROW_SQL.get(layout).to_owned(),
        ),
        (
            "apply::CLOSED_WINDOW_OVERLAP_SQL",
            crate::apply::CLOSED_WINDOW_OVERLAP_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "apply::OPEN_NODE_WINDOW_SQL",
            crate::apply::OPEN_NODE_WINDOW_SQL.get(layout).to_owned(),
        ),
        (
            "apply::CLOSED_EDGE_WINDOW_OVERLAP_SQL",
            crate::apply::CLOSED_EDGE_WINDOW_OVERLAP_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "apply::GRAFT_OPEN_ROW_SQL",
            crate::apply::GRAFT_OPEN_ROW_SQL.get(layout).to_owned(),
        ),
        (
            "apply::OPEN_EDGE_START_SQL",
            crate::apply::OPEN_EDGE_START_SQL.get(layout).to_owned(),
        ),
        (
            "apply::LIVE_CONTAINMENT_CHILDREN_SQL",
            crate::apply::LIVE_CONTAINMENT_CHILDREN_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "apply::DANGLING_EDGE_SQL",
            crate::apply::DANGLING_EDGE_SQL.get(layout).to_owned(),
        ),
        (
            "apply::LIVE_ALIAS_INVENTORY_SQL",
            crate::apply::LIVE_ALIAS_INVENTORY_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "apply::LIVE_ALIAS_PROJECTIONS_SQL",
            crate::apply::LIVE_ALIAS_PROJECTIONS_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "apply::FIRST_LIVE_EXPRESSES_MEMBER_SQL",
            crate::apply::FIRST_LIVE_EXPRESSES_MEMBER_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "apply::OPEN_ROW_VERSION_START_SQL",
            crate::apply::OPEN_ROW_VERSION_START_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "apply::OPEN_EDGE_WINDOW_SQL",
            crate::apply::OPEN_EDGE_WINDOW_SQL.get(layout).to_owned(),
        ),
        (
            "vector::OPEN_FACET_START_SQL",
            crate::vector::OPEN_FACET_START_SQL.get(layout).to_owned(),
        ),
        (
            "vector::CLOSE_OPEN_FACET_SQL",
            crate::vector::CLOSE_OPEN_FACET_SQL.get(layout).to_owned(),
        ),
        (
            "vector::REWRITE_OPEN_FACET_SQL",
            crate::vector::REWRITE_OPEN_FACET_SQL.get(layout).to_owned(),
        ),
        (
            "vector::VECTOR_OPEN_AT_SQL",
            crate::vector::VECTOR_OPEN_AT_SQL.get(layout).to_owned(),
        ),
        (
            "vector::OPEN_EMBEDDING_WINDOWS_SQL",
            crate::vector::OPEN_EMBEDDING_WINDOWS_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "vector::OPEN_EMBEDDING_WINDOWS_OF_NODE_SQL",
            crate::vector::OPEN_EMBEDDING_WINDOWS_OF_NODE_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "vector::OPEN_EMBEDDINGS_WITHOUT_LIVE_NODE_SQL",
            crate::vector::OPEN_EMBEDDINGS_WITHOUT_LIVE_NODE_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "vector::OPEN_EMBEDDINGS_WITHOUT_LIVE_NODE_OF_NODE_SQL",
            crate::vector::OPEN_EMBEDDINGS_WITHOUT_LIVE_NODE_OF_NODE_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "vector::OPEN_FACETS_OF_NODE_SQL",
            crate::vector::OPEN_FACETS_OF_NODE_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "vector::OPEN_EMBEDDING_SCOPES_SQL",
            crate::vector::OPEN_EMBEDDING_SCOPES_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "vector::EMBEDDING_TARGET_ROW_SQL",
            crate::vector::EMBEDDING_TARGET_ROW_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "vector::OPEN_VECTOR_START_SQL",
            crate::vector::OPEN_VECTOR_START_SQL.get(layout).to_owned(),
        ),
        (
            "vector::REWRITE_OPEN_VECTOR_SQL",
            crate::vector::REWRITE_OPEN_VECTOR_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "vector::CLEAR_EMBEDDING_REJECT_SQL",
            crate::vector::CLEAR_EMBEDDING_REJECT_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "vector::SET_EMBEDDING_REJECT_SQL",
            crate::vector::SET_EMBEDDING_REJECT_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "schema::SCHEMA_SQL",
            crate::schema::SCHEMA_SQL.get(layout).to_owned(),
        ),
        (
            "schema::HIGH_WATER_INDEX_SQL",
            crate::schema::HIGH_WATER_INDEX_SQL.get(layout).to_owned(),
        ),
        (
            "schema::OPEN_EDGE_INTO_INDEX_SQL",
            crate::schema::OPEN_EDGE_INTO_INDEX_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "schema::OPEN_NODE_INDEX_SQL",
            crate::schema::OPEN_NODE_INDEX_SQL.get(layout).to_owned(),
        ),
        (
            "advance::HEAD_COMMITTED_BAND_SQL",
            crate::advance::HEAD_COMMITTED_BAND_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "advance::PLAN_OPEN_ROW_SQL",
            crate::advance::PLAN_OPEN_ROW_SQL.get(layout).to_owned(),
        ),
        (
            "advance::NODE_OPEN_GATE_SQL",
            crate::advance::NODE_OPEN_GATE_SQL.get(layout).to_owned(),
        ),
        (
            "advance::EDGE_OPEN_GATE_SQL",
            crate::advance::EDGE_OPEN_GATE_SQL.get(layout).to_owned(),
        ),
        (
            "advance::EDGE_CLOSE_OPEN_ROW_SQL",
            crate::advance::EDGE_CLOSE_OPEN_ROW_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "reconcile::REOPEN_ANOMALY_SQL",
            crate::reconcile::REOPEN_ANOMALY_SQL.get(layout).to_owned(),
        ),
        (
            "reconcile::REOPEN_EDGE_ANOMALY_SQL",
            crate::reconcile::REOPEN_EDGE_ANOMALY_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "reconcile::WORKING_BANDS_SQL",
            crate::reconcile::WORKING_BANDS_SQL.get(layout).to_owned(),
        ),
        (
            "promote::PROMOTE_BANDS_SQL",
            crate::promote::PROMOTE_BANDS_SQL.get(layout).to_owned(),
        ),
        (
            "artifact_mutation::UNPUBLISHED_HEAD_SQL",
            crate::artifact_mutation::UNPUBLISHED_HEAD_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "artifact_mutation::UNPUBLISHED_VECTOR_HEAD_SQL",
            crate::artifact_mutation::UNPUBLISHED_VECTOR_HEAD_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "ingest_checkpoint::RETAINED_SUMMARY_ROW_SQL",
            crate::ingest_checkpoint::RETAINED_SUMMARY_ROW_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "ingest_checkpoint::CLOSED_EDGE_OPEN_AT_BASE_SQL",
            crate::ingest_checkpoint::CLOSED_EDGE_OPEN_AT_BASE_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "board_embed_publish::OPEN_NODE_SQL",
            crate::board_embed_publish::OPEN_NODE_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "work_changes::NODES_CLOSED_SQL",
            crate::work_changes::NODES_CLOSED_SQL.get(layout).to_owned(),
        ),
        (
            "work_embedding_jobs::JOB_OPEN_NODE_SQL",
            crate::work_embedding_jobs::JOB_OPEN_NODE_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "work_receipts::REMOVE_ROWS_OF_CLOSED_ITEMS_SQL",
            crate::work_receipts::REMOVE_ROWS_OF_CLOSED_ITEMS_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "apply::evict_drain_sql().0",
            crate::apply::evict_drain_sql(layout).0,
        ),
        (
            "apply::evict_drain_sql().1",
            crate::apply::evict_drain_sql(layout).1,
        ),
        (
            "apply::open_node_windows_sql(2)",
            crate::apply::open_node_windows_sql(layout, 2),
        ),
        (
            "apply::closed_node_overlaps_sql(2)",
            crate::apply::closed_node_overlaps_sql(layout, 2),
        ),
        (
            "apply::open_edge_windows_sql(2)",
            crate::apply::open_edge_windows_sql(layout, 2),
        ),
        (
            "apply::closed_edge_overlaps_sql(2)",
            crate::apply::closed_edge_overlaps_sql(layout, 2),
        ),
        (
            "schema::snapshot_trigger_sql(\"nodes\")",
            crate::schema::snapshot_trigger_sql(layout, "nodes"),
        ),
        (
            "schema::snapshot_trigger_sql(\"edges\")",
            crate::schema::snapshot_trigger_sql(layout, "edges"),
        ),
        (
            "schema::snapshot_trigger_sql(\"node_embeddings\")",
            crate::schema::snapshot_trigger_sql(layout, "node_embeddings"),
        ),
        (
            "schema::backfill_snapshot_times_sql(\"nodes\")",
            crate::schema::backfill_snapshot_times_sql(layout, "nodes"),
        ),
        (
            "schema::backfill_snapshot_times_sql(\"edges\")",
            crate::schema::backfill_snapshot_times_sql(layout, "edges"),
        ),
        (
            "work_changes::edges_sql(closed)",
            crate::work_changes::edges_sql(layout, "idx_edges_closed", "snapshot_end"),
        ),
        (
            "work_changes::edges_sql(opened)",
            crate::work_changes::edges_sql(layout, "idx_edges_opened", "snapshot_start"),
        ),
        (
            "board_embed_generation::delete_vectors_sql()",
            crate::board_embed_generation::delete_vectors_sql(layout),
        ),
        (
            "board_embed_generation::clear_rejects_sql()",
            crate::board_embed_generation::clear_rejects_sql(layout),
        ),
        (
            "board_embed_generation::fill_sql(false, false)",
            crate::board_embed_generation::fill_sql(layout, false, false),
        ),
        (
            "board_embed_generation::fill_sql(true, false)",
            crate::board_embed_generation::fill_sql(layout, true, false),
        ),
        (
            "board_embed_generation::fill_sql(false, true)",
            crate::board_embed_generation::fill_sql(layout, false, true),
        ),
        (
            "board_embed_generation::fill_sql(true, true)",
            crate::board_embed_generation::fill_sql(layout, true, true),
        ),
        (
            "board_embed_guard::open_content()",
            crate::board_embed_guard::open_content(layout),
        ),
        (
            "board_embed_guard::triggers()[0]",
            crate::board_embed_guard::triggers(layout)[0].1.clone(),
        ),
        (
            "board_embed_guard::triggers()[1]",
            crate::board_embed_guard::triggers(layout)[1].1.clone(),
        ),
        (
            "snapshot_time::window_ends_sql(\"nodes\")",
            crate::snapshot_time::window_ends_sql(layout, "nodes"),
        ),
        (
            "apply::incident_edges_sql(\"from_id\")",
            crate::apply::incident_edges_sql(layout, "from_id"),
        ),
        (
            "apply::incident_edges_sql(\"to_id\")",
            crate::apply::incident_edges_sql(layout, "to_id"),
        ),
        (
            "vector::EXACT_TOP_K_M_OPEN",
            crate::vector::EXACT_TOP_K_M_OPEN.get(layout).to_owned(),
        ),
        (
            "vector::VECTOR_HEAD_SQL",
            crate::vector::VECTOR_HEAD_SQL.get(layout).to_owned(),
        ),
        (
            "node_rows::CLOSE_AT_EVICT_SQL",
            crate::node_rows::CLOSE_AT_EVICT_SQL.get(layout).to_owned(),
        ),
        (
            "node_rows::CLOSE_AT_APPLY_SQL",
            crate::node_rows::CLOSE_AT_APPLY_SQL.get(layout).to_owned(),
        ),
        (
            "node_rows::CLOSE_AT_ADVANCE_SQL",
            crate::node_rows::CLOSE_AT_ADVANCE_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "node_rows::ADVANCE_IN_PLACE_SQL",
            crate::node_rows::ADVANCE_IN_PLACE_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "node_rows::PROMOTE_OPEN_SQL",
            crate::node_rows::PROMOTE_OPEN_SQL.get(layout).to_owned(),
        ),
        (
            "node_rows::PROMOTE_PRE_SESSION_CLOSE_SQL",
            crate::node_rows::PROMOTE_PRE_SESSION_CLOSE_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "node_rows::DELETE_WORKING_RESIDUE_SQL",
            crate::node_rows::DELETE_WORKING_RESIDUE_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "node_rows::REOPEN_GUARDED_SQL",
            crate::node_rows::REOPEN_GUARDED_SQL.get(layout).to_owned(),
        ),
        (
            "edge_rows::CLOSE_AT_EVICT_SQL",
            crate::edge_rows::CLOSE_AT_EVICT_SQL.get(layout).to_owned(),
        ),
        (
            "edge_rows::CLOSE_AT_APPLY_SQL",
            crate::edge_rows::CLOSE_AT_APPLY_SQL.get(layout).to_owned(),
        ),
        (
            "edge_rows::CLOSE_AT_ADVANCE_SQL",
            crate::edge_rows::CLOSE_AT_ADVANCE_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "edge_rows::PROMOTE_OPEN_SQL",
            crate::edge_rows::PROMOTE_OPEN_SQL.get(layout).to_owned(),
        ),
        (
            "edge_rows::PROMOTE_PRE_SESSION_CLOSE_SQL",
            crate::edge_rows::PROMOTE_PRE_SESSION_CLOSE_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "edge_rows::DELETE_WORKING_RESIDUE_SQL",
            crate::edge_rows::DELETE_WORKING_RESIDUE_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "edge_rows::REOPEN_EDGE_GUARDED_SQL",
            crate::edge_rows::REOPEN_EDGE_GUARDED_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "embedding_rows::CLOSE_RETIRED_SQL",
            crate::embedding_rows::CLOSE_RETIRED_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "embedding_rows::CLOSE_SWEPT_SQL",
            crate::embedding_rows::CLOSE_SWEPT_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "embedding_rows::CLOSE_OPEN_FACET_SQL",
            crate::embedding_rows::CLOSE_OPEN_FACET_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "embedding_rows::DELETE_RETIRED_AT_START_SQL",
            crate::embedding_rows::DELETE_RETIRED_AT_START_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "embedding_rows::DELETE_OPEN_AT_START_SQL",
            crate::embedding_rows::DELETE_OPEN_AT_START_SQL
                .get(layout)
                .to_owned(),
        ),
        (
            "board_text::OUTRUN_SQL",
            crate::board_text::OUTRUN_SQL.get(layout).to_owned(),
        ),
        (
            "reads::WORKING_BAND_STATE_SQL",
            crate::reads::WORKING_BAND_STATE_SQL.get(layout).to_owned(),
        ),
        (
            "reads::node_pairs_sql()",
            crate::reads::node_pairs_sql(layout),
        ),
        ("reads::get_node_sql()", crate::reads::get_node_sql(layout)),
        (
            "board_text::qualifies(\"NEW\")",
            crate::board_text::qualifies(layout, "NEW"),
        ),
    ]
}

/// Each statement's pinned text, in the order of [`statements`].
const TODAY: &[(&str, &str)] = &[
    (
        "apply::GRAFT_CARRYFORWARD_SQL",
        r#"SELECT enrichment_json, veracity, embedding_rejected, structural_only FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                   AND snapshot_end IS NULL"#,
    ),
    (
        "apply::OPEN_CAS_ROW_SQL",
        r#"SELECT snapshot_start, locator_json,
                    CAST(kind AS BLOB) AS kind,
                    CAST(name AS BLOB) AS name,
                    CAST(content AS BLOB) AS content, enrichment_json
             FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
               AND snapshot_end IS NULL"#,
    ),
    (
        "apply::CLOSED_WINDOW_OVERLAP_SQL",
        r#"SELECT snapshot_start, snapshot_end FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
               AND snapshot_end IS NOT NULL AND snapshot_end < 9223372036854775807
               AND snapshot_start <> ?5
               AND ?5 < snapshot_end
               AND (?6 IS NULL OR snapshot_start < ?6)
             ORDER BY snapshot_start
             LIMIT 1"#,
    ),
    (
        "apply::OPEN_NODE_WINDOW_SQL",
        r#"SELECT snapshot_start FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
               AND snapshot_end IS NULL"#,
    ),
    (
        "apply::CLOSED_EDGE_WINDOW_OVERLAP_SQL",
        r#"SELECT snapshot_start, snapshot_end FROM edges
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
               AND from_id = ?4 AND to_id = ?5 AND edge_family = ?6 AND relation_kind = ?7
               AND snapshot_end IS NOT NULL AND snapshot_end < 9223372036854775807
               AND snapshot_start <> ?8
               AND ?8 < snapshot_end
               AND (?9 IS NULL OR snapshot_start < ?9)
             ORDER BY snapshot_start
             LIMIT 1"#,
    ),
    (
        "apply::GRAFT_OPEN_ROW_SQL",
        r#"SELECT CAST(kind AS BLOB) AS kind,
                            CAST(name AS BLOB) AS name,
                            locator_json,
                            CAST(content AS BLOB) AS content,
                            veracity, embedding_rejected, external_calls_json,
                            split_label_json, structural_only
                     FROM nodes
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                       AND snapshot_end IS NULL"#,
    ),
    (
        "apply::OPEN_EDGE_START_SQL",
        r#"SELECT snapshot_start FROM edges
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
               AND from_id = ?4 AND to_id = ?5 AND edge_family = ?6 AND relation_kind = ?7
               AND snapshot_end IS NULL"#,
    ),
    (
        "apply::LIVE_CONTAINMENT_CHILDREN_SQL",
        r#"SELECT to_id, snapshot_start FROM edges
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                       AND from_id = ?4 AND edge_family = 'contains'
                       AND snapshot_end IS NULL"#,
    ),
    (
        "apply::DANGLING_EDGE_SQL",
        r#"SELECT from_id, to_id, relation_kind FROM edges
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND snapshot_end IS NULL AND (from_id = ?4 OR to_id = ?4)
                 LIMIT 1"#,
    ),
    (
        "apply::LIVE_ALIAS_INVENTORY_SQL",
        r#"SELECT from_id FROM edges
             WHERE scope_kind = 'corpus' AND artifact_id = '' AND branch = ''
               AND to_id = ?1 AND edge_family = 'depends_on'
               AND relation_kind = 'alias-of' AND snapshot_end IS NULL
             ORDER BY from_id"#,
    ),
    (
        "apply::LIVE_ALIAS_PROJECTIONS_SQL",
        r#"SELECT to_id, snapshot_start FROM edges
             WHERE scope_kind = 'corpus' AND artifact_id = '' AND branch = ''
               AND from_id = ?1 AND edge_family = 'depends_on'
               AND relation_kind = 'alias-of' AND snapshot_end IS NULL
             ORDER BY to_id, snapshot_start"#,
    ),
    (
        "apply::FIRST_LIVE_EXPRESSES_MEMBER_SQL",
        r#"SELECT from_id FROM edges
             WHERE to_id = ?1 AND edge_family = 'depends_on'
               AND relation_kind = 'expresses' AND snapshot_end IS NULL
             ORDER BY scope_kind, artifact_id, branch, from_id
             LIMIT 1"#,
    ),
    (
        "apply::OPEN_ROW_VERSION_START_SQL",
        r#"SELECT snapshot_start FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
               AND snapshot_end IS NULL"#,
    ),
    (
        "apply::OPEN_EDGE_WINDOW_SQL",
        r#"SELECT snapshot_start FROM edges
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
               AND from_id = ?4 AND to_id = ?5 AND edge_family = ?6 AND relation_kind = ?7
               AND snapshot_end IS NULL"#,
    ),
    (
        "vector::OPEN_FACET_START_SQL",
        r#"SELECT snapshot_start FROM node_embeddings
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                       AND facet = ?5 AND snapshot_end IS NULL"#,
    ),
    (
        "vector::CLOSE_OPEN_FACET_SQL",
        r#"UPDATE node_embeddings SET snapshot_end = ?6
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                       AND facet = ?5 AND snapshot_end IS NULL"#,
    ),
    (
        "vector::REWRITE_OPEN_FACET_SQL",
        r#"UPDATE node_embeddings SET embedding = ?6
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                       AND facet = ?5 AND snapshot_end IS NULL"#,
    ),
    (
        "vector::VECTOR_OPEN_AT_SQL",
        r#"SELECT 1 FROM node_embeddings
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
       AND snapshot_start <= ?5 AND (snapshot_end IS NULL OR snapshot_end > ?5)
     LIMIT 1"#,
    ),
    (
        "vector::OPEN_EMBEDDING_WINDOWS_SQL",
        r#"SELECT e.node_id, e.snapshot_start, n.node_id IS NOT NULL,
                    n.snapshot_start, n.snapshot_end, e.facet
             FROM node_embeddings AS e
             LEFT JOIN nodes AS n
               ON n.scope_kind = e.scope_kind
              AND n.artifact_id = e.artifact_id
              AND n.branch = e.branch
              AND n.node_id = e.node_id
              AND n.snapshot_start <= e.snapshot_start
              AND (n.snapshot_end IS NULL
                   OR n.snapshot_end < 0
                   OR e.snapshot_start < n.snapshot_end)
             WHERE e.scope_kind = ?1 AND e.artifact_id = ?2 AND e.branch = ?3
               AND e.snapshot_end IS NULL
             ORDER BY e.node_id, e.facet, e.snapshot_start, n.snapshot_start"#,
    ),
    (
        "vector::OPEN_EMBEDDING_WINDOWS_OF_NODE_SQL",
        r#"SELECT e.node_id, e.snapshot_start, n.node_id IS NOT NULL,
                    n.snapshot_start, n.snapshot_end, e.facet
             FROM node_embeddings AS e
             LEFT JOIN nodes AS n
               ON n.scope_kind = e.scope_kind
              AND n.artifact_id = e.artifact_id
              AND n.branch = e.branch
              AND n.node_id = e.node_id
              AND n.snapshot_start <= e.snapshot_start
              AND (n.snapshot_end IS NULL
                   OR n.snapshot_end < 0
                   OR e.snapshot_start < n.snapshot_end)
             WHERE e.scope_kind = ?1 AND e.artifact_id = ?2 AND e.branch = ?3
               AND e.node_id = ?4
               AND e.snapshot_end IS NULL
             ORDER BY e.node_id, e.facet, e.snapshot_start, n.snapshot_start"#,
    ),
    (
        "vector::OPEN_EMBEDDINGS_WITHOUT_LIVE_NODE_SQL",
        r#"SELECT e.node_id, e.snapshot_start, e.facet
             FROM node_embeddings AS e
             WHERE e.scope_kind = ?1 AND e.artifact_id = ?2 AND e.branch = ?3
               AND e.snapshot_end IS NULL
               AND NOT EXISTS (
                 SELECT 1 FROM nodes AS n
                 WHERE n.scope_kind = e.scope_kind
                   AND n.artifact_id = e.artifact_id
                   AND n.branch = e.branch
                   AND n.node_id = e.node_id
                   AND n.snapshot_end IS NULL
                   AND n.snapshot_start <= e.snapshot_start
               )"#,
    ),
    (
        "vector::OPEN_EMBEDDINGS_WITHOUT_LIVE_NODE_OF_NODE_SQL",
        r#"SELECT e.node_id, e.snapshot_start, e.facet
             FROM node_embeddings AS e
             WHERE e.scope_kind = ?1 AND e.artifact_id = ?2 AND e.branch = ?3
               AND e.node_id = ?4
               AND e.snapshot_end IS NULL
               AND NOT EXISTS (
                 SELECT 1 FROM nodes AS n
                 WHERE n.scope_kind = e.scope_kind
                   AND n.artifact_id = e.artifact_id
                   AND n.branch = e.branch
                   AND n.node_id = e.node_id
                   AND n.snapshot_end IS NULL
                   AND n.snapshot_start <= e.snapshot_start
               )"#,
    ),
    (
        "vector::OPEN_FACETS_OF_NODE_SQL",
        r#"SELECT facet, snapshot_start FROM node_embeddings
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                       AND node_id = ?4 AND snapshot_end IS NULL"#,
    ),
    (
        "vector::OPEN_EMBEDDING_SCOPES_SQL",
        r#"SELECT DISTINCT scope_kind, artifact_id, branch FROM node_embeddings
                 WHERE snapshot_end IS NULL
                 ORDER BY scope_kind, artifact_id, branch"#,
    ),
    (
        "vector::EMBEDDING_TARGET_ROW_SQL",
        r#"SELECT snapshot_start, locator_json,
                            CAST(kind AS BLOB) AS kind,
                            CAST(name AS BLOB) AS name,
                            CAST(content AS BLOB) AS content,
                            enrichment_status,
                            length(trim(json_extract(enrichment_json, '$.summary')))
                     FROM nodes
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                       AND snapshot_end IS NULL"#,
    ),
    (
        "vector::OPEN_VECTOR_START_SQL",
        r#"SELECT snapshot_start FROM node_embeddings
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                       AND facet = ?5 AND snapshot_end IS NULL"#,
    ),
    (
        "vector::REWRITE_OPEN_VECTOR_SQL",
        r#"UPDATE node_embeddings SET embedding = ?6
                                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                                   AND node_id = ?4 AND facet = ?5 AND snapshot_end IS NULL"#,
    ),
    (
        "vector::CLEAR_EMBEDDING_REJECT_SQL",
        r#"UPDATE nodes SET embedding_rejected = 0
                                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                                   AND node_id = ?4 AND snapshot_start = ?5
                                   AND snapshot_end IS NULL
                                 RETURNING 1"#,
    ),
    (
        "vector::SET_EMBEDDING_REJECT_SQL",
        r#"UPDATE nodes SET embedding_rejected = 1
                             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                               AND node_id = ?4 AND snapshot_start = ?5 AND snapshot_end IS NULL
                             RETURNING 1"#,
    ),
    (
        "schema::SCHEMA_SQL",
        r#"
CREATE TABLE IF NOT EXISTS artifacts (
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    display_name TEXT NOT NULL,
    latest_version INTEGER NOT NULL,
    split_label_json TEXT,
    structural_only INTEGER NOT NULL DEFAULT 0 CHECK (structural_only IN (0, 1)),
    uuid TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6)))),
    PRIMARY KEY (artifact_id, branch)
);

-- Monotonic durable ABA token for every artifact-scoped mutation. Absence is
-- epoch zero; rows are created only by the first successful mutation.
CREATE TABLE IF NOT EXISTS artifact_mutation_epochs (
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    epoch INTEGER NOT NULL CHECK (epoch >= 0),
    uuid TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6)))),
    PRIMARY KEY (artifact_id, branch)
);

CREATE TABLE IF NOT EXISTS nodes (
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    node_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    file_path TEXT,
    locator_json TEXT,
    snapshot_start INTEGER NOT NULL,
    snapshot_end INTEGER,
    enrichment_json TEXT,
    enrichment_status TEXT,
    review_due INTEGER,
    review_pass INTEGER,
    content TEXT,
    veracity REAL,
    embedding_rejected INTEGER NOT NULL DEFAULT 0,
    external_calls_json TEXT,
    split_label_json TEXT,
    structural_only INTEGER NOT NULL DEFAULT 0 CHECK (structural_only IN (0, 1)),
    uuid TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6)))),
    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, snapshot_start)
);

-- Identity lookups ride the primary key's own index, whose leading columns
-- are the identity. A second index over those columns alone answered nothing
-- the key's index cannot, and every write paid for it, so a database that
-- still holds one sheds it here.
DROP INDEX IF EXISTS idx_nodes_identity;

CREATE INDEX IF NOT EXISTS idx_nodes_open_by_file
    ON nodes (scope_kind, artifact_id, branch, file_path)
    WHERE snapshot_end IS NULL;

CREATE TABLE IF NOT EXISTS edges (
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    from_id TEXT NOT NULL,
    to_id TEXT NOT NULL,
    edge_family TEXT NOT NULL,
    relation_kind TEXT NOT NULL DEFAULT '',
    algo_provenance TEXT NOT NULL,
    confidence REAL NOT NULL,
    confidence_tier TEXT NOT NULL,
    veracity REAL,
    snapshot_start INTEGER NOT NULL,
    snapshot_end INTEGER,
    span_ordinal INTEGER,
    span_start INTEGER,
    span_end INTEGER,
    uuid TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6)))),
    CHECK ((span_ordinal IS NULL) = (span_start IS NULL) AND (span_start IS NULL) = (span_end IS NULL)),
    PRIMARY KEY (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind, snapshot_start)
);

-- As for nodes: the primary key's index leads with the edge identity.
DROP INDEX IF EXISTS idx_edges_identity;

CREATE TABLE IF NOT EXISTS snapshot_versions (
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    snapshot INTEGER NOT NULL,
    version INTEGER,
    scheme TEXT,
    label TEXT,
    git_hash TEXT,
    uuid TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6)))),
    PRIMARY KEY (artifact_id, branch, snapshot)
);

-- INJECTIVE hash->ordinal INVARIANT (structural backstop): a git commit hash maps to AT MOST ONE committed snapshot per
-- (artifact, branch). The `record_snapshot_version` + `promote_working` doors
-- each pre-read for a duplicate hash and return a typed `DuplicateGitHash`, but
-- a partial UNIQUE INDEX makes the invariant hold BY CONSTRUCTION — closing the
-- pre-read->insert race and any FUTURE write door that forgets the pre-read.
-- Partial (`WHERE git_hash IS NOT NULL`) so the many hashless mode-2 / no-release
-- mapping rows are unconstrained (multiple NULLs are always distinct here). On a
-- pre-existing db already carrying duplicate hashes (from before the doors were
-- guarded), CREATE UNIQUE INDEX fails LOUD in `ensure_schema` — the intended
-- fail-loud-over-existing-dups migration signal, never a silent accept.
CREATE UNIQUE INDEX IF NOT EXISTS idx_snapshot_versions_git_hash
    ON snapshot_versions (artifact_id, branch, git_hash)
    WHERE git_hash IS NOT NULL;

-- One row per snapshot any window names: when it was made, in the one stored
-- time form. Node, edge and embedding rows carry no time of their own; each
-- dates itself through the snapshot at either end of its window.
-- `backfilled` marks a snapshot older than this table, whose time is only
-- when it was first seen here, an upper bound on when it was made.
CREATE TABLE IF NOT EXISTS snapshots (
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    snapshot INTEGER NOT NULL,
    created_at TEXT NOT NULL CHECK (length(created_at) = 24),
    backfilled INTEGER NOT NULL DEFAULT 0 CHECK (backfilled IN (0, 1)),
    uuid TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6)))),
    PRIMARY KEY (scope_kind, artifact_id, branch, snapshot)
);

CREATE TABLE IF NOT EXISTS external_facts (
    rowid INTEGER PRIMARY KEY,
    doi TEXT NOT NULL,
    fact_kind TEXT NOT NULL,
    source TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    retrieved_at TEXT NOT NULL CHECK (length(retrieved_at) = 24),
    uuid TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6))))
);

CREATE INDEX IF NOT EXISTS idx_external_facts_doi
    ON external_facts (doi, retrieved_at, rowid);

CREATE TABLE IF NOT EXISTS doi_nodes (
    doi TEXT NOT NULL,
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    node_id TEXT NOT NULL,
    uuid TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6)))),
    PRIMARY KEY (doi, scope_kind, artifact_id, branch, node_id)
);

CREATE INDEX IF NOT EXISTS idx_doi_nodes_doi ON doi_nodes (doi);

CREATE TABLE IF NOT EXISTS activation (
    node_id TEXT PRIMARY KEY,
    usage_count INTEGER NOT NULL,
    last_used_snapshot INTEGER NOT NULL,
    uuid TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6))))
);

-- One retained durable ingest checkpoint per artifact/branch. Absence is the
-- implicit pre-apply state: candidate structure, embeddings, reports, and the
-- `applied` row commit in one transaction; head + final receipt commit in the
-- second. There is deliberately no durable reservation/lease state.
CREATE TABLE IF NOT EXISTS ingest_checkpoints (
    artifact_id TEXT NOT NULL CHECK (length(artifact_id) > 0),
    branch TEXT NOT NULL CHECK (length(branch) > 0),

    candidate_snapshot INTEGER NOT NULL CHECK (
        candidate_snapshot >= 0
        AND candidate_snapshot % 1000000 = 0
    ),
    base_snapshot INTEGER CHECK (
        base_snapshot IS NULL
        OR (
            base_snapshot >= 0
            AND base_snapshot % 1000000 = 0
        )
    ),

    publication_mapping_present INTEGER NOT NULL DEFAULT 0 CHECK (
        publication_mapping_present IN (0, 1)
    ),
    publication_mapping_snapshot INTEGER,
    publication_mapping_version INTEGER,
    publication_mapping_scheme TEXT,
    publication_mapping_label TEXT,
    publication_mapping_git_hash TEXT,

    request_digest TEXT NOT NULL CHECK (
        length(request_digest) = 64
        AND request_digest NOT GLOB '*[^0-9a-f]*'
    ),
    write_digest TEXT NOT NULL CHECK (
        length(write_digest) = 64
        AND write_digest NOT GLOB '*[^0-9a-f]*'
    ),

    state TEXT NOT NULL CHECK (state IN ('applied', 'finalized')),
    payload_version INTEGER NOT NULL CHECK (payload_version >= 1),
    receipt_seed BLOB NOT NULL CHECK (length(receipt_seed) > 0),

    nodes_written INTEGER NOT NULL CHECK (nodes_written >= 0),
    edges_written INTEGER NOT NULL CHECK (edges_written >= 0),
    windows_closed INTEGER NOT NULL CHECK (windows_closed >= 0),
    files_evicted INTEGER NOT NULL CHECK (files_evicted >= 0),
    embeddings_written INTEGER NOT NULL CHECK (embeddings_written >= 0),
    embeddings_rejected_over_cap INTEGER NOT NULL CHECK (
        embeddings_rejected_over_cap >= 0
    ),

    result_receipt BLOB,

    uuid TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6)))),

    PRIMARY KEY (artifact_id, branch),

    CHECK (
        base_snapshot IS NULL
        OR candidate_snapshot > base_snapshot
    ),
    -- NULL-SAFE BY CONSTRUCTION. SQLite accepts a CHECK that evaluates to NULL
    -- (only an explicit FALSE rejects), so every arm must resolve to TRUE/FALSE
    -- and never NULL. `=` / `>=` / `IN` against a NULL payload column yield
    -- NULL, which would make a violating row's OR-chain NULL and silently
    -- ACCEPTED. Each nullable comparand therefore carries an explicit
    -- `IS NOT NULL` guard FIRST: a NULL comparand makes that conjunct FALSE,
    -- and `FALSE AND NULL = FALSE`, so the arm collapses to FALSE instead of
    -- NULL. Do not "simplify" the guards away — they are the enforcement.
    CHECK (
        (
            publication_mapping_present = 0
            AND publication_mapping_snapshot IS NULL
            AND publication_mapping_version IS NULL
            AND publication_mapping_scheme IS NULL
            AND publication_mapping_label IS NULL
            AND publication_mapping_git_hash IS NULL
        )
        OR
        (
            publication_mapping_present = 1
            AND publication_mapping_snapshot IS NOT NULL
            AND publication_mapping_snapshot = candidate_snapshot
            AND publication_mapping_version IS NOT NULL
            AND publication_mapping_version >= 0
            AND publication_mapping_scheme IS NOT NULL
            AND publication_mapping_scheme IN ('semver_decimal', 'git_ordinal')
        )
        OR
        (
            publication_mapping_present = 1
            AND publication_mapping_snapshot IS NOT NULL
            AND publication_mapping_snapshot = candidate_snapshot
            AND publication_mapping_version IS NULL
            AND publication_mapping_scheme IS NULL
        )
    ),
    CHECK (
        (state = 'applied' AND result_receipt IS NULL)
        OR
        (
            state = 'finalized'
            AND result_receipt IS NOT NULL
            AND length(result_receipt) > 0
        )
    )
);

CREATE TABLE IF NOT EXISTS summary_replacements_due (
    scope_kind TEXT NOT NULL CHECK (scope_kind = 'artifact'),
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    node_id TEXT NOT NULL,
    snapshot_start INTEGER NOT NULL,
    generation_uuid TEXT NOT NULL,
    invalidated_at INTEGER NOT NULL CHECK (invalidated_at > snapshot_start),
    uuid TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6)))),
    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, snapshot_start, invalidated_at)
);
"#,
    ),
    (
        "schema::HIGH_WATER_INDEX_SQL",
        r#"
CREATE INDEX IF NOT EXISTS idx_nodes_high_water
    ON nodes (scope_kind, artifact_id, branch, COALESCE(snapshot_end, snapshot_start));
CREATE INDEX IF NOT EXISTS idx_edges_high_water
    ON edges (scope_kind, artifact_id, branch, COALESCE(snapshot_end, snapshot_start));
CREATE INDEX IF NOT EXISTS idx_nodes_opened
    ON nodes (scope_kind, artifact_id, branch, snapshot_start);
CREATE INDEX IF NOT EXISTS idx_edges_opened
    ON edges (scope_kind, artifact_id, branch, snapshot_start);
CREATE INDEX IF NOT EXISTS idx_edges_into
    ON edges (scope_kind, artifact_id, branch, to_id, snapshot_start);
CREATE INDEX IF NOT EXISTS idx_nodes_closed
    ON nodes (scope_kind, artifact_id, branch, snapshot_end) WHERE snapshot_end IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_edges_closed
    ON edges (scope_kind, artifact_id, branch, snapshot_end) WHERE snapshot_end IS NOT NULL;
"#,
    ),
    (
        "schema::OPEN_EDGE_INTO_INDEX_SQL",
        r#"CREATE INDEX idx_edges_open_by_to
    ON edges (scope_kind, artifact_id, branch, to_id)
    WHERE snapshot_end IS NULL"#,
    ),
    (
        "schema::OPEN_NODE_INDEX_SQL",
        r#"
CREATE INDEX IF NOT EXISTS idx_nodes_open
    ON nodes (scope_kind, artifact_id, branch, node_id) WHERE snapshot_end IS NULL;
"#,
    ),
    (
        "advance::HEAD_COMMITTED_BAND_SQL",
        r#"SELECT MAX(band) FROM (
                 SELECT MAX(snapshot_start / ?1) AS band FROM nodes
                  WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                    AND snapshot_start % ?1 = 0
                 UNION ALL
                 SELECT MAX(snapshot_start / ?1) FROM edges
                  WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                    AND snapshot_start % ?1 = 0
                 UNION ALL
                 SELECT MAX(snapshot_end / ?1) FROM nodes
                  WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                    AND snapshot_end IS NOT NULL AND snapshot_end < 9223372036854775807 AND snapshot_end % ?1 = 0
                 UNION ALL
                 SELECT MAX(snapshot_end / ?1) FROM edges
                  WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                    AND snapshot_end IS NOT NULL AND snapshot_end < 9223372036854775807 AND snapshot_end % ?1 = 0
                 UNION ALL
                 SELECT MAX(snapshot / ?1) FROM snapshot_versions
                  WHERE artifact_id = ?3 AND branch = ?4 AND snapshot % ?1 = 0
             )"#,
    ),
    (
        "advance::PLAN_OPEN_ROW_SQL",
        r#"SELECT snapshot_start, locator_json, enrichment_json, veracity,
                    CAST(kind AS BLOB) AS kind,
                    CAST(name AS BLOB) AS name,
                    CAST(content AS BLOB) AS content,
                    structural_only
             FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
               AND snapshot_end IS NULL"#,
    ),
    (
        "advance::NODE_OPEN_GATE_SQL",
        r#"SELECT
                 COUNT(*) FILTER (WHERE snapshot_end IS NULL),
                 MAX(snapshot_start),
                 MAX(snapshot_end)
             FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4"#,
    ),
    (
        "advance::EDGE_OPEN_GATE_SQL",
        r#"SELECT
                 COUNT(*) FILTER (WHERE snapshot_end IS NULL),
                 MAX(snapshot_start),
                 MAX(snapshot_end)
             FROM edges
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
               AND from_id = ?4 AND to_id = ?5 AND edge_family = ?6 AND relation_kind = ?7"#,
    ),
    (
        "advance::EDGE_CLOSE_OPEN_ROW_SQL",
        r#"SELECT snapshot_start, algo_provenance, confidence, confidence_tier FROM edges
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
               AND from_id = ?4 AND to_id = ?5 AND edge_family = ?6 AND relation_kind = ?7
               AND snapshot_end IS NULL"#,
    ),
    (
        "reconcile::REOPEN_ANOMALY_SQL",
        r#"SELECT DISTINCT c.node_id FROM nodes AS c
     WHERE c.scope_kind = ?1 AND c.artifact_id = ?2 AND c.branch = ?3
       AND (c.snapshot_start % ?4 = 0 OR c.snapshot_start < ?4)
       AND c.snapshot_end IS NOT NULL AND c.snapshot_end < 9223372036854775807 AND c.snapshot_end >= ?4 AND c.snapshot_end % ?4 != 0
       AND EXISTS (
           SELECT 1 FROM nodes AS later
            WHERE later.scope_kind = ?1 AND later.artifact_id = ?2 AND later.branch = ?3
              AND later.node_id = c.node_id
              AND (
                  (later.snapshot_end IS NULL AND (later.snapshot_start % ?4 = 0 OR later.snapshot_start < ?4))
                  OR ((later.snapshot_start % ?4 = 0 OR later.snapshot_start < ?4) AND later.snapshot_start > c.snapshot_start)
                  OR (later.snapshot_end IS NOT NULL AND (later.snapshot_end % ?4 = 0 OR later.snapshot_end < ?4) AND later.snapshot_end > c.snapshot_start)
              )
       )
     ORDER BY c.node_id"#,
    ),
    (
        "reconcile::REOPEN_EDGE_ANOMALY_SQL",
        r#"SELECT DISTINCT c.from_id FROM edges AS c
     WHERE c.scope_kind = ?1 AND c.artifact_id = ?2 AND c.branch = ?3
       AND (c.snapshot_start % ?4 = 0 OR c.snapshot_start < ?4)
       AND c.snapshot_end IS NOT NULL AND c.snapshot_end < 9223372036854775807 AND c.snapshot_end >= ?4 AND c.snapshot_end % ?4 != 0
       AND EXISTS (
           SELECT 1 FROM edges AS later
            WHERE later.scope_kind = ?1 AND later.artifact_id = ?2 AND later.branch = ?3
              AND later.from_id = c.from_id AND later.to_id = c.to_id
              AND later.edge_family = c.edge_family AND later.relation_kind = c.relation_kind
              AND (
                  (later.snapshot_end IS NULL AND (later.snapshot_start % ?4 = 0 OR later.snapshot_start < ?4))
                  OR ((later.snapshot_start % ?4 = 0 OR later.snapshot_start < ?4) AND later.snapshot_start > c.snapshot_start)
                  OR (later.snapshot_end IS NOT NULL AND (later.snapshot_end % ?4 = 0 OR later.snapshot_end < ?4) AND later.snapshot_end > c.snapshot_start)
              )
       )
     ORDER BY c.from_id"#,
    ),
    (
        "reconcile::WORKING_BANDS_SQL",
        r#"SELECT DISTINCT band FROM (
                         SELECT snapshot_start / ?1 AS band FROM nodes
                          WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                            AND snapshot_start >= ?1 AND snapshot_start % ?1 != 0
                            AND snapshot_start / ?1 > ?5
                         UNION
                         SELECT snapshot_start / ?1 AS band FROM edges
                          WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                            AND snapshot_start >= ?1 AND snapshot_start % ?1 != 0
                            AND snapshot_start / ?1 > ?5
                         UNION
                         SELECT snapshot_end / ?1 AS band FROM nodes
                          WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                            AND snapshot_end IS NOT NULL AND snapshot_end < 9223372036854775807
                            AND snapshot_end >= ?1 AND snapshot_end % ?1 != 0
                            AND snapshot_end / ?1 > ?5
                         UNION
                         SELECT snapshot_end / ?1 AS band FROM edges
                          WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                            AND snapshot_end IS NOT NULL AND snapshot_end < 9223372036854775807
                            AND snapshot_end >= ?1 AND snapshot_end % ?1 != 0
                            AND snapshot_end / ?1 > ?5
                     )
                     ORDER BY band"#,
    ),
    (
        "promote::PROMOTE_BANDS_SQL",
        r#"SELECT DISTINCT band FROM (
                         SELECT snapshot_start / ?1 AS band FROM nodes
                          WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                            AND snapshot_start >= ?1 AND snapshot_start % ?1 != 0
                         UNION
                         SELECT snapshot_start / ?1 AS band FROM edges
                          WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                            AND snapshot_start >= ?1 AND snapshot_start % ?1 != 0
                         UNION
                         SELECT snapshot_end / ?1 AS band FROM nodes
                          WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                            AND snapshot_end IS NOT NULL AND snapshot_end < 9223372036854775807
                            AND snapshot_end >= ?1 AND snapshot_end % ?1 != 0
                         UNION
                         SELECT snapshot_end / ?1 AS band FROM edges
                          WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                            AND snapshot_end IS NOT NULL AND snapshot_end < 9223372036854775807
                            AND snapshot_end >= ?1 AND snapshot_end % ?1 != 0
                     )
                     WHERE band != ?5
                     ORDER BY band"#,
    ),
    (
        "artifact_mutation::UNPUBLISHED_HEAD_SQL",
        r#"SELECT MAX(snapshot) FROM (
                 SELECT MAX(snapshot_start) AS snapshot FROM nodes
                  WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                    AND (snapshot_start < ?3 OR snapshot_start % ?3 = 0)
                 UNION ALL
                 SELECT MAX(snapshot_end) FROM nodes
                  WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                    AND snapshot_end IS NOT NULL AND snapshot_end < 9223372036854775807
                    AND (snapshot_end < ?3 OR snapshot_end % ?3 = 0)
                 UNION ALL
                 SELECT MAX(snapshot_start) FROM edges
                  WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                    AND (snapshot_start < ?3 OR snapshot_start % ?3 = 0)
                 UNION ALL
                 SELECT MAX(snapshot_end) FROM edges
                  WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                    AND snapshot_end IS NOT NULL AND snapshot_end < 9223372036854775807
                    AND (snapshot_end < ?3 OR snapshot_end % ?3 = 0)
                 UNION ALL
                 SELECT MAX(snapshot) FROM snapshot_versions
                  WHERE artifact_id = ?1 AND branch = ?2
                    AND (snapshot < ?3 OR snapshot % ?3 = 0)
             )"#,
    ),
    (
        "artifact_mutation::UNPUBLISHED_VECTOR_HEAD_SQL",
        r#"SELECT MAX(snapshot) FROM (
                     SELECT MAX(snapshot_start) AS snapshot FROM node_embeddings
                      WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                        AND (snapshot_start < ?3 OR snapshot_start % ?3 = 0)
                     UNION ALL
                     SELECT MAX(snapshot_end) FROM node_embeddings
                      WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                        AND snapshot_end IS NOT NULL AND snapshot_end < 9223372036854775807
                        AND (snapshot_end < ?3 OR snapshot_end % ?3 = 0)
                 )"#,
    ),
    (
        "ingest_checkpoint::RETAINED_SUMMARY_ROW_SQL",
        r#"SELECT kind, name, content, locator_json, uuid, enrichment_json FROM nodes WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2 AND node_id=?3 AND snapshot_start=?4 AND snapshot_end IS NULL"#,
    ),
    (
        "ingest_checkpoint::CLOSED_EDGE_OPEN_AT_BASE_SQL",
        r#"SELECT 1 FROM edges
         WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
           AND from_id = ?3 AND to_id = ?4 AND edge_family = ?5 AND relation_kind = ?6
           AND snapshot_start = ?7 AND snapshot_start <= ?8 AND snapshot_end IS NULL"#,
    ),
    (
        "board_embed_publish::OPEN_NODE_SQL",
        r#"SELECT snapshot_start, locator_json, CAST(kind AS BLOB), CAST(name AS BLOB), CAST(content AS BLOB)
         FROM nodes
         WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
           AND snapshot_end IS NULL"#,
    ),
    (
        "work_changes::NODES_CLOSED_SQL",
        r#"SELECT node_id, CAST(kind AS BLOB), snapshot_end, 0 FROM nodes INDEXED BY idx_nodes_closed WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND snapshot_end IS NOT NULL AND snapshot_end < 9223372036854775807 AND snapshot_end > ?4 AND kind != 'work.receipt' ORDER BY snapshot_end, node_id LIMIT ?6"#,
    ),
    (
        "work_embedding_jobs::JOB_OPEN_NODE_SQL",
        r#"SELECT n.snapshot_start, n.locator_json, CAST(n.kind AS BLOB),
                        CAST(n.name AS BLOB), CAST(n.content AS BLOB)
                     FROM nodes n JOIN work_embedding_jobs j
                        ON n.artifact_id=j.artifact_id AND n.branch=j.branch
                     WHERE j.uuid=?1 AND n.scope_kind='artifact' AND n.node_id=?2
                        AND n.snapshot_end IS NULL"#,
    ),
    (
        "work_receipts::REMOVE_ROWS_OF_CLOSED_ITEMS_SQL",
        r#"DELETE FROM work_receipts
     WHERE item IN (SELECT value FROM json_each(?1))
       AND NOT EXISTS (SELECT 1 FROM nodes
            WHERE nodes.scope_kind = ?2 AND nodes.artifact_id = ?3 AND nodes.branch = ?4
              AND nodes.node_id = work_receipts.item AND nodes.snapshot_end IS NULL)"#,
    ),
    (
        "apply::evict_drain_sql().0",
        r#"SELECT node_id, snapshot_start FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND snapshot_end IS NULL AND file_path = ?4"#,
    ),
    (
        "apply::evict_drain_sql().1",
        r#"SELECT node_id, snapshot_start FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND snapshot_end IS NULL AND file_path = ?4
         UNION ALL SELECT node_id, snapshot_start FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND snapshot_end IS NULL AND node_id = ?5
         UNION ALL SELECT node_id, snapshot_start FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND snapshot_end IS NULL AND node_id >= ?6 AND node_id < ?7
         UNION ALL SELECT node_id, snapshot_start FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND snapshot_end IS NULL AND node_id = ?8
         UNION ALL SELECT node_id, snapshot_start FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND snapshot_end IS NULL AND node_id >= ?9 AND node_id < ?10"#,
    ),
    (
        "apply::open_node_windows_sql(2)",
        r#"WITH b(b_i, b_id) AS (VALUES (0, ?4), (1, ?5)) SELECT b.b_i, n.snapshot_start FROM b CROSS JOIN nodes AS n WHERE n.scope_kind = ?1 AND n.artifact_id = ?2 AND n.branch = ?3 AND n.node_id = b.b_id AND n.snapshot_end IS NULL"#,
    ),
    (
        "apply::closed_node_overlaps_sql(2)",
        r#"WITH b(b_i, b_id, b_s, b_e) AS (VALUES (0, ?4, ?5, ?6), (1, ?7, ?8, ?9)) SELECT b.b_i, n.snapshot_start, n.snapshot_end FROM b CROSS JOIN nodes AS n WHERE n.scope_kind = ?1 AND n.artifact_id = ?2 AND n.branch = ?3 AND n.node_id = b.b_id AND +n.snapshot_end IS NOT NULL AND +n.snapshot_end < 9223372036854775807 AND n.snapshot_start <> b.b_s AND b.b_s < +n.snapshot_end AND (b.b_e IS NULL OR n.snapshot_start < b.b_e) ORDER BY b.b_i, n.snapshot_start"#,
    ),
    (
        "apply::open_edge_windows_sql(2)",
        r#"WITH b(b_i, b_from, b_to, b_family, b_relation) AS (VALUES (0, ?4, ?5, ?6, ?7), (1, ?8, ?9, ?10, ?11)) SELECT b.b_i, e.snapshot_start FROM b CROSS JOIN edges AS e WHERE e.scope_kind = ?1 AND e.artifact_id = ?2 AND e.branch = ?3 AND e.from_id = b.b_from AND e.to_id = b.b_to AND e.edge_family = b.b_family AND e.relation_kind = b.b_relation AND e.snapshot_end IS NULL"#,
    ),
    (
        "apply::closed_edge_overlaps_sql(2)",
        r#"WITH b(b_i, b_from, b_to, b_family, b_relation, b_s, b_e) AS (VALUES (0, ?4, ?5, ?6, ?7, ?8, ?9), (1, ?10, ?11, ?12, ?13, ?14, ?15)) SELECT b.b_i, e.snapshot_start, e.snapshot_end FROM b CROSS JOIN edges AS e WHERE e.scope_kind = ?1 AND e.artifact_id = ?2 AND e.branch = ?3 AND e.from_id = b.b_from AND e.to_id = b.b_to AND e.edge_family = b.b_family AND e.relation_kind = b.b_relation AND +e.snapshot_end IS NOT NULL AND +e.snapshot_end < 9223372036854775807 AND e.snapshot_start <> b.b_s AND b.b_s < +e.snapshot_end AND (b.b_e IS NULL OR e.snapshot_start < b.b_e) ORDER BY b.b_i, e.snapshot_start"#,
    ),
    (
        "schema::snapshot_trigger_sql(\"nodes\")",
        r#"CREATE TRIGGER IF NOT EXISTS nodes_snapshot_ai AFTER INSERT ON nodes
    WHEN (NEW.snapshot_start IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_start)) OR (NEW.snapshot_end IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_end)) BEGIN
INSERT INTO snapshots (scope_kind, artifact_id, branch, snapshot, created_at)
                 SELECT NEW.scope_kind, NEW.artifact_id, NEW.branch, NEW.snapshot_start, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                 WHERE (NEW.snapshot_start IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_start));
INSERT INTO snapshots (scope_kind, artifact_id, branch, snapshot, created_at)
                 SELECT NEW.scope_kind, NEW.artifact_id, NEW.branch, NEW.snapshot_end, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                 WHERE (NEW.snapshot_end IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_end));
END;
CREATE TRIGGER IF NOT EXISTS nodes_snapshot_au
    AFTER UPDATE OF snapshot_start, snapshot_end ON nodes
    WHEN (NEW.snapshot_start IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_start)) OR (NEW.snapshot_end IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_end)) BEGIN
INSERT INTO snapshots (scope_kind, artifact_id, branch, snapshot, created_at)
                 SELECT NEW.scope_kind, NEW.artifact_id, NEW.branch, NEW.snapshot_start, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                 WHERE (NEW.snapshot_start IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_start));
INSERT INTO snapshots (scope_kind, artifact_id, branch, snapshot, created_at)
                 SELECT NEW.scope_kind, NEW.artifact_id, NEW.branch, NEW.snapshot_end, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                 WHERE (NEW.snapshot_end IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_end));
END;"#,
    ),
    (
        "schema::snapshot_trigger_sql(\"edges\")",
        r#"CREATE TRIGGER IF NOT EXISTS edges_snapshot_ai AFTER INSERT ON edges
    WHEN (NEW.snapshot_start IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_start)) OR (NEW.snapshot_end IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_end)) BEGIN
INSERT INTO snapshots (scope_kind, artifact_id, branch, snapshot, created_at)
                 SELECT NEW.scope_kind, NEW.artifact_id, NEW.branch, NEW.snapshot_start, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                 WHERE (NEW.snapshot_start IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_start));
INSERT INTO snapshots (scope_kind, artifact_id, branch, snapshot, created_at)
                 SELECT NEW.scope_kind, NEW.artifact_id, NEW.branch, NEW.snapshot_end, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                 WHERE (NEW.snapshot_end IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_end));
END;
CREATE TRIGGER IF NOT EXISTS edges_snapshot_au
    AFTER UPDATE OF snapshot_start, snapshot_end ON edges
    WHEN (NEW.snapshot_start IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_start)) OR (NEW.snapshot_end IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_end)) BEGIN
INSERT INTO snapshots (scope_kind, artifact_id, branch, snapshot, created_at)
                 SELECT NEW.scope_kind, NEW.artifact_id, NEW.branch, NEW.snapshot_start, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                 WHERE (NEW.snapshot_start IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_start));
INSERT INTO snapshots (scope_kind, artifact_id, branch, snapshot, created_at)
                 SELECT NEW.scope_kind, NEW.artifact_id, NEW.branch, NEW.snapshot_end, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                 WHERE (NEW.snapshot_end IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_end));
END;"#,
    ),
    (
        "schema::snapshot_trigger_sql(\"node_embeddings\")",
        r#"CREATE TRIGGER IF NOT EXISTS node_embeddings_snapshot_ai AFTER INSERT ON node_embeddings
    WHEN (NEW.snapshot_start IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_start)) OR (NEW.snapshot_end IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_end)) BEGIN
INSERT INTO snapshots (scope_kind, artifact_id, branch, snapshot, created_at)
                 SELECT NEW.scope_kind, NEW.artifact_id, NEW.branch, NEW.snapshot_start, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                 WHERE (NEW.snapshot_start IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_start));
INSERT INTO snapshots (scope_kind, artifact_id, branch, snapshot, created_at)
                 SELECT NEW.scope_kind, NEW.artifact_id, NEW.branch, NEW.snapshot_end, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                 WHERE (NEW.snapshot_end IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_end));
END;
CREATE TRIGGER IF NOT EXISTS node_embeddings_snapshot_au
    AFTER UPDATE OF snapshot_start, snapshot_end ON node_embeddings
    WHEN (NEW.snapshot_start IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_start)) OR (NEW.snapshot_end IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_end)) BEGIN
INSERT INTO snapshots (scope_kind, artifact_id, branch, snapshot, created_at)
                 SELECT NEW.scope_kind, NEW.artifact_id, NEW.branch, NEW.snapshot_start, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                 WHERE (NEW.snapshot_start IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_start));
INSERT INTO snapshots (scope_kind, artifact_id, branch, snapshot, created_at)
                 SELECT NEW.scope_kind, NEW.artifact_id, NEW.branch, NEW.snapshot_end, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                 WHERE (NEW.snapshot_end IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.snapshot_end));
END;"#,
    ),
    (
        "schema::backfill_snapshot_times_sql(\"nodes\")",
        r#"INSERT INTO snapshots
                     (scope_kind, artifact_id, branch, snapshot, created_at, backfilled)
                 SELECT scope_kind, artifact_id, branch, snapshot, ?1, 1 FROM (
                     SELECT scope_kind, artifact_id, branch, snapshot_start AS snapshot
                         FROM nodes
                     UNION
                     SELECT scope_kind, artifact_id, branch, snapshot_end
                         FROM nodes WHERE snapshot_end IS NOT NULL
                 ) AS named
                 WHERE NOT EXISTS (
                     SELECT 1 FROM snapshots AS s
                     WHERE s.scope_kind = named.scope_kind AND s.artifact_id = named.artifact_id
                       AND s.branch = named.branch AND s.snapshot = named.snapshot)"#,
    ),
    (
        "schema::backfill_snapshot_times_sql(\"edges\")",
        r#"INSERT INTO snapshots
                     (scope_kind, artifact_id, branch, snapshot, created_at, backfilled)
                 SELECT scope_kind, artifact_id, branch, snapshot, ?1, 1 FROM (
                     SELECT scope_kind, artifact_id, branch, snapshot_start AS snapshot
                         FROM edges
                     UNION
                     SELECT scope_kind, artifact_id, branch, snapshot_end
                         FROM edges WHERE snapshot_end IS NOT NULL
                 ) AS named
                 WHERE NOT EXISTS (
                     SELECT 1 FROM snapshots AS s
                     WHERE s.scope_kind = named.scope_kind AND s.artifact_id = named.artifact_id
                       AND s.branch = named.branch AND s.snapshot = named.snapshot)"#,
    ),
    (
        "work_changes::edges_sql(closed)",
        r#"SELECT from_id, to_id, relation_kind, snapshot_end FROM edges INDEXED BY idx_edges_closed WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND snapshot_end IS NOT NULL AND snapshot_end < 9223372036854775807 AND snapshot_end > ?4 AND relation_kind != 'receipt_of' ORDER BY snapshot_end, from_id, to_id, relation_kind LIMIT ?6"#,
    ),
    (
        "work_changes::edges_sql(opened)",
        r#"SELECT from_id, to_id, relation_kind, snapshot_start FROM edges INDEXED BY idx_edges_opened WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND snapshot_start > ?4 AND relation_kind != 'receipt_of' ORDER BY snapshot_start, from_id, to_id, relation_kind LIMIT ?6"#,
    ),
    (
        "board_embed_generation::delete_vectors_sql()",
        r#"DELETE FROM node_embeddings WHERE rowid IN (
            SELECT e.rowid FROM node_embeddings e
            WHERE e.scope_kind = ?1 AND e.artifact_id = ?2 AND e.branch = ?3
              AND e.facet = 'content' AND e.snapshot_end IS NULL
              AND (EXISTS (SELECT 1 FROM nodes n
                  WHERE n.scope_kind = e.scope_kind AND n.artifact_id = e.artifact_id
                    AND n.branch = e.branch AND n.node_id = e.node_id AND n.kind IN ('work.card','work.comment','work.question','work.answer','work.outcome','work.attachment'))
                OR NOT EXISTS (SELECT 1 FROM nodes n
                  WHERE n.scope_kind = e.scope_kind AND n.artifact_id = e.artifact_id
                    AND n.branch = e.branch AND n.node_id = e.node_id))
            LIMIT ?4)"#,
    ),
    (
        "board_embed_generation::clear_rejects_sql()",
        r#"UPDATE nodes SET embedding_rejected = 0 WHERE rowid IN (
            SELECT rowid FROM nodes
            WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
              AND snapshot_end IS NULL AND embedding_rejected <> 0 AND kind IN ('work.card','work.comment','work.question','work.answer','work.outcome','work.attachment')
            LIMIT ?4)"#,
    ),
    (
        "board_embed_generation::fill_sql(false, false)",
        r#"INSERT INTO board_embed_queue (scope_kind, artifact_id, branch, node_id, snapshot_start)
         SELECT n.scope_kind, n.artifact_id, n.branch, n.node_id, n.snapshot_start FROM nodes n
         WHERE n.scope_kind = ?1 AND n.artifact_id = ?2 AND n.branch = ?3
           AND (n.node_id, n.snapshot_start) > (?4, ?5)
           AND (n.snapshot_end IS NULL AND n.kind IN ('work.card','work.comment','work.question','work.answer','work.outcome','work.attachment') AND CASE WHEN json_valid(n.content) THEN json_type(n.content, '$.change') IS NULL ELSE 0 END AND n.kind <> 'work.attachment' AND CASE WHEN json_valid(n.content) THEN n.kind <> 'work.card' OR json_extract(n.content, '$.column') IS NOT NULL ELSE 0 END)
         ON CONFLICT DO NOTHING"#,
    ),
    (
        "board_embed_generation::fill_sql(true, false)",
        r#"INSERT INTO board_embed_queue (scope_kind, artifact_id, branch, node_id, snapshot_start)
         SELECT n.scope_kind, n.artifact_id, n.branch, n.node_id, n.snapshot_start FROM nodes n
         WHERE n.scope_kind = ?1 AND n.artifact_id = ?2 AND n.branch = ?3
           AND (n.node_id, n.snapshot_start) > (?4, ?5)
           AND (n.snapshot_end IS NULL AND n.kind IN ('work.card','work.comment','work.question','work.answer','work.outcome','work.attachment') AND CASE WHEN json_valid(n.content) THEN json_type(n.content, '$.change') IS NULL ELSE 0 END AND n.kind <> 'work.attachment' AND CASE WHEN json_valid(n.content) THEN n.kind <> 'work.card' OR json_extract(n.content, '$.column') IS NOT NULL ELSE 0 END) AND NOT EXISTS (SELECT 1 FROM node_embeddings e
                WHERE e.scope_kind = n.scope_kind AND e.artifact_id = n.artifact_id
                  AND e.branch = n.branch AND e.node_id = n.node_id
                  AND e.facet = 'content' AND e.snapshot_start = n.snapshot_start
                  AND e.snapshot_end IS NULL)
         ON CONFLICT DO NOTHING"#,
    ),
    (
        "board_embed_generation::fill_sql(false, true)",
        r#"INSERT INTO board_embed_queue (scope_kind, artifact_id, branch, node_id, snapshot_start)
         SELECT n.scope_kind, n.artifact_id, n.branch, n.node_id, n.snapshot_start FROM nodes n
         WHERE n.scope_kind = ?1 AND n.artifact_id = ?2 AND n.branch = ?3
           AND (n.node_id, n.snapshot_start) > (?4, ?5) AND (n.node_id, n.snapshot_start) <= (?6, ?7)
           AND (n.snapshot_end IS NULL AND n.kind IN ('work.card','work.comment','work.question','work.answer','work.outcome','work.attachment') AND CASE WHEN json_valid(n.content) THEN json_type(n.content, '$.change') IS NULL ELSE 0 END AND n.kind <> 'work.attachment' AND CASE WHEN json_valid(n.content) THEN n.kind <> 'work.card' OR json_extract(n.content, '$.column') IS NOT NULL ELSE 0 END)
         ON CONFLICT DO NOTHING"#,
    ),
    (
        "board_embed_generation::fill_sql(true, true)",
        r#"INSERT INTO board_embed_queue (scope_kind, artifact_id, branch, node_id, snapshot_start)
         SELECT n.scope_kind, n.artifact_id, n.branch, n.node_id, n.snapshot_start FROM nodes n
         WHERE n.scope_kind = ?1 AND n.artifact_id = ?2 AND n.branch = ?3
           AND (n.node_id, n.snapshot_start) > (?4, ?5) AND (n.node_id, n.snapshot_start) <= (?6, ?7)
           AND (n.snapshot_end IS NULL AND n.kind IN ('work.card','work.comment','work.question','work.answer','work.outcome','work.attachment') AND CASE WHEN json_valid(n.content) THEN json_type(n.content, '$.change') IS NULL ELSE 0 END AND n.kind <> 'work.attachment' AND CASE WHEN json_valid(n.content) THEN n.kind <> 'work.card' OR json_extract(n.content, '$.column') IS NOT NULL ELSE 0 END) AND NOT EXISTS (SELECT 1 FROM node_embeddings e
                WHERE e.scope_kind = n.scope_kind AND e.artifact_id = n.artifact_id
                  AND e.branch = n.branch AND e.node_id = n.node_id
                  AND e.facet = 'content' AND e.snapshot_start = n.snapshot_start
                  AND e.snapshot_end IS NULL)
         ON CONFLICT DO NOTHING"#,
    ),
    (
        "board_embed_guard::open_content()",
        r#"NEW.facet = 'content' AND NEW.snapshot_end IS NULL"#,
    ),
    (
        "board_embed_guard::triggers()[0]",
        r#"CREATE TRIGGER board_embed_guard_ai BEFORE INSERT ON node_embeddings WHEN NEW.facet = 'content' AND NEW.snapshot_end IS NULL
    AND NOT EXISTS (SELECT 1 FROM board_embed_pass p WHERE p.scope_kind = NEW.scope_kind AND p.artifact_id = NEW.artifact_id AND p.branch = NEW.branch)
    AND EXISTS (SELECT 1 FROM board_embed_state s WHERE s.scope_kind = NEW.scope_kind AND s.artifact_id = NEW.artifact_id AND s.branch = NEW.branch)
    AND EXISTS (SELECT 1 FROM nodes n WHERE n.scope_kind = NEW.scope_kind AND n.artifact_id = NEW.artifact_id AND n.branch = NEW.branch AND n.node_id = NEW.node_id AND n.kind IN ('work.card','work.comment','work.question','work.answer','work.outcome','work.attachment')) BEGIN
    SELECT RAISE(ABORT, 'board vectors are written only by the embedding worker; restart this program');
END"#,
    ),
    (
        "board_embed_guard::triggers()[1]",
        r#"CREATE TRIGGER board_embed_guard_au BEFORE UPDATE OF scope_kind, artifact_id, branch, node_id, facet, embedding, snapshot_start, snapshot_end ON node_embeddings WHEN NEW.facet = 'content' AND NEW.snapshot_end IS NULL
    AND (OLD.snapshot_end IS NOT NULL OR NEW.scope_kind IS NOT OLD.scope_kind OR NEW.artifact_id IS NOT OLD.artifact_id OR NEW.branch IS NOT OLD.branch OR NEW.node_id IS NOT OLD.node_id OR NEW.facet IS NOT OLD.facet OR NEW.embedding IS NOT OLD.embedding OR NEW.snapshot_start IS NOT OLD.snapshot_start)
    AND NOT EXISTS (SELECT 1 FROM board_embed_pass p WHERE p.scope_kind = NEW.scope_kind AND p.artifact_id = NEW.artifact_id AND p.branch = NEW.branch)
    AND EXISTS (SELECT 1 FROM board_embed_state s WHERE s.scope_kind = NEW.scope_kind AND s.artifact_id = NEW.artifact_id AND s.branch = NEW.branch)
    AND EXISTS (SELECT 1 FROM nodes n WHERE n.scope_kind = NEW.scope_kind AND n.artifact_id = NEW.artifact_id AND n.branch = NEW.branch AND n.node_id = NEW.node_id AND n.kind IN ('work.card','work.comment','work.question','work.answer','work.outcome','work.attachment')) BEGIN
    SELECT RAISE(ABORT, 'board vectors are written only by the embedding worker; restart this program');
END"#,
    ),
    (
        "snapshot_time::window_ends_sql(\"nodes\")",
        r#"SELECT scope_kind, artifact_id, branch, snapshot_start AS s FROM nodes
                     UNION ALL
                     SELECT scope_kind, artifact_id, branch, snapshot_end FROM nodes
                     WHERE snapshot_end IS NOT NULL"#,
    ),
    (
        "apply::incident_edges_sql(\"from_id\")",
        r#"SELECT from_id, to_id, edge_family, relation_kind, snapshot_start FROM edges
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND from_id = ?4 AND snapshot_end IS NULL"#,
    ),
    (
        "apply::incident_edges_sql(\"to_id\")",
        r#"SELECT from_id, to_id, edge_family, relation_kind, snapshot_start FROM edges
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND to_id = ?4 AND snapshot_end IS NULL"#,
    ),
    ("vector::EXACT_TOP_K_M_OPEN", r#"m.snapshot_end IS NULL"#),
    ("vector::VECTOR_HEAD_SQL", r#"n.snapshot_end IS NULL"#),
    (
        "node_rows::CLOSE_AT_EVICT_SQL",
        r#"UPDATE nodes SET snapshot_end = ?1
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                   AND node_id = ?5 AND snapshot_start = ?6 AND snapshot_end IS NULL"#,
    ),
    (
        "node_rows::CLOSE_AT_APPLY_SQL",
        r#"UPDATE nodes SET snapshot_end = ?1
         WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4 AND node_id = ?5
           AND snapshot_start = ?6 AND snapshot_end IS NULL"#,
    ),
    (
        "node_rows::CLOSE_AT_ADVANCE_SQL",
        r#"UPDATE nodes SET snapshot_end = ?1
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4 AND node_id = ?5
                   AND snapshot_start = ?6 AND snapshot_end IS NULL"#,
    ),
    (
        "node_rows::ADVANCE_IN_PLACE_SQL",
        r#"UPDATE nodes
                    SET snapshot_start = ?1, kind = ?2, name = ?3, file_path = ?4,
                        locator_json = ?5, content = ?6,
                        enrichment_json = COALESCE(?12, enrichment_json),
                        review_due = COALESCE(json_extract(?12, '$.review_due'), review_due)
                 WHERE scope_kind = ?7 AND artifact_id = ?8 AND branch = ?9 AND node_id = ?10
                   AND snapshot_start = ?11 AND snapshot_end IS NULL"#,
    ),
    (
        "node_rows::PROMOTE_OPEN_SQL",
        r#"UPDATE nodes SET snapshot_start = ?1
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                   AND snapshot_start > ?5 AND snapshot_start < ?6
                   AND snapshot_end IS NULL
                 RETURNING node_id"#,
    ),
    (
        "node_rows::PROMOTE_PRE_SESSION_CLOSE_SQL",
        r#"UPDATE nodes SET snapshot_end = ?1
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                   AND (snapshot_start % ?6 = 0 OR snapshot_start < ?6)
                   AND snapshot_end > ?5 AND snapshot_end < ?1 AND snapshot_end < 9223372036854775807
                 RETURNING node_id"#,
    ),
    (
        "node_rows::DELETE_WORKING_RESIDUE_SQL",
        r#"DELETE FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND snapshot_start > ?4 AND snapshot_start < ?5
                   AND snapshot_end IS NOT NULL AND +snapshot_end < 9223372036854775807
                 RETURNING node_id"#,
    ),
    (
        "node_rows::REOPEN_GUARDED_SQL",
        r#"UPDATE nodes SET snapshot_end = NULL
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
       AND (snapshot_start % ?4 = 0 OR snapshot_start < ?4)
       AND snapshot_end IS NOT NULL AND snapshot_end < 9223372036854775807 AND snapshot_end >= ?4 AND snapshot_end % ?4 != 0
       AND NOT EXISTS (
           SELECT 1 FROM nodes AS later
            WHERE later.scope_kind = ?1 AND later.artifact_id = ?2 AND later.branch = ?3
              AND later.node_id = nodes.node_id
              AND (
                  (later.snapshot_end IS NULL AND (later.snapshot_start % ?4 = 0 OR later.snapshot_start < ?4))
                  OR ((later.snapshot_start % ?4 = 0 OR later.snapshot_start < ?4) AND later.snapshot_start > nodes.snapshot_start)
                  OR (later.snapshot_end IS NOT NULL AND (later.snapshot_end % ?4 = 0 OR later.snapshot_end < ?4) AND later.snapshot_end > nodes.snapshot_start)
              )
       )
     RETURNING 1"#,
    ),
    (
        "edge_rows::CLOSE_AT_EVICT_SQL",
        r#"UPDATE edges SET snapshot_end = ?1
             WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
               AND from_id = ?5 AND to_id = ?6 AND edge_family = ?7 AND relation_kind = ?8
               AND snapshot_start = ?9 AND snapshot_end IS NULL"#,
    ),
    (
        "edge_rows::CLOSE_AT_APPLY_SQL",
        r#"UPDATE edges SET snapshot_end = ?1
         WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
           AND from_id = ?5 AND to_id = ?6 AND edge_family = ?7 AND relation_kind = ?8
           AND snapshot_start = ?9 AND snapshot_end IS NULL"#,
    ),
    (
        "edge_rows::CLOSE_AT_ADVANCE_SQL",
        r#"UPDATE edges SET snapshot_end = ?1
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                   AND from_id = ?5 AND to_id = ?6 AND edge_family = ?7 AND relation_kind = ?8
                   AND snapshot_start = ?9 AND snapshot_end IS NULL"#,
    ),
    (
        "edge_rows::PROMOTE_OPEN_SQL",
        r#"UPDATE edges SET snapshot_start = ?1
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                   AND snapshot_start > ?5 AND snapshot_start < ?6
                   AND snapshot_end IS NULL
                 RETURNING 1"#,
    ),
    (
        "edge_rows::PROMOTE_PRE_SESSION_CLOSE_SQL",
        r#"UPDATE edges SET snapshot_end = ?1
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                   AND (snapshot_start % ?6 = 0 OR snapshot_start < ?6)
                   AND snapshot_end > ?5 AND snapshot_end < ?1 AND snapshot_end < 9223372036854775807
                 RETURNING 1"#,
    ),
    (
        "edge_rows::DELETE_WORKING_RESIDUE_SQL",
        r#"DELETE FROM edges
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND snapshot_start > ?4 AND snapshot_start < ?5
                   AND snapshot_end IS NOT NULL AND +snapshot_end < 9223372036854775807
                 RETURNING 1"#,
    ),
    (
        "edge_rows::REOPEN_EDGE_GUARDED_SQL",
        r#"UPDATE edges SET snapshot_end = NULL
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
       AND (snapshot_start % ?4 = 0 OR snapshot_start < ?4)
       AND snapshot_end IS NOT NULL AND snapshot_end < 9223372036854775807 AND snapshot_end >= ?4 AND snapshot_end % ?4 != 0
       AND NOT EXISTS (
           SELECT 1 FROM edges AS later
            WHERE later.scope_kind = ?1 AND later.artifact_id = ?2 AND later.branch = ?3
              AND later.from_id = edges.from_id AND later.to_id = edges.to_id
              AND later.edge_family = edges.edge_family AND later.relation_kind = edges.relation_kind
              AND (
                  (later.snapshot_end IS NULL AND (later.snapshot_start % ?4 = 0 OR later.snapshot_start < ?4))
                  OR ((later.snapshot_start % ?4 = 0 OR later.snapshot_start < ?4) AND later.snapshot_start > edges.snapshot_start)
                  OR (later.snapshot_end IS NOT NULL AND (later.snapshot_end % ?4 = 0 OR later.snapshot_end < ?4) AND later.snapshot_end > edges.snapshot_start)
              )
       )
     RETURNING 1"#,
    ),
    (
        "embedding_rows::CLOSE_RETIRED_SQL",
        r#"UPDATE node_embeddings SET snapshot_end = ?7
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                       AND node_id = ?4 AND facet = ?5 AND snapshot_start = ?6
                       AND snapshot_end IS NULL
                     RETURNING 1"#,
    ),
    (
        "embedding_rows::CLOSE_SWEPT_SQL",
        r#"UPDATE node_embeddings SET snapshot_end = ?7
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND node_id = ?4 AND facet = ?5 AND snapshot_start = ?6
                   AND snapshot_end IS NULL
                 RETURNING 1"#,
    ),
    (
        "embedding_rows::CLOSE_OPEN_FACET_SQL",
        r#"UPDATE node_embeddings SET snapshot_end = ?6
                                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                                   AND node_id = ?4 AND facet = ?5 AND snapshot_end IS NULL"#,
    ),
    (
        "embedding_rows::DELETE_RETIRED_AT_START_SQL",
        r#"DELETE FROM node_embeddings
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                       AND node_id = ?4 AND facet = ?5 AND snapshot_start = ?6
                       AND snapshot_end IS NULL
                     RETURNING 1"#,
    ),
    (
        "embedding_rows::DELETE_OPEN_AT_START_SQL",
        r#"DELETE FROM node_embeddings
                                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                                   AND node_id = ?4 AND facet = ?5 AND snapshot_start = ?6
                                   AND snapshot_end IS NULL"#,
    ),
    (
        "board_text::OUTRUN_SQL",
        r#"SELECT EXISTS(SELECT 1 FROM nodes WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND snapshot_end IS NOT NULL AND snapshot_end < 9223372036854775807 AND snapshot_end > ?4 AND kind IN ('work.card','work.comment','work.question','work.answer','work.outcome','work.attachment'))"#,
    ),
    (
        "reads::WORKING_BAND_STATE_SQL",
        r#"SELECT
                     (SELECT COUNT(*) FROM nodes
                       WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                         AND ((snapshot_start >= ?1 AND snapshot_start % ?1 != 0)
                              OR (snapshot_end IS NOT NULL AND snapshot_end < 9223372036854775807
                                   AND snapshot_end >= ?1 AND snapshot_end % ?1 != 0)))
                   + (SELECT COUNT(*) FROM edges
                       WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                         AND ((snapshot_start >= ?1 AND snapshot_start % ?1 != 0)
                              OR (snapshot_end IS NOT NULL AND snapshot_end < 9223372036854775807
                                   AND snapshot_end >= ?1 AND snapshot_end % ?1 != 0))) AS row_count,
                     (SELECT MAX(v) FROM (
                          SELECT snapshot_start AS v FROM nodes
                           WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                             AND snapshot_start >= ?1 AND snapshot_start % ?1 != 0
                          UNION ALL
                          SELECT snapshot_end AS v FROM nodes
                           WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                             AND snapshot_end IS NOT NULL AND snapshot_end < 9223372036854775807
                             AND snapshot_end >= ?1 AND snapshot_end % ?1 != 0
                          UNION ALL
                          SELECT snapshot_start AS v FROM edges
                           WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                             AND snapshot_start >= ?1 AND snapshot_start % ?1 != 0
                          UNION ALL
                          SELECT snapshot_end AS v FROM edges
                           WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                             AND snapshot_end IS NOT NULL AND snapshot_end < 9223372036854775807
                             AND snapshot_end >= ?1 AND snapshot_end % ?1 != 0
                     )) AS max_working"#,
    ),
    (
        "reads::node_pairs_sql()",
        r#"SELECT scope_kind, artifact_id, branch, node_id, CAST(kind AS BLOB) AS kind, CAST(name AS BLOB) AS name, locator_json, snapshot_start, snapshot_end, enrichment_json, CAST(content AS BLOB) AS content, veracity, embedding_rejected, external_calls_json, split_label_json, structural_only, requested.key FROM json_each(?1) AS requested CROSS JOIN nodes WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4 AND node_id = json_extract(requested.value, '$[0]') AND snapshot_start <= json_extract(requested.value, '$[1]') AND CASE WHEN json_extract(requested.value, '$[1]') % ?5 = 0 THEN (snapshot_start < ?5 OR snapshot_start % ?5 = 0) AND (snapshot_end IS NULL OR (snapshot_end > json_extract(requested.value, '$[1]') AND snapshot_end % ?5 = 0) OR (snapshot_end >= ?5 AND snapshot_end % ?5 <> 0 AND NOT EXISTS (SELECT 1 FROM nodes AS succ WHERE succ.scope_kind = nodes.scope_kind AND succ.artifact_id = nodes.artifact_id AND succ.branch = nodes.branch AND succ.node_id = nodes.node_id AND succ.snapshot_start % ?5 = 0 AND succ.snapshot_start > nodes.snapshot_start AND succ.snapshot_start <= json_extract(requested.value, '$[1]')))) ELSE snapshot_end IS NULL OR snapshot_end > json_extract(requested.value, '$[1]') END"#,
    ),
    (
        "reads::get_node_sql()",
        r#"SELECT scope_kind, artifact_id, branch, node_id, CAST(kind AS BLOB) AS kind, CAST(name AS BLOB) AS name, locator_json, snapshot_start, snapshot_end, enrichment_json, CAST(content AS BLOB) AS content, veracity, embedding_rejected, external_calls_json, split_label_json, structural_only FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
               AND node_id = ?4 AND snapshot_end IS NULL"#,
    ),
    (
        "board_text::qualifies(\"NEW\")",
        r#"NEW.snapshot_end IS NULL AND NEW.kind IN ('work.card','work.comment','work.question','work.answer','work.outcome','work.attachment') AND CASE WHEN json_valid(NEW.content) THEN json_type(NEW.content, '$.change') IS NULL ELSE 0 END"#,
    ),
];

#[test]
fn every_statement_is_byte_identical_in_both_layouts() {
    for layout in Layout::ALL {
        let rendered = statements(layout);
        assert_eq!(rendered.len(), TODAY.len(), "{layout:?}");
        for ((name, text), (today_name, today)) in rendered.iter().zip(TODAY) {
            assert_eq!(name, today_name, "{layout:?}");
            assert_eq!(text, today, "{name} in {layout:?}");
        }
    }
}

/// A full chunk's statement is its builder's text at the chunk's rows, in
/// each layout.
#[test]
fn each_full_chunk_statement_is_its_builder_at_the_chunk_size() {
    use crate::apply::{
        FRESH_EDGE_ROWS, FRESH_NODE_ROWS, FULL_CLOSED_EDGE_OVERLAPS_SQL,
        FULL_CLOSED_NODE_OVERLAPS_SQL, FULL_OPEN_EDGE_WINDOWS_SQL, FULL_OPEN_NODE_WINDOWS_SQL,
        closed_edge_overlaps_sql, closed_node_overlaps_sql, open_edge_windows_sql,
        open_node_windows_sql,
    };
    for layout in Layout::ALL {
        let i = layout.index();
        let cases = [
            (
                "open node windows",
                FULL_OPEN_NODE_WINDOWS_SQL[i].as_str(),
                open_node_windows_sql(layout, FRESH_NODE_ROWS),
            ),
            (
                "closed node overlaps",
                FULL_CLOSED_NODE_OVERLAPS_SQL[i].as_str(),
                closed_node_overlaps_sql(layout, FRESH_NODE_ROWS),
            ),
            (
                "open edge windows",
                FULL_OPEN_EDGE_WINDOWS_SQL[i].as_str(),
                open_edge_windows_sql(layout, FRESH_EDGE_ROWS),
            ),
            (
                "closed edge overlaps",
                FULL_CLOSED_EDGE_OVERLAPS_SQL[i].as_str(),
                closed_edge_overlaps_sql(layout, FRESH_EDGE_ROWS),
            ),
        ];
        for (name, full, built) in cases {
            assert_eq!(full, built, "{name} in {layout:?}");
        }
    }
}
