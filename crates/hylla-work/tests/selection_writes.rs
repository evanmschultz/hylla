//! Recipient selection is a read, so it must not write the disk. SQLite builds a
//! temporary B-tree for a bound `IN` list and spills it to a temp file once it
//! outgrows the temp cache, so a list bound whole per statement writes the file
//! again for every chunk. Real SQLite file, real selection, real process counter.
//!
//! This file holds one test on purpose: the counter covers the whole process, and
//! its own test binary keeps any other test from writing during the measurement.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, NodeId, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow,
};
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewWorkNode, ReceiptStage, WorkEdgeKind, WorkGraph,
    WorkNodeKind,
};

// The size of a real board. A statement that bound every receipt for the reader as
// one list would spill its temp B-tree to disk at this width: 15,000 ids write
// 0.6 MiB, 16,000 write 1.8 MiB, 17,000 write 3.6 MiB and 18,000 write 5.9 MiB. So
// with 15,000 such receipts or fewer, this test could not catch that regression.
const COMMENTS: usize = 26_561;
const RECEIPTS: usize = 41_711;
const ADDRESSED_TO_READER: usize = 13_708;
const RECEIPTS_FOR_READER: usize = 23_561;
const COMMENT_ID_WIDTH: usize = 60;
const RECEIPT_ID_WIDTH: usize = 107;
const IDS_SEEN_OVER_THE_LIMIT: usize = 16_000;
const _: () = assert!(RECEIPTS_FOR_READER >= IDS_SEEN_OVER_THE_LIMIT);

/// Items the reader has not yet received: one in this many addressed items, spread
/// across the whole id range so the result depends on every part of the drain.
const PENDING_EVERY: usize = 1_713;
const WRITE_LIMIT: u64 = 1024 * 1024;
const READER: &str = "orch";

#[cfg(target_os = "macos")]
fn logical_bytes_written() -> u64 {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: `info` is a live buffer of exactly the struct this flavor fills, the
    // call takes it typed as `rusage_info_t *`, and it is read only after success.
    let info = unsafe {
        let status = libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V4,
            info.as_mut_ptr().cast::<libc::rusage_info_t>(),
        );
        assert_eq!(status, 0, "proc_pid_rusage refused");
        info.assume_init()
    };
    info.ri_logical_writes
}

#[cfg(target_os = "linux")]
fn logical_bytes_written() -> u64 {
    let io = std::fs::read_to_string("/proc/self/io").expect("read /proc/self/io");
    io.lines()
        .find_map(|line| line.strip_prefix("wchar: "))
        .expect("/proc/self/io has wchar")
        .parse()
        .expect("wchar is a number")
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn logical_bytes_written() -> u64 {
    unreachable!("the test is ignored on a platform with no per-process write counter")
}

/// A counter that stands still would pass every limit below, so it must first be
/// seen moving by at least what this process really wrote.
fn assert_counter_sees_writes(dir: &tempfile::TempDir) {
    use std::io::Write;

    const CONTROL_BYTES: usize = 4 * 1024 * 1024;
    let before = logical_bytes_written();
    let mut file = std::fs::File::create(dir.path().join("control")).expect("control file");
    file.write_all(&vec![7_u8; CONTROL_BYTES])
        .expect("control write");
    file.sync_all().expect("control sync");
    let moved = logical_bytes_written() - before;
    assert!(
        moved >= CONTROL_BYTES as u64,
        "the write counter moved {moved} bytes for a {CONTROL_BYTES} byte write"
    );
}

fn padded_key(prefix: &str, id_width: usize) -> String {
    // Both kinds' ids start `hylla.work@main/<kind>/`, 24 bytes.
    let width = id_width - 24;
    format!("{prefix:-<width$}")
}

struct Seeded {
    expected: Vec<NodeId>,
    card: NodeId,
}

/// Bulk rows come through the storage adapter's real `apply`, cloned from rows a
/// real comment and real receipts wrote, because tens of thousands of single writes
/// would cost more than the suite's per-test timeout. The window and the edges match
/// what `WorkGraph` writes, so the projections validate them for real.
async fn seed(work: &WorkGraph) -> Seeded {
    let writer = Author::new("writer").expect("author");
    let reader = Author::new(READER).expect("author");
    let card = work
        .create_card(
            NewCard {
                key: "selection-card".to_owned(),
                author: writer.clone(),
                title: "selection card".to_owned(),
                column: "todo".to_owned(),
                body: "body".to_owned(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["todo"]).expect("columns"),
        )
        .await
        .expect("card");
    let template = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "selection-template".to_owned(),
                author: writer,
                body: "a comment of ordinary length".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("template comment");
    let delivered = work
        .record_receipt(&template.id, &reader, ReceiptStage::Delivered)
        .await
        .expect("delivered receipt");
    let received = work
        .record_receipt(&template.id, &reader, ReceiptStage::Received)
        .await
        .expect("received receipt");

    let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
    let scope = Scope::Artifact(artifact.clone());
    let comment_row = work
        .storage()
        .get_node(&scope, &template.id)
        .await
        .expect("comment template");
    let delivered_row = work
        .storage()
        .get_node(&scope, &delivered.node.id)
        .await
        .expect("delivered template");
    let received_row = work
        .storage()
        .get_node(&scope, &received.node.id)
        .await
        .expect("received template");
    let at =
        Snapshot::committed(work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1)
            .expect("pin");
    let edge = |from: NodeId, to: NodeId, relation: &str| Edge {
        from,
        to,
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(relation.into()),
        scope: scope.clone(),
        algo_provenance: "fixture".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        version: SnapshotWindow::open(at),
        span: None,
    };

    let mut rows = Vec::with_capacity(COMMENTS + RECEIPTS);
    let mut edges = Vec::with_capacity(COMMENTS + RECEIPTS);
    let mut serial = 0_u64;
    let mut uuid = move || {
        serial += 1;
        format!("00000000-0000-4000-8000-{serial:012x}")
    };
    let mut receipts = 0_usize;
    let mut add_receipt = |rows: &mut Vec<_>,
                           edges: &mut Vec<_>,
                           uuid: String,
                           item: &NodeId,
                           index: usize,
                           owner: &str,
                           received: bool| {
        let template = if received {
            &received_row
        } else {
            &delivered_row
        };
        let stage = if received { "received" } else { "delivered" };
        let mut row = template.clone();
        row.core.id = NodeIdBuilder::new(&artifact)
            .segment("receipt")
            .segment(padded_key(
                &format!("{index:06}-{owner}-{stage}"),
                RECEIPT_ID_WIDTH,
            ))
            .build();
        assert_eq!(row.core.id.as_str().len(), RECEIPT_ID_WIDTH);
        row.version = SnapshotWindow::open(at);
        let mut payload: serde_json::Value =
            serde_json::from_str(row.core.content.as_deref().expect("receipt")).expect("json");
        payload["uuid"] = serde_json::json!(uuid);
        payload["author"] = serde_json::json!(owner);
        payload["receipt"]["to"] = serde_json::json!(owner);
        row.core.content = Some(payload.to_string());
        edges.push(edge(row.core.id.clone(), item.clone(), "receipt_of"));
        rows.push(row);
        receipts += 1;
    };

    let mut items = Vec::with_capacity(COMMENTS);
    for index in 0..COMMENTS {
        let mut row = comment_row.clone();
        row.core.id = NodeIdBuilder::new(&artifact)
            .segment("comment")
            .segment(padded_key(&format!("{index:06}"), COMMENT_ID_WIDTH))
            .build();
        assert_eq!(row.core.id.as_str().len(), COMMENT_ID_WIDTH);
        row.version = SnapshotWindow::open(at);
        let to = if index < ADDRESSED_TO_READER {
            READER
        } else {
            "builder"
        };
        let mut payload: serde_json::Value =
            serde_json::from_str(row.core.content.as_deref().expect("comment")).expect("json");
        payload["uuid"] = serde_json::json!(uuid());
        payload["to"] = serde_json::json!([to]);
        row.core.content = Some(payload.to_string());
        edges.push(edge(row.core.id.clone(), card.id.clone(), "on"));
        items.push(row.core.id.clone());
        rows.push(row);
    }

    // Every addressed item carries a receipt, and all but the pending few are Received.
    // Extra Delivered receipts then bring the reader's count up to the real one.
    let mut expected = Vec::new();
    let mut extra = RECEIPTS_FOR_READER - ADDRESSED_TO_READER;
    for (index, item) in items.iter().enumerate().take(ADDRESSED_TO_READER) {
        let pending = index % PENDING_EVERY == 0;
        if pending {
            expected.push(item.clone());
        } else if extra > 0 {
            add_receipt(&mut rows, &mut edges, uuid(), item, index, READER, false);
            extra -= 1;
        }
        add_receipt(&mut rows, &mut edges, uuid(), item, index, READER, !pending);
    }
    assert_eq!(extra, 0, "the addressed items could not hold every receipt");

    // Everyone else's receipts, on the items not addressed to the reader, so the
    // total matches the real board and the reader's filter has something to skip.
    let mut other = RECEIPTS - RECEIPTS_FOR_READER;
    'others: for owner in ["builder", "planner"] {
        for (index, item) in items.iter().enumerate().skip(ADDRESSED_TO_READER) {
            if other == 0 {
                break 'others;
            }
            add_receipt(&mut rows, &mut edges, uuid(), item, index, owner, true);
            other -= 1;
        }
    }
    assert_eq!(other, 0, "the other items could not hold every receipt");
    assert_eq!(receipts, RECEIPTS);

    work.storage()
        .apply(ChangeSet {
            scope: scope.clone(),
            nodes: rows,
            edges,
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("owned board fixture");
    expected.sort();
    Seeded {
        expected,
        card: card.id,
    }
}

#[tokio::test]
#[cfg_attr(
    not(any(target_os = "macos", target_os = "linux")),
    ignore = "SKIP: no per-process write counter on this platform"
)]
async fn recipient_selection_after_an_unaddressed_comment_writes_under_one_mib() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    let work = WorkGraph::open_at(&path, &cascade)
        .await
        .expect("open work graph");
    let seeded = seed(&work).await;
    eprintln!(
        "selection fixture comments={COMMENTS} comment_id_width={COMMENT_ID_WIDTH} \
         receipts={RECEIPTS} receipt_id_width={RECEIPT_ID_WIDTH} \
         addressed_to_reader={ADDRESSED_TO_READER} receipts_for_reader={RECEIPTS_FOR_READER} \
         expected={}",
        seeded.expected.len()
    );
    let names = vec![READER.to_owned()];

    // The first selection backfills both projections, a real write this test does
    // not measure, and must already give the answer the measured one gives.
    let mut settled = work
        .recipient_ids_at(&names, work.high_water().await.expect("pin"))
        .await
        .expect("settling selection");
    settled.sort();
    assert_eq!(settled, seeded.expected, "settling selection");

    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: "addressed-to-no-one".to_owned(),
            author: Author::new("writer").expect("author"),
            body: "a comment for no one".to_owned(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::On, seeded.card.clone())],
    )
    .await
    .expect("comment for no one");
    let pin = work.high_water().await.expect("pin");
    // A comment addressed to no one must leave both projections ready, because that
    // is the path production takes and the path the limit below has to hold on.
    assert!(
        work.receipt_projection_status()
            .await
            .expect("projection status"),
        "both projections must be ready before the measured selection"
    );
    assert_counter_sees_writes(&dir);

    let before = logical_bytes_written();
    let result = work.recipient_ids_timed_at(&names, pin).await;
    let written = logical_bytes_written() - before;

    let (mut ids, _, _, _, _, receipt_counts) = result.expect("measured selection");
    // A fixture that stopped reaching the receipt read would pass the limit for the
    // wrong reason.
    assert_eq!(
        receipt_counts,
        [RECEIPTS_FOR_READER, RECEIPTS_FOR_READER],
        "receipt edges and rows the selection read"
    );
    ids.sort();
    assert_eq!(ids, seeded.expected, "measured selection");
    eprintln!("selection logical_bytes_written={written} limit={WRITE_LIMIT}");
    assert!(
        written < WRITE_LIMIT,
        "one recipient selection wrote {written} bytes, above the {WRITE_LIMIT} byte limit"
    );
}
