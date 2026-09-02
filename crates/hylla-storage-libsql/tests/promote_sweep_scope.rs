//! Grades the SCOPE TRIPLE `promote_working` hands the orphan-embedding sweep.
//!
//! ONE fixture, FOUR scopes on ONE real on-disk database. S1 runs the GDD close
//! plus `promote_working`; S2, S3 and S4 each hold an ORPHAN — an open
//! `node_embeddings` row whose identity has no open `nodes` row — that the
//! promotion must not touch.
//!
//! **EACH BYSTANDER DIFFERS FROM S1 ON EXACTLY ONE SCOPE COLUMN**, so a green
//! run pins that column individually rather than pinning the triple as a lump:
//! S2 = other `artifact_id`, S3 = other `branch`, S4 = other `scope_kind`.
//! A bystander differing on two columns would survive a predicate that had lost
//! either one and could name neither.
//!
//! The bystanders are ORPHANS rather than live node-and-embedding pairs on
//! purpose. The sweep's anti-join correlates each embedding to the node in that
//! embedding's OWN scope, so a live pair survives an over-broad predicate
//! exactly as it survives a correct one and grades nothing. Only an
//! out-of-scope ORPHAN is a row an over-broad predicate can reach.
//!
//! S4 IS SYNTHETIC BY CONSTRUCTION AND CANNOT BE OTHERWISE. `scope_columns`
//! ties `scope_kind = "corpus"` to EMPTY `artifact_id`/`branch`, so no
//! production writer emits a corpus row carrying an artifact's coordinates —
//! and a corpus row at its natural coordinates differs from S1 on all three
//! columns, grading none of them. S4 is therefore minted by the real corpus
//! writers and then RELOCATED onto S1's coordinates by direct SQL: the only
//! construction that isolates `scope_kind`. What it grades is that the
//! predicate is keyed on the STORED column, not that production can produce
//! the row.
//!
//! Raw verification reads go through a SECOND real libsql connection on the same
//! file and use `count(node_id)`, never `count(*)` (DL-192 misplan hazard).

use std::num::NonZeroU32;

use hylla_model::{
    ArtifactRef, ChangeSet, HashHex, Locator, Node, NodeCore, NodeId, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow, corpus_concept_namespace,
};
use hylla_storage::{
    EmbeddingOutcome, EmbeddingWrite, PromoteWorking, VectorIndex, WorkingClose, WorkingSetOp,
};
use hylla_storage_libsql::LibsqlStorage;

const DIM: usize = 8;
const REGION_A: &str = "ef46db3751d8e999";
const ARTIFACT_KIND: &str = "artifact";
const CORPUS_KIND: &str = "corpus";

/// The three columns every `nodes` / `node_embeddings` row is keyed by, and the
/// three the sweep binds. Carried as one value so a verification read can never
/// silently drop the axis it was written to grade.
#[derive(Clone, Copy)]
struct ScopeCols<'a> {
    kind: &'a str,
    artifact_id: &'a str,
    branch: &'a str,
}

fn artifact_cols(a: &ArtifactRef) -> ScopeCols<'_> {
    ScopeCols {
        kind: ARTIFACT_KIND,
        artifact_id: a.artifact_id.as_str(),
        branch: a.branch.as_str(),
    }
}

fn probe_vec() -> Vec<f32> {
    let mut v = vec![0.0_f32; DIM];
    v[0] = 1.0;
    v
}

fn located_node(a: &ArtifactRef, segment: &str, snapshot: i64) -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(a).segment(segment).build(),
            scope: Scope::Artifact(a.clone()),
            kind: "code.Function".into(),
            name: segment.into(),
            locator: Some(Locator {
                file_path: String::from("src/lib.rs").into(),
                start_byte: 0,
                end_byte: 10,
                start_line: 1,
                start_col: 0,
                end_line: 1,
                end_col: 10,
                region_hash: HashHex::parse(REGION_A).expect("region hash"),
                file_raw_hash: HashHex::parse("ea797be75ac87c05").expect("raw hash"),
                file_norm_hash: HashHex::parse("eff696b098387009").expect("norm hash"),
            }),
            content: Some(format!("eligible content for {segment}")),
            veracity: None,
            embedding_rejected: false,
        },
        version: SnapshotWindow::open(Snapshot::new(snapshot)),
        enrichment: None,
    }
}

/// The corpus-scoped shape: id under [`corpus_concept_namespace`], no locator.
/// Built by the production constructors so S4's id and columns are the real
/// corpus writer's output up to the deliberate relocation.
fn corpus_node(segment: &str, snapshot: i64) -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(&corpus_concept_namespace())
                .segment(segment)
                .build(),
            scope: Scope::Corpus,
            kind: "concept.Concept".into(),
            name: segment.into(),
            locator: None,
            content: Some(format!("eligible content for {segment}")),
            veracity: None,
            embedding_rejected: false,
        },
        version: SnapshotWindow::open(Snapshot::new(snapshot)),
        enrichment: None,
    }
}

fn changeset(scope: Scope, nodes: Vec<Node>) -> ChangeSet {
    ChangeSet {
        scope,
        evict_file_paths: Vec::new(),
        nodes,
        edges: Vec::new(),
    }
}

fn embedded_write(node: &Node) -> EmbeddingWrite {
    EmbeddingWrite {
        node_id: node.core.id.clone(),
        expected_version_start: node.version.version_start,
        expected_content_fingerprint: node.core.content_fingerprint(),
        outcome: EmbeddingOutcome::Embedded(probe_vec()),
    }
}

async fn second_conn(path: &std::path::Path) -> libsql::Connection {
    libsql::Builder::new_local(path)
        .build()
        .await
        .expect("second libsql handle")
        .connect()
        .expect("second connection")
}

/// `(total rows, OPEN rows)` for one identity in one FULL scope triple.
async fn embedding_rows(path: &std::path::Path, cols: ScopeCols<'_>, id: &NodeId) -> (i64, i64) {
    let conn = second_conn(path).await;
    let mut rows = conn
        .query(
            "SELECT count(node_id), \
             sum(CASE WHEN version_end IS NULL THEN 1 ELSE 0 END) \
             FROM node_embeddings \
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4",
            libsql::params![cols.kind, cols.artifact_id, cols.branch, id.as_str()],
        )
        .await
        .expect("embedding row query");
    let row = rows.next().await.expect("row read").expect("row present");
    (
        row.get::<i64>(0).expect("total"),
        row.get::<Option<i64>>(1).expect("open").unwrap_or(0),
    )
}

/// The stored `version_end` of an identity's single node row — the endpoint the
/// promotion re-stamps forward, and the value the sweep reads its retirement
/// endpoint from.
async fn node_close(path: &std::path::Path, cols: ScopeCols<'_>, id: &NodeId) -> Option<i64> {
    let conn = second_conn(path).await;
    let mut rows = conn
        .query(
            "SELECT version_end FROM nodes \
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4",
            libsql::params![cols.kind, cols.artifact_id, cols.branch, id.as_str()],
        )
        .await
        .expect("node close query");
    let row = rows.next().await.expect("row read").expect("row present");
    row.get::<Option<i64>>(0).expect("version_end")
}

async fn open_node_rows(path: &std::path::Path, cols: ScopeCols<'_>, id: &NodeId) -> i64 {
    let conn = second_conn(path).await;
    let mut rows = conn
        .query(
            "SELECT count(node_id) FROM nodes \
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 \
               AND node_id = ?4 AND version_end IS NULL",
            libsql::params![cols.kind, cols.artifact_id, cols.branch, id.as_str()],
        )
        .await
        .expect("open node count query");
    let row = rows.next().await.expect("row read").expect("row present");
    row.get::<i64>(0).expect("open node count")
}

/// Closes an identity's open node row by direct SQL on a second connection.
///
/// Direct SQL, not `apply`: an `apply` into the bystander's own scope would run
/// the sweep over the row this fixture must preserve, and its verification read
/// would then raise `CasDrift` before the promotion under test ever ran.
async fn seed_orphan_close(
    conn: &libsql::Connection,
    cols: ScopeCols<'_>,
    id: &NodeId,
    close_at: i64,
) {
    let closed = conn
        .execute(
            "UPDATE nodes SET version_end = ?5 \
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 \
               AND node_id = ?4 AND version_end IS NULL",
            libsql::params![
                cols.kind,
                cols.artifact_id,
                cols.branch,
                id.as_str(),
                close_at
            ],
        )
        .await
        .expect("seed the orphan by direct SQL");
    assert_eq!(closed, 1, "an orphan seed must close exactly one node row");
}

/// Asserts a bystander really is an orphan BEFORE the promotion: open embedding,
/// no open node. A bystander that is not an orphan grades nothing, so this is
/// what keeps the fixture able to fail.
async fn assert_seeded_orphan(
    path: &std::path::Path,
    cols: ScopeCols<'_>,
    id: &NodeId,
    label: &str,
) {
    assert_eq!(
        open_node_rows(path, cols, id).await,
        0,
        "{label} seed must leave NO open node row"
    );
    assert_eq!(
        embedding_rows(path, cols, id).await,
        (1, 1),
        "{label} seed must leave exactly one OPEN embedding row"
    );
}

/// The promotion must retire the identity IT closed and nothing else.
///
/// Grades all THREE scope columns, one per bystander, each isolated:
/// - S2 differs on `artifact_id` only — a predicate that lost `artifact_id`
///   retires it.
/// - S3 differs on `branch` only (same artifact, a second line of development,
///   DL-257) — a predicate that lost `branch` retires it.
/// - S4 differs on `scope_kind` only — a predicate that lost `scope_kind`
///   retires it.
///
/// Plus (a) a wrong, stale or working-band triple leaves the S1 orphan alive,
/// and (b) a scope-free predicate reaches every bystander at once.
#[tokio::test]
async fn promote_sweep_retires_only_the_promoted_scope() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("promote-sweep-scope.sqlite3");
    let storage = LibsqlStorage::open_local(&path).await.expect("open_local");
    storage
        .configure_embedding_dim(NonZeroU32::new(DIM as u32).expect("dim"))
        .expect("configure dim");
    storage.ensure_schema().await.expect("ensure_schema");

    let committed2 = Snapshot::committed(2).expect("committed(2)");
    let committed3 = Snapshot::committed(3).expect("committed(3)");

    // S1 — the promotion scope.
    let s1 = ArtifactRef::new("github.com/hylla-io/sweep-scope-a", "main").expect("artifact a");
    let s1_scope = Scope::Artifact(s1.clone());
    let s1_cols = artifact_cols(&s1);
    let s1_node = located_node(&s1, "doomed", committed2.value());
    storage
        .apply(changeset(s1_scope.clone(), vec![s1_node.clone()]))
        .await
        .expect("apply S1 node");
    storage
        .apply_embedding_outcomes(&s1_scope, vec![embedded_write(&s1_node)])
        .await
        .expect("apply S1 embedding");

    // S2 — ARTIFACT AXIS: a different `artifact_id`, same branch, same kind.
    let s2 = ArtifactRef::new("github.com/hylla-io/sweep-scope-b", "main").expect("artifact b");
    let s2_scope = Scope::Artifact(s2.clone());
    let s2_cols = artifact_cols(&s2);
    let s2_node = located_node(&s2, "bystander", committed2.value());
    storage
        .apply(changeset(s2_scope.clone(), vec![s2_node.clone()]))
        .await
        .expect("apply S2 node");
    storage
        .apply_embedding_outcomes(&s2_scope, vec![embedded_write(&s2_node)])
        .await
        .expect("apply S2 embedding");

    // S3 — BRANCH AXIS: S1's OWN artifact on a second branch, same kind.
    let s3 =
        ArtifactRef::new("github.com/hylla-io/sweep-scope-a", "draft").expect("artifact a@draft");
    let s3_scope = Scope::Artifact(s3.clone());
    let s3_cols = artifact_cols(&s3);
    let s3_node = located_node(&s3, "bystander", committed2.value());
    storage
        .apply(changeset(s3_scope.clone(), vec![s3_node.clone()]))
        .await
        .expect("apply S3 node");
    storage
        .apply_embedding_outcomes(&s3_scope, vec![embedded_write(&s3_node)])
        .await
        .expect("apply S3 embedding");

    // S4 — SCOPE_KIND AXIS: minted by the real corpus writers, then relocated
    // onto S1's `artifact_id`/`branch` so `scope_kind` is the ONLY difference.
    let s4_node = corpus_node("sweep-scope-bystander", committed2.value());
    storage
        .apply(changeset(Scope::Corpus, vec![s4_node.clone()]))
        .await
        .expect("apply S4 node");
    storage
        .apply_embedding_outcomes(&Scope::Corpus, vec![embedded_write(&s4_node)])
        .await
        .expect("apply S4 embedding");
    let s4_cols = ScopeCols {
        kind: CORPUS_KIND,
        artifact_id: s1.artifact_id.as_str(),
        branch: s1.branch.as_str(),
    };

    {
        let conn = second_conn(&path).await;
        seed_orphan_close(&conn, s2_cols, &s2_node.core.id, committed3.value()).await;
        seed_orphan_close(&conn, s3_cols, &s3_node.core.id, committed3.value()).await;

        let born = ScopeCols {
            kind: CORPUS_KIND,
            artifact_id: "",
            branch: "",
        };
        seed_orphan_close(&conn, born, &s4_node.core.id, committed3.value()).await;
        for table in ["nodes", "node_embeddings"] {
            let moved = conn
                .execute(
                    &format!(
                        "UPDATE {table} SET artifact_id = ?1, branch = ?2 \
                         WHERE scope_kind = ?3 AND artifact_id = '' AND branch = '' \
                           AND node_id = ?4"
                    ),
                    libsql::params![
                        s4_cols.artifact_id,
                        s4_cols.branch,
                        CORPUS_KIND,
                        s4_node.core.id.as_str()
                    ],
                )
                .await
                .expect("relocate the S4 orphan onto S1's coordinates");
            assert_eq!(moved, 1, "S4 relocation must move exactly one {table} row");
        }
    }

    assert_seeded_orphan(&path, s2_cols, &s2_node.core.id, "S2").await;
    assert_seeded_orphan(&path, s3_cols, &s3_node.core.id, "S3").await;
    assert_seeded_orphan(&path, s4_cols, &s4_node.core.id, "S4").await;

    // S1's GDD session deletes the node, then commits.
    storage
        .advance_working_set(vec![WorkingSetOp::Close(WorkingClose {
            scope: s1_scope.clone(),
            id: s1_node.core.id.clone(),
            expected_snapshot: committed2,
            expected_region_hash: HashHex::parse(REGION_A).expect("region hash"),
        })])
        .await
        .expect("S1 working close");
    let promote = storage
        .promote_working(PromoteWorking {
            artifact: s1.clone(),
            band: 2,
            version: None,
            label: None,
            git_hash: Some("deadbeef".into()),
        })
        .await;

    // Read committed state BEFORE unwrapping: a promotion that errored still
    // owes every bystander an observation, and unwrapping first would abort the
    // test before any assertion is reached.
    let s1_embeddings = embedding_rows(&path, s1_cols, &s1_node.core.id).await;
    let s2_embeddings = embedding_rows(&path, s2_cols, &s2_node.core.id).await;
    let s3_embeddings = embedding_rows(&path, s3_cols, &s3_node.core.id).await;
    let s4_embeddings = embedding_rows(&path, s4_cols, &s4_node.core.id).await;
    // S1's node close is diagnostic, not an assertion: paired with a deliberate
    // mid-promotion error it distinguishes a promotion that rolled back whole
    // (close still the working value) from one that committed its node legs
    // while the retirement escaped the transaction (close at committed(3)).
    let s1_close = node_close(&path, s1_cols, &s1_node.core.id).await;
    eprintln!(
        "promote={:?} s1_node_close={s1_close:?} s1_embeddings={s1_embeddings:?} \
         s2_embeddings={s2_embeddings:?} s3_embeddings={s3_embeddings:?} \
         s4_embeddings={s4_embeddings:?}",
        promote.as_ref().map(|r| r.committed_snapshot)
    );

    assert_eq!(
        s1_embeddings.1, 0,
        "the promoted scope's deleted identity must have ZERO open embedding rows"
    );
    assert_eq!(
        s2_embeddings,
        (1, 1),
        "ARTIFACT AXIS: the orphan in another artifact must be untouched"
    );
    assert_eq!(
        s3_embeddings,
        (1, 1),
        "BRANCH AXIS: the orphan on another branch of the SAME artifact must be untouched"
    );
    assert_eq!(
        s4_embeddings,
        (1, 1),
        "SCOPE_KIND AXIS: the orphan at another scope_kind on the SAME coordinates must be untouched"
    );
    promote.expect("promote_working");
}
