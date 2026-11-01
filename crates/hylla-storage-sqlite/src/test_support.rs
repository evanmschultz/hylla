//! Physical embedding evidence for tests, without a connection or SQL escape hatch.

use hylla_model::{EmbeddingFacet, NodeId, Scope, Snapshot};

use crate::{SqliteError, SqliteStorage, scope_columns, search::parse_node_id};

/// One physical embedding window, including closed history and unmodified bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmbeddingRowSnapshot {
    pub scope: Scope,
    pub node_id: NodeId,
    pub facet: EmbeddingFacet,
    pub uuid: String,
    pub version_start: Snapshot,
    pub version_end: Option<Snapshot>,
    pub embedding: Vec<u8>,
}

impl SqliteStorage {
    /// Reads every physical embedding row in exactly this scope.
    ///
    /// Rows sort by node ID, facet spelling, then window start. Closed rows and
    /// both facets remain visible so tests can detect accidental history writes.
    /// No node join or vector decoding can hide or normalize stored evidence.
    ///
    /// # Errors
    /// Returns the adapter's read error, including an absent embedding table,
    /// or [`SqliteError::CorruptRow`] for an invalid node ID or facet.
    pub async fn embedding_rows_snapshot(
        &self,
        scope: &Scope,
    ) -> Result<Vec<EmbeddingRowSnapshot>, SqliteError> {
        let scope = scope.clone();
        self.conn
            .with_read(move |conn| {
                let (kind, artifact, branch) = scope_columns(&scope);
                let mut statement = conn.prepare(
                    "SELECT node_id, facet, uuid, version_start, version_end, embedding
                     FROM node_embeddings
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                     ORDER BY node_id, facet, version_start",
                )?;
                let mut rows = statement.query((kind, artifact, branch))?;
                let mut snapshot = Vec::new();
                while let Some(row) = rows.next()? {
                    let facet: String = row.get(1)?;
                    let facet = EmbeddingFacet::parse(&facet).ok_or_else(|| {
                        SqliteError::CorruptRow(format!("unknown embedding facet {facet:?}"))
                    })?;
                    snapshot.push(EmbeddingRowSnapshot {
                        scope: scope.clone(),
                        node_id: parse_node_id(&row.get::<_, String>(0)?)?,
                        facet,
                        uuid: row.get(2)?,
                        version_start: Snapshot(row.get(3)?),
                        version_end: row.get::<_, Option<i64>>(4)?.map(Snapshot),
                        embedding: row.get(5)?,
                    });
                }
                Ok(snapshot)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use hylla_model::{ArtifactRef, NodeIdBuilder};

    use super::*;

    async fn store() -> SqliteStorage {
        let store = SqliteStorage::open_in_memory().await.unwrap();
        store
            .configure_embedding_dim(NonZeroU32::new(1).unwrap())
            .unwrap();
        store.ensure_schema().await.unwrap();
        store
    }

    fn fixture_row(
        scope: &Scope,
        segment: &str,
        facet: EmbeddingFacet,
        start: i64,
    ) -> EmbeddingRowSnapshot {
        let artifact = ArtifactRef::new("snapshot-control", "main").unwrap();
        EmbeddingRowSnapshot {
            scope: scope.clone(),
            node_id: NodeIdBuilder::new(&artifact).segment(segment).build(),
            facet,
            uuid: format!("00000000-0000-4000-8000-{start:012}"),
            version_start: Snapshot(start),
            version_end: (start == 10).then_some(Snapshot(20)),
            embedding: (start as f32).to_le_bytes().to_vec(),
        }
    }

    async fn insert(store: &SqliteStorage, row: EmbeddingRowSnapshot) {
        store
            .conn
            .with_conn(move |conn| {
                let (kind, artifact, branch) = scope_columns(&row.scope);
                conn.execute(
                    "INSERT INTO node_embeddings
                 (scope_kind, artifact_id, branch, node_id, facet, uuid,
                  version_start, version_end, embedding)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    rusqlite::params![
                        kind,
                        artifact,
                        branch,
                        row.node_id.as_str(),
                        row.facet.as_str(),
                        row.uuid,
                        row.version_start.value(),
                        row.version_end.map(Snapshot::value),
                        row.embedding,
                    ],
                )?;
                Ok(())
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn embedding_rows_snapshot_drains_history_facets_and_exact_scope_without_writes() {
        let store = store().await;
        let scope = Scope::Artifact(ArtifactRef::new("snapshot-control", "main").unwrap());
        let expected = vec![
            fixture_row(&scope, "a", EmbeddingFacet::Content, 10),
            fixture_row(&scope, "a", EmbeddingFacet::Content, 20),
            fixture_row(&scope, "a", EmbeddingFacet::Summary, 30),
            fixture_row(&scope, "z", EmbeddingFacet::Content, 40),
        ];
        for row in expected.iter().rev() {
            insert(&store, row.clone()).await;
        }
        let controls = [
            Scope::Artifact(ArtifactRef::new("snapshot-control", "other").unwrap()),
            Scope::Artifact(ArtifactRef::new("other-artifact", "main").unwrap()),
            Scope::Corpus,
        ];
        for (index, control) in controls.iter().enumerate() {
            let row = fixture_row(
                control,
                "control",
                EmbeddingFacet::Summary,
                50 + index as i64,
            );
            insert(&store, row.clone()).await;
            assert_eq!(
                store.embedding_rows_snapshot(control).await.unwrap(),
                vec![row]
            );
        }
        assert_eq!(
            store.embedding_rows_snapshot(&scope).await.unwrap(),
            expected
        );
        assert_eq!(
            store.embedding_rows_snapshot(&scope).await.unwrap(),
            expected
        );
        let empty = Scope::Artifact(ArtifactRef::new("missing", "main").unwrap());
        assert!(
            store
                .embedding_rows_snapshot(&empty)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn embedding_rows_snapshot_absent_schema_is_not_empty_success() {
        let store = SqliteStorage::open_in_memory().await.unwrap();
        assert!(matches!(
            store.embedding_rows_snapshot(&Scope::Corpus).await,
            Err(SqliteError::Backend(_))
        ));
    }
}
