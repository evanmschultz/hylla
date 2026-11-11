//! `CreateGroup`: several new nodes and their own links as ONE guarded write.
//!
//! Every check here reads the rows back from the file on a separate
//! connection, with `count(node_id)` / `count(from_id)`, never `count(*)`
//! (DL-192): a refused group must leave no row of ANY member behind.

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use hylla_model::{
    ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeId, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow, corpus_concept_namespace,
};
use hylla_storage::traits::VeracityAnchor;
use hylla_storage::{CasDriftCause, CasExpectation, CasIntent};
use hylla_storage_sqlite::{SqliteError, SqliteStorage, WriteContention};
use tokio::sync::Barrier;

fn id(segment: &str) -> NodeId {
    NodeIdBuilder::new(&corpus_concept_namespace())
        .segment(segment)
        .build()
}

fn at(band: i64) -> SnapshotWindow {
    SnapshotWindow::open(Snapshot::committed(band).expect("committed"))
}

fn node(segment: &str, content: &str, band: i64) -> Node {
    Node {
        core: NodeCore {
            id: id(segment),
            scope: Scope::Corpus,
            kind: "concept.Concept".into(),
            name: segment.into(),
            locator: None,
            content: Some(content.to_string()),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        axes: hylla_test_support::fixtures::fixture_axes(),
        version: at(band),
        enrichment: None,
    }
}

fn link(from: &str, to: &str, band: i64) -> Edge {
    Edge {
        from: id(from),
        to: id(to),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("attached_to".into()),
        scope: Scope::Corpus,
        algo_provenance: "test@1".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        axes: hylla_test_support::fixtures::fixture_axes(),
        version: at(band),
    }
}

fn group(gated: &str, band: i64) -> CasExpectation {
    anchored_group(gated, band, BTreeMap::new())
}

fn anchored_group(
    gated: &str,
    band: i64,
    anchors: BTreeMap<NodeId, VeracityAnchor>,
) -> CasExpectation {
    moving_group(gated, band, anchors, BTreeMap::new())
}

fn moving_group(
    gated: &str,
    band: i64,
    anchors: BTreeMap<NodeId, VeracityAnchor>,
    moves: BTreeMap<NodeId, String>,
) -> CasExpectation {
    CasExpectation {
        node_id: id(gated),
        expected_version_start: Snapshot::committed(band).expect("committed"),
        intent: CasIntent::CreateGroup { anchors, moves },
    }
}

/// A `refers_to` edge, the kind an edited card moves.
fn refers(from: &str, to: &str, band: i64) -> Edge {
    Edge {
        relation_kind: Some("refers_to".into()),
        ..link(from, to, band)
    }
}

/// `edge` as its open row, closed at `band`.
fn closed_at(edge: Edge, band: i64) -> Edge {
    Edge {
        axes: edge
            .axes
            .close(
                hylla_test_support::fixtures::fixture_publication_position(),
                true,
            )
            .expect("retired ingest axes"),
        version: edge
            .version
            .close(Snapshot::committed(band).expect("committed"))
            .expect("close"),
        ..edge
    }
}

/// Every `refers_to` row from `segment`, as `(to, open)`, sorted.
fn refers_rows(path: &std::path::Path, segment: &str) -> Vec<(String, bool)> {
    let conn = rusqlite::Connection::open(path).expect("verification connection");
    let mut stmt = conn
        .prepare(
            "SELECT to_id, version_end IS NULL FROM edges
             WHERE from_id = ?1 AND relation_kind = 'refers_to' ORDER BY to_id, version_start",
        )
        .expect("prepare");
    stmt.query_map([id(segment).as_str()], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

/// The anchor naming `node` as it was written.
fn anchor_of(node: &Node) -> (NodeId, VeracityAnchor) {
    (
        node.core.id.clone(),
        VeracityAnchor {
            expected_version_start: node.version.version_start,
            expected_content_hash: node.core.content_fingerprint(),
        },
    )
}

fn open_rows(path: &std::path::Path, segment: &str) -> i64 {
    count(
        path,
        "SELECT count(node_id) FROM nodes WHERE node_id = ?1 AND version_end IS NULL",
        segment,
    )
}

fn batch(nodes: Vec<Node>, edges: Vec<Edge>) -> ChangeSet {
    ChangeSet {
        position: hylla_test_support::fixtures::fixture_position(),
        scope: Scope::Corpus,
        evict_file_paths: Vec::new(),
        nodes,
        edges,
    }
}

fn count(path: &std::path::Path, sql: &str, segment: &str) -> i64 {
    let conn = rusqlite::Connection::open(path).expect("verification connection");
    conn.query_row(sql, [id(segment).as_str()], |row| row.get(0))
        .expect("count")
}

fn node_rows(path: &std::path::Path, segment: &str) -> i64 {
    count(
        path,
        "SELECT count(node_id) FROM nodes WHERE node_id = ?1",
        segment,
    )
}

fn edge_rows_from(path: &std::path::Path, segment: &str) -> i64 {
    count(
        path,
        "SELECT count(from_id) FROM edges WHERE from_id = ?1",
        segment,
    )
}

async fn opened(path: &std::path::Path) -> SqliteStorage {
    let storage = SqliteStorage::open_local(
        path,
        hylla_model::GraphRole::Corpus,
        Some(
            WriteContention::new(
                Duration::from_millis(5_000),
                NonZeroU32::new(8).expect("attempts"),
                Duration::from_millis(5),
                Duration::from_millis(200),
            )
            .expect("policy"),
        ),
    )
    .await
    .expect("open_local");
    storage
        .configure_write_contention(
            WriteContention::new(
                Duration::from_millis(5_000),
                NonZeroU32::new(8).expect("attempts"),
                Duration::from_millis(5),
                Duration::from_millis(200),
            )
            .expect("policy"),
        )
        .await
        .expect("contention");
    storage.ensure_schema().await.expect("schema");
    storage
}

/// A comment with two files, one a copy of the other, on an existing card:
/// the shape a marked copy is sent in.
fn comment_with_files(band: i64, tag: &str) -> ChangeSet {
    let comment = format!("comment-{tag}");
    let original = format!("original-{tag}");
    let copy = format!("copy-{tag}");
    batch(
        vec![
            node(&comment, "what should change", band),
            node(&original, "shot.png", band),
            node(&copy, "shot-markup.png", band),
        ],
        vec![
            link(&comment, "card", band),
            link(&original, &comment, band),
            link(&copy, &comment, band),
            link(&copy, &original, band),
        ],
    )
}

#[tokio::test]
async fn a_group_lands_every_node_and_link_in_one_write() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("group.db");
    let storage = opened(&path).await;
    storage
        .apply(batch(vec![node("card", "the card", 1)], Vec::new()))
        .await
        .expect("card");

    storage
        .apply_cas(comment_with_files(2, "a"), group("comment-a", 2))
        .await
        .expect("the group lands");

    for (segment, edges) in [("comment-a", 1), ("original-a", 1), ("copy-a", 2)] {
        assert_eq!(node_rows(&path, segment), 1, "{segment}");
        assert_eq!(edge_rows_from(&path, segment), edges, "{segment}");
    }
}

/// Any member already present refuses the whole group: the members that were
/// free are not written either.
#[tokio::test]
async fn one_member_already_present_writes_none_of_the_group() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("group-present.db");
    let storage = opened(&path).await;
    storage
        .apply(batch(
            vec![
                node("card", "the card", 1),
                node("copy-b", "already here", 1),
            ],
            Vec::new(),
        ))
        .await
        .expect("seed");

    let err = storage
        .apply_cas(comment_with_files(2, "b"), group("comment-b", 2))
        .await
        .expect_err("a member exists");
    assert!(
        matches!(
            &err,
            SqliteError::CasDrift { id: drifted, cause: CasDriftCause::AnchorDrift, .. }
                if *drifted == id("copy-b")
        ),
        "{err:?}"
    );
    assert_eq!(node_rows(&path, "comment-b"), 0);
    assert_eq!(node_rows(&path, "original-b"), 0);
    assert_eq!(edge_rows_from(&path, "comment-b"), 0);
    assert_eq!(edge_rows_from(&path, "original-b"), 0);
    assert_eq!(node_rows(&path, "copy-b"), 1, "the seeded row is untouched");
    assert_eq!(edge_rows_from(&path, "copy-b"), 0);
}

/// A link to a node outside the group that has no open row is refused under
/// the write lock, naming that node, and nothing lands.
#[tokio::test]
async fn a_link_out_of_the_group_to_a_missing_node_writes_nothing() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("group-target.db");
    let storage = opened(&path).await;

    let err = storage
        .apply_cas(comment_with_files(1, "c"), group("comment-c", 1))
        .await
        .expect_err("no card");
    assert!(
        matches!(
            &err,
            SqliteError::CasDrift { id: absent, cause: CasDriftCause::TargetAbsent, .. }
                if *absent == id("card")
        ),
        "{err:?}"
    );
    for segment in ["comment-c", "original-c", "copy-c"] {
        assert_eq!(node_rows(&path, segment), 0, "{segment}");
        assert_eq!(edge_rows_from(&path, segment), 0, "{segment}");
    }
}

/// A rival's edge already sourced at a member's not-yet-existing id would be
/// rewritten in place by the upsert, so it refuses the group.
#[tokio::test]
async fn an_edge_already_sourced_at_a_member_refuses_the_group() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("group-edge.db");
    let storage = opened(&path).await;
    storage
        .apply(batch(vec![node("card", "the card", 1)], vec![]))
        .await
        .expect("card");
    storage
        .apply(batch(vec![], vec![link("original-d", "card", 1)]))
        .await
        .expect("a dangling edge from a future member");

    let err = storage
        .apply_cas(comment_with_files(2, "d"), group("comment-d", 2))
        .await
        .expect_err("refused");
    assert!(
        matches!(
            &err,
            SqliteError::CasDrift {
                cause: CasDriftCause::AnchorDrift,
                ..
            }
        ),
        "{err:?}"
    );
    assert_eq!(node_rows(&path, "comment-d"), 0);
    assert_eq!(node_rows(&path, "copy-d"), 0);
}

/// A batch no create of new nodes makes is refused before any transaction.
#[tokio::test]
async fn a_malformed_group_is_refused_before_any_write() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("group-malformed.db");
    let storage = opened(&path).await;
    storage
        .apply(batch(vec![node("card", "the card", 1)], vec![]))
        .await
        .expect("card");

    let mut from_outside = comment_with_files(2, "e");
    from_outside.edges.push(link("card", "comment-e", 2));
    let mut mixed_bands = comment_with_files(2, "e");
    mixed_bands.nodes[2].version = at(3);
    let mut blank = comment_with_files(2, "e");
    blank.nodes[1].core.content = Some("  ".into());
    let mut closed_edge = comment_with_files(2, "e");
    closed_edge.edges[0].version = closed_edge.edges[0]
        .version
        .close(Snapshot::committed(3).expect("c3"))
        .expect("close");
    let mut evicting = comment_with_files(2, "e");
    evicting.evict_file_paths.push("a.rs".into());
    let cases = [
        (
            "an edge sourced outside the group",
            from_outside,
            "comment-e",
        ),
        ("a node at another version", mixed_bands, "comment-e"),
        ("a blank node", blank, "comment-e"),
        ("a closed edge", closed_edge, "comment-e"),
        ("an eviction", evicting, "comment-e"),
        (
            "a gated node not in the batch",
            comment_with_files(2, "e"),
            "elsewhere",
        ),
    ];
    for (what, cs, gated) in cases {
        let err = storage
            .apply_cas(cs, group(gated, 2))
            .await
            .expect_err(what);
        assert!(
            matches!(
                &err,
                SqliteError::CasDrift {
                    cause: CasDriftCause::MalformedIntent,
                    ..
                }
            ),
            "{what}: {err:?}"
        );
    }
    for segment in ["comment-e", "original-e", "copy-e"] {
        assert_eq!(node_rows(&path, segment), 0, "{segment}");
    }
}

/// Racing sends of one comment, each with files minted afresh: exactly one
/// lands, and no loser leaves a file behind.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn of_racing_groups_on_one_id_one_lands_and_no_loser_leaves_a_member() {
    const RACERS: usize = 8;
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("group-race.db");
    let a = opened(&path).await;
    let b = opened(&path).await;
    a.apply(batch(vec![node("card", "the card", 1)], vec![]))
        .await
        .expect("card");

    let barrier = Arc::new(Barrier::new(RACERS));
    let mut tasks = Vec::new();
    for racer in 0..RACERS {
        let storage = if racer % 2 == 0 { a.clone() } else { b.clone() };
        let barrier = Arc::clone(&barrier);
        tasks.push(tokio::spawn(async move {
            let original = format!("original-r{racer}");
            let copy = format!("copy-r{racer}");
            let cs = batch(
                vec![
                    node("comment-r", &format!("from racer {racer}"), 2),
                    node(&original, "shot.png", 2),
                    node(&copy, "shot-markup.png", 2),
                ],
                vec![
                    link("comment-r", "card", 2),
                    link(&original, "comment-r", 2),
                    link(&copy, "comment-r", 2),
                    link(&copy, &original, 2),
                ],
            );
            barrier.wait().await;
            (racer, storage.apply_cas(cs, group("comment-r", 2)).await)
        }));
    }
    let mut winners = Vec::new();
    let mut unexpected = Vec::new();
    for task in tasks {
        match task.await.expect("racer") {
            (racer, Ok(_)) => winners.push(racer),
            (_, Err(SqliteError::CasDrift { .. })) => {}
            (_, Err(other)) => unexpected.push(format!("{other:?}")),
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
    assert_eq!(winners.len(), 1, "exactly one group lands");
    assert_eq!(node_rows(&path, "comment-r"), 1);
    for racer in 0..RACERS {
        let expect = i64::from(winners[0] == racer);
        for segment in [format!("original-r{racer}"), format!("copy-r{racer}")] {
            assert_eq!(node_rows(&path, &segment), expect, "{segment}");
        }
    }
}

/// A group anchored on an existing node lands with that node advanced: its
/// old row closes and the batch's row is the open one.
#[tokio::test]
async fn an_anchored_group_lands_and_advances_its_anchor() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("group-anchored.db");
    let storage = opened(&path).await;
    let column = node("column", "open v1", 1);
    storage
        .apply(batch(
            vec![node("card", "the card", 1), column.clone()],
            Vec::new(),
        ))
        .await
        .expect("seed");

    let mut cs = comment_with_files(2, "f");
    cs.nodes.push(node("column", "open v2", 2));
    storage
        .apply_cas(
            cs,
            anchored_group("comment-f", 2, BTreeMap::from([anchor_of(&column)])),
        )
        .await
        .expect("the anchored group lands");

    assert_eq!(node_rows(&path, "comment-f"), 1);
    assert_eq!(node_rows(&path, "column"), 2, "the anchor gained a version");
    assert_eq!(open_rows(&path, "column"), 1, "one version is open");
    let conn = rusqlite::Connection::open(&path).expect("verification connection");
    let open: String = conn
        .query_row(
            "SELECT content FROM nodes WHERE node_id = ?1 AND version_end IS NULL",
            [id("column").as_str()],
            |row| row.get(0),
        )
        .expect("open column row");
    assert_eq!(open, "open v2");
}

/// A rival that wrote the anchored node after the creator read it refuses the
/// whole group, naming the anchor, and none of the group lands.
#[tokio::test]
async fn a_rival_write_to_the_anchor_refuses_the_whole_group() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("group-anchor-drift.db");
    let storage = opened(&path).await;
    let read = node("column", "open v1", 1);
    storage
        .apply(batch(
            vec![node("card", "the card", 1), read.clone()],
            vec![],
        ))
        .await
        .expect("seed");
    storage
        .apply(batch(vec![node("column", "removing", 2)], vec![]))
        .await
        .expect("the rival's write");

    let mut cs = comment_with_files(3, "g");
    cs.nodes.push(node("column", "open v2", 3));
    let err = storage
        .apply_cas(
            cs,
            anchored_group("comment-g", 3, BTreeMap::from([anchor_of(&read)])),
        )
        .await
        .expect_err("the anchor moved");
    assert!(
        matches!(
            &err,
            SqliteError::CasDrift { id: drifted, cause: CasDriftCause::AnchorDrift, .. }
                if *drifted == id("column")
        ),
        "{err:?}"
    );
    for segment in ["comment-g", "original-g", "copy-g"] {
        assert_eq!(node_rows(&path, segment), 0, "{segment}");
    }
    assert_eq!(
        node_rows(&path, "column"),
        2,
        "the group wrote no column row"
    );
}

/// An anchor the batch does not advance, one it does not carry, an anchored
/// node the group would create, and a link sourced at an anchored node are
/// each refused before any transaction.
#[tokio::test]
async fn a_malformed_anchored_group_is_refused_before_any_write() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("group-anchor-malformed.db");
    let storage = opened(&path).await;
    let column = node("column", "open v1", 1);
    storage
        .apply(batch(
            vec![node("card", "the card", 1), column.clone()],
            vec![],
        ))
        .await
        .expect("seed");
    let anchors = || BTreeMap::from([anchor_of(&column)]);

    let absent = comment_with_files(2, "h");
    let mut same_band = comment_with_files(1, "h");
    same_band.nodes.push(node("column", "open v2", 1));
    let mut from_anchor = comment_with_files(2, "h");
    from_anchor.nodes.push(node("column", "open v2", 2));
    from_anchor.edges.push(link("column", "card", 2));
    let mut gated = comment_with_files(2, "h");
    gated.nodes.push(node("column", "open v2", 2));
    let cases = [
        ("an anchor not in the batch", absent, "comment-h", anchors()),
        ("an anchor not advanced", same_band, "comment-h", anchors()),
        (
            "a link sourced at an anchor",
            from_anchor,
            "comment-h",
            anchors(),
        ),
        ("the gated node anchored", gated, "column", anchors()),
    ];
    for (what, cs, gated, anchors) in cases {
        let band = cs.nodes[0].version.version_start.value() / Snapshot::SCALE;
        let err = storage
            .apply_cas(cs, anchored_group(gated, band, anchors))
            .await
            .expect_err(what);
        assert!(
            matches!(
                &err,
                SqliteError::CasDrift {
                    cause: CasDriftCause::MalformedIntent,
                    ..
                }
            ),
            "{what}: {err:?}"
        );
    }
    for segment in ["comment-h", "original-h", "copy-h"] {
        assert_eq!(node_rows(&path, segment), 0, "{segment}");
    }
    assert_eq!(node_rows(&path, "column"), 1, "the anchor is untouched");
}

/// A card, three nodes it may refer to, and its edge to the first, all at
/// band 1; returns the card as written.
async fn card_referring_to_t1(storage: &SqliteStorage) -> Node {
    let card = node("card", "links t1", 1);
    storage
        .apply(batch(
            vec![
                card.clone(),
                node("t1", "one", 1),
                node("t2", "two", 1),
                node("t3", "three", 1),
            ],
            vec![refers("card", "t1", 1)],
        ))
        .await
        .expect("seed");
    card
}

/// An edit of the card at band 2: its new version and its thread line.
fn card_edit(edges: Vec<Edge>) -> ChangeSet {
    let mut all = vec![link("line", "card", 2)];
    all.extend(edges);
    batch(
        vec![
            node("line", "Edited the links.", 2),
            node("card", "links t2", 2),
        ],
        all,
    )
}

fn moves_of(segment: &str) -> BTreeMap<NodeId, String> {
    BTreeMap::from([(id(segment), "refers_to".to_owned())])
}

/// An edited node opens and closes the edges of the kind it names in the same
/// write as its new version: the edge to t1 closes and one to t2 opens.
#[tokio::test]
async fn an_edit_moves_the_edges_of_its_named_kind_in_the_same_write() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("group-moves.db");
    let storage = opened(&path).await;
    let card = card_referring_to_t1(&storage).await;

    storage
        .apply_cas(
            card_edit(vec![
                refers("card", "t2", 2),
                closed_at(refers("card", "t1", 1), 2),
            ]),
            moving_group(
                "line",
                2,
                BTreeMap::from([anchor_of(&card)]),
                moves_of("card"),
            ),
        )
        .await
        .expect("the edit and its edges land");

    assert_eq!(
        refers_rows(&path, "card"),
        vec![
            (id("t1").as_str().to_owned(), false),
            (id("t2").as_str().to_owned(), true),
        ]
    );
    assert_eq!(open_rows(&path, "card"), 1);
    assert_eq!(node_rows(&path, "line"), 1);
}

/// Every other edge from an existing node is still refused, and a move that
/// does not match the rows refuses the whole edit: nothing lands.
#[tokio::test]
async fn an_edit_moves_nothing_it_did_not_name() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("group-moves-refused.db");
    let storage = opened(&path).await;
    let card = card_referring_to_t1(&storage).await;
    let anchors = || BTreeMap::from([anchor_of(&card)]);

    let malformed = [
        (
            "another kind from the edited node",
            vec![link("card", "t2", 2)],
            moves_of("card"),
        ),
        (
            "an edited node that names no move",
            vec![refers("card", "t2", 2)],
            BTreeMap::new(),
        ),
        (
            "a move named for a node the write does not edit",
            vec![refers("card", "t2", 2)],
            BTreeMap::from([
                (id("card"), "refers_to".to_owned()),
                (id("t3"), "refers_to".to_owned()),
            ]),
        ),
        (
            "an edge opened at another band",
            vec![refers("card", "t2", 3)],
            moves_of("card"),
        ),
        (
            "an edge closed at another band",
            vec![closed_at(refers("card", "t1", 1), 3)],
            moves_of("card"),
        ),
    ];
    for (what, edges, moves) in malformed {
        let err = storage
            .apply_cas(card_edit(edges), moving_group("line", 2, anchors(), moves))
            .await
            .expect_err(what);
        assert!(
            matches!(
                &err,
                SqliteError::CasDrift {
                    cause: CasDriftCause::MalformedIntent,
                    ..
                }
            ),
            "{what}: {err:?}"
        );
    }

    let drifted = [
        (
            "an edge opened that is already open",
            vec![refers("card", "t1", 2)],
        ),
        (
            "an edge closed that is not open",
            vec![closed_at(refers("card", "t3", 1), 2)],
        ),
    ];
    for (what, edges) in drifted {
        let err = storage
            .apply_cas(
                card_edit(edges),
                moving_group("line", 2, anchors(), moves_of("card")),
            )
            .await
            .expect_err(what);
        assert!(
            matches!(
                &err,
                SqliteError::CasDrift {
                    cause: CasDriftCause::AnchorDrift,
                    ..
                }
            ),
            "{what}: {err:?}"
        );
    }

    assert_eq!(
        refers_rows(&path, "card"),
        vec![(id("t1").as_str().to_owned(), true)],
        "the card's edges are as they were"
    );
    assert_eq!(node_rows(&path, "card"), 1, "the card is untouched");
    assert_eq!(node_rows(&path, "line"), 0);
}
