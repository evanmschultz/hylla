//! The thread entries whose text holds typed words, across every card, on both
//! board-file formats: one row per entry, each with its card, no board-change
//! line, slices that join to the whole list, and what each format's index
//! holds. Real files; costs are the adapter's own read counters.

use std::path::Path;

use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeId, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow,
};
use hylla_storage::{BoardFormat, CasDriftCause, Storage, WorkEntryHit};
use hylla_storage_sqlite::{SqliteError, SqliteStorage, StoreRole, WriteContention};
use hylla_test_support::board_format::create_compact_at;
use hylla_test_support::fixtures::make_node;

const FORMATS: [BoardFormat; 2] = [BoardFormat::Legacy, BoardFormat::Compact];

/// A board file of `format`, opened the way a board opens it.
async fn board(path: &Path, format: BoardFormat) -> SqliteStorage {
    if format == BoardFormat::Compact {
        create_compact_at(path).expect("compact file");
    }
    let store = SqliteStorage::open_local_as(path, StoreRole::Work)
        .await
        .expect("open store");
    store
        .configure_write_contention(WriteContention::from_millis(5_000, 8, 5, 200).expect("policy"))
        .await
        .expect("declare contention");
    Storage::ensure_schema(&store).await.expect("schema");
    Storage::ensure_work_receipt_schema(&store)
        .await
        .expect("work schema");
    assert_eq!(store.board_format(), Some(format));
    store
}

fn artifact() -> ArtifactRef {
    ArtifactRef::new("hylla.work", "main").expect("artifact")
}

fn scope() -> Scope {
    Scope::Artifact(artifact())
}

fn id(segment: &str) -> NodeId {
    NodeIdBuilder::new(&artifact()).segment(segment).build()
}

/// A work row of `kind` named `name`, its stored JSON `content`.
fn row(kind: &str, name: &str, content: &serde_json::Value, at: Snapshot) -> Node {
    let mut node = make_node(&artifact(), &format!("{kind}/{name}"), at.value());
    node.core.kind = format!("work.{kind}").into();
    node.core.name = name.into();
    node.core.content = Some(content.to_string());
    node
}

fn card(name: &str, at: Snapshot) -> Node {
    row(
        "card",
        name,
        &serde_json::json!({"author": "writer", "title": format!("Card {name}"), "body": "", "column": "todo"}),
        at,
    )
}

/// An entry of `kind` by `author` saying `body`.
fn entry(kind: &str, name: &str, author: &str, body: &str, at: Snapshot) -> Node {
    row(
        kind,
        name,
        &serde_json::json!({"author": author, "body": body}),
        at,
    )
}

fn edge(from: &NodeId, relation: &str, to: &NodeId, at: Snapshot) -> Edge {
    Edge {
        from: from.clone(),
        to: to.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(relation.into()),
        scope: scope(),
        algo_provenance: "human-curated".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(at),
    }
}

/// Lands one batch one band above the high-water mark. Returns where.
async fn land(
    store: &SqliteStorage,
    build: impl Fn(Snapshot) -> (Vec<Node>, Vec<Edge>),
) -> Snapshot {
    const TRIES: usize = 200;
    for _ in 0..TRIES {
        let high = store.high_water(&scope()).await.expect("high water");
        let at = Snapshot::committed(high.band() + 1).expect("committed");
        let (nodes, edges) = build(at);
        let landed = store
            .apply_forward(ChangeSet {
                scope: scope(),
                evict_file_paths: Vec::new(),
                nodes,
                edges,
            })
            .await;
        match landed {
            Err(SqliteError::CasDrift {
                cause: CasDriftCause::StaleSnapshot,
                ..
            }) => {}
            other => {
                other.expect("the batch lands");
                return at;
            }
        }
    }
    panic!("{TRIES} tries all refused as stale");
}

/// Card `a`, and on it a comment `c{n}` saying `body` for each body.
async fn comments(store: &SqliteStorage, bodies: &[&str]) {
    land(store, |at| (vec![card("a", at)], Vec::new())).await;
    for (n, body) in bodies.iter().enumerate() {
        let name = format!("c{n}");
        land(store, |at| {
            (
                vec![entry("comment", &name, "writer", body, at)],
                vec![edge(
                    &id(&format!("comment/{name}")),
                    "on",
                    &id("card/a"),
                    at,
                )],
            )
        })
        .await;
    }
}

async fn hits(
    store: &SqliteStorage,
    whole: &[&str],
    prefix: Option<&str>,
    offset: u64,
    rows: u32,
) -> Vec<WorkEntryHit> {
    let at = store.high_water(&scope()).await.expect("pin");
    let whole: Vec<String> = whole.iter().map(|w| (*w).to_owned()).collect();
    Storage::work_entry_hits(store, &scope(), &whole, prefix, at, offset, rows)
        .await
        .expect("hits")
}

fn on_a(name: &str) -> WorkEntryHit {
    WorkEntryHit {
        id: id(name),
        card: Some(id("card/a")),
    }
}

#[tokio::test]
async fn a_rare_word_finds_its_one_entry_with_its_card() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        comments(
            &store,
            &[
                "the plan is ready",
                "zymurgy is the rare word here",
                "more plan",
            ],
        )
        .await;
        let (rows, steps) = (
            store.reader_payload_row_count(),
            store.reader_vm_step_count(),
        );
        let found = hits(&store, &["zymurgy"], None, 0, 50).await;
        println!(
            "ENTRY_SEARCH {format:?} rare payload_rows={} vm_steps={}",
            store.reader_payload_row_count() - rows,
            store.reader_vm_step_count() - steps
        );
        assert_eq!(found, [on_a("comment/c1")], "{format:?}");
        assert_eq!(
            hits(&store, &[], Some("zym"), 0, 50).await,
            [on_a("comment/c1")],
            "{format:?}: a beginning"
        );
        assert_eq!(
            hits(&store, &["rare", "zymurgy"], None, 0, 50).await,
            [on_a("comment/c1")],
            "{format:?}: every word"
        );
        assert!(
            hits(&store, &["zymurgy", "plan"], None, 0, 50)
                .await
                .is_empty(),
            "{format:?}: no entry holds both"
        );
        assert!(
            hits(&store, &["qqnothing"], None, 0, 50).await.is_empty(),
            "{format:?}"
        );
        assert!(
            hits(&store, &[], None, 0, 50).await.is_empty(),
            "{format:?}"
        );
    }
}

#[tokio::test]
async fn an_answer_carries_the_card_of_its_question() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        comments(&store, &[]).await;
        land(&store, |at| {
            let mut question = entry("question", "q", "writer", "which way", at);
            question.core.content = Some(
                serde_json::json!({"author": "writer", "title": "Which way", "body": "say"})
                    .to_string(),
            );
            (
                vec![question],
                vec![edge(&id("question/q"), "on", &id("card/a"), at)],
            )
        })
        .await;
        land(&store, |at| {
            (
                vec![entry("answer", "q", "writer", "the quokka way", at)],
                vec![edge(&id("answer/q"), "answers", &id("question/q"), at)],
            )
        })
        .await;
        assert_eq!(
            hits(&store, &["quokka"], None, 0, 50).await,
            [on_a("answer/q")],
            "{format:?}"
        );
        assert_eq!(
            hits(&store, &["which"], None, 0, 50).await,
            [on_a("question/q")],
            "{format:?}: a question's title is its text"
        );
        assert!(
            hits(&store, &["card"], None, 0, 50).await.is_empty(),
            "{format:?}: a card's own title is never an entry's"
        );
    }
}

#[tokio::test]
async fn a_board_change_line_is_never_a_hit() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        comments(&store, &["a plain xylograph remark"]).await;
        land(&store, |at| {
            let change = row(
                "comment",
                "moved",
                &serde_json::json!({
                    "author": "writer",
                    "body": "moved the xylograph card",
                    "change": {"action": "moved", "from": "todo", "to": "doing"},
                }),
                at,
            );
            (
                vec![change],
                vec![edge(&id("comment/moved"), "on", &id("card/a"), at)],
            )
        })
        .await;
        assert_eq!(
            hits(&store, &["xylograph"], None, 0, 50).await,
            [on_a("comment/c0")],
            "{format:?}"
        );
    }
}

#[tokio::test]
async fn a_word_held_only_by_metadata_is_a_hit_only_where_the_index_holds_it() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        comments(&store, &[]).await;
        land(&store, |at| {
            (
                vec![entry("comment", "m", "zebrawriter", "plain words", at)],
                vec![edge(&id("comment/m"), "on", &id("card/a"), at)],
            )
        })
        .await;
        let found = hits(&store, &["zebrawriter"], None, 0, 50).await;
        match format {
            // The Compact index holds the text alone.
            BoardFormat::Compact => assert!(found.is_empty(), "{found:?}"),
            // The Legacy index holds the stored JSON: the caller checks the text.
            BoardFormat::Legacy => assert_eq!(found, [on_a("comment/m")]),
        }
    }
}

#[tokio::test]
async fn slices_join_to_the_whole_list_in_rank_order() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        let bodies: Vec<String> = (0..7)
            .map(|n| format!("ocelot {}", "filler ".repeat(n)))
            .collect();
        let bodies: Vec<&str> = bodies.iter().map(String::as_str).collect();
        comments(&store, &bodies).await;
        let whole = hits(&store, &["ocelot"], None, 0, 50).await;
        assert_eq!(whole.len(), 7, "{format:?}");
        let mut joined = Vec::new();
        let mut sizes = Vec::new();
        let mut offset = 0;
        loop {
            let slice = hits(&store, &["ocelot"], None, offset, 3).await;
            sizes.push(slice.len());
            offset += slice.len() as u64;
            let ended = slice.len() < 3;
            joined.extend(slice);
            if ended {
                break;
            }
        }
        assert_eq!(sizes, [3, 3, 1], "{format:?}");
        assert_eq!(joined, whole, "{format:?}");
        assert_eq!(
            whole.first(),
            Some(&on_a("comment/c0")),
            "{format:?}: the shortest text ranks first"
        );
    }
}

#[tokio::test]
async fn a_hit_whose_card_tie_is_gone_carries_no_card() {
    for format in FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let store = board(&dir.path().join("work.db"), format).await;
        comments(&store, &["the pangolin stays"]).await;
        let tie = edge(&id("comment/c0"), "on", &id("card/a"), Snapshot::new(0));
        let opened = store.edges(hylla_model::EdgeQuery {
            scope: Some(scope()),
            from: Some(id("comment/c0")),
            ..hylla_model::EdgeQuery::default()
        });
        let opened: Vec<Edge> = futures::TryStreamExt::try_collect(opened)
            .await
            .expect("edges");
        assert_eq!(opened.len(), 1, "{format:?}");
        let start = opened[0].version.version_start;
        land(&store, |at| {
            let mut closed = tie.clone();
            closed.version = SnapshotWindow {
                version_start: start,
                version_end: Some(at),
            };
            (Vec::new(), vec![closed])
        })
        .await;
        assert_eq!(
            hits(&store, &["pangolin"], None, 0, 50).await,
            [WorkEntryHit {
                id: id("comment/c0"),
                card: None,
            }],
            "{format:?}"
        );
    }
}
