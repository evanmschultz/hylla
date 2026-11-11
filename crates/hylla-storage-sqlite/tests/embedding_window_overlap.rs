//! ROUTE-RANGING oracle for the `node_embeddings` non-overlap property.
//!
//! Nothing in the schema forbids overlapping windows: the primary key includes
//! `version_start`, so two rows for one identity at different starts are legal
//! storage, and the table's only CHECKs are on the facet and the vector's
//! width. The property is produced by writers — a close paired
//! with an open inside one `IMMEDIATE` transaction, anchored to the node's open
//! window start — so a route added by someone who has not read those writers can
//! break it with nothing structural to catch them.
//!
//! What this file supplies is the check that route would have to survive. The
//! oracle is stated over the WHOLE table, grouped by identity and compared
//! PAIRWISE, so it is quantified rather than sampled: no fixture id is named in
//! it, and every identity carrying two or more windows is compared whether or
//! not a fixture named it. An identity a route leaves with ONE window has no
//! pair to compare, and is covered instead by the enumerated row count and the
//! malformed-endpoint check. An identity a route leaves with NO row is covered
//! by the row count alone: a check that reads stored rows sees no absence.
//! Each test LABELS the route it is about when it hands its database to that
//! one oracle; several tests seed through a different route first, so the label
//! rather than the setup is what says which writer a failure belongs to.
//!
//! WHY PAIRWISE OVER THE WHOLE TABLE, NOT A HEAD CHECK: the hazard is a closed
//! window and a later window sharing snapshots, which a "one open row per
//! identity" check cannot see. A stored endpoint below zero, or below its own
//! row's start, terminates nothing: the production reads that decide which
//! `node_embeddings` row is LIVE spell open as `version_end IS NULL`, so such a
//! row is invisible at HEAD rather than retired at a real snapshot. The oracle
//! therefore refuses to terminate a window on one and flags it directly —
//! terminating on it would let corruption present as disjointness.
//!
//! WHAT THIS FILE DOES NOT COVER, stated so the gap is not mistaken for
//! coverage: the oracle observes STATES a route leaves behind, never the
//! interleavings a route could produce under a scheduler it was not driven with.
//! It carries no concurrency stress and no crash injection, and it cannot
//! observe a route that does not exist yet. Three narrower gaps are RULED rather
//! than closed: the two-handle test drives ONE ordering, the close committing
//! before the stale embedding write and never after it; both candidate tests
//! retire the prior generation through `evict_file_paths`, leaving a candidate
//! that retires it by a plain same-identity upsert undriven; and promotion is
//! driven with a single working CLOSE, leaving a promoted EDIT that opens a
//! successor row undriven. Verification reads enumerate ordered rows through a
//! real SQLite connection; no `count(*)` and no bare `SELECT 1` existence probe
//! is used as evidence about this table (DL-192 misplan hazard).

use std::num::NonZeroU32;

use hylla_model::{
    ArtifactRef, ChangeSet, HashHex, Locator, Node, NodeCore, NodeIdBuilder, Scope, Snapshot,
    SnapshotWindow,
};
use hylla_storage::{
    CasDriftCause, EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite,
    INGEST_RECEIPT_PAYLOAD_VERSION, IngestCandidateApply, IngestDigest, IngestFinalize,
    PromoteWorking, StorageError, VectorIndex, WorkingClose, WorkingSetOp,
};
use hylla_storage_sqlite::{SqliteError, SqliteStorage};

const DIM: usize = 8;
const REGION_A: &str = "ef46db3751d8e999";
const FILE_PATH: &str = "src/lib.rs";

fn probe_vec() -> Vec<f32> {
    let mut v = vec![0.0_f32; DIM];
    v[0] = 1.0;
    v
}

fn located_node(a: &ArtifactRef, segment: &str, snapshot: Snapshot) -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(a).segment(segment).build(),
            scope: Scope::Artifact(a.clone()),
            kind: "code.Function".into(),
            name: segment.into(),
            locator: Some(Locator {
                file_path: String::from(FILE_PATH).into(),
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
        version: SnapshotWindow::open(snapshot),
        axes: hylla_test_support::fixtures::fixture_axes(),
        enrichment: None,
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

fn changeset(scope: Scope, nodes: Vec<Node>) -> ChangeSet {
    ChangeSet {
        position: hylla_test_support::fixtures::fixture_position(),
        scope,
        evict_file_paths: Vec::new(),
        nodes,
        edges: Vec::new(),
    }
}

/// A 64-character lowercase-hex token, the only shape [`IngestDigest`] accepts.
fn digest(seed: char) -> IngestDigest {
    IngestDigest::new(std::iter::repeat_n(seed, 64).collect::<String>()).expect("hex digest")
}

async fn open_store(path: &std::path::Path) -> SqliteStorage {
    let storage = SqliteStorage::open_local(path, hylla_model::GraphRole::Corpus, None)
        .await
        .expect("open_local");
    storage
        .configure_embedding_dim(NonZeroU32::new(DIM as u32).expect("dim"))
        .expect("configure dim");
    storage.ensure_schema().await.expect("ensure_schema");
    storage
}

async fn second_conn(path: &std::path::Path) -> rusqlite::Connection {
    rusqlite::Connection::open(path).expect("second connection")
}

/// A stored unit vector at this file's width: each component's little-endian
/// `f32` bytes, which is the form the adapter itself writes.
fn stored_unit_vector() -> Vec<u8> {
    let mut components = [0.0_f32; DIM];
    components[0] = 1.0;
    components
        .iter()
        .flat_map(|component| component.to_le_bytes())
        .collect()
}

/// Drives one candidate application at the artifact's current mutation epoch.
///
/// The epoch is read rather than assumed: candidate application refuses a stale
/// one, and a hardcoded zero would make every fixture past the first a refusal
/// this file could mistake for the property holding.
async fn apply_candidate(
    storage: &SqliteStorage,
    artifact: &ArtifactRef,
    fixture: CandidateFixture,
) -> Result<(), SqliteError> {
    let epoch = storage
        .artifact_mutation_epoch(artifact)
        .await
        .expect("mutation epoch");
    let position_request = hylla_storage::IngestPositionRequest {
        scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
        release: None,
        git: hylla_storage::IngestGit::Gitless,
    };
    let position = storage
        .ingest_producer_state(artifact)
        .await?
        .resolve(&position_request)
        .map_err(SqliteError::from)?
        .position;
    let mut nodes = fixture.nodes;
    for node in &mut nodes {
        node.axes = hylla_model::AxisWindows::open(position).map_err(SqliteError::from)?;
    }
    storage
        .apply_ingest_candidate(IngestCandidateApply {
            position_request,
            artifact: artifact.clone(),
            expected_base: fixture.expected_base,
            expected_mutation_epoch: epoch,
            candidate: fixture.candidate,
            publication_mapping: None,
            request_digest: fixture.request_digest,
            write_digest: digest('f'),
            changes: ChangeSet {
                position,
                scope: Scope::Artifact(artifact.clone()),
                evict_file_paths: fixture
                    .evict_file_paths
                    .into_iter()
                    .map(Into::into)
                    .collect(),
                nodes,
                edges: Vec::new(),
            },
            retained_summary_invalidations: Vec::new(),
            embeddings: fixture.embeddings,
            payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
            receipt_seed: vec![1, 2, 3],
        })
        .await
        .map(|_| ())
}

/// The per-fixture half of one candidate application.
///
/// Carried as one value because the epoch and artifact are read rather than
/// chosen, and separating what a fixture DECIDES from what the route resolves
/// keeps a caller from pinning an epoch it should not know.
struct CandidateFixture {
    expected_base: Option<Snapshot>,
    candidate: Snapshot,
    evict_file_paths: Vec<String>,
    nodes: Vec<Node>,
    embeddings: Vec<EmbeddingWrite>,
    request_digest: IngestDigest,
}

/// Seeds a first committed generation THROUGH the ingest routes, so the
/// published artifact head matches committed state.
///
/// A plain `apply` writes committed rows without publishing a head, and a later
/// candidate refuses that combination as unpublished-state drift — so the seed
/// has to publish, or the route under test never runs.
async fn seed_published_generation(
    storage: &SqliteStorage,
    artifact: &ArtifactRef,
    node: &Node,
    at: Snapshot,
    request_digest: IngestDigest,
) {
    apply_candidate(
        storage,
        artifact,
        CandidateFixture {
            expected_base: None,
            candidate: at,
            evict_file_paths: Vec::new(),
            nodes: vec![node.clone()],
            embeddings: vec![embedded_write(node)],
            request_digest: request_digest.clone(),
        },
    )
    .await
    .expect("seed candidate application");
    storage
        .finalize_ingest_candidate(IngestFinalize {
            artifact: artifact.clone(),
            candidate: at,
            publication_mapping: None,
            request_digest,
            payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
            result_receipt: vec![7, 8, 9],
            split_label: None,
            structural_only: false,
        })
        .await
        .expect("publish the seed candidate");
}

/// One stored `node_embeddings` row, keyed by its full identity so the pairwise
/// comparison groups by the SAME key the writers key on.
#[derive(Debug, Clone, PartialEq, Eq)]
struct StoredWindow {
    identity: (String, String, String, String, String),
    start: i64,
    end: Option<i64>,
}

impl StoredWindow {
    /// True when the stored endpoint cannot terminate this row's window:
    /// negative, or below the row's own start. Both are corruption rather than
    /// a terminated window, and they are one predicate because they are one
    /// hazard — an endpoint the live-row reads cannot see.
    fn malformed(&self) -> bool {
        self.end
            .is_some_and(|value| value < 0 || value < self.start)
    }

    /// The endpoint the comparison uses. A malformed endpoint terminates
    /// nothing, so the row keeps covering every later snapshot and a sibling
    /// above it reads as the overlap it is.
    fn terminator(&self) -> i64 {
        if self.malformed() {
            i64::MAX
        } else {
            self.end.unwrap_or(i64::MAX)
        }
    }
}

/// Every `node_embeddings` row, enumerated in identity-then-start order through
/// a second real connection.
///
/// Enumeration rather than an aggregate, so every row the oracle judges is a
/// row it read.
async fn stored_windows(path: &std::path::Path) -> Vec<StoredWindow> {
    let conn = second_conn(path).await;
    let mut stmt = conn
        .prepare(
            "SELECT scope_kind, artifact_id, branch, node_id, version_start, version_end, facet \
             FROM node_embeddings \
             ORDER BY scope_kind, artifact_id, branch, node_id, facet, version_start",
        )
        .expect("enumerate embedding windows");
    stmt.query_map([], |row| {
        Ok(StoredWindow {
            identity: (
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(6)?,
            ),
            start: row.get(4)?,
            end: row.get(5)?,
        })
    })
    .expect("embedding window rows")
    .collect::<Result<Vec<_>, _>>()
    .expect("row read")
}

/// THE ORACLE: no two windows sharing an identity may share a snapshot.
///
/// Ranges over every identity present and every PAIR within it, so a route
/// leaving an overlap on an identity no fixture named is still caught.
/// `expected_rows` is a positive control on the oracle itself: over an empty
/// table the pairwise check passes vacuously, so a route that silently wrote
/// nothing would otherwise read as a clean run.
///
/// Returns how many same-identity PAIRS it actually compared, so a caller on a
/// route that could leave one row per identity can assert the comparison was
/// non-empty instead of inheriting a vacuous pass.
async fn assert_windows_disjoint(
    path: &std::path::Path,
    route: &str,
    expected_rows: usize,
) -> usize {
    let windows = stored_windows(path).await;

    // A malformed endpoint is reported FIRST and the row count LAST. Where a
    // sibling shares the identity, a malformed row terminates nothing and so
    // reads as an overlap too; asserting the overlap ahead of it would name
    // that derived symptom while the row's own property went unnamed. Where the
    // row is alone under its identity the pairwise loop never inspects it, so
    // this assert is the only one naming its property — the row count sees the
    // row's presence and nothing about its endpoint. A coarse count asserted
    // first
    // fails on any shape change and would mask which property broke.
    let malformed: Vec<&StoredWindow> = windows.iter().filter(|w| w.malformed()).collect();
    assert!(
        malformed.is_empty(),
        "{route}: embedding endpoints that terminate nothing: {malformed:?}"
    );

    let mut compared = 0usize;
    let mut overlaps = Vec::new();
    for (index, left) in windows.iter().enumerate() {
        for right in windows.iter().skip(index + 1) {
            if left.identity != right.identity {
                continue;
            }
            compared += 1;
            if left.start < right.terminator() && right.start < left.terminator() {
                overlaps.push((left.clone(), right.clone()));
            }
        }
    }
    assert!(
        overlaps.is_empty(),
        "{route}: overlapping embedding windows for one identity: {overlaps:?}"
    );
    assert_eq!(
        windows.len(),
        expected_rows,
        "{route}: expected {expected_rows} embedding rows, enumerated {windows:?}"
    );
    compared
}

/// POSITIVE CONTROL ON THE MALFORMED GUARD. Without it a predicate answering a
/// constant false would redden nothing here, and the guard would be unlocked
/// from its own oracle: the routes below all leave well-formed endpoints, so
/// they cannot distinguish a firing check from an absent one.
///
/// The shape is seeded through this test's OWN connection, because the writers
/// this file drives refuse it before it reaches the table: `is_sound_snapshot`
/// screens a negative or working-band endpoint, and the retirement arms answer
/// a typed `CasDrift` on one. WHAT THIS THEREFORE GRADES IS THE ORACLE, NOT A
/// WRITER: it says the guard reads the stored endpoint and names the row it
/// rejects, and it says nothing about whether a production route can mint one.
///
/// Two rows, one per disjunct, so neither half rides on the other: an endpoint
/// below zero yet above its own negative start, and a non-negative endpoint
/// below its start.
#[tokio::test]
async fn a_malformed_endpoint_fires_the_guard_and_is_named_by_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("malformed.sqlite3");
    let _storage = open_store(&path).await;

    {
        let conn = second_conn(&path).await;
        let below_zero = (-9_i64, -4_i64);
        let below_start = (Snapshot::committed(2).expect("committed(2)").value(), 0_i64);
        for (node_id, (start, end)) in [
            ("endpoint/below-zero", below_zero),
            ("endpoint/below-start", below_start),
        ] {
            conn.execute(
                "INSERT INTO node_embeddings \
                 (scope_kind, artifact_id, branch, node_id, facet, embedding, version_start, \
                  version_end) \
                 VALUES ('artifact', 'github.com/hylla-io/overlap-malformed', 'main', ?1, \
                         'content', ?4, ?2, ?3)",
                rusqlite::params![node_id, start, end, stored_unit_vector()],
            )
            .expect("seed an endpoint that terminates nothing");
        }
    }

    // The oracle panics, so it is driven on a task and the panic payload read
    // back: a `#[should_panic]` test would grade the whole body rather than the
    // one assert, and would pass on a panic raised anywhere else in it.
    let probe = path.clone();
    let fired = tokio::spawn(async move {
        assert_windows_disjoint(&probe, "malformed control", 2).await;
    })
    .await
    .expect_err("an endpoint that terminates nothing must reach the guard");
    let payload = fired.into_panic();
    let message = payload
        .downcast_ref::<String>()
        .expect("a formatted assert panics with a String")
        .clone();
    assert!(
        message.contains("endpoint/below-zero") && message.contains("endpoint/below-start"),
        "the guard must name each offending identity: {message}"
    );
}

/// MIGRATION. A pre-WG6 table carries no window columns; the rebuild backfills
/// each legacy identity into the committed band. The route's own primary key
/// cannot express the hazard, so the check has to be made downstream of it.
///
/// This route can leave at most ONE window per identity, and the guarantee is
/// PRODUCTION's rather than this fixture's: `migrate_embeddings_version_columns`
/// counts duplicate identities inside its own write transaction and refuses
/// with `VectorMigrationBackfillConflict` rather than collapse two rows onto one
/// backfill snapshot. The identity-only primary key seeded below forbids the
/// same shape, but that is the fixture's schema and would say nothing about a
/// drifted table this route may also meet. So the oracle's pairwise loop
/// compares ZERO pairs here — asserted below, not left to this sentence — and
/// what covers the backfill is the enumerated row count, the all-open assertion
/// and the malformed-endpoint check. A same-identity pair on
/// a migrated database needs a second writer, which
/// [`a_stale_open_head_is_closed_and_its_successor_opens_abutting`] drives.
#[tokio::test]
async fn migration_leaves_disjoint_embedding_windows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("migration.sqlite3");

    {
        let conn = second_conn(&path).await;
        conn.execute_batch(
            "CREATE TABLE node_embeddings (
                 scope_kind TEXT NOT NULL,
                 artifact_id TEXT NOT NULL,
                 branch TEXT NOT NULL,
                 node_id TEXT NOT NULL,
                 embedding BLOB NOT NULL
                     CHECK (typeof(embedding) = 'blob' AND length(embedding) = 4 * 8),
                 PRIMARY KEY (scope_kind, artifact_id, branch, node_id)
             )",
        )
        .expect("seed a clean pre-WG6 table");
        for node_id in ["legacy/one", "legacy/two"] {
            conn.execute(
                "INSERT INTO node_embeddings VALUES \
                 ('artifact', 'github.com/hylla-io/overlap-migration', 'main', ?1, ?2)",
                rusqlite::params![node_id, stored_unit_vector()],
            )
            .expect("seed a legacy embedding");
        }
    }

    let _storage = open_store(&path).await;

    let windows = stored_windows(&path).await;
    assert!(
        windows.iter().all(|window| window.end.is_none()),
        "the rebuild opens each legacy identity at HEAD: {windows:?}"
    );
    let compared = assert_windows_disjoint(&path, "migration", 2).await;
    assert_eq!(
        compared, 0,
        "the backfill leaves one window per identity, so the pairwise loop has \
         nothing to compare on this route"
    );
}

/// MIGRATION THEN RE-INGEST: a vector head left OPEN and OLDER than the node's
/// own open start, which is the state that reaches the branch which MINTS an
/// abutting pair in a single step.
///
/// The backfill opens every legacy identity at `committed(1)` with no `nodes`
/// row bounding it, and the orphan sweep is gated on a window this batch
/// CLOSED — so ingesting that identity at a LATER snapshot leaves that stale
/// open head for the embedding writer to close and supersede inside one
/// transaction. No other route IN THIS FILE presents that head to the writer:
/// the rest reach it with no prior embedding row at all, or with the head
/// already retired, or are refused before any arm runs, and a wrong close bound
/// is unobservable on all three. That bound is this FILE's, not production's.
///
/// WHAT PERMITS THE STALE HEAD IN PRODUCTION IS THE WORKING-BAND DEFERRAL, NOT
/// THE BATCH-CLOSE GATE: `sweep_orphan_embedding_windows` skips a bounding close
/// in the GDD working band, leaving that row's durable vector state to the
/// overlay's own promote/reconcile lifecycle, and exempts exactly those deferred
/// rows from its closing verification read. So an embedding can sit open beneath
/// an all-closed node history, and a later re-ingest of that identity then
/// presents the same stale head by a route no test here drives. The committed
/// batch-close gate FORECLOSES that state instead: a committed node-window close
/// runs the sweep before it commits, which `sweep_wiring_coverage` asserts over
/// this crate's production bytes. So this fixture is a way IN to the arm, not
/// the only one.
///
/// The pair it compares is the one the migration route itself cannot produce:
/// the backfill refuses duplicate identities, so a second window for a migrated
/// identity can only come from a later write.
#[tokio::test]
async fn a_stale_open_head_is_closed_and_its_successor_opens_abutting() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("reembed.sqlite3");

    let artifact =
        ArtifactRef::new("github.com/hylla-io/overlap-reembed", "main").expect("artifact");
    let backfilled = Snapshot::committed(1).expect("committed(1)");
    let reingested = Snapshot::committed(3).expect("committed(3)");
    let node = located_node(&artifact, "target", reingested);

    {
        let conn = second_conn(&path).await;
        conn.execute_batch(
            "CREATE TABLE node_embeddings (
                 scope_kind TEXT NOT NULL,
                 artifact_id TEXT NOT NULL,
                 branch TEXT NOT NULL,
                 node_id TEXT NOT NULL,
                 embedding BLOB NOT NULL
                     CHECK (typeof(embedding) = 'blob' AND length(embedding) = 4 * 8),
                 PRIMARY KEY (scope_kind, artifact_id, branch, node_id)
             )",
        )
        .expect("seed a clean pre-WG6 table");
        conn.execute(
            "INSERT INTO node_embeddings VALUES \
             ('artifact', 'github.com/hylla-io/overlap-reembed', 'main', ?1, ?2)",
            rusqlite::params![node.core.id.as_str(), stored_unit_vector()],
        )
        .expect("seed the legacy embedding this identity will supersede");
    }

    let storage = open_store(&path).await;
    let scope = Scope::Artifact(artifact.clone());
    assert_eq!(
        stored_windows(&path)
            .await
            .iter()
            .map(|window| (window.start, window.end))
            .collect::<Vec<_>>(),
        vec![(backfilled.value(), None)],
        "the backfill must leave one OPEN head for the writer to supersede"
    );

    // Opens the identity's first `nodes` row: this batch closes no window, so
    // no sweep runs and the backfilled head is still open when the write lands.
    storage
        .apply(changeset(scope.clone(), vec![node.clone()]))
        .await
        .expect("ingest the identity at a later snapshot");
    storage
        .apply_embedding_outcomes(&scope, vec![embedded_write(&node)])
        .await
        .expect("supersede the stale head");

    // The oracle runs FIRST: a close bound past the successor's start is an
    // overlap, and the oracle is what has to say so — an exact-pair equality
    // asserted ahead of it would report the same defect as a shape change.
    let compared = assert_windows_disjoint(&path, "migrated head superseded", 2).await;
    assert_eq!(
        compared, 1,
        "the migrated head and its successor must reach the oracle as a real \
         same-identity pair, not as zero pairs compared"
    );
    assert_eq!(
        stored_windows(&path)
            .await
            .iter()
            .map(|window| (window.start, window.end))
            .collect::<Vec<_>>(),
        vec![
            (backfilled.value(), Some(reingested.value())),
            (reingested.value(), None)
        ],
        "the close bound is the successor's own start, so the pair abuts"
    );
}

/// CANDIDATE APPLICATION. Structural close, embedding open and checkpoint write
/// share one transaction, so a second generation for a live identity is the
/// shape where a mis-stamped open row would overlap its predecessor.
#[tokio::test]
async fn candidate_application_leaves_disjoint_embedding_windows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("candidate.sqlite3");
    let storage = open_store(&path).await;

    let artifact =
        ArtifactRef::new("github.com/hylla-io/overlap-candidate", "main").expect("artifact");
    let base = Snapshot::committed(2).expect("committed(2)");
    let candidate = Snapshot::committed(3).expect("committed(3)");

    let first = located_node(&artifact, "target", base);
    seed_published_generation(&storage, &artifact, &first, base, digest('a')).await;

    // A candidate batch opens every row it carries at the candidate snapshot,
    // so the prior generation is closed by EVICTING its file rather than by a
    // pre-closed row.
    let second = located_node(&artifact, "target", candidate);
    apply_candidate(
        &storage,
        &artifact,
        CandidateFixture {
            expected_base: Some(base),
            candidate,
            evict_file_paths: vec![FILE_PATH.to_string()],
            nodes: vec![second.clone()],
            embeddings: vec![embedded_write(&second)],
            request_digest: digest('c'),
        },
    )
    .await
    .expect("candidate application");

    assert_windows_disjoint(&path, "candidate application", 2).await;
}

/// CHECKPOINT ABANDONMENT. The inverse deletes candidate-opened rows and
/// reopens the rows that candidate closed. Reopening is the write that can
/// restore an endpoint the deleted row still overlaps.
#[tokio::test]
async fn checkpoint_abandonment_leaves_disjoint_embedding_windows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("abandon.sqlite3");
    let storage = open_store(&path).await;

    let artifact =
        ArtifactRef::new("github.com/hylla-io/overlap-abandon", "main").expect("artifact");
    let base = Snapshot::committed(2).expect("committed(2)");
    let candidate = Snapshot::committed(3).expect("committed(3)");

    let first = located_node(&artifact, "target", base);
    seed_published_generation(&storage, &artifact, &first, base, digest('a')).await;

    let second = located_node(&artifact, "target", candidate);
    apply_candidate(
        &storage,
        &artifact,
        CandidateFixture {
            expected_base: Some(base),
            candidate,
            evict_file_paths: vec![FILE_PATH.to_string()],
            nodes: vec![second.clone()],
            embeddings: vec![embedded_write(&second)],
            request_digest: digest('c'),
        },
    )
    .await
    .expect("candidate application");

    storage
        .abandon_ingest_candidate(&artifact, candidate)
        .await
        .expect("abandon the applied candidate");

    let windows = stored_windows(&path).await;
    assert_eq!(
        windows.iter().filter(|window| window.end.is_none()).count(),
        1,
        "the inverse restores exactly one open generation: {windows:?}"
    );
    assert_windows_disjoint(&path, "checkpoint abandonment", 1).await;
}

/// PROMOTION. A GDD commit re-stamps working state and sweeps embeddings in the
/// same transaction; the sweep stamps endpoints, which is where a wrong endpoint
/// would land inside a neighbouring window.
#[tokio::test]
async fn promotion_leaves_disjoint_embedding_windows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("promote.sqlite3");
    let storage = open_store(&path).await;

    let artifact =
        ArtifactRef::new("github.com/hylla-io/overlap-promote", "main").expect("artifact");
    let scope = Scope::Artifact(artifact.clone());
    let base = Snapshot::committed(2).expect("committed(2)");

    let node = located_node(&artifact, "target", base);
    storage
        .apply(changeset(scope.clone(), vec![node.clone()]))
        .await
        .expect("seed the committed generation");
    storage
        .apply_embedding_outcomes(&scope, vec![embedded_write(&node)])
        .await
        .expect("seed the embedding generation");

    storage
        .advance_working_set(vec![WorkingSetOp::Close(WorkingClose {
            scope: scope.clone(),
            id: node.core.id.clone(),
            expected_snapshot: base,
            expected_region_hash: HashHex::parse(REGION_A).expect("region hash"),
        })])
        .await
        .expect("working close");
    storage
        .promote_working(PromoteWorking {
            position: hylla_test_support::fixtures::fixture_publication_position(),
            artifact: artifact.clone(),
            band: 2,
            version: None,
            label: None,
            git_hash: Some("deadbeef".into()),
            source_git_hash: None,
        })
        .await
        .expect("promote the working close");

    let windows = stored_windows(&path).await;
    assert!(
        windows.iter().all(|window| window.end.is_some()),
        "the promoted close retires the embedding window: {windows:?}"
    );
    assert_windows_disjoint(&path, "promotion", 1).await;
}

/// ERROR ROLLBACK, and the live re-derivation of the construction attempt the
/// property rests on: a closed embedding window leaves no open head, so the
/// write that could overlap it needs the node open STRICTLY INSIDE that window.
/// `nodes` refuses that, and the refusal must leave the embedding table exactly
/// as it found it. Reopening at the endpoint is the earliest legal start, which
/// abuts rather than overlaps.
#[tokio::test]
async fn a_refused_reopen_rolls_back_and_the_legal_reopen_only_abuts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("rollback.sqlite3");
    let storage = open_store(&path).await;

    let artifact =
        ArtifactRef::new("github.com/hylla-io/overlap-rollback", "main").expect("artifact");
    let scope = Scope::Artifact(artifact.clone());
    let opened = Snapshot::committed(1).expect("committed(1)");
    let inside = Snapshot::committed(2).expect("committed(2)");
    let closed_at = Snapshot::committed(3).expect("committed(3)");

    let node = located_node(&artifact, "target", opened);
    storage
        .apply(changeset(scope.clone(), vec![node.clone()]))
        .await
        .expect("seed the committed generation");
    storage
        .apply_embedding_outcomes(&scope, vec![embedded_write(&node)])
        .await
        .expect("seed the embedding generation");

    let mut closing = node.clone();
    closing.version = SnapshotWindow::open(opened)
        .close(closed_at)
        .expect("closable window");
    storage
        .apply(changeset(scope.clone(), vec![closing]))
        .await
        .expect("close the generation and retire its embedding");
    assert_eq!(
        stored_windows(&path)
            .await
            .iter()
            .map(|window| (window.start, window.end))
            .collect::<Vec<_>>(),
        vec![(opened.value(), Some(closed_at.value()))],
        "the close must leave one retired window and no open head"
    );

    let refused = storage
        .apply(changeset(
            scope.clone(),
            vec![located_node(&artifact, "target", inside)],
        ))
        .await;
    // Read the table BEFORE unwrapping: a rollback that wrote is observed by the
    // window assertion rather than by a panic that never reaches it.
    assert_windows_disjoint(&path, "error rollback", 1).await;
    let error = refused.expect_err("reopening strictly inside the closed window must be refused");
    // Deliberate duplicate of the in-crate
    // `apply::tests::apply_overlapping_a_closed_window_is_refused_and_commits_nothing`:
    // that sibling grades the refusal on the `nodes` table, this one grades what
    // the refusal leaves in `node_embeddings`, and the embedding half is the
    // reason the predicate is restated here rather than inherited.
    assert!(
        matches!(&error, SqliteError::CasDrift { id, cause: CasDriftCause::WindowOverlap, detail }
            if *id == node.core.id
                && detail.contains(&format!("[{},HEAD)", inside.value()))
                && detail.contains(&format!("[{},{})", opened.value(), closed_at.value()))),
        "the refusal names the identity and BOTH node windows: {error:?}"
    );

    let reopened = located_node(&artifact, "target", closed_at);
    storage
        .apply(changeset(scope.clone(), vec![reopened.clone()]))
        .await
        .expect("reopening at the endpoint is legal");
    storage
        .apply_embedding_outcomes(&scope, vec![embedded_write(&reopened)])
        .await
        .expect("re-embedding an identity whose history is closed");
    assert_eq!(
        stored_windows(&path)
            .await
            .iter()
            .map(|window| (window.start, window.end))
            .collect::<Vec<_>>(),
        vec![
            (opened.value(), Some(closed_at.value())),
            (closed_at.value(), None)
        ],
        "half-open windows abut at the endpoint"
    );
    assert_windows_disjoint(&path, "legal boundary reopen", 2).await;
}

/// INDEPENDENT HANDLES. Two `SqliteStorage` handles on one file are separate
/// writers with separate gates; only SQLite's write lock orders them. The
/// interleaving that could overlap is a close committed between another handle's
/// anchor read and its embedding write, which must be refused on the stale
/// anchor rather than opening a row inside the window just closed.
#[tokio::test]
async fn independent_handle_close_and_embed_leave_disjoint_windows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("interleave.sqlite3");
    let writer = open_store(&path).await;
    let closer = open_store(&path).await;

    let artifact =
        ArtifactRef::new("github.com/hylla-io/overlap-interleave", "main").expect("artifact");
    let scope = Scope::Artifact(artifact.clone());
    let opened = Snapshot::committed(1).expect("committed(1)");
    let closed_at = Snapshot::committed(2).expect("committed(2)");

    let node = located_node(&artifact, "target", opened);
    writer
        .apply(changeset(scope.clone(), vec![node.clone()]))
        .await
        .expect("seed the committed generation");
    writer
        .apply_embedding_outcomes(&scope, vec![embedded_write(&node)])
        .await
        .expect("seed the embedding generation");

    let mut closing = node.clone();
    closing.version = SnapshotWindow::open(opened)
        .close(closed_at)
        .expect("closable window");
    closer
        .apply(changeset(scope.clone(), vec![closing]))
        .await
        .expect("the second handle commits the close");

    // The first handle still holds the pre-close anchor, and the close has
    // already retired the row that anchor points at.
    let stale = writer
        .apply_embedding_outcomes(&scope, vec![embedded_write(&node)])
        .await;
    assert_windows_disjoint(&path, "independent-handle interleaving", 1).await;
    let error =
        stale.expect_err("a stale node anchor must be refused, not opened behind the close");
    assert!(
        matches!(&error, StorageError::CasDrift { id, .. } if *id == node.core.id),
        "the stale anchor is a typed per-node refusal: {error:?}"
    );
}
