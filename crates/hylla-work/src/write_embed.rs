//! Post-commit board embeddings keep a provider failure separate from a saved item.

use std::sync::Arc;
use std::time::Duration;

use hylla_config::Cascade;
use hylla_model::{EmbeddingFacet, Node, NodeId};
use hylla_settings::SettingsDb;
use hylla_storage::EmbeddingWrite;
use serde::{Deserialize, Serialize};

use crate::{BoardEmbedder, WorkGraph, WorkNodeKind};

/// The embedding result belongs to a committed node version, never to a later edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardWriteEmbedding {
    /// The committed item.
    pub node_id: NodeId,
    /// The node version this attempt read.
    pub version: Option<i64>,
    /// A saved item whose vector could not be made or persisted.
    pub failure: Option<BoardWriteEmbedFailure>,
}

/// A failed embedding never changes whether the board item was committed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BoardWriteEmbedFailure {
    /// Declaration or model assembly failed.
    #[error("the item was saved, but its meaning-search declaration failed: {reason}")]
    Declaration { reason: String },
    /// The declared whole-attempt deadline expired.
    #[error("the item was saved, but preparing meaning search timed out after {timeout_ms} ms")]
    Timeout { timeout_ms: u64 },
    /// Provider or anchored persistence failed.
    #[error("the item was saved, but preparing meaning search failed: {reason}")]
    Failed { reason: String },
    /// The model refused this item's declared input size.
    #[error("the item was saved, but it is too long for its meaning-search model")]
    OverCap,
    /// Its failure record could not be persisted.
    #[error("the item was saved, but its meaning-search status could not be recorded: {reason}")]
    Status { reason: String },
}

pub(crate) struct WriteEmbeddings {
    pub(crate) settings: SettingsDb,
    pub(crate) cascade: Cascade,
    pub(crate) permits: Arc<tokio::sync::Semaphore>,
    pub(crate) timeout_ms: u64,
}

impl WriteEmbeddings {
    pub(crate) fn new(
        settings: SettingsDb,
        cascade: Cascade,
    ) -> Result<Self, hylla_config::ConfigError> {
        let concurrency: hylla_config::Resolved<std::num::NonZeroUsize> =
            cascade.resolve("board.write_embeddings.concurrency")?;
        let timeout: hylla_config::Resolved<std::num::NonZeroU64> =
            cascade.resolve("board.write_embeddings.timeout_ms")?;
        Ok(Self {
            settings,
            cascade,
            permits: Arc::new(tokio::sync::Semaphore::new(concurrency.value.get())),
            timeout_ms: timeout.value.get(),
        })
    }

    pub(crate) async fn after_commit(
        &self,
        graph: &WorkGraph,
        rows: Vec<Node>,
    ) -> Vec<BoardWriteEmbedding> {
        let eligible: Vec<Node> = rows
            .into_iter()
            .filter(|row| {
                crate::decode(row).is_ok_and(|node| match node.kind {
                    WorkNodeKind::Card => node.column.is_some(),
                    WorkNodeKind::Comment
                    | WorkNodeKind::Question
                    | WorkNodeKind::Answer
                    | WorkNodeKind::Outcome => true,
                    _ => false,
                })
            })
            .collect();
        if eligible.is_empty() {
            return Vec::new();
        }
        let setting = match self.settings.board_search().await {
            Ok(Some(setting)) if setting.embeddings => setting,
            Ok(_) => return Vec::new(),
            Err(error) => {
                return self
                    .record(
                        &eligible,
                        Some(BoardWriteEmbedFailure::Declaration {
                            reason: error.to_string(),
                        }),
                    )
                    .await;
            }
        };
        let result = tokio::time::timeout(Duration::from_millis(self.timeout_ms), async {
            let _permit = self
                .permits
                .acquire()
                .await
                .map_err(|error| error.to_string())?;
            let algo = setting
                .embedding_algo()
                .ok_or_else(|| "board embeddings have no model".to_owned())?;
            let embedder =
                BoardEmbedder::resolve(&self.cascade, algo).map_err(|error| error.explain())?;
            let vectors = graph
                .with_vectors(&self.cascade, embedder.dim())
                .await
                .map_err(|error| error.to_string())?;
            let texts: Vec<String> = eligible
                .iter()
                .map(|row| {
                    let node = crate::decode(row).expect("eligible row decoded");
                    match node.title {
                        Some(title) => format!("{title}\n\n{}", node.body),
                        None => node.body,
                    }
                })
                .collect();
            let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
            let outcomes = embedder
                .embed(&refs)
                .await
                .map_err(|error| error.to_string())?;
            if outcomes.len() != eligible.len() {
                return Err(
                    "the model returned a different number of outcomes than items".to_owned(),
                );
            }
            let refused: Vec<bool> = outcomes
                .iter()
                .map(|outcome| matches!(outcome, hylla_llm::EmbedOutcome::TooLong { .. }))
                .collect();
            let writes = eligible
                .iter()
                .zip(outcomes)
                .map(|(row, outcome)| EmbeddingWrite {
                    node_id: row.core.id.clone(),
                    facet: EmbeddingFacet::Content,
                    expected_version_start: row.version.version_start,
                    expected_content_fingerprint: row.core.content_fingerprint(),
                    outcome: match outcome {
                        hylla_llm::EmbedOutcome::Embedded(vector) => {
                            hylla_storage::EmbeddingOutcome::Embedded(vector)
                        }
                        hylla_llm::EmbedOutcome::TooLong { .. } => {
                            hylla_storage::EmbeddingOutcome::RejectedOverCap
                        }
                    },
                })
                .collect();
            // A blocking publication can outlive this timeout; release follow-up
            // card embedwrite-publication-after-timeout-2026-11-04 owns admission.
            hylla_search::vector::apply_embedding_outcomes(
                vectors.storage().as_ref(),
                &graph.scope,
                writes,
            )
            .await
            .map_err(|error| error.to_string())?;
            Ok::<Vec<bool>, String>(refused)
        })
        .await;
        if let Ok(Ok(refused)) = &result {
            let mut reports = Vec::with_capacity(eligible.len());
            for (row, refused) in eligible.iter().zip(refused) {
                reports.extend(
                    self.record(
                        std::slice::from_ref(row),
                        refused.then_some(BoardWriteEmbedFailure::OverCap),
                    )
                    .await,
                );
            }
            return reports;
        }
        let failure = match result {
            Ok(Ok(_)) => None,
            Ok(Err(reason)) => Some(BoardWriteEmbedFailure::Failed { reason }),
            Err(_) => Some(BoardWriteEmbedFailure::Timeout {
                timeout_ms: self.timeout_ms,
            }),
        };
        self.record(&eligible, failure).await
    }

    pub(crate) async fn reconcile_search(
        &self,
        row: &Node,
        rejected: bool,
    ) -> Result<(), crate::WorkError> {
        let node = crate::decode(row)?;
        let report = BoardWriteEmbedding {
            node_id: row.core.id.clone(),
            version: Some(row.version.version_start.value()),
            failure: rejected.then_some(BoardWriteEmbedFailure::OverCap),
        };
        let key = format!("board.write_embedding.{}", node.uuid);
        let value = serde_json::to_value(&report).expect("embedding status serializes");
        self.save_status(key, value)
            .await
            .map_err(|source| crate::WorkError::BoardEmbeddingStatus(Box::new(source)))
    }

    async fn save_status(
        &self,
        key: String,
        value: serde_json::Value,
    ) -> Result<(), hylla_settings::SettingsError> {
        self.settings
            .setting_set_all(&[
                (key, value),
                (
                    "board.write_embedding_revision".to_owned(),
                    serde_json::json!(uuid::Uuid::new_v4().to_string()),
                ),
            ])
            .await
    }

    async fn record(
        &self,
        rows: &[Node],
        failure: Option<BoardWriteEmbedFailure>,
    ) -> Vec<BoardWriteEmbedding> {
        let mut reports = Vec::with_capacity(rows.len());
        for row in rows {
            let mut report = BoardWriteEmbedding {
                node_id: row.core.id.clone(),
                version: Some(row.version.version_start.value()),
                failure: failure.clone(),
            };
            let key = format!(
                "board.write_embedding.{}",
                crate::decode(row).expect("eligible row").uuid
            );
            let value = serde_json::to_value(&report).expect("embedding status serializes");
            if let Err(error) = self.save_status(key, value).await {
                report.failure = Some(BoardWriteEmbedFailure::Status {
                    reason: error.to_string(),
                });
            }
            reports.push(report);
        }
        reports
    }
}
