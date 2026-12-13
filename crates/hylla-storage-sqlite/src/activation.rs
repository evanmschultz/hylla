//! NON-VERSIONED activation side-table — the `activation` table (the third
//! weight axis, never written through `apply()`).
//!
//! Activation is the THIRD weight axis (after `veracity` and `confidence`): a
//! LIVE usage statistic — "how often / how recently was this node served to an
//! agent" — that is deliberately NOT time-travelled. It lives in its own
//! side-table, keyed by `node_id`, UPSERTed IN PLACE (one row per node, no
//! history, no version windows), and NEVER flows through
//! [`crate::apply`]/`ChangeSet` (the ONLY `nodes`/`edges` write unit). A
//! reinforce therefore mints no graph snapshot and leaves every temporal read
//! byte-identical (the acceptance the contract suite locks).
//!
//! Storage persists only the two raw counters (`usage_count`,
//! `last_used_snapshot`); the decay curve + rerank blend are `hylla-search`'s
//! job (`hylla_search::activation::decayed`), never interpreted here.

use std::collections::HashMap;

use hylla_model::{NodeId, Snapshot};
use hylla_storage::Activation;
use rusqlite::types::Value;

use crate::search::parse_node_id;
use crate::{SqliteError, SqliteStorage};

/// Max bound parameters per `activations` `IN (...)` statement. Well under
/// SQLite's `SQLITE_MAX_VARIABLE_NUMBER` floor (999 on older builds) so the
/// read never fails at statement-prepare on a large id slice; longer slices
/// loop over chunks. Bounds a STATEMENT, never the RESULT (no silent cap).
const ACTIVATIONS_IN_CHUNK: usize = 512;

impl SqliteStorage {
    /// Reinforces each id in `ids` at `snapshot` in ONE transaction (so a
    /// mid-batch failure never leaves a partial reinforcement). Per id an
    /// in-place UPSERT: a first observation inserts `(id, 1, snapshot)`; a
    /// repeat does `usage_count = usage_count + 1` and
    /// `last_used_snapshot = MAX(last_used_snapshot, snapshot)` — so a late
    /// reinforce carrying an OLDER snapshot bumps the count but never rewinds
    /// recency. A repeated id WITHIN one call is applied once per occurrence
    /// (each `execute` is its own increment). An empty `ids` slice is a no-op
    /// success (nothing served is not an error).
    ///
    /// Writes ZERO `nodes`/`edges` rows and opens NO version window — the whole
    /// point of the side-table (weight separation).
    ///
    /// # Errors
    /// [`SqliteError::Backend`] on a SQLite driver/transaction failure — the
    /// whole batch rolls back.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn record_activation(
        &self,
        ids: &[NodeId],
        snapshot: Snapshot,
    ) -> Result<(), SqliteError> {
        if ids.is_empty() {
            return Ok(());
        }
        let ids = ids.to_vec();
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
                for id in &ids {
                    tx.execute(
                        "INSERT INTO activation (node_id, usage_count, last_used_snapshot)
                 VALUES (?1, 1, ?2)
                 ON CONFLICT(node_id) DO UPDATE SET
                     usage_count = usage_count + 1,
                     last_used_snapshot = MAX(last_used_snapshot, excluded.last_used_snapshot)",
                        (id.as_str(), snapshot.value()),
                    )?;
                }
                tx.commit()?;
                Ok(())
            })
            .await
    }

    /// Batch-reads the current [`Activation`] for each id in `ids`, keyed by
    /// [`NodeId`]. EVERY id is read — the slice is split into bounded
    /// [`ACTIVATIONS_IN_CHUNK`]-sized `IN (...)` queries (bound placeholders, no
    /// value interpolation — injection-safe, matching `reads`/`search`'s param
    /// idiom) run in a LOOP, so an arbitrarily long `ids` never trips SQLite's
    /// per-statement bound-parameter ceiling. This is chunk-drained with NO
    /// implicit cap (no silent caps): the chunk size bounds one STATEMENT, never
    /// the result — nothing is silently dropped. Duplicate input ids collapse
    /// naturally; only recorded ids are keyed — an unrecorded id is ABSENT
    /// (never a fabricated zero row). Empty `ids` short-circuits to an empty
    /// map (an empty `IN ()` is invalid SQL, not a silent cap).
    ///
    /// # Errors
    /// - [`SqliteError::CorruptRow`] if a stored `usage_count` is negative, a
    ///   stored `last_used_snapshot` is negative (both rows no writer of this
    ///   module can produce — snapshots are ingest-counts, never negative), or
    ///   a stored `node_id` no longer reconstructs — fail LOUD, never a silent
    ///   skip.
    /// - [`SqliteError::Backend`] on a SQLite driver failure.
    pub async fn activations(
        &self,
        ids: &[NodeId],
    ) -> Result<HashMap<NodeId, Activation>, SqliteError> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let ids = ids.to_vec();
        // One operation across every chunk, so the map is one committed state.
        self.conn
            .with_read(move |conn| {
                let mut out = HashMap::new();
                for chunk in ids.chunks(ACTIVATIONS_IN_CHUNK) {
                    let placeholders = vec!["?"; chunk.len()].join(", ");
                    let sql = format!(
                        "SELECT node_id, usage_count, last_used_snapshot
                 FROM activation WHERE node_id IN ({placeholders})"
                    );
                    let params: Vec<Value> = chunk
                        .iter()
                        .map(|id| Value::Text(id.as_str().to_owned()))
                        .collect();
                    let mut stmt = conn.prepare(&sql)?;
                    let mut rows = stmt.query(rusqlite::params_from_iter(params))?;
                    while let Some(row) = rows.next()? {
                        let node_raw: String = row.get(0)?;
                        let raw_count: i64 = row.get(1)?;
                        let usage_count = u64::try_from(raw_count).map_err(|_| {
                            SqliteError::CorruptRow(format!(
                                "negative usage_count {raw_count} for node {node_raw:?}"
                            ))
                        })?;
                        let last: i64 = row.get(2)?;
                        if last < 0 {
                            return Err(SqliteError::CorruptRow(format!(
                                "negative last_used_snapshot {last} for node {node_raw:?}"
                            )));
                        }
                        let node_id = parse_node_id(&node_raw)?;
                        out.insert(
                            node_id,
                            Activation {
                                usage_count,
                                last_used_snapshot: Snapshot::new(last),
                            },
                        );
                    }
                }
                Ok(out)
            })
            .await
    }

    /// `Σ usage_count` over EVERY row of the side-table — the UCB trial count.
    ///
    /// Corpus-wide by construction: the sum reads the table, never a caller's id
    /// slice, so the same node's exploration bonus is identical in every query
    /// that returns it. An empty table sums to `0` through `coalesce` — a real
    /// answer ("no trial recorded yet"), distinct from the trait default's
    /// refusal ("this adapter cannot answer").
    ///
    /// # Errors
    /// - [`SqliteError::CorruptRow`] if the aggregate returns no row, or sums
    ///   negative (no writer of this module can produce it) — fail LOUD rather
    ///   than saturate to zero.
    /// - [`SqliteError::Backend`] on a SQLite driver failure.
    pub async fn total_retrievals(&self) -> Result<u64, SqliteError> {
        self.conn
            .with_read(|conn| {
                let mut stmt =
                    conn.prepare("SELECT coalesce(sum(usage_count), 0) FROM activation")?;
                let mut rows = stmt.query(())?;
                let Some(row) = rows.next()? else {
                    return Err(SqliteError::CorruptRow(
                        "sum over activation returned no row".to_owned(),
                    ));
                };
                let raw: i64 = row.get(0)?;
                u64::try_from(raw).map_err(|_| {
                    SqliteError::CorruptRow(format!("negative total usage_count {raw}"))
                })
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, NodeIdBuilder, Snapshot};
    use pretty_assertions::assert_eq;

    use super::*;

    async fn store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    fn ids(artifact: &ArtifactRef, segs: &[&str]) -> Vec<NodeId> {
        segs.iter()
            .map(|s| NodeIdBuilder::new(artifact).segment(*s).build())
            .collect()
    }

    #[tokio::test]
    async fn record_twice_is_one_row_count_two_no_history() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let n = ids(&artifact, &["a"]);

        storage
            .record_activation(&n, Snapshot::new(5))
            .await
            .unwrap();
        storage
            .record_activation(&n, Snapshot::new(9))
            .await
            .unwrap();

        // In-place UPSERT: exactly one physical row for the id.
        let mut rows = storage
            .conn
            .query("SELECT count(*) FROM activation", ())
            .await
            .unwrap();
        let physical: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(physical, 1, "UPSERT keeps one row, never per-edit history");

        let map = storage.activations(&n).await.unwrap();
        let a = map.get(&n[0]).expect("recorded id present");
        assert_eq!(a.usage_count, 2, "second reinforce increments in place");
        assert_eq!(
            a.last_used_snapshot,
            Snapshot::new(9),
            "last_used advances to the newer snapshot"
        );
    }

    #[tokio::test]
    async fn max_snapshot_never_rewinds_recency() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let n = ids(&artifact, &["a"]);
        storage
            .record_activation(&n, Snapshot::new(9))
            .await
            .unwrap();
        // A late reinforce carrying an OLDER snapshot bumps count but MAX keeps
        // recency at 9 — never a silent rewind.
        storage
            .record_activation(&n, Snapshot::new(3))
            .await
            .unwrap();
        let a = storage.activations(&n).await.unwrap();
        let a = a.get(&n[0]).unwrap();
        assert_eq!(a.usage_count, 2);
        assert_eq!(a.last_used_snapshot, Snapshot::new(9));
    }

    #[tokio::test]
    async fn activations_returns_only_recorded_ids_never_fabricated_zero() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let all = ids(&artifact, &["a", "b", "c"]);
        // Only "a" and "c" reinforced.
        storage
            .record_activation(&[all[0].clone(), all[2].clone()], Snapshot::new(1))
            .await
            .unwrap();
        let map = storage.activations(&all).await.unwrap();
        assert_eq!(map.len(), 2, "unrecorded id 'b' is ABSENT, not zero-filled");
        assert!(map.contains_key(&all[0]));
        assert!(!map.contains_key(&all[1]), "never fabricate a zero row");
        assert!(map.contains_key(&all[2]));
    }

    #[tokio::test]
    async fn duplicate_id_in_one_call_counts_per_occurrence() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let n = ids(&artifact, &["a"]);
        // Same id twice in one slice: each occurrence is its own increment.
        storage
            .record_activation(&[n[0].clone(), n[0].clone()], Snapshot::new(1))
            .await
            .unwrap();
        assert_eq!(storage.activations(&n).await.unwrap()[&n[0]].usage_count, 2);
    }

    #[tokio::test]
    async fn empty_ids_are_noop_and_empty_read() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        storage
            .record_activation(&[], Snapshot::new(1))
            .await
            .unwrap();
        assert!(storage.activations(&[]).await.unwrap().is_empty());
        assert!(
            storage
                .activations(&ids(&artifact, &["never"]))
                .await
                .unwrap()
                .is_empty(),
            "unrecorded ids read to an empty map, never Unsupported after override"
        );
    }

    /// Weight-separation invariant: a reinforce writes ZERO
    /// `nodes`/`edges` rows — activation is a usage signal, NOT graph content.
    #[tokio::test]
    async fn record_activation_touches_zero_graph_rows() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        storage
            .record_activation(&ids(&artifact, &["a"]), Snapshot::new(1))
            .await
            .unwrap();
        for table in ["nodes", "edges"] {
            let mut rows = storage
                .conn
                .query(&format!("SELECT count(*) FROM {table}"), ())
                .await
                .unwrap();
            let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
            assert_eq!(count, 0, "{table} must stay empty after a reinforce");
        }
    }

    /// The trial count sums the TABLE, so it is blind to which ids a caller
    /// asks about — the corpus property UCB explores against.
    #[tokio::test]
    async fn total_retrievals_sums_every_row_not_a_caller_id_slice() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let all = ids(&artifact, &["a", "b", "c"]);
        assert_eq!(
            storage.total_retrievals().await.unwrap(),
            0,
            "an empty table sums to zero, never a refusal after the override"
        );
        storage
            .record_activation(&all, Snapshot::new(1))
            .await
            .unwrap();
        storage
            .record_activation(&[all[0].clone(), all[0].clone()], Snapshot::new(2))
            .await
            .unwrap();
        assert_eq!(storage.total_retrievals().await.unwrap(), 5);
        // Reading ONE id's row changes nothing: the total is not the page.
        let one = storage.activations(&all[1..2]).await.unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(storage.total_retrievals().await.unwrap(), 5);
    }

    /// A hand-corrupt negative sum fails LOUD rather than saturating to zero,
    /// which would silently zero every exploration bonus in the corpus.
    #[tokio::test]
    async fn negative_total_retrievals_is_typed_fail_loud() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let n = ids(&artifact, &["a"]);
        storage
            .conn
            .execute(
                "INSERT INTO activation (node_id, usage_count, last_used_snapshot)
                 VALUES (?1, -4, 1)",
                [n[0].as_str()],
            )
            .await
            .expect("seed corrupt row");
        let err = storage
            .total_retrievals()
            .await
            .expect_err("a negative total must fail loud");
        assert!(matches!(err, SqliteError::CorruptRow(_)));
    }

    /// A hand-corrupt negative `usage_count` (no writer of this module can
    /// produce it) fails LOUD through hydration — never a silent skip.
    #[tokio::test]
    async fn negative_usage_count_is_typed_fail_loud() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let n = ids(&artifact, &["a"]);
        storage
            .conn
            .execute(
                "INSERT INTO activation (node_id, usage_count, last_used_snapshot)
                 VALUES (?1, -3, 1)",
                [n[0].as_str()],
            )
            .await
            .expect("seed corrupt row");
        let err = storage
            .activations(&n)
            .await
            .expect_err("negative usage_count must fail loud");
        assert!(matches!(err, SqliteError::CorruptRow(_)));
    }

    /// A hand-corrupt negative `last_used_snapshot` (snapshots are ingest
    /// counts, never negative — no writer produces it) fails LOUD, mirroring
    /// the `usage_count` guard, so a corrupt recency can never silently amplify
    /// the decay signal downstream.
    #[tokio::test]
    async fn negative_last_used_snapshot_is_typed_fail_loud() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let n = ids(&artifact, &["a"]);
        storage
            .conn
            .execute(
                "INSERT INTO activation (node_id, usage_count, last_used_snapshot)
                 VALUES (?1, 2, -9)",
                [n[0].as_str()],
            )
            .await
            .expect("seed corrupt row");
        let err = storage
            .activations(&n)
            .await
            .expect_err("negative last_used_snapshot must fail loud");
        assert!(matches!(err, SqliteError::CorruptRow(_)));
    }

    /// A slice longer than one `IN (...)` chunk is fully read — the chunk loop
    /// drains every id (no silent cap at the statement-parameter ceiling).
    #[tokio::test]
    async fn reads_more_ids_than_one_in_chunk_drains_all() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let total = ACTIVATIONS_IN_CHUNK + 137;
        let segs: Vec<String> = (0..total).map(|i| format!("n{i}")).collect();
        let all: Vec<NodeId> = segs
            .iter()
            .map(|s| NodeIdBuilder::new(&artifact).segment(s).build())
            .collect();
        storage
            .record_activation(&all, Snapshot::new(1))
            .await
            .unwrap();
        let map = storage.activations(&all).await.unwrap();
        assert_eq!(
            map.len(),
            total,
            "every id across chunk boundary is read, never capped at {ACTIVATIONS_IN_CHUNK}"
        );
    }
}
