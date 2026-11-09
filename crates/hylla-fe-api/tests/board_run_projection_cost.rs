//! Run-only read cost beside the real 1,500-card settled board.
//!
//! The populations are assumptions, not counts from a live board: 100 retained
//! runs model a working set; 1,000 model accumulated workflow history. Ten
//! workflow labels represent repeated runs of several declared workflows. Full
//! UUID-shaped run ids avoid under-measuring short fixture keys.
//!
//! Only `runs_head_at` contributes to the reported payload-row count. JSON bytes
//! come from the public board's actual `Vec<KanbanRun>`, not a parallel DTO.
//! Neither metric includes the rest of the board, transport framing, settings
//! reads, all SQLite VM work, or workflow execution. There is no size/time cap.

#![cfg(feature = "work-board")]

#[path = "../../hylla-work/tests/support/big_board.rs"]
mod big_board;

use std::collections::BTreeMap;
use std::time::Instant;

use hylla_fe_api::work_board::kanban_board;
use hylla_settings::SettingsDb;
use hylla_work::{Author, NewWorkNode, WorkGraph, WorkNodeKind};

const WORKFLOWS: [&str; 10] = [
    "repository-ingest-and-enrich",
    "grounded-code-change-review",
    "release-verification-pipeline",
    "documentation-link-check",
    "cross-artifact-concept-refine",
    "dependency-security-review",
    "regression-triage-and-reproduce",
    "graph-guided-refactor",
    "summary-quality-check",
    "desktop-and-phone-acceptance",
];

fn payload_rows(work: &WorkGraph) -> u64 {
    work.reader_payload_row_count()
        .expect("real SQLite payload observer")
}

#[tokio::test]
async fn settled_board_run_projection_rows_and_serialized_bytes() {
    let fixture = big_board::settled_board().await;
    let work = &fixture.work;
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    for column in big_board::SPREAD_COLUMNS
        .into_iter()
        .chain([big_board::MOVE_COLUMN])
    {
        settings
            .vocab_column_declare(column, 1000)
            .await
            .expect("fixture column");
    }
    let author = Author::new("run-cost-writer").expect("author");
    let mut expected = BTreeMap::new();

    for population in [0_usize, 100, 1_000] {
        for index in expected.len()..population {
            let uuid = format!("00000000-0000-4000-8000-{index:012x}");
            // One namespaced id exercises the production decoder as well as UUIDs.
            let run_id = if index == 0 {
                format!("release/verification:{uuid}%replay")
            } else {
                uuid
            };
            let workflow = WORKFLOWS[index % WORKFLOWS.len()].to_owned();
            // Run nodes carry the escaped run id and first-event workflow body;
            // no step events or cards are needed to retain a run on the board.
            let key = run_id
                .replace('%', "%25")
                .replace('/', "%2F")
                .replace(':', "%3A");
            let node = work
                .create(
                    NewWorkNode {
                        kind: WorkNodeKind::Run,
                        key,
                        author: author.clone(),
                        body: workflow.clone(),
                        to: Vec::new(),
                    },
                    &[],
                )
                .await
                .expect("synthetic retained run");
            assert!(
                expected
                    .insert(run_id, (node.id.as_str().to_owned(), workflow))
                    .is_none()
            );
        }

        let at = work.high_water().await.expect("measurement pin");
        let before = payload_rows(work);
        let started = Instant::now();
        let head = work.runs_head_at(at).await.expect("run-only head");
        let elapsed = started.elapsed();
        let mapped_rows = payload_rows(work) - before;
        let ids = head.ids_of(WorkNodeKind::Run);
        assert_eq!(ids.len(), population, "all retained runs at the pin");
        assert_eq!(mapped_rows, population as u64, "only run payload rows");
        for (id, workflow) in expected.values() {
            // Membership uses ids from real writes, not another run-id decoder.
            let node_id = ids
                .iter()
                .find(|candidate| candidate.as_str() == id)
                .expect("written run is in the run-only head");
            assert_eq!(head.node(node_id).expect("run node").body, *workflow);
        }

        // The run-to-KanbanRun helper is private. This public production path
        // supplies the decoder, workflow body and DTO serialization unchanged.
        let board = kanban_board(work, &settings, None)
            .await
            .expect("public board projection");
        assert_eq!(board.runs.len(), population);
        assert_eq!(
            board.cards.len() + board.free_cards.len() + board.archived_cards.len(),
            big_board::CARDS,
            "the settled 1,500-card workload remains present"
        );
        let actual: BTreeMap<_, _> = board
            .runs
            .iter()
            .map(|run| (run.run_id.clone(), (run.id.clone(), run.workflow.clone())))
            .collect();
        assert_eq!(
            actual, expected,
            "production ids, decoded ids and workflows"
        );
        let serialized = serde_json::to_vec(&board.runs).expect("serialize actual runs DTOs");
        if population == 0 {
            assert_eq!(serialized, b"[]");
        }
        eprintln!(
            "run projection cards={} runs={} workflow_labels={} head_runs={} \
             mapped_payload_rows={} runs_json_bytes={} runs_head_elapsed={elapsed:?}",
            big_board::CARDS,
            population,
            if population == 0 { 0 } else { WORKFLOWS.len() },
            ids.len(),
            mapped_rows,
            serialized.len(),
        );
    }
}
