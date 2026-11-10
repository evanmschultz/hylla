//! Ingest reads the repository and writes nothing into it, so the same
//! repository ingests twice.
//!
//! The dirty-tree refusal is ratified and stays: a work tree that matches no
//! commit may not be stamped with one. What may not happen is ingest TRIPPING
//! THAT GUARD ITSELF — a language server rooted at the user's checkout
//! materialises build state there (rust-analyzer lands `Cargo.lock` and a
//! whole `target/` tree), and the next ingest of that repository is refused.

mod support;

use support::*;

use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, Node, NodeCore, NodeId,
    NodeIdBuilder, NodeQuery, Scope, Snapshot, SnapshotPredicate, SnapshotWindow,
};
use hylla_storage::Storage;

#[derive(Debug, PartialEq, Eq)]
struct EndpointOffender {
    scope: (String, String, String),
    edge: (String, String, String, String, i64),
    role: String,
    endpoint: String,
    generation: Option<(String, i64, Option<i64>)>,
}

/// A newer same-path row cannot repair the generation to which an edge opened.
fn open_edges_on_closed_versions(world: &Foundation) -> Vec<EndpointOffender> {
    let db = world.raw();
    let mut stmt = db
        .prepare(
            "WITH endpoints AS (
            SELECT scope_kind, artifact_id, branch, from_id, to_id, edge_family,
                   relation_kind, version_start, 'from' AS role, from_id AS endpoint
            FROM edges WHERE version_end IS NULL
            UNION ALL
            SELECT scope_kind, artifact_id, branch, from_id, to_id, edge_family,
                   relation_kind, version_start, 'to' AS role, to_id AS endpoint
            FROM edges WHERE version_end IS NULL
         )
         SELECT e.scope_kind, e.artifact_id, e.branch, e.from_id, e.to_id,
                e.edge_family, e.relation_kind, e.version_start, e.role, e.endpoint,
                n.uuid, n.version_start, n.version_end
         FROM endpoints e LEFT JOIN nodes n
           ON n.scope_kind = e.scope_kind AND n.artifact_id = e.artifact_id
          AND n.branch = e.branch AND n.node_id = e.endpoint
          AND n.version_start <= e.version_start
          AND (n.version_end IS NULL OR e.version_start < n.version_end)
         WHERE n.node_id IS NULL OR n.version_end IS NOT NULL
         ORDER BY e.scope_kind, e.artifact_id, e.branch, e.from_id, e.to_id,
                  e.edge_family, e.relation_kind, e.version_start, e.role",
        )
        .expect("prepare endpoint-version oracle");
    stmt.query_map([], |r| {
        let uuid: Option<String> = r.get(10)?;
        let start: Option<i64> = r.get(11)?;
        let end: Option<i64> = r.get(12)?;
        Ok(EndpointOffender {
            scope: (r.get(0)?, r.get(1)?, r.get(2)?),
            edge: (r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?),
            role: r.get(8)?,
            endpoint: r.get(9)?,
            generation: uuid.zip(start).map(|(uuid, start)| (uuid, start, end)),
        })
    })
    .expect("read endpoint-version oracle")
    .collect::<Result<Vec<_>, _>>()
    .expect("decode endpoint-version oracle")
}

fn window(start: i64, end: Option<i64>) -> SnapshotWindow {
    let open = SnapshotWindow::open(Snapshot::committed(start).expect("control snapshot"));
    end.map_or(open, |end| {
        open.close(Snapshot::committed(end).expect("control end"))
            .expect("control window")
    })
}

fn control_node(name: &str, scope: Scope, version: SnapshotWindow) -> Node {
    let namespace = match &scope {
        Scope::Artifact(a) => a.clone(),
        Scope::Corpus => hylla_model::corpus_concept_namespace(),
    };
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(&namespace).segment(name).build(),
            scope,
            kind: "code.Function".into(),
            name: name.into(),
            ..Default::default()
        },
        version,
        enrichment: None,
    }
}

async fn apply_control(world: &Foundation, scope: Scope, nodes: Vec<Node>, edges: Vec<Edge>) {
    Storage::apply(
        &world.storage().await,
        ChangeSet {
            scope,
            evict_file_paths: Vec::new(),
            nodes,
            edges,
        },
    )
    .await
    .expect("setup: apply real SQLite control");
}

/// Exact identities discriminate missing rows, temporal gaps and foreign decoys.
#[tokio::test(flavor = "multi_thread")]
async fn endpoint_generation_oracle_discriminates_invalid_states() {
    for case in [
        "normal",
        "absent-from",
        "absent-to",
        "closed-from",
        "closed-to",
        "newer-from",
        "newer-to",
        "future-from",
        "future-to",
        "boundary",
        "closed-edge",
        "foreign-artifact",
        "foreign-branch",
        "foreign-scope",
        "normal-with-foreign-decoys",
        "alias-absent-to",
    ] {
        let world = Foundation::new();
        let from = control_node("source", scope(), window(1, None));
        let mut to = control_node("target", scope(), window(1, None));
        let foreign = match case {
            "foreign-artifact" => Some(Scope::Artifact(
                ArtifactRef::new("other-fixture", BRANCH).expect("foreign artifact"),
            )),
            "foreign-branch" => Some(Scope::Artifact(
                ArtifactRef::new(ARTIFACT_ID, "other-branch").expect("foreign branch"),
            )),
            "foreign-scope" => Some(Scope::Corpus),
            _ => None,
        };
        if let Some(foreign) = &foreign {
            to = control_node("target", foreign.clone(), window(1, None));
            apply_control(&world, foreign.clone(), vec![to.clone()], Vec::new()).await;
        }
        let edge = Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(
                if case == "alias-absent-to" {
                    "renamed-to"
                } else {
                    "calls"
                }
                .into(),
            ),
            scope: scope(),
            algo_provenance: "human-curated".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: window(2, (case == "closed-edge").then_some(3)),
            span: None,
        };
        let mut nodes = Vec::new();
        if case != "absent-from" {
            let mut node = from.clone();
            if case == "future-from" {
                node.version = window(3, None);
            }
            nodes.push(node);
        }
        if !matches!(case, "absent-to" | "closed-edge" | "alias-absent-to") && foreign.is_none() {
            let mut node = to.clone();
            if case == "future-to" {
                node.version = window(3, None);
            }
            nodes.push(node);
        }
        apply_control(&world, scope(), nodes, vec![edge.clone()]).await;
        let closed = match case {
            "closed-from" | "newer-from" => Some(&from),
            "closed-to" | "newer-to" => Some(&to),
            _ => None,
        };
        if let Some(node) = closed {
            let mut retired = node.clone();
            retired.version = window(1, Some(3));
            apply_control(&world, scope(), vec![retired], Vec::new()).await;
            if case.starts_with("newer-") {
                let mut replacement = node.clone();
                replacement.version = window(3, None);
                apply_control(&world, scope(), vec![replacement], Vec::new()).await;
            }
        }
        if case == "boundary" {
            let mut old = to.clone();
            old.version = window(1, Some(2));
            apply_control(&world, scope(), vec![old], Vec::new()).await;
            let mut replacement = to.clone();
            replacement.version = window(2, None);
            apply_control(&world, scope(), vec![replacement], Vec::new()).await;
        }
        if case == "normal-with-foreign-decoys" {
            for foreign_scope in [
                Scope::Artifact(ArtifactRef::new("other-fixture", BRANCH).expect("decoy artifact")),
                Scope::Artifact(
                    ArtifactRef::new(ARTIFACT_ID, "other-branch").expect("decoy branch"),
                ),
                Scope::Corpus,
            ] {
                let decoys = vec![
                    control_node("source", foreign_scope.clone(), window(1, Some(3))),
                    control_node("target", foreign_scope.clone(), window(1, Some(3))),
                ];
                apply_control(&world, foreign_scope, decoys, Vec::new()).await;
            }
        }
        let raw = world.raw();
        let observed: (i64, Option<i64>) = raw
            .query_row(
                "SELECT version_start, version_end FROM edges WHERE from_id = ?1 AND to_id = ?2",
                [edge.from.as_str(), edge.to.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("setup: constructed edge survives node-only writes");
        assert_eq!(
            observed,
            (
                edge.version.version_start.value(),
                edge.version.version_end.map(Snapshot::value)
            ),
            "{case}"
        );
        let expected_role = match case {
            "normal" | "normal-with-foreign-decoys" | "boundary" | "closed-edge" => None,
            "absent-from" | "closed-from" | "newer-from" | "future-from" => Some("from"),
            _ => Some("to"),
        };
        let expected = expected_role
            .map(|role| {
                let endpoint = if role == "from" {
                    &from.core.id
                } else {
                    &to.core.id
                };
                let generation = closed.map(|_| {
                    raw.query_row(
                        "SELECT uuid, version_start, version_end FROM nodes
                 WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                   AND node_id = ?3 AND version_start = ?4",
                        rusqlite::params![
                            ARTIFACT_ID,
                            BRANCH,
                            endpoint.as_str(),
                            window(1, None).version_start.value()
                        ],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .expect("setup: exact closed generation")
                });
                EndpointOffender {
                    scope: ("artifact".into(), ARTIFACT_ID.into(), BRANCH.into()),
                    edge: (
                        edge.from.to_string(),
                        edge.to.to_string(),
                        "depends_on".into(),
                        edge.relation_kind
                            .as_ref()
                            .expect("control relation")
                            .to_string(),
                        edge.version.version_start.value(),
                    ),
                    role: role.into(),
                    endpoint: endpoint.to_string(),
                    generation,
                }
            })
            .into_iter()
            .collect::<Vec<_>>();
        assert_eq!(open_edges_on_closed_versions(&world), expected, "{case}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn full_reingest_closes_edges_on_either_reversioned_endpoint() {
    require_server("rust");
    let files = fixture_files()
        .into_iter()
        .filter_map(|(path, bytes)| {
            path.strip_prefix("rust/")
                .map(|path| (path.to_owned(), bytes))
        })
        .collect();
    let world = Foundation::with_files(files);
    world.ingest_ok().await;
    assert!(
        open_edges_on_closed_versions(&world).is_empty(),
        "initial graph control"
    );
    let before = world.nodes().await;
    let caller = unit(&before, "src/lib.rs", "total_area");
    let callee = unit(&before, "src/shapes.rs", "area_sum");
    assert!(
        world.edges().await.iter().any(|e| e.from == caller.core.id
            && e.to == callee.core.id
            && e.relation_kind.as_deref() == Some("calls")),
        "positive control: real LSP call from total_area to area_sum; {:?}",
        relations_summary(&world.edges().await)
    );
    let mut files = world.git.files(BRANCH);
    let body = files.get_mut("src/shapes.rs").expect("sample shapes");
    let changed = String::from_utf8(body.clone()).expect("utf8").replace(
        "sides.iter().map(|side| side * side).sum()",
        "sides.iter().map(|side| side.powi(2)).sum()",
    );
    assert_ne!(changed.as_bytes(), body, "edit changes callee bytes");
    *body = changed.into_bytes();
    world.git.commit(BRANCH, None, files, "change callee body");
    world.git.checkout(BRANCH);
    world.ingest_ok().await;
    let after = world.nodes().await;
    let new_callee = after
        .iter()
        .find(|n| n.core.id == callee.core.id)
        .expect("callee remains live");
    assert_ne!(
        new_callee.version.version_start, callee.version.version_start,
        "positive control: changed endpoint re-versions"
    );
    let new_caller = after
        .iter()
        .find(|n| n.core.id == caller.core.id)
        .expect("unchanged caller remains live");
    let historical: i64 = world
        .raw()
        .query_row(
            "SELECT count(*) FROM nodes WHERE node_id = ?1 AND version_end IS NOT NULL",
            [callee.core.id.as_str()],
            |r| r.get(0),
        )
        .expect("read historical endpoint control");
    assert!(historical > 0, "historical endpoint version survives");
    let edge_history: Vec<(i64, Option<i64>)> = world
        .raw()
        .prepare(
            "SELECT version_start, version_end FROM edges WHERE from_id = ?1 AND to_id = ?2
         AND relation_kind = 'calls' ORDER BY version_start",
        )
        .expect("prepare historical call oracle")
        .query_map([caller.core.id.as_str(), callee.core.id.as_str()], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .expect("read historical call windows")
        .collect::<Result<_, _>>()
        .expect("decode historical call windows");
    assert_eq!(edge_history.len(), 2, "old and new call windows survive");
    assert_eq!(
        edge_history[0],
        (
            callee.version.version_start.value(),
            Some(new_callee.version.version_start.value())
        )
    );
    assert_eq!(
        edge_history[1],
        (new_callee.version.version_start.value(), None)
    );
    let offenders = open_edges_on_closed_versions(&world);
    assert!(
        offenders.is_empty(),
        "open edges on closed endpoint versions: {offenders:#?}"
    );
    world.git.commit(
        BRANCH,
        None,
        world.git.files(BRANCH),
        "same bytes at later commit",
    );
    world.git.checkout(BRANCH);
    world.ingest_ok().await;
    let kept = world.nodes().await;
    assert_eq!(
        unit(&kept, "src/lib.rs", "total_area").version,
        new_caller.version,
        "positive control: unchanged rerun keeps caller version"
    );
    assert!(
        has_relation(
            &world.edges().await,
            &caller.core.id,
            &callee.core.id,
            "calls"
        ),
        "positive control: kept caller retains live call"
    );
    assert!(
        open_edges_on_closed_versions(&world).is_empty(),
        "kept caller edge oracle"
    );
}

type RowWindow = (String, i64, Option<i64>);

fn node_windows(world: &Foundation, id: &NodeId) -> Vec<RowWindow> {
    world
        .raw()
        .prepare(
            "SELECT uuid, version_start, version_end FROM nodes
         WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
           AND node_id = ?3 ORDER BY version_start",
        )
        .expect("prepare declaration UUID history")
        .query_map(rusqlite::params![ARTIFACT_ID, BRANCH, id.as_str()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .expect("read declaration UUID history")
        .collect::<Result<_, _>>()
        .expect("decode declaration UUID history")
}

fn alias_windows(world: &Foundation, from: &NodeId, to: &NodeId) -> Vec<RowWindow> {
    world
        .raw()
        .prepare(
            "SELECT uuid, version_start, version_end FROM edges
         WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
           AND from_id = ?3 AND to_id = ?4 AND edge_family = 'depends_on'
           AND relation_kind = 'renamed-to' ORDER BY version_start",
        )
        .expect("prepare exact alias UUID history")
        .query_map(
            rusqlite::params![ARTIFACT_ID, BRANCH, from.as_str(), to.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("read exact alias UUID history")
        .collect::<Result<_, _>>()
        .expect("decode exact alias UUID history")
}

#[tokio::test(flavor = "multi_thread")]
async fn full_reingest_rename_closes_old_path_and_reversions_new_path() {
    require_server("rust");
    let files = fixture_files()
        .into_iter()
        .filter_map(|(path, bytes)| {
            path.strip_prefix("rust/")
                .map(|path| (path.to_owned(), bytes))
        })
        .collect();
    let world = Foundation::with_files(files);
    world.ingest_ok().await;
    let original = unit(&world.nodes().await, "src/lib.rs", "trimmed_len").clone();
    let s1 = world.head().await;
    let original_rows = node_windows(&world, &original.core.id);
    assert_eq!(
        original_rows.len(),
        1,
        "one original declaration generation"
    );
    // DL-762: declaration paths define identity; a rename closes the old ID without an alias.
    assert_eq!(
        original.core.id,
        NodeIdBuilder::new(&artifact())
            .segment("src/lib.rs")
            .segment("trimmed_len")
            .build()
    );
    let target = NodeIdBuilder::new(&artifact())
        .segment("src/lib.rs")
        .segment("trimmed_size")
        .build();
    assert_ne!(original.core.id, target);
    assert!(node_windows(&world, &target).is_empty());
    assert!(alias_windows(&world, &original.core.id, &target).is_empty());
    let mut declarations = vec![original.clone()];
    let mut snapshots = vec![s1];
    let mut declaration_uuids = vec![original_rows[0].0.clone()];
    for (old, new) in [
        ("trimmed_len", "trimmed_size"),
        ("text.trim().len()", "text.len()"),
    ] {
        let mut files = world.git.files(BRANCH);
        let body = files.get_mut("src/lib.rs").expect("sample lib");
        let changed = String::from_utf8(body.clone())
            .expect("utf8")
            .replace(old, new);
        assert_ne!(changed.as_bytes(), body, "edit changes sample");
        *body = changed.into_bytes();
        world
            .git
            .commit(BRANCH, None, files, "change sample declaration");
        world.git.checkout(BRANCH);
        world.ingest_ok().await;
        let current = unit(&world.nodes().await, "src/lib.rs", "trimmed_size").clone();
        let snapshot = world.head().await;
        assert_eq!(current.core.id, target, "current name defines the path ID");
        assert!(
            !world
                .nodes()
                .await
                .iter()
                .any(|node| node.core.id == original.core.id),
            "the original path is no longer live"
        );
        assert_eq!(current.version.version_start, snapshot);
        assert!(
            current
                .core
                .content
                .as_deref()
                .expect("declaration content")
                .contains(new)
        );
        assert_ne!(
            current.core.content,
            declarations
                .last()
                .expect("previous declaration")
                .core
                .content
        );
        assert!(
            alias_windows(&world, &original.core.id, &target).is_empty(),
            "rename and body edit create no alias history"
        );
        assert!(
            open_edges_on_closed_versions(&world).is_empty(),
            "each edit preserves live endpoint generations"
        );
        let declaration_rows = node_windows(&world, &current.core.id);
        declaration_uuids.push(declaration_rows.last().expect("current UUID row").0.clone());
        declarations.push(current);
        snapshots.push(snapshot);
    }
    let [s1, s2, s3] = snapshots.as_slice() else {
        panic!("three ingest snapshots")
    };
    let original_rows = node_windows(&world, &original.core.id);
    assert_eq!(
        original_rows,
        vec![(declaration_uuids[0].clone(), s1.value(), Some(s2.value()))],
        "the original path has exactly one closed generation"
    );
    let renamed_rows = node_windows(&world, &target);
    assert_eq!(
        renamed_rows,
        vec![
            (declaration_uuids[1].clone(), s2.value(), Some(s3.value())),
            (declaration_uuids[2].clone(), s3.value(), None),
        ],
        "the new path opens at rename and re-versions at body edit"
    );
    let uuids: std::collections::BTreeSet<_> = original_rows
        .iter()
        .chain(&renamed_rows)
        .map(|row| &row.0)
        .collect();
    assert_eq!(
        uuids.len(),
        3,
        "each declaration window has a distinct UUID"
    );
    assert!(alias_windows(&world, &original.core.id, &target).is_empty());
    let storage = world.storage().await;
    for (index, snapshot) in snapshots.iter().enumerate() {
        let nodes = collect(Storage::nodes(
            &storage,
            NodeQuery {
                scope: Some(scope()),
                snapshot: Some(SnapshotPredicate::at(*snapshot)),
                ..Default::default()
            },
        ))
        .await;
        let saved = &declarations[index];
        let actual = nodes
            .iter()
            .find(|node| node.core.id == saved.core.id)
            .expect("historical declaration remains readable");
        let absent_id = if index == 0 {
            &target
        } else {
            &original.core.id
        };
        assert!(
            !nodes.iter().any(|node| &node.core.id == absent_id),
            "only the snapshot's declaration path is visible"
        );
        assert_eq!(actual.core, saved.core);
        assert_eq!(actual.version.version_start, saved.version.version_start);
        assert_eq!(
            actual.version.version_end,
            snapshots.get(index + 1).copied()
        );
        let aliases = collect(Storage::edges(
            &storage,
            EdgeQuery {
                scope: Some(scope()),
                from: Some(original.core.id.clone()),
                to: Some(target.clone()),
                snapshot: Some(SnapshotPredicate::at(*snapshot)),
                ..Default::default()
            },
        ))
        .await;
        assert!(
            aliases.is_empty(),
            "no rename alias at snapshot {snapshot:?}"
        );
    }
    let offenders = open_edges_on_closed_versions(&world);
    assert!(
        offenders.is_empty(),
        "open edges on closed endpoint versions: {offenders:#?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn full_reingest_closes_deleted_caller_edges_and_preserves_history() {
    require_server("rust");
    let files = fixture_files()
        .into_iter()
        .filter_map(|(path, bytes)| {
            path.strip_prefix("rust/")
                .map(|path| (path.to_owned(), bytes))
        })
        .collect();
    let world = Foundation::with_files(files);
    world.ingest_ok().await;
    let before = world.nodes().await;
    let caller = unit(&before, "src/lib.rs", "total_area");
    let callee = unit(&before, "src/shapes.rs", "area_sum");
    assert!(
        has_relation(
            &world.edges().await,
            &caller.core.id,
            &callee.core.id,
            "calls"
        ),
        "accepted real call before deletion"
    );
    let mut files = world.git.files(BRANCH);
    let body = files.get_mut("src/lib.rs").expect("sample lib");
    let text = String::from_utf8(body.clone()).expect("utf8");
    let declaration = "pub fn total_area(side: f64) -> f64 {\n    let square = Square { side };\n    describe(&square) + area_sum(&[side])\n}\n";
    assert!(
        text.contains(declaration),
        "sample deletion matches exact declaration"
    );
    *body = text.replace(declaration, "").into_bytes();
    world
        .git
        .commit(BRANCH, None, files, "delete sample caller");
    world.git.checkout(BRANCH);
    world.ingest_ok().await;
    assert!(
        !world
            .nodes()
            .await
            .iter()
            .any(|n| n.core.id == caller.core.id),
        "caller deleted"
    );
    assert!(
        !world
            .edges()
            .await
            .iter()
            .any(|e| e.from == caller.core.id || e.to == caller.core.id),
        "deleted caller has no open incident edge"
    );
    let windows: Vec<(i64, Option<i64>)> = world
        .raw()
        .prepare(
            "SELECT version_start, version_end FROM edges WHERE from_id = ?1 AND to_id = ?2
         AND relation_kind = 'calls' ORDER BY version_start",
        )
        .expect("prepare deleted call history")
        .query_map([caller.core.id.as_str(), callee.core.id.as_str()], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .expect("read deleted call history")
        .collect::<Result<_, _>>()
        .expect("decode deleted call history");
    assert_eq!(
        windows,
        vec![(
            caller.version.version_start.value(),
            Some(world.head().await.value())
        )],
        "deleted call retains its closed historical window"
    );
    assert!(
        open_edges_on_closed_versions(&world).is_empty(),
        "delete endpoint oracle"
    );
}

/// The same repository, a commit later. Re-ingesting the IDENTICAL commit is
/// separately refused — one git hash maps to one snapshot, write-once — so the
/// second ingest gets a new commit, which is the case every re-ingest of a
/// worked-on repository actually is.
#[tokio::test(flavor = "multi_thread")]
async fn same_repository_ingests_again_after_a_commit() {
    let world = Foundation::new();
    world.ingest_ok().await;

    let mut files = world.git.files(BRANCH);
    files.insert(
        "rust/src/added.rs".to_owned(),
        b"pub fn added() {}\n".into(),
    );
    world.git.commit(BRANCH, None, files, "add a file");
    world.git.checkout(BRANCH);

    if let Err(e) = world.ingest().await {
        panic!("the second ingest of the same repository was refused: {e:#}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ingest_writes_no_file_into_the_repository_it_reads() {
    let world = Foundation::new();
    let before = world.git.worktree_files();
    world.ingest_ok().await;
    let after = world.git.worktree_files();
    let written: Vec<&String> = after.difference(&before).collect();
    assert!(
        written.is_empty(),
        "ingest wrote {} file(s) into the checkout it was reading: {written:#?}",
        written.len()
    );
}
