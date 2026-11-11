//! Grades the SCOPE TRIPLE `promote_working` hands the orphan-embedding sweep.
//!
//! THREE fixtures, each on its own real on-disk database. The first grades the
//! three CALLER-SCOPE gates — the triple the caller hands the sweep. The other
//! two grade the candidate and verification queries' embedding-to-node
//! CORRELATIONS: the comparisons deciding WHICH scope's node window bounds an
//! embedding. No bystander carrying a distinct `node_id` can observe a broken
//! correlation because it binds to no node either way. Both constructions
//! therefore put ONE `node_id` in more than one scope at once.
//!
//! The first fixture: FOUR scopes on ONE database. S1 runs the GDD close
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
//! Raw verification reads go through a SECOND real connection on the same
//! file and use `count(node_id)`, never `count(*)` (DL-192 misplan hazard).

use std::num::NonZeroU32;

use hylla_model::{
    ArtifactRef, ChangeSet, HashHex, Locator, Node, NodeCore, NodeId, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow, corpus_concept_namespace,
};
use hylla_storage::{
    EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite, PromoteWorking, VectorIndex, WorkingClose,
    WorkingSetOp,
};
use hylla_storage_sqlite::SqliteStorage;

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
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(Snapshot::new(snapshot)),
        axes: hylla_test_support::fixtures::fixture_axes(),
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
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(Snapshot::new(snapshot)),
        axes: hylla_test_support::fixtures::fixture_axes(),
        enrichment: None,
    }
}

fn changeset(scope: Scope, nodes: Vec<Node>) -> ChangeSet {
    ChangeSet {
        position: hylla_test_support::fixtures::fixture_position(),
        scope,
        evict_file_paths: Vec::new(),
        nodes,
        edges: Vec::new(),
    }
}

fn embedded_write(node: &Node) -> EmbeddingWrite {
    EmbeddingWrite {
        node_id: node.core.id.clone(),
        facet: EmbeddingFacet::Content,
        expected_version_start: node.version.version_start,
        expected_content_fingerprint: node.core.content_fingerprint(),
        outcome: EmbeddingOutcome::Embedded(probe_vec()),
    }
}

async fn second_conn(path: &std::path::Path) -> rusqlite::Connection {
    rusqlite::Connection::open(path).expect("second connection")
}

/// How many rows a direct-SQL write changed, counted from the rows its
/// `RETURNING` clause hands back rather than from the connection's counter.
fn rows_written(conn: &rusqlite::Connection, sql: &str, params: impl rusqlite::Params) -> usize {
    let mut stmt = conn.prepare(sql).expect("direct write");
    stmt.query_map(params, |_| Ok(()))
        .expect("direct write runs")
        .map(|row| row.expect("written row"))
        .count()
}

/// `(total rows, OPEN rows)` for one identity in one FULL scope triple.
async fn embedding_rows(path: &std::path::Path, cols: ScopeCols<'_>, id: &NodeId) -> (i64, i64) {
    second_conn(path)
        .await
        .query_row(
            "SELECT count(node_id), \
             sum(CASE WHEN version_end IS NULL THEN 1 ELSE 0 END) \
             FROM node_embeddings \
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4",
            (cols.kind, cols.artifact_id, cols.branch, id.as_str()),
            |row| Ok((row.get(0)?, row.get::<_, Option<i64>>(1)?.unwrap_or(0))),
        )
        .expect("embedding rows")
}

/// The stored `version_end` of an identity's single node row — the endpoint the
/// promotion re-stamps forward, and the value the sweep reads its retirement
/// endpoint from.
async fn node_close(path: &std::path::Path, cols: ScopeCols<'_>, id: &NodeId) -> Option<i64> {
    second_conn(path)
        .await
        .query_row(
            "SELECT version_end FROM nodes \
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4",
            (cols.kind, cols.artifact_id, cols.branch, id.as_str()),
            |row| row.get(0),
        )
        .expect("version_end")
}

async fn open_node_rows(path: &std::path::Path, cols: ScopeCols<'_>, id: &NodeId) -> i64 {
    second_conn(path)
        .await
        .query_row(
            "SELECT count(node_id) FROM nodes \
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 \
               AND node_id = ?4 AND version_end IS NULL",
            (cols.kind, cols.artifact_id, cols.branch, id.as_str()),
            |row| row.get(0),
        )
        .expect("open node count")
}

/// Moves one open `nodes` row onto a different scope triple AND identity by
/// direct SQL on a second connection.
///
/// The ONLY route to one `node_id` living in two scopes: `NodeIdBuilder` roots
/// every id at `<artifact_id>@<branch>`, so no production writer can mint the
/// same id under two triples. The sweep correlates on the STORED columns, so
/// what a relocated twin grades is that the correlation reads them — the same
/// warrant S4 carries.
async fn relocate_node(
    conn: &rusqlite::Connection,
    from: ScopeCols<'_>,
    from_id: &NodeId,
    to: ScopeCols<'_>,
    to_id: &NodeId,
) {
    let moved = rows_written(
        conn,
        "UPDATE nodes SET scope_kind = ?5, artifact_id = ?6, branch = ?7, node_id = ?8 \
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4 \
             RETURNING 1",
        (
            from.kind,
            from.artifact_id,
            from.branch,
            from_id.as_str(),
            to.kind,
            to.artifact_id,
            to.branch,
            to_id.as_str(),
        ),
    );
    assert_eq!(moved, 1, "a twin relocation must move exactly one node row");
}

/// Closes an identity's open node row by direct SQL on a second connection.
///
/// Direct SQL, not `apply`: an `apply` into the bystander's own scope would run
/// the sweep over the row this fixture must preserve, and its verification read
/// would then raise `CasDrift` before the promotion under test ever ran.
async fn seed_orphan_close(
    conn: &rusqlite::Connection,
    cols: ScopeCols<'_>,
    id: &NodeId,
    close_at: i64,
) {
    let closed = rows_written(
        conn,
        "UPDATE nodes SET version_end = ?5 \
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 \
               AND node_id = ?4 AND version_end IS NULL \
             RETURNING 1",
        (
            cols.kind,
            cols.artifact_id,
            cols.branch,
            id.as_str(),
            close_at,
        ),
    );
    assert_eq!(closed, 1, "an orphan seed must close exactly one node row");
}

/// Closes an embedding before a sweep so a trigger can reopen it only AFTER the
/// candidate read has materialised. This creates a survivor that only the
/// verification read can observe.
async fn seed_embedding_close(
    conn: &rusqlite::Connection,
    cols: ScopeCols<'_>,
    id: &NodeId,
    close_at: i64,
) {
    let closed = rows_written(
        conn,
        "UPDATE node_embeddings SET version_end = ?5 \
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 \
               AND node_id = ?4 AND version_end IS NULL \
             RETURNING 1",
        (
            cols.kind,
            cols.artifact_id,
            cols.branch,
            id.as_str(),
            close_at,
        ),
    );
    assert_eq!(
        closed, 1,
        "a closed-embedding seed must close exactly one row"
    );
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
    let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
        .await
        .expect("open_local");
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
            let moved = rows_written(
                &conn,
                &format!(
                    "UPDATE {table} SET artifact_id = ?1, branch = ?2 \
                         WHERE scope_kind = ?3 AND artifact_id = '' AND branch = '' \
                           AND node_id = ?4 \
                         RETURNING 1"
                ),
                (
                    s4_cols.artifact_id,
                    s4_cols.branch,
                    CORPUS_KIND,
                    s4_node.core.id.as_str(),
                ),
            );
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
            position: hylla_test_support::fixtures::fixture_publication_position(),
            artifact: s1.clone(),
            band: 2,
            version: None,
            label: None,
            git_hash: Some("deadbeef".into()),
            source_git_hash: None,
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

/// The sweep must bound each embedding by a node window in the EMBEDDING'S OWN
/// scope — the candidate query's correlation, not the caller's triple.
///
/// ONE identity `T` holds an open `nodes` row in FOUR triples at once: the
/// promoted scope plus three twins differing from it on exactly ONE column each
/// (`artifact_id`, `branch`, `scope_kind`). The promoted scope's GDD session
/// deletes `T`, so at HEAD its own window is the only closed one.
///
/// WHY THE TWINS DISCRIMINATE AND A DISTINCT-ID BYSTANDER CANNOT. The
/// correlation decides which node window bounds `T`'s embedding. Losing a column
/// from it widens the match from `T`'s own window to that window PLUS the twin
/// sharing every remaining column, so the one open embedding row lies inside two
/// node windows and the sweep refuses the whole promotion rather than classify it
/// both live and retired. A bystander with an id no other scope carries widens
/// the match from one row to one row and changes nothing observable.
///
/// Twin windows stay OPEN so the widened match is a SECOND match rather than a
/// replacement, and the twins carry no embedding of their own so the candidate
/// set is unchanged and the refusal can only come from the correlation.
#[tokio::test]
async fn promote_sweep_bounds_each_embedding_by_its_own_scope_node() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("promote-sweep-correlation.sqlite3");
    let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
        .await
        .expect("open_local");
    storage
        .configure_embedding_dim(NonZeroU32::new(DIM as u32).expect("dim"))
        .expect("configure dim");
    storage.ensure_schema().await.expect("ensure_schema");

    let committed2 = Snapshot::committed(2).expect("committed(2)");

    // The promoted scope, holding the identity under test.
    let s1 = ArtifactRef::new("github.com/hylla-io/sweep-correlate-a", "main").expect("artifact a");
    let s1_scope = Scope::Artifact(s1.clone());
    let s1_cols = artifact_cols(&s1);
    let target = located_node(&s1, "twin", committed2.value());
    let target_id = target.core.id.clone();
    storage
        .apply(changeset(s1_scope.clone(), vec![target.clone()]))
        .await
        .expect("apply the target node");
    storage
        .apply_embedding_outcomes(&s1_scope, vec![embedded_write(&target)])
        .await
        .expect("apply the target embedding");

    // ARTIFACT-AXIS twin: another artifact, same branch, same kind.
    let t2 = ArtifactRef::new("github.com/hylla-io/sweep-correlate-b", "main").expect("artifact b");
    let t2_cols = artifact_cols(&t2);
    let t2_src = located_node(&t2, "twin-source", committed2.value());
    storage
        .apply(changeset(Scope::Artifact(t2.clone()), vec![t2_src.clone()]))
        .await
        .expect("apply the artifact-axis twin");

    // BRANCH-AXIS twin: the SAME artifact on a second line of development.
    let t3 = ArtifactRef::new("github.com/hylla-io/sweep-correlate-a", "draft")
        .expect("artifact a@draft");
    let t3_cols = artifact_cols(&t3);
    let t3_src = located_node(&t3, "twin-source", committed2.value());
    storage
        .apply(changeset(Scope::Artifact(t3.clone()), vec![t3_src.clone()]))
        .await
        .expect("apply the branch-axis twin");

    // SCOPE_KIND-AXIS twin: minted by the real corpus writers, then relocated
    // onto the promoted scope's coordinates so `scope_kind` alone differs.
    let t4_src = corpus_node("sweep-correlate-twin", committed2.value());
    storage
        .apply(changeset(Scope::Corpus, vec![t4_src.clone()]))
        .await
        .expect("apply the scope_kind-axis twin");
    let t4_cols = ScopeCols {
        kind: CORPUS_KIND,
        artifact_id: s1.artifact_id.as_str(),
        branch: s1.branch.as_str(),
    };
    let t4_born = ScopeCols {
        kind: CORPUS_KIND,
        artifact_id: "",
        branch: "",
    };

    {
        let conn = second_conn(&path).await;
        relocate_node(&conn, t2_cols, &t2_src.core.id, t2_cols, &target_id).await;
        relocate_node(&conn, t3_cols, &t3_src.core.id, t3_cols, &target_id).await;
        relocate_node(&conn, t4_born, &t4_src.core.id, t4_cols, &target_id).await;
    }

    // The construction, asserted before the promotion: without FOUR open windows
    // on ONE identity the correlation has nothing to get wrong.
    for (cols, label) in [
        (s1_cols, "promoted scope"),
        (t2_cols, "artifact-axis twin"),
        (t3_cols, "branch-axis twin"),
        (t4_cols, "scope_kind-axis twin"),
    ] {
        assert_eq!(
            open_node_rows(&path, cols, &target_id).await,
            1,
            "{label} must hold ONE open node row for the shared identity"
        );
    }
    assert_eq!(
        embedding_rows(&path, s1_cols, &target_id).await,
        (1, 1),
        "the promoted scope must hold exactly one OPEN embedding for the shared identity"
    );

    storage
        .advance_working_set(vec![WorkingSetOp::Close(WorkingClose {
            scope: s1_scope.clone(),
            id: target_id.clone(),
            expected_snapshot: committed2,
            expected_region_hash: HashHex::parse(REGION_A).expect("region hash"),
        })])
        .await
        .expect("working close");
    let promote = storage
        .promote_working(PromoteWorking {
            position: hylla_test_support::fixtures::fixture_publication_position(),
            artifact: s1.clone(),
            band: 2,
            version: None,
            label: None,
            git_hash: Some("deadbeef".into()),
            source_git_hash: None,
        })
        .await;

    // Read committed state BEFORE unwrapping, so a refused promotion still
    // reaches every assertion instead of aborting the test.
    let target_embeddings = embedding_rows(&path, s1_cols, &target_id).await;
    let target_close = node_close(&path, s1_cols, &target_id).await;
    eprintln!(
        "promote={:?} target_node_close={target_close:?} target_embeddings={target_embeddings:?}",
        promote.as_ref().map(|r| r.committed_snapshot)
    );

    assert_eq!(
        target_embeddings,
        (1, 0),
        "the identity's embedding must be bounded by the node window in ITS OWN scope and retire \
         with it, however many other scopes carry that identity"
    );
    for (cols, label) in [
        (t2_cols, "artifact-axis twin"),
        (t3_cols, "branch-axis twin"),
        (t4_cols, "scope_kind-axis twin"),
    ] {
        assert_eq!(
            open_node_rows(&path, cols, &target_id).await,
            1,
            "{label} must still be open: the promotion closes windows in its own scope only"
        );
    }
    promote.expect("promote_working");
}

/// The post-sweep verification must decide whether an embedding has a live node
/// in the EMBEDDING'S OWN scope, not in any scope carrying the same identity.
///
/// ONE identity `V` exists in FOUR scopes: its node and embedding are CLOSED in
/// the promoted scope, while three relocated twin nodes are OPEN in scopes that
/// differ from it on exactly one of `artifact_id`, `branch`, and `scope_kind`.
/// An update trigger reopens `V`'s embedding only after the candidate query has
/// materialised, so the candidate cannot classify it and the independent
/// verification read is the sole observer. Correct correlation finds no open
/// node in `V`'s own scope and refuses the promotion. Losing ANY scope column
/// from that correlation binds the reopened embedding to the matching WRONG
/// scope's open twin and lets the promotion commit. A distinct-id bystander
/// could not discriminate: the widened correlation would still find no node for
/// it.
#[tokio::test]
async fn promote_sweep_verification_uses_the_embeddings_own_scope_node() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir
        .path()
        .join("promote-sweep-verification-correlation.sqlite3");
    let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
        .await
        .expect("open_local");
    storage
        .configure_embedding_dim(NonZeroU32::new(DIM as u32).expect("dim"))
        .expect("configure dim");
    storage.ensure_schema().await.expect("ensure_schema");

    let committed2 = Snapshot::committed(2).expect("committed(2)");
    let working_close = committed2.value() + 1;

    let s1 = ArtifactRef::new("github.com/hylla-io/sweep-verify-a", "main").expect("artifact a");
    let s1_scope = Scope::Artifact(s1.clone());
    let s1_cols = artifact_cols(&s1);
    let target = located_node(&s1, "retirement-trigger", committed2.value());
    let verification_probe = located_node(&s1, "verification-probe", committed2.value());
    storage
        .apply(changeset(
            s1_scope.clone(),
            vec![target.clone(), verification_probe.clone()],
        ))
        .await
        .expect("apply promoted-scope nodes");
    storage
        .apply_embedding_outcomes(
            &s1_scope,
            vec![embedded_write(&target), embedded_write(&verification_probe)],
        )
        .await
        .expect("apply promoted-scope embeddings");

    let s2 = ArtifactRef::new("github.com/hylla-io/sweep-verify-b", "main").expect("artifact b");
    let s2_cols = artifact_cols(&s2);
    let twin_source = located_node(&s2, "verification-probe-source", committed2.value());
    storage
        .apply(changeset(
            Scope::Artifact(s2.clone()),
            vec![twin_source.clone()],
        ))
        .await
        .expect("apply verification twin source");

    let s3 =
        ArtifactRef::new("github.com/hylla-io/sweep-verify-a", "draft").expect("artifact a@draft");
    let s3_cols = artifact_cols(&s3);
    let branch_twin_source =
        located_node(&s3, "verification-branch-probe-source", committed2.value());
    storage
        .apply(changeset(
            Scope::Artifact(s3.clone()),
            vec![branch_twin_source.clone()],
        ))
        .await
        .expect("apply verification branch twin source");

    let scope_kind_twin_source =
        corpus_node("verification-scope-kind-probe-source", committed2.value());
    storage
        .apply(changeset(
            Scope::Corpus,
            vec![scope_kind_twin_source.clone()],
        ))
        .await
        .expect("apply verification scope_kind twin source");
    let s4_cols = ScopeCols {
        kind: CORPUS_KIND,
        artifact_id: s1.artifact_id.as_str(),
        branch: s1.branch.as_str(),
    };
    let s4_born = ScopeCols {
        kind: CORPUS_KIND,
        artifact_id: "",
        branch: "",
    };

    {
        let conn = second_conn(&path).await;
        relocate_node(
            &conn,
            s2_cols,
            &twin_source.core.id,
            s2_cols,
            &verification_probe.core.id,
        )
        .await;
        relocate_node(
            &conn,
            s3_cols,
            &branch_twin_source.core.id,
            s3_cols,
            &verification_probe.core.id,
        )
        .await;
        relocate_node(
            &conn,
            s4_born,
            &scope_kind_twin_source.core.id,
            s4_cols,
            &verification_probe.core.id,
        )
        .await;
        seed_orphan_close(&conn, s1_cols, &verification_probe.core.id, working_close).await;
        seed_embedding_close(&conn, s1_cols, &verification_probe.core.id, working_close).await;

        // The candidate read is fully consumed before its retirement UPDATEs.
        // Reopening a different closed embedding from that UPDATE therefore
        // injects a post-candidate survivor for the verification read alone.
        conn.execute_batch(
            "CREATE TRIGGER reopen_closed_bystander_after_embedding_retirement
             AFTER UPDATE OF version_end ON node_embeddings
             WHEN OLD.version_end IS NULL AND NEW.version_end IS NOT NULL
             BEGIN
               UPDATE node_embeddings SET version_end = NULL
                WHERE scope_kind = OLD.scope_kind
                  AND artifact_id = OLD.artifact_id
                  AND branch = OLD.branch
                  AND node_id != OLD.node_id
                  AND version_end IS NOT NULL;
             END",
        )
        .expect("install post-candidate survivor trigger");
    }

    assert_eq!(
        open_node_rows(&path, s1_cols, &verification_probe.core.id).await,
        0,
        "verification probe must have NO open node in the embedding's own scope"
    );
    for (cols, label) in [
        (s2_cols, "artifact-axis twin"),
        (s3_cols, "branch-axis twin"),
        (s4_cols, "scope_kind-axis twin"),
    ] {
        assert_eq!(
            open_node_rows(&path, cols, &verification_probe.core.id).await,
            1,
            "{label} must hold ONE open node row for the shared identity"
        );
    }
    assert_eq!(
        embedding_rows(&path, s1_cols, &verification_probe.core.id).await,
        (1, 0),
        "verification probe must be closed until the retirement trigger fires"
    );

    storage
        .advance_working_set(vec![WorkingSetOp::Close(WorkingClose {
            scope: s1_scope.clone(),
            id: target.core.id.clone(),
            expected_snapshot: committed2,
            expected_region_hash: HashHex::parse(REGION_A).expect("region hash"),
        })])
        .await
        .expect("working close");
    let promote = storage
        .promote_working(PromoteWorking {
            position: hylla_test_support::fixtures::fixture_publication_position(),
            artifact: s1.clone(),
            band: 2,
            version: None,
            label: None,
            git_hash: Some("deadbeef".into()),
            source_git_hash: None,
        })
        .await;

    let target_embeddings = embedding_rows(&path, s1_cols, &target.core.id).await;
    let verification_embeddings = embedding_rows(&path, s1_cols, &verification_probe.core.id).await;
    eprintln!(
        "promote={promote:?} target_embeddings={target_embeddings:?} \
         verification_embeddings={verification_embeddings:?}"
    );

    assert!(
        promote.is_err(),
        "VERIFICATION CORRELATION: an embedding reopened after candidate classification must be \
         refused even when the same node_id has an open node in another scope"
    );
    assert_eq!(
        target_embeddings,
        (1, 1),
        "verification refusal must roll back the target retirement"
    );
    assert_eq!(
        verification_embeddings,
        (1, 0),
        "verification refusal must roll back the trigger's embedding reopen"
    );
}
