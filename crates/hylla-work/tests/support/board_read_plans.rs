//! Opt-in generated-only measurement, not product acceptance.
//! The integration target requires `test-observers` and is skipped without it.
//! Its ignored experiment runs only on request; nextest supplies the existing 90s bound.
//! The separate measurement connection does not inherit adapter mmap/cache settings.
//! Timings are neither adapter-equivalent nor a controlled cold-cache measurement.

#[path = "big_board.rs"]
mod big_board;

use big_board::{PreparationDeadline, PreparedBoard, Scale};
use futures::{StreamExt, TryStreamExt};
use hylla_model::{ArtifactRef, Scope};
use hylla_storage_sqlite::reads::read_plans::{delivery_plans, fixed_plans};
use rusqlite::{Connection, OpenFlags};
use serde_json::json;
use std::collections::BTreeSet;

const FAMILIES: [&str; 21] = [
    "facts.hot",
    "facts.ordinary",
    "facts.backlog",
    "facts.ready",
    "highwater.nodes",
    "highwater.edges",
    "cas.open-row",
    "nodes.first",
    "incoming.first",
    "nodes.first.resumed",
    "incoming.first.resumed",
    "delta.nodes.opened",
    "delta.edges.opened",
    "delta.nodes.closed",
    "delta.edges.closed",
    "fts.common",
    "fts.missing",
    "addressed",
    "receipts",
    "compact-validation",
    "pending",
];

fn identity(conn: &Connection) -> serde_json::Value {
    let (version, source): (String, String) = conn
        .query_row("SELECT sqlite_version(), sqlite_source_id()", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .expect("bundled SQLite runtime identity");
    let counts: Vec<(String, i64)> = conn
        .prepare("SELECT kind,count(*) FROM nodes GROUP BY kind ORDER BY kind")
        .expect("node population statement")
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("node populations")
        .collect::<rusqlite::Result<_>>()
        .expect("all populations");
    let edges: i64 = conn
        .query_row("SELECT count(*) FROM edges", [], |row| row.get(0))
        .expect("edge population");
    let schema: Vec<(String, String, Option<String>)> = conn.prepare(
        "SELECT type,name,sql FROM sqlite_schema WHERE type IN ('index','trigger') ORDER BY type,name"
    ).expect("schema statement").query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("schema rows").collect::<rusqlite::Result<_>>().expect("all schema rows");
    let compile_options: Vec<String> = conn
        .prepare("PRAGMA compile_options")
        .expect("compile options statement")
        .query_map([], |row| row.get(0))
        .expect("compile options")
        .collect::<rusqlite::Result<_>>()
        .expect("all compile options");
    let statistics_tables: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name IN ('sqlite_stat1','sqlite_stat4')",
            [],
            |row| row.get(0),
        )
        .expect("statistics presence");
    json!({"sqlite_version":version,"sqlite_source_id":source,"compile_options":compile_options,
        "node_counts":counts,"edges":edges,"indexes_and_triggers":schema,
        "statistics_tables":statistics_tables})
}

#[cfg(not(test))]
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    assert_eq!(
        args,
        ["--generated-only"],
        "usage: board-read-plans --generated-only; use the opt-in nextest integration target for the 90s process bound; no database path is accepted"
    );
    collect_generated_read_plans().await;
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "opt-in generated-only measurement experiment; not an acceptance test"]
async fn generated_board_read_plans_measurement() {
    collect_generated_read_plans().await;
}

async fn collect_generated_read_plans() {
    let deadline = PreparationDeadline::new(90);
    // Direct preparation does not consult prepared-board path/environment inputs.
    let prepared = PreparedBoard::prepare(Scale::Base, &deadline).await;
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("fixture scope"));
    let mut original_schema = None;
    for analyzed in [false, true] {
        deadline.phase("new independent writable synthetic copy");
        let board = prepared.writable_copy().await;
        let conn = Connection::open_with_flags(&board.path, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .expect("open existing run-owned copy; no create or caller path");
        let before = identity(&conn);
        if let Some(schema) = &original_schema {
            assert_eq!(
                schema, &before["indexes_and_triggers"],
                "both arms retain identical schema"
            );
        } else {
            original_schema = Some(before["indexes_and_triggers"].clone());
        }
        if analyzed {
            conn.execute_batch("ANALYZE")
                .expect("ANALYZE only the second writable synthetic copy");
        }
        println!(
            "{}",
            json!({"event":"identity","analyzed":analyzed,"before":before,
            "after":identity(&conn),"declared_families":FAMILIES,
            "fixture":"fresh generated base; not private data or product acceptance",
            "measurement_limits":["separate connection does not inherit adapter mmap/cache settings",
                "OS cache is uncontrolled; timings are not adapter-equivalent or cold-cache evidence"],
            "omissions":["vector/job queries", "other CAS guards", "retained-history selectivity",
                "projection-stale and schema-absent branches", "other scopes and temporal predicates",
                "all later chunks and FTS offsets", "trigger-time reads"]})
        );
        let store = board
            .work
            .observation_storage()
            .expect("real file adapter required");
        let mut plans = fixed_plans(&scope, board.pin, &board.seeded.card, &board.seeded.older)
            .expect("complete production statements");
        // Routing and compact validation use a finite real recipient candidate chunk.
        let candidates: Vec<_> = store
            .work_addressed_ids(scope.clone(), board.pin, board.names.clone())
            .take(256)
            .try_collect()
            .await
            .expect("generated addressed candidate chunk");
        assert_eq!(
            candidates.len(),
            256,
            "base fixture must supply a full addressed candidate chunk"
        );
        plans.extend(
            delivery_plans(store, &scope, board.pin, &candidates, &board.names)
                .expect("capture real projection-aware stream constructors"),
        );
        for family in ["nodes.first", "incoming.first"] {
            plans.push(
                plans
                    .iter()
                    .find(|plan| plan.family == family)
                    .expect("first chunk")
                    .resumed(&conn)
                    .expect("actual full first chunk and resume key"),
            );
        }
        let actual: BTreeSet<_> = plans.iter().map(|plan| plan.family.as_str()).collect();
        assert_eq!(
            actual,
            FAMILIES.into_iter().collect(),
            "only declared finite coverage asserted"
        );
        assert_eq!(plans.len(), FAMILIES.len(), "no duplicate families");
        for plan in plans {
            deadline.phase(&plan.family);
            let measured = plan.measure(&conn).unwrap_or_else(|error| {
                panic!("complete production query {} failed: {error}", plan.family)
            });
            let count = measured["returned_rows"]
                .as_u64()
                .expect("returned row count");
            if plan.family == "fts.common" {
                assert!(count > 0, "common token must match generated data");
            }
            if plan.family == "fts.missing" {
                assert_eq!(count, 0, "missing token control");
            }
            println!(
                "{}",
                json!({"event":"read-plan","analyzed":analyzed,"measurement":measured})
            );
        }
        assert_eq!(
            original_schema.as_ref().expect("original schema"),
            &identity(&conn)["indexes_and_triggers"],
            "no indexes or triggers changed"
        );
        conn.close().expect("close owned measurement connection");
        drop(board);
        println!(
            "{}",
            json!({"event":"arm-complete","analyzed":analyzed,
            "declared_family_count":FAMILIES.len(),"exhaustive_adapter_coverage":false})
        );
    }
    deadline.phase("both generated-only arms complete");
}
